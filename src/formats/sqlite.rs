// SPDX-License-Identifier: GPL-3.0-only
//! SQLite header fields. Pages, schema and row data are copied unchanged.
use super::*;

const MAX_FILE: u64 = 8 * 1024 * 1024 * 1024;

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SQLite format 3\0")
}

pub(super) fn filter(
    r: &mut (impl BufRead + Seek),
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let size = r.seek(SeekFrom::End(0))?;
    require(
        (100..=MAX_FILE).contains(&size),
        "Unsupported database size.",
    )?;
    r.rewind()?;
    let mut head = [0u8; 100];
    r.read_exact(&mut head)?;
    require(prefix(&head), "Unsupported database.")?;
    info.format = "SQLite";
    for (at, label) in [(60, "SQLite user version"), (68, "SQLite application id")] {
        if head[at..at + 4].iter().any(|b| *b != 0) {
            info.block(label, 4);
            head[at..at + 4].fill(0);
        }
    }
    w.write_all(&head)?;
    io::copy(r, w)?;
    Ok(())
}
