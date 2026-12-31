// SPDX-License-Identifier: GPL-3.0-only
//! One gzip member. The compressed payload and trailer are copied unchanged.
use super::*;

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
    r: &mut impl BufRead,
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
    let mut head = [0; 10];
    head[..3].copy_from_slice(b"\x1f\x8b\x08");
    head[8] = magic[8];
    head[9] = 255;
    w.write_all(&head)?;
    require(io::copy(r, w)? >= 8, "Truncated gzip payload.")
}
