// SPDX-License-Identifier: GPL-3.0-only
//! Containers whose metadata can be cleared without moving the media bytes.
use super::*;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::Read as _;

const GIB: u64 = 1024 * 1024 * 1024;
pub(super) fn cr3(bytes: &[u8]) -> bool {
    ftyp_brand(bytes, b"crx ")
}

pub(super) fn kind(bytes: &[u8]) -> Option<&'static str> {
    if cr3(bytes) {
        Some("CR3")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ") {
        Some("AVI")
    } else if bytes.starts_with(b"caff") {
        Some("CAF")
    } else if bytes.starts_with(b"DSD ") {
        Some("DSF")
    } else if bytes.starts_with(b"FRM8") {
        Some("DFF")
    } else if bytes.len() >= 1084
        && matches!(
            &bytes[1080..1084],
            b"M.K." | b"M!K!" | b"4CHN" | b"6CHN" | b"8CHN" | b"FLT4" | b"FLT8"
        )
    {
        Some("MOD")
    } else if bytes.starts_with(b"Extended Module: ") {
        Some("XM")
    } else if bytes.len() >= 48 && &bytes[44..48] == b"SCRM" {
        Some("S3M")
    } else if bytes.starts_with(b"IMPM") {
        Some("IT")
    } else if swf_prefix(bytes) {
        Some("SWF")
    } else {
        None
    }
}

fn ftyp_brand(bytes: &[u8], brand: &[u8; 4]) -> bool {
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let size = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
    if !(16..=4096).contains(&size) {
        return false;
    }
    bytes[..size.min(bytes.len())]
        .windows(4)
        .any(|w| w == brand)
}

fn swf_prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 8
        && matches!(&bytes[..3], b"FWS" | b"CWS" | b"ZWS")
        && (1..=40).contains(&bytes[3])
        && u32::from_le_bytes(bytes[4..8].try_into().unwrap()) >= 8
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    match info.format {
        "CR3" => mp4::filter(r, w, info),
        "AVI" => avi(r, w, info),
        "CAF" => caf(r, w, info),
        "DSF" => dsf(r, w, info),
        "DFF" => dff(r, w, info),
        "MOD" => title(r, w, info, 0, 20, 1080, b"M.K."),
        "XM" => xm(r, w, info),
        "S3M" => title(r, w, info, 0, 28, 44, b"SCRM"),
        "IT" => title(r, w, info, 4, 26, 0, b"IMPM"),
        "SWF" => swf(r, w, info),
        _ => unreachable!(),
    }
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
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

fn avi(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (12..=u64::from(u32::MAX)).contains(&size),
        "Unsupported AVI size.",
    )?;
    let mut head = [0u8; 12];
    read_at(r, 0, &mut head)?;
    require(
        &head[..4] == b"RIFF" && &head[8..12] == b"AVI ",
        "Unsupported AVI.",
    )?;
    let declared = u64::from(u32::from_le_bytes([head[4], head[5], head[6], head[7]]));
    require(declared + 8 == size, "Unsupported AVI size.")?;
    info.format = "AVI";
    let mut edits = Vec::new();
    let mut pos = 12u64;
    let mut count = 0;
    while pos + 8 <= size {
        count += 1;
        require(count <= MAX_BLOCKS, "Too many AVI chunks.")?;
        let mut chunk = [0u8; 8];
        read_at(r, pos, &mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let len = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]) as u64;
        let stored = 8 + len + (len & 1);
        require(pos + stored <= size, "Truncated AVI chunk.")?;
        let info_list = id == *b"LIST" && len >= 4 && {
            let mut typ = [0u8; 4];
            read_at(r, pos + 8, &mut typ)?;
            typ == *b"INFO"
        };
        if info_list || id == *b"IDIT" {
            edits.push(boxes::Edit::code(pos, *b"JUNK"));
            edits.push(boxes::Edit::zero(pos + 8, len));
            info.block("AVI metadata", stored as usize);
        }
        pos += stored;
    }
    require(pos == size, "Truncated AVI chunk.")?;
    boxes::apply(r, w, size, edits, info.preview)
}

