// SPDX-License-Identifier: GPL-3.0-only
//! 7z comments and timestamps. Packed file bytes are not decompressed.
use super::*;
use flate2::read::DeflateDecoder;

const MAX_FILE: u64 = 256 * 1024 * 1024;
const MAX_HEADER: usize = 16 * 1024 * 1024;
const SIG: [u8; 6] = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];

struct Streams {
    end: usize,
    pack_pos: u64,
    pack_size: u64,
    coder: Vec<u8>,
    props: Vec<u8>,
    unpack: u64,
    simple: bool,
}

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 32 && bytes.starts_with(&SIG) && bytes[6] == 0 && matches!(bytes[7], 2..=4)
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((32..=MAX_FILE).contains(&size), "Unsupported 7z size.")?;
    let mut start = [0u8; 32];
    read_at(r, 0, &mut start)?;
    require(prefix(&start), "Unsupported 7z.")?;
    let offset = u64::from_le_bytes(start[12..20].try_into().unwrap());
    let hsize = u64::from_le_bytes(start[20..28].try_into().unwrap()) as usize;
    let hcrc = u32::from_le_bytes(start[28..32].try_into().unwrap());
    require(
        hsize <= MAX_HEADER
            && offset
                .checked_add(hsize as u64)
                .is_some_and(|end| end == size - 32),
        "Unsupported 7z header.",
    )?;
    require(
        crc32fast::hash(&start[12..32]) == u32::from_le_bytes(start[8..12].try_into().unwrap()),
        "7z header checksum does not match.",
    )?;
    let mut next = vec![0u8; hsize];
    if hsize > 0 {
        read_at(r, 32 + offset, &mut next)?;
    }
    require(
        crc32fast::hash(&next) == hcrc,
        "7z header checksum does not match.",
    )?;
    info.format = "7z";
    let (header, pack_pos) = if next.first() == Some(&0x17) {
        let decoded = decode_encoded(r, &next, offset)?;
        (decoded.0, Some(decoded.1))
    } else {
        (next, None)
    };
    let (stripped, dropped) = strip(&header)?;
    if dropped == 0 {
        r.rewind()?;
        io::copy(r, w)?;
        return Ok(());
    }
    info.block("7z metadata", dropped);
    let keep = pack_pos.unwrap_or(offset);
    require(keep <= offset, "Unsupported 7z layout.")?;
    let crc = crc32fast::hash(&stripped);
    w.write_all(&start_header(keep, stripped.len() as u64, crc))?;
    copy_span(r, w, 32, 32 + keep)?;
    w.write_all(&stripped)?;
    r.seek(SeekFrom::End(0))?;
    Ok(())
}

fn start_header(offset: u64, size: u64, crc: u32) -> [u8; 32] {
    let mut head = [0u8; 32];
    head[..6].copy_from_slice(&SIG);
    head[7] = 4;
    head[12..20].copy_from_slice(&offset.to_le_bytes());
    head[20..28].copy_from_slice(&size.to_le_bytes());
    head[28..32].copy_from_slice(&crc.to_le_bytes());
    let sum = crc32fast::hash(&head[12..32]);
    head[8..12].copy_from_slice(&sum.to_le_bytes());
    head
}

fn decode_encoded(
    r: &mut (impl Read + Seek),
    next: &[u8],
    packed_len: u64,
) -> io::Result<(Vec<u8>, u64)> {
    require(next.len() >= 2, "Truncated 7z header.")?;
    let streams = parse_streams(&next[1..])?;
    require(streams.end + 1 == next.len(), "Truncated 7z header.")?;
    require(streams.simple, "Unsupported 7z header encoding.")?;
    require(
        streams.pack_size <= MAX_HEADER as u64
            && streams.pack_pos.checked_add(streams.pack_size) == Some(packed_len),
        "Unsupported 7z layout.",
    )?;
    let mut packed = vec![0u8; streams.pack_size as usize];
    if streams.pack_size > 0 {
        read_at(r, 32 + streams.pack_pos, &mut packed)?;
    }
    let plain = decompress(&streams.coder, &streams.props, streams.unpack, &packed)?;
    Ok((plain, streams.pack_pos))
}

