// SPDX-License-Identifier: GPL-3.0-only
use super::*;

pub(super) fn au(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut head = take::<24>(r)?;
    let offset = u32::from_be_bytes(head[4..8].try_into().unwrap());
    let size = u32::from_be_bytes(head[8..12].try_into().unwrap());
    require(
        offset >= 24 && size != 0 && head[16..20] != [0; 4] && head[20..] != [0; 4],
        "Invalid AU header.",
    )?;
    let n = (offset - 24) as usize;
    let note = sample(r, n, info.capturing())?;
    if n != 0 {
        info.block("AU annotation", n);
        info.text("Annotation", &note);
    }
    head[4..8].copy_from_slice(&24u32.to_be_bytes());
    w.write_all(&head)?;
    let copied = io::copy(r, w)?;
    require(
        copied > 0 && (size == u32::MAX || copied == u64::from(size)),
        "Wrong AU audio length.",
    )
}

pub(super) fn chunks(
    r: &mut impl BufRead,
    w: &mut (impl Write + Seek),
    info: &mut Report,
) -> io::Result<()> {
    let header = take::<12>(r)?;
    let wav = &header[..4] == b"RIFF";
    let read = |v: [u8; 4]| {
        if wav {
            u32::from_le_bytes(v)
        } else {
            u32::from_be_bytes(v)
        }
    };
    let len = read(header[4..8].try_into().unwrap());
    let mut left = len
        .checked_sub(4)
        .ok_or_else(|| invalid("Bad audio size."))?;
    let mut removed = 0;
    let (mut format, mut audio) = (false, false);
    w.write_all(&header)?;
    for _ in 0..MAX_BLOCKS {
        if left == 0 {
            break;
        }
        let tag = take::<4>(r)?;
        let size = take::<4>(r)?;
        let n = read(size);
        let span = n
            .checked_add(8 + (n & 1))
            .ok_or_else(|| invalid("Bad audio chunk length."))?;
        left = left
            .checked_sub(span)
            .ok_or_else(|| invalid("Truncated audio chunk."))?;
        let is_format = if wav {
            &tag == b"fmt "
        } else {
            &tag == b"COMM"
        };
        let is_audio = if wav {
            &tag == b"data"
        } else {
            &tag == b"SSND"
        };
        if is_format {
            require(
                !format && n >= if wav { 16 } else { 18 },
                "Invalid audio format chunk.",
            )?;
            format = true;
        }
        if is_audio {
            require(
                !audio && n > if wav { 0 } else { 8 },
                "Invalid sound chunk.",
            )?;
            audio = true;
        }
        let remove = if wav {
            matches!(
                &tag,
                b"bext"
                    | b"iXML"
                    | b"axml"
                    | b"ID3 "
                    | b"id3 "
                    | b"DISP"
                    | b"LIST"
                    | b"cart"
                    | b"JUNK"
                    | b"PAD "
                    | b"_PMX"
                    | b"XMP "
                    | b"ISFT"
            )
        } else {
            matches!(
                &tag,
                b"NAME"
                    | b"AUTH"
                    | b"(c) "
                    | b"ANNO"
                    | b"COMT"
                    | b"ID3 "
                    | b"id3 "
                    | b"APPL"
                    | b"JUNK"
            )
        };
        if remove {
            let payload = sample(r, n as usize, info.capturing() || &tag == b"LIST")?;
            if &tag == b"LIST" {
                require(
                    payload.starts_with(b"INFO") || payload.starts_with(b"adtl"),
                    "Unsupported WAV list.",
                )?;
            }
            let field = String::from_utf8_lossy(&tag);
            info.block(&field, n as usize);
            if matches!(
                &tag,
                b"NAME" | b"AUTH" | b"(c) " | b"ANNO" | b"LIST" | b"iXML" | b"bext" | b"axml"
            ) {
                info.text("Preview", &payload);
            }
            removed += span;
        } else {
            w.write_all(&tag)?;
            w.write_all(&size)?;
            pump(r, n as usize, |buf| w.write_all(buf))?;
        }
        if n & 1 == 1 {
            let pad = byte(r)?;
            if !remove {
                w.write_all(&[pad])?;
            }
        }
    }
    require(left == 0 && audio && format, "Incomplete audio container.")?;
    w.seek(SeekFrom::Start(4))?;
    let new_len = if wav {
        (len - removed).to_le_bytes()
    } else {
        (len - removed).to_be_bytes()
    };
    w.write_all(&new_len)?;
    w.seek(SeekFrom::End(0))?;
    Ok(())
}