fn caf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((8..=GIB).contains(&size), "Unsupported CAF size.")?;
    let mut head = [0u8; 8];
    read_at(r, 0, &mut head)?;
    require(&head[..4] == b"caff", "Unsupported CAF.")?;
    info.format = "CAF";
    let mut edits = Vec::new();
    let mut pos = 8u64;
    let mut count = 0;
    while pos + 12 <= size {
        count += 1;
        require(count <= MAX_BLOCKS, "Too many audio chunks.")?;
        let mut chunk = [0u8; 12];
        read_at(r, pos, &mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let len = i64::from_be_bytes(chunk[4..12].try_into().unwrap());
        require(len >= 0, "CAF chunk has no length.")?;
        let len = len as u64;
        require(len <= size - pos - 12, "Truncated CAF chunk.")?;
        if matches!(&id, b"info" | b"umid") {
            edits.push(boxes::Edit::code(pos, *b"free"));
            edits.push(boxes::Edit::zero(pos + 12, len));
            info.block("CAF metadata", (12 + len) as usize);
        }
        pos += 12 + len;
    }
    require(pos == size, "Truncated CAF chunk.")?;
    boxes::apply(r, w, size, edits, info.preview)
}

fn dsf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((28..=GIB).contains(&size), "Unsupported DSF size.")?;
    let mut head = [0u8; 28];
    read_at(r, 0, &mut head)?;
    require(&head[..4] == b"DSD ", "Unsupported DSF.")?;
    let chunk = u64::from_le_bytes(head[4..12].try_into().unwrap());
    require(chunk == 28, "Unsupported DSF header.")?;
    let meta = u64::from_le_bytes(head[20..28].try_into().unwrap());
    info.format = "DSF";
    if meta == 0 {
        return boxes::apply(r, w, size, Vec::new(), info.preview);
    }
    require(meta >= 28 && meta < size, "DSF metadata is out of range.")?;
    let mut mark = [0u8; 3];
    read_at(r, meta, &mut mark)?;
    require(
        &mark == b"ID3" || &mark == b"TAG",
        "Unsupported DSF metadata.",
    )?;
    info.block("DSF metadata", (size - meta) as usize);
    head[12..20].copy_from_slice(&meta.to_le_bytes());
    head[20..28].fill(0);
    w.write_all(&head)?;
    let mut buf = [0u8; 8192];
    if !info.preview {
        copy_span(r, w, 28, meta, &mut buf)?;
    }
    r.seek(SeekFrom::End(0))?;
    Ok(())
}

