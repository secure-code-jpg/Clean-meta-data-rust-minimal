// SPDX-License-Identifier: GPL-3.0-only
//! Matroska and WebM tags. Clusters are copied. Edited parents get a new CRC-32.
use super::*;
use crc32fast::Hasher;

const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;
const EBML: u64 = 0x1A45DFA3;
const DOCTYPE: u64 = 0x4282;
const SEGMENT: u64 = 0x18538067;
const INFO: u64 = 0x1549A966;
const TITLE: u64 = 0x7BA9;
const MUXING: u64 = 0x4D80;
const WRITING: u64 = 0x5741;
const DATE: u64 = 0x4461;
const TAGS: u64 = 0x1254C367;
const TAG: u64 = 0x7373;
const SIMPLE: u64 = 0x67C8;
const TAGSTRING: u64 = 0x4487;
const TAGBINARY: u64 = 0x4485;
const TARGETS: u64 = 0x63C0;
const TRACKS: u64 = 0x1654AE6B;
const TRACK: u64 = 0xAE;
const NAME: u64 = 0x536E;
const ATTACHMENTS: u64 = 0x1941A469;
const ATTACHED: u64 = 0x61A7;
const FILENAME: u64 = 0x466E;
const FILEDESC: u64 = 0x467E;
const FILEDATA: u64 = 0x465C;
const CHAPTERS: u64 = 0x1043A770;
const EDITION: u64 = 0x45B9;
const ATOM: u64 = 0xB6;
const DISPLAY: u64 = 0x80;
const CHAPSTRING: u64 = 0x85;
const CLUSTER: u64 = 0x1F43B675;
const CRC: u64 = 0xBF;

enum Paint {
    Zero,
    Space,
    Bytes(Vec<u8>),
}

struct Edit {
    at: u64,
    len: u64,
    paint: Paint,
}

struct State<'a> {
    edits: &'a mut Vec<Edit>,
    info: &'a mut Report,
    format: &'static str,
    elements: usize,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn vint_len(first: u8) -> io::Result<usize> {
    let zeros = first.leading_zeros() as usize;
    require(zeros < 8, "Invalid EBML integer.")?;
    Ok(zeros + 1)
}

fn read_id(r: &mut (impl Read + Seek), at: u64) -> io::Result<(u64, usize)> {
    let mut first = [0u8; 1];
    read_at(r, at, &mut first)?;
    let len = vint_len(first[0])?;
    require(len <= 4, "EBML id is too wide.")?;
    let mut buf = [0u8; 4];
    read_at(r, at, &mut buf[..len])?;
    let mut id = 0u64;
    for byte in &buf[..len] {
        id = (id << 8) | u64::from(*byte);
    }
    Ok((id, len))
}

fn read_size(r: &mut (impl Read + Seek), at: u64) -> io::Result<(u64, usize, bool)> {
    let mut first = [0u8; 1];
    read_at(r, at, &mut first)?;
    let len = vint_len(first[0])?;
    require(len <= 8, "EBML size is too wide.")?;
    let mut buf = [0u8; 8];
    read_at(r, at, &mut buf[..len])?;
    let mut raw = 0u64;
    for byte in &buf[..len] {
        raw = (raw << 8) | u64::from(*byte);
    }
    let marker = 1u64 << (7 * len);
    let value = raw & (marker - 1);
    Ok((value, len, value == marker - 1))
}

fn is_master(id: u64) -> bool {
    matches!(
        id,
        EBML | SEGMENT
            | INFO
            | TAGS
            | TAG
            | SIMPLE
            | TARGETS
            | TRACKS
            | TRACK
            | ATTACHMENTS
            | ATTACHED
            | CHAPTERS
            | EDITION
            | ATOM
            | DISPLAY
    )
}

