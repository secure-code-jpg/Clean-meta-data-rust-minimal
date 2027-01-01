// SPDX-License-Identifier: GPL-3.0-only
//! POSIX ustar archives. File bytes stay in place; identity fields are cleared.
use super::*;

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 512 && &bytes[257..262] == b"ustar" && checksum_ok(bytes)
}

fn checksum_ok(bytes: &[u8]) -> bool {
    let mut header = [0; 512];
    header.copy_from_slice(&bytes[..512]);
    octal(&header[148..156]).is_ok_and(|stored| stored == u64::from(sum(&header)))
}

fn sum(header: &[u8; 512]) -> u32 {
    header.iter().enumerate().fold(0, |total, (i, &b)| {
        total + u32::from(if (148..156).contains(&i) { b' ' } else { b })
    })
}

fn octal(bytes: &[u8]) -> io::Result<u64> {
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], 0 | b' ') {
        end -= 1;
    }
    let mut start = 0;
    while start < end && bytes[start] == b' ' {
        start += 1;
    }
    if start == end {
        return Ok(0);
    }
    require(
        bytes[start] & 0x80 == 0,
        "Binary tar fields are unsupported.",
    )?;
    let text =
        std::str::from_utf8(&bytes[start..end]).map_err(|_| invalid("Invalid tar number."))?;
    u64::from_str_radix(text, 8).map_err(|_| invalid("Invalid tar number."))
}

fn put_octal(dst: &mut [u8], value: u64) {
    let body = dst.len() - 1;
    let text = format!("{value:0body$o}");
    dst[..body].copy_from_slice(text.as_bytes());
    dst[body] = 0;
}

fn put_checksum(header: &mut [u8; 512]) {
    let text = format!("{:06o}\0 ", sum(header));
    header[148..156].copy_from_slice(text.as_bytes());
}

fn named(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| b != 0)
}

fn clean_header(header: &mut [u8; 512], info: &mut Report) -> io::Result<bool> {
    require(&header[257..262] == b"ustar", "Unsupported tar header.")?;
    let uid = octal(&header[108..116])?;
    let gid = octal(&header[116..124])?;
    let mtime = octal(&header[136..148])?;
    let owner = named(&header[265..297]);
    let group = named(&header[297..329]);
    if uid == 0 && gid == 0 && mtime == 0 && !owner && !group {
        return Ok(false);
    }
    if owner {
        info.text("Owner", &header[265..297]);
    }
    if group {
        info.text("Group", &header[297..329]);
    }
    if mtime != 0 {
        info.row("Modification time", &mtime.to_string());
    }
    info.block("Tar identity", 1);
    put_octal(&mut header[108..116], 0);
    put_octal(&mut header[116..124], 0);
    put_octal(&mut header[136..148], 0);
    header[265..329].fill(0);
    put_checksum(header);
    Ok(true)
}

fn drop_key(key: &[u8]) -> io::Result<bool> {
    require(
        !key.starts_with(b"GNU.sparse"),
        "Sparse tar entries are unsupported.",
    )?;
    Ok(matches!(
        key,
        b"atime" | b"ctime" | b"mtime" | b"uname" | b"gname" | b"uid" | b"gid" | b"comment"
    ) || key.starts_with(b"SCHILY.xattr.")
        || key.starts_with(b"LIBARCHIVE.xattr."))
}

fn clean_pax(body: &[u8], info: &mut Report) -> io::Result<Option<Vec<u8>>> {
    let mut i = 0;
    let mut kept = Vec::new();
    let mut removed = false;
    while i < body.len() {
        if body[i] == 0 {
            require(body[i..].iter().all(|&b| b == 0), "Invalid pax padding.")?;
            break;
        }
        let start = i;
        while i < body.len() && body[i] != b' ' {
            i += 1;
        }
        require(i < body.len(), "Invalid pax record.")?;
        let len: usize = std::str::from_utf8(&body[start..i])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| invalid("Invalid pax length."))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| invalid("Invalid pax length."))?;
        require(len > i - start && end <= body.len(), "Invalid pax length.")?;
        let rec = &body[start..end];
        require(rec.ends_with(b"\n"), "Invalid pax record.")?;
        let eq = rec
            .iter()
            .position(|&b| b == b'=')
            .ok_or_else(|| invalid("Invalid pax record."))?;
        let key = &rec[i - start + 1..eq];
        let value = &rec[eq + 1..rec.len() - 1];
        if drop_key(key)? {
            removed = true;
            info.block("Pax record", rec.len());
            info.text(&String::from_utf8_lossy(key), value);
        } else {
            kept.extend_from_slice(rec);
        }
        i = end;
    }
    require(
        i == body.len() || body[i..].iter().all(|&b| b == 0),
        "Truncated pax record.",
    )?;
    Ok(removed.then_some(kept))
}

fn read_block(r: &mut impl Read) -> io::Result<[u8; 512]> {
    let mut block = [0; 512];
    r.read_exact(&mut block)?;
    Ok(block)
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut zeros = 0;
    for _ in 0..100_000 {
        let mut header = read_block(r)?;
        if header == [0; 512] {
            w.write_all(&header)?;
            zeros += 1;
            if zeros == 2 {
                require(r.fill_buf()?.is_empty(), "Trailing tar data.")?;
                return Ok(());
            }
            continue;
        }
        require(zeros == 0, "Missing tar end marker.")?;
        require(prefix(&header), "Tar checksum mismatch.")?;
        let size = octal(&header[124..136])?;
        let kind = header[156];
        require(kind != b'S', "Sparse tar entries are unsupported.")?;
        let blocks = size.div_ceil(512);
        require(blocks <= usize::MAX as u64, "Tar member is too large.")?;
        if matches!(kind, b'x' | b'g' | b'X') {
            require(size <= 1024 * 1024, "Pax header is too large.")?;
            let mut body = vec![0; size as usize];
            r.read_exact(&mut body)?;
            let pad = (blocks * 512 - size) as usize;
            let mut padding = vec![0; pad];
            r.read_exact(&mut padding)?;
            let cleaned = clean_header(&mut header, info)?;
            if let Some(kept) = clean_pax(&body, info)? {
                if kept.is_empty() {
                    continue;
                }
                put_octal(&mut header[124..136], kept.len() as u64);
                put_checksum(&mut header);
                w.write_all(&header)?;
                w.write_all(&kept)?;
                let new_pad = kept.len().next_multiple_of(512) - kept.len();
                w.write_all(&vec![0; new_pad])?;
            } else if cleaned {
                w.write_all(&header)?;
                w.write_all(&body)?;
                w.write_all(&padding)?;
            } else {
                // Restore the original header, whose checksum was not rewritten.
                w.write_all(&header)?;
                w.write_all(&body)?;
                w.write_all(&padding)?;
            }
            continue;
        }
        clean_header(&mut header, info)?;
        w.write_all(&header)?;
        let bytes = blocks * 512;
        require(
            io::copy(&mut r.take(bytes), w)? == bytes,
            "Truncated tar member.",
        )?;
    }
    Err(invalid("Tar archive has too many members."))
}
