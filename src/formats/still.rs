// SPDX-License-Identifier: GPL-3.0-only
//! Still images whose metadata can be cleared without moving pixels.
use super::*;

const GIB: u64 = 1024 * 1024 * 1024;

struct Edit {
    at: u64,
    len: u64,
    fill: u8,
    data: Vec<u8>,
}

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"8BPS") && bytes.len() >= 6 && matches!(bytes[4..6], [0, 1] | [0, 2]) {
        Some(if bytes[4..6] == [0, 2] { "PSB" } else { "PSD" })
    } else if bytes.starts_with(b"gimp xcf ") {
        Some("XCF")
    } else if bytes.starts_with(b"#?RADIANCE") || bytes.starts_with(b"#?RGBE") {
        Some("HDR")
    } else if bytes.len() >= 3
        && (bytes.starts_with(b"PF\n")
            || bytes.starts_with(b"Pf\n")
            || bytes.starts_with(b"PF\r")
            || bytes.starts_with(b"Pf\r"))
    {
        Some("PFM")
    } else if bytes.starts_with(b"/* XPM */")
        || (bytes.starts_with(b"static char")
            && bytes.len() >= 20
            && bytes[..bytes.len().min(200)]
                .windows(3)
                .any(|w| w == b"xpm"))
    {
        Some("XPM")
    } else if bytes.starts_with(b"#define")
        && bytes.len() >= 16
        && has_near(bytes, b"_width")
        && has_near(bytes, b"_bits")
    {
        Some("XBM")
    } else if bytes.starts_with(&[
        0, 0, 0, 0x0c, b'j', b'P', b' ', b' ', 0x0d, 0x0a, 0x87, 0x0a,
    ]) {
        Some("JP2")
    } else if bytes.starts_with(b"SIMPLE  =") {
        Some("FITS")
    } else if form_type(bytes, b"ILBM") || form_type(bytes, b"PBM ") || form_type(bytes, b"ACBM") {
        Some("ILBM")
    } else if form_type(bytes, b"8SVX") {
        Some("8SVX")
    } else if bytes.starts_with(b"FUJIFILMCCD-RAW ") {
        Some("RAF")
    } else {
        None
    }
}

fn has_near(bytes: &[u8], needle: &[u8]) -> bool {
    bytes[..bytes.len().min(1024)]
        .windows(needle.len())
        .any(|w| w == needle)
}

fn form_type(bytes: &[u8], kind: &[u8; 4]) -> bool {
    bytes.len() >= 12 && bytes.starts_with(b"FORM") && bytes.get(8..12) == Some(kind)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    match info.format {
        "PSD" | "PSB" => image_resources(r, w, info),
        "XCF" => xcf(r, w, info),
        "HDR" => hdr(r, w, info),
        "PFM" => pfm(r, w, info),
        "XPM" => comments(r, w, info, false),
        "XBM" => comments(r, w, info, true),
        "JP2" => jp2(r, w, info),
        "FITS" => fits(r, w, info),
        "ILBM" | "8SVX" => iff(r, w, info),
        "RAF" => raf(r, w, info),
        _ => unreachable!(),
    }
}

fn apply(
    r: &mut (impl Read + Seek),
    w: &mut impl Write,
    size: u64,
    mut edits: Vec<Edit>,
) -> io::Result<()> {
    edits.sort_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    for edit in &edits {
        require(
            edit.at >= pos && edit.at + edit.len <= size,
            "Overlapping edit.",
        )?;
        copy_span(r, w, pos, edit.at, &mut buf)?;
        if edit.data.is_empty() {
            let fill = [edit.fill; 8192];
            let mut n = edit.len;
            while n > 0 {
                let k = (n as usize).min(fill.len());
                w.write_all(&fill[..k])?;
                n -= k as u64;
            }
        } else {
            require(edit.data.len() as u64 == edit.len, "Bad edit.")?;
            w.write_all(&edit.data)?;
        }
        pos = edit.at + edit.len;
    }
    copy_span(r, w, pos, size, &mut buf)
}

