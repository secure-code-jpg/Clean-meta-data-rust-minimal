// SPDX-License-Identifier: GPL-3.0-only
//! STL names. Triangle bytes stay where they are.
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;

pub(super) fn text(bytes: &[u8]) -> bool {
    let head = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if head.len() < 6 || !head.starts_with(b"solid") {
        return false;
    }
    if head.len() > 5 && !head[5].is_ascii_whitespace() {
        return false;
    }
    let sample = &head[..head.len().min(4096)];
    sample.windows(5).any(|w| w.eq_ignore_ascii_case(b"facet"))
}

pub(super) fn binary(r: &mut (impl Read + Seek)) -> io::Result<bool> {
    let size = r.seek(SeekFrom::End(0))?;
    if size < 84 || (size - 84) % 50 != 0 {
        return Ok(false);
    }
    let triangles = (size - 84) / 50;
    if triangles > 50_000_000 {
        return Ok(false);
    }
    let mut count = [0u8; 4];
    r.seek(SeekFrom::Start(80))?;
    r.read_exact(&mut count)?;
    Ok(u64::from(u32::from_le_bytes(count)) == triangles)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((6..=GIB).contains(&size), "Unsupported STL size.")?;
    info.format = "STL";
    if binary(r)? {
        binary_filter(r, w, size, info)
    } else {
        ascii_filter(r, w, info)
    }
}

fn binary_filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    size: u64,
    info: &mut Report,
) -> io::Result<()> {
    let mut header = [0u8; 80];
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut header)?;
    if header.iter().any(|b| *b != 0) {
        info.block("STL header", 80);
        info.text("Name", &header);
        w.write_all(&[0u8; 80])?;
    } else {
        w.write_all(&header)?;
    }
    io::copy(r, w)?;
    require(80 + (size - 80) == size, "Unsupported STL size.")?;
    Ok(())
}

fn ascii_filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    r.rewind()?;
    let mut first = true;
    let mut seen = 0u64;
    let size = r.seek(SeekFrom::End(0))?;
    r.rewind()?;
    while seen < size {
        let mut line = Vec::new();
        let n = (&mut *r).take(1024 * 1024).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        require(line.len() < 1024 * 1024, "STL name is too long.")?;
        let body = trim_newline(&line);
        if first {
            first = false;
            require(body.starts_with(b"solid"), "Unsupported STL.")?;
            if body.len() > 5 && body[5..].iter().any(|b| !b.is_ascii_whitespace()) {
                info.block("STL name", body.len());
                w.write_all(b"solid")?;
                write_ending(&line, w)?;
                continue;
            }
        } else if body.starts_with(b"endsolid")
            && body.len() > 8
            && body[8..].iter().any(|b| !b.is_ascii_whitespace())
        {
            info.block("STL name", body.len());
            w.write_all(b"endsolid")?;
            write_ending(&line, w)?;
            continue;
        }
        w.write_all(&line)?;
    }
    Ok(())
}

fn trim_newline(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r\n")
        .or_else(|| line.strip_suffix(b"\n"))
        .unwrap_or(line)
}

fn write_ending(line: &[u8], w: &mut impl Write) -> io::Result<()> {
    if line.ends_with(b"\r\n") {
        w.write_all(b"\r\n")
    } else if line.ends_with(b"\n") {
        w.write_all(b"\n")
    } else {
        Ok(())
    }
}