fn is_zero(r: &mut (impl Read + Seek), at: u64, mut len: u64) -> io::Result<bool> {
    let mut buf = [0u8; 4096];
    let mut pos = at;
    while len > 0 {
        let n = (len as usize).min(buf.len());
        read_at(r, pos, &mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        pos += n as u64;
        len -= n as u64;
    }
    Ok(true)
}

fn blank_text(
    r: &mut (impl Read + Seek),
    at: u64,
    len: u64,
    key: &str,
    state: &mut State<'_>,
) -> io::Result<()> {
    require(len <= 1024 * 1024, "EBML string is too large.")?;
    let mut buf = vec![0u8; len as usize];
    if len > 0 {
        read_at(r, at, &mut buf)?;
    }
    if buf.iter().all(|b| *b == 0 || *b == b' ') {
        return Ok(());
    }
    state.info.block(key, len as usize);
    state.info.text(key, &buf);
    state.edits.push(Edit {
        at,
        len,
        paint: Paint::Space,
    });
    Ok(())
}

fn zero_span(
    r: &mut (impl Read + Seek),
    at: u64,
    len: u64,
    key: &str,
    state: &mut State<'_>,
) -> io::Result<()> {
    if len == 0 || is_zero(r, at, len)? {
        return Ok(());
    }
    state.info.block(key, len as usize);
    state.edits.push(Edit {
        at,
        len,
        paint: Paint::Zero,
    });
    Ok(())
}

fn hash_fill(hasher: &mut Hasher, byte: u8, mut len: u64) {
    let buf = [byte; 8192];
    while len > 0 {
        let n = (len as usize).min(buf.len());
        hasher.update(&buf[..n]);
        len -= n as u64;
    }
}

fn hash_copy(
    r: &mut (impl Read + Seek),
    hasher: &mut Hasher,
    mut from: u64,
    to: u64,
) -> io::Result<()> {
    let mut buf = [0u8; 8192];
    while from < to {
        let n = ((to - from) as usize).min(buf.len());
        read_at(r, from, &mut buf[..n])?;
        hasher.update(&buf[..n]);
        from += n as u64;
    }
    Ok(())
}

fn hash_range(r: &mut (impl Read + Seek), start: u64, end: u64, edits: &[Edit]) -> io::Result<u32> {
    let mut hasher = Hasher::new();
    let mut pos = start;
    for edit in edits {
        if edit.at + edit.len <= start || edit.at >= end {
            continue;
        }
        let from = edit.at.max(start);
        let to = (edit.at + edit.len).min(end);
        hash_copy(r, &mut hasher, pos, from)?;
        match &edit.paint {
            Paint::Zero => hash_fill(&mut hasher, 0, to - from),
            Paint::Space => hash_fill(&mut hasher, b' ', to - from),
            Paint::Bytes(data) => {
                let off = (from - edit.at) as usize;
                let n = (to - from) as usize;
                hasher.update(&data[off..off + n]);
            }
        }
        pos = to;
    }
    hash_copy(r, &mut hasher, pos, end)?;
    Ok(hasher.finalize())
}

fn first_crc(
    r: &mut (impl Read + Seek),
    data: u64,
    data_end: u64,
) -> io::Result<Option<(u64, u64)>> {
    if data + 2 > data_end {
        return Ok(None);
    }
    let (id, id_len) = read_id(r, data)?;
    if id != CRC {
        return Ok(None);
    }
    let (size, size_len, unknown) = read_size(r, data + id_len as u64)?;
    require(!unknown && size == 4, "Unsupported EBML checksum.")?;
    let value_at = data + (id_len + size_len) as u64;
    let cover = value_at + 4;
    require(cover <= data_end, "Truncated EBML checksum.")?;
    Ok(Some((value_at, cover)))
}

fn walk(
    r: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    depth: usize,
    state: &mut State<'_>,
) -> io::Result<()> {
    require(depth <= 16, "EBML nesting is too deep.")?;
    let mut pos = start;
    while pos < end {
        state.elements += 1;
        require(state.elements <= 1_000_000, "Too many EBML elements.")?;
        require(pos + 2 <= end, "Truncated EBML element.")?;
        let (id, id_len) = read_id(r, pos)?;
        let (size, size_len, unknown) = read_size(r, pos + id_len as u64)?;
        if unknown && id != SEGMENT && id != CLUSTER {
            return Err(invalid("EBML element has no size."));
        }
        let header = (id_len + size_len) as u64;
        let data = pos + header;
        let data_end = if unknown {
            end
        } else {
            data.checked_add(size)
                .filter(|value| *value <= end)
                .ok_or_else(|| invalid("Truncated EBML element."))?
        };
        require(data <= data_end, "Truncated EBML element.")?;
        if id == CLUSTER {
            pos = data_end;
            continue;
        }
        if id == DOCTYPE {
            require(!unknown && size <= 64, "Unsupported EBML document type.")?;
            let mut buf = vec![0u8; size as usize];
            if size > 0 {
                read_at(r, data, &mut buf)?;
            }
            let name = String::from_utf8_lossy(&buf)
                .trim_matches('\0')
                .to_ascii_lowercase();
            if name == "webm" {
                state.format = "WebM";
            }
        } else if is_master(id) {
            let crc = first_crc(r, data, data_end)?;
            let child = crc.map(|(_, cover)| cover).unwrap_or(data);
            let before = state.edits.len();
            walk(r, child, data_end, depth + 1, state)?;
            if let Some((value_at, cover)) = crc {
                if !state.info.preview && state.edits.len() > before {
                    state.edits[before..].sort_unstable_by_key(|edit| edit.at);
                    let sum = hash_range(r, cover, data_end, &state.edits[before..])?;
                    // EBML CRC-32 uses little-endian storage (RFC 8794, section 11.3.1).
                    let bytes = sum.to_le_bytes();
                    let mut current = [0u8; 4];
                    read_at(r, value_at, &mut current)?;
                    if current != bytes {
                        state.edits.push(Edit {
                            at: value_at,
                            len: 4,
                            paint: Paint::Bytes(bytes.to_vec()),
                        });
                    }
                }
            }
        } else {
            let len = data_end - data;
            match id {
                TITLE | MUXING | WRITING | NAME | TAGSTRING | FILENAME | FILEDESC | CHAPSTRING => {
                    blank_text(r, data, len, "Matroska tag", state)?;
                }
                DATE => {
                    require(len == 8, "Unsupported EBML date.")?;
                    zero_span(r, data, len, "Matroska date", state)?;
                }
                TAGBINARY | FILEDATA => zero_span(r, data, len, "Matroska binary", state)?,
                _ => {}
            }
        }
        pos = data_end;
    }
    Ok(())
}

fn paint(w: &mut impl Write, edit: &Edit) -> io::Result<()> {
    match &edit.paint {
        Paint::Bytes(data) => w.write_all(data),
        Paint::Zero | Paint::Space => {
            let byte = if matches!(edit.paint, Paint::Space) {
                b' '
            } else {
                0
            };
            let buf = [byte; 8192];
            let mut left = edit.len;
            while left > 0 {
                let n = (left as usize).min(buf.len());
                w.write_all(&buf[..n])?;
                left -= n as u64;
            }
            Ok(())
        }
    }
}

fn copy_span(r: &mut (impl Read + Seek), w: &mut impl Write, from: u64, to: u64) -> io::Result<()> {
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

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=MAX_FILE).contains(&size), "Unsupported Matroska size.")?;
    info.format = "MKV";
    let mut edits = Vec::new();
    let format = {
        let mut state = State {
            edits: &mut edits,
            info,
            format: "MKV",
            elements: 0,
        };
        walk(r, 0, size, 0, &mut state)?;
        state.format
    };
    info.format = format;
    if info.preview {
        // The walker has already validated the element hierarchy. Neither
        // cluster bytes nor replacement CRCs are needed to list the tags.
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    edits.sort_unstable_by_key(|edit| edit.at);
    let mut pos = 0u64;
    for edit in &edits {
        require(
            edit.at >= pos && edit.at + edit.len <= size,
            "Overlapping EBML edit.",
        )?;
        copy_span(r, w, pos, edit.at)?;
        paint(w, edit)?;
        pos = edit.at + edit.len;
    }
    copy_span(r, w, pos, size)?;
    Ok(())
}
