// SPDX-License-Identifier: GPL-3.0-only
//! Text containers. Bytes outside the targeted fields are copied unchanged.
use super::*;

const MAX_TAG: usize = 1024 * 1024;

pub(super) fn text_kind(bytes: &[u8]) -> Option<&'static str> {
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let body = trim_ascii(body);
    if body.starts_with(b"{\\rtf") {
        Some("RTF")
    } else if looks_svg(body) {
        Some("SVG")
    } else if looks_html(body) {
        Some("HTML")
    } else if let Some(kind) = looks_feed(body) {
        Some(kind)
    } else if looks_sha256(body) {
        Some("SHA256")
    } else if looks_patch(body) {
        Some("Patch")
    } else if looks_mbox(body) {
        Some("MBOX")
    } else if looks_begin(body, b"BEGIN:VCALENDAR") {
        Some("ICS")
    } else if looks_begin(body, b"BEGIN:VCARD") {
        Some("vCard")
    } else if looks_eml(bytes) {
        Some("EML")
    } else if looks_debian(body) {
        Some("Debian")
    } else if looks_shell(body) {
        Some("Shell")
    } else if looks_obf(body) {
        Some("OBF")
    } else if looks_txt(body) {
        Some("TXT")
    } else {
        None
    }
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let n = bytes
        .iter()
        .take(64)
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    &bytes[n..]
}

fn starts_name(bytes: &[u8], name: &[u8]) -> bool {
    bytes.len() >= name.len()
        && bytes[..name.len()].eq_ignore_ascii_case(name)
        && bytes
            .get(name.len())
            .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
}

fn looks_svg(bytes: &[u8]) -> bool {
    starts_name(bytes, b"<svg")
        || ((bytes.starts_with(b"<?xml")
            || bytes[..bytes.len().min(9)].eq_ignore_ascii_case(b"<!DOCTYPE"))
            && bytes.windows(4).any(|w| w.eq_ignore_ascii_case(b"<svg")))
}

fn looks_html(bytes: &[u8]) -> bool {
    starts_name(bytes, b"<html")
        || bytes.len() >= 14 && bytes[..14].eq_ignore_ascii_case(b"<!DOCTYPE html")
}

fn looks_eml(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    let line_end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(bytes.len());
    let colon = bytes[..line_end].iter().position(|&b| b == b':');
    let Some(colon) = colon else { return false };
    if colon == 0
        || !bytes[..colon]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    {
        return false;
    }
    header_present(bytes, b"from")
        && [
            "subject",
            "date",
            "mime-version",
            "content-type",
            "received",
        ]
        .into_iter()
        .any(|name| header_present(bytes, name.as_bytes()))
}

fn header_present(bytes: &[u8], name: &[u8]) -> bool {
    let lower = bytes.to_ascii_lowercase();
    lower.windows(name.len() + 1).enumerate().any(|(i, w)| {
        w.starts_with(name) && w[name.len()] == b':' && (i == 0 || lower[i - 1] == b'\n')
    })
}

fn copy_bom(src: &mut Ahead<impl BufRead>, w: &mut impl Write) -> io::Result<()> {
    if src.pull(3)? >= 3 && src.bytes().starts_with(b"\xef\xbb\xbf") {
        src.copy(3, w)?;
    }
    Ok(())
}

fn read_tag(src: &mut Ahead<impl BufRead>) -> io::Result<Vec<u8>> {
    let mut tag = Vec::new();
    let mut quote = 0u8;
    loop {
        require(src.pull(1)? >= 1, "Unclosed markup tag.")?;
        let b = src.bytes()[0];
        src.advance(1);
        tag.push(b);
        require(tag.len() <= MAX_TAG, "Markup tag is too large.")?;
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            continue;
        }
        if matches!(b, b'"' | b'\'') {
            quote = b;
        } else if b == b'>' {
            return Ok(tag);
        }
    }
}

fn tag_name(tag: &[u8]) -> &[u8] {
    let mut i = 1;
    if tag.get(1) == Some(&b'/') {
        i = 2;
    }
    let start = i;
    while tag
        .get(i)
        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'-' | b'_'))
    {
        i += 1;
    }
    &tag[start..i]
}

fn is_end(tag: &[u8]) -> bool {
    tag.get(1) == Some(&b'/')
}

fn is_empty(tag: &[u8]) -> bool {
    let mut quote = 0u8;
    let mut slash = false;
    for &b in tag {
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = b,
            b'/' => slash = true,
            b'>' => return slash,
            _ if !b.is_ascii_whitespace() => slash = false,
            _ => {}
        }
    }
    false
}

