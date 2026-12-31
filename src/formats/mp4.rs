// SPDX-License-Identifier: GPL-3.0-only
//! ISO BMFF metadata. Sample bytes stay at the same offsets.
//! User-data, metadata and XMP boxes become `free` boxes. Track times are zeroed.
use super::*;

const MAX_FILE: u64 = 1024 * 1024 * 1024;
const XMP: [u8; 16] = [
    0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf, 0xac,
];

struct Edit {
    at: u64,
    zeros: u64,
    data: Vec<u8>,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
    if !(16..=4096).contains(&size) {
        return false;
    }
    let end = size.min(bytes.len());
    let brands = &bytes[8..end];
    !brands.windows(4).any(|brand| {
        matches!(
            brand,
            b"heic"
                | b"heix"
                | b"hevc"
                | b"hevx"
                | b"mif1"
                | b"msf1"
                | b"avif"
                | b"avis"
                | b"M4P "
                | b"crx "
        ) || sealed::refused_brand(brand)
    })
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn range_is_zero(r: &mut (impl Read + Seek), at: u64, mut len: u64) -> io::Result<bool> {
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

fn walk(
    r: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    depth: usize,
    boxes: &mut usize,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    require(depth <= 16, "MP4 nesting is too deep.")?;
    let mut pos = start;
    while pos + 8 <= end {
        *boxes += 1;
        require(*boxes <= 100_000, "Too many MP4 boxes.")?;
        let mut head = [0u8; 8];
        read_at(r, pos, &mut head)?;
        let small = u32::from_be_bytes(head[0..4].try_into().unwrap());
        let typ = [head[4], head[5], head[6], head[7]];
        let mut header = if small == 1 { 16u64 } else { 8 };
        if typ == *b"uuid" {
            header += 16;
        }
        let size = if small == 1 {
            let mut wide = [0u8; 8];
            read_at(r, pos + 8, &mut wide)?;
            u64::from_be_bytes(wide)
        } else if small == 0 {
            end - pos
        } else {
            u64::from(small)
        };
        require(size >= header && pos + size <= end, "Truncated MP4 box.")?;
        let payload = pos + header;
        let box_end = pos + size;
        if typ == *b"udta" || typ == *b"meta" || is_xmp(r, pos, header, typ)? {
            clear_box(r, pos, box_end, edits, info)?;
        } else if matches!(&typ, b"mvhd" | b"tkhd" | b"mdhd") {
            clear_times(r, payload, box_end, edits, info)?;
        } else if matches!(
            &typ,
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"moof" | b"traf"
        ) {
            walk(r, payload, box_end, depth + 1, boxes, edits, info)?;
        }
        pos = box_end;
    }
    if pos < end {
        require(range_is_zero(r, pos, end - pos)?, "Truncated MP4 box.")?;
    }
    Ok(())
}

fn is_xmp(r: &mut (impl Read + Seek), pos: u64, header: u64, typ: [u8; 4]) -> io::Result<bool> {
    if typ != *b"uuid" || header < 24 {
        return Ok(false);
    }
    let mut id = [0u8; 16];
    read_at(r, pos + header - 16, &mut id)?;
    Ok(id == XMP)
}

fn clear_box(
    r: &mut (impl Read + Seek),
    pos: u64,
    box_end: u64,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    let mut kind = [0u8; 4];
    read_at(r, pos + 4, &mut kind)?;
    let keep = if u32::from_be_bytes({
        let mut s = [0u8; 4];
        read_at(r, pos, &mut s)?;
        s
    }) == 1
    {
        16
    } else {
        8
    };
    let already = kind == *b"free" && range_is_zero(r, pos + keep, box_end - (pos + keep))?;
    if already {
        return Ok(());
    }
    if kind != *b"free" {
        edits.push(Edit {
            at: pos + 4,
            zeros: 0,
            data: b"free".to_vec(),
        });
    }
    let len = box_end - (pos + keep);
    if len > 0 && !range_is_zero(r, pos + keep, len)? {
        edits.push(Edit {
            at: pos + keep,
            zeros: len,
            data: Vec::new(),
        });
    }
    info.block("MP4 metadata", (box_end - pos) as usize);
    Ok(())
}

fn clear_times(
    r: &mut (impl Read + Seek),
    payload: u64,
    box_end: u64,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    let mut version = [0u8; 1];
    read_at(r, payload, &mut version)?;
    let (first, second, n) = match version[0] {
        0 => (4u64, 8u64, 4u64),
        1 => (4, 12, 8),
        _ => return Err(invalid("Unsupported MP4 time field.")),
    };
    require(payload + second + n <= box_end, "Truncated MP4 time.")?;
    for at in [payload + first, payload + second] {
        let mut buf = vec![0u8; n as usize];
        read_at(r, at, &mut buf)?;
        if buf.iter().any(|b| *b != 0) {
            edits.push(Edit {
                at,
                zeros: n,
                data: Vec::new(),
            });
            info.block("MP4 time", n as usize);
        }
    }
    Ok(())
}

fn copy_span(r: &mut (impl Read + Seek), w: &mut impl Write, from: u64, to: u64) -> io::Result<()> {
    require(to >= from, "Bad MP4 edit.")?;
    r.seek(SeekFrom::Start(from))?;
    let mut left = to - from;
    let mut buf = [0u8; 8192];
    while left > 0 {
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

fn label(r: &mut (impl Read + Seek)) -> io::Result<&'static str> {
    let mut head = [0u8; 8];
    read_at(r, 0, &mut head)?;
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    require((16..=4096).contains(&size), "Unsupported MP4 header.")?;
    let mut brands = vec![0u8; size - 8];
    read_at(r, 8, &mut brands)?;
    let mut saw_mov = false;
    let mut saw_m4a = false;
    let mut at = 0usize;
    while at + 4 <= brands.len() {
        if at == 4 {
            at = 8;
            continue;
        }
        match &brands[at..at + 4] {
            b"qt  " => saw_mov = true,
            b"M4A " | b"M4B " => saw_m4a = true,
            _ => {}
        }
        at += 4;
    }
    Ok(if saw_mov {
        "MOV"
    } else if saw_m4a {
        "M4A"
    } else {
        "MP4"
    })
}

fn write_zeros(w: &mut impl Write, mut n: u64) -> io::Result<()> {
    let buf = [0u8; 8192];
    while n > 0 {
        let k = (n as usize).min(buf.len());
        w.write_all(&buf[..k])?;
        n -= k as u64;
    }
    Ok(())
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((16..=MAX_FILE).contains(&size), "Unsupported MP4 size.")?;
    info.format = label(r)?;
    let mut edits = Vec::new();
    let mut boxes = 0usize;
    walk(r, 0, size, 0, &mut boxes, &mut edits, info)?;
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    for edit in &edits {
        require(edit.at >= pos && edit.at <= size, "Overlapping MP4 edit.")?;
        copy_span(r, w, pos, edit.at)?;
        if edit.data.is_empty() {
            write_zeros(w, edit.zeros)?;
            pos = edit.at + edit.zeros;
        } else {
            w.write_all(&edit.data)?;
            pos = edit.at + edit.data.len() as u64;
        }
    }
    copy_span(r, w, pos, size)?;
    Ok(())
}
