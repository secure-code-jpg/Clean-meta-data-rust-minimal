// SPDX-License-Identifier: GPL-3.0-only
//! Uncompressed Windows and OS/2 bitmaps. Pixels are copied, not re-encoded.
use super::*;

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 18
        && bytes.starts_with(b"BM")
        && bytes[6..10] == [0; 4]
        && matches!(
            u32::from_le_bytes(bytes[14..18].try_into().unwrap()),
            12 | 40 | 52 | 56 | 108 | 124
        )
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let len = r.seek(SeekFrom::End(0))?;
    r.rewind()?;
    require(
        (26..=512 * 1024 * 1024).contains(&len),
        "Unsupported BMP size.",
    )?;
    let file = take::<14>(r)?;
    require(
        file.starts_with(b"BM") && file[6..10] == [0; 4],
        "Invalid BMP header.",
    )?;
    let off = u32::from_le_bytes(file[10..14].try_into().unwrap()) as u64;
    let dib_size = u32::from_le_bytes(take::<4>(r)?) as usize;
    require(
        matches!(dib_size, 12 | 40 | 52 | 56 | 108 | 124),
        "Unsupported BMP header.",
    )?;
    let mut dib = vec![0; dib_size];
    dib[..4].copy_from_slice(&(dib_size as u32).to_le_bytes());
    r.read_exact(&mut dib[4..])?;
    let (width, height, planes, bits, compression) = if dib_size == 12 {
        (
            i32::from(u16::from_le_bytes(dib[4..6].try_into().unwrap())),
            i32::from(u16::from_le_bytes(dib[6..8].try_into().unwrap())),
            u16::from_le_bytes(dib[8..10].try_into().unwrap()),
            u16::from_le_bytes(dib[10..12].try_into().unwrap()),
            0,
        )
    } else {
        (
            i32::from_le_bytes(dib[4..8].try_into().unwrap()),
            i32::from_le_bytes(dib[8..12].try_into().unwrap()),
            u16::from_le_bytes(dib[12..14].try_into().unwrap()),
            u16::from_le_bytes(dib[14..16].try_into().unwrap()),
            u32::from_le_bytes(dib[16..20].try_into().unwrap()),
        )
    };
    require(
        planes == 1 && width > 0 && height != 0 && matches!(compression, 0 | 3),
        "Compressed or invalid BMP.",
    )?;
    require(
        matches!(bits, 1 | 4 | 8 | 16 | 24 | 32),
        "Unsupported BMP depth.",
    )?;
    let stride = (u64::from(width as u32) * u64::from(bits)).div_ceil(32) * 4;
    let pixels = stride
        .checked_mul(u64::from(height.unsigned_abs()))
        .ok_or_else(|| invalid("Oversized BMP."))?;
    let pixel_end = off
        .checked_add(pixels)
        .ok_or_else(|| invalid("Oversized BMP."))?;
    require(
        off >= 14 + dib_size as u64 && pixel_end <= len,
        "BMP pixels are out of range.",
    )?;
    if dib_size >= 40 {
        let x = u32::from_le_bytes(dib[24..28].try_into().unwrap());
        let y = u32::from_le_bytes(dib[28..32].try_into().unwrap());
        if x != 0 || y != 0 {
            info.block("Physical dimensions", 8);
            info.row("Pixels per meter", &format!("{x} by {y}"));
            dib[24..32].fill(0);
        }
    }
    if dib_size == 124 {
        let profile_at = u32::from_le_bytes(dib[112..116].try_into().unwrap()) as u64;
        let profile_len = u32::from_le_bytes(dib[116..120].try_into().unwrap()) as u64;
        if profile_at != 0 || profile_len != 0 {
            let start = 14 + profile_at;
            let end = start.saturating_add(profile_len);
            require(
                profile_len == 0 || end <= off || start >= pixel_end,
                "BMP profile overlaps the pixels.",
            )?;
            info.block("ICC profile", profile_len as usize);
            dib[112..120].fill(0);
        }
    }
    let trailing = len - pixel_end;
    if trailing > 0 {
        info.block("Trailing BMP data", trailing as usize);
    }
    let mut head = file;
    if trailing > 0 {
        head[2..6].copy_from_slice(&(pixel_end as u32).to_le_bytes());
    }
    w.write_all(&head)?;
    w.write_all(&dib)?;
    let kept = (pixel_end - 14 - dib_size as u64) as usize;
    pump(r, kept, |buf| w.write_all(buf))?;
    pump(r, trailing as usize, |_| Ok(()))?;
    Ok(())
}
