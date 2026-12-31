// SPDX-License-Identifier: GPL-3.0-only
//! Documents, models, archives and subtitles with a small, local cleaner.
use super::*;

const TEXT: usize = 32 * 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"glTF")
        && bytes.len() >= 12
        && u32::from_le_bytes(bytes[4..8].try_into().unwrap()) == 2
    {
        Some("GLB")
    } else if bytes.starts_with(b"!<arch>\n") {
        Some("AR")
    } else if bytes.starts_with(b"070701")
        || bytes.starts_with(b"070702")
        || bytes.starts_with(b"070707")
    {
        Some("CPIO")
    } else if bytes.len() >= 68 && &bytes[60..64] == b"BOOK" && &bytes[64..68] == b"MOBI" {
        Some("MOBI")
    } else if torrent_prefix(bytes) {
        Some("Torrent")
    } else if bytes.starts_with(b"%!PS") {
        Some("PS")
    } else if bytes.starts_with(b"WEBVTT") && bytes.get(6).is_none_or(|b| b.is_ascii_whitespace()) {
        Some("VTT")
    } else if trimmed(bytes).starts_with(b"[Script Info]") {
        Some("ASS")
    } else if lrc_prefix(bytes) {
        Some("LRC")
    } else if xml_root(bytes, b"opml") {
        Some("OPML")
    } else if xml_root(bytes, b"gpx") {
        Some("GPX")
    } else if xml_root(bytes, b"fictionbook") {
        Some("FB2")
    } else if xml_root(bytes, b"abiword") {
        Some("ABW")
    } else if xml_root(bytes, b"collada") {
        Some("DAE")
    } else if ply_prefix(bytes) {
        Some("PLY")
    } else if gltf_prefix(bytes) {
        Some("GLTF")
    } else {
        None
    }
}

fn trimmed(bytes: &[u8]) -> &[u8] {
    let n = bytes
        .iter()
        .take(64)
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    let bytes = &bytes[n..];
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

fn torrent_prefix(bytes: &[u8]) -> bool {
    if bytes.first() != Some(&b'd') {
        return false;
    }
    let head = &bytes[..bytes.len().min(96)];
    [
        b"4:info" as &[u8],
        b"8:announce",
        b"13:announce-list",
        b"7:comment",
        b"10:created by",
        b"13:creation date",
        b"8:url-list",
    ]
    .iter()
    .any(|mark| head.windows(mark.len()).any(|w| w == *mark))
}

fn lrc_prefix(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(2048)];
    if head.contains(&0) || !head.contains(&b'\n') {
        return false;
    }
    let lower: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
    [b"[ar:", b"[ti:", b"[al:", b"[by:", b"[re:"]
        .iter()
        .any(|tag| lower.windows(tag.len()).any(|w| w == *tag))
}

fn xml_root(bytes: &[u8], tag: &[u8]) -> bool {
    let head = trimmed(bytes);
    let head = &head[..head.len().min(4096)];
    if head.contains(&0) {
        return false;
    }
    let lower: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
    let needle = {
        let mut n = b"<".to_vec();
        n.extend_from_slice(tag);
        n
    };
    lower.windows(needle.len()).any(|w| w == needle)
        && !lower.windows(5).any(|w| w == b"<html")
        && !lower.windows(4).any(|w| w == b"<svg")
}

fn ply_prefix(bytes: &[u8]) -> bool {
    (bytes.starts_with(b"ply\n") || bytes.starts_with(b"ply\r"))
        && bytes[..bytes.len().min(256)]
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"format"))
}

