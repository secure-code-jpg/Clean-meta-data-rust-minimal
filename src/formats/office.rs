// SPDX-License-Identifier: GPL-3.0-only
//! Ordinary unsigned OOXML and OpenDocument packages. Never extract files to disk.
use super::*;
use ::zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};
use quick_xml::{events::Event, Reader};
use std::collections::HashSet;

const CORE:&[u8]=br#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"/>"#;
const APP:&[u8]=br#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"/>"#;
const CUSTOM:&[u8]=br#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties"/>"#;
const META:&[u8]=br#"<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"><office:meta/></office:document-meta>"#;

fn bad() -> io::Error {
    invalid("Unsupported or damaged Office package.")
}

fn property(name: &str, odf: bool) -> Option<&'static [u8]> {
    match (odf, name) {
        (true, "meta.xml") => Some(META),
        (false, "docProps/core.xml") => Some(CORE),
        (false, "docProps/app.xml") => Some(APP),
        (false, "docProps/custom.xml") => Some(CUSTOM),
        _ => None,
    }
}

// Preflight the end record before allowing a ZIP reader to allocate an index.
fn preflight(r: &mut (impl Read + Seek)) -> io::Result<usize> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (22..=256 * 1024 * 1024).contains(&size),
        "Unsupported Office package size.",
    )?;
    r.seek(SeekFrom::End(-22))?;
    let e = take::<22>(r)?;
    require(
        e.starts_with(b"PK\x05\x06\0\0\0\0") && e[8..10] == e[10..12] && e[20..] == [0, 0],
        "Multi-volume, ZIP64 or commented archive.",
    )?;
    let count = u16::from_le_bytes([e[10], e[11]]) as usize;
    let length = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
    let offset = u32::from_le_bytes(e[16..20].try_into().unwrap()) as u64;
    require(
        count <= 4096 && length <= 4 * 1024 * 1024 && offset + length + 22 == size,
        "Unsupported ZIP directory.",
    )?;
    r.rewind()?;
    Ok(count)
}

