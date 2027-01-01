// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn synchsafe(v: &[u8]) -> io::Result<usize> {
    require(
        v.len() == 4 && v.iter().all(|b| *b < 128),
        "Invalid ID3 size.",
    )?;
    Ok(v.iter().fold(0, |n, b| (n << 7) | usize::from(*b)))
}

fn fields(mut data: &[u8], version: u8, info: &mut Report) {
    if version < 3 {
        return;
    }
    while data.len() >= 10 && data[0] != 0 && info.capturing() {
        let name = match &data[..4] {
            b"TIT2" => Some("Title"),
            b"TPE1" => Some("Artist"),
            b"TALB" => Some("Album"),
            b"TCOM" => Some("Composer"),
            b"TCOP" => Some("Copyright"),
            b"TSSE" => Some("Encoder"),
            _ => None,
        };
        let size = if version == 4 {
            let Ok(len) = synchsafe(&data[4..8]) else {
                break;
            };
            len
        } else {
            u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize
        };
        data = &data[10..];
        if size > data.len() {
            break;
        }
        if let (Some(label), Some((&encoding, value))) = (name, data[..size].split_first()) {
            if matches!(encoding, 0 | 3) {
                info.text(label, value);
            } else if matches!(encoding, 1 | 2) {
                let le = value.starts_with(&[0xff, 0xfe]);
                let (pairs, _) = value.as_chunks::<2>();
                let words = pairs
                    .iter()
                    .take(241)
                    .map(|v| {
                        if le {
                            u16::from_le_bytes(*v)
                        } else {
                            u16::from_be_bytes(*v)
                        }
                    })
                    .filter(|&v| v != 0xfeff)
                    .collect::<Vec<_>>();
                info.row(label, &String::from_utf16_lossy(&words));
            }
        }
        data = &data[size..];
    }
}

fn frame(header: [u8; 4]) -> io::Result<(usize, usize, bool)> {
    let [sync, flags, b, _] = header;
    let layer_two = flags & 6 == 4;
    let version = (flags >> 3) & 3;
    let bitrate = (b >> 4) as usize;
    let rate = ((b >> 2) & 3) as usize;
    require(
        sync == 0xff
            && matches!(flags & 0xe6, 0xe2 | 0xe4)
            && version != 1
            && rate < 3
            && (1..=14).contains(&bitrate),
        "Expected MPEG Layer II or III frames. Unsupported tag or bad frame.",
    )?;
    let hz = [44100, 48000, 32000][rate]
        >> match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
    let samples = if layer_two {
        let rates = if version == 3 {
            [
                0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
            ]
        } else {
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
        };
        144000 * rates[bitrate]
    } else if version == 3 {
        144000
            * [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ][bitrate]
    } else {
        72000 * [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160][bitrate]
    };
    Ok((samples / hz + usize::from((b >> 1) & 1), hz, layer_two))
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut end = r.seek(SeekFrom::End(0))?;
    if end >= 128 {
        r.seek(SeekFrom::Start(end - 128))?;
        let tag = take::<128>(r)?;
        if tag.starts_with(b"TAG") {
            info.block("ID3v1", 128);
            info.text("Title", &tag[3..33]);
            info.text("Artist", &tag[33..63]);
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
                r.seek(SeekFrom::Start(end))?;
                let head = take::<32>(r)?;
                require(
                    head[..20] == footer[..20] && head[23] & 32 != 0,
                    "Invalid APE header.",
                )?;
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
        let data = sample(r, n, info.capturing())?;
        info.block("ID3v2", span);
        if head[5] & 0xc0 == 0 {
            fields(&data, head[3], info);
        }
        if footer {
            let f = take::<10>(r)?;
            require(&f[..3] == b"3DI" && f[3..] == head[3..], "Bad ID3 footer.")?;
        }
    }
    let mut rate = None;
    while pos < end {
        let head = take::<4>(r)?;
        let (len, hz, layer_two) = frame(head)?;
        info.format = if layer_two { "MP2" } else { "MP3" };
        require(
            rate.is_none_or(|v| v == (hz, layer_two)) && pos + len as u64 <= end,
            "Invalid MPEG audio frame length, layer or rate.",
        )?;
        rate = Some((hz, layer_two));
        w.write_all(&head)?;
        pump(r, len - 4, |buf| w.write_all(buf))?;
        pos += len as u64;
    }
    require(rate.is_some(), "No MPEG audio frames.")?;
    r.seek(SeekFrom::End(0))?;
    Ok(())
}
