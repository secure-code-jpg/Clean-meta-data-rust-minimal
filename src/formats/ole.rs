// SPDX-License-Identifier: GPL-3.0-only
//! Compound File Binary summary properties for Word, Excel and PowerPoint 97-2003.
//! Document streams are not rewritten. Property streams keep their size.
use super::*;

const MAX_FILE: u64 = 64 * 1024 * 1024;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn stream_size(entry: &[u8]) -> u64 {
    u64::from_le_bytes(entry[120..128].try_into().unwrap())
}

fn sector_off(index: u32, sector: usize) -> usize {
    (index as usize + 1) * sector
}

fn chain(fat: &[u32], start: u32) -> io::Result<Vec<u32>> {
    let mut out = Vec::new();
    let mut next = start;
    while next < 0xFFFF_FFFA {
        require((next as usize) < fat.len(), "Broken OLE sector chain.")?;
        out.push(next);
        require(out.len() <= fat.len(), "OLE sector chain loops.")?;
        next = fat[next as usize];
    }
    require(
        next == ENDOFCHAIN || start == ENDOFCHAIN || start == FREE,
        "Broken OLE sector chain.",
    )?;
    Ok(out)
}

fn read_chain(
    data: &[u8],
    fat: &[u32],
    start: u32,
    size: usize,
    sector: usize,
) -> io::Result<Vec<u8>> {
    if size == 0 || start == ENDOFCHAIN || start == FREE {
        return Ok(Vec::new());
    }
    let links = chain(fat, start)?;
    let mut out = vec![0u8; size];
    let mut filled = 0;
    for link in links {
        if filled >= size {
            break;
        }
        let off = sector_off(link, sector);
        require(off + sector <= data.len(), "OLE sector is out of range.")?;
        let n = sector.min(size - filled);
        out[filled..filled + n].copy_from_slice(&data[off..off + n]);
        filled += n;
    }
    require(filled == size, "OLE stream is truncated.")?;
    Ok(out)
}

fn write_chain(
    data: &mut [u8],
    fat: &[u32],
    start: u32,
    bytes: &[u8],
    sector: usize,
) -> io::Result<()> {
    let links = chain(fat, start)?;
    let mut filled = 0;
    for link in links {
        if filled >= bytes.len() {
            break;
        }
        let off = sector_off(link, sector);
        let n = sector.min(bytes.len() - filled);
        data[off..off + n].copy_from_slice(&bytes[filled..filled + n]);
        filled += n;
    }
    require(filled == bytes.len(), "OLE stream is truncated.")?;
    Ok(())
}

fn load_fat(data: &[u8], sector: usize) -> io::Result<Vec<u32>> {
    let fat_count = u32_at(data, 0x2C) as usize;
    let mut indices = Vec::new();
    for i in 0..109 {
        let value = u32_at(data, 0x4C + i * 4);
        if value != FREE {
            indices.push(value);
        }
    }
    let mut dif = u32_at(data, 0x44);
    let dif_count = u32_at(data, 0x48);
    let per = sector / 4;
    for _ in 0..dif_count {
        require(dif < 0xFFFF_FFFA, "Broken OLE FAT.")?;
        let off = sector_off(dif, sector);
        require(off + sector <= data.len(), "OLE FAT is out of range.")?;
        for entry in 0..per - 1 {
            let value = u32_at(data, off + entry * 4);
            if value != FREE {
                indices.push(value);
            }
        }
        dif = u32_at(data, off + (per - 1) * 4);
    }
    require(
        indices.len() >= fat_count && fat_count > 0,
        "Broken OLE FAT.",
    )?;
    let mut fat = Vec::with_capacity(fat_count * per);
    for index in indices.into_iter().take(fat_count) {
        let off = sector_off(index, sector);
        require(off + sector <= data.len(), "OLE FAT is out of range.")?;
        for entry in 0..per {
            fat.push(u32_at(data, off + entry * 4));
        }
    }
    Ok(fat)
}

