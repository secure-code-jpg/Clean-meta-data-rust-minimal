// SPDX-License-Identifier: GPL-3.0-only
//! Truevision TGA with a footer. Image data stays compressed or raw as stored.
use super::*;

pub(super) fn matches(r: &mut (impl Read + Seek)) -> io::Result<bool> {
    let len = r.seek(SeekFrom::End(0))?;
    if len < 44 {
        return Ok(false);
    }
    r.seek(SeekFrom::End(-18))?;
    let mut tail = [0; 18];
    r.read_exact(&mut tail)?;
    if &tail != b"TRUEVISION-XFILE.\0" {
        return Ok(false);
    }
    r.rewind()?;
    let mut head = [0; 18];
    if r.read(&mut head)? != 18 {
        return Ok(false);
    }
    Ok(plausible(&head))
}

fn plausible(h: &[u8; 18]) -> bool {
    matches!(h[1], 0 | 1)
        && matches!(h[2], 1 | 2 | 3 | 9 | 10 | 11)
        && matches!(h[16], 8 | 15 | 16 | 24 | 32)
        && u16::from_le_bytes([h[12], h[13]]) > 0
        && u16::from_le_bytes([h[14], h[15]]) > 0
}

fn pixel_size(depth: u8) -> io::Result<usize> {
    require(
        matches!(depth, 8 | 15 | 16 | 24 | 32),
        "Unsupported TGA depth.",
    )?;
    Ok(if depth == 15 {
        2
    } else {
        usize::from(depth.div_ceil(8))
    })
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let len = r.seek(SeekFrom::End(0))?;
    r.rewind()?;
    require(
        (44..=512 * 1024 * 1024).contains(&len),
        "Unsupported TGA size.",
    )?;
    let mut head = take::<18>(r)?;
    require(plausible(&head), "Unsupported TGA header.")?;
    let id_len = usize::from(head[0]);
    if id_len > 0 {
        let id = sample(r, id_len, info.capturing())?;
        info.block("TGA identifier", id_len);
        info.text("Identifier", &id);
        head[0] = 0;
    }
    w.write_all(&head)?;
    if head[1] == 1 {
        let entries = u16::from_le_bytes(head[5..7].try_into().unwrap()) as usize;
        let bytes = entries * pixel_size(head[7])?;
        pump(r, bytes, |buf| w.write_all(buf))?;
    } else {
        require(head[1] == 0, "Invalid TGA colormap.")?;
    }
    let width = u16::from_le_bytes(head[12..14].try_into().unwrap()) as u64;
    let height = u16::from_le_bytes(head[14..16].try_into().unwrap()) as u64;
    let pixels = width * height;
    require(pixels <= 64 * 1024 * 1024, "TGA image is too large.")?;
    let pixel = pixel_size(head[16])?;
    if matches!(head[2], 9..=11) {
        let mut done = 0u64;
        while done < pixels {
            let packet = byte(r)?;
            w.write_all(&[packet])?;
            let count = u64::from(packet & 0x7f) + 1;
            require(done + count <= pixels, "TGA run exceeds the image.")?;
            let bytes = if packet & 0x80 == 0 {
                pixel * count as usize
            } else {
                pixel
            };
            pump(r, bytes, |buf| w.write_all(buf))?;
            done += count;
        }
    } else {
        pump(r, pixels as usize * pixel, |buf| w.write_all(buf))?;
    }
    let pos = r.stream_position()?;
    let footer_at = len - 26;
    require(pos <= footer_at, "TGA image overlaps its footer.")?;
    let extra = (footer_at - pos) as usize;
    if extra > 0 {
        let preview = sample(r, extra, info.capturing())?;
        info.block("TGA extension", extra);
        info.text("Extension", &preview);
    }
    let mut footer = take::<26>(r)?;
    require(
        &footer[8..] == b"TRUEVISION-XFILE.\0",
        "Missing TGA footer.",
    )?;
    if footer[..8] != [0; 8] {
        info.block("TGA footer pointers", 8);
        footer[..8].fill(0);
    }
    w.write_all(&footer)?;
    Ok(())
}
