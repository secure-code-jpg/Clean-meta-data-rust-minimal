// SPDX-License-Identifier: GPL-3.0-only
//! WavPack and modern Monkey's Audio. Establish a boundary from the audio
//! container before trusting any trailing tag size or ID3 marker.
use super::*;

const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_TAG: u64 = 16 * 1024 * 1024;

fn u32at(data: &[u8], pos: usize) -> u64 {
    u64::from(u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()))
}

fn at<const N: usize>(r: &mut (impl Read + Seek), offset: u64) -> io::Result<[u8; N]> {
    r.seek(SeekFrom::Start(offset))?;
    take(r)
}

fn wavpack(r: &mut (impl Read + Seek), size: u64) -> io::Result<u64> {
    let mut pos = 0;
    let mut audio = false;
    for _ in 0..MAX_BLOCKS {
        if size - pos < 32 {
            break;
        }
        let h = at::<32>(r, pos)?;
        if !h.starts_with(b"wvpk") {
            break;
        }
        let len = u32at(&h, 4) + 8;
        let version = u16::from_le_bytes([h[8], h[9]]);
        require(
            (0x402..=0x410).contains(&version)
                && len > 32
                && len.is_multiple_of(2)
                && len <= size - pos,
            "Invalid WavPack block.",
        )?;
        audio |= u32at(&h, 20) > 0;
        pos += len;
    }
    require(audio, "Missing WavPack samples.")?;
    Ok(pos)
}

fn monkey(r: &mut (impl Read + Seek), size: u64) -> io::Result<u64> {
    let desc = at::<52>(r, 0)?;
    let descriptor = u32at(&desc, 8);
    let header = u32at(&desc, 12);
    let seek = u32at(&desc, 16);
    let frame_bytes = u32at(&desc, 24);
    require(
        descriptor >= 52
            && descriptor + header <= size
            && header >= 24
            && frame_bytes > 0
            && u32at(&desc, 28) == 0,
        "Invalid Monkey's Audio descriptor.",
    )?;
    let h = at::<24>(r, descriptor)?;
    let frames = u32at(&h, 12);
    let end = descriptor + header + seek + u32at(&desc, 20) + frame_bytes + u32at(&desc, 32);
    require(
        frames > 0
            && seek >= 4 * frames
            && u32at(&h, 4) > 0
            && u32at(&h, 8) > 0
            && u32at(&h, 20) > 0
            && end <= size,
        "Invalid Monkey's Audio layout.",
    )?;
    Ok(end)
}

fn ape_tag(
    r: &mut (impl BufRead + Seek),
    start: u64,
    end: u64,
    info: &mut Report,
) -> io::Result<()> {
    require(
        (32..=MAX_TAG).contains(&(end - start)),
        "Unknown or oversized trailing audio data.",
    )?;
    let footer = at::<32>(r, end - 32)?;
    let count = u32at(&footer, 16);
    let flags = u32at(&footer, 20);
    let header = flags & 0x8000_0000 != 0;
    let len = u32at(&footer, 12);
    require(
        footer.starts_with(b"APETAGEX")
            && u32at(&footer, 8) == 2000
            && len >= 32
            && len + if header { 32 } else { 0 } == end - start
            && count <= 4096
            && flags & !0x8000_0001 == 0,
        "Unexpected trailing data or invalid APEv2 size.",
    )?;
    let mut pos = start;
    if header {
        let head = at::<32>(r, pos)?;
        require(
            head[..20] == footer[..20] && u32at(&head, 20) == (flags | 0x2000_0000),
            "Invalid APEv2 header.",
        )?;
        pos += 32;
    }
    info.block("APEv2 tags", (end - start) as usize);
    let stop = end - 32;
    for _ in 0..count {
        require(pos + 8 <= stop, "Truncated APEv2 item.")?;
        let h = at::<8>(r, pos)?;
        let size = u32at(&h, 0);
        let kind = u32at(&h, 4);
        require(kind <= 5, "Unknown APEv2 field type.")?;
        pos += 8;
        let mut key = [0; 255];
        let mut n = 0;
        loop {
            require(pos < stop, "Missing APEv2 key.")?;
            let b = byte(r)?;
            pos += 1;
            if b == 0 {
                break;
            }
            require(
                n < key.len() && (32..=126).contains(&b) && b != b'=',
                "Invalid APEv2 key.",
            )?;
            key[n] = b;
            n += 1;
        }
        require(n >= 2 && size <= stop - pos, "Truncated APEv2 value.")?;
        if info.capturing() {
            let label = String::from_utf8_lossy(&key[..n]);
            if kind & 6 == 0 {
                let mut data = [0; 1024];
                let field = &mut data[..size.min(1024) as usize];
                r.read_exact(field)?;
                info.text(&label, field);
                info.truncated |= size > 1024;
            } else {
                info.row(&label, &format!("{size} bytes"));
            }
        }
        pos += size;
    }
    require(pos == stop, "Unexpected APEv2 fields.")
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(size <= MAX_FILE, "Audio file too large.")?;
    let samples = if info.format == "WavPack" {
        wavpack(r, size)?
    } else {
        monkey(r, size)?
    };
    let mut end = size;
    if end - samples >= 128 {
        let tag = at::<128>(r, end - 128)?;
        if tag.starts_with(b"TAG") {
            info.block("ID3v1", 128);
            info.text("Title", &tag[3..33]);
            info.text("Artist", &tag[33..63]);
            end -= 128;
        }
    }
    if end > samples {
        ape_tag(r, samples, end, info)?;
    }
    if !info.preview {
        r.rewind()?;
        pump(r, samples as usize, |part| w.write_all(part))?;
    }
    r.seek(SeekFrom::End(0))?;
    Ok(())
}
