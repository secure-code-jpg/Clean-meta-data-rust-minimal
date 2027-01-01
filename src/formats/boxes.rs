// SPDX-License-Identifier: GPL-3.0-only
//! Size-preserving edits for media containers. No media decoding or per-edit buffers.
use super::*;

pub(super) struct Header {
    pub pos: u64,
    pub kind: [u8; 4],
    pub payload: u64,
    pub end: u64,
}

impl Header {
    pub fn read(r: &mut (impl Read + Seek), pos: u64, end: u64) -> io::Result<Self> {
        let remaining = end
            .checked_sub(pos)
            .ok_or_else(|| invalid("Invalid box."))?;
        require(remaining >= 8, "Truncated box header.")?;
        r.seek(SeekFrom::Start(pos))?;
        let small = u32::from_be_bytes(take(r)?);
        let kind = take(r)?;
        let (size, header) = match small {
            0 => (remaining, 8),
            1 => {
                require(remaining >= 16, "Truncated extended box header.")?;
                (u64::from_be_bytes(take(r)?), 16)
            }
            _ => (u64::from(small), 8),
        };
        require(size >= header && size <= remaining, "Invalid box size.")?;
        Ok(Self {
            pos,
            kind,
            payload: pos + header,
            end: pos + size,
        })
    }

    pub fn is_xmp(&self, r: &mut (impl Read + Seek)) -> io::Result<bool> {
        if &self.kind != b"uuid" {
            return Ok(false);
        }
        require(self.end - self.payload >= 16, "Truncated UUID box.")?;
        r.seek(SeekFrom::Start(self.payload))?;
        Ok(take::<16>(r)? == 0xbe7acfcb97a942e89c71999491e3afacu128.to_be_bytes())
    }

    pub fn clear(&self, edits: &mut Vec<Edit>, info: &mut Report, label: &str) {
        edits.push(Edit::code(self.pos + 4, *b"free"));
        edits.push(Edit::zero(self.payload, self.end - self.payload));
        info.block(label, (self.end - self.pos) as usize);
    }
}

pub(super) struct Edit {
    at: u64,
    len: u64,
    code: Option<[u8; 4]>,
}

impl Edit {
    pub fn zero(at: u64, len: u64) -> Self {
        Self {
            at,
            len,
            code: None,
        }
    }

    pub fn code(at: u64, code: [u8; 4]) -> Self {
        Self {
            at,
            len: 4,
            code: Some(code),
        }
    }
}

pub(super) fn apply(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    size: u64,
    mut edits: Vec<Edit>,
    preview: bool,
) -> io::Result<()> {
    edits.sort_unstable_by_key(|e| e.at);
    let mut pos = 0;
    for edit in edits {
        require(
            edit.at >= pos && edit.at <= size && edit.len <= size - edit.at,
            "Invalid or overlapping metadata ranges.",
        )?;
        if !preview {
            if edit.at > pos {
                r.seek(SeekFrom::Start(pos))?;
                pump(r, (edit.at - pos) as usize, |bytes| w.write_all(bytes))?;
            }
            if let Some(code) = edit.code {
                w.write_all(&code)?;
            } else {
                io::copy(&mut io::repeat(0).take(edit.len), w)?;
            }
        }
        pos = edit.at + edit.len;
    }
    // The structure and all edit ranges are checked in both modes.
    // Only an actual save needs the untouched media bytes.
    r.seek(SeekFrom::Start(if preview { size } else { pos }))?;
    if !preview {
        pump(r, (size - pos) as usize, |bytes| w.write_all(bytes))?;
    }
    Ok(())
}
