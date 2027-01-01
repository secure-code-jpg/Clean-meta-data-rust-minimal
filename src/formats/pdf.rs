// SPDX-License-Identifier: GPL-3.0-only
//! PDF document info and XMP. Page streams are kept. Already-clean files are copied.
use super::*;
use lopdf::{Document, Object};

const MAX_FILE: usize = 32 * 1024 * 1024;

const FIELDS: &[(&[u8], &str)] = &[
    (b"Author", "Author"),
    (b"Creator", "Creator"),
    (b"Producer", "Producer"),
    (b"Title", "Title"),
    (b"Subject", "Subject"),
    (b"Keywords", "Keywords"),
    (b"CreationDate", "CreationDate"),
    (b"ModDate", "ModDate"),
];

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
}

fn signed(doc: &Document) -> bool {
    doc.objects.values().any(|obj| {
        let dict = match obj {
            Object::Dictionary(dict) => dict,
            Object::Stream(stream) => &stream.dict,
            _ => return false,
        };
        dict.has(b"ByteRange")
            || matches!(dict.get(b"Type"), Ok(Object::Name(name)) if name == b"Sig")
    })
}

fn preview_info(doc: &Document, obj: &Object, info: &mut Report) {
    let dict = match obj {
        Object::Dictionary(dict) => Some(dict),
        Object::Reference(id) => doc.objects.get(id).and_then(|o| o.as_dict().ok()),
        _ => None,
    };
    let Some(dict) = dict else {
        return;
    };
    for (key, label) in FIELDS {
        if let Ok(value) = dict.get(key) {
            let resolved = match value {
                Object::Reference(id) => doc.get_object(*id).unwrap_or(value),
                other => other,
            };
            if let Object::String(bytes, _) | Object::Name(bytes) = resolved {
                if let Some(utf16) = bytes.strip_prefix(&[0xfe, 0xff]) {
                    let (pairs, tail) = utf16.as_chunks::<2>();
                    let words = pairs.iter().take(512).copied().map(u16::from_be_bytes);
                    let text: String = char::decode_utf16(words)
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .collect();
                    info.truncated |= !tail.is_empty() || utf16.len() > 1024;
                    info.row(label, &text);
                } else {
                    info.text(label, bytes);
                }
            }
        }
    }
}

fn preview_xmp(doc: &Document, obj: &Object, info: &mut Report) {
    let bytes = match obj {
        Object::Stream(stream) => stream.content.as_slice(),
        Object::Reference(id) => match doc.objects.get(id) {
            Some(Object::Stream(stream)) => stream.content.as_slice(),
            _ => return,
        },
        _ => return,
    };
    info.text("XMP", bytes);
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require((8..=MAX_FILE).contains(&size), "Unsupported PDF size.")?;
    r.rewind()?;
    let mut data = vec![0; size];
    r.read_exact(&mut data)?;
    let mut doc = Document::load_mem(&data).map_err(|_| invalid("Unsupported PDF."))?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(invalid("Encrypted PDFs cannot be rewritten."));
    }
    if signed(&doc) {
        return Err(invalid("Signed PDFs cannot be rewritten."));
    }
    info.format = "PDF";
    if info.policy.enabled(Category::PdfInfo) {
        if let Ok(obj) = doc.trailer.get(b"Info") {
            if info.preview {
                if info.capturing() {
                    preview_info(&doc, obj, info);
                }
            } else {
                if let Ok(id) = obj.as_reference() {
                    doc.delete_object(id);
                }
                doc.trailer.remove(b"Info");
            }
            info.block("PDF info", 1);
        }
    }
    if info.policy.enabled(Category::Xmp) {
        if let Ok(obj) = doc.catalog().and_then(|catalog| catalog.get(b"Metadata")) {
            if info.preview {
                if info.capturing() {
                    preview_xmp(&doc, obj, info);
                }
            } else {
                if let Ok(id) = obj.as_reference() {
                    doc.delete_object(id);
                }
                doc.catalog_mut()
                    .map_err(|_| invalid("Invalid PDF catalog."))?
                    .remove(b"Metadata");
            }
            info.block("PDF metadata", 1);
        }
    }
    if info.preview {
        return Ok(());
    }
    if info.blocks == 0 {
        w.write_all(&data)?;
        return Ok(());
    }
    drop(data);
    doc.save_to(w)
        .map_err(|_| invalid("Could not rewrite the PDF."))?;
    Ok(())
}