fn eq_name(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn drop_comment(src: &mut Ahead<impl BufRead>, info: &mut Report) -> io::Result<()> {
    require(
        src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--"),
        "Broken comment.",
    )?;
    src.advance(4);
    let mut n = 4usize;
    loop {
        require(src.pull(3)? >= 3, "Unclosed comment.")?;
        if src.bytes().starts_with(b"-->") {
            src.advance(3);
            info.block("Comment", n + 3);
            return Ok(());
        }
        src.advance(1);
        n += 1;
        require(n <= MAX_TAG, "Comment is too large.")?;
    }
}

fn copy_cdata(src: &mut Ahead<impl BufRead>, w: &mut impl Write) -> io::Result<()> {
    require(src.pull(9)? >= 9, "Truncated CDATA.")?;
    src.copy(9, w)?;
    loop {
        require(src.pull(3)? >= 3, "Unclosed CDATA.")?;
        if src.bytes().starts_with(b"]]>") {
            return src.copy(3, w);
        }
        src.copy(1, w)?;
    }
}

fn copy_raw(src: &mut Ahead<impl BufRead>, w: &mut impl Write, name: &[u8]) -> io::Result<()> {
    let needle = name.len() + 2;
    loop {
        if src.pull(needle + 1)? < needle {
            return Err(invalid("Unclosed embedded text."));
        }
        let bytes = src.bytes();
        let closed = bytes.len() >= needle
            && bytes[0] == b'<'
            && bytes[1] == b'/'
            && bytes[2..needle].eq_ignore_ascii_case(name)
            && bytes
                .get(needle)
                .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'));
        if closed {
            return Ok(());
        }
        src.copy(1, w)?;
    }
}

fn attr_value<'a>(tag: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let lower = tag.to_ascii_lowercase();
    let mut i = 0;
    while i + key.len() < lower.len() {
        if lower[i..].starts_with(key)
            && (i == 0 || lower[i - 1].is_ascii_whitespace())
            && lower.get(i + key.len()) == Some(&b'=')
        {
            i += key.len() + 1;
            if matches!(tag.get(i), Some(b'"' | b'\'')) {
                let q = tag[i];
                i += 1;
                let end = tag[i..].iter().position(|&b| b == q)?;
                return Some(&tag[i..i + end]);
            }
            let end = tag[i..]
                .iter()
                .position(|b| b.is_ascii_whitespace() || *b == b'>')
                .unwrap_or(tag.len() - i);
            return Some(&tag[i..i + end]);
        }
        i += 1;
    }
    None
}

fn html_meta(tag: &[u8]) -> bool {
    if !eq_name(tag_name(tag), b"meta") {
        return false;
    }
    let Some(value) = attr_value(tag, b"name").or_else(|| attr_value(tag, b"property")) else {
        return false;
    };
    matches!(
        value.to_ascii_lowercase().as_slice(),
        b"author"
            | b"generator"
            | b"creator"
            | b"application-name"
            | b"owner"
            | b"reply-to"
            | b"dcterms.creator"
            | b"dcterms.date"
            | b"dcterms.publisher"
    )
}

pub(super) fn html(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut src = Ahead::new(r);
    copy_bom(&mut src, w)?;
    loop {
        if src.pull(1)? == 0 {
            return Ok(());
        }
        if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
            drop_comment(&mut src, info)?;
            continue;
        }
        if src.pull(9)? >= 9 && src.bytes().starts_with(b"<![CDATA[") {
            copy_cdata(&mut src, w)?;
            continue;
        }
        if src.bytes()[0] != b'<' {
            src.copy(1, w)?;
            continue;
        }
        let tag = read_tag(&mut src)?;
        let name = tag_name(&tag).to_vec();
        if html_meta(&tag) {
            info.block("HTML metadata", tag.len());
            if let Some(content) = attr_value(&tag, b"content") {
                info.text("Content", content);
            }
            continue;
        }
        w.write_all(&tag)?;
        if !is_end(&tag)
            && !is_empty(&tag)
            && (eq_name(&name, b"script") || eq_name(&name, b"style"))
        {
            copy_raw(&mut src, w, &name)?;
        }
    }
}

fn split_name(name: &[u8]) -> (&[u8], &[u8]) {
    match name.iter().position(|&b| b == b':') {
        Some(i) => (&name[..i], &name[i + 1..]),
        None => (b"", name),
    }
}

fn drop_svg_element(name: &[u8]) -> bool {
    let (prefix, local) = split_name(name);
    local == b"metadata" || prefix == b"inkscape" || prefix == b"sodipodi"
}

