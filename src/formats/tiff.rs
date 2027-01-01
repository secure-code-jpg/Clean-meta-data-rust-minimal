// SPDX-License-Identifier: GPL-3.0-only
//! TIFF and DNG identifying tags. Pixel offsets stay where they are.
use super::*;
use std::collections::HashSet;

const MAX_FILE: u64 = 512 * 1024 * 1024;
const EXIF_IFD: u16 = 34665;
const GPS_IFD: u16 = 34853;
const DNG_VERSION: u16 = 50706;

struct Edit {
    at: u64,
    len: u64,
}

struct Reader<'a, R> {
    file: &'a mut R,
    le: bool,
}

impl<R: Read + Seek> Reader<'_, R> {
    fn at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(at))?;
        self.file.read_exact(buf)
    }

    fn u16(&mut self, at: u64) -> io::Result<u16> {
        let mut b = [0u8; 2];
        self.at(at, &mut b)?;
        Ok(if self.le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(&mut self, at: u64) -> io::Result<u32> {
        let mut b = [0u8; 4];
        self.at(at, &mut b)?;
        Ok(if self.le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
}

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if !header_ok(bytes) {
        return None;
    }
    if bytes.len() >= 10 && &bytes[8..10] == b"CR" {
        return Some("CR2");
    }
    if bytes.starts_with(b"IIRO") || bytes.starts_with(b"IIRS") || bytes.starts_with(b"MMOR") {
        return Some("ORF");
    }
    if bytes.starts_with(b"IIU\0") {
        return Some("RW2");
    }
    let head = &bytes[..bytes.len().min(1024)];
    if head.windows(5).any(|w| w == b"NIKON") {
        return Some("NEF");
    }
    if head.windows(4).any(|w| w == b"SONY") {
        return Some("ARW");
    }
    if head.windows(6).any(|w| w == b"PENTAX") {
        return Some("PEF");
    }
    if head.windows(7).any(|w| w == b"SAMSUNG") {
        return Some("SRW");
    }
    Some("TIFF")
}

fn header_ok(magic: &[u8]) -> bool {
    if magic.len() < 8 || magic[4..8] == [0, 0, 0, 0] {
        return false;
    }
    let ver = &magic[2..4];
    if magic.starts_with(b"II") {
        ver == [42, 0] || ver == b"RO" || ver == b"RS" || ver == b"U\0"
    } else if magic.starts_with(b"MM") {
        ver == [0, 42] || ver == b"OR"
    } else {
        false
    }
}

fn unit(kind: u16) -> Option<u64> {
    Some(match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

fn identifying(tag: u16, gps: bool) -> bool {
    gps || matches!(
        tag,
        270 | 271
            | 272
            | 305
            | 306
            | 315
            | 316
            | 33432
            | 700
            | 33723
            | 34377
            | 36867
            | 36868
            | 37500
            | 37510
            | 42016
            | 42032
            | 42033
            | 42035
            | 42036
            | 42037
    )
}

#[allow(clippy::too_many_arguments)]
fn walk_ifd(
    rd: &mut Reader<'_, impl Read + Seek>,
    start: u64,
    gps: bool,
    file_len: u64,
    seen: &mut HashSet<u64>,
    edits: &mut Vec<Edit>,
    info: &mut Report,
    dng: &mut bool,
) -> io::Result<()> {
    require(seen.insert(start), "TIFF directories loop.")?;
    require(seen.len() <= 64, "Too many TIFF directories.")?;
    let count = rd.u16(start)? as u64;
    require(count <= 4096, "TIFF directory is too large.")?;
    let mut nested = Vec::new();
    for i in 0..count {
        let entry = start + 2 + i * 12;
        require(entry + 12 <= file_len, "Truncated TIFF directory.")?;
        let tag = rd.u16(entry)?;
        let kind = rd.u16(entry + 2)?;
        let n = u64::from(rd.u32(entry + 4)?);
        if tag == DNG_VERSION {
            *dng = true;
        }
        if tag == EXIF_IFD || tag == GPS_IFD {
            let off = u64::from(rd.u32(entry + 8)?);
            nested.push((off, tag == GPS_IFD));
            continue;
        }
        let group = match tag {
            700 | 33723 | 34377 if !gps => Category::Xmp,
            _ => Category::Exif,
        };
        if !identifying(tag, gps) || !info.policy.enabled(group) {
            continue;
        }
        let Some(width) = unit(kind) else {
            continue;
        };
        let bytes = width.saturating_mul(n);
        if bytes == 0 {
            continue;
        }
        require(bytes <= 8 * 1024 * 1024, "TIFF metadata is too large.")?;
        let (at, len) = if bytes <= 4 {
            (entry + 8, bytes)
        } else {
            (u64::from(rd.u32(entry + 8)?), bytes)
        };
        require(
            at.saturating_add(len) <= file_len,
            "TIFF value is out of range.",
        )?;
        let mut probe = vec![0u8; len.min(64) as usize];
        rd.at(at, &mut probe)?;
        if probe.iter().all(|b| *b == 0) && (len <= 64 || range_zero(rd, at, len)?) {
            continue;
        }
        let label = if gps { "GPS" } else { "TIFF tag" };
        info.block(label, len as usize);
        if info.capturing() && len <= 1024 && !gps {
            let mut buf = vec![0u8; len as usize];
            rd.at(at, &mut buf)?;
            info.text(label, &buf);
        }
        edits.push(Edit { at, len });
    }
    for (off, child_gps) in nested {
        require(off + 2 <= file_len, "TIFF subdirectory is out of range.")?;
        walk_ifd(rd, off, child_gps, file_len, seen, edits, info, dng)?;
    }
    let next = rd.u32(start + 2 + count * 12)?;
    if next != 0 && !gps {
        walk_ifd(rd, u64::from(next), false, file_len, seen, edits, info, dng)?;
    }
    Ok(())
}

fn range_zero(rd: &mut Reader<'_, impl Read + Seek>, at: u64, mut len: u64) -> io::Result<bool> {
    let mut buf = [0u8; 4096];
    let mut pos = at;
    while len > 0 {
        let n = (len as usize).min(buf.len());
        rd.at(pos, &mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        pos += n as u64;
        len -= n as u64;
    }
    Ok(true)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=MAX_FILE).contains(&size), "Unsupported TIFF size.")?;
    let mut magic = [0u8; 8];
    let hinted = info.format;
    r.rewind()?;
    r.read_exact(&mut magic)?;
    require(header_ok(&magic), "Unsupported TIFF.")?;
    let le = magic.starts_with(b"II");
    let mut rd = Reader { file: r, le };
    let ifd = u64::from(if le {
        u32::from_le_bytes(magic[4..8].try_into().unwrap())
    } else {
        u32::from_be_bytes(magic[4..8].try_into().unwrap())
    });
    let mut edits = Vec::new();
    let mut dng = false;
    walk_ifd(
        &mut rd,
        ifd,
        false,
        size,
        &mut HashSet::new(),
        &mut edits,
        info,
        &mut dng,
    )?;
    info.format = match hinted {
        "CR2" | "NEF" | "ARW" | "ORF" | "RW2" | "PEF" | "SRW" => hinted,
        _ if dng => "DNG",
        _ => "TIFF",
    };
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    let zeros = [0u8; 8192];
    for edit in &edits {
        require(edit.at >= pos, "Overlapping TIFF edit.")?;
        rd.file.seek(SeekFrom::Start(pos))?;
        let mut left = edit.at - pos;
        while left > 0 {
            let n = (left as usize).min(buf.len());
            rd.file.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        let mut n = edit.len;
        while n > 0 {
            let k = (n as usize).min(zeros.len());
            w.write_all(&zeros[..k])?;
            n -= k as u64;
        }
        pos = edit.at + edit.len;
    }
    rd.file.seek(SeekFrom::Start(pos))?;
    io::copy(rd.file, w)?;
    Ok(())
}