fn copy_span(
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

fn be32(r: &mut (impl Read + Seek), at: u64) -> io::Result<u32> {
    let mut b = [0u8; 4];
    read_at(r, at, &mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn image_resources(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((26..=GIB).contains(&size), "Unsupported Photoshop size.")?;
    let mut head = [0u8; 26];
    read_at(r, 0, &mut head)?;
    require(head.starts_with(b"8BPS"), "Unsupported Photoshop file.")?;
    let version = u16::from_be_bytes([head[4], head[5]]);
    info.format = if version == 2 { "PSB" } else { "PSD" };
    require(
        version == 1 || version == 2,
        "Unsupported Photoshop version.",
    )?;
    require(head[6..12] == [0; 6], "Unsupported Photoshop header.")?;
    let color_len = u64::from(be32(r, 26)?);
    require(
        color_len <= 16 * 1024 * 1024,
        "Photoshop color data is too large.",
    )?;
    let res_at = 30 + color_len;
    require(res_at + 4 <= size, "Truncated Photoshop file.")?;
    let res_len = u64::from(be32(r, res_at)?);
    require(
        res_len <= 32 * 1024 * 1024,
        "Photoshop resources are too large.",
    )?;
    require(
        res_at + 4 + res_len <= size,
        "Truncated Photoshop resources.",
    )?;
    let mut resources = vec![0u8; res_len as usize];
    if res_len > 0 {
        read_at(r, res_at + 4, &mut resources)?;
    }
    let mut edits = Vec::new();
    let mut at = 0usize;
    while at + 8 <= resources.len() {
        require(
            &resources[at..at + 4] == b"8BIM",
            "Unsupported Photoshop resource.",
        )?;
        let id = u16::from_be_bytes([resources[at + 4], resources[at + 5]]);
        let name_len = resources[at + 6] as usize;
        let mut name_field = 1 + name_len;
        if name_field % 2 == 1 {
            name_field += 1;
        }
        let size_at = at + 6 + name_field;
        require(
            size_at + 4 <= resources.len(),
            "Truncated Photoshop resource.",
        )?;
        let data_len =
            u32::from_be_bytes(resources[size_at..size_at + 4].try_into().unwrap()) as usize;
        let data_at = size_at + 4;
        let padded = data_len + (data_len % 2);
        require(
            data_at + padded <= resources.len(),
            "Truncated Photoshop resource.",
        )?;
        if metadata_resource(id)
            && data_len > 0
            && resources[data_at..data_at + data_len]
                .iter()
                .any(|b| *b != 0)
        {
            info.block("Photoshop resource", data_len);
            edits.push(Edit {
                at: res_at + 4 + data_at as u64,
                len: data_len as u64,
                fill: 0,
                data: Vec::new(),
            });
        }
        at = data_at + padded;
    }
    require(at == resources.len(), "Truncated Photoshop resource.")?;
    apply(r, w, size, edits)
}

fn metadata_resource(id: u16) -> bool {
    matches!(
        id,
        1008 | 1028 | 1032 | 1033 | 1034 | 1035 | 1036 | 1039 | 1044 | 1054 | 1058 | 1060 | 1061
    )
}

fn xcf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((26..=GIB).contains(&size), "Unsupported XCF size.")?;
    let mut magic = [0u8; 14];
    read_at(r, 0, &mut magic)?;
    require(magic.starts_with(b"gimp xcf "), "Unsupported XCF.")?;
    info.format = "XCF";
    let mut pos = 26u64;
    let mut edits = Vec::new();
    for _ in 0..100_000 {
        require(pos + 8 <= size, "Truncated XCF property.")?;
        let kind = be32(r, pos)?;
        let len = u64::from(be32(r, pos + 4)?);
        require(
            len <= 32 * 1024 * 1024 && pos + 8 + len <= size,
            "XCF property is too large.",
        )?;
        if kind == 0 {
            break;
        }
        if matches!(kind, 20 | 21) && len > 0 && !range_zero(r, pos + 8, len)? {
            info.block(
                if kind == 21 {
                    "XCF parasite"
                } else {
                    "XCF tattoo"
                },
                len as usize,
            );
            edits.push(Edit {
                at: pos + 8,
                len,
                fill: 0,
                data: Vec::new(),
            });
        }
        pos += 8 + len;
    }
    apply(r, w, size, edits)
}

fn hdr(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((11..=GIB).contains(&size), "Unsupported HDR size.")?;
    r.rewind()?;
    info.format = "HDR";
    let mut line = Vec::new();
    (&mut *r).take(1024 * 1024).read_until(b'\n', &mut line)?;
    require(
        line.starts_with(b"#?RADIANCE") || line.starts_with(b"#?RGBE"),
        "Unsupported HDR.",
    )?;
    w.write_all(&line)?;
    for _ in 0..10_000 {
        line.clear();
        let n = (&mut *r).take(64 * 1024).read_until(b'\n', &mut line)?;
        require(
            n > 0 && line.ends_with(b"\n") && line.len() < 64 * 1024,
            "Truncated HDR header.",
        )?;
        if line == b"\n" || line == b"\r\n" {
            w.write_all(&line)?;
            break;
        }
        if line.starts_with(b"#") || line.starts_with(b"SOFTWARE=") {
            info.block("HDR header", line.len());
            continue;
        }
        w.write_all(&line)?;
    }
    io::copy(r, w)?;
    Ok(())
}

fn pfm(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=GIB).contains(&size), "Unsupported PFM size.")?;
    r.rewind()?;
    info.format = "PFM";
    let mut kept = 0;
    for _ in 0..64 {
        let mut line = Vec::new();
        let n = (&mut *r).take(64 * 1024).read_until(b'\n', &mut line)?;
        require(n > 0 && line.len() < 64 * 1024, "Truncated PFM header.")?;
        if line.starts_with(b"#") {
            info.block("PFM comment", line.len());
            continue;
        }
        w.write_all(&line)?;
        kept += 1;
        if kept == 3 {
            break;
        }
    }
    require(kept == 3, "Truncated PFM header.")?;
    io::copy(r, w)?;
    Ok(())
}

