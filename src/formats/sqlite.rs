// SPDX-License-Identifier: GPL-3.0-only
//! Recognize SQLite without modifying functional application header fields.

pub(super) fn prefix(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SQLite format 3\0")
}
