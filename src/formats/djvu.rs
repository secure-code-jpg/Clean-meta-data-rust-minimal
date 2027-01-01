// SPDX-License-Identifier: GPL-3.0-only
//! DjVu annotation metadata. Page chunks stay at the same offsets.
//! BZZ-compressed annotations are kept; this cleaner only rewrites plain text chunks.
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;
const KEYS: &[&[u8]] = &[
    b"Author",
    b"Creator",
    b"Producer",
    b"CreationDate",
    b"ModDate",
    b"Contributor",
    b"Email",
];

struct Edit {
    at: u64,
    len: u64,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 16
        && bytes.starts_with(b"AT&TFORM")
        && matches!(&bytes[12..16], b"DJVU" | b"DJVM" | b"DJVI" | b"THUM")
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((16..=GIB).contains(&size), "Unsupported DjVu size.")?;
    let mut head = [0u8; 16];
    read_at(r, 0, &mut head)?;
    require(prefix(&head), "Unsupported DjVu.")?;
    let form = u32::from_be_bytes(head[8..12].try_into().unwrap()) as u64;
    require(form + 12 == size, "Truncated DjVu form.")?;
    info.format = "DjVu";
    let mut edits = Vec::new();
    let mut pos = 16u64;
    while pos + 8 <= size {
        let mut chunk = [0u8; 8];
        read_at(r, pos, &mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let len = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        require(
            len <= 8 * 1024 * 1024 && pos + 8 + len <= size,
            "DjVu chunk is too large.",
        )?;
        if &id == b"ANTa" || &id == b"TXTa" {
            let mut data = vec![0u8; len as usize];
            if len > 0 {
                read_at(r, pos + 8, &mut data)?;
            }
            blank_meta(&data, pos + 8, &mut edits, info);
        }
        pos += 8 + len + (len & 1);
    }
    require(pos == size, "Truncated DjVu chunk.")?;
    apply(r, w, size, edits)
}

fn blank_meta(data: &[u8], base: u64, edits: &mut Vec<Edit>, info: &mut Report) {
    let mut i = 0;
    while i < data.len() {
        let Some(key) = KEYS.iter().find(|key| {
            let start = i + 1;
            start + key.len() <= data.len()
                && data.get(i) == Some(&b'(')
                && data[start..start + key.len()].eq_ignore_ascii_case(key)
        }) else {
            i += 1;
            continue;
        };
        let mut j = i + 1 + key.len();
        while j < data.len() && data[j].is_ascii_whitespace() {
            j += 1;
        }
        if data.get(j) != Some(&b'"') {
            i += 1;
            continue;
        }
        let start = j + 1;
        let mut k = start;
        while k < data.len() && data[k] != b'"' {
            k += 1;
        }
        if k >= data.len() {
            break;
        }
        if data[start..k].iter().any(|b| *b != b' ') {
            info.block("DjVu metadata", k - start);
            edits.push(Edit {
                at: base + start as u64,
                len: (k - start) as u64,
            });
        }
        i = k + 1;
    }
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
            "Overlapping DjVu edit.",
        )?;
        copy_span(r, w, pos, edit.at, &mut buf)?;
        let spaces = [b' '; 8192];
        let mut n = edit.len;
        while n > 0 {
            let k = (n as usize).min(spaces.len());
            w.write_all(&spaces[..k])?;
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
