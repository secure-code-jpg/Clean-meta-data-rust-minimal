// SPDX-License-Identifier: GPL-3.0-only
//! JPEG XL boxes. The codestream stays at the same offsets.
use super::*;

const MAX_FILE: u64 = 1024 * 1024 * 1024;
const CONTAINER: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

struct Edit {
    at: u64,
    zeros: u64,
    data: Vec<u8>,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(&CONTAINER) || bytes.starts_with(&[0xFF, 0x0A])
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn is_zero(r: &mut (impl Read + Seek), at: u64, mut len: u64) -> io::Result<bool> {
    r.seek(SeekFrom::Start(at))?;
    let mut buf = [0u8; 4096];
    while len > 0 {
        let n = (len as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        len -= n as u64;
    }
    Ok(true)
}

fn metadata_type(kind: &[u8]) -> bool {
    matches!(kind, b"Exif" | b"xml " | b"jumb")
}

fn walk(
    r: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    boxes: &mut usize,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    let mut pos = start;
    while pos + 8 <= end {
        *boxes += 1;
        require(*boxes <= 100_000, "Too many JPEG XL boxes.")?;
        let mut head = [0u8; 8];
        read_at(r, pos, &mut head)?;
        let small = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        let (size, header) = if small == 1 {
            let mut wide = [0u8; 8];
            read_at(r, pos + 8, &mut wide)?;
            (u64::from_be_bytes(wide), 16u64)
        } else if small == 0 {
            (end - pos, 8)
        } else {
            (u64::from(small), 8)
        };
        require(
            size >= header && pos + size <= end,
            "Truncated JPEG XL box.",
        )?;
        let mut wipe = metadata_type(&kind);
        if &kind == b"brob" && size >= header + 4 {
            let mut inner = [0u8; 4];
            read_at(r, pos + header, &mut inner)?;
            wipe = metadata_type(&inner);
        }
        if wipe {
            let already = &kind == b"free" && is_zero(r, pos + header, size - header)?;
            if !already {
                if &kind != b"free" {
                    edits.push(Edit {
                        at: pos + 4,
                        zeros: 0,
                        data: b"free".to_vec(),
                    });
                }
                if size > header && !is_zero(r, pos + header, size - header)? {
                    edits.push(Edit {
                        at: pos + header,
                        zeros: size - header,
                        data: Vec::new(),
                    });
                }
                info.block("JPEG XL metadata", size as usize);
            }
        }
        pos += size;
    }
    Ok(())
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((2..=MAX_FILE).contains(&size), "Unsupported JPEG XL size.")?;
    info.format = "JXL";
    let mut magic = [0u8; 12];
    let n = magic.len().min(size as usize);
    read_at(r, 0, &mut magic[..n])?;
    if magic[..n] != CONTAINER[..n] {
        require(magic.starts_with(&[0xFF, 0x0A]), "Unsupported JPEG XL.")?;
        r.rewind()?;
        io::copy(r, w)?;
        return Ok(());
    }
    let mut edits = Vec::new();
    let mut boxes = 0usize;
    walk(r, 0, size, &mut boxes, &mut edits, info)?;
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    for edit in &edits {
        require(edit.at >= pos, "Overlapping JPEG XL edit.")?;
        r.seek(SeekFrom::Start(pos))?;
        let mut left = edit.at - pos;
        while left > 0 {
            let n = (left as usize).min(buf.len());
            r.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        if edit.data.is_empty() {
            let zeros = [0u8; 8192];
            let mut n = edit.zeros;
            while n > 0 {
                let k = (n as usize).min(zeros.len());
                w.write_all(&zeros[..k])?;
                n -= k as u64;
            }
            pos = edit.at + edit.zeros;
        } else {
            w.write_all(&edit.data)?;
            pos = edit.at + edit.data.len() as u64;
        }
    }
    r.seek(SeekFrom::Start(pos))?;
    io::copy(r, w)?;
    Ok(())
}
