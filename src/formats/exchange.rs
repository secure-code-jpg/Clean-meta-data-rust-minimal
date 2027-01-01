// SPDX-License-Identifier: GPL-3.0-only
//! Wavefront text meshes and materials, and CUE audio indexes.
//! Preserve all non-targeted lines including their exact whitespace and endings.
use super::*;

const BOM: &[u8] = b"\xef\xbb\xbf";

fn fields(line: &[u8]) -> impl Iterator<Item = &[u8]> + Clone {
    line.split(u8::is_ascii_whitespace)
        .filter(|f| !f.is_empty())
}

fn is_vertex<'a>(mut parts: impl Iterator<Item = &'a [u8]>) -> bool {
    (0..3).all(|_| {
        parts.next().is_some_and(|bytes| {
            bytes.len() <= 64
                && std::str::from_utf8(bytes)
                    .ok()
                    .and_then(|n| n.parse::<f64>().ok())
                    .is_some_and(f64::is_finite)
        })
    })
}

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    if bytes.contains(&0) {
        return None;
    }
    let mut file = false;
    for line in bytes.split(|&b| b == b'\n') {
        let mut parts = fields(line);
        let Some(word) = parts.next() else { continue };
        if word.starts_with(b"#") {
            continue;
        }
        if word == b"v" && is_vertex(parts.clone()) {
            return Some("OBJ");
        }
        if word == b"newmtl" && parts.next().is_some() {
            return Some("MTL");
        }
        if word.eq_ignore_ascii_case(b"FILE") && parts.next().is_some() {
            file = true;
        }
        if file
            && word.eq_ignore_ascii_case(b"TRACK")
            && parts
                .next()
                .is_some_and(|n| n.iter().all(u8::is_ascii_digit))
            && parts
                .next()
                .is_some_and(|v| v.eq_ignore_ascii_case(b"AUDIO"))
        {
            return Some("CUE");
        }
    }
    None
}

fn cue_field(line: &[u8]) -> bool {
    let mut tokens = fields(line);
    let Some(key) = tokens.next() else {
        return false;
    };
    if key.eq_ignore_ascii_case(b"REM") {
        return tokens.next().is_some_and(|name| {
            [
                b"COMMENT".as_slice(),
                b"DATE",
                b"GENRE",
                b"DISCID",
                b"COMPOSER",
            ]
            .iter()
            .any(|k| name.eq_ignore_ascii_case(k))
        });
    }
    [b"PERFORMER".as_slice(), b"SONGWRITER", b"ISRC", b"CATALOG"]
        .iter()
        .any(|k| key.eq_ignore_ascii_case(k))
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let cue = info.format == "CUE";
    let limit = if cue {
        8 * 1024 * 1024
    } else {
        1024 * 1024 * 1024
    };
    require(
        r.seek(SeekFrom::End(0))? <= limit,
        "Text file is too large.",
    )?;
    r.rewind()?;
    let mut first = true;
    let mut continued = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let len = (&mut *r)
            .take(1024 * 1024 + 1)
            .read_until(b'\n', &mut line)?;
        if len == 0 {
            break;
        }
        require(
            len <= 1024 * 1024 && !line.contains(&0),
            "Invalid or oversized text record.",
        )?;
        let mut raw = &line[..];
        if first {
            first = false;
            if let Some(rest) = raw.strip_prefix(BOM) {
                w.write_all(BOM)?;
                raw = rest;
            }
        }
        // A bare CR could put content on the same physical line as a comment.
        let record = raw.strip_suffix(b"\n").unwrap_or(raw);
        let record = record.strip_suffix(b"\r").unwrap_or(record);
        require(!record.contains(&b'\r'), "Unsupported line ending.")?;
        let body = record.trim_ascii();
        // Special extensions such as ZBrush #MRGB carry vertex colors.
        let comment = body.starts_with(b"#")
            && !body.starts_with(b"#MRGB")
            && !body.starts_with(b"#@")
            && !body.starts_with(b"#!");
        let drop = if cue {
            cue_field(body)
        } else {
            !continued && comment
        };
        if drop {
            let label = if cue {
                "Cue sheet field"
            } else {
                "Model comment"
            };
            info.block(label, raw.len());
            info.text("Value", body);
        } else {
            w.write_all(raw)?;
        }
        continued = !cue && !drop && body.ends_with(b"\\");
    }
    Ok(())
}
