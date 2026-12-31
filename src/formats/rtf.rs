// SPDX-License-Identifier: GPL-3.0-only
//! Rich Text documents. Only property groups are removed; the body is copied.
use super::*;

fn strip_word(src: &mut Ahead<impl BufRead>) -> io::Result<bool> {
    let n = src.pull(48)?;
    let bytes = src.bytes();
    if n < 2 || bytes[0] != b'{' {
        return Ok(false);
    }
    let mut i = 1;
    if bytes.get(i) == Some(&b'\\') && bytes.get(i + 1) == Some(&b'*') {
        i += 2;
    }
    if bytes.get(i) != Some(&b'\\') {
        return Ok(false);
    }
    i += 1;
    let start = i;
    while bytes.get(i).is_some_and(|b| b.is_ascii_alphabetic()) {
        i += 1;
    }
    Ok(matches!(
        &bytes[start..i],
        b"info"
            | b"userprops"
            | b"generator"
            | b"docvar"
            | b"revtbl"
            | b"rsidtbl"
            | b"template"
            | b"password"
    ))
}

pub(super) fn filter(
    r: &mut impl BufRead,
    w: &mut impl Write,
    info: &mut Report,
) -> io::Result<()> {
    let mut src = Ahead::new(r);
    if src.pull(3)? >= 3 && src.bytes().starts_with(b"\xef\xbb\xbf") {
        src.copy(3, w)?;
    }
    require(
        src.pull(5)? >= 5 && src.bytes().starts_with(b"{\\rtf"),
        "Not an RTF document.",
    )?;
    let mut depth = 0i32;
    let mut skipping = 0i32;
    let mut skipped = 0usize;
    let mut sample = Vec::new();
    loop {
        if src.pull(1)? == 0 {
            break;
        }
        let b = src.bytes()[0];
        if skipping > 0 {
            if sample.len() < 512 {
                sample.push(b);
            }
            skipped += 1;
            src.advance(1);
            if b == b'\\' {
                require(src.pull(1)? >= 1, "Truncated RTF escape.")?;
                if sample.len() < 512 {
                    sample.push(src.bytes()[0]);
                }
                skipped += 1;
                src.advance(1);
                continue;
            }
            if b == b'{' {
                skipping += 1;
            } else if b == b'}' {
                skipping -= 1;
                if skipping == 0 {
                    info.block("RTF properties", skipped);
                    info.text("Properties", &sample);
                    skipped = 0;
                    sample.clear();
                }
            }
            continue;
        }
        if b == b'{' && strip_word(&mut src)? {
            skipping = 1;
            skipped = 1;
            sample.push(b);
            src.advance(1);
            continue;
        }
        src.advance(1);
        w.write_all(&[b])?;
        if b == b'\\' {
            require(src.pull(1)? >= 1, "Truncated RTF escape.")?;
            let next = src.bytes()[0];
            src.advance(1);
            w.write_all(&[next])?;
            continue;
        }
        if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            require(depth >= 0, "Unbalanced RTF braces.")?;
        }
    }
    require(depth == 0 && skipping == 0, "Unbalanced RTF braces.")?;
    Ok(())
}