fn drop_svg_attr(name: &[u8]) -> bool {
    let (prefix, local) = split_name(name);
    prefix == b"inkscape"
        || prefix == b"sodipodi"
        || (prefix == b"xmlns" && (local == b"inkscape" || local == b"sodipodi"))
}

fn cleaned_tag(tag: &[u8]) -> io::Result<(Vec<u8>, bool)> {
    let mut out = Vec::with_capacity(tag.len());
    let mut i = 0;
    while i < tag.len() && !tag[i].is_ascii_whitespace() && !matches!(tag[i], b'>' | b'/') {
        out.push(tag[i]);
        i += 1;
    }
    let mut removed = false;
    while i < tag.len() {
        let start = i;
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= tag.len() || matches!(tag[i], b'>' | b'/') {
            out.extend_from_slice(&tag[start..]);
            break;
        }
        let name_at = i;
        while i < tag.len()
            && !tag[i].is_ascii_whitespace()
            && !matches!(tag[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let name = &tag[name_at..i];
        if i < tag.len() && tag[i] == b'=' {
            i += 1;
            if i < tag.len() && matches!(tag[i], b'"' | b'\'') {
                let q = tag[i];
                i += 1;
                while i < tag.len() && tag[i] != q {
                    i += 1;
                }
                require(i < tag.len(), "Unclosed attribute.")?;
                i += 1;
            } else {
                while i < tag.len() && !tag[i].is_ascii_whitespace() && tag[i] != b'>' {
                    i += 1;
                }
            }
        }
        if drop_svg_attr(name) {
            removed = true;
        } else {
            out.extend_from_slice(&tag[start..i]);
        }
    }
    Ok((out, removed))
}

fn skip_svg_element(
    src: &mut Ahead<impl BufRead>,
    name: &[u8],
    info: &mut Report,
) -> io::Result<()> {
    let mut depth = 1i32;
    let mut n = 0usize;
    while depth > 0 {
        if src.pull(1)? == 0 {
            return Err(invalid("Unclosed SVG element."));
        }
        if src.bytes()[0] != b'<' {
            src.advance(1);
            n += 1;
            require(n <= 2 * 1024 * 1024, "SVG element is too large.")?;
            continue;
        }
        let tag = read_tag(src)?;
        n += tag.len();
        let current = tag_name(&tag);
        if is_end(&tag) {
            if current == name {
                depth -= 1;
            }
        } else if current == name && !is_empty(&tag) {
            depth += 1;
        }
    }
    info.block("SVG metadata", n);
    Ok(())
}

pub(super) fn svg(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut src = Ahead::new(r);
    copy_bom(&mut src, w)?;
    loop {
        if src.pull(1)? == 0 {
            return Ok(());
        }
        if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
            drop_comment(&mut src, info)?;
            continue;
        }
        if src.pull(9)? >= 9 && src.bytes().starts_with(b"<![CDATA[") {
            copy_cdata(&mut src, w)?;
            continue;
        }
        if src.bytes()[0] != b'<' {
            src.copy(1, w)?;
            continue;
        }
        let tag = read_tag(&mut src)?;
        let name = tag_name(&tag).to_vec();
        if !is_end(&tag) && drop_svg_element(&name) {
            if is_empty(&tag) {
                info.block("SVG metadata", tag.len());
            } else {
                skip_svg_element(&mut src, &name, info)?;
            }
            continue;
        }
        let (cleaned, removed) = if is_end(&tag) {
            (tag.clone(), false)
        } else {
            cleaned_tag(&tag)?
        };
        if removed {
            info.block("SVG editor attribute", tag.len() - cleaned.len());
            w.write_all(&cleaned)?;
        } else {
            w.write_all(&tag)?;
        }
    }
}

fn read_line(src: &mut Ahead<impl BufRead>) -> io::Result<Option<Vec<u8>>> {
    if src.pull(1)? == 0 {
        return Ok(None);
    }
    let mut line = Vec::new();
    loop {
        require(
            src.pull(1)? >= 1 || !line.is_empty(),
            "Truncated email line.",
        )?;
        if src.available() == 0 {
            return Ok(Some(line));
        }
        let b = src.bytes()[0];
        src.advance(1);
        line.push(b);
        require(line.len() <= MAX_TAG, "Email header is too large.")?;
        if b == b'\n' {
            return Ok(Some(line));
        }
    }
}

fn strip_email_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("x-")
        || matches!(
            n.as_str(),
            "received"
                | "return-path"
                | "delivered-to"
                | "user-agent"
                | "message-id"
                | "dkim-signature"
                | "authentication-results"
                | "received-spf"
                | "domainkey-signature"
                | "arc-seal"
                | "arc-message-signature"
                | "arc-authentication-results"
        )
}

