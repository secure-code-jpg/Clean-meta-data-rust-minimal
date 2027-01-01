// SPDX-License-Identifier: GPL-3.0-only
//! TrueType and OpenType name tables. Glyph bytes stay at the same offsets.
use super::*;

const MAX_FILE: u64 = 32 * 1024 * 1024;

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 28 || !magic(bytes) {
        return None;
    }
    let tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    if !(1..=64).contains(&tables) || 12 + tables * 16 > bytes.len() {
        return None;
    }
    let tag = &bytes[12..16];
    if !tag.iter().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    Some(if bytes.starts_with(b"OTTO") {
        "OTF"
    } else {
        "TTF"
    })
}

fn magic(bytes: &[u8]) -> bool {
    matches!(&bytes[..4], b"\0\x01\0\0" | b"OTTO" | b"true" | b"typ1")
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 4 <= data.len() {
        sum = sum.wrapping_add(u32::from_be_bytes(data[i..i + 4].try_into().unwrap()));
        i += 4;
    }
    if i < data.len() {
        let mut tail = [0u8; 4];
        tail[..data.len() - i].copy_from_slice(&data[i..]);
        sum = sum.wrapping_add(u32::from_be_bytes(tail));
    }
    sum
}

fn blank_names(table: &mut [u8]) -> io::Result<bool> {
    require(table.len() >= 6, "Truncated font name table.")?;
    let count = u16::from_be_bytes([table[2], table[3]]) as usize;
    let strings = u16::from_be_bytes([table[4], table[5]]) as usize;
    require(
        6 + count * 12 <= table.len() && strings <= table.len(),
        "Truncated font name table.",
    )?;
    let mut changed = false;
    for i in 0..count {
        let rec = 6 + i * 12;
        let name_id = u16::from_be_bytes([table[rec + 6], table[rec + 7]]);
        if !matches!(name_id, 0 | 3 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14) {
            continue;
        }
        let len = u16::from_be_bytes([table[rec + 8], table[rec + 9]]) as usize;
        let off = u16::from_be_bytes([table[rec + 10], table[rec + 11]]) as usize;
        let start = strings + off;
        require(start + len <= table.len(), "Font name is out of range.")?;
        if table[start..start + len].iter().any(|b| *b != 0) {
            table[start..start + len].fill(0);
            changed = true;
        }
    }
    Ok(changed)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((28..=MAX_FILE).contains(&size), "Unsupported font size.")?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    let label = kind(&data).ok_or_else(|| invalid("Unsupported font."))?;
    info.format = label;
    let tables = u16::from_be_bytes([data[4], data[5]]) as usize;
    require(12 + tables * 16 <= data.len(), "Truncated font directory.")?;
    let mut changed = false;
    for i in 0..tables {
        let rec = 12 + i * 16;
        if &data[rec..rec + 4] != b"name" {
            continue;
        }
        let off = u32::from_be_bytes(data[rec + 8..rec + 12].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(data[rec + 12..rec + 16].try_into().unwrap()) as usize;
        require(off + len <= data.len(), "Font name table is out of range.")?;
        let before = data[off..off + len].to_vec();
        if !blank_names(&mut data[off..off + len])? {
            continue;
        }
        info.block("Font name", len);
        info.text("Name", &before);
        let sum = checksum(&data[off..off + len]);
        data[rec + 4..rec + 8].copy_from_slice(&sum.to_be_bytes());
        changed = true;
    }
    if !changed {
        w.write_all(&data)?;
        return Ok(());
    }
    let mut head = None;
    for i in 0..tables {
        let rec = 12 + i * 16;
        if &data[rec..rec + 4] == b"head" {
            head = Some(rec);
            break;
        }
    }
    let rec = head.ok_or_else(|| invalid("Font has no head table."))?;
    let off = u32::from_be_bytes(data[rec + 8..rec + 12].try_into().unwrap()) as usize;
    let len = u32::from_be_bytes(data[rec + 12..rec + 16].try_into().unwrap()) as usize;
    require(
        len >= 12 && off + len <= data.len(),
        "Truncated head table.",
    )?;
    data[off + 8..off + 12].fill(0);
    let adjust = 0xB1B0_AFBA_u32.wrapping_sub(checksum(&data));
    data[off + 8..off + 12].copy_from_slice(&adjust.to_be_bytes());
    w.write_all(&data)?;
    Ok(())
}
