// SPDX-License-Identifier: GPL-3.0-only
//! Web font metadata. Glyph tables stay compressed as they were.
use super::*;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read as _, Write as _};

const MAX_FILE: usize = 32 * 1024 * 1024;

pub(super) fn prefix(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 44 && bytes.starts_with(b"wOFF") && flavor_ok(&bytes[4..8]) {
        Some("WOFF")
    } else if bytes.len() >= 48 && bytes.starts_with(b"wOF2") && flavor_ok(&bytes[4..8]) {
        Some("WOFF2")
    } else {
        None
    }
}

fn flavor_ok(bytes: &[u8]) -> bool {
    matches!(bytes, b"\0\x01\0\0" | b"OTTO" | b"true" | b"typ1")
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 4 <= data.len() {
        sum = sum.wrapping_add(be32(data, i));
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

struct Table {
    tag: [u8; 4],
    compressed: Vec<u8>,
    orig_len: u32,
    sum: u32,
}

fn inflate(data: &[u8], orig: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .map_err(|_| invalid("Unsupported compressed font table."))?;
    require(
        out.len() == orig,
        "Font table expanded to an unexpected size.",
    )?;
    Ok(out)
}

fn deflate(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data)?;
    enc.finish()
        .map_err(|_| invalid("Could not recompress the font name table."))
}

fn blank_name_table(table: &mut Table, report: &mut Report) -> io::Result<()> {
    let compressed = table.compressed.len() != table.orig_len as usize;
    let mut plain = if compressed {
        inflate(&table.compressed, table.orig_len as usize)?
    } else {
        table.compressed.clone()
    };
    let before = plain.clone();
    if !blank_names(&mut plain)? {
        return Ok(());
    }
    report.block("Font name", before.len());
    report.text("Name", &before);
    table.sum = checksum(&plain);
    table.orig_len = plain.len() as u32;
    table.compressed = if compressed { deflate(&plain)? } else { plain };
    Ok(())
}

fn rebuild(flavor: [u8; 4], version: [u8; 4], sfnt: u32, tables: &[Table]) -> Vec<u8> {
    let dir = 44usize;
    let mut cursor = dir + tables.len() * 20;
    let mut placed = Vec::new();
    for table in tables {
        cursor = cursor.div_ceil(4) * 4;
        placed.push(cursor);
        cursor += table.compressed.len();
    }
    let mut out = vec![0u8; cursor];
    out[..4].copy_from_slice(b"wOFF");
    out[4..8].copy_from_slice(&flavor);
    put32(&mut out, 8, cursor as u32);
    out[12..14].copy_from_slice(&(tables.len() as u16).to_be_bytes());
    put32(&mut out, 16, sfnt);
    out[20..24].copy_from_slice(&version);
    for (i, table) in tables.iter().enumerate() {
        let at = dir + i * 20;
        out[at..at + 4].copy_from_slice(&table.tag);
        put32(&mut out, at + 4, placed[i] as u32);
        put32(&mut out, at + 8, table.compressed.len() as u32);
        put32(&mut out, at + 12, table.orig_len);
        put32(&mut out, at + 16, table.sum);
        out[placed[i]..placed[i] + table.compressed.len()].copy_from_slice(&table.compressed);
    }
    out
}

fn clear_suffix(data: &mut [u8], fields: usize) -> io::Result<bool> {
    let meta_off = be32(data, fields) as usize;
    let meta_len = be32(data, fields + 4) as usize;
    let meta_orig = be32(data, fields + 8);
    let priv_off = be32(data, fields + 12) as usize;
    let priv_len = be32(data, fields + 16) as usize;
    if meta_off == 0 && meta_len == 0 && meta_orig == 0 && priv_off == 0 && priv_len == 0 {
        return Ok(false);
    }
    for (off, len) in [(meta_off, meta_len), (priv_off, priv_len)] {
        if len == 0 {
            continue;
        }
        require(
            off >= fields + 20 && off + len <= data.len(),
            "Font metadata is outside the file.",
        )?;
        data[off..off + len].fill(0);
    }
    for at in [fields, fields + 4, fields + 8, fields + 12, fields + 16] {
        put32(data, at, 0);
    }
    Ok(true)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require((44..=MAX_FILE).contains(&size), "Unsupported font size.")?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    let kind = prefix(&data).ok_or_else(|| invalid("Unsupported font."))?;
    info.format = kind;
    if kind == "WOFF2" {
        let mut out = data.clone();
        if clear_suffix(&mut out, 28)? {
            info.block("Font metadata", 1);
        }
        w.write_all(&out)?;
        return Ok(());
    }
    let count = u16::from_be_bytes([data[12], data[13]]) as usize;
    require((1..=4096).contains(&count), "Unsupported font table count.")?;
    let dir = 44;
    require(dir + count * 20 <= data.len(), "Truncated font directory.")?;
    let mut tables = Vec::with_capacity(count);
    let mut table_end = dir + count * 20;
    for i in 0..count {
        let at = dir + i * 20;
        let mut tag = [0u8; 4];
        tag.copy_from_slice(&data[at..at + 4]);
        let off = be32(&data, at + 4) as usize;
        let comp = be32(&data, at + 8) as usize;
        let orig = be32(&data, at + 12);
        let sum = be32(&data, at + 16);
        require(
            off >= dir && off + comp <= data.len() && comp <= orig as usize + 64 * 1024,
            "Font table is out of range.",
        )?;
        table_end = table_end.max(off + comp);
        tables.push(Table {
            tag,
            compressed: data[off..off + comp].to_vec(),
            orig_len: orig,
            sum,
        });
    }
    let meta_off = be32(&data, 24) as usize;
    if meta_off != 0 {
        require(meta_off >= table_end, "Font metadata overlaps a table.")?;
    }
    let mut changed = false;
    for table in &mut tables {
        if &table.tag == b"name" {
            let before = table.compressed.clone();
            blank_name_table(table, info)?;
            changed |= table.compressed != before;
        }
    }
    let mut header = data.clone();
    if clear_suffix(&mut header, 24)? {
        info.block("Font metadata", 1);
        changed = true;
    }
    if !changed {
        w.write_all(&data)?;
        return Ok(());
    }
    let flavor = data[4..8].try_into().unwrap();
    let version = header[20..24].try_into().unwrap();
    w.write_all(&rebuild(flavor, version, be32(&data, 16), &tables))?;
    Ok(())
}
