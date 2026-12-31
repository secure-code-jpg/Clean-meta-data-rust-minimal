// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn peek(r: &mut impl BufRead) -> io::Result<Option<u8>> {
    Ok(r.fill_buf()?.first().copied())
}

fn comment(r: &mut impl BufRead, info: &mut Report) -> io::Result<()> {
    let mut data = Vec::new();
    let mut size = 0;
    while let Some(b) = peek(r)? {
        if matches!(b, b'\n' | b'\r') {
            break;
        }
        r.consume(1);
        if size > 0 && info.capturing() && data.len() < 512 {
            data.push(b)
        }
        size += 1;
    }
    info.block("Netpbm comment", size);
    info.text("Comment", &data);
    Ok(())
}

fn spaces(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
    one: bool,
) -> io::Result<()> {
    let mut found = false;
    while let Some(b) = peek(r)? {
        if b == b'#' {
            comment(r, info)?;
            continue;
        }
        if !b.is_ascii_whitespace() {
            break;
        }
        w.write_all(&[b])?;
        r.consume(1);
        found = true;
        if one {
            break;
        }
    }
    require(found, "Missing Netpbm separator.")
}

fn number(r: &mut impl BufRead, w: &mut impl Write) -> io::Result<u64> {
    let mut v = 0u64;
    let mut digits = 0;
    while let Some(b) = peek(r)? {
        if !b.is_ascii_digit() {
            break;
        }
        digits += 1;
        require(digits <= 10, "Oversized Netpbm integer.")?;
        v = v * 10 + u64::from(b - b'0');
        w.write_all(&[b])?;
        r.consume(1);
    }
    require(digits > 0, "Missing Netpbm number.")?;
    Ok(v)
}

fn pam(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<[u64; 4]> {
    let mut fields = [0; 4];
    let mut line = Vec::new();
    for _ in 0..1024 {
        line.clear();
        (&mut *r).take(4096).read_until(b'\n', &mut line)?;
        require(line.ends_with(b"\n"), "Invalid PAM header line.")?;
        let text = std::str::from_utf8(&line)
            .map_err(|_| invalid("Invalid PAM header."))?
            .trim();
        if let Some(c) = text.strip_prefix('#') {
            info.block("PAM comment", line.len());
            info.row("Comment", c);
            continue;
        }
        w.write_all(&line)?;
        if text.is_empty() {
            continue;
        }
        if text == "ENDHDR" {
            return Ok(fields);
        }
        let mut words = text.split_ascii_whitespace();
        let key = words.next().unwrap_or("");
        if key == "TUPLTYPE" {
            continue;
        }
        let i = match key {
            "WIDTH" => 0,
            "HEIGHT" => 1,
            "DEPTH" => 2,
            "MAXVAL" => 3,
            _ => return Err(invalid("Unknown PAM field.")),
        };
        require(fields[i] == 0, "Duplicate PAM field.")?;
        fields[i] = words
            .next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("Invalid PAM value."))?;
        require(words.next().is_none(), "Unexpected PAM header data.")?;
    }
    Err(invalid("Excessive PAM header."))
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let magic = take::<2>(r)?;
    w.write_all(&magic)?;
    let k = magic[1];
    let [width, height, depth, max] = if k == b'7' {
        pam(r, w, info)?
    } else {
        spaces(r, w, info, false)?;
        let width = number(r, w)?;
        spaces(r, w, info, false)?;
        let height = number(r, w)?;
        let max = if matches!(k, b'1' | b'4') {
            1
        } else {
            spaces(r, w, info, false)?;
            number(r, w)?
        };
        spaces(r, w, info, k >= b'4')?;
        [
            width,
            height,
            if matches!(k, b'3' | b'6') { 3 } else { 1 },
            max,
        ]
    };
    require(
        [width, height, depth, max]
            .iter()
            .all(|&v| v > 0 && v <= u32::MAX as u64)
            && max <= 65535,
        "Invalid Netpbm dimensions or range.",
    )?;
    let samples = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(depth))
        .ok_or_else(|| invalid("Oversized raster."))?;
    if k >= b'4' {
        // The first byte after the separator is a pixel, even if it equals '#'.
        let bytes = if k == b'4' {
            width.div_ceil(8) * height
        } else {
            samples
                .checked_mul(if max > 255 { 2 } else { 1 })
                .ok_or_else(|| invalid("Oversized raster."))?
        };
        require(
            io::copy(&mut r.take(bytes), w)? == bytes,
            "Short Netpbm raster.",
        )?;
    } else {
        for i in 0..samples {
            if i > 0 && (k != b'1' || !matches!(peek(r)?, Some(b'0' | b'1'))) {
                spaces(r, w, info, false)?;
            }
            if k == b'1' {
                let b = byte(r)?;
                require(matches!(b, b'0' | b'1'), "Invalid PBM sample.")?;
                w.write_all(&[b])?;
            } else {
                require(number(r, w)? <= max, "Invalid sample.")?;
            }
        }
        if peek(r)?.is_some() {
            spaces(r, w, info, false)?;
        }
    }
    Ok(())
}