pub(super) fn eml(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut src = Ahead::new(r);
    copy_bom(&mut src, w)?;
    let mut separated = false;
    while let Some(mut field) = read_line(&mut src)? {
        if field == b"\n" || field == b"\r\n" {
            w.write_all(&field)?;
            separated = true;
            break;
        }
        loop {
            if src.pull(1)? == 0 {
                break;
            }
            if !matches!(src.bytes()[0], b' ' | b'\t') {
                break;
            }
            let Some(more) = read_line(&mut src)? else {
                break;
            };
            field.extend_from_slice(&more);
        }
        let colon = field
            .iter()
            .position(|&b| b == b':')
            .ok_or_else(|| invalid("Invalid email header."))?;
        let name =
            std::str::from_utf8(&field[..colon]).map_err(|_| invalid("Invalid email header."))?;
        require(
            !name.is_empty() && !name.as_bytes().iter().any(u8::is_ascii_whitespace),
            "Invalid email header.",
        )?;
        if strip_email_header(name) {
            info.block(name, field.len());
            info.text(name, &field);
        } else {
            w.write_all(&field)?;
        }
    }
    require(separated, "Email has no header terminator.")?;
    src.copy_rest(w)
}

fn first_line(bytes: &[u8]) -> &[u8] {
    let n = bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(bytes.len());
    bytes[..n].strip_suffix(b"\r").unwrap_or(&bytes[..n])
}

fn looks_begin(bytes: &[u8], marker: &[u8]) -> bool {
    let line = first_line(bytes);
    line.len() >= marker.len()
        && line[..marker.len()].eq_ignore_ascii_case(marker)
        && line
            .get(marker.len())
            .is_none_or(|b| b.is_ascii_whitespace())
}

fn looks_mbox(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"From ") || bytes.contains(&0) {
        return false;
    }
    let Some(nl) = bytes.iter().position(|&b| b == b'\n') else {
        return false;
    };
    let line = first_line(&bytes[nl + 1..]);
    let Some(colon) = line.iter().position(|&b| b == b':') else {
        return false;
    };
    colon > 0
        && line[..colon]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

fn has_tag(bytes: &[u8], name: &[u8]) -> bool {
    let lower = bytes.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut i = 0;
    while i + needle.len() < lower.len() {
        if lower[i] == b'<'
            && lower[i + 1..].starts_with(&needle)
            && lower
                .get(i + 1 + needle.len())
                .is_none_or(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
        {
            return true;
        }
        i += 1;
    }
    false
}

fn looks_feed(bytes: &[u8]) -> Option<&'static str> {
    if !bytes.starts_with(b"<") {
        return None;
    }
    let window = &bytes[..bytes.len().min(2048)];
    if has_tag(window, b"rss") {
        Some("RSS")
    } else if has_tag(window, b"feed") {
        Some("Atom")
    } else {
        None
    }
}

fn pgp_armor(bytes: &[u8]) -> bool {
    let marker = b"-----BEGIN PGP";
    bytes.windows(marker.len()).any(|part| part == marker)
}

fn looks_debian(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) || pgp_armor(bytes) {
        return false;
    }
    let line = first_line(bytes);
    let Some(colon) = line.iter().position(|&b| b == b':') else {
        return false;
    };
    if colon == 0
        || !line[..colon]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    {
        return false;
    }
    header_present(bytes, b"version")
        && (header_present(bytes, b"package")
            || header_present(bytes, b"source")
            || header_present(bytes, b"format"))
}

fn property_name(field: &[u8]) -> Option<String> {
    let end = field
        .iter()
        .position(|&b| matches!(b, b':' | b';' | b'\n' | b'\r'))?;
    if !matches!(field[end], b':' | b';') {
        return None;
    }
    let raw = &field[..end];
    let local = raw.rsplit(|&b| b == b'.').next().unwrap_or(raw);
    if local.is_empty()
        || !local
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    {
        return None;
    }
    String::from_utf8(local.to_ascii_lowercase()).ok()
}

fn rewrite_fields(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
    pgp: bool,
    drop_name: impl Fn(&str) -> bool,
) -> io::Result<()> {
    let mut src = Ahead::new(r);
    copy_bom(&mut src, w)?;
    while let Some(mut field) = read_line(&mut src)? {
        if field == b"\n" || field == b"\r\n" {
            w.write_all(&field)?;
            continue;
        }
        loop {
            if src.pull(1)? == 0 {
                break;
            }
            if !matches!(src.bytes()[0], b' ' | b'\t') {
                break;
            }
            let Some(more) = read_line(&mut src)? else {
                break;
            };
            field.extend_from_slice(&more);
        }
        if pgp && field.starts_with(b"-----BEGIN PGP") {
            return Err(invalid("Signed Debian files are unsupported."));
        }
        if let Some(name) = property_name(&field) {
            if drop_name(&name) {
                info.block(&name, field.len());
                info.text(&name, &field);
                continue;
            }
        }
        w.write_all(&field)?;
    }
    Ok(())
}