fn gltf_prefix(bytes: &[u8]) -> bool {
    let head = trimmed(bytes);
    if !head.starts_with(b"{") || head[..head.len().min(256)].contains(&0) {
        return false;
    }
    let head = &head[..head.len().min(4096)];
    if head.windows(12).any(|w| w == b"open-board-") {
        return false;
    }
    head.windows(7).any(|w| w == b"\"asset\"")
        && (head.windows(8).any(|w| w == b"\"scenes\"")
            || head.windows(8).any(|w| w == b"\"meshes\"")
            || head.windows(7).any(|w| w == b"\"nodes\""))
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    match info.format {
        "PS" => postscript(r, w, info),
        "ASS" => subtitles(r, w, info),
        "VTT" => webvtt(r, w, info),
        "LRC" => lrc(r, w, info),
        "OPML" => xml_tags(
            r,
            w,
            info,
            &[
                "ownerName",
                "ownerEmail",
                "ownerId",
                "dateCreated",
                "dateModified",
            ],
            false,
        ),
        "GPX" => gpx(r, w, info),
        "FB2" => xml_tags(
            r,
            w,
            info,
            &[
                "author",
                "program-used",
                "src-url",
                "src-ocr",
                "history",
                "email",
                "home-page",
            ],
            false,
        ),
        "ABW" => abw(r, w, info),
        "DAE" => xml_tags(
            r,
            w,
            info,
            &[
                "author",
                "authoring_tool",
                "copyright",
                "comments",
                "source_data",
            ],
            false,
        ),
        "PLY" => ply(r, w, info),
        "GLTF" => gltf(r, w, info),
        "GLB" => glb(r, w, info),
        "MOBI" => mobi(r, w, info),
        "Torrent" => torrent(r, w, info),
        "AR" => ar(r, w, info),
        "CPIO" => cpio(r, w, info),
        _ => unreachable!(),
    }
}

fn load(r: &mut (impl BufRead + Seek), max: usize) -> io::Result<Vec<u8>> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require((1..=max).contains(&size), "Unsupported document size.")?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    Ok(data)
}

fn postscript(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((4..=GIB).contains(&size), "Unsupported PostScript size.")?;
    r.rewind()?;
    let mut head = [0u8; 64];
    let n = head.len().min(size as usize);
    r.read_exact(&mut head[..n])?;
    info.format = if head[..n].windows(4).any(|w| w == b"EPSF") {
        "EPS"
    } else {
        "PS"
    };
    r.rewind()?;
    let mut skipping = false;
    let mut seen = 0u64;
    for _ in 0..1_000_000 {
        if seen >= size {
            break;
        }
        let mut line = Vec::new();
        let n = (&mut *r).take(64 * 1024).read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        if line.contains(&0) || (!line.ends_with(b"\n") && line.len() == 64 * 1024) {
            w.write_all(&line)?;
            io::copy(r, w)?;
            return Ok(());
        }
        let identity = dsc_identity(&line);
        if identity || (skipping && line.starts_with(b"%%+")) {
            info.block("PostScript comment", line.len());
            skipping = true;
            continue;
        }
        skipping = false;
        w.write_all(&line)?;
    }
    Ok(())
}

fn dsc_identity(line: &[u8]) -> bool {
    const KEYS: &[&[u8]] = &[
        b"%%Creator:",
        b"%%For:",
        b"%%CreationDate:",
        b"%%ModDate:",
        b"%%Copyright:",
        b"%%Contact:",
        b"%%Operator:",
    ];
    KEYS.iter()
        .any(|key| line.len() >= key.len() && line[..key.len()].eq_ignore_ascii_case(key))
}

fn subtitles(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let data = load(r, TEXT)?;
    info.format = if data
        .windows(18)
        .any(|w| w.eq_ignore_ascii_case(b"ScriptType: v4.00+"))
    {
        "ASS"
    } else if data
        .windows(11)
        .any(|w| w.eq_ignore_ascii_case(b"ScriptType:"))
    {
        "SSA"
    } else {
        "ASS"
    };
    let mut section = false;
    for line in split_lines(&data) {
        let in_header = line.starts_with(b"[");
        if in_header {
            section = line[..line.len().min(32)].eq_ignore_ascii_case(b"[Script Info]")
                || line[..line.len().min(32)]
                    .windows(13)
                    .any(|w| w.eq_ignore_ascii_case(b"[Script Info]"));
        }
        if section && !in_header && script_key(line) {
            if let Some(colon) = line.iter().position(|b| *b == b':') {
                let value = trim_end_newline(&line[colon + 1..]);
                if value.iter().any(|b| !b.is_ascii_whitespace()) {
                    info.block("Subtitle field", value.len());
                    w.write_all(&line[..=colon])?;
                    if line.ends_with(b"\r\n") {
                        w.write_all(b"\r\n")?;
                    } else if line.ends_with(b"\n") {
                        w.write_all(b"\n")?;
                    }
                    continue;
                }
            }
        }
        w.write_all(line)?;
    }
    Ok(())
}

