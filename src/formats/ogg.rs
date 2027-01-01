// SPDX-License-Identifier: GPL-3.0-only
use super::*;

const TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut v = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            v = (v << 1) ^ if v & 0x80000000 != 0 { 0x04c11db7 } else { 0 };
            k += 1;
        }
        table[i] = v;
        i += 1;
    }
    table
};
fn crc(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |v, &b| {
        (v << 8) ^ TABLE[((v >> 24) as u8 ^ b) as usize]
    })
}

// Replace only packet two. Keeping its exact lacing and length preserves page
// positions, setup packets, granules and all encoded audio bytes.
pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut serial = [0u8; 4];
    let mut packet = 0usize;
    let mut offset = 0;
    let mut old = Vec::new();
    let mut vorbis = false;
    let mut signature: &[u8] = b"";
    let mut modified = false;
    let mut page = Vec::with_capacity(65307);
    for seq in 0..MAX_BLOCKS {
        let head = take::<27>(r)?;
        require(
            head.starts_with(b"OggS\0") && head[5] & !7 == 0,
            "Invalid Ogg page.",
        )?;
        if seq == 0 {
            serial.copy_from_slice(&head[14..18]);
        }
        require(
            head[14..18] == serial
                && u32::from_le_bytes(head[18..22].try_into().unwrap()) == seq as u32
                && (head[5] & 2 != 0) == (seq == 0)
                && (head[5] & 1 != 0) == (offset != 0),
            "Invalid or multiplexed Ogg stream.",
        )?;
        let n = head[26] as usize;
        page.clear();
        page.extend_from_slice(&head);
        page[22..26].fill(0);
        page.resize(27 + n, 0);
        r.read_exact(&mut page[27..])?;
        let start = page.len();
        let size = page[27..].iter().map(|&n| n as usize).sum::<usize>();
        page.resize(start + size, 0);
        r.read_exact(&mut page[start..])?;
        require(
            crc(&page).to_le_bytes() == head[22..26],
            "Ogg checksum mismatch.",
        )?;
        let mut cursor = start;
        let mut changed = false;
        for i in 0..n {
            let len = usize::from(page[27 + i]);
            let data = &mut page[cursor..cursor + len];
            cursor += len;
            if packet == 0 {
                require(
                    offset == 0 && len < 255,
                    "Invalid Ogg identification packet.",
                )?;
                if data.starts_with(b"OpusHead") && len >= 19 {
                    signature = b"OpusTags";
                    info.format = "Ogg Opus";
                } else if data.starts_with(b"\x01vorbis") && len == 30 {
                    signature = b"\x03vorbis";
                    vorbis = true;
                    info.format = "Ogg Vorbis";
                } else if data.starts_with(b"Speex   ") && len == 80 {
                    require(
                        data[32..36] == 80u32.to_le_bytes() && data[68..72] == [0; 4],
                        "Unsupported Speex header.",
                    )?;
                    info.format = "Ogg Speex";
                } else {
                    return Err(invalid("Only Opus, Vorbis and Speex are supported."));
                }
            } else if packet == 1 {
                let sig = signature;
                if offset == 0 {
                    require(data.starts_with(sig), "Missing Ogg comments.")?;
                }
                if info.capturing() && old.len() < SAMPLE {
                    old.extend_from_slice(&data[..len.min(SAMPLE - old.len())]);
                }
                for (j, b) in data.iter_mut().enumerate() {
                    let at = offset + j;
                    if at < sig.len() {
                        continue;
                    }
                    let blank = u8::from(vorbis && at == 15);
                    changed |= *b != blank;
                    *b = blank;
                }
                modified |= changed;
                if len < 255 {
                    require(
                        offset + len >= signature.len() + 8 + usize::from(vorbis),
                        "Short Ogg comments.",
                    )?;
                    if modified {
                        info.block("Vorbis comments and pictures", offset + len);
                        if info.capturing() && flac::comments(&old[sig.len()..], info).is_none() {
                            info.truncated = true;
                        }
                    }
                }
            } else if packet == 2 && vorbis && offset == 0 {
                require(data.starts_with(b"\x05vorbis"), "Missing Vorbis setup.")?;
            }
            offset += len;
            if len < 255 {
                packet += 1;
                offset = 0;
            }
        }
        let check = if changed {
            crc(&page).to_le_bytes()
        } else {
            head[22..26].try_into().unwrap()
        };
        page[22..26].copy_from_slice(&check);
        w.write_all(&page)?;
        if head[5] & 4 != 0 {
            return require(
                offset == 0 && packet >= if vorbis { 4 } else { 3 },
                "Incomplete Ogg stream.",
            );
        }
    }
    Err(invalid("Too many Ogg pages."))
}