// The LZMA2 API has no dictionary limit parameter. Check every chunk's
// declared expansion before decoding into a fixed-size output slice.
fn check_lzma2(mut data: &[u8], mut remaining: usize) -> io::Result<()> {
    for i in 0..=4096 {
        let control = byte(&mut data)?;
        if control == 0 {
            return require(
                remaining == 0 && data.is_empty(),
                "Invalid LZMA2 header length.",
            );
        }
        if i == 0 {
            require(
                control == 1 || control >= 0xe0,
                "Missing LZMA2 dictionary reset.",
            )?;
        }
        let low = u16::from_be_bytes(take(&mut data)?) as usize + 1;
        let (packed, expanded) = match control {
            1 | 2 => (low, low),
            0x80..=0xff => {
                let packed = u16::from_be_bytes(take(&mut data)?) as usize + 1;
                if control >= 0xc0 {
                    let prop = byte(&mut data)?;
                    require(
                        prop < 225 && prop % 9 + (prop / 9) % 5 <= 4,
                        "Unsupported LZMA2 properties.",
                    )?;
                }
                (packed, low + ((control as usize & 31) << 16))
            }
            _ => return Err(invalid("Unknown LZMA2 control.")),
        };
        require(
            expanded <= remaining && packed <= data.len(),
            "Invalid LZMA2 chunk size.",
        )?;
        remaining -= expanded;
        data = &data[packed..];
    }
    Err(invalid("Too many LZMA2 header chunks."))
}

fn decompress(coder: &[u8], props: &[u8], unpack: u64, packed: &[u8]) -> io::Result<Vec<u8>> {
    require(unpack <= MAX_HEADER as u64, "7z header expands too far.")?;
    let mut out = Vec::new();
    match coder {
        [0x00] => {
            require(
                packed.len() as u64 == unpack,
                "7z copy size does not match.",
            )?;
            out.extend_from_slice(packed);
        }
        [0x04, 0x01, 0x08] => {
            DeflateDecoder::new(packed)
                .take(unpack + 1)
                .read_to_end(&mut out)
                .map_err(|_| invalid("Unsupported 7z header encoding."))?;
        }
        [0x03, 0x01, 0x01] => {
            require(props.len() == 5, "Unsupported 7z LZMA properties.")?;
            let dictionary = u32::from_le_bytes(props[1..5].try_into().unwrap());
            require(
                dictionary as usize <= MAX_HEADER,
                "7z dictionary is too large.",
            )?;
            let mut input = Vec::with_capacity(13);
            input.extend_from_slice(props);
            input.extend_from_slice(&unpack.to_le_bytes());
            let mut stream = input.as_slice().chain(packed);
            let options = lzma_rs::decompress::Options {
                memlimit: Some(MAX_HEADER),
                ..Default::default()
            };
            out.resize(unpack as usize, 0);
            let mut sink = &mut out[..];
            lzma_rs::lzma_decompress_with_options(&mut stream, &mut sink, &options)
                .map_err(|_| invalid("Unsupported 7z header encoding."))?;
            require(sink.is_empty(), "Truncated 7z LZMA header.")?;
        }
        [0x21] => {
            require(matches!(props, [0..=40]), "Invalid 7z LZMA2 properties.")?;
            check_lzma2(packed, unpack as usize)?;
            out.resize(unpack as usize, 0);
            let mut sink = &mut out[..];
            lzma_rs::lzma2_decompress(&mut io::Cursor::new(packed), &mut sink)
                .map_err(|_| invalid("Unsupported 7z header encoding."))?;
            require(sink.is_empty(), "Truncated 7z LZMA2 header.")?;
        }
        _ => return Err(invalid("Unsupported 7z header encoding.")),
    }
    require(
        out.len() as u64 == unpack,
        "7z header expanded to an unexpected size.",
    )?;
    Ok(out)
}

fn strip(data: &[u8]) -> io::Result<(Vec<u8>, usize)> {
    require(data.first() == Some(&0x01), "Unsupported 7z header.")?;
    let mut out = vec![0x01];
    let mut i = 1usize;
    let mut dropped = 0usize;
    while i < data.len() {
        let id = data[i];
        if id == 0x00 {
            out.push(0);
            i += 1;
            require(i == data.len(), "Unexpected 7z trailer.")?;
            return Ok((out, dropped));
        }
        let start = i;
        i += 1;
        match id {
            0x02 => {
                skip_properties(data, &mut i)?;
                out.extend_from_slice(&data[start..i]);
            }
            0x03 | 0x04 => {
                let streams = parse_streams(&data[i..])?;
                let end = i + streams.end;
                out.extend_from_slice(&data[start..end]);
                i = end;
            }
            0x05 => {
                let (files, n) = rewrite_files(data, &mut i)?;
                dropped += n;
                out.extend_from_slice(&files);
            }
            _ => return Err(invalid("Unsupported 7z header.")),
        }
    }
    Err(invalid("Truncated 7z header."))
}

