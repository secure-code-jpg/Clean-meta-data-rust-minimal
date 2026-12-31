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

fn looks_debian(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) || bytes.windows(15).any(|w| w == b"-----BEGIN PGP") {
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
