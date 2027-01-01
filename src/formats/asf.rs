// SPDX-License-Identifier: GPL-3.0-only
//! ASF, WMA and WMV description objects. Packets stay at the same offsets.
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;
const HEADER: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const FILE_PROPS: [u8; 16] = [
    0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];
const STREAM_PROPS: [u8; 16] = [
    0x91, 0x07, 0xDC, 0xB7, 0xB7, 0xA9, 0xCF, 0x11, 0x8E, 0xE6, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];
const CONTENT: [u8; 16] = [
    0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
const EXTENDED: [u8; 16] = [
    0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50,
];
const AUDIO: [u8; 16] = [
    0x40, 0x9E, 0x69, 0xF8, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B,
];
const VIDEO: [u8; 16] = [
    0xC0, 0xEF, 0x19, 0xBC, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B,
];

struct Edit {
    at: u64,
    len: u64,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 30 && bytes.starts_with(&HEADER)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((30..=GIB).contains(&size), "Unsupported ASF size.")?;
    let mut head = [0u8; 30];
    read_at(r, 0, &mut head)?;
    require(head.starts_with(&HEADER), "Unsupported ASF.")?;
    require(head[28..30] == [1, 2], "Unsupported ASF header.")?;
    let header_size = u64::from_le_bytes(head[16..24].try_into().unwrap());
    let count = u32::from_le_bytes(head[24..28].try_into().unwrap()) as usize;
    require(
        (30..=16 * 1024 * 1024).contains(&header_size) && header_size <= size && count <= 4096,
        "Unsupported ASF header.",
    )?;
    let mut header = vec![0u8; header_size as usize];
    read_at(r, 0, &mut header)?;
    let mut edits = Vec::new();
    let mut saw_audio = false;
    let mut saw_video = false;
    let mut pos = 30usize;
    let mut seen = 0usize;
    while pos + 24 <= header.len() {
        seen += 1;
        require(seen <= count, "Too many ASF objects.")?;
        let guid = &header[pos..pos + 16];
        let len = u64::from_le_bytes(header[pos + 16..pos + 24].try_into().unwrap()) as usize;
        require(
            len >= 24 && pos + len <= header.len(),
            "Truncated ASF object.",
        )?;
        let body = pos + 24;
        if guid == FILE_PROPS {
            require(len >= 56, "Truncated ASF file properties.")?;
            note(&header, body + 24, 8, &mut edits, info, "ASF time");
        } else if guid == CONTENT {
            blank_content(&header, body, len - 24, &mut edits, info)?;
        } else if guid == EXTENDED {
            blank_extended(&header, body, len - 24, &mut edits, info)?;
        } else if guid == STREAM_PROPS {
            if header[body..].len() >= 16 && header[body..body + 16] == VIDEO {
                saw_video = true;
            } else if header[body..].len() >= 16 && header[body..body + 16] == AUDIO {
                saw_audio = true;
            }
        }
        pos += len;
    }
    require(
        pos == header.len() && seen == count,
        "Truncated ASF header.",
    )?;
    info.format = if saw_video {
        "WMV"
    } else if saw_audio {
        "WMA"
    } else {
        "ASF"
    };
    apply(r, w, size, edits)
}

fn note(data: &[u8], at: usize, len: usize, edits: &mut Vec<Edit>, info: &mut Report, label: &str) {
    if data[at..at + len].iter().any(|b| *b != 0) {
        info.block(label, len);
        edits.push(Edit {
            at: at as u64,
            len: len as u64,
        });
    }
}

fn blank_content(
    data: &[u8],
    body: usize,
    len: usize,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    require(len >= 10, "Truncated ASF description.")?;
    let mut cursor = body + 10;
    for i in 0..5 {
        let n = u16::from_le_bytes([data[body + i * 2], data[body + i * 2 + 1]]) as usize;
        require(cursor + n <= body + len, "Truncated ASF description.")?;
        note(data, cursor, n, edits, info, "ASF description");
        cursor += n;
    }
    require(cursor == body + len, "Truncated ASF description.")?;
    Ok(())
}

fn blank_extended(
    data: &[u8],
    body: usize,
    len: usize,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    require(len >= 2, "Truncated ASF attributes.")?;
    let count = u16::from_le_bytes([data[body], data[body + 1]]) as usize;
    require(count <= 4096, "Too many ASF attributes.")?;
    let mut cursor = body + 2;
    for _ in 0..count {
        require(cursor + 4 <= body + len, "Truncated ASF attribute.")?;
        let name = u16::from_le_bytes([data[cursor], data[cursor + 1]]) as usize;
        cursor += 2 + name;
        require(cursor + 4 <= body + len, "Truncated ASF attribute.")?;
        cursor += 2;
        let value = u16::from_le_bytes([data[cursor], data[cursor + 1]]) as usize;
        cursor += 2;
        require(cursor + value <= body + len, "Truncated ASF attribute.")?;
        note(data, cursor, value, edits, info, "ASF attribute");
        cursor += value;
    }
    require(cursor == body + len, "Truncated ASF attributes.")?;
    Ok(())
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn apply(
    r: &mut (impl Read + Seek),
    w: &mut impl Write,
    size: u64,
    mut edits: Vec<Edit>,
) -> io::Result<()> {
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    for edit in &edits {
        require(
            edit.at >= pos && edit.at + edit.len <= size,
            "Overlapping ASF edit.",
        )?;
        copy_span(r, w, pos, edit.at, &mut buf)?;
        let zeros = [0u8; 8192];
        let mut n = edit.len;
        while n > 0 {
            let k = (n as usize).min(zeros.len());
            w.write_all(&zeros[..k])?;
            n -= k as u64;
        }
        pos = edit.at + edit.len;
    }
    copy_span(r, w, pos, size, &mut buf)
}

fn copy_span(
    r: &mut (impl Read + Seek),
    w: &mut impl Write,
    from: u64,
    to: u64,
    buf: &mut [u8],
) -> io::Result<()> {
    r.seek(SeekFrom::Start(from))?;
    let mut left = to - from;
    while left > 0 {
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}
