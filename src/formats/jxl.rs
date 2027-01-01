// SPDX-License-Identifier: GPL-3.0-only
//! JPEG XL boxes. The codestream stays at the same offsets.
use super::*;

const MAX_FILE: u64 = 1024 * 1024 * 1024;
const CONTAINER: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
];

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(&CONTAINER) || bytes.starts_with(&[0xFF, 0x0A])
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require((2..=MAX_FILE).contains(&size), "Unsupported JPEG XL size.")?;
    r.rewind()?;
    let mut edits = Vec::new();
    if take::<2>(r)? != [0xff, 0x0a] {
        let mut pos = CONTAINER.len() as u64;
        let mut count = 0;
        while pos < size {
            count += 1;
            require(count <= 100_000, "Too many JPEG XL boxes.")?;
            let head = boxes::Header::read(r, pos, size)?;
            let kind = if &head.kind == b"brob" {
                require(head.end - head.payload >= 4, "Truncated brob box.")?;
                take::<4>(r)?
            } else {
                head.kind
            };
            if matches!(&kind, b"Exif" | b"xml " | b"jumb") {
                head.clear(&mut edits, info, "JPEG XL metadata");
            }
            pos = head.end;
        }
    }
    boxes::apply(r, w, size, edits, info.preview)
}
