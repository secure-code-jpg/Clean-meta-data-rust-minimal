// SPDX-License-Identifier: GPL-3.0-only
//! ISO 9660 volume descriptors. File names and directory records stay.
use super::*;

const SECTOR: u64 = 2048;
const START: u64 = 16 * SECTOR;
const MAX_FILE: u64 = 8 * 1024 * 1024 * 1024;

struct Edit {
    at: u64,
    data: Vec<u8>,
}

pub(super) fn matches(r: &mut (impl Read + Seek)) -> io::Result<bool> {
    for index in 0..8 {
        let at = START + index * SECTOR;
        if r.seek(SeekFrom::Start(at)).is_err() {
            return Ok(false);
        }
        let mut buf = [0u8; 7];
        if r.read(&mut buf)? < 7 {
            return Ok(false);
        }
        if &buf[1..6] != b"CD001" {
            return Ok(false);
        }
        if buf[0] == 255 {
            return Ok(false);
        }
        if buf[0] == 1 || buf[0] == 2 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn blank_descriptor(sector: &[u8], at: u64, edits: &mut Vec<Edit>, info: &mut Report) {
    const TEXT: [(usize, usize); 9] = [
        (8, 32),
        (40, 32),
        (190, 128),
        (318, 128),
        (446, 128),
        (574, 128),
        (702, 37),
        (739, 37),
        (776, 37),
    ];
    for (off, len) in TEXT {
        let field = &sector[off..off + len];
        if field.iter().all(|b| *b == 0 || *b == b' ') {
            continue;
        }
        info.block("ISO identifier", len);
        info.text("Identifier", field);
        edits.push(Edit {
            at: at + off as u64,
            data: vec![b' '; len],
        });
    }
    for off in [813usize, 830, 847, 864] {
        let field = &sector[off..off + 17];
        let blank = field[..16].iter().all(|b| *b == b'0') && field[16] == 0;
        if blank {
            continue;
        }
        info.block("ISO date", 17);
        let mut data = vec![b'0'; 16];
        data.push(0);
        edits.push(Edit {
            at: at + off as u64,
            data,
        });
    }
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (START + SECTOR..=MAX_FILE).contains(&size),
        "Unsupported ISO size.",
    )?;
    info.format = "ISO";
    let mut edits = Vec::new();
    let mut saw = false;
    for index in 0..32 {
        let at = START + index * SECTOR;
        if at + SECTOR > size {
            break;
        }
        let mut sector = [0u8; SECTOR as usize];
        r.seek(SeekFrom::Start(at))?;
        r.read_exact(&mut sector)?;
        if &sector[1..6] != b"CD001" {
            break;
        }
        if sector[0] == 255 {
            break;
        }
        if sector[0] == 1 || sector[0] == 2 {
            saw = true;
            blank_descriptor(&sector, at, &mut edits, info);
        }
    }
    require(saw, "ISO volume descriptor is missing.")?;
    if info.preview {
        r.seek(SeekFrom::End(0))?;
        return Ok(());
    }
    edits.sort_unstable_by_key(|edit| edit.at);
    let mut pos = 0u64;
    let mut buf = [0u8; 8192];
    for edit in &edits {
        require(edit.at >= pos, "Overlapping ISO edit.")?;
        r.seek(SeekFrom::Start(pos))?;
        let mut left = edit.at - pos;
        while left > 0 {
            let n = (left as usize).min(buf.len());
            r.read_exact(&mut buf[..n])?;
            w.write_all(&buf[..n])?;
            left -= n as u64;
        }
        w.write_all(&edit.data)?;
        pos = edit.at + edit.data.len() as u64;
    }
    r.seek(SeekFrom::Start(pos))?;
    io::copy(r, w)?;
    Ok(())
}
