// SPDX-License-Identifier: GPL-3.0-only
//! Flat OpenDocument files, diagrams, exercise logs, playlists and Krita properties.
//! Keep the original bytes outside the selected XML elements and attributes.
use super::*;
use quick_xml::{
    events::{BytesStart, Event},
    Reader,
};

const BOM: &[u8] = b"\xef\xbb\xbf";
const MAX_DOCUMENT: u64 = 32 * 1024 * 1024;
const OFFICE: &[u8] = b"urn:oasis:names:tc:opendocument:xmlns:office:1.0";

// The root may be longer than the signature probe (notably LibreOffice).
pub(super) fn root_name(bytes: &[u8]) -> Option<&[u8]> {
    let mut data = bytes.strip_prefix(BOM).unwrap_or(bytes);
    loop {
        data = data.trim_ascii_start();
        let end: &[u8] = if data.starts_with(b"<?") {
            b"?>"
        } else if data.starts_with(b"<!--") {
            b"-->"
        } else if data.starts_with(b"<!DOCTYPE svg ") {
            let n = data.iter().position(|&b| b == b'>')?;
            if data[..n].contains(&b'[') {
                return None;
            }
            b">"
        } else {
            break;
        };
        let pos = data.windows(end.len()).position(|s| s == end)?;
        data = &data[pos + end.len()..];
    }
    let tag = data.strip_prefix(b"<")?;
    let n = tag
        .iter()
        .position(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))?;
    Some(&tag[..n])
}

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    match root_name(bytes)? {
        b"office:document" => Some("Flat ODF"),
        b"mxfile" => Some("draw.io"),
        b"TrainingCenterDatabase" => Some("TCX"),
        b"playlist" if bytes.windows(21).any(|w| w == b"http://xspf.org/ns/0/") => Some("XSPF"),
        _ => None,
    }
}

fn bad() -> io::Error {
    invalid("Invalid or unsupported XML document.")
}

fn document_type(value: &[u8]) -> io::Result<&'static str> {
    Ok(match value {
        b"application/vnd.oasis.opendocument.text" => "FODT",
        b"application/vnd.oasis.opendocument.spreadsheet" => "FODS",
        b"application/vnd.oasis.opendocument.presentation" => "FODP",
        b"application/vnd.oasis.opendocument.graphics" => "FODG",
        _ => return Err(bad()),
    })
}

fn editor_key(name: &[u8]) -> bool {
    matches!(name, b"modified" | b"host" | b"agent" | b"etag")
}

fn root(node: &BytesStart<'_>, w: &mut impl Write, info: &mut Report) -> io::Result<bool> {
    let format = info.format;
    let mut valid_namespace = false;
    let mut removed = false;
    for (i, attr) in node.attributes().enumerate() {
        require(i < 256, "Too many root attributes.")?;
        let attr = attr.map_err(|_| bad())?;
        let key = attr.key.into_inner().as_bytes();
        let value = attr.value.as_bytes();
        match (format, key) {
            ("Flat ODF", b"xmlns:office") => valid_namespace = value == OFFICE,
            ("Flat ODF", b"office:mimetype") => info.format = document_type(value)?,
            ("XSPF", b"xmlns") => valid_namespace = value == b"http://xspf.org/ns/0/",
            ("TCX", b"xmlns") => {
                valid_namespace =
                    value == b"http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2"
            }
            ("draw.io", key) if editor_key(key) => {
                info.block("Diagram editor field", value.len());
                info.text(&String::from_utf8_lossy(key), value);
                removed = true;
            }
            _ => (),
        }
    }
    let name = node.name().into_inner().as_bytes();
    let valid = match format {
        "KRA" => name == b"document-info",
        "Flat ODF" => valid_namespace && info.format != format && name == b"office:document",
        "draw.io" => name == b"mxfile",
        "XSPF" => valid_namespace && name == b"playlist",
        "TCX" => valid_namespace && name == b"TrainingCenterDatabase",
        _ => false,
    };
    require(valid, "Unexpected document type or namespace.")?;
    if removed {
        // Values are still XML-escaped. Retain the original quoting semantics.
        w.write_all(b"<mxfile")?;
        for a in node.attributes() {
            let a = a.map_err(|_| bad())?;
            if editor_key(a.key.into_inner().as_bytes()) {
                continue;
            }
            let quote = if a.value.as_bytes().contains(&b'"') {
                b'\''
            } else {
                b'"'
            };
            w.write_all(b" ")?;
            w.write_all(a.key.into_inner().as_bytes())?;
            w.write_all(&[b'=', quote])?;
            w.write_all(a.value.as_bytes())?;
            w.write_all(&[quote])?;
        }
        w.write_all(b">")?;
    }
    Ok(removed)
}

fn target(format: &str, depth: usize, parent: &[u8], name: &[u8]) -> Option<&'static str> {
    match (format, depth, parent, name) {
        ("FODT" | "FODS" | "FODP" | "FODG", 1, _, b"office:meta") => Some("Document properties"),
        ("TCX", 1, _, b"Author") => Some("Recording application"),
        ("TCX", 3, b"Activity", b"Creator") => Some("Recording device"),
        ("XSPF", 1, _, b"creator" | b"annotation" | b"date") => Some("Playlist properties"),
        ("KRA", 1, _, b"author") => Some("Author"),
        (
            "KRA",
            2,
            b"about",
            b"initial-creator" | b"creation-date" | b"date" | b"editing-cycles" | b"editing-time",
        ) => Some("Krita editing history"),
        _ => None,
    }
}