fn rewrite_files(data: &[u8], i: &mut usize) -> io::Result<(Vec<u8>, usize)> {
    let num_at = *i;
    let _ = read_num(data, i)?;
    let mut out = vec![0x05];
    out.extend_from_slice(&data[num_at..*i]);
    let mut dropped = 0usize;
    loop {
        require(*i < data.len(), "Truncated 7z file list.")?;
        let id = data[*i];
        if id == 0x00 {
            out.push(0);
            *i += 1;
            break;
        }
        let prop_at = *i;
        *i += 1;
        let size = read_num(data, i)? as usize;
        require(size <= data.len() - *i, "Truncated 7z file property.")?;
        let end = *i + size;
        if matches!(id, 0x12 | 0x13 | 0x14 | 0x16) {
            dropped += 1;
        } else {
            out.extend_from_slice(&data[prop_at..end]);
        }
        *i = end;
    }
    Ok((out, dropped))
}

fn skip_properties(data: &[u8], i: &mut usize) -> io::Result<()> {
    loop {
        require(*i < data.len(), "Truncated 7z properties.")?;
        let id = data[*i];
        *i += 1;
        if id == 0x00 {
            return Ok(());
        }
        let size = read_num(data, i)? as usize;
        require(size <= data.len() - *i, "Truncated 7z properties.")?;
        *i += size;
    }
}

fn parse_streams(data: &[u8]) -> io::Result<Streams> {
    let mut i = 0usize;
    let mut pack_pos = 0u64;
    let mut pack_size = 0u64;
    let mut packs = 0usize;
    let mut coder = Vec::new();
    let mut props = Vec::new();
    let mut unpack = 0u64;
    let mut one_coder = false;
    let mut outs = Vec::new();
    while i < data.len() {
        let id = data[i];
        i += 1;
        match id {
            0x00 => {
                return Ok(Streams {
                    end: i,
                    pack_pos,
                    pack_size,
                    coder,
                    props,
                    unpack,
                    simple: one_coder && packs == 1,
                });
            }
            0x06 => {
                pack_pos = read_num(data, &mut i)?;
                packs = read_num(data, &mut i)? as usize;
                require(packs <= 1024, "Too many 7z packs.")?;
                loop {
                    require(i < data.len(), "Truncated 7z pack info.")?;
                    let pid = data[i];
                    i += 1;
                    if pid == 0x00 {
                        break;
                    } else if pid == 0x09 {
                        for n in 0..packs {
                            let size = read_num(data, &mut i)?;
                            if n == 0 {
                                pack_size = size;
                            }
                        }
                    } else if pid == 0x0A {
                        skip_digests(data, &mut i, packs)?;
                    } else {
                        return Err(invalid("Unsupported 7z pack info."));
                    }
                }
            }
            0x07 => {
                require(data.get(i) == Some(&0x0B), "Unsupported 7z folders.")?;
                i += 1;
                let folders = read_num(data, &mut i)? as usize;
                require(folders <= 64, "Too many 7z folders.")?;
                require(i < data.len(), "Truncated 7z folders.")?;
                require(data[i] == 0, "External 7z folders are unsupported.")?;
                i += 1;
                outs.clear();
                let mut only = folders == 1;
                for _ in 0..folders {
                    let parsed = parse_folder(data, &mut i)?;
                    outs.push(parsed.0);
                    if let Some(found) = parsed.1 {
                        coder = found.id;
                        props = found.props;
                        unpack = found.unpack;
                    } else {
                        only = false;
                    }
                }
                require(data.get(i) == Some(&0x0C), "7z unpack sizes are missing.")?;
                i += 1;
                let mut first_unpack = None;
                for (folder_i, streams) in outs.iter().enumerate() {
                    for stream in 0..*streams {
                        let size = read_num(data, &mut i)?;
                        if folder_i == 0 && stream == 0 {
                            first_unpack = Some(size);
                        }
                    }
                }
                if only {
                    unpack = first_unpack.unwrap_or(0);
                    one_coder = true;
                }
                if i < data.len() && data[i] == 0x0A {
                    i += 1;
                    skip_digests(data, &mut i, folders)?;
                }
                require(data.get(i) == Some(&0x00), "Truncated 7z folders.")?;
                i += 1;
            }
            0x08 => {
                require(!outs.is_empty(), "7z substreams have no folders.")?;
                let mut nums = vec![1u64; outs.len()];
                require(i < data.len(), "Truncated 7z substreams.")?;
                let mut sid = data[i];
                if sid == 0x0D {
                    i += 1;
                    for n in &mut nums {
                        *n = read_num(data, &mut i)?;
                        require(*n <= 65536, "Too many 7z substreams.")?;
                    }
                    require(i < data.len(), "Truncated 7z substreams.")?;
                    sid = data[i];
                }
                if sid == 0x09 {
                    i += 1;
                    for n in &nums {
                        if *n > 0 {
                            for _ in 0..*n - 1 {
                                let _ = read_num(data, &mut i)?;
                            }
                        }
                    }
                    require(i < data.len(), "Truncated 7z substreams.")?;
                    sid = data[i];
                }
                if sid == 0x0A {
                    i += 1;
                    let count = nums.iter().sum::<u64>() as usize;
                    skip_digests(data, &mut i, count)?;
                    require(i < data.len(), "Truncated 7z substreams.")?;
                    sid = data[i];
                }
                require(sid == 0x00, "Truncated 7z substreams.")?;
                i += 1;
            }
            _ => return Err(invalid("Unsupported 7z streams.")),
        }
    }
    Err(invalid("Truncated 7z streams."))
}