fn script_key(line: &[u8]) -> bool {
    const KEYS: &[&[u8]] = &[
        b"Original Script:",
        b"Original Translation:",
        b"Original Editing:",
        b"Original Timing:",
        b"Script Updated By:",
        b"Update Details:",
    ];
    KEYS.iter()
        .any(|key| line.len() >= key.len() && line[..key.len()].eq_ignore_ascii_case(key))
}

fn webvtt(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let data = load(r, TEXT)?;
    info.format = "VTT";
    let lines = split_lines(&data);
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let body = trim_end_newline(line);
        if body == b"NOTE" || body.starts_with(b"NOTE ") || body.starts_with(b"NOTE\t") {
            let start = i;
            i += 1;
            while i < lines.len() && !trim_end_newline(lines[i]).is_empty() {
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let n: usize = lines[start..i].iter().map(|l| l.len()).sum();
            info.block("WebVTT note", n);
            continue;
        }
        w.write_all(line)?;
        i += 1;
    }
    Ok(())
}

fn lrc(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let data = load(r, TEXT)?;
    info.format = "LRC";
    for line in split_lines(&data) {
        if let Some(rest) = lyric_tag(line) {
            let value = trim_end_newline(rest);
            if value.iter().any(|b| !matches!(*b, b' ' | b']')) && value.contains(&b']') {
                info.block("Lyric tag", line.len());
                let split = line.len() - rest.len();
                w.write_all(&line[..split])?;
                let end = value.iter().position(|b| *b == b']').unwrap();
                w.write_all(&vec![b' '; end])?;
                w.write_all(&line[split + end..])?;
                continue;
            }
        }
        w.write_all(line)?;
    }
    Ok(())
}

fn lyric_tag(line: &[u8]) -> Option<&[u8]> {
    let lower = line[..line.len().min(6)].to_ascii_lowercase();
    for tag in [b"[ar:", b"[ti:", b"[al:", b"[by:", b"[re:", b"[ve:"] {
        if lower.starts_with(tag) {
            return Some(&line[tag.len()..]);
        }
    }
    None
}

fn xml_tags(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
    tags: &[&str],
    _scoped: bool,
) -> io::Result<()> {
    let mut data = load(r, TEXT)?;
    for tag in tags {
        blank_elements(&mut data, tag.as_bytes(), info);
    }
    w.write_all(&data)?;
    Ok(())
}

fn gpx(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require((8..=GIB as usize).contains(&size), "Unsupported GPX size.")?;
    r.rewind()?;
    info.format = "GPX";
    let mut head = vec![0u8; size.min(1024 * 1024)];
    r.read_exact(&mut head)?;
    let lower: Vec<u8> = head.iter().map(u8::to_ascii_lowercase).collect();
    if let Some(start) = lower.windows(9).position(|w| w == b"<metadata") {
        let Some(end) = lower[start..].windows(11).position(|w| w == b"</metadata>") else {
            return Err(invalid("GPX metadata is too large."));
        };
        let region_end = start + end + 11;
        blank_elements(&mut head[start..region_end], b"author", info);
        blank_elements(&mut head[start..region_end], b"email", info);
        blank_elements(&mut head[start..region_end], b"link", info);
        blank_elements(&mut head[start..region_end], b"copyright", info);
        blank_elements(&mut head[start..region_end], b"time", info);
        blank_elements(&mut head[start..region_end], b"keywords", info);
    }
    w.write_all(&head)?;
    io::copy(r, w)?;
    Ok(())
}

