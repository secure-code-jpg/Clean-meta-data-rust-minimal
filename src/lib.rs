// SPDX-License-Identifier: GPL-3.0-only
#![forbid(unsafe_code)]

#[cfg(not(target_os = "linux"))]
compile_error!("plain-clean requires Linux.");

pub mod files;
pub mod formats;
pub mod portal;
pub mod preview;

/// Keep each untrusted field on one line and neutralize directional overrides.
pub fn plain(value: &str) -> String {
    value
        .chars()
        .take(240)
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                ch
            }
        })
        .collect()
}
