// SPDX-License-Identifier: GPL-3.0-only
//! HEIC and AVIF item metadata. Image extents and the `meta` box stay in place.
use super::*;
use std::collections::HashMap;

const MAX_FILE: u64 = 1024 * 1024 * 1024;
const XMP: [u8; 16] = [
    0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf, 0xac,
];

struct Edit {
    at: u64,
    zeros: u64,
    data: Vec<u8>,
}

struct Head {
    pos: u64,
    large: bool,
    kind: [u8; 4],
    payload: u64,
    end: u64,
}

struct Item {
    kind: [u8; 4],
    mime: String,
    protected: bool,
}

struct Extent {
    id: u32,
    method: u8,
    base: u64,
    offset: u64,
    len: u64,
}

struct Job<'a> {
    edits: &'a mut Vec<Edit>,
    info: &'a mut Report,
    boxes: usize,
    idat: Option<u64>,
    iloc: Option<(u64, u64)>,
    iinf: Option<(u64, u64)>,
    pitm: Option<(u64, u64)>,
}

pub(super) fn prefix(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
    if !(16..=4096).contains(&size) {
        return None;
    }
    let brands = &bytes[8..size.min(bytes.len())];
    let hit = |name: &[u8; 4]| brands.windows(4).any(|brand| brand == name);
    if hit(b"avif") || hit(b"avis") {
        Some("AVIF")
    } else if hit(b"heic")
        || hit(b"heix")
        || hit(b"hevc")
        || hit(b"hevx")
        || hit(b"mif1")
        || hit(b"msf1")
    {
        Some("HEIC")
    } else {
        None
    }
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn is_zero(r: &mut (impl Read + Seek), mut at: u64, mut len: u64) -> io::Result<bool> {
    let mut buf = [0u8; 4096];
    while len > 0 {
        let n = (len as usize).min(buf.len());
        read_at(r, at, &mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        at += n as u64;
        len -= n as u64;
    }
    Ok(true)
}

fn read_box(r: &mut (impl Read + Seek), pos: u64, end: u64) -> io::Result<Head> {
    let mut head = [0u8; 8];
    read_at(r, pos, &mut head)?;
    let small = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let kind = [head[4], head[5], head[6], head[7]];
    let large = small == 1;
    let mut header = if large { 16u64 } else { 8 };
    if kind == *b"uuid" {
        header += 16;
    }
    let size = if large {
        let mut wide = [0u8; 8];
        read_at(r, pos + 8, &mut wide)?;
        u64::from_be_bytes(wide)
    } else if small == 0 {
        end - pos
    } else {
        u64::from(small)
    };
    require(size >= header && pos + size <= end, "Truncated HEIF box.")?;
    Ok(Head {
        pos,
        large,
        kind,
        payload: pos + header,
        end: pos + size,
    })
}

fn is_xmp(r: &mut (impl Read + Seek), head: &Head) -> io::Result<bool> {
    if head.kind != *b"uuid" {
        return Ok(false);
    }
    let mut id = [0u8; 16];
    let at = head.payload - 16;
    read_at(r, at, &mut id)?;
    Ok(id == XMP)
}

fn clear_box(r: &mut (impl Read + Seek), head: &Head, job: &mut Job<'_>) -> io::Result<()> {
    let keep = if head.large { 16 } else { 8 };
    let already =
        head.kind == *b"free" && is_zero(r, head.pos + keep, head.end - (head.pos + keep))?;
    if already {
        return Ok(());
    }
    if head.kind != *b"free" {
        job.edits.push(Edit {
            at: head.pos + 4,
            zeros: 0,
            data: b"free".to_vec(),
        });
    }
    let len = head.end - (head.pos + keep);
    if len > 0 && !is_zero(r, head.pos + keep, len)? {
        job.edits.push(Edit {
            at: head.pos + keep,
            zeros: len,
            data: Vec::new(),
        });
    }
    job.info
        .block("HEIF metadata", (head.end - head.pos) as usize);
    Ok(())
}

fn walk(
    r: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    depth: usize,
    job: &mut Job<'_>,
) -> io::Result<()> {
    require(depth <= 16, "HEIF nesting is too deep.")?;
    let mut pos = start;
    while pos + 8 <= end {
        job.boxes += 1;
        require(job.boxes <= 100_000, "Too many HEIF boxes.")?;
        let head = read_box(r, pos, end)?;
        if head.kind == *b"udta" || is_xmp(r, &head)? {
            clear_box(r, &head, job)?;
        } else if head.kind == *b"meta" && depth == 0 {
            require(head.payload + 4 <= head.end, "Truncated HEIF meta.")?;
            walk(r, head.payload + 4, head.end, depth + 1, job)?;
        } else if head.kind == *b"iloc" {
            job.iloc = Some((head.payload, head.end));
        } else if head.kind == *b"iinf" {
            job.iinf = Some((head.payload, head.end));
        } else if head.kind == *b"pitm" {
            job.pitm = Some((head.payload, head.end));
        } else if head.kind == *b"idat" {
            job.idat = Some(head.payload);
        }
        pos = head.end;
    }
    Ok(())
}

fn slurp(r: &mut (impl Read + Seek), start: u64, end: u64) -> io::Result<Vec<u8>> {
    let len = end - start;
    require(len <= 1024 * 1024, "HEIF metadata box is too large.")?;
    let mut data = vec![0u8; len as usize];
    if !data.is_empty() {
        read_at(r, start, &mut data)?;
    }
    Ok(data)
}

fn cstr(data: &[u8], at: &mut usize) -> io::Result<String> {
    let start = *at;
    while *at < data.len() && data[*at] != 0 {
        *at += 1;
        require(*at - start <= 1024, "HEIF string is too long.")?;
    }
    require(*at < data.len(), "Truncated HEIF string.")?;
    let text = String::from_utf8_lossy(&data[start..*at]).into_owned();
    *at += 1;
    Ok(text)
}

fn parse_pitm(data: &[u8]) -> io::Result<u32> {
    require(data.len() >= 6, "Truncated HEIF primary item.")?;
    let version = data[0];
    if version == 0 {
        require(data.len() >= 6, "Truncated HEIF primary item.")?;
        Ok(u16::from_be_bytes([data[4], data[5]]) as u32)
    } else {
        require(data.len() >= 8, "Truncated HEIF primary item.")?;
        Ok(u32::from_be_bytes(data[4..8].try_into().unwrap()))
    }
}

fn parse_infe(data: &[u8]) -> io::Result<(usize, u32, Item)> {
    require(data.len() >= 8, "Truncated HEIF item info.")?;
    let size = u32::from_be_bytes(data[0..4].try_into().unwrap()) as usize;
    require(
        (8..=data.len()).contains(&size) && &data[4..8] == b"infe",
        "Truncated HEIF item info.",
    )?;
    let body = &data[8..size];
    require(body.len() >= 4, "Truncated HEIF item info.")?;
    let version = body[0];
    let mut at = 4usize;
    let (id, protected, kind, mime) = match version {
        0 | 1 => {
            require(at + 4 <= body.len(), "Truncated HEIF item info.")?;
            let id = u16::from_be_bytes([body[at], body[at + 1]]) as u32;
            let prot = u16::from_be_bytes([body[at + 2], body[at + 3]]);
            at += 4;
            let _name = cstr(body, &mut at)?;
            let mime = cstr(body, &mut at)?;
            if version == 1 && at < body.len() {
                let _encoding = cstr(body, &mut at)?;
            }
            (id, prot != 0, *b"mime", mime)
        }
        2 | 3 => {
            let id = if version == 2 {
                require(at + 2 <= body.len(), "Truncated HEIF item info.")?;
                let id = u16::from_be_bytes([body[at], body[at + 1]]) as u32;
                at += 2;
                id
            } else {
                require(at + 4 <= body.len(), "Truncated HEIF item info.")?;
                let id = u32::from_be_bytes(body[at..at + 4].try_into().unwrap());
                at += 4;
                id
            };
            require(at + 6 <= body.len(), "Truncated HEIF item info.")?;
            let prot = u16::from_be_bytes([body[at], body[at + 1]]);
            let mut kind = [0u8; 4];
            kind.copy_from_slice(&body[at + 2..at + 6]);
            at += 6;
            let _name = cstr(body, &mut at)?;
            let mime = if &kind == b"mime" || (&kind == b"uri " && at < body.len()) {
                cstr(body, &mut at)?
            } else {
                String::new()
            };
            (id, prot != 0, kind, mime)
        }
        _ => return Err(invalid("Unsupported HEIF item info.")),
    };
    Ok((
        size,
        id,
        Item {
            kind,
            mime,
            protected,
        },
    ))
}

fn parse_iinf(data: &[u8]) -> io::Result<HashMap<u32, Item>> {
    require(data.len() >= 6, "Truncated HEIF item info.")?;
    let version = data[0];
    let mut at = 4usize;
    let count = if version == 0 {
        require(at + 2 <= data.len(), "Truncated HEIF item info.")?;
        let n = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        at += 2;
        n
    } else {
        require(at + 4 <= data.len(), "Truncated HEIF item info.")?;
        let n = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        n
    };
    require(count <= 100_000, "Too many HEIF items.")?;
    let mut items = HashMap::new();
    for _ in 0..count {
        let (size, id, item) = parse_infe(&data[at..])?;
        items.insert(id, item);
        at += size;
    }
    Ok(items)
}

fn nibbles(byte: u8) -> (u8, u8) {
    (byte >> 4, byte & 0x0F)
}

fn read_int(data: &[u8], at: &mut usize, width: u8) -> io::Result<u64> {
    match width {
        0 => Ok(0),
        4 => {
            require(*at + 4 <= data.len(), "Truncated HEIF locations.")?;
            let value = u32::from_be_bytes(data[*at..*at + 4].try_into().unwrap());
            *at += 4;
            Ok(u64::from(value))
        }
        8 => {
            require(*at + 8 <= data.len(), "Truncated HEIF locations.")?;
            let value = u64::from_be_bytes(data[*at..*at + 8].try_into().unwrap());
            *at += 8;
            Ok(value)
        }
        _ => Err(invalid("Unsupported HEIF location size.")),
    }
}

fn parse_iloc(data: &[u8]) -> io::Result<Vec<Extent>> {
    require(data.len() >= 6, "Truncated HEIF locations.")?;
    let version = data[0];
    require(version <= 2, "Unsupported HEIF locations.")?;
    let mut at = 4usize;
    require(at + 2 <= data.len(), "Truncated HEIF locations.")?;
    let (offset_size, length_size) = nibbles(data[at]);
    let (base_size, mut index_size) = nibbles(data[at + 1]);
    at += 2;
    if version == 0 {
        index_size = 0;
    }
    for width in [offset_size, length_size, base_size, index_size] {
        require(
            matches!(width, 0 | 4 | 8),
            "Unsupported HEIF location size.",
        )?;
    }
    let count = if version < 2 {
        require(at + 2 <= data.len(), "Truncated HEIF locations.")?;
        let n = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        at += 2;
        n
    } else {
        require(at + 4 <= data.len(), "Truncated HEIF locations.")?;
        let n = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        n
    };
    require(count <= 100_000, "Too many HEIF items.")?;
    let mut extents = Vec::new();
    for _ in 0..count {
        let id = if version < 2 {
            require(at + 2 <= data.len(), "Truncated HEIF locations.")?;
            let id = u16::from_be_bytes([data[at], data[at + 1]]) as u32;
            at += 2;
            id
        } else {
            require(at + 4 <= data.len(), "Truncated HEIF locations.")?;
            let id = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
            at += 4;
            id
        };
        let method = if version == 1 || version == 2 {
            require(at + 2 <= data.len(), "Truncated HEIF locations.")?;
            let method = (u16::from_be_bytes([data[at], data[at + 1]]) & 0x0F) as u8;
            at += 2;
            method
        } else {
            0
        };
        let base = read_int(data, &mut at, base_size)?;
        require(at + 2 <= data.len(), "Truncated HEIF locations.")?;
        let extent_count = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
        at += 2;
        require(extent_count <= 4096, "Too many HEIF extents.")?;
        for _ in 0..extent_count {
            if (version == 1 || version == 2) && index_size > 0 {
                let _index = read_int(data, &mut at, index_size)?;
            }
            let offset = read_int(data, &mut at, offset_size)?;
            let len = read_int(data, &mut at, length_size)?;
            extents.push(Extent {
                id,
                method,
                base,
                offset,
                len,
            });
        }
    }
    require(at == data.len(), "Malformed HEIF locations.")?;
    Ok(extents)
}

fn is_metadata(item: &Item) -> bool {
    if &item.kind == b"Exif" || &item.kind == b"xml " {
        return true;
    }
    if &item.kind == b"mime" {
        let mime = item.mime.to_ascii_lowercase();
        if mime.starts_with("image/") || mime.starts_with("video/") {
            return false;
        }
        return mime.contains("xml") || mime.contains("xmp") || mime.contains("rdf");
    }
    false
}

fn zero_extent(
    r: &mut (impl Read + Seek),
    at: u64,
    len: u64,
    file_len: u64,
    job: &mut Job<'_>,
) -> io::Result<()> {
    require(
        at.checked_add(len).is_some_and(|end| end <= file_len),
        "HEIF extent is out of range.",
    )?;
    if len > 0 && !is_zero(r, at, len)? {
        job.edits.push(Edit {
            at,
            zeros: len,
            data: Vec::new(),
        });
        job.info.block("HEIF item", len as usize);
    }
    Ok(())
}

fn apply_items(r: &mut (impl Read + Seek), file_len: u64, job: &mut Job<'_>) -> io::Result<()> {
    let Some((start, end)) = job.iinf else {
        return Ok(());
    };
    let items = parse_iinf(&slurp(r, start, end)?)?;
    let primary = if let Some((start, end)) = job.pitm {
        Some(parse_pitm(&slurp(r, start, end)?)?)
    } else {
        None
    };
    let Some((start, end)) = job.iloc else {
        if items.values().any(is_metadata) {
            return Err(invalid("HEIF metadata item has no location."));
        }
        return Ok(());
    };
    let extents = parse_iloc(&slurp(r, start, end)?)?;
    for extent in extents {
        let Some(item) = items.get(&extent.id) else {
            continue;
        };
        if !is_metadata(item) {
            continue;
        }
        if item.protected {
            return Err(invalid("Protected HEIF metadata cannot be rewritten."));
        }
        if primary == Some(extent.id) {
            continue;
        }
        if extent.len == 0 {
            return Err(invalid("HEIF metadata extent has no length."));
        }
        let origin = match extent.method {
            0 => 0,
            1 => job
                .idat
                .ok_or_else(|| invalid("HEIF item data is missing."))?,
            _ => return Err(invalid("HEIF item offsets are not file offsets.")),
        };
        let at = origin
            .checked_add(extent.base)
            .and_then(|value| value.checked_add(extent.offset))
            .ok_or_else(|| invalid("HEIF extent is out of range."))?;
        zero_extent(r, at, extent.len, file_len, job)?;
    }
    Ok(())
}

fn label(r: &mut (impl Read + Seek)) -> io::Result<&'static str> {
    let mut head = [0u8; 8];
    read_at(r, 0, &mut head)?;
    let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
    require((16..=4096).contains(&size), "Unsupported HEIF header.")?;
    let mut buf = vec![0u8; size];
    read_at(r, 0, &mut buf)?;
    prefix(&buf).ok_or_else(|| invalid("Unsupported HEIF."))
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((16..=MAX_FILE).contains(&size), "Unsupported HEIF size.")?;
    info.format = label(r)?;
    let mut edits = Vec::new();
    {
        let mut job = Job {
            edits: &mut edits,
            info,
            boxes: 0,
            idat: None,
            iloc: None,
            iinf: None,
            pitm: None,
        };
        walk(r, 0, size, 0, &mut job)?;
        apply_items(r, size, &mut job)?;
    }
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    let zeros = [0u8; 8192];
    for edit in &edits {
        require(edit.at >= pos && edit.at <= size, "Overlapping HEIF edit.")?;
        r.seek(SeekFrom::Start(pos))?;
        let mut left = edit.at - pos;
        while left > 0 {
            let n = (left as usize).min(buf.len());
            r.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        if edit.data.is_empty() {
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