fn comments(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
    line_comments: bool,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require(
        (8..=8 * 1024 * 1024).contains(&size),
        "Unsupported picture size.",
    )?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    let mut string = false;
    let mut escape = false;
    while i < data.len() {
        if string {
            out.push(data[i]);
            if escape {
                escape = false;
            } else if data[i] == b'\\' {
                escape = true;
            } else if data[i] == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if data[i] == b'"' {
            string = true;
            out.push(data[i]);
            i += 1;
            continue;
        }
        if data[i] == b'/' && data.get(i + 1) == Some(&b'*') {
            let rest = &data[i + 2..];
            let Some(end) = rest.windows(2).position(|w| w == b"*/") else {
                return Err(invalid("Unclosed picture comment."));
            };
            info.block("Picture comment", end + 4);
            i += end + 4;
            continue;
        }
        if line_comments && data[i] == b'/' && data.get(i + 1) == Some(&b'/') {
            let end = data[i..]
                .iter()
                .position(|b| *b == b'\n')
                .unwrap_or(data.len() - i);
            info.block("Picture comment", end);
            i += end;
            continue;
        }
        out.push(data[i]);
        i += 1;
    }
    w.write_all(&out)?;
    Ok(())
}

fn jp2(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((12..=GIB).contains(&size), "Unsupported JPEG 2000 size.")?;
    info.format = "JP2";
    let mut edits = Vec::new();
    let mut pos = 0u64;
    let mut boxes = 0usize;
    while pos + 8 <= size {
        boxes += 1;
        require(boxes <= 100_000, "Too many JPEG 2000 boxes.")?;
        let mut head = [0u8; 8];
        read_at(r, pos, &mut head)?;
        let small = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        let (len, header) = if small == 1 {
            require(pos + 16 <= size, "Truncated JPEG 2000 box.")?;
            let mut wide = [0u8; 8];
            read_at(r, pos + 8, &mut wide)?;
            (u64::from_be_bytes(wide), 16u64)
        } else if small == 0 {
            (size - pos, 8)
        } else {
            (u64::from(small), 8)
        };
        require(
            len >= header && pos + len <= size,
            "Truncated JPEG 2000 box.",
        )?;
        if &kind == b"xml " || &kind == b"uuid" {
            let payload = pos + header;
            let plen = len - header;
            if plen > 0 && !range_zero(r, payload, plen)? {
                edits.push(Edit {
                    at: pos + 4,
                    len: 4,
                    fill: 0,
                    data: b"free".to_vec(),
                });
                edits.push(Edit {
                    at: payload,
                    len: plen,
                    fill: 0,
                    data: Vec::new(),
                });
                info.block("JPEG 2000 metadata", len as usize);
            }
        }
        pos += len;
    }
    require(pos == size, "Truncated JPEG 2000 box.")?;
    apply(r, w, size, edits)
}

fn range_zero(r: &mut (impl Read + Seek), at: u64, mut len: u64) -> io::Result<bool> {
    let mut buf = [0u8; 4096];
    let mut pos = at;
    while len > 0 {
        let n = (len as usize).min(buf.len());
        read_at(r, pos, &mut buf[..n])?;
        if buf[..n].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        pos += n as u64;
        len -= n as u64;
    }
    Ok(true)
}

fn fits(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (80..=512 * 1024 * 1024).contains(&size),
        "Unsupported FITS size.",
    )?;
    r.rewind()?;
    info.format = "FITS";
    let mut card = [0u8; 80];
    let mut saw_end = false;
    for _ in 0..1_000_000 {
        if r.read(&mut card)? < 80 {
            require(saw_end, "Truncated FITS header.")?;
            break;
        }
        if !saw_end && &card[..3] == b"END" && card[3..].iter().all(|b| *b == b' ') {
            w.write_all(&card)?;
            saw_end = true;
            break;
        }
        if !saw_end && fits_key(&card) && card.iter().any(|b| *b != b' ') {
            info.block("FITS card", 80);
            w.write_all(&[b' '; 80])?;
        } else {
            w.write_all(&card)?;
        }
        if saw_end {
            break;
        }
    }
    require(saw_end, "FITS header has no END card.")?;
    io::copy(r, w)?;
    Ok(())
}

