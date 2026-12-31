// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn number(buf: &mut &[u8]) -> Option<usize> {
    let n = u32::from_le_bytes(buf.get(..4)?.try_into().ok()?) as usize;
    *buf = &buf[4..];
    Some(n)
}

fn field<'a>(buf: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = number(buf)?;
    let value = buf.get(..n)?;
    *buf = &buf[n..];
    Some(value)
}

pub(super) fn comments(mut buf: &[u8], info: &mut Report) -> Option<()> {
    info.text("Encoder", field(&mut buf)?);
    let count = number(&mut buf)?;
    for _ in 0..count {
        if !info.capturing() {
            info.truncated = true;
            break;
        }
        let item = field(&mut buf)?;
        if let Some(i) = item.iter().position(|&b| b == b'=') {
            info.text(&String::from_utf8_lossy(&item[..i.min(80)]), &item[i + 1..]);
        } else {
            info.text("Comment", item);
        }
    }
    Some(())
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    w.write_all(&take::<4>(r)?)?;
    let first = take::<4>(r)?;
    require(
        first[0] & 127 == 0 && first[1..] == [0, 0, 34],
        "Invalid FLAC STREAMINFO.",
    )?;
    w.write_all(&[0x80, 0, 0, 34])?;
    w.write_all(&take::<34>(r)?)?;
    let mut last = first[0] & 0x80 != 0;
    for _ in 0..MAX_BLOCKS {
        if last {
            break;
        }
        let head = take::<4>(r)?;
        last = head[0] & 0x80 != 0;
        let n = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
        let kind = head[0] & 0x7f;
        let label = match kind {
            1 => "Padding",
            2 => "Application data",
            3 => "Seek table",
            4 => "Vorbis comments",
            5 => return Err(invalid("FLAC cue sheets are unsupported.")),
            6 => "Cover picture",
            _ => return Err(invalid("Unknown FLAC metadata block.")),
        };
        let bytes = sample(r, n, kind == 4 && info.capturing())?;
        info.block(label, n);
        if kind == 4 && info.capturing() && comments(&bytes, info).is_none() {
            info.truncated = true;
        }
    }
    require(last, "Unterminated FLAC metadata.")?;
    let start = r.stream_position()?;
    let end = r.seek(SeekFrom::End(0))?;
    require(end >= start + 8, "Missing FLAC audio frames.")?;
    // Reject common appended tags instead of reporting a misleading clean result.
    for (offset, magic) in [
        (128u64, &b"TAG"[..]),
        (32, &b"APETAGEX"[..]),
        (10, &b"3DI"[..]),
    ] {
        if end - start >= offset {
            r.seek(SeekFrom::Start(end - offset))?;
            let bytes = take::<8>(r)?;
            require(
                !bytes.starts_with(magic),
                "FLAC with appended tags is unsupported.",
            )?;
        }
    }
    r.seek(SeekFrom::Start(start))?;
    let frame = take::<2>(r)?;
    require(
        frame[0] == 0xff && frame[1] & 0xfe == 0xf8,
        "Bad FLAC frame sync.",
    )?;
    if info.preview {
        r.seek(SeekFrom::End(0))?;
    } else {
        w.write_all(&frame)?;
        io::copy(r, w)?;
    }
    Ok(())
}
