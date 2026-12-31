// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn palette(r: &mut impl BufRead, w: &mut impl Write, packed: u8) -> io::Result<()> {
    if packed & 0x80 != 0 {
        pump(r, 6usize << (packed & 7), |buf| w.write_all(buf))?;
    }
    Ok(())
}

fn subblocks(
    r: &mut impl BufRead,
    w: &mut impl Write,
    keep: bool,
    preview: &mut Vec<u8>,
) -> io::Result<usize> {
    let mut total = 0;
    loop {
        let n = byte(r)?;
        if keep {
            w.write_all(&[n])?;
        }
        if n == 0 {
            return Ok(total);
        }
        total += n as usize;
        pump(r, n as usize, |buf| {
            if keep {
                w.write_all(buf)?;
            } else if preview.len() < 512 {
                preview.extend_from_slice(&buf[..buf.len().min(512 - preview.len())]);
            }
            Ok(())
        })?;
    }
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let header = take::<13>(r)?;
    w.write_all(&header)?;
    palette(r, w, header[10])?;
    let mut image = false;
    let mut text = Vec::new();
    for _ in 0..MAX_BLOCKS {
        text.clear();
        match byte(r)? {
            0x3b => {
                require(image, "GIF has no image.")?;
                return w.write_all(&[0x3b]);
            }
            0x2c => {
                let d = take::<9>(r)?;
                w.write_all(&[0x2c])?;
                w.write_all(&d)?;
                palette(r, w, d[8])?;
                let bits = byte(r)?;
                require((2..=8).contains(&bits), "Bad GIF code size.")?;
                w.write_all(&[bits])?;
                require(
                    subblocks(r, w, true, &mut text)? > 0,
                    "Missing GIF image data.",
                )?;
                image = true;
            }
            0x21 => match byte(r)? {
                0xf9 => {
                    let gce = take::<6>(r)?;
                    require(gce[0] == 4 && gce[5] == 0, "Bad GIF graphics control.")?;
                    w.write_all(&[0x21, 0xf9])?;
                    w.write_all(&gce)?;
                }
                0x01 => {
                    // Plain Text is rendered content, not a comment.
                    require(byte(r)? == 12, "Invalid GIF text descriptor.")?;
                    w.write_all(&[0x21, 0x01, 12])?;
                    w.write_all(&take::<12>(r)?)?;
                    subblocks(r, w, true, &mut text)?;
                }
                0xff => {
                    require(byte(r)? == 11, "Bad GIF application identifier.")?;
                    let id = take::<11>(r)?;
                    if matches!(&id, b"NETSCAPE2.0" | b"ANIMEXTS1.0") {
                        let looping = take::<5>(r)?;
                        require(
                            looping.starts_with(&[3, 1]) && looping[4] == 0,
                            "Unknown GIF loop data.",
                        )?;
                        w.write_all(&[0x21, 0xff, 11])?;
                        w.write_all(&id)?;
                        w.write_all(&looping)?;
                    } else {
                        let len = subblocks(r, w, false, &mut text)?;
                        info.block("Application extension", len);
                        info.text("Application", &id);
                    }
                }
                0xfe => {
                    let len = subblocks(r, w, false, &mut text)?;
                    info.block("GIF comment", len);
                    info.text("Comment", &text);
                }
                _ => return Err(invalid("Unrecognized GIF extension.")),
            },
            _ => return Err(invalid("Invalid GIF block.")),
        }
    }
    Err(invalid("Too many GIF blocks."))
}