fn dff(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((16..=GIB).contains(&size), "Unsupported DSDIFF size.")?;
    let mut head = [0u8; 16];
    read_at(r, 0, &mut head)?;
    require(
        &head[..4] == b"FRM8" && &head[12..16] == b"DSD ",
        "Unsupported DSDIFF.",
    )?;
    let form = u64::from_be_bytes(head[4..12].try_into().unwrap());
    require(form == size - 12, "Truncated DSDIFF.")?;
    info.format = "DFF";
    let mut edits = Vec::new();
    let mut pos = 16u64;
    let mut count = 0;
    while pos + 12 <= size {
        count += 1;
        require(count <= MAX_BLOCKS, "Too many audio chunks.")?;
        let mut chunk = [0u8; 12];
        read_at(r, pos, &mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let len = u64::from_be_bytes(chunk[4..12].try_into().unwrap());
        require(len <= size - pos - 12, "Truncated DSDIFF chunk.")?;
        if matches!(&id, b"DIIN" | b"ID3 ") && len > 0 && !range_zero(r, pos + 12, len)? {
            info.block("DSDIFF metadata", len as usize);
            edits.push(boxes::Edit::zero(pos + 12, len));
        }
        pos += 12 + len + (len & 1);
    }
    require(pos == size || pos == size + 1, "Truncated DSDIFF chunk.")?;
    boxes::apply(r, w, size, edits, info.preview)
}

fn title(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
    at: usize,
    len: usize,
    sig_at: usize,
    sig: &[u8],
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    let need = (sig_at + sig.len()).max(at + len);
    require(
        (need as u64..=32 * 1024 * 1024).contains(&size),
        "Unsupported module size.",
    )?;
    let mut head = vec![0u8; need];
    read_at(r, 0, &mut head)?;
    if sig_at == 0 {
        require(head.starts_with(sig), "Unsupported module.")?;
    } else if info.format == "MOD" {
        require(
            matches!(
                &head[1080..1084],
                b"M.K." | b"M!K!" | b"4CHN" | b"6CHN" | b"8CHN" | b"FLT4" | b"FLT8"
            ),
            "Unsupported module.",
        )?;
    } else {
        require(
            &head[sig_at..sig_at + sig.len()] == sig,
            "Unsupported module.",
        )?;
    }
    if head[at..at + len].iter().any(|b| *b != 0) {
        info.block("Module title", len);
        info.text("Title", &head[at..at + len]);
        head[at..at + len].fill(0);
    }
    w.write_all(&head)?;
    let mut buf = [0u8; 8192];
    if info.preview {
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    copy_span(r, w, need as u64, size, &mut buf)
}

fn xm(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (60..=32 * 1024 * 1024).contains(&size),
        "Unsupported module size.",
    )?;
    let mut head = [0u8; 60];
    read_at(r, 0, &mut head)?;
    require(
        head.starts_with(b"Extended Module: ") && head[37] == 0x1a,
        "Unsupported module.",
    )?;
    info.format = "XM";
    if head[17..37].iter().any(|b| *b != 0) {
        info.block("Module title", 20);
        info.text("Title", &head[17..37]);
        head[17..37].fill(0);
    }
    w.write_all(&head)?;
    let mut buf = [0u8; 8192];
    if info.preview {
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    copy_span(r, w, 60, size, &mut buf)
}

fn swf(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))? as usize;
    require(
        (8..=32 * 1024 * 1024).contains(&size),
        "Unsupported SWF size.",
    )?;
    r.rewind()?;
    let mut data = Vec::new();
    io::copy(r, &mut data)?;
    require(swf_prefix(&data), "Unsupported SWF.")?;
    info.format = "SWF";
    if &data[..3] == b"ZWS" {
        return Err(invalid("LZMA-compressed SWF is unsupported."));
    }
    let compressed = &data[..3] == b"CWS";
    let body = if compressed {
        let mut out = Vec::new();
        ZlibDecoder::new(&data[8..])
            .read_to_end(&mut out)
            .map_err(|_| invalid("Unsupported compressed SWF."))?;
        require(out.len() <= 32 * 1024 * 1024, "SWF expanded too far.")?;
        out
    } else {
        data[8..].to_vec()
    };
    let mut pos = rect_len(&body)?;
    require(pos + 4 <= body.len(), "Truncated SWF.")?;
    pos += 4;
    let mut cleaned = body[..pos].to_vec();
    let mut changed = false;
    while pos + 2 <= body.len() {
        let header = u16::from_le_bytes([body[pos], body[pos + 1]]);
        let code = header >> 6;
        let mut len = (header & 0x3f) as usize;
        let mut head_len = 2;
        if len == 0x3f {
            require(pos + 6 <= body.len(), "Truncated SWF tag.")?;
            len = u32::from_le_bytes(body[pos + 2..pos + 6].try_into().unwrap()) as usize;
            head_len = 6;
        }
        require(pos + head_len + len <= body.len(), "Truncated SWF tag.")?;
        if matches!(code, 41 | 77) {
            info.block("SWF metadata", head_len + len);
            changed = true;
        } else {
            cleaned.extend_from_slice(&body[pos..pos + head_len + len]);
        }
        pos += head_len + len;
        if code == 0 {
            break;
        }
    }
    require(pos == body.len(), "Truncated SWF tag.")?;
    if !changed {
        w.write_all(&data)?;
        return Ok(());
    }
    let mut out = Vec::new();
    if compressed {
        out.extend_from_slice(b"CWS");
        out.push(data[3]);
        out.extend_from_slice(&((cleaned.len() + 8) as u32).to_le_bytes());
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&cleaned)?;
        let zipped = enc
            .finish()
            .map_err(|_| invalid("Could not recompress the SWF."))?;
        out.extend_from_slice(&zipped);
    } else {
        out.extend_from_slice(b"FWS");
        out.push(data[3]);
        out.extend_from_slice(&((cleaned.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&cleaned);
    }
    w.write_all(&out)?;
    Ok(())
}

fn rect_len(body: &[u8]) -> io::Result<usize> {
    require(!body.is_empty(), "Truncated SWF.")?;
    let bits = 5 + usize::from(body[0] >> 3) * 4;
    let bytes = bits.div_ceil(8);
    require(bytes <= body.len(), "Truncated SWF.")?;
    Ok(bytes)
}
