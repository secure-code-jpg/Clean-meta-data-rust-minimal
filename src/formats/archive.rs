// SPDX-License-Identifier: GPL-3.0-only
//! ZIP timestamps, comments and extra fields.
//! EPUB, KMZ, 3MF and iWork property text too.
//! Office packages are handed to the existing Office filter unchanged.
//! Payloads are rewritten with the same method. Names stay.
use super::*;
use ::zip::write::SimpleFileOptions;
use ::zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};
use std::io::Cursor;

const MAX_MEMBER: u64 = 128 * 1024 * 1024;
const MAX_OPF: u64 = 1024 * 1024;
const MAX_PROPERTIES: u64 = 8 * MAX_OPF;
const MAX_XML: u64 = 2 * 1024 * 1024;

fn bad() -> io::Error {
    invalid("Unsupported or damaged ZIP.")
}

fn preflight(r: &mut (impl Read + Seek)) -> io::Result<usize> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (22..=256 * 1024 * 1024).contains(&size),
        "Unsupported ZIP size.",
    )?;
    let window = size.min(22 + 65535);
    r.seek(SeekFrom::End(-(window as i64)))?;
    let mut buf = vec![0u8; window as usize];
    r.read_exact(&mut buf)?;
    let mut eocd = None;
    if buf.len() >= 22 {
        for i in (0..=buf.len() - 22).rev() {
            if &buf[i..i + 4] != b"PK\x05\x06" {
                continue;
            }
            let comment = u16::from_le_bytes([buf[i + 20], buf[i + 21]]) as usize;
            if i + 22 + comment == buf.len() {
                eocd = Some(i);
                break;
            }
        }
    }
    let i = eocd.ok_or_else(bad)?;
    let e = &buf[i..i + 22];
    require(
        e[4..8] == [0, 0, 0, 0] && e[8..10] == e[10..12],
        "Multi-volume ZIP archives are unsupported.",
    )?;
    let count = u16::from_le_bytes([e[10], e[11]]) as usize;
    let length = u32::from_le_bytes(e[12..16].try_into().unwrap()) as u64;
    let offset = u32::from_le_bytes(e[16..20].try_into().unwrap()) as u64;
    let comment = u16::from_le_bytes([e[20], e[21]]) as u64;
    require(
        length != u64::from(u32::MAX) && offset != u64::from(u32::MAX),
        "ZIP64 archives are unsupported.",
    )?;
    require(
        count <= 4096
            && length <= 4 * 1024 * 1024
            && offset
                .checked_add(length)
                .is_some_and(|end| end + 22 + comment == size),
        "Unsupported ZIP directory.",
    )?;
    r.rewind()?;
    Ok(count)
}

fn safe_name(name: &str) -> bool {
    name.len() <= 1024
        && !name.contains(['\\', '\0'])
        && name
            .trim_end_matches('/')
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
}

fn opf_meta(tag: &[u8]) -> bool {
    let local = local_name(tag_name(tag));
    // EPUB 3 requires dcterms:modified; keep it rather than deleting it.
    if local.eq_ignore_ascii_case(b"meta") {
        let value = attr(tag, b"name").or_else(|| attr(tag, b"property"));
        return value.is_some_and(|v| {
            matches!(
                v.to_ascii_lowercase().as_slice(),
                b"generator" | b"calibre:timestamp"
            )
        });
    }
    matches!(
        local.to_ascii_lowercase().as_slice(),
        b"creator" | b"contributor" | b"publisher" | b"date" | b"rights"
    )
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b':').next().unwrap_or(name)
}

fn tag_name(tag: &[u8]) -> &[u8] {
    let mut i = 1;
    if tag.get(1) == Some(&b'/') {
        i = 2;
    }
    let start = i;
    while tag
        .get(i)
        .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(*b, b':' | b'-' | b'_'))
    {
        i += 1;
    }
    &tag[start..i]
}

fn attr<'a>(tag: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let lower = tag.to_ascii_lowercase();
    let mut i = 0;
    while i + key.len() < lower.len() {
        if lower[i..].starts_with(key)
            && (i == 0 || lower[i - 1].is_ascii_whitespace())
            && lower.get(i + key.len()) == Some(&b'=')
        {
            i += key.len() + 1;
            if matches!(tag.get(i), Some(b'"' | b'\'')) {
                let quote = tag[i];
                i += 1;
                let end = tag[i..].iter().position(|&b| b == quote)?;
                return Some(&tag[i..i + end]);
            }
        }
        i += 1;
    }
    None
}