fn xml(data: &[u8], info: &mut Report, show: bool) -> io::Result<()> {
    let mut reader = Reader::from_reader(data);
    let mut key = Vec::new();
    let mut depth = 0;
    let mut root = false;
    loop {
        match reader.read_event().map_err(|_| bad())? {
            Event::DocType(_) => return Err(invalid("DTD declarations are unsupported.")),
            e @ (Event::Start(_) | Event::Empty(_)) => {
                let node = match &e {
                    Event::Start(n) | Event::Empty(n) => n,
                    _ => unreachable!(),
                };
                if depth == 0 {
                    require(!root, "Multiple XML roots.")?;
                    root = true;
                }
                key.clear();
                key.extend_from_slice(node.local_name().as_ref());
                require(
                    key != b"encryption-data",
                    "Encrypted documents are unsupported.",
                )?;
                if matches!(e, Event::Start(_)) {
                    depth += 1;
                    require(depth <= 64, "Deeply nested properties.")?;
                }
            }
            Event::Text(v) if show && info.capturing() && !key.is_empty() => {
                let val: &[u8] = v.as_ref();
                if !val.iter().all(u8::is_ascii_whitespace) {
                    info.text(&String::from_utf8_lossy(&key), val);
                }
            }
            Event::End(_) => {
                depth -= 1;
                key.clear();
            }
            Event::Eof => return require(root && depth == 0, "Incomplete XML properties."),
            _ => (),
        }
    }
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut (impl Write + Seek),
    info: &mut Report,
) -> io::Result<()> {
    let count = preflight(r)?;
    let mut archive = ZipArchive::new(&mut *r).map_err(|_| bad())?;
    require(count == archive.len(), "Duplicate archive member.")?;
    let mut names = HashSet::new();
    let mut total = 0u64;
    for i in 0..count {
        let member = archive.by_index(i).map_err(|_| bad())?;
        let name = member.name().map_err(|_| bad())?;
        let lower = name.to_ascii_lowercase();
        if matches!(lower.as_str(), "meta.xml" | "meta-inf/manifest.xml") {
            require(
                matches!(name.as_ref(), "meta.xml" | "META-INF/manifest.xml"),
                "Nonstandard OpenDocument path.",
            )?;
        }
        if lower.starts_with("docprops/") && lower.ends_with(".xml") {
            require(
                property(&name, false).is_some(),
                "Nonstandard Office properties.",
            )?;
        }
        require(
            name.len() <= 1024
                && name.as_bytes() == member.name_raw()
                && !name.contains(['\\', '\0'])
                && name
                    .trim_end_matches('/')
                    .split('/')
                    .all(|s| !matches!(s, "" | ".." | "."))
                && names.insert(lower.clone())
                && !member.is_symlink()
                && !member.encrypted()
                && matches!(
                    member.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                ),
            "Unsafe ZIP entry.",
        )?;
        require(
            !lower.contains("signature")
                && !lower.ends_with("vbaproject.bin")
                && !lower.starts_with("basic/")
                && !lower.starts_with("scripts/"),
            "Signed or macro-enabled package.",
        )?;
        total = total.checked_add(member.size()).ok_or_else(bad)?;
        require(
            total <= 512 * 1024 * 1024 && member.size() <= 128 * 1024 * 1024,
            "Package expansion limit exceeded.",
        )?;
    }
    let odf = names.contains("mimetype");
    info.format = if odf {
        require(
            names.contains("content.xml") && names.contains("meta-inf/manifest.xml"),
            "Invalid OpenDocument package.",
        )?;
        let mut mime = Vec::new();
        let first = archive.by_index(0).map_err(|_| bad())?;
        require(
            first.name().map_err(|_| bad())?.as_ref() == "mimetype"
                && first.compression() == CompressionMethod::Stored,
            "Invalid OpenDocument header.",
        )?;
        first.take(128).read_to_end(&mut mime)?;
        match mime.as_slice() {
            b"application/vnd.oasis.opendocument.text-master" => "ODM",
            b"application/vnd.oasis.opendocument.text" => "ODT",
            b"application/vnd.oasis.opendocument.spreadsheet" => "ODS",
            b"application/vnd.oasis.opendocument.presentation" => "ODP",
            b"application/vnd.oasis.opendocument.graphics" => "ODG",
            b"application/vnd.oasis.opendocument.formula" => "ODF",
            b"application/vnd.oasis.opendocument.chart" => "ODC",
            b"application/vnd.oasis.opendocument.image" => "ODI",
            _ => return Err(bad()),
        }
    } else {
        require(
            names.contains("[content_types].xml") && names.contains("_rels/.rels"),
            "Missing Office package relationships.",
        )?;
        match (
            names.contains("word/document.xml"),
            names.contains("xl/workbook.xml"),
            names.contains("ppt/presentation.xml"),
        ) {
            (true, false, false) => "DOCX",
            (false, true, false) => "XLSX",
            (false, false, true) => "PPTX",
            _ => return Err(bad()),
        }
    };
    for i in 0..count {
        let mut entry = archive.by_index(i).map_err(|_| bad())?;
        let name = entry.name().map_err(|_| bad())?.into_owned();
        let replacement = property(&name, odf);
        if replacement.is_none() && !(odf && name == "META-INF/manifest.xml") {
            continue;
        }
        let mut bytes = Vec::new();
        (&mut entry).take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        require(
            bytes.len() <= 1024 * 1024 && bytes.len() as u64 == entry.size(),
            "Oversized or incomplete Office properties.",
        )?;
        let changed = replacement.is_some_and(|v| v != bytes);
        if changed {
            info.block(&name, bytes.len());
        }
        xml(&bytes, info, changed)?;
    }
    if !info.preview && info.blocks > 0 {
        let mut writer = ZipWriter::new(w);
        for i in 0..count {
            let mut entry = archive.by_index(i).map_err(|_| bad())?;
            let name = entry.name().map_err(|_| bad())?.into_owned();
            let options = SimpleFileOptions::default().compression_method(entry.compression());
            if entry.is_dir() {
                require(entry.size() == 0, "Invalid directory member.")?;
                writer.add_directory(&*name, options).map_err(|_| bad())?;
                continue;
            }
            writer.start_file(&*name, options).map_err(|_| bad())?;
            if let Some(data) = property(&name, odf) {
                writer.write_all(data)?;
            } else {
                let n = entry.size();
                let copied = io::copy(&mut (&mut entry).take(n + 1), &mut writer)?;
                require(copied == n, "Archive member size mismatch.")?;
            }
        }
        writer.finish().map_err(|_| bad())?;
    } else if !info.preview {
        drop(archive);
        r.rewind()?;
        io::copy(&mut *r, w)?;
    }
    r.seek(SeekFrom::End(0))?;
    Ok(())
}
