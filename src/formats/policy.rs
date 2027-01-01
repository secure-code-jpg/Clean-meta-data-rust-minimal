// SPDX-License-Identifier: GPL-3.0-only
//! A session-only selection shared by the preview, writer and verification pass.
use super::*;

#[derive(Clone, Copy, Debug)]
pub enum Category {
    Exif,
    Xmp,
    Color,
    Text,
    ImageExtras,
    PdfInfo,
    OfficeCore,
    OfficeApp,
    OfficeCustom,
    Other,
    KeepOrientation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy(u16);

const MASK: u16 = (1 << (Category::KeepOrientation as u16 + 1)) - 1;

impl Default for Policy {
    fn default() -> Self {
        Self(MASK)
    }
}

impl Policy {
    pub fn enabled(self, group: Category) -> bool {
        self.0 & (1 << group as u16) != 0
    }

    pub fn set(&mut self, group: Category, enabled: bool) {
        let bit = 1 << group as u16;
        if enabled {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }

    pub(crate) fn bits(self) -> u16 {
        self.0
    }

    pub(crate) fn from_bits(bits: u16) -> io::Result<Self> {
        require(bits & !MASK == 0, "Invalid cleanup options.")?;
        Ok(Self(bits))
    }

    pub(super) fn includes(self, format: &str) -> bool {
        use Category::*;
        let any = |groups: &[Category]| groups.iter().any(|&g| self.enabled(g));
        match format {
            "JPEG" | "PNG" | "ICO" | "CUR" => any(&[Exif, Xmp, Color, Text, ImageExtras]),
            "WebP" => any(&[Exif, Xmp, Color, ImageExtras]),
            "TIFF" | "CR2" | "NEF" | "ARW" | "ORF" | "RW2" | "PEF" | "SRW" => any(&[Exif, Xmp]),
            "Flat ODF" => self.enabled(OfficeCore),
            "PDF" => any(&[PdfInfo, Xmp]),
            // ZIP packages are classified after reading the central directory.
            "Zip" | "KDBX" | "Flatpak" | "RAR" | "3GP" | "M4V" | "SQLite" => true,
            _ => self.enabled(Other),
        }
    }
}
