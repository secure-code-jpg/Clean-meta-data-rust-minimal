// SPDX-License-Identifier: GPL-3.0-only
//! Containers whose metadata is authenticated. Rewriting them would make the file unreadable.
use super::*;

pub(super) fn kdbx(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || bytes[..8] != [0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5] {
        return false;
    }
    matches!(u16::from_le_bytes([bytes[10], bytes[11]]), 3 | 4)
}

pub(super) fn flatpak(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"OSTSGNDT") {
        return true;
    }
    if bytes.len() < 32 {
        return false;
    }
    let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    if !(32..2 * 1024 * 1024).contains(&n) {
        return false;
    }
    let window = &bytes[4..bytes.len().min(4 + n)];
    window.windows(11).any(|w| w == b"xa.metadata")
}

pub(super) fn refuse(message: &'static str) -> io::Result<()> {
    Err(invalid(message))
}