fn fits_key(card: &[u8]) -> bool {
    let key = card[..8].split(|b| *b == b' ').next().unwrap_or(&[]);
    matches!(
        key,
        b"AUTHOR"
            | b"CREATOR"
            | b"ORIGIN"
            | b"OBSERVER"
            | b"OBJECT"
            | b"DATE"
            | b"DATE-OBS"
            | b"TELESCOP"
            | b"INSTRUME"
            | b"REFERENC"
    )
}

fn iff(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((12..=GIB).contains(&size), "Unsupported IFF size.")?;
    let mut head = [0u8; 12];
    read_at(r, 0, &mut head)?;
    require(&head[..4] == b"FORM", "Unsupported IFF.")?;
    let form = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as u64;
    require(form + 8 == size, "Truncated IFF form.")?;
    let label = match &head[8..12] {
        b"8SVX" => "8SVX",
        _ => "ILBM",
    };
    info.format = label;
    let mut edits = Vec::new();
    let mut pos = 12u64;
    while pos + 8 <= size {
        let mut chunk = [0u8; 8];
        read_at(r, pos, &mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let len = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        require(pos + 8 + len <= size, "Truncated IFF chunk.")?;
        let meta = matches!(&id, b"ANNO" | b"AUTH" | b"NAME" | b"TEXT" | b"(c) ");
        if meta {
            let dirty = len > 0 && !range_zero(r, pos + 8, len)?;
            if dirty || id != *b"PAD " {
                edits.push(Edit {
                    at: pos,
                    len: 4,
                    fill: 0,
                    data: b"PAD ".to_vec(),
                });
                if dirty {
                    edits.push(Edit {
                        at: pos + 8,
                        len,
                        fill: 0,
                        data: Vec::new(),
                    });
                }
                info.block("IFF annotation", (8 + len) as usize);
            }
        }
        pos += 8 + len + (len & 1);
    }
    require(pos == size || pos + 1 == size, "Truncated IFF chunk.")?;
    apply(r, w, size, edits)
}

fn raf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((28..=GIB).contains(&size), "Unsupported RAF size.")?;
    let mut magic = [0u8; 16];
    read_at(r, 0, &mut magic)?;
    require(&magic == b"FUJIFILMCCD-RAW ", "Unsupported RAF.")?;
    info.format = "RAF";
    let mut edits = Vec::new();
    let mut camera = [0u8; 8];
    read_at(r, 20, &mut camera)?;
    if camera.iter().any(|b| *b != 0 && *b != b' ') {
        info.block("RAF camera id", 8);
        info.text("Camera", &camera);
        edits.push(Edit {
            at: 20,
            len: 8,
            fill: b' ',
            data: Vec::new(),
        });
    }
    if size >= 92 {
        let offset = u64::from(be32(r, 0x54)?);
        let len = u64::from(be32(r, 0x58)?);
        if len >= 4 && offset.checked_add(len).is_some_and(|end| end <= size) {
            let mut soi = [0u8; 3];
            if read_at(r, offset, &mut soi).is_ok() && soi == [0xff, 0xd8, 0xff] {
                jpeg_apps(r, offset, len, &mut edits, info)?;
            }
        }
    }
    apply(r, w, size, edits)
}

fn jpeg_apps(
    r: &mut (impl Read + Seek),
    start: u64,
    len: u64,
    edits: &mut Vec<Edit>,
    info: &mut Report,
) -> io::Result<()> {
    let end = start + len;
    let mut pos = start + 2;
    while pos + 4 <= end {
        let mut mark = [0u8; 4];
        read_at(r, pos, &mut mark)?;
        if mark[0] != 0xff {
            break;
        }
        let marker = mark[1];
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        if marker == 0x00 || (0xd0..=0xd8).contains(&marker) {
            pos += 2;
            continue;
        }
        let seglen = u16::from_be_bytes([mark[2], mark[3]]) as u64;
        require(
            seglen >= 2 && pos + 2 + seglen <= end,
            "Truncated RAF preview.",
        )?;
        let meta = marker == 0xfe || marker == 0xe1 || marker == 0xe2 || marker == 0xed;
        let payload = pos + 4;
        let plen = seglen - 2;
        if meta && plen > 0 && !range_zero(r, payload, plen)? {
            info.block("RAF preview", plen as usize);
            edits.push(Edit {
                at: payload,
                len: plen,
                fill: 0,
                data: Vec::new(),
            });
        }
        pos += 2 + seglen;
    }
    Ok(())
}