fn identity_field(name: &str) -> bool {
    name == "prodid" || name.starts_with("x-")
}

pub(super) fn calendar(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    rewrite_fields(r, w, info, false, identity_field)
}

pub(super) fn vcard(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    rewrite_fields(r, w, info, false, identity_field)
}

fn debian_field(name: &str) -> bool {
    matches!(name, "changed-by" | "uploaders" | "maintainer") || name.starts_with("x-")
}

pub(super) fn debian(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    rewrite_fields(r, w, info, true, debian_field)
}

pub(super) fn mbox(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut src = Ahead::new(r);
    let mut line = read_line(&mut src)?.ok_or_else(|| invalid("Empty mailbox."))?;
    require(line.starts_with(b"From "), "Unsupported mailbox.")?;
    loop {
        w.write_all(&line)?;
        let mut separated = false;
        while let Some(mut field) = read_line(&mut src)? {
            if field == b"\n" || field == b"\r\n" {
                w.write_all(&field)?;
                separated = true;
                break;
            }
            loop {
                if src.pull(1)? == 0 {
                    break;
                }
                if !matches!(src.bytes()[0], b' ' | b'\t') {
                    break;
                }
                let Some(more) = read_line(&mut src)? else {
                    break;
                };
                field.extend_from_slice(&more);
            }
            let colon = field
                .iter()
                .position(|&b| b == b':')
                .ok_or_else(|| invalid("Invalid mailbox header."))?;
            let name = std::str::from_utf8(&field[..colon])
                .map_err(|_| invalid("Invalid mailbox header."))?;
            require(
                !name.is_empty() && !name.as_bytes().iter().any(u8::is_ascii_whitespace),
                "Invalid mailbox header.",
            )?;
            if strip_email_header(name) {
                info.block(name, field.len());
                info.text(name, &field);
            } else {
                w.write_all(&field)?;
            }
        }
        require(separated, "Mailbox message has no header terminator.")?;
        loop {
            let Some(next) = read_line(&mut src)? else {
                return Ok(());
            };
            if next.starts_with(b"From ") {
                line = next;
                break;
            }
            w.write_all(&next)?;
        }
    }
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b':').next().unwrap_or(name)
}

fn drop_feed(name: &[u8], rss: bool) -> bool {
    let local = local_name(name);
    if rss {
        local.eq_ignore_ascii_case(b"generator")
            || local.eq_ignore_ascii_case(b"managingEditor")
            || local.eq_ignore_ascii_case(b"webMaster")
            || local.eq_ignore_ascii_case(b"lastBuildDate")
    } else {
        local.eq_ignore_ascii_case(b"generator")
    }
}

fn discard_comment(src: &mut Ahead<impl BufRead>) -> io::Result<usize> {
    require(
        src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--"),
        "Broken comment.",
    )?;
    src.advance(4);
    let mut n = 4usize;
    loop {
        require(src.pull(3)? >= 3, "Unclosed comment.")?;
        if src.bytes().starts_with(b"-->") {
            src.advance(3);
            return Ok(n + 3);
        }
        src.advance(1);
        n += 1;
        require(n <= MAX_TAG, "Comment is too large.")?;
    }
}

fn skip_feed_element(src: &mut Ahead<impl BufRead>, name: &[u8]) -> io::Result<usize> {
    let mut depth = 1i32;
    let mut n = 0usize;
    while depth > 0 {
        if src.pull(1)? == 0 {
            return Err(invalid("Unclosed feed element."));
        }
        if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
            n += discard_comment(src)?;
            continue;
        }
        if src.bytes()[0] != b'<' {
            src.advance(1);
            n += 1;
            require(n <= 2 * 1024 * 1024, "Feed element is too large.")?;
            continue;
        }
        let tag = read_tag(src)?;
        n += tag.len();
        let current = tag_name(&tag);
        if is_end(&tag) {
            if local_name(current).eq_ignore_ascii_case(local_name(name)) {
                depth -= 1;
            }
        } else if local_name(current).eq_ignore_ascii_case(local_name(name)) && !is_empty(&tag) {
            depth += 1;
        }
    }
    Ok(n)
}