fn abw(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut data = load(r, TEXT)?;
    info.format = "ABW";
    let lower: Vec<u8> = data.iter().map(u8::to_ascii_lowercase).collect();
    let mut i = 0;
    while let Some(rel) = lower[i..].windows(3).position(|w| w == b"<m ") {
        let at = i + rel;
        let Some(gt) = lower[at..].iter().position(|b| *b == b'>') else {
            break;
        };
        let start_tag = &lower[at..at + gt];
        let identity = [
            b"creator" as &[u8],
            b"date",
            b"contributor",
            b"publisher",
            b"identifier",
            b"source",
        ]
        .iter()
        .any(|key| start_tag.windows(key.len()).any(|w| w == *key));
        let content = at + gt + 1;
        let Some(close) = lower[content..].windows(4).position(|w| w == b"</m>") else {
            break;
        };
        if identity {
            blank_span(&mut data[content..content + close], info, "AbiWord field");
        }
        i = content + close + 4;
    }
    w.write_all(&data)?;
    Ok(())
}

fn ply(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=GIB).contains(&size), "Unsupported PLY size.")?;
    r.rewind()?;
    info.format = "PLY";
    let mut ended = false;
    for _ in 0..100_000 {
        let mut line = Vec::new();
        let n = (&mut *r).take(1024 * 1024).read_until(b'\n', &mut line)?;
        require(n > 0 && line.len() < 1024 * 1024, "Truncated PLY header.")?;
        let body = trim_end_newline(&line);
        if !ended
            && (body.eq_ignore_ascii_case(b"comment")
                || body.to_ascii_lowercase().starts_with(b"comment ")
                || body.to_ascii_lowercase().starts_with(b"obj_info"))
        {
            info.block("PLY comment", line.len());
        } else {
            w.write_all(&line)?;
        }
        if body.eq_ignore_ascii_case(b"end_header") {
            ended = true;
            break;
        }
    }
    require(ended, "PLY header has no end.")?;
    io::copy(r, w)?;
    Ok(())
}

fn gltf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let mut data = load(r, TEXT)?;
    info.format = "GLTF";
    blank_json(&mut data, info);
    w.write_all(&data)?;
    Ok(())
}

