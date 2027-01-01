// SPDX-License-Identifier: GPL-3.0-only
//! Ordinary single-member gzip streams retain their compressed payload. Recognized SVGZ
//! drawings go through the SVG cleaner under a fixed expansion limit.
use super::*;
use flate2::{
    bufread::{DeflateDecoder, GzDecoder},
    write::GzEncoder,
    Compression,
};
use std::io::{BufReader, BufWriter};

fn drawing(r: &mut (impl BufRead + Seek)) -> io::Result<bool> {
    let pos = r.stream_position()?;
    let mut sample = Vec::with_capacity(4096);
    // Probe only a bounded raw Deflate prefix after the validated header.
    // Non-SVG gzip retains the original pass-through behavior.
    let _ = DeflateDecoder::new((&mut *r).take(64 * 1024))
        .take(4096)
        .read_to_end(&mut sample);
    r.seek(SeekFrom::Start(pos))?;
    Ok(xml_docs::root_name(&sample) == Some(b"svg"))
}

fn svgz(r: &mut (impl BufRead + Seek), w: &mut impl Write, info: &mut Report) -> io::Result<()> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    info.format = "SVGZ";
    require(
        r.seek(SeekFrom::End(0))? <= LIMIT,
        "Compressed SVG too large.",
    )?;
    r.rewind()?;
    {
        let gz = GzDecoder::new(&mut *r);
        let mut xml = BufReader::new(gz.take(LIMIT + 1));
        if info.preview {
            markup::svg(&mut xml, &mut io::sink(), info)?;
        } else {
            let mut encoder = GzEncoder::new(w, Compression::fast());
            {
                let mut out = BufWriter::new(&mut encoder);
                markup::svg(&mut xml, &mut out, info)?;
                out.flush()?;
            }
            encoder.finish()?;
        }
        require(xml.get_ref().limit() > 0, "SVGZ expands beyond 32 MiB.")?;
    }
    require(
        r.fill_buf()?.is_empty(),
        "Unexpected data after SVGZ member.",
    )
}

// Validate the complete member before copying its compressed bytes. A raw
// search for gzip magic cannot distinguish a second member from Deflate data.
fn single_member(r: &mut (impl BufRead + Seek)) -> io::Result<()> {
    const LIMIT: u64 = 512 * 1024 * 1024;
    require(
        r.seek(SeekFrom::End(0))? <= LIMIT,
        "Compressed gzip exceeds 512 MiB.",
    )?;
    r.rewind()?;
    let expanded = io::copy(
        &mut GzDecoder::new(&mut *r).take(LIMIT + 1),
        &mut io::sink(),
    )?;
    require(expanded <= LIMIT, "Gzip expands beyond 512 MiB.")?;
    require(
        r.fill_buf()?.is_empty(),
        "Concatenated gzip members or trailing data are unsupported.",
    )
}

fn cstr(r: &mut impl BufRead, limit: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let b = byte(r)?;
        if b == 0 {
            return Ok(out);
        }
        require(out.len() < limit, "Oversized gzip field.")?;
        out.push(b);
    }
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let magic = take::<10>(r)?;
    require(magic[..3] == *b"\x1f\x8b\x08", "Unsupported gzip method.")?;
    let flags = magic[3];
    require(flags & 0xe0 == 0, "Unsupported gzip flag.")?;
    let mtime = u32::from_le_bytes(magic[4..8].try_into().unwrap());
    if mtime != 0 {
        info.block("Gzip time", 4);
        info.row("Modification time", &mtime.to_string());
    }
    if flags & 1 != 0 {
        info.block("Gzip text hint", 1);
    }
    if magic[9] != 255 {
        info.block("Gzip operating system", 1);
        info.row("Operating system", &magic[9].to_string());
    }
    if flags & 4 != 0 {
        let n = u16::from_le_bytes(take::<2>(r)?) as usize;
        let extra = sample(r, n, info.capturing())?;
        info.block("Gzip extra", n);
        info.text("Extra", &extra);
    }
    if flags & 8 != 0 {
        let name = cstr(r, 1024)?;
        info.block("Gzip filename", name.len());
        info.text("Filename", &name);
    }
    if flags & 16 != 0 {
        let comment = cstr(r, 8192)?;
        info.block("Gzip comment", comment.len());
        info.text("Comment", &comment);
    }
    if flags & 2 != 0 {
        let _crc = take::<2>(r)?;
        info.block("Gzip header checksum", 2);
    }
    if drawing(r)? {
        return svgz(r, w, info);
    }
    let payload = r.stream_position()?;
    single_member(r)?;
    r.seek(SeekFrom::Start(payload))?;
    let mut head = [0; 10];
    head[..3].copy_from_slice(b"\x1f\x8b\x08");
    head[8] = magic[8];
    head[9] = 255;
    w.write_all(&head)?;
    require(io::copy(r, w)? >= 8, "Truncated gzip payload.")
}
