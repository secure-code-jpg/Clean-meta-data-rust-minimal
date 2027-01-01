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

fn selected(name: &str, policy: Policy) -> bool {
    policy.enabled(match name {
        "docProps/app.xml" => Category::OfficeApp,
        "docProps/custom.xml" => Category::OfficeCustom,
        _ => Category::OfficeCore,
    })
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
                key.extend_from_slice(node.local_name().into_inner().as_bytes());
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
                let val = v.as_bytes();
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

// OOXML templates and slide shows share their main part paths with documents.
// Use the package declaration, never the filename, to distinguish them.
fn ooxml(data: &[u8], path: &[u8], base: &'static str) -> io::Result<&'static str> {
    const PREFIX: &[u8] = b"application/vnd.openxmlformats-officedocument.";
    let mut reader = Reader::from_reader(data);
    reader.config_mut().expand_empty_elements = true;
    let mut kind = None;
    let mut depth = 0;
    let mut root = false;
    loop {
        match reader.read_event().map_err(|_| bad())? {
            Event::Start(node) => {
                if depth == 0 {
                    require(
                        !root && node.local_name().into_inner().as_bytes() == b"Types",
                        "Invalid Office types.",
                    )?;
                    root = true;
                }
                depth += 1;
                require(depth <= 2, "Nested Office content types.")?;
                if node.local_name().into_inner().as_bytes() == b"Override" {
                    let mut main = false;
                    let mut mime = None;
                    for attribute in node.attributes() {
                        let attribute = attribute.map_err(|_| bad())?;
                        match attribute.key.into_inner().as_bytes() {
                            b"PartName" => main = attribute.value.as_bytes() == path,
                            b"ContentType" => mime = Some(attribute.value),
                            _ => (),
                        }
                    }
                    if main {
                        require(kind.is_none(), "Duplicate Office content type.")?;
                        let raw = mime.as_deref().ok_or_else(bad)?.as_bytes();
                        let prefix: &[u8] = if base == "Visio" {
                            b"application/vnd.ms-visio."
                        } else {
                            PREFIX
                        };
                        let mime = raw.strip_prefix(prefix).ok_or_else(bad)?;
                        kind = Some(match (base, mime) {
                            ("Visio", b"drawing.main+xml") => "VSDX",
                            ("Visio", b"stencil.main+xml") => "VSSX",
                            ("Visio", b"template.main+xml") => "VSTX",
                            ("DOCX", b"wordprocessingml.document.main+xml") => "DOCX",
                            ("DOCX", b"wordprocessingml.template.main+xml") => "DOTX",
                            ("XLSX", b"spreadsheetml.sheet.main+xml") => "XLSX",
                            ("XLSX", b"spreadsheetml.template.main+xml") => "XLTX",
                            ("PPTX", b"presentationml.presentation.main+xml") => "PPTX",
                            ("PPTX", b"presentationml.template.main+xml") => "POTX",
                            ("PPTX", b"presentationml.slideshow.main+xml") => "PPSX",
                            _ => return Err(invalid("Unsupported Office content type.")),
                        });
                    }
                }
            }
            Event::End(_) => depth -= 1,
            Event::DocType(_) => return Err(invalid("DTD declarations are unsupported.")),
            Event::Eof => {
                require(root && depth == 0, "Incomplete Office content types.")?;
                require(
                    base != "Visio" || kind.is_some(),
                    "Missing Visio content type.",
                )?;
                return Ok(kind.unwrap_or(base));
            }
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
        let size = first.size();
        require(size <= 128, "Oversized OpenDocument type.")?;
        first.take(size + 1).read_to_end(&mut mime)?;
        require(mime.len() as u64 == size, "Invalid OpenDocument type.")?;
        match mime.as_slice() {
            b"application/vnd.oasis.opendocument.text-template" => "OTT",
            b"application/vnd.oasis.opendocument.spreadsheet-template" => "OTS",
            b"application/vnd.oasis.opendocument.presentation-template" => "OTP",
            b"application/vnd.oasis.opendocument.graphics-template" => "OTG",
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
        let (part, base) = match (
            names.contains("word/document.xml"),
            names.contains("xl/workbook.xml"),
            names.contains("ppt/presentation.xml"),
            names.contains("visio/document.xml"),
        ) {
            (true, false, false, false) => (b"/word/document.xml".as_slice(), "DOCX"),
            (false, true, false, false) => (b"/xl/workbook.xml".as_slice(), "XLSX"),
            (false, false, true, false) => (b"/ppt/presentation.xml".as_slice(), "PPTX"),
            (false, false, false, true) => (b"/visio/document.xml".as_slice(), "Visio"),
            _ => return Err(bad()),
        };
        let mut types = archive.by_name("[Content_Types].xml").map_err(|_| bad())?;
        let mut data = Vec::new();
        let size = types.size();
        require(size <= 1024 * 1024, "Oversized Office content types.")?;
        (&mut types).take(size + 1).read_to_end(&mut data)?;
        require(data.len() as u64 == size, "Invalid Office type data.")?;
        ooxml(&data, part, base)?
    };
    if !info.policy.enabled(Category::OfficeCore)
        && (odf
            || (!info.policy.enabled(Category::OfficeApp)
                && !info.policy.enabled(Category::OfficeCustom)))
    {
        info.excluded = true;
        drop(archive);
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    for i in 0..count {
        let mut entry = archive.by_index(i).map_err(|_| bad())?;
        let name = entry.name().map_err(|_| bad())?.into_owned();
        let replacement = property(&name, odf);
        if replacement.is_none() && !(odf && name == "META-INF/manifest.xml") {
            continue;
        }
        let size = entry.size();
        require(size <= 1024 * 1024, "Oversized Office properties.")?;
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut entry).take(size + 1).read_to_end(&mut bytes)?;
        require(bytes.len() as u64 == size, "Incomplete Office properties.")?;
        let changed = selected(&name, info.policy) && replacement.is_some_and(|v| v != bytes);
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
            if let Some(data) = property(&name, odf).filter(|_| selected(&name, info.policy)) {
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