fn glb(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((20..=GIB).contains(&size), "Unsupported glTF size.")?;
    let mut head = [0u8; 20];
    read_at(r, 0, &mut head)?;
    require(&head[..4] == b"glTF", "Unsupported glTF.")?;
    require(
        u32::from_le_bytes(head[4..8].try_into().unwrap()) == 2,
        "Unsupported glTF.",
    )?;
    let json_len = u32::from_le_bytes(head[12..16].try_into().unwrap()) as u64;
    require(&head[16..20] == b"JSON", "glTF JSON chunk is missing.")?;
    require(
        json_len <= TEXT as u64 && 20 + json_len <= size,
        "glTF JSON chunk is too large.",
    )?;
    info.format = "GLB";
    let mut json = vec![0u8; json_len as usize];
    read_at(r, 20, &mut json)?;
    blank_json(&mut json, info);
    w.write_all(&head)?;
    w.write_all(&json)?;
    let mut buf = [0u8; 8192];
    let pos = 20 + json_len;
    r.seek(SeekFrom::Start(pos))?;
    let mut left = size - pos;
    while left > 0 {
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

fn blank_json(data: &mut [u8], info: &mut Report) {
    const KEYS: &[&[u8]] = &[b"generator", b"copyright", b"author"];
    let mut i = 0;
    let mut string = false;
    let mut escape = false;
    while i < data.len() {
        let b = data[i];
        if string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if b != b'"' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        let mut esc = false;
        let mut end = None;
        while j < data.len() {
            if esc {
                esc = false;
            } else if data[j] == b'\\' {
                esc = true;
            } else if data[j] == b'"' {
                end = Some(j);
                break;
            }
            j += 1;
        }
        let Some(end) = end else {
            break;
        };
        let key = &data[start..end];
        if KEYS.contains(&key) {
            let mut k = end + 1;
            while k < data.len() && data[k].is_ascii_whitespace() {
                k += 1;
            }
            if data.get(k) == Some(&b':') {
                k += 1;
                while k < data.len() && data[k].is_ascii_whitespace() {
                    k += 1;
                }
                if data.get(k) == Some(&b'"') {
                    let value = k + 1;
                    let mut t = value;
                    let mut esc = false;
                    while t < data.len() {
                        if esc {
                            esc = false;
                        } else if data[t] == b'\\' {
                            esc = true;
                        } else if data[t] == b'"' {
                            break;
                        }
                        t += 1;
                    }
                    if t < data.len() && data[value..t].iter().any(|b| *b != b' ') {
                        info.block("glTF field", t - value);
                        data[value..t].fill(b' ');
                    }
                    i = t + 1;
                    continue;
                }
            }
        }
        string = false;
        i = end + 1;
    }
}

fn mobi(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((78..=GIB).contains(&size), "Unsupported MOBI size.")?;
    let mut countb = [0u8; 2];
    read_at(r, 76, &mut countb)?;
    let count = u16::from_be_bytes(countb) as u64;
    require((1..=10_000).contains(&count), "Unsupported MOBI records.")?;
    let header_len = 78 + count * 8;
    require(header_len <= size, "Truncated MOBI.")?;
    let mut header = vec![0u8; header_len as usize];
    read_at(r, 0, &mut header)?;
    require(
        &header[60..64] == b"BOOK" && &header[64..68] == b"MOBI",
        "Unsupported MOBI.",
    )?;
    info.format = "MOBI";
    if header[..32].iter().any(|b| *b != 0) {
        info.block("MOBI name", 32);
        header[..32].fill(0);
    }
    if header[36..48].iter().any(|b| *b != 0) {
        info.block("MOBI time", 12);
        header[36..48].fill(0);
    }
    let rec0 = u32::from_be_bytes(header[78..82].try_into().unwrap()) as u64;
    let rec1 = if count > 1 {
        u32::from_be_bytes(header[86..90].try_into().unwrap()) as u64
    } else {
        size
    };
    require(
        rec0 >= header_len && rec1 >= rec0 && rec1 <= size,
        "MOBI record is out of range.",
    )?;
    require(
        rec1 - rec0 <= 2 * 1024 * 1024,
        "MOBI header record is too large.",
    )?;
    let mut record = vec![0u8; (rec1 - rec0) as usize];
    if !record.is_empty() {
        read_at(r, rec0, &mut record)?;
    }
    if let Some(at) = record.windows(4).position(|w| w == b"EXTH") {
        blank_exth(&mut record[at..], info)?;
    }
    w.write_all(&header)?;
    let mut buf = [0u8; 8192];
    copy_between(r, w, header_len, rec0, &mut buf)?;
    w.write_all(&record)?;
    copy_between(r, w, rec1, size, &mut buf)?;
    Ok(())
}

fn blank_exth(data: &mut [u8], info: &mut Report) -> io::Result<()> {
    require(data.len() >= 12, "Truncated MOBI record.")?;
    let bytes = u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize;
    let count = u32::from_be_bytes(data[8..12].try_into().unwrap()) as usize;
    require(
        bytes <= data.len() && count <= 10_000,
        "Truncated MOBI record.",
    )?;
    let mut pos = 12;
    for _ in 0..count {
        require(pos + 8 <= bytes, "Truncated MOBI field.")?;
        let kind = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap());
        let len = u32::from_be_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        require(len >= 8 && pos + len <= bytes, "Truncated MOBI field.")?;
        if exth_identity(kind) && data[pos + 8..pos + len].iter().any(|b| *b != 0) {
            info.block("MOBI field", len - 8);
            data[pos + 8..pos + len].fill(0);
        }
        pos += len;
    }
    Ok(())
}

fn exth_identity(kind: u32) -> bool {
    matches!(
        kind,
        100 | 101 | 103 | 104 | 105 | 106 | 108 | 109 | 110 | 112 | 113 | 516 | 517 | 522 | 524
    )
}

fn torrent(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let data = load(r, TEXT)?;
    info.format = "Torrent";
    require(data.first() == Some(&b'd'), "Unsupported torrent.")?;
    let mut out = Vec::with_capacity(data.len());
    let end = copy_dict(&data, 0, &mut out, info, true)?;
    require(end == data.len(), "Unexpected torrent trailer.")?;
    w.write_all(&out)?;
    Ok(())
}

fn copy_dict(
    data: &[u8],
    mut i: usize,
    out: &mut Vec<u8>,
    info: &mut Report,
    root: bool,
) -> io::Result<usize> {
    require(data.get(i) == Some(&b'd'), "Invalid torrent.")?;
    out.push(b'd');
    i += 1;
    let mut items = 0usize;
    while data.get(i) != Some(&b'e') {
        items += 1;
        require(items <= 1_000_000, "Torrent is too complex.")?;
        let key_at = i;
        i = skip_string(data, i)?;
        let key = &data[key_at..i];
        let value_at = i;
        i = skip_value(data, i, 0)?;
        let drop = root
            && (key.ends_with(b"comment")
                || key.ends_with(b"created by")
                || key.ends_with(b"creation date"));
        if drop && key_is(key, b"comment")
            || drop && key_is(key, b"created by")
            || drop && key_is(key, b"creation date")
        {
            info.block("Torrent field", i - key_at);
        } else {
            out.extend_from_slice(&data[key_at..i]);
            let _ = value_at;
        }
    }
    require(data.get(i) == Some(&b'e'), "Invalid torrent.")?;
    out.push(b'e');
    Ok(i + 1)
}

fn key_is(encoded: &[u8], key: &[u8]) -> bool {
    encoded.ends_with(key) && encoded.get(encoded.len() - key.len() - 1) == Some(&b':')
}

fn skip_value(data: &[u8], i: usize, depth: usize) -> io::Result<usize> {
    require(depth <= 32, "Torrent is too deep.")?;
    match data.get(i) {
        Some(b'i') => {
            let Some(end) = data[i + 1..].iter().position(|b| *b == b'e') else {
                return Err(invalid("Invalid torrent integer."));
            };
            Ok(i + 1 + end + 1)
        }
        Some(b'l') => {
            let mut i = i + 1;
            let mut n = 0usize;
            while data.get(i) != Some(&b'e') {
                n += 1;
                require(n <= 1_000_000, "Torrent is too complex.")?;
                i = skip_value(data, i, depth + 1)?;
            }
            Ok(i + 1)
        }
        Some(b'd') => {
            let mut i = i + 1;
            let mut n = 0usize;
            while data.get(i) != Some(&b'e') {
                n += 1;
                require(n <= 1_000_000, "Torrent is too complex.")?;
                i = skip_string(data, i)?;
                i = skip_value(data, i, depth + 1)?;
            }
            Ok(i + 1)
        }
        Some(b'0'..=b'9') => skip_string(data, i),
        _ => Err(invalid("Invalid torrent.")),
    }
}

fn skip_string(data: &[u8], i: usize) -> io::Result<usize> {
    let mut j = i;
    let mut len = 0usize;
    while data.get(j).is_some_and(|b| b.is_ascii_digit()) {
        len = len
            .checked_mul(10)
            .and_then(|n| n.checked_add(usize::from(data[j] - b'0')))
            .ok_or_else(|| invalid("Invalid torrent string."))?;
        j += 1;
        require(j - i <= 10, "Invalid torrent string.")?;
    }
    require(data.get(j) == Some(&b':'), "Invalid torrent string.")?;
    j += 1;
    require(j + len <= data.len(), "Truncated torrent string.")?;
    Ok(j + len)
}

fn ar(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=GIB).contains(&size), "Unsupported archive size.")?;
    r.rewind()?;
    let magic = take::<8>(r)?;
    require(&magic == b"!<arch>\n", "Unsupported archive.")?;
    w.write_all(&magic)?;
    let mut pos = 8u64;
    let mut deb = false;
    while pos + 60 <= size {
        let header = take::<60>(r)?;
        require(&header[58..60] == b"`\n", "Truncated archive header.")?;
        let member = parse_decimal(&header[48..58])?;
        require(member <= 256 * 1024 * 1024, "Archive member is too large.")?;
        let stored = member + (member & 1);
        require(
            pos + 60 + stored as u64 <= size,
            "Truncated archive member.",
        )?;
        let name = trim_ar_name(&header[..16]);
        if name.starts_with(b"debian-binary") {
            deb = true;
        }
        let mut header = header;
        for range in [16..28, 28..34, 34..40] {
            if header[range.clone()].iter().any(|b| *b != b' ') {
                info.block("Archive identity", range.len());
                header[range].fill(b' ');
            }
        }
        w.write_all(&header)?;
        let mut left = stored;
        let mut buf = [0u8; 8192];
        while left > 0 {
            let n = left.min(buf.len());
            r.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n;
        }
        pos += 60 + stored as u64;
    }
    require(pos == size, "Truncated archive member.")?;
    if deb {
        info.format = "DEB";
    } else {
        info.format = "AR";
    }
    Ok(())
}

