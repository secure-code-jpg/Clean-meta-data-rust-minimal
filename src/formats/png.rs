// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn metadata(key: &[u8; 4], n: usize, data: &[u8], info: &mut Report) {
    let label = match key {
        b"iCCP" => "ICC color profile",
        b"tIME" => "Modification time",
        b"pHYs" => "Physical dimensions",
        b"tEXt" => "Text",
        b"zTXt" => "Compressed text",
        b"iTXt" => "International text / XMP",
        _ => "Ancillary PNG chunk",
    };
    info.block(label, n);
    if !info.capturing() {
        return;
    }
    match key {
        b"tEXt" | b"iTXt" | b"zTXt" => {
            let Some(index) = data.iter().position(|&b| b == 0) else {
                return;
            };
            let name = String::from_utf8_lossy(&data[..index.min(80)]);
            let mut value = &data[index + 1..];
            if key == b"zTXt" || (key == b"iTXt" && !value.starts_with(&[0, 0])) {
                info.row(&name, "Compressed field");
                return;
            }
            if key == b"iTXt" {
                value = &value[2..];
                for _ in 0..2 {
                    let Some(i) = value.iter().position(|&b| b == 0) else {
                        return;
                    };
                    value = &value[i + 1..];
                }
            }
            info.text(&name, value);
        }
        b"tIME" if data.len() == 7 => info.row(
            "UTC",
            &format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                u16::from_be_bytes([data[0], data[1]]),
                data[2],
                data[3],
                data[4],
                data[5],
                data[6]
            ),
        ),
        _ => (),
    }
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    w.write_all(&take::<8>(r)?)?;
    let (mut pixels, mut ended) = (false, false);
    for index in 0..MAX_BLOCKS {
        let len = take::<4>(r)?;
        let n = u32::from_be_bytes(len) as usize;
        let key = take::<4>(r)?;
        require(
            n <= 0x7fff_ffff && key.iter().all(u8::is_ascii_alphabetic),
            "Invalid PNG chunk.",
        )?;
        require(
            (index == 0) == (&key == b"IHDR") && (index != 0 || n == 13),
            "Invalid PNG header.",
        )?;
        if &key == b"IDAT" {
            require(!ended, "Split PNG image stream.")?;
            pixels |= n > 0;
        } else if pixels {
            ended = true;
        }
        let keep = matches!(
            &key,
            b"IHDR"
                | b"PLTE"
                | b"IDAT"
                | b"IEND"
                | b"tRNS"
                | b"cHRM"
                | b"gAMA"
                | b"sRGB"
                | b"bKGD"
                | b"sBIT"
                | b"cICP"
                | b"mDCV"
                | b"cLLI"
                | b"acTL"
                | b"fcTL"
                | b"fdAT"
        );
        require(
            keep || key[0].is_ascii_lowercase(),
            "Unknown critical PNG chunk.",
        )?;
        // For PNG text, the keyword identifies standard XMP packets.
        const XMP: &[u8] = b"XML:com.adobe.xmp\0";
        let mut prefix = [0; XMP.len()];
        let text = matches!(&key, b"tEXt" | b"iTXt" | b"zTXt");
        let pre = if text && n >= XMP.len() {
            r.read_exact(&mut prefix)?;
            &prefix[..]
        } else {
            &[][..]
        };
        let group = match &key {
            b"eXIf" => Category::Exif,
            b"iCCP" => Category::Color,
            _ if pre == XMP => Category::Xmp,
            _ if text => Category::Text,
            _ => Category::ImageExtras,
        };
        let keep = keep || !info.policy.enabled(group);
        if keep {
            w.write_all(&len)?;
            w.write_all(&key)?;
            w.write_all(pre)?;
        }
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&key);
        hasher.update(pre);
        let cap = if !keep
            && (info.capturing()
                || (&key == b"eXIf" && info.policy.enabled(Category::KeepOrientation)))
        {
            n.min(SAMPLE)
        } else {
            0
        };
        let mut data = Vec::with_capacity(cap);
        if cap > 0 {
            data.extend_from_slice(pre);
        }
        pump(r, n - pre.len(), |buf| {
            hasher.update(buf);
            if keep {
                w.write_all(buf)?;
            } else {
                data.extend_from_slice(&buf[..buf.len().min(cap - data.len())]);
            }
            Ok(())
        })?;
        let crc = take::<4>(r)?;
        require(
            u32::from_be_bytes(crc) == hasher.finalize(),
            "PNG checksum mismatch.",
        )?;
        if keep {
            w.write_all(&crc)?;
        } else if &key == b"eXIf" {
            if let Some(clean) = orientation::filter(&data, n, info)? {
                let mut hash = crc32fast::Hasher::new();
                hash.update(&key);
                hash.update(&clean);
                w.write_all(&(clean.len() as u32).to_be_bytes())?;
                w.write_all(&key)?;
                w.write_all(&clean)?;
                w.write_all(&hash.finalize().to_be_bytes())?;
            }
        } else {
            metadata(&key, n, &data, info);
        }
        if &key == b"IEND" {
            return require(n == 0 && pixels, "Invalid PNG end.");
        }
    }
    Err(invalid("Too many PNG chunks."))
}