struct Coder {
    id: Vec<u8>,
    props: Vec<u8>,
    unpack: u64,
}

fn parse_folder(data: &[u8], i: &mut usize) -> io::Result<(u64, Option<Coder>)> {
    require(*i < data.len(), "Truncated 7z folder.")?;
    let coders = data[*i] as usize;
    *i += 1;
    require((1..=4).contains(&coders), "Unsupported 7z folder.")?;
    let mut ins = 0u64;
    let mut outs = 0u64;
    let mut first = None;
    for n in 0..coders {
        require(*i < data.len(), "Truncated 7z coder.")?;
        let flags = data[*i];
        *i += 1;
        let id_len = (flags & 0x0F) as usize;
        require(
            (1..=8).contains(&id_len) && *i + id_len <= data.len(),
            "Truncated 7z coder.",
        )?;
        let id = data[*i..*i + id_len].to_vec();
        *i += id_len;
        let (nin, nout) = if flags & 0x10 != 0 {
            (read_num(data, i)?, read_num(data, i)?)
        } else {
            (1, 1)
        };
        let props = if flags & 0x20 != 0 {
            let size = read_num(data, i)? as usize;
            require(
                size <= 256 && size <= data.len() - *i,
                "Truncated 7z coder.",
            )?;
            let prop = data[*i..*i + size].to_vec();
            *i += size;
            prop
        } else {
            Vec::new()
        };
        require(
            (1..=64).contains(&nin) && (1..=64).contains(&nout),
            "Unsupported 7z coder streams.",
        )?;
        ins += nin;
        outs += nout;
        if n == 0 && coders == 1 && nin == 1 && nout == 1 {
            first = Some(Coder {
                id,
                props,
                unpack: 0,
            });
        }
    }
    let binds = outs.saturating_sub(1);
    for _ in 0..binds {
        let _ = read_num(data, i)?;
        let _ = read_num(data, i)?;
    }
    let packed = ins.saturating_sub(binds);
    if packed > 1 {
        for _ in 0..packed {
            let _ = read_num(data, i)?;
        }
    }
    if packed != 1 {
        first = None;
    }
    Ok((outs, first))
}

fn skip_digests(data: &[u8], i: &mut usize, count: usize) -> io::Result<()> {
    require(*i < data.len(), "Truncated 7z checksums.")?;
    let all = data[*i];
    *i += 1;
    let defined = if all == 0 {
        let bytes = count.div_ceil(8);
        require(*i + bytes <= data.len(), "Truncated 7z checksums.")?;
        let n = bits_set(&data[*i..*i + bytes], count);
        *i += bytes;
        n
    } else {
        count
    };
    let nbytes = defined * 4;
    require(*i + nbytes <= data.len(), "Truncated 7z checksums.")?;
    *i += nbytes;
    Ok(())
}

fn bits_set(data: &[u8], count: usize) -> usize {
    (0..count)
        .filter(|bit| data[bit / 8] & (0x80 >> (bit % 8)) != 0)
        .count()
}

fn read_num(data: &[u8], i: &mut usize) -> io::Result<u64> {
    require(*i < data.len(), "Truncated 7z number.")?;
    let first = data[*i];
    *i += 1;
    let mut mask = 0x80u8;
    let mut value = 0u64;
    for shift in 0..8 {
        if first & mask == 0 {
            let high = u64::from(first & mask.wrapping_sub(1));
            return Ok(value | (high << (8 * shift)));
        }
        require(*i < data.len(), "Truncated 7z number.")?;
        value |= u64::from(data[*i]) << (8 * shift);
        *i += 1;
        mask >>= 1;
    }
    Ok(value)
}

fn read_at(r: &mut (impl Read + Seek), at: u64, buf: &mut [u8]) -> io::Result<()> {
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(buf)
}

fn copy_span(r: &mut (impl Read + Seek), w: &mut impl Write, from: u64, to: u64) -> io::Result<()> {
    r.seek(SeekFrom::Start(from))?;
    let mut left = to - from;
    let mut buf = [0u8; 8192];
    while left > 0 {
        let n = (left as usize).min(buf.len());
        r.read_exact(&mut buf[..n])?;
        w.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}