fn trim_ar_name(name: &[u8]) -> &[u8] {
    let end = name
        .iter()
        .rposition(|b| *b != b' ')
        .map(|i| i + 1)
        .unwrap_or(0);
    let name = &name[..end];
    name.strip_suffix(b"/").unwrap_or(name)
}

fn parse_decimal(bytes: &[u8]) -> io::Result<usize> {
    let text = bytes.split(|b| *b == b' ').next().unwrap_or(bytes);
    require(!text.is_empty(), "Invalid archive size.")?;
    let mut n = 0usize;
    for &b in text {
        require(b.is_ascii_digit(), "Invalid archive size.")?;
        n = n
            .checked_mul(10)
            .and_then(|v| v.checked_add(usize::from(b - b'0')))
            .ok_or_else(|| invalid("Invalid archive size."))?;
    }
    Ok(n)
}

fn cpio(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((76..=GIB).contains(&size), "Unsupported CPIO size.")?;
    r.rewind()?;
    info.format = "CPIO";
    let mut pos = 0u64;
    for _ in 0..1_000_000 {
        let mut magic = [0u8; 6];
        r.read_exact(&mut magic)?;
        pos += 6;
        if &magic == b"070707" {
            pos = cpio_odc(r, w, info, &magic, pos)?;
        } else if &magic == b"070701" || &magic == b"070702" {
            pos = cpio_newc(r, w, info, &magic, pos)?;
        } else {
            return Err(invalid("Unsupported CPIO."));
        }
        if pos == size {
            break;
        }
        if pos > size {
            return Err(invalid("Truncated CPIO."));
        }
    }
    require(pos == size, "Truncated CPIO.")?;
    Ok(())
}

