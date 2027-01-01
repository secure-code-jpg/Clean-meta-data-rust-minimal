// SPDX-License-Identifier: GPL-3.0-only
use super::*;

// A scan may be followed by more metadata and more scans (progressive JPEG).
fn next_marker(r: &mut impl BufRead, w: &mut impl Write, scan: bool) -> io::Result<u8> {
    loop {
        if scan {
            let data = r.fill_buf()?;
            require(!data.is_empty(), "Missing JPEG end marker.")?;
            let n = data.iter().position(|&x| x == 0xff).unwrap_or(data.len());
            w.write_all(&data[..n])?;
            r.consume(n);
            if n != 0 {
                continue;
            }
        }
        require(byte(r)? == 0xff, "Invalid JPEG marker.")?;
        let mut marker = byte(r)?;
        while marker == 0xff {
            marker = byte(r)?;
        }
        if scan && matches!(marker, 0 | 0xd0..=0xd7) {
            w.write_all(&[0xff, marker])?;
        } else {
            return Ok(marker);
        }
    }
}

fn app(marker: u8, data: &[u8], w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    require(
        !data.starts_with(b"MPF\0"),
        "Multi-picture JPEG is unsupported.",
    )?;
    let group = match marker {
        0xe1 if data.starts_with(b"Exif\0\0") => Category::Exif,
        0xe1 if data.starts_with(b"http://ns.adobe.com/") => Category::Xmp,
        0xed => Category::Xmp,
        0xfe => Category::Text,
        0xe2 if data.starts_with(b"ICC_PROFILE\0") => Category::Color,
        _ => Category::ImageExtras,
    };
    if !info.policy.enabled(group) {
        w.write_all(&[0xff, marker])?;
        w.write_all(&((data.len() + 2) as u16).to_be_bytes())?;
        return w.write_all(data);
    }
    if marker == 0xe0 && data.starts_with(b"JFIF\0") {
        require(data.len() >= 14, "Invalid JPEG file header.")?;
        // Preserve the JFIF color convention. Drop densities and embedded thumbnails.
        let standard = b"\xff\xe0\0\x10JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00";
        if data != &standard[4..] {
            info.block("JFIF density or thumbnail", data.len());
        }
        w.write_all(standard)?;
    } else if marker == 0xee && data.starts_with(b"Adobe") && data.len() == 12 {
        // Keep only the color transform needed for Adobe CMYK/YCCK images.
        require(data[11] <= 2, "Unknown Adobe color transform.")?;
        let mut standard = *b"\xff\xee\0\x0eAdobe\0\x64\0\0\0\0\0";
        standard[15] = data[11];
        if data != &standard[4..] {
            info.block("Adobe application flags", data.len());
        }
        w.write_all(&standard)?;
    } else if marker == 0xe1 && data.starts_with(b"Exif\0\0") {
        if let Some(clean) = orientation::filter(data, data.len(), info)? {
            w.write_all(b"\xff\xe1\0\x22Exif\0\0")?;
            w.write_all(&clean)?;
        }
    } else if marker == 0xe1 && data.starts_with(b"http://ns.adobe.com/") {
        info.block("XMP", data.len());
        if let Some(pos) = data.iter().position(|&b| b == 0) {
            info.text("XMP preview", &data[pos + 1..]);
        }
    } else if marker == 0xfe {
        info.block("JPEG comment", data.len());
        info.text("Comment", data);
    } else {
        let kind = match marker {
            0xe2 if data.starts_with(b"ICC_PROFILE\0") => "ICC color profile",
            0xed => "Photoshop / IPTC",
            _ => "JPEG application data",
        };
        info.block(kind, data.len());
    }
    Ok(())
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    w.write_all(&take::<2>(r)?)?;
    let (mut frame, mut scan, mut has_scan) = (false, false, false);
    for _ in 0..MAX_BLOCKS {
        let marker = next_marker(r, w, scan)?;
        if marker == 0xd9 {
            require(frame && has_scan, "JPEG has no image.")?;
            return w.write_all(&[0xff, 0xd9]);
        }
        require(
            matches!(marker, 0xc0..=0xc2 | 0xc4 | 0xda | 0xdb | 0xdd | 0xe0..=0xef | 0xfe),
            "Unsupported JPEG marker.",
        )?;
        let size = take::<2>(r)?;
        let n = u16::from_be_bytes(size)
            .checked_sub(2)
            .ok_or_else(|| invalid("Bad JPEG length."))? as usize;
        scan = marker == 0xda;
        if marker >= 0xe0 {
            let data = sample(r, n, true)?;
            app(marker, &data, w, info)?;
            continue;
        }
        if (0xc0..=0xc2).contains(&marker) {
            require(!frame && n >= 9, "Invalid JPEG frame.")?;
            frame = true;
        }
        if scan {
            require(frame && n >= 6, "Invalid JPEG scan.")?;
            has_scan = true;
        }
        w.write_all(&[0xff, marker, size[0], size[1]])?;
        pump(r, n, |bytes| w.write_all(bytes))?;
    }
    Err(invalid("Too many JPEG segments."))
}