pub(super) fn feed(r: &mut impl BufRead, w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let rss = info.format == "RSS";
    let mut src = Ahead::new(r);
    copy_bom(&mut src, w)?;
    loop {
        if src.pull(1)? == 0 {
            return Ok(());
        }
        if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
            drop_comment(&mut src, info)?;
            continue;
        }
        if src.pull(9)? >= 9 && src.bytes().starts_with(b"<![CDATA[") {
            copy_cdata(&mut src, w)?;
            continue;
        }
        if src.bytes()[0] != b'<' {
            src.copy(1, w)?;
            continue;
        }
        let tag = read_tag(&mut src)?;
        let name = tag_name(&tag).to_vec();
        if !is_end(&tag) && drop_feed(&name, rss) {
            let mut n = tag.len();
            if !is_empty(&tag) {
                n += skip_feed_element(&mut src, &name)?;
            }
            let label = String::from_utf8_lossy(local_name(&name));
            info.block(&label, n);
            continue;
        }
        w.write_all(&tag)?;
    }
}

fn has_git_diff(bytes: &[u8]) -> bool {
    [b"diff --git ".as_slice(), b"diff -- git "]
        .iter()
        .any(|marker| bytes.windows(marker.len()).any(|part| part == *marker))
}
const TEXT_LIMIT: u64 = 32 * 1024 * 1024;
const OBF_KEYS: [&[u8]; 4] = [b"author_name", b"author_url", b"author_email", b"email"];

fn limit_text(r: &mut (impl Seek + Read), max: u64) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((1..=max).contains(&size), "Text file is too large.")?;
    r.rewind()?;
    Ok(())
}

fn strip_ending(line: &[u8]) -> &[u8] {
    let body = line.strip_suffix(b"\n").unwrap_or(line);
    body.strip_suffix(b"\r").unwrap_or(body)
}

fn ending_of(line: &[u8]) -> &[u8] {
    if line.ends_with(b"\r\n") {
        b"\r\n"
    } else if line.ends_with(b"\n") {
        b"\n"
    } else {
        b""
    }
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let n = bytes
        .iter()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    &bytes[n..]
}

