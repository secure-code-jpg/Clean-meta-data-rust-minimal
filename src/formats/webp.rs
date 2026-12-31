// SPDX-License-Identifier: GPL-3.0-only
use super::*;

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut (impl Write + Seek),
    info: &mut Report,
) -> io::Result<()> {
    let header = take::<12>(r)?;
    let size = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let mut left = size
        .checked_sub(4)
        .ok_or_else(|| invalid("Bad WebP size."))?;
    let mut removed = 0;
    let mut image = false;
    let mut animated = false;
    let mut saw_anim = false;
    w.write_all(&header)?;
    for index in 0..MAX_BLOCKS {
        if left == 0 {
            break;
        }
        let key = take::<4>(r)?;
        let len = take::<4>(r)?;
        let n = u32::from_le_bytes(len);
        let span = n
            .checked_add(8 + (n & 1))
            .ok_or_else(|| invalid("Bad WebP chunk size."))?;
        left = left
            .checked_sub(span)
            .ok_or_else(|| invalid("Truncated WebP chunk."))?;
        let keep = matches!(
            &key,
            b"VP8X" | b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF"
        );
        if keep {
            w.write_all(&key)?;
            w.write_all(&len)?;
        }
        match &key {
            b"VP8X" => {
                require(index == 0 && n == 10, "Invalid WebP extended header.")?;
                let mut ext = take::<10>(r)?;
                animated = ext[0] & 2 != 0;
                ext[0] &= !0x2c; // ICC, EXIF, XMP. The animation bit stays.
                w.write_all(&ext)?;
            }
            b"VP8 " | b"VP8L" | b"ALPH" => {
                require(!animated && !image && n > 0, "Invalid WebP image order.")?;
                image = &key != b"ALPH";
                pump(r, n as usize, |buf| w.write_all(buf))?;
            }
            b"ANIM" => {
                require(
                    animated && !saw_anim && !image && n == 6,
                    "Invalid WebP animation header.",
                )?;
                saw_anim = true;
                pump(r, n as usize, |buf| w.write_all(buf))?;
            }
            b"ANMF" => {
                require(animated && saw_anim && n >= 16, "Invalid WebP frame.")?;
                image = true;
                pump(r, n as usize, |buf| w.write_all(buf))?;
            }
            _ => {
                let data = sample(r, n as usize, info.capturing())?;
                removed += span;
                match &key {
                    b"EXIF" => {
                        info.block("EXIF", n as usize);
                        info.exif(&data);
                    }
                    b"XMP " => {
                        info.block("XMP", n as usize);
                        info.text("XMP preview", &data);
                    }
                    b"ICCP" => info.block("ICC color profile", n as usize),
                    _ => info.block("Private WebP chunk", n as usize),
                }
            }
        }
        if n % 2 != 0 {
            require(byte(r)? == 0, "Invalid WebP padding.")?;
            if keep {
                w.write_all(&[0])?;
            }
        }
    }
    require(left == 0 && image, "Incomplete WebP image.")?;
    require(!animated || saw_anim, "Incomplete WebP animation.")?;
    w.seek(SeekFrom::Start(4))?;
    w.write_all(&(size - removed).to_le_bytes())?;
    w.seek(SeekFrom::End(0))?;
    Ok(())
}
