// SPDX-License-Identifier: GPL-3.0-only
//! ISO BMFF metadata. Sample bytes stay at the same offsets.
//! User-data, metadata and XMP boxes become `free` boxes. Track times are zeroed.
use super::*;

use boxes::Edit;

const MAX_FILE: u64 = 1024 * 1024 * 1024;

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
    while pos < end {
        *boxes += 1;
        require(*boxes <= 100_000, "Too many MP4 boxes.")?;
        let head = boxes::Header::read(r, pos, end)?;
        let cr3 = info.format == "CR3";
        if &head.kind == b"udta" || (!cr3 && &head.kind == b"meta") || head.is_xmp(r)? {
            let label = if cr3 { "CR3 metadata" } else { "MP4 metadata" };
            head.clear(edits, info, label);
        } else if matches!(&head.kind, b"mvhd" | b"tkhd" | b"mdhd") {
            clear_times(r, head.payload, head.end, edits, info)?;
        } else if matches!(&head.kind, b"moov" | b"trak" | b"mdia" | b"minf" | b"edts")
            || (!cr3 && matches!(&head.kind, b"stbl" | b"moof" | b"traf"))
        {
            walk(r, head.payload, head.end, depth + 1, boxes, edits, info)?;
        }
        pos = head.end;
    }
    Ok(())
}

fn clear_times(
    r: &mut (impl Read + Seek),
    payload: u64,
    box_end: u64,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    require(box_end - payload >= 12, "Truncated movie times.")?;
    r.seek(SeekFrom::Start(payload))?;
    let flags = take::<4>(r)?;
    let n = match flags[0] {
        0 => 4,
        1 => 8,
        _ => return Err(invalid("Unsupported movie time field.")),
    };
    require(box_end - payload >= 4 + 2 * n, "Truncated movie times.")?;
    let mut buf = [0; 8];
    for (at, label) in [
        (payload + 4, "Creation time"),
        (payload + 4 + n, "Modification time"),
    ] {
        let bytes = &mut buf[..n as usize];
        r.read_exact(bytes)?;
        if bytes.iter().any(|b| *b != 0) {
            edits.push(Edit::zero(at, n));
            info.block(label, n as usize);
        }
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
    let mut audiobook = false;
    let mut at = 0usize;
    while at + 4 <= brands.len() {
        if at == 4 {
            at = 8;
            continue;
        }
        match &brands[at..at + 4] {
            b"qt  " => saw_mov = true,
            b"M4A " => saw_m4a = true,
            b"M4B " => audiobook = true,
            _ => {}
        }
        at += 4;
    }
    Ok(if saw_mov {
        "MOV"
    } else if audiobook {
        "M4B"
    } else if saw_m4a {
        "M4A"
    } else {
        "MP4"
    })
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((16..=MAX_FILE).contains(&size), "Unsupported MP4 size.")?;
    if info.format != "CR3" {
        info.format = label(r)?;
    }
    let mut edits = Vec::new();
    let mut boxes = 0usize;
    walk(r, 0, size, 0, &mut boxes, &mut edits, info)?;
    boxes::apply(r, w, size, edits, info.preview)
}
