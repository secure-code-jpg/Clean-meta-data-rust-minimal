// SPDX-License-Identifier: GPL-3.0-only
#![forbid(unsafe_code)]

#[cfg(not(target_os = "linux"))]
compile_error!("ClearTag requires Linux.");

pub mod portal;
