// SPDX-License-Identifier: GPL-3.0-only
//! ICO and CUR directories. Embedded PNG images reuse the PNG filter.
use super::*;
use std::io::Cursor;

const MAX: u64 = 8 * 1024 * 1024;

pub(super) fn count_ok(bytes: &[u8]) -> bool {
    bytes.len() >= 6
        && bytes[0..2] == [0, 0]
        && (1..=256).contains(&u16::from_le_bytes([bytes[4], bytes[5]]))
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 22 && bytes.starts_with(b"\0\0\x01\0") && bytes[9] == 0 && count_ok(bytes)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut (impl Write + Seek),
    info: &mut Report,
) -> io::Result<()> {
    let mut data = Vec::new();
    require(
        io::copy(&mut r.take(MAX + 1), &mut data)? <= MAX && r.fill_buf()?.is_empty(),
        "Unsupported icon size.",
    )?;
    require(data.len() >= 22 && data[0..2] == [0, 0], "Truncated icon.")?;
    let kind = u16::from_le_bytes([data[2], data[3]]);
    require(matches!(kind, 1 | 2), "Invalid icon type.")?;
    info.format = if kind == 1 { "ICO" } else { "CUR" };
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    require(
        count > 0 && count <= 256 && data.len() >= 6 + count * 16,
        "Invalid icon directory.",
    )?;
    let dir_len = 6 + count * 16;
    let mut budget = MAX as usize - dir_len;
    let mut dir = data[..dir_len].to_vec();
    let mut body = Vec::new();
    for i in 0..count {
        let entry = 6 + i * 16;
        let bytes = u32::from_le_bytes(data[entry + 8..entry + 12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(data[entry + 12..entry + 16].try_into().unwrap()) as usize;
        require(
            bytes > 0
                && bytes <= budget
                && offset >= dir_len
                && offset
                    .checked_add(bytes)
                    .is_some_and(|end| end <= data.len()),
            "Icon image is out of range.",
        )?;
        // Repeated directory entries must not amplify a small input.
        budget -= bytes;
        let start = body.len();
        let image = &data[offset..offset + bytes];
        if image.starts_with(b"\x89PNG\r\n\x1a\n") {
            let mut input = Cursor::new(image);
            if info.preview {
                png::filter(&mut input, &mut io::sink(), info)?;
            } else {
                png::filter(&mut input, &mut body, info)?;
            }
            require(
                input.position() == image.len() as u64,
                "Icon PNG is truncated.",
            )?;
        } else {
            require(image.len() >= 16, "Truncated icon bitmap.")?;
            if !info.preview {
                body.extend_from_slice(image);
            }
        }
        if !info.preview {
            require(dir_len + body.len() <= MAX as usize, "Icon is too large.")?;
            dir[entry + 8..entry + 12]
                .copy_from_slice(&((body.len() - start) as u32).to_le_bytes());
            dir[entry + 12..entry + 16].copy_from_slice(&((dir_len + start) as u32).to_le_bytes());
        }
    }
    if info.preview || info.blocks == 0 {
        if !info.preview {
            w.write_all(&data)?;
        }
        return Ok(());
    }
    w.write_all(&dir)?;
    w.write_all(&body)?;
    Ok(())
}
