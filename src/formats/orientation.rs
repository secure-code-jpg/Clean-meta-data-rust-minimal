// SPDX-License-Identifier: GPL-3.0-only
//! Read one inline TIFF SHORT from IFD0. Never reuse source offsets, padding,
//! linked directories, thumbnails or vendor fields in the retained tag.
use super::*;

fn read(raw: &[u8], truncated: bool) -> io::Result<Option<u8>> {
    if raw.len() < 8 {
        return Ok(None);
    }
    let little = match &raw[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Ok(None),
    };
    let word = |b: &[u8]| {
        let bytes = [b[0], b[1]];
        if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    };
    let long = |b: &[u8]| {
        let bytes = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    };
    let start = long(&raw[4..]) as usize;
    if start < 8 {
        return Ok(None);
    }
    let Some(count) = raw.get(start..start.saturating_add(2)) else {
        require(!truncated, "EXIF directory outside orientation scan limit.")?;
        return Ok(None);
    };
    let count = word(count) as usize;
    let Some(entries) = raw.get(start + 2..start + 2 + 12 * count) else {
        require(!truncated, "EXIF directory exceeds orientation scan limit.")?;
        return Ok(None);
    };
    let mut value = None;
    for entry in entries.as_chunks::<12>().0 {
        if word(entry) == 0x112 && word(&entry[2..]) == 3 && long(&entry[4..]) == 1 {
            let n = word(&entry[8..]);
            if (1..=8).contains(&n) {
                require(value.is_none(), "Duplicate EXIF orientation.")?;
                value = Some(n as u8);
            }
        }
    }
    Ok(value.filter(|&n| n != 1))
}

pub(super) fn filter(data: &[u8], len: usize, info: &mut Report) -> io::Result<Option<[u8; 26]>> {
    let raw = data.strip_prefix(b"Exif\0\0").unwrap_or(data);
    if info.policy.enabled(Category::KeepOrientation) {
        if let Some(value) = read(raw, data.len() < len)? {
            require(info.orientations.len() < 256, "Too many orientations.")?;
            info.orientations.push(value);
            let mut clean = *b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\0\0\0\0\0\0\0\0";
            clean[18] = value;
            if info.capturing() {
                info.row("Orientation (kept)", &value.to_string());
            }
            if raw != clean || data.len() != len {
                info.block("EXIF except orientation", len);
                info.exif(data);
            }
            return Ok(Some(clean));
        }
    }
    info.block("EXIF", len);
    info.exif(data);
    Ok(None)
}
