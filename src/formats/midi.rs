// SPDX-License-Identifier: GPL-3.0-only
//! Standard MIDI files. Musical events stay; descriptive meta events do not.
use super::*;

const MAX: u64 = 16 * 1024 * 1024;

fn vlq(data: &[u8], i: &mut usize) -> io::Result<u32> {
    let mut n = 0u32;
    for _ in 0..4 {
        require(*i < data.len(), "Truncated MIDI value.")?;
        let b = data[*i];
        *i += 1;
        n = (n << 7) | u32::from(b & 0x7f);
        require(n < 0x0fff_ffff, "MIDI value is too large.")?;
        if b & 0x80 == 0 {
            return Ok(n);
        }
    }
    Err(invalid("MIDI value is too long."))
}

fn write_vlq(out: &mut Vec<u8>, mut n: u32) {
    let mut bytes = [0; 4];
    let mut count = 0;
    bytes[count] = (n & 0x7f) as u8;
    count += 1;
    n >>= 7;
    while n > 0 {
        bytes[count] = (n & 0x7f) as u8 | 0x80;
        count += 1;
        n >>= 7;
    }
    while count > 0 {
        count -= 1;
        out.push(bytes[count]);
    }
}

fn event_end(data: &[u8], i: &mut usize, status: u8) -> io::Result<()> {
    let data_len = match status & 0xf0 {
        0xc0 | 0xd0 => 1,
        0x80 | 0x90 | 0xa0 | 0xb0 | 0xe0 => 2,
        _ => return Err(invalid("Unsupported MIDI event.")),
    };
    require(*i + data_len <= data.len(), "Truncated MIDI event.")?;
    *i += data_len;
    Ok(())
}

fn clean_track(data: &[u8], info: &mut Report) -> io::Result<Vec<u8>> {
    let mut i = 0;
    let mut running = None;
    let mut pending = 0u32;
    let mut out = Vec::new();
    while i < data.len() {
        let delta = vlq(data, &mut i)?;
        let start = i;
        require(i < data.len(), "Truncated MIDI track.")?;
        let mut status = data[i];
        if status & 0x80 == 0 {
            status = running.ok_or_else(|| invalid("MIDI running status is missing."))?;
        } else {
            i += 1;
        }
        if status == 0xff {
            running = None;
            require(i < data.len(), "Truncated MIDI meta event.")?;
            let kind = data[i];
            i += 1;
            let len = vlq(data, &mut i)? as usize;
            require(i + len <= data.len(), "Truncated MIDI meta event.")?;
            let text = &data[i..i + len];
            i += len;
            let drop = matches!(kind, 0x01..=0x09 | 0x7f);
            if drop {
                pending = pending
                    .checked_add(delta)
                    .ok_or_else(|| invalid("MIDI timing overflow."))?;
                info.block("MIDI text", len);
                if matches!(kind, 0x01..=0x09) {
                    info.text("Text", text);
                }
                continue;
            }
            require(kind != 0x2f || len == 0, "Invalid MIDI end of track.")?;
        } else if matches!(status, 0xf0 | 0xf7) {
            running = None;
            let len = vlq(data, &mut i)? as usize;
            require(i + len <= data.len(), "Truncated MIDI system event.")?;
            i += len;
        } else {
            if data[start] & 0x80 != 0 {
                running = Some(status);
            }
            event_end(data, &mut i, status)?;
        }
        let when = pending
            .checked_add(delta)
            .ok_or_else(|| invalid("MIDI timing overflow."))?;
        pending = 0;
        write_vlq(&mut out, when);
        out.extend_from_slice(&data[start..i]);
    }
    require(pending == 0, "MIDI track lost its ending.")?;
    require(
        out.len() >= 3 && out[out.len() - 3..] == [0xff, 0x2f, 0x00],
        "MIDI track has no end marker.",
    )?;
    Ok(out)
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut data = Vec::new();
    require(
        io::copy(&mut r.take(MAX + 1), &mut data)? <= MAX && r.fill_buf()?.is_empty(),
        "Unsupported MIDI size.",
    )?;
    require(
        data.len() >= 22 && data.starts_with(b"MThd") && data[4..8] == [0, 0, 0, 6],
        "Invalid MIDI header.",
    )?;
    let tracks = u16::from_be_bytes(data[10..12].try_into().unwrap()) as usize;
    require(
        (1..=4096).contains(&tracks),
        "Unsupported MIDI track count.",
    )?;
    let mut i = 14;
    let mut rebuilt = data[..14].to_vec();
    for _ in 0..tracks {
        require(
            i + 8 <= data.len() && &data[i..i + 4] == b"MTrk",
            "Invalid MIDI track.",
        )?;
        let len = u32::from_be_bytes(data[i + 4..i + 8].try_into().unwrap()) as usize;
        i += 8;
        require(i + len <= data.len(), "Truncated MIDI track.")?;
        let cleaned = clean_track(&data[i..i + len], info)?;
        rebuilt.extend_from_slice(b"MTrk");
        rebuilt.extend_from_slice(&(cleaned.len() as u32).to_be_bytes());
        rebuilt.extend_from_slice(&cleaned);
        i += len;
    }
    require(i == data.len(), "Trailing MIDI data.")?;
    if info.blocks == 0 {
        w.write_all(&data)?;
    } else if !info.preview {
        w.write_all(&rebuilt)?;
    }
    Ok(())
}
