// SPDX-License-Identifier: GPL-3.0-only
//! AAC in ADTS. Leading ID3 and trailing ID3v1 or APE tags are removed.
use super::*;

fn synchsafe(v: &[u8]) -> io::Result<usize> {
    require(
        v.len() == 4 && v.iter().all(|b| *b < 128),
        "Invalid ID3 size.",
    )?;
    Ok(v.iter().fold(0, |n, b| (n << 7) | usize::from(*b)))
}

pub(super) fn frame_len(header: &[u8]) -> Option<usize> {
    if header.len() < 7 || header[0] != 0xFF || header[1] & 0xF6 != 0xF0 {
        return None;
    }
    let rate = (header[2] >> 2) & 0x0F;
    if rate > 12 {
        return None;
    }
    let len = ((usize::from(header[3]) & 3) << 11)
        | (usize::from(header[4]) << 3)
        | (usize::from(header[5]) >> 5);
    let min = if header[1] & 1 == 0 { 9 } else { 7 };
    if (min..=8192).contains(&len) {
        Some(len)
    } else {
        None
    }
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    let audio = skip_id3(bytes);
    frames_ok(audio)
}

pub(super) fn confirm(r: &mut (impl Read + Seek)) -> io::Result<bool> {
    r.rewind()?;
    let mut head = [0u8; 10];
    if r.read(&mut head)? < 10 || &head[..3] != b"ID3" {
        return Ok(false);
    }
    let Ok(size) = synchsafe(&head[6..]) else {
        return Ok(false);
    };
    let footer = head[3] == 4 && head[5] & 16 != 0;
    let off = 10 + size + usize::from(footer) * 10;
    if r.seek(SeekFrom::Start(off as u64)).is_err() {
        return Ok(false);
    }
    let mut buf = [0u8; 16];
    let n = r.read(&mut buf)?;
    Ok(frame_len(&buf[..n]).is_some())
}

fn skip_id3(bytes: &[u8]) -> &[u8] {
    if bytes.len() < 10 || &bytes[..3] != b"ID3" {
        return bytes;
    }
    let Ok(size) = synchsafe(&bytes[6..10]) else {
        return bytes;
    };
    let footer = bytes[3] == 4 && bytes[5] & 16 != 0;
    let off = 10 + size + usize::from(footer) * 10;
    if off < bytes.len() {
        &bytes[off..]
    } else {
        bytes
    }
}

fn frames_ok(mut audio: &[u8]) -> bool {
    let Some(first) = frame_len(audio) else {
        return false;
    };
    if first == audio.len() {
        return true;
    }
    if first > audio.len() {
        return audio.len() >= 7;
    }
    audio = &audio[first..];
    frame_len(audio).is_some()
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut end = r.seek(SeekFrom::End(0))?;
    require(
        (7..=1024 * 1024 * 1024).contains(&end),
        "Unsupported AAC size.",
    )?;
    info.format = "AAC";
    if end >= 128 {
        r.seek(SeekFrom::Start(end - 128))?;
        let tag = take::<128>(r)?;
        if tag.starts_with(b"TAG") {
            info.block("ID3v1", 128);
            info.text("Title", &tag[3..33]);
            end -= 128;
        }
    }
    if end >= 32 {
        r.seek(SeekFrom::Start(end - 32))?;
        let footer = take::<32>(r)?;
        if footer.starts_with(b"APETAGEX") {
            let len = u32::from_le_bytes(footer[12..16].try_into().unwrap()) as u64;
            require((32..=end).contains(&len), "Invalid APE size.")?;
            let header = footer[23] & 128 != 0;
            end -= len;
            if header {
                end = end
                    .checked_sub(32)
                    .ok_or_else(|| invalid("Missing APE header."))?;
            }
            info.block("APEv1/v2", len as usize + if header { 32 } else { 0 });
        }
    }
    r.rewind()?;
    let mut pos = 0u64;
    for _ in 0..8 {
        let head = take::<10>(r)?;
        if &head[..3] != b"ID3" {
            r.seek(SeekFrom::Start(pos))?;
            break;
        }
        require((2..=4).contains(&head[3]), "Unknown ID3 version.")?;
        let n = synchsafe(&head[6..])?;
        let footer = head[3] == 4 && head[5] & 16 != 0;
        let span = n + 10 + if footer { 10 } else { 0 };
        pos += span as u64;
        require(pos < end, "Truncated ID3 tag.")?;
        let _data = sample(r, n, false)?;
        info.block("ID3v2", span);
        if footer {
            let f = take::<10>(r)?;
            require(&f[..3] == b"3DI", "Bad ID3 footer.")?;
        }
    }
    let mut frames = 0u32;
    while pos < end {
        let mut head = [0u8; 7];
        r.read_exact(&mut head)?;
        let len = frame_len(&head).ok_or_else(|| invalid("Expected AAC frames."))?;
        require(pos + len as u64 <= end, "Truncated AAC frame.")?;
        w.write_all(&head)?;
        pump(r, len - 7, |buf| w.write_all(buf))?;
        pos += len as u64;
        frames += 1;
        require(frames <= 10_000_000, "Too many AAC frames.")?;
    }
    require(frames > 0, "No AAC audio.")?;
    r.seek(SeekFrom::End(0))?;
    Ok(())
}
