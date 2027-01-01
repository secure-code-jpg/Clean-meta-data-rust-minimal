// SPDX-License-Identifier: GPL-3.0-only
//! Single-part scanline OpenEXR. Clear selected attributes in place to keep
//! offsets, channel lists, rendering attributes and compressed chunks intact.
use super::*;

const MAX_HEADER: u64 = 4 * 1024 * 1024;

fn name(r: &mut impl Read, max: usize) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    loop {
        let b = byte(r)?;
        if b == 0 {
            return Ok(buf);
        }
        require(buf.len() < max, "OpenEXR attribute name too long.")?;
        buf.push(b);
    }
}

fn text(key: &[u8]) -> bool {
    matches!(
        key,
        b"owner"
            | b"comments"
            | b"capDate"
            | b"software"
            | b"writer"
            | b"artist"
            | b"creator"
            | b"copyright"
            | b"cameraMake"
            | b"cameraModel"
            | b"cameraSerialNumber"
            | b"lensSerialNumber"
    )
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(size <= 1024 * 1024 * 1024, "OpenEXR file too large.")?;
    r.seek(SeekFrom::Start(4))?;
    let version = u32::from_le_bytes(take(r)?);
    require(
        version == 2 || version == 0x402,
        "Expected single-part scanline OpenEXR.",
    )?;
    let limit = if version == 2 { 31 } else { 255 };
    let mut edits = Vec::new();
    let mut keys = std::collections::BTreeSet::new();
    let mut channels = false;
    let mut height = 0;
    let mut lines = 0;
    loop {
        let key = name(r, limit)?;
        if key.is_empty() {
            break;
        }
        require(
            keys.len() < 1024 && keys.insert(key.clone()),
            "Invalid OpenEXR attributes.",
        )?;
        let ty = name(r, limit)?;
        let len = u64::from(u32::from_le_bytes(take(r)?));
        let start = r.stream_position()?;
        require(
            !ty.is_empty() && start + len < size && start + len <= MAX_HEADER,
            "Invalid OpenEXR attribute length.",
        )?;
        match (key.as_slice(), ty.as_slice(), len) {
            (b"channels", b"chlist", n) if n >= 19 => channels = true,
            (b"dataWindow", b"box2i", 16) => {
                let bounds = take::<16>(r)?;
                let int =
                    |at| i64::from(i32::from_le_bytes(bounds[at..at + 4].try_into().unwrap()));
                require(
                    int(8) >= int(0) && int(12) >= int(4),
                    "Invalid OpenEXR data window.",
                )?;
                height = (int(12) - int(4) + 1) as u64;
            }
            (b"compression", b"compression", 1) => {
                lines = match byte(r)? {
                    0..=2 => 1,
                    3 | 5 => 16,
                    4 | 6..=8 => 32,
                    9 => 256,
                    _ => return Err(invalid("Unknown OpenEXR compression.")),
                };
            }
            (k, b"string", _) if text(k) => {
                let mut present = false;
                let mut preview = Vec::new();
                pump(r, len as usize, |chunk| {
                    present |= chunk.iter().any(|&b| b != 0);
                    if info.capturing() {
                        preview.extend_from_slice(&chunk[..chunk.len().min(1024 - preview.len())]);
                    }
                    Ok(())
                })?;
                if present {
                    info.block("OpenEXR text", len as usize);
                    info.text(&String::from_utf8_lossy(k), &preview);
                    edits.push(boxes::Edit::zero(start, len));
                }
            }
            (b"longitude" | b"latitude" | b"altitude" | b"utcOffset", b"float", 4) => {
                let bytes = take::<4>(r)?;
                if bytes != [0; 4] {
                    info.block(&String::from_utf8_lossy(&key), 4);
                    if info.capturing() {
                        info.row("Value", &f32::from_le_bytes(bytes).to_string());
                    }
                    edits.push(boxes::Edit::zero(start, 4));
                }
            }
            _ => (),
        }
        // Avoid a seek on small attributes when the header is buffered.
        let pos = r.stream_position()?;
        if pos < start + len {
            pump(r, (start + len - pos) as usize, |_| Ok(()))?;
        }
    }
    require(
        channels && height > 0 && lines > 0,
        "Missing OpenEXR header fields.",
    )?;
    let table = r.stream_position()?;
    let end = table + 8 * height.div_ceil(lines);
    require(end + 8 <= size, "Truncated OpenEXR offset table.")?;
    let first = u64::from_le_bytes(take(r)?);
    require(
        first >= end && first <= size - 8,
        "Invalid OpenEXR chunk offset.",
    )?;
    r.seek(SeekFrom::Start(first + 4))?;
    let packed = u32::from_le_bytes(take(r)?);
    require(
        packed > 0 && first + 8 + u64::from(packed) <= size,
        "Truncated OpenEXR chunk.",
    )?;
    boxes::apply(r, w, size, edits, info.preview)
}