fn starts_word(text: &[u8], word: &[u8]) -> bool {
    text.len() >= word.len()
        && text[..word.len()].eq_ignore_ascii_case(word)
        && text
            .get(word.len())
            .is_none_or(|b| !b.is_ascii_alphanumeric())
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn hash_line(line: &[u8]) -> bool {
    if let Some(rest) = line.strip_prefix(b"SHA256 (") {
        let Some(at) = rest.windows(4).position(|w| w == b") = ") else {
            return false;
        };
        let hex = &rest[at + 4..];
        return hex.len() == 64 && hex.iter().copied().all(is_hex);
    }
    if line.len() == 64 && line.iter().copied().all(is_hex) {
        return true;
    }
    if line.len() > 64 && line[..64].iter().copied().all(is_hex) {
        let sep = line[64];
        return matches!(sep, b' ' | b'\t' | b'*');
    }
    false
}

fn looks_sha256(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    let mut saw = false;
    let mut start = 0;
    let partial_tail = bytes.len() >= 4096 && !bytes.ends_with(b"\n");
    while start < bytes.len() {
        let rel = bytes[start..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(bytes.len() - start);
        let end = start + rel;
        let has_nl = end < bytes.len();
        if partial_tail && !has_nl {
            break;
        }
        let line = if has_nl {
            &bytes[start..=end]
        } else {
            &bytes[start..end]
        };
        start = if has_nl { end + 1 } else { bytes.len() };
        let body = strip_ending(line);
        if body.is_empty() || body.starts_with(b"#") {
            continue;
        }
        if !hash_line(body) {
            return false;
        }
        saw = true;
    }
    saw
}

fn looks_patch(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    let head = first_line(bytes);
    let classic = head.starts_with(b"diff ")
        || head.starts_with(b"--- ")
        || head.starts_with(b"*** ")
        || head.starts_with(b"Index:");
    // Removing the envelope and identity headers leaves the subject at the top.
    let mailed =
        bytes.starts_with(b"From ") || (head.starts_with(b"Subject:") && !looks_eml(bytes));
    if !classic && !mailed {
        return false;
    }
    if mailed {
        return has_git_diff(bytes);
    }
    has_git_diff(bytes)
        || bytes.windows(3).any(|w| w == b"\n@@")
        || bytes.windows(5).any(|w| w == b"\n+++ ")
        || bytes.windows(5).any(|w| w == b"\n--- ")
        || bytes.windows(5).any(|w| w == b"\n*** ")
}

pub(super) fn confirms_patch(r: &mut (impl Read + Seek)) -> io::Result<bool> {
    r.rewind()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut seen = 0usize;
    loop {
        let n = r.read(&mut chunk)?;
        if n == 0 || seen > 1024 * 1024 {
            return Ok(false);
        }
        if chunk[..n].contains(&0) {
            return Ok(false);
        }
        buf.extend_from_slice(&chunk[..n]);
        if has_git_diff(&buf) {
            return Ok(true);
        }
        if buf.len() > 11 {
            let drop_n = buf.len() - 11;
            buf.drain(..drop_n);
        }
        seen += n;
    }
}

fn looks_shell(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    let line = first_line(bytes);
    line.starts_with(b"#!")
        && [b"bash".as_slice(), b"dash", b"ksh", b"zsh", b"sh"]
            .into_iter()
            .any(|name| token_in(line, name))
}

fn token_in(line: &[u8], name: &[u8]) -> bool {
    line.windows(name.len()).enumerate().any(|(i, word)| {
        word.eq_ignore_ascii_case(name)
            && line
                .get(i + name.len())
                .is_none_or(|b| !b.is_ascii_alphanumeric())
            && (i == 0 || !line[i - 1].is_ascii_alphanumeric())
    })
}

fn looks_obf(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let body = trim_ascii(body);
    body.starts_with(b"{") && body.windows(11).any(|w| w == b"open-board-")
}

fn looks_txt(bytes: &[u8]) -> bool {
    if bytes.len() < 6 || bytes.contains(&0) || pgp_armor(bytes) {
        return false;
    }
    let sample = &bytes[..bytes.len().min(4096)];
    let text = match std::str::from_utf8(sample) {
        Ok(text) => text,
        Err(err) if err.error_len().is_none() => {
            let Ok(text) = std::str::from_utf8(&sample[..err.valid_up_to()]) else {
                return false;
            };
            text
        }
        Err(_) => return false,
    };
    if text.len() < 6 {
        return false;
    }
    let total = text.chars().count();
    let ok = text
        .chars()
        .filter(|ch| !ch.is_control() || matches!(*ch, '\n' | '\r' | '\t'))
        .count();
    total > 0 && ok * 10 >= total * 9
}

pub(super) fn sha256(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    limit_text(r, TEXT_LIMIT)?;
    info.format = "SHA256";
    let mut src = Ahead::new(r);
    let mut saw = false;
    while let Some(line) = read_line(&mut src)? {
        let body = strip_ending(&line);
        if body.is_empty() {
            w.write_all(&line)?;
            continue;
        }
        if body.starts_with(b"#") {
            info.block("SHA256 comment", line.len());
            info.text("Comment", body);
            continue;
        }
        require(hash_line(body), "Unsupported checksum line.")?;
        saw = true;
        w.write_all(&line)?;
    }
    require(saw, "No SHA256 checksums.")?;
    Ok(())
}

fn mail_separator(body: &[u8]) -> bool {
    let Some(rest) = body.strip_prefix(b"From ") else {
        return false;
    };
    let sha = rest.split(|&b| b == b' ').next().unwrap_or(rest);
    sha.len() >= 8 && sha.iter().copied().all(is_hex)
}

fn header_label(body: &[u8]) -> Option<String> {
    let end = body.iter().position(|&b| b == b':')?;
    if end == 0
        || !body[..end]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    {
        return None;
    }
    String::from_utf8(body[..end].to_ascii_lowercase()).ok()
}

fn patch_identity(name: &str) -> bool {
    matches!(name, "from" | "date" | "author" | "message-id")
        || name.starts_with("mime")
        || name.starts_with("content-")
        || name.starts_with("x-")
}

fn timestamp_line(line: &[u8], next_plus: bool, prev_minus: bool) -> Option<Vec<u8>> {
    let body = strip_ending(line);
    let minus = body.starts_with(b"--- ");
    let plus = body.starts_with(b"+++ ");
    let star = body.starts_with(b"*** ");
    if !minus && !plus && !star {
        return None;
    }
    let header = (minus && next_plus) || (plus && prev_minus) || star;
    let tab = body.iter().position(|&b| b == b'\t')?;
    if !header {
        return None;
    }
    let mut out = body[..tab].to_vec();
    out.extend_from_slice(ending_of(line));
    Some(out)
}

pub(super) fn patch(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    limit_text(r, TEXT_LIMIT)?;
    info.format = "Patch";
    let mut src = Ahead::new(r);
    let mut drop_fold = false;
    let mut prev_minus = false;
    let mut current = read_line(&mut src)?.ok_or_else(|| invalid("Empty patch."))?;
    let mut in_header = current.starts_with(b"Subject:");
    loop {
        let next = read_line(&mut src)?;
        let next_plus = next
            .as_deref()
            .is_some_and(|line| strip_ending(line).starts_with(b"+++ "));
        let body = strip_ending(&current);
        if mail_separator(body) {
            info.block("Patch sender", current.len());
            info.text("Sender", body);
            in_header = true;
            drop_fold = false;
        } else if in_header && (body.starts_with(b" ") || body.starts_with(b"\t")) && drop_fold {
            info.block("Patch header", current.len());
        } else if in_header && body.is_empty() {
            in_header = false;
            drop_fold = false;
            w.write_all(&current)?;
        } else if in_header {
            if let Some(name) = header_label(body).filter(|name| patch_identity(name)) {
                info.block("Patch header", current.len());
                info.text(&name, body);
                drop_fold = true;
            } else {
                drop_fold = false;
                w.write_all(&current)?;
            }
        } else if let Some(cleaned) = timestamp_line(&current, next_plus, prev_minus) {
            info.block("Patch time", current.len() - cleaned.len());
            w.write_all(&cleaned)?;
        } else {
            w.write_all(&current)?;
        }
        prev_minus = body.starts_with(b"--- ");
        match next {
            Some(line) => current = line,
            None => break,
        }
    }
    Ok(())
}

fn shell_note(text: &[u8]) -> bool {
    [
        b"author".as_slice(),
        b"copyright",
        b"maintainer",
        b"generated",
        b"written by",
        b"$id",
        b"$header",
    ]
    .into_iter()
    .any(|word| starts_word(text, word))
}

fn comment_body(line: &[u8]) -> Option<&[u8]> {
    let trimmed = trim_start(strip_ending(line));
    let rest = trimmed.strip_prefix(b"#")?;
    if rest.starts_with(b"!") {
        return None;
    }
    Some(trim_start(rest))
}

pub(super) fn shell(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    limit_text(r, TEXT_LIMIT)?;
    info.format = "Shell";
    let mut src = Ahead::new(r);
    let mut first = true;
    while let Some(line) = read_line(&mut src)? {
        if first {
            first = false;
            require(
                strip_ending(&line).starts_with(b"#!"),
                "Unsupported shell script.",
            )?;
            w.write_all(&line)?;
            continue;
        }
        if let Some(note) = comment_body(&line) {
            if shell_note(note) {
                info.block("Shell comment", line.len());
                info.text("Comment", note);
                continue;
            }
        }
        w.write_all(&line)?;
    }
    Ok(())
}

pub(super) fn txt(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    limit_text(r, TEXT_LIMIT)?;
    info.format = "TXT";
    io::copy(r, w)?;
    Ok(())
}

fn json_string(input: &[u8], start: usize) -> Option<(&[u8], usize)> {
    if input.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let begin = i;
    let mut escape = false;
    while i < input.len() {
        let byte = input[i];
        if escape {
            escape = false;
        } else if byte == b'\\' {
            escape = true;
        } else if byte == b'"' {
            return Some((&input[begin..i], i + 1));
        } else if byte < 0x20 {
            return None;
        }
        i += 1;
    }
    None
}

fn skip_ws(input: &[u8], mut i: usize) -> usize {
    while matches!(input.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

fn blank_obf(input: &[u8], info: &mut Report) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut escape = false;
    while i < input.len() {
        let byte = input[i];
        if in_string {
            out.push(byte);
            if escape {
                escape = false;
            } else if byte == b'\\' {
                escape = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if byte == b'"' {
            if let Some((key, after_key)) = json_string(input, i) {
                let colon = skip_ws(input, after_key);
                if input.get(colon) == Some(&b':') && !key.contains(&b'\\') {
                    let value_at = skip_ws(input, colon + 1);
                    if let Some((value, after_value)) = json_string(input, value_at) {
                        if !value.is_empty() && OBF_KEYS.contains(&key) {
                            out.extend_from_slice(&input[i..value_at]);
                            out.extend_from_slice(b"\"\"");
                            info.block("OBF author", value.len());
                            info.text("Author", value);
                            i = after_value;
                            continue;
                        }
                    }
                }
            }
            in_string = true;
        }
        out.push(byte);
        i += 1;
    }
    out
}

pub(super) fn obf(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (2..=8 * 1024 * 1024).contains(&size),
        "Unsupported board size.",
    )?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    require(looks_obf(&data), "Unsupported board.")?;
    info.format = "OBF";
    w.write_all(&blank_obf(&data, info))?;
    Ok(())
}