fn read_tag(src: &mut Ahead<impl BufRead>) -> io::Result<Vec<u8>> {
    let mut tag = Vec::new();
    let mut quote = 0u8;
    loop {
        require(src.pull(1)? >= 1, "Unclosed OPF tag.")?;
        let b = src.bytes()[0];
        src.advance(1);
        tag.push(b);
        require(tag.len() <= 1024 * 1024, "OPF tag is too large.")?;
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

fn empty_tag(tag: &[u8]) -> bool {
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

fn clean_opf(input: &[u8], info: &mut Report) -> io::Result<Vec<u8>> {
    let mut src = Ahead::new(Cursor::new(input));
    let mut out = Vec::with_capacity(input.len());
    loop {
        if src.pull(1)? == 0 {
            return Ok(out);
        }
        if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
            let mut n = 4usize;
            src.advance(4);
            loop {
                require(src.pull(3)? >= 3, "Unclosed OPF comment.")?;
                if src.bytes().starts_with(b"-->") {
                    src.advance(3);
                    info.block("EPUB comment", n + 3);
                    break;
                }
                src.advance(1);
                n += 1;
                require(n <= 1024 * 1024, "OPF comment is too large.")?;
            }
            continue;
        }
        if src.bytes()[0] != b'<' {
            out.push(src.bytes()[0]);
            src.advance(1);
            continue;
        }
        let tag = read_tag(&mut src)?;
        let name = tag_name(&tag).to_vec();
        let end = tag.get(1) == Some(&b'/');
        if !end && opf_meta(&tag) {
            info.block("EPUB metadata", tag.len());
            if !empty_tag(&tag) {
                let mut depth = 1i32;
                while depth > 0 {
                    if src.pull(1)? == 0 {
                        return Err(invalid("Unclosed OPF element."));
                    }
                    if src.pull(4)? >= 4 && src.bytes().starts_with(b"<!--") {
                        src.advance(4);
                        loop {
                            require(src.pull(3)? >= 3, "Unclosed OPF comment.")?;
                            if src.bytes().starts_with(b"-->") {
                                src.advance(3);
                                break;
                            }
                            src.advance(1);
                        }
                        continue;
                    }
                    if src.bytes()[0] != b'<' {
                        src.advance(1);
                        continue;
                    }
                    let next = read_tag(&mut src)?;
                    if next.get(1) == Some(&b'/') && tag_name(&next) == name {
                        depth -= 1;
                    } else if tag_name(&next) == name && !empty_tag(&next) {
                        depth += 1;
                    }
                }
            }
            continue;
        }
        out.extend_from_slice(&tag);
    }
}

fn classify(names: &[String], mime: Option<&[u8]>) -> &'static str {
    let lower = |name: &String| name.to_ascii_lowercase();
    if names
        .iter()
        .any(|name| name.eq_ignore_ascii_case("3D/3dmodel.model"))
    {
        return "3MF";
    }
    if names.iter().any(|n| n == "[Content_Types].xml") {
        return "Office";
    }
    if names.iter().any(|n| n == "content.xml")
        && names.iter().any(|n| n == "META-INF/manifest.xml")
    {
        return "Office";
    }
    if mime.is_some_and(|m| m.starts_with(b"application/epub+zip")) {
        return "EPUB";
    }
    if mime == Some(b"application/x-krita") {
        return "KRA";
    }
    if names
        .iter()
        .any(|name| lower(name).contains("calculationengine"))
    {
        return "Numbers";
    }
    if names.iter().any(|name| lower(name).contains("index/slide")) {
        return "Keynote";
    }
    if names
        .iter()
        .any(|name| lower(name).contains("index/document.iwa"))
    {
        return "Pages";
    }
    if names.iter().any(|name| lower(name).ends_with(".kml")) {
        return "KMZ";
    }
    if names.iter().any(|n| n == "META-INF/MANIFEST.MF") {
        return "JAR";
    }
    if names
        .iter()
        .any(|n| n.eq_ignore_ascii_case("ComicInfo.xml"))
    {
        return "CBZ";
    }
    "ZIP"
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut (impl Write + Seek),
    info: &mut Report,
) -> io::Result<()> {
    let count = preflight(r)?;
    let mut archive = ZipArchive::new(&mut *r).map_err(|_| bad())?;
    require(count == archive.len(), "Duplicate archive member.")?;
    let mut names = Vec::with_capacity(count);
    let mut mime = None;
    // Office packages use a separate report. Keep only the bounded
    // preview rows here, never a second copy of every comment.
    let mut zip_info = Report::new("ZIP", info.preview, info.policy, info.verifying);
    if !archive.comment().is_empty() {
        zip_info.block("ZIP comment", archive.comment().len());
        zip_info.text("Comment", archive.comment());
    }
    let mut expanded = 0u64;
    for i in 0..count {
        let mut file = archive.by_index(i).map_err(|_| bad())?;
        require(!file.encrypted(), "Encrypted ZIP entries are unsupported.")?;
        require(!file.is_symlink(), "ZIP symlinks are unsupported.")?;
        require(
            matches!(
                file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            ),
            "Unsupported ZIP compression.",
        )?;
        let name = file.name().map_err(|_| bad())?.into_owned();
        require(safe_name(&name), "Unsafe ZIP entry name.")?;
        // APK v2/v3 signing authenticates ZIP metadata as well as payloads.
        // Refuse before classification, even if renamed or also containing
        // another package type's marker.
        require(
            name != "AndroidManifest.xml",
            "Android APKs are refused because rewriting ZIP metadata can invalidate their signatures.",
        )?;
        let size = file.size();
        expanded = expanded.checked_add(size).ok_or_else(bad)?;
        require(
            size <= MAX_MEMBER && expanded <= 512 * 1024 * 1024,
            "ZIP member is too large.",
        )?;
        if file.is_dir() {
            require(size == 0, "Invalid ZIP directory.")?;
        }
        let time = file.last_modified().unwrap_or_default();
        let comment = file.comment();
        let extra_len = file.extra_data().map(|d| d.len()).unwrap_or(0);
        let extra_any = extra_len > 0 || file.extra_data_fields().next().is_some();
        if time != DateTime::default() {
            zip_info.block("ZIP time", 4);
        }
        if !comment.is_empty() {
            zip_info.block("ZIP entry comment", comment.len());
            zip_info.text("Entry comment", comment.as_bytes());
        }
        if extra_any {
            zip_info.block("ZIP extra field", extra_len.max(1));
        }
        if !file.is_dir() && name == "mimetype" && size <= 64 {
            let mut buf = Vec::with_capacity(size as usize);
            (&mut file).take(size + 1).read_to_end(&mut buf)?;
            require(buf.len() as u64 == size, "ZIP member size mismatch.")?;
            mime = Some(buf);
        }
        names.push(name);
    }
    let kind = classify(&names, mime.as_deref());
    if kind == "Office" {
        drop(archive);
        r.rewind()?;
        return office::filter(r, w, info);
    }
    if kind == "KRA" {
        require(
            names.iter().any(|name| name == "maindoc.xml"),
            "Missing Krita document.",
        )?;
    }
    if !info.policy.enabled(Category::Other) {
        info.excluded = true;
        info.format = kind;
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    *info = zip_info;
    info.format = kind;
    let mut rewritten = std::collections::HashMap::new();
    let mut budget = MAX_PROPERTIES;
    let cap = if kind == "EPUB" { MAX_OPF } else { MAX_XML };
    for (i, name) in names.iter().enumerate() {
        let target = match kind {
            "EPUB" => name.to_ascii_lowercase().ends_with(".opf"),
            "KMZ" => name.to_ascii_lowercase().ends_with(".kml"),
            "KRA" => name == "documentinfo.xml",
            "3MF" => name.eq_ignore_ascii_case("3D/3dmodel.model"),
            "Pages" | "Numbers" | "Keynote" => name.to_ascii_lowercase().ends_with(".plist"),
            _ => false,
        };
        if !target {
            continue;
        }
        let file = archive.by_index(i).map_err(|_| bad())?;
        let size = file.size();
        require(
            size <= cap && size <= budget,
            "Oversized archive properties.",
        )?;
        budget -= size;
        let mut raw = Vec::with_capacity(size as usize);
        file.take(size + 1).read_to_end(&mut raw)?;
        require(raw.len() as u64 == size, "ZIP member size mismatch.")?;
        let before = info.blocks;
        if kind == "EPUB" {
            raw = clean_opf(&raw, info)?;
        } else if kind == "KRA" {
            if info.preview {
                xml_docs::rewrite(&raw, &mut io::sink(), info)?;
            } else {
                let mut clean = Vec::with_capacity(raw.len());
                xml_docs::rewrite(&raw, &mut clean, info)?;
                raw = clean;
            }
        } else {
            match kind {
                "KMZ" => super::docs::clean_kml(&mut raw, info),
                "3MF" => super::docs::clean_model(&mut raw, info),
                _ => super::docs::clean_plist(&mut raw, info),
            }
        }
        if !info.preview && info.blocks > before {
            rewritten.insert(i, raw);
        }
    }
    if info.preview || info.blocks == 0 {
        drop(archive);
        if info.preview {
            r.seek(SeekFrom::End(0))?;
        } else {
            r.rewind()?;
            io::copy(r, w)?;
        }
        return Ok(());
    }
    let epoch = DateTime::default();
    let mut writer = ZipWriter::new(&mut *w);
    writer.set_comment("").map_err(|_| bad())?;
    for (i, name) in names.iter().enumerate() {
        let mut file = archive.by_index(i).map_err(|_| bad())?;
        let name = name.as_str();
        let mut options = SimpleFileOptions::default()
            .compression_method(file.compression())
            .last_modified_time(epoch);
        if let Some(mode) = file.unix_mode() {
            options = options.unix_permissions(mode & 0o777);
        }
        if file.is_dir() {
            writer.add_directory(name, options).map_err(|_| bad())?;
            continue;
        }
        writer.start_file(name, options).map_err(|_| bad())?;
        if let Some(data) = rewritten.get(&i) {
            writer.write_all(data)?;
        } else if name == "mimetype" && kind == "EPUB" {
            let bytes = mime.as_deref().unwrap_or(b"application/epub+zip");
            writer.write_all(bytes)?;
        } else {
            let size = file.size();
            let copied = io::copy(&mut (&mut file).take(size + 1), &mut writer)?;
            require(copied == size, "ZIP member size mismatch.")?;
        }
    }
    writer.finish().map_err(|_| bad())?;
    r.seek(SeekFrom::End(0))?;
    Ok(())
}