fn cpio_newc(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
    magic: &[u8],
    mut pos: u64,
) -> io::Result<u64> {
    let mut rest = [0u8; 104];
    r.read_exact(&mut rest)?;
    let namesize = hex_field(&rest[88..96])?;
    let filesize = hex_field(&rest[48..56])?;
    require(
        namesize > 0 && namesize <= 4096 && filesize <= 256 * 1024 * 1024,
        "Invalid CPIO entry.",
    )?;
    let mut header = rest;
    for range in [16..24, 24..32, 40..48] {
        if header[range.clone()].iter().any(|b| *b != b'0') {
            info.block("CPIO identity", 8);
            header[range].fill(b'0');
        }
    }
    w.write_all(magic)?;
    w.write_all(&header)?;
    pos += 104;
    let name = read_exact(r, namesize)?;
    let trailer = name.starts_with(b"TRAILER!!!");
    w.write_all(&name)?;
    pos += namesize as u64;
    let pad = (4 - (pos % 4)) % 4;
    let padding = read_exact(r, pad as usize)?;
    w.write_all(&padding)?;
    pos += pad;
    if !trailer {
        copy_n(r, w, filesize as u64)?;
        pos += filesize as u64;
        let pad = (4 - (pos % 4)) % 4;
        let padding = read_exact(r, pad as usize)?;
        w.write_all(&padding)?;
        pos += pad;
    }
    Ok(pos)
}