fn entry_name(entry: &[u8]) -> Vec<u16> {
    let bytes = u16_at(entry, 64) as usize;
    let bytes = bytes.min(64);
    if bytes < 4 {
        return Vec::new();
    }
    entry[..bytes - 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect()
}

fn name_is(entry: &[u8], text: &str) -> bool {
    entry_name(entry) == text.encode_utf16().collect::<Vec<_>>()
}

const MSG_IDS: &[u16] = &[
    0x0039, 0x0042, 0x0064, 0x0065, 0x0075, 0x0076, 0x007D, 0x0C1A, 0x0C1E, 0x0C1F, 0x0E06, 0x1035,
    0x3007, 0x3008, 0x5D01, 0x5D02,
];

fn entry_text(entry: &[u8]) -> String {
    entry_name(entry)
        .into_iter()
        .map(|unit| char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'))
        .collect()
}

fn msg_property(name: &str) -> Option<u16> {
    let rest = name.strip_prefix("__substg1.0_")?;
    if rest.len() < 8 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u16::from_str_radix(&rest[..4], 16).ok()
}

fn blank_msg_properties(data: &mut [u8], info: &mut Report) {
    if data.len() < 8 {
        return;
    }
    let header = if data.len() >= 32 && (data.len() - 32).is_multiple_of(16) {
        32
    } else if (data.len() - 8).is_multiple_of(16) {
        8
    } else {
        return;
    };
    let mut i = header;
    while i + 16 <= data.len() {
        let ty = u16::from_le_bytes([data[i], data[i + 1]]);
        let id = u16::from_le_bytes([data[i + 2], data[i + 3]]);
        let inline = matches!(
            ty,
            0x0002 | 0x0003 | 0x0004 | 0x0005 | 0x000B | 0x0040 | 0x0048
        );
        if inline && MSG_IDS.contains(&id) && data[i + 8..i + 16].iter().any(|b| *b != 0) {
            data[i + 8..i + 16].fill(0);
            info.block("Message property", 8);
        }
        i += 16;
    }
}

fn summary_kind(entry: &[u8]) -> Option<[u8; 16]> {
    let name = entry_name(entry);
    if name.first() != Some(&5) {
        return None;
    }
    let rest: String = name[1..]
        .iter()
        .filter_map(|c| char::from_u32(u32::from(*c)))
        .collect();
    const SUMMARY: [u8; 16] = [
        0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3,
        0xD9,
    ];
    const DOCUMENT: [u8; 16] = [
        0x02, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9,
        0xAE,
    ];
    match rest.as_str() {
        "SummaryInformation" => Some(SUMMARY),
        "DocumentSummaryInformation" => Some(DOCUMENT),
        _ => None,
    }
}

fn empty_property_set(fmtid: [u8; 16], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    out[0] = 0xFE;
    out[1] = 0xFF;
    out[24] = 1;
    out[28..44].copy_from_slice(&fmtid);
    out[44..48].copy_from_slice(&48u32.to_le_bytes());
    if len >= 56 {
        out[48..52].copy_from_slice(&8u32.to_le_bytes());
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn stream_locations(
    data: &[u8],
    fat: &[u32],
    mini_fat: &[u32],
    root_chain: &[u32],
    entry: &[u8],
    sector: usize,
    mini: usize,
    cutoff: u32,
) -> io::Result<Vec<(usize, usize)>> {
    let start = u32_at(entry, 116);
    let size = stream_size(entry) as usize;
    if size == 0 {
        return Ok(Vec::new());
    }
    let use_mini = entry[66] != 5 && stream_size(entry) < u64::from(cutoff);
    if !use_mini {
        let links = chain(fat, start)?;
        let mut left = size;
        let mut out = Vec::new();
        for link in links {
            if left == 0 {
                break;
            }
            let n = sector.min(left);
            out.push((sector_off(link, sector), n));
            left -= n;
        }
        require(left == 0, "OLE stream is truncated.")?;
        return Ok(out);
    }
    require(
        !mini_fat.is_empty() && !root_chain.is_empty(),
        "OLE mini stream is missing.",
    )?;
    let links = chain(mini_fat, start)?;
    let mut left = size;
    let mut out = Vec::new();
    for link in links {
        if left == 0 {
            break;
        }
        let n = mini.min(left);
        let byte_at = link as usize * mini;
        let root_i = byte_at / sector;
        require(root_i < root_chain.len(), "OLE mini stream is truncated.")?;
        let off = sector_off(root_chain[root_i], sector) + (byte_at % sector);
        require(off + n <= data.len(), "OLE mini stream is out of range.")?;
        out.push((off, n));
        left -= n;
    }
    require(left == 0, "OLE stream is truncated.")?;
    Ok(out)
}

fn read_locations(data: &[u8], parts: &[(usize, usize)]) -> Vec<u8> {
    let mut out = Vec::new();
    for &(off, n) in parts {
        out.extend_from_slice(&data[off..off + n]);
    }
    out
}

fn write_locations(data: &mut [u8], parts: &[(usize, usize)], bytes: &[u8]) {
    let mut filled = 0;
    for &(off, n) in parts {
        data[off..off + n].copy_from_slice(&bytes[filled..filled + n]);
        filled += n;
    }
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (512..=MAX_FILE).contains(&size),
        "Unsupported document size.",
    )?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    require(prefix(&data), "Unsupported document.")?;
    let sector_shift = u16_at(&data, 0x1E);
    require(
        (9..=12).contains(&sector_shift),
        "Unsupported OLE sector size.",
    )?;
    let sector = 1usize << sector_shift;
    let mini_shift = u16_at(&data, 0x20);
    require(
        (6..=12).contains(&mini_shift),
        "Unsupported OLE mini sector.",
    )?;
    let mini = 1usize << mini_shift;
    let cutoff = u32_at(&data, 0x38);
    let fat_count = u32_at(&data, 0x2C) as usize;
    require(
        fat_count > 0 && fat_count.saturating_mul(sector) <= 4 * 1024 * 1024,
        "OLE FAT is too large.",
    )?;
    let fat = load_fat(&data, sector)?;
    let dir_start = u32_at(&data, 0x30);
    let dir_sectors = chain(&fat, dir_start)?;
    require(
        dir_sectors.len() * sector <= 1024 * 1024,
        "OLE directory is too large.",
    )?;
    let dir = read_chain(&data, &fat, dir_start, dir_sectors.len() * sector, sector)?;
    require(
        dir.len() >= 128 && dir.len() % 128 == 0,
        "Broken OLE directory.",
    )?;
    let mut format = None;
    let mut message = false;
    for entry in dir.as_chunks::<128>().0 {
        if entry[66] == 0 {
            continue;
        }
        let text = entry_text(entry);
        if name_is(entry, "WordDocument") {
            format = Some("DOC");
        } else if name_is(entry, "Workbook") || name_is(entry, "Book") {
            format = format.or(Some("XLS"));
        } else if name_is(entry, "PowerPoint Document") {
            format = format.or(Some("PPT"));
        } else if text.starts_with("__substg1.0_")
            || text == "__properties_version1.0"
            || text == "__nameid_version1.0"
        {
            message = true;
        }
    }
    info.format = format
        .or(message.then_some("MSG"))
        .ok_or_else(|| invalid("Unsupported OLE document."))?;
    let root = dir
        .as_chunks::<128>()
        .0
        .first()
        .ok_or_else(|| invalid("Broken OLE directory."))?;
    require(root[66] == 5, "OLE root is missing.")?;
    let root_chain = if stream_size(root) == 0 {
        Vec::new()
    } else {
        chain(&fat, u32_at(root, 116))?
    };
    let mini_count = u32_at(&data, 0x40) as usize;
    require(
        mini_count.saturating_mul(sector) <= 1024 * 1024,
        "OLE mini FAT is too large.",
    )?;
    let mini_fat = if mini_count == 0 {
        Vec::new()
    } else {
        let bytes = read_chain(
            &data,
            &fat,
            u32_at(&data, 0x3C),
            u32_at(&data, 0x40) as usize * sector,
            sector,
        )?;
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect()
    };
    let mut dir_out = dir.clone();
    for (index, entry) in dir.as_chunks::<128>().0.iter().enumerate() {
        if entry[66] == 0 {
            continue;
        }
        if entry[100..116].iter().any(|b| *b != 0) {
            dir_out[index * 128 + 100..index * 128 + 116].fill(0);
            info.block("OLE time", 16);
        }
        let Some(fmtid) = summary_kind(entry) else {
            if info.format == "MSG" {
                let text = entry_text(entry);
                if text == "__properties_version1.0" {
                    let parts = stream_locations(
                        &data,
                        &fat,
                        &mini_fat,
                        &root_chain,
                        entry,
                        sector,
                        mini,
                        cutoff,
                    )?;
                    if !parts.is_empty() {
                        let mut current = read_locations(&data, &parts);
                        let before = current.clone();
                        blank_msg_properties(&mut current, info);
                        if current != before {
                            write_locations(&mut data, &parts, &current);
                        }
                    }
                } else if msg_property(&text).is_some_and(|id| MSG_IDS.contains(&id)) {
                    let parts = stream_locations(
                        &data,
                        &fat,
                        &mini_fat,
                        &root_chain,
                        entry,
                        sector,
                        mini,
                        cutoff,
                    )?;
                    if !parts.is_empty() {
                        let current = read_locations(&data, &parts);
                        if current.iter().any(|b| *b != 0) {
                            info.block("Message field", current.len());
                            write_locations(&mut data, &parts, &vec![0u8; current.len()]);
                        }
                    }
                }
            }
            continue;
        };
        let parts = stream_locations(
            &data,
            &fat,
            &mini_fat,
            &root_chain,
            entry,
            sector,
            mini,
            cutoff,
        )?;
        if parts.is_empty() {
            continue;
        }
        let current = read_locations(&data, &parts);
        if current.len() < 56 {
            continue;
        }
        let cleaned = empty_property_set(fmtid, current.len());
        if cleaned != current {
            info.block("OLE properties", current.len());
            write_locations(&mut data, &parts, &cleaned);
        }
    }
    if dir_out != dir {
        write_chain(&mut data, &fat, dir_start, &dir_out, sector)?;
    }
    w.write_all(&data)?;
    Ok(())
}