fn payload(format: &str, name: &[u8]) -> bool {
    matches!(
        (format, name),
        ("FODT" | "FODS" | "FODP" | "FODG", b"office:body")
            | ("TCX", b"Activities" | b"Courses" | b"Workouts" | b"Folders")
            | ("XSPF", b"trackList")
            | ("draw.io", b"diagram")
    )
}

// Even a new LibreOffice document contains an empty Basic library. Accept
// just the placeholder, never a module, a linked library or a script body.
fn empty_basic(reader: &mut Reader<&[u8]>, node: &BytesStart<'_>) -> io::Result<()> {
    let error = "Unsupported document script.";
    let mut attrs = node.attributes();
    let lang = attrs.next().ok_or_else(bad)?.map_err(|_| bad())?;
    require(
        lang.key.into_inner().as_bytes() == b"script:language"
            && lang.value.as_bytes() == b"ooo:Basic"
            && attrs.next().is_none(),
        error,
    )?;
    let mut placeholder = false;
    loop {
        match reader.read_event().map_err(|_| bad())? {
            Event::Text(t) if t.trim_ascii().is_empty() => (),
            Event::Empty(n) if !placeholder && n.name().as_ref() == "ooo:libraries" => {
                for a in n.attributes() {
                    let a = a.map_err(|_| bad())?;
                    require(
                        matches!(a.key.into_inner().as_bytes(), b"xmlns:ooo" | b"xmlns:xlink"),
                        error,
                    )?;
                }
                placeholder = true;
            }
            Event::End(e) if placeholder && e.name().as_ref() == "office:script" => return Ok(()),
            _ => return Err(invalid(error)),
        }
    }
}

pub(super) fn rewrite(data: &[u8], w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    require(
        !data.contains(&0) && std::str::from_utf8(data).is_ok(),
        "Expected UTF-8 XML.",
    )?;
    let data = if let Some(rest) = data.strip_prefix(BOM) {
        w.write_all(BOM)?;
        rest
    } else {
        data
    };
    let mut reader = Reader::from_reader(data);
    let mut parents: Vec<&[u8]> = Vec::new();
    let mut seen = false;
    // Krita stores the painting in maindoc.xml. Its properties may be empty.
    let mut body = info.format == "KRA";
    let mut copy_from = 0;
    let mut skip = None;
    loop {
        let from = reader.buffer_position() as usize;
        let ev = reader.read_event().map_err(|_| bad())?;
        let to = reader.buffer_position() as usize;
        let depth = parents.len();
        match ev {
            Event::DocType(d) => {
                // Krita emits a public document-info doctype. Never resolve a DTD.
                require(
                    info.format == "KRA"
                        && !seen
                        && d.as_bytes().starts_with(b"document-info")
                        && !d.as_bytes().contains(&b'['),
                    "Unsupported XML doctype.",
                )?;
            }
            ref e @ (Event::Start(ref node) | Event::Empty(ref node)) => {
                let empty = matches!(e, Event::Empty(_));
                let key = node.name();
                let name = key.into_inner().as_bytes();
                require(
                    depth < 128 && name.len() <= 256 && to - from <= 1024 * 1024,
                    "Oversized XML element.",
                )?;
                if name == b"office:script" {
                    require(
                        !empty && depth == 2 && parents[1] == b"office:scripts",
                        "Unexpected script.",
                    )?;
                    empty_basic(&mut reader, node)?;
                    continue;
                }
                require(
                    !matches!(
                        node.local_name().into_inner().as_bytes(),
                        b"Signature" | b"signature" | b"encryption-data"
                    ),
                    "Signed or encrypted document.",
                )?;
                if depth == 0 {
                    require(!seen && !empty, "Unexpected document root.")?;
                    seen = true;
                    w.write_all(&data[copy_from..from])?;
                    copy_from = if root(node, w, info)? { to } else { from };
                } else if skip.is_none() {
                    if depth == 1 && payload(info.format, name) {
                        body = true;
                    }
                    if let Some(label) = target(info.format, depth, parents[depth - 1], name) {
                        w.write_all(&data[copy_from..from])?;
                        if empty {
                            info.block(label, to - from);
                            copy_from = to;
                        } else {
                            skip = Some((depth, from, label));
                        }
                    }
                }
                if !empty {
                    // Preserve just the names needed for scoping or preview.
                    let parent = if skip.is_some() && info.capturing()
                        || matches!(name, b"Activity" | b"about" | b"office:scripts")
                    {
                        data.get(from + 1..from + 1 + name.len()).ok_or_else(bad)?
                    } else {
                        b"".as_slice()
                    };
                    parents.push(parent);
                }
            }
            Event::End(_) => {
                parents.pop().ok_or_else(bad)?;
                if let Some((level, start, label)) = skip {
                    if parents.len() == level {
                        info.block(label, to - start);
                        copy_from = to;
                        skip = None;
                    }
                }
            }
            Event::Text(ref v) if depth == 0 => {
                require(v.trim_ascii().is_empty(), "Text outside document root.")?
            }
            Event::Text(ref v)
                if skip.is_some() && info.capturing() && !v.trim_ascii().is_empty() =>
            {
                if let Some(name) = parents.last() {
                    info.text(&String::from_utf8_lossy(name), v.as_bytes());
                }
            }
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => return Err(bad()),
            Event::Eof => {
                require(
                    seen && body && depth == 0 && skip.is_none(),
                    "Missing or incomplete document body.",
                )?;
                w.write_all(&data[copy_from..])?;
                return Ok(());
            }
            _ => (),
        }
    }
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(size <= MAX_DOCUMENT, "XML document is too large.")?;
    r.rewind()?;
    let mut bytes = vec![0; size as usize];
    r.read_exact(&mut bytes)?;
    rewrite(&bytes, w, info)
}