fn cpio_odc(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
    magic: &[u8],
    mut pos: u64,
) -> io::Result<u64> {
    let mut rest = [0u8; 70];
    r.read_exact(&mut rest)?;
    let namesize = oct_field(&rest[53..59])?;
    let filesize = oct_field(&rest[59..70])?;
    require(
        namesize > 0 && namesize <= 4096 && filesize <= 256 * 1024 * 1024,
        "Invalid CPIO entry.",
    )?;
    let mut header = rest;
    for range in [18..24, 24..30, 42..53] {
        if header[range.clone()].iter().any(|b| *b != b'0') {
            info.block("CPIO identity", range.len());
            header[range].fill(b'0');
        }
    }
    w.write_all(magic)?;
    w.write_all(&header)?;
    pos += 70;
    let name = read_exact(r, namesize)?;
    let trailer = name.starts_with(b"TRAILER!!!");
    w.write_all(&name)?;
    pos += namesize as u64;
    if !trailer {
        copy_n(r, w, filesize as u64)?;
        pos += filesize as u64;
    }
    Ok(pos)
}

fn hex_field(bytes: &[u8]) -> io::Result<usize> {
    let mut n = 0usize;
    for &b in bytes {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => return Err(invalid("Invalid CPIO field.")),
        };
        n = n
            .checked_mul(16)
            .and_then(|v| v.checked_add(usize::from(d)))
            .ok_or_else(|| invalid("Invalid CPIO field."))?;
    }
    Ok(n)
}

fn oct_field(bytes: &[u8]) -> io::Result<usize> {
    let mut n = 0usize;
    for &b in bytes {
        require((b'0'..=b'7').contains(&b), "Invalid CPIO field.")?;
        n = n
            .checked_mul(8)
            .and_then(|v| v.checked_add(usize::from(b - b'0')))
            .ok_or_else(|| invalid("Invalid CPIO field."))?;
    }
    Ok(n)
}

fn read_exact(r: &mut impl BufRead, n: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

fn copy_n(r: &mut impl BufRead, w: &mut impl Write, mut n: u64) -> io::Result<()> {
    let mut buf = [0u8; 8192];
    while n > 0 {
        let k = (n as usize).min(buf.len());
        r.read_exact(&mut buf[..k])?;
        w.write_all(&buf[..k])?;
        n -= k as u64;
    }
    Ok(())
}

fn copy_between(
    r: &mut (impl Read + Seek),
    w: &mut impl Write,
    from: u64,
    to: u64,
    buf: &mut [u8],
) -> io::Result<()> {
    r.seek(SeekFrom::Start(from))?;
    let mut left = to - from;
    while left > 0 {
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn blank_elements(data: &mut [u8], tag: &[u8], info: &mut Report) {
    let lower: Vec<u8> = data.iter().map(u8::to_ascii_lowercase).collect();
    let mut open = Vec::with_capacity(tag.len() + 1);
    open.push(b'<');
    open.extend(tag.iter().map(u8::to_ascii_lowercase));
    let mut close = Vec::with_capacity(tag.len() + 2);
    close.extend_from_slice(b"</");
    close.extend(tag.iter().map(u8::to_ascii_lowercase));
    let mut i = 0;
    while i + open.len() < lower.len() {
        if lower[i..].starts_with(&open)
            && lower
                .get(i + open.len())
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
        {
            let Some(gt) = lower[i..].iter().position(|b| *b == b'>') else {
                break;
            };
            if lower[i + gt.saturating_sub(1)] == b'/' {
                i += gt + 1;
                continue;
            }
            let content = i + gt + 1;
            let Some(end) = lower[content..]
                .windows(close.len())
                .position(|w| w == close.as_slice())
            else {
                break;
            };
            blank_span(&mut data[content..content + end], info, "Document field");
            i = content + end;
            continue;
        }
        i += 1;
    }
}

fn blank_span(data: &mut [u8], info: &mut Report, label: &str) {
    if data
        .iter()
        .any(|b| *b != b' ' && *b != b'\n' && *b != b'\r' && *b != b'\t')
    {
        info.block(label, data.len());
        data.fill(b' ');
    }
}

fn split_lines(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if let Some(rel) = data[i..].iter().position(|b| *b == b'\n') {
            out.push(&data[i..i + rel + 1]);
            i += rel + 1;
        } else {
            out.push(&data[i..]);
            break;
        }
    }
    out
}

fn trim_end_newline(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r\n")
        .or_else(|| line.strip_suffix(b"\n"))
        .unwrap_or(line)
}
