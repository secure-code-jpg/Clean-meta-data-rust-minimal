// SPDX-License-Identifier: GPL-3.0-only
//! Compressed streams. Payloads are copied. Only zstd skippable frames carry user data.
use super::*;

pub(super) fn bzip2(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let magic = take::<4>(r)?;
    require(
        magic.starts_with(b"BZh") && matches!(magic[3], b'1'..=b'9'),
        "Unsupported bzip2 header.",
    )?;
    w.write_all(&magic)?;
    let n = io::copy(r, w)?;
    require(n >= 10, "Truncated bzip2 stream.")?;
    info.format = "BZ2";
    Ok(())
}

pub(super) fn xz(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let header = take::<12>(r)?;
    require(header.starts_with(b"\xfd7zXZ\0"), "Unsupported xz header.")?;
    require(
        header[6] == 0 && header[7] & 0xf0 == 0,
        "Unsupported xz header.",
    )?;
    let crc = crc32fast::hash(&header[6..8]);
    require(
        u32::from_le_bytes(header[8..12].try_into().unwrap()) == crc,
        "xz header checksum mismatch.",
    )?;
    w.write_all(&header)?;
    let n = io::copy(r, w)?;
    require(n >= 12, "Truncated xz stream.")?;
    info.format = "XZ";
    Ok(())
}

fn zstd_frame(r: &mut impl BufRead, w: &mut impl Write) -> io::Result<()> {
    let descriptor = byte(r)?;
    require(descriptor & 0x08 == 0, "Reserved zstd flag.")?;
    w.write_all(&[descriptor])?;
    if descriptor & 0x20 == 0 {
        w.write_all(&[byte(r)?])?;
    }
    let did = match descriptor & 0x03 {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => 4,
    };
    for _ in 0..did {
        w.write_all(&[byte(r)?])?;
    }
    let fcs = match descriptor >> 6 {
        0 if descriptor & 0x20 != 0 => 1,
        0 => 0,
        1 => 2,
        2 => 4,
        _ => 8,
    };
    for _ in 0..fcs {
        w.write_all(&[byte(r)?])?;
    }
    loop {
        let header = take::<3>(r)?;
        w.write_all(&header)?;
        let packed = u32::from_le_bytes([header[0], header[1], header[2], 0]);
        let last = packed & 1 == 1;
        let kind = (packed >> 1) & 0x03;
        let size = (packed >> 3) as usize;
        require(kind != 3, "Reserved zstd block.")?;
        let bytes = if kind == 1 { 1 } else { size };
        pump(r, bytes, |buf| w.write_all(buf))?;
        if last {
            break;
        }
    }
    if descriptor & 0x04 != 0 {
        w.write_all(&take::<4>(r)?)?;
    }
    Ok(())
}

pub(super) fn zstd(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut frames = 0u32;
    for _ in 0..MAX_BLOCKS {
        let magic = take::<4>(r)?;
        if magic == *b"\x28\xb5\x2f\xfd" {
            w.write_all(&magic)?;
            zstd_frame(r, w)?;
            frames += 1;
        } else if magic[1..4] == *b"\x2a\x4d\x18" && (0x50..0x60).contains(&magic[0]) {
            let n = u32::from_le_bytes(take::<4>(r)?) as usize;
            require(n <= 1024 * 1024, "Oversized zstd skippable frame.")?;
            let data = sample(r, n, info.capturing())?;
            info.block("Zstd skippable frame", n);
            info.text("Skippable", &data);
        } else {
            return Err(invalid("Unsupported zstd frame."));
        }
        if r.fill_buf()?.is_empty() {
            require(frames > 0, "Zstd file has no compressed frame.")?;
            info.format = "Zstd";
            return Ok(());
        }
    }
    Err(invalid("Too many zstd frames."))
}
