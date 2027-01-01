// SPDX-License-Identifier: GPL-3.0-only
//! Streaming container filters. Preview and cleaning share the same rules.
mod aac;
mod archive;
mod asf;
mod audio;
mod bmp;
mod boxes;
mod compress;
mod djvu;
mod docs;
mod ebml;
mod exchange;
mod exr;
mod flac;
mod font;
mod gif;
mod gzip;
mod heif;
mod ico;
mod iso;
mod jpeg;
mod jxl;
mod lossless;
mod markup;
mod media;
mod midi;
mod mp3;
mod mp4;
mod netpbm;
mod office;
mod orientation;
mod policy;
pub use policy::{Category, Policy};
mod ogg;
mod ole;
mod pdf;
mod png;
mod rtf;
mod sealed;
mod sevenz;
mod sqlite;
mod still;
mod stl;
mod tar;
mod tga;
mod tiff;
mod webp;
mod woff;
mod xml_docs;

use crate::plain;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};

const SAMPLE: usize = 64 * 1024;
const MAX_ROWS: usize = 48;
const MAX_BLOCKS: usize = 250_000;

#[derive(Debug)]
pub struct Report {
    pub format: &'static str,
    pub blocks: usize,
    pub rows: Vec<(String, String)>,
    pub truncated: bool,
    preview: bool,
    parsed_exif: bool,
    policy: Policy,
    verifying: bool,
    orientations: Vec<u8>,
    pub excluded: bool,
}

impl Report {
    fn new(format: &'static str, preview: bool, policy: Policy, verifying: bool) -> Self {
        Self {
            format,
            blocks: 0,
            rows: Vec::new(),
            truncated: false,
            preview,
            parsed_exif: false,
            policy,
            verifying,
            orientations: Vec::new(),
            excluded: false,
        }
    }

    fn capturing(&self) -> bool {
        self.preview && !self.verifying && self.rows.len() < MAX_ROWS
    }

    fn row(&mut self, key: &str, value: &str) {
        if !self.preview {
            return;
        }
        if !self.capturing() {
            self.truncated = true;
            return;
        }
        let value = value.trim();
        if value.chars().nth(240).is_some() {
            self.truncated = true;
        }
        self.rows.push((plain(key), plain(value)));
    }

    fn block(&mut self, key: &str, len: usize) {
        self.blocks += 1;
        if self.capturing() {
            self.row(key, &format!("{len} bytes"));
        } else if self.preview {
            self.truncated = true;
        }
    }

    fn text(&mut self, key: &str, buf: &[u8]) {
        if self.capturing() {
            self.row(key, &String::from_utf8_lossy(&buf[..buf.len().min(1024)]));
            self.truncated |= buf.len() > 1024;
        } else if self.preview {
            self.truncated = true;
        }
    }

    fn exif(&mut self, buf: &[u8]) {
        if !self.capturing() {
            return;
        }
        if self.parsed_exif {
            self.truncated = true;
            return;
        }
        self.parsed_exif = true;
        let raw = buf.strip_prefix(b"Exif\0\0").unwrap_or(buf);
        match exif::Reader::new().read_raw(raw.to_vec()) {
            Ok(data) => {
                for field in data.fields() {
                    if !self.capturing() {
                        self.truncated = true;
                        break;
                    }
                    let value = match &field.value {
                        exif::Value::Undefined(bytes, _) | exif::Value::Byte(bytes) => {
                            format!("{} binary bytes", bytes.len())
                        }
                        _ => field.display_value().with_unit(&data).to_string(),
                    };
                    self.row(&field.tag.to_string(), &value);
                }
            }
            Err(_) => self.row(
                "EXIF",
                "Cannot display all fields. The block will be removed.",
            ),
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn require(condition: bool, message: &'static str) -> io::Result<()> {
    if !condition {
        return Err(invalid(message));
    }
    Ok(())
}

fn take<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    r.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn byte(r: &mut impl Read) -> io::Result<u8> {
    Ok(take::<1>(r)?[0])
}

fn pump(
    r: &mut impl BufRead,
    mut len: usize,
    mut write: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    while len != 0 {
        let available = r.fill_buf()?;
        require(!available.is_empty(), "Truncated metadata or payload.")?;
        let n = available.len().min(len);
        write(&available[..n])?;
        r.consume(n);
        len -= n;
    }
    Ok(())
}

fn sample(r: &mut impl BufRead, len: usize, capture: bool) -> io::Result<Vec<u8>> {
    let n = if capture { len.min(SAMPLE) } else { 0 };
    let mut buf = vec![0; n];
    r.read_exact(&mut buf)?;
    pump(r, len - n, |_| Ok(()))?;
    Ok(buf)
}

pub fn sniff(r: &mut (impl Read + Seek)) -> io::Result<Option<&'static str>> {
    let mut bytes = [0; 4096];
    let mut n = 0;
    while n < bytes.len() {
        let len = r.read(&mut bytes[n..])?;
        if len == 0 {
            break;
        }
        n += len;
    }
    if let Some(kind) = detect(&bytes[..n]) {
        if kind == "MBOX" && markup::confirms_patch(r)? {
            return Ok(Some("Patch"));
        }
        if kind == "MP3" && aac::confirm(r)? {
            return Ok(Some("AAC"));
        }
        return Ok(Some(kind));
    }
    if stl::binary(r)? {
        return Ok(Some("STL"));
    }
    if tga::matches(r)? {
        return Ok(Some("TGA"));
    }
    if iso::matches(r)? {
        return Ok(Some("ISO"));
    }
    Ok(None)
}

pub fn detect(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\xff\xd8\xff") {
        Some("JPEG")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("PNG")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("WebP")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("GIF")
    } else if bytes.starts_with(b"\x76\x2f\x31\x01") {
        Some("EXR")
    } else if bytes.starts_with(b"wvpk") {
        Some("WavPack")
    } else if bytes.starts_with(b"MAC ")
        && bytes.len() >= 6
        && (3980..=5000).contains(&u16::from_le_bytes([bytes[4], bytes[5]]))
    {
        Some("APE")
    } else if bytes.starts_with(b"fLaC") {
        Some("FLAC")
    } else if bytes.starts_with(b"\x1f\x8b\x08") && bytes.get(3).is_some_and(|b| b & 0xe0 == 0) {
        Some("GZIP")
    } else if bmp::prefix(bytes) {
        Some("BMP")
    } else if ico::prefix(bytes) {
        Some("ICO")
    } else if bytes.starts_with(b"\0\0\x02\0") && ico::count_ok(bytes) {
        Some("CUR")
    } else if bytes.starts_with(b"MThd") {
        Some("MIDI")
    } else if bytes.starts_with(b".snd") {
        Some("AU")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Some("WAV")
    } else if bytes.starts_with(b"FORM") && bytes.get(8..12) == Some(b"AIFF") {
        Some("AIFF")
    } else if bytes.starts_with(b"FORM") && bytes.get(8..12) == Some(b"AIFC") {
        Some("AIFC")
    } else if aac::prefix(bytes) {
        Some("AAC")
    } else if bytes.first() == Some(&0xff) && bytes.get(1).is_some_and(|b| b & 0xe6 == 0xe4) {
        Some("MP2")
    } else if bytes.starts_with(b"ID3")
        || bytes.first() == Some(&0xff) && bytes.get(1).is_some_and(|b| b & 0xe6 == 0xe2)
    {
        Some("MP3")
    } else if bytes.starts_with(b"OggS") {
        Some("Ogg")
    } else if bytes.starts_with(b"PK\x03\x04") {
        Some("Zip")
    } else if sealed::rar(bytes) {
        Some("RAR")
    } else if bytes.starts_with(b"\xfd7zXZ\0") {
        Some("XZ")
    } else if sevenz::prefix(bytes) {
        Some("7z")
    } else if bytes.len() >= 4 && bytes.starts_with(b"BZh") && matches!(bytes[3], b'1'..=b'9') {
        Some("BZ2")
    } else if bytes.starts_with(b"\x28\xb5\x2f\xfd")
        || bytes.len() >= 4 && bytes[1..4] == *b"\x2a\x4d\x18" && (0x50..0x60).contains(&bytes[0])
    {
        Some("Zstd")
    } else if pdf::prefix(bytes) {
        Some("PDF")
    } else if sqlite::prefix(bytes) {
        Some("SQLite")
    } else if let Some(kind) = tiff::kind(bytes) {
        Some(kind)
    } else if ebml::prefix(bytes) {
        Some("MKV")
    } else if jxl::prefix(bytes) {
        Some("JXL")
    } else if let Some(kind) = woff::prefix(bytes) {
        Some(kind)
    } else if let Some(kind) = font::kind(bytes) {
        Some(kind)
    } else if asf::prefix(bytes) {
        Some("ASF")
    } else if djvu::prefix(bytes) {
        Some("DjVu")
    } else if let Some(kind) = heif::prefix(bytes) {
        Some(kind)
    } else if media::cr3(bytes) {
        Some("CR3")
    } else if let Some(kind) = sealed::phone(bytes) {
        Some(kind)
    } else if mp4::prefix(bytes) {
        Some("MP4")
    } else if ole::prefix(bytes) {
        Some("OLE")
    } else if sealed::kdbx(bytes) {
        Some("KDBX")
    } else if sealed::flatpak(bytes) {
        Some("Flatpak")
    } else if let Some(kind) = still::kind(bytes) {
        Some(kind)
    } else if let Some(kind) = media::kind(bytes) {
        Some(kind)
    } else if stl::text(bytes) {
        Some("STL")
    } else if let Some(kind) = xml_docs::kind(bytes) {
        Some(kind)
    } else if let Some(kind) = docs::kind(bytes) {
        Some(kind)
    } else if bytes.len() >= 3 && bytes[0] == b'P' && bytes[2].is_ascii_whitespace() {
        match bytes[1] {
            b'1' | b'4' => Some("PBM"),
            b'2' | b'5' => Some("PGM"),
            b'3' | b'6' => Some("PPM"),
            b'7' => Some("PAM"),
            _ => None,
        }
    } else if tar::prefix(bytes) {
        Some("TAR")
    } else {
        exchange::kind(bytes).or_else(|| markup::text_kind(bytes))
    }
}

/// Streams from offset zero into a fresh, empty output. The destination is
/// uncommitted until this returns successfully and the caller syncs it.
pub fn process<R: BufRead + Seek, W: Write + Seek>(
    r: &mut R,
    w: &mut W,
    preview: bool,
) -> io::Result<Report> {
    run(r, w, preview, Policy::default(), false)
}

pub fn clean_with(
    r: &mut (impl BufRead + Seek),
    w: &mut (impl Write + Seek),
    policy: Policy,
) -> io::Result<Report> {
    run(r, w, false, policy, false)
}

fn run(
    r: &mut (impl BufRead + Seek),
    w: &mut (impl Write + Seek),
    preview: bool,
    policy: Policy,
    verifying: bool,
) -> io::Result<Report> {
    let format = sniff(r)?.ok_or_else(|| invalid("Unsupported format."))?;
    r.rewind()?;
    let mut info = Report::new(format, preview, policy, verifying);
    if !policy.includes(format) {
        info.excluded = true;
        return Ok(info);
    }
    match format {
        "JPEG" => jpeg::filter(r, w, &mut info)?,
        "PNG" => png::filter(r, w, &mut info)?,
        "WebP" => webp::filter(r, w, &mut info)?,
        "GIF" => gif::filter(r, w, &mut info)?,
        "FLAC" => flac::filter(r, w, &mut info)?,
        "PBM" | "PGM" | "PPM" | "PAM" => netpbm::filter(r, w, &mut info)?,
        "AU" => audio::au(r, w, &mut info)?,
        "WAV" | "AIFF" | "AIFC" => audio::chunks(r, w, &mut info)?,
        "EXR" => exr::filter(r, w, &mut info)?,
        "Flat ODF" | "draw.io" | "TCX" | "XSPF" => xml_docs::filter(r, w, &mut info)?,
        "OBJ" | "MTL" | "CUE" => exchange::filter(r, w, &mut info)?,
        "WavPack" | "APE" => lossless::filter(r, w, &mut info)?,
        "MP2" | "MP3" => mp3::filter(r, w, &mut info)?,
        "Ogg" => ogg::filter(r, w, &mut info)?,
        "Zip" => archive::filter(r, w, &mut info)?,
        "GZIP" => gzip::filter(r, w, &mut info)?,
        "BZ2" => compress::bzip2(r, w, &mut info)?,
        "XZ" => compress::xz(r, w, &mut info)?,
        "Zstd" => compress::zstd(r, w, &mut info)?,
        "BMP" => bmp::filter(r, w, &mut info)?,
        "ICO" | "CUR" => ico::filter(r, w, &mut info)?,
        "MIDI" => midi::filter(r, w, &mut info)?,
        "TAR" => tar::filter(r, w, &mut info)?,
        "TGA" => tga::filter(r, w, &mut info)?,
        "SVG" => markup::svg(r, w, &mut info)?,
        "HTML" => markup::html(r, w, &mut info)?,
        "RTF" => rtf::filter(r, w, &mut info)?,
        "EML" => markup::eml(r, w, &mut info)?,
        "MBOX" => markup::mbox(r, w, &mut info)?,
        "ICS" => markup::calendar(r, w, &mut info)?,
        "vCard" => markup::vcard(r, w, &mut info)?,
        "RSS" | "Atom" => markup::feed(r, w, &mut info)?,
        "Debian" => markup::debian(r, w, &mut info)?,
        "MP4" => mp4::filter(r, w, &mut info)?,
        "PDF" => pdf::filter(r, w, &mut info)?,
        "SQLite" => {
            sealed::refuse("SQLite databases are refused to preserve application compatibility.")?
        }
        "TIFF" | "CR2" | "NEF" | "ARW" | "ORF" | "RW2" | "PEF" | "SRW" => {
            tiff::filter(r, w, &mut info)?
        }
        "JXL" => jxl::filter(r, w, &mut info)?,
        "WOFF" | "WOFF2" => woff::filter(r, w, &mut info)?,
        "HEIC" | "AVIF" => heif::filter(r, w, &mut info)?,
        "MKV" => ebml::filter(r, w, &mut info)?,
        "AAC" => aac::filter(r, w, &mut info)?,
        "ISO" => iso::filter(r, w, &mut info)?,
        "OLE" => ole::filter(r, w, &mut info)?,
        "SHA256" => markup::sha256(r, w, &mut info)?,
        "Patch" => markup::patch(r, w, &mut info)?,
        "Shell" => markup::shell(r, w, &mut info)?,
        "TXT" => markup::txt(r, w, &mut info)?,
        "OBF" => markup::obf(r, w, &mut info)?,
        "PSD" | "PSB" | "XCF" | "HDR" | "PFM" | "XPM" | "XBM" | "JP2" | "FITS" | "ILBM"
        | "8SVX" | "RAF" => still::filter(r, w, &mut info)?,
        "CR3" | "AVI" | "CAF" | "DSF" | "DFF" | "MOD" | "XM" | "S3M" | "IT" | "SWF" => {
            media::filter(r, w, &mut info)?
        }
        "PS" | "ASS" | "VTT" | "LRC" | "OPML" | "GPX" | "FB2" | "ABW" | "DAE" | "PLY" | "GLTF"
        | "GLB" | "MOBI" | "Torrent" | "AR" | "CPIO" | "KML" | "SRT" => {
            docs::filter(r, w, &mut info)?
        }
        "TTF" | "OTF" => font::filter(r, w, &mut info)?,
        "ASF" => asf::filter(r, w, &mut info)?,
        "7z" => sevenz::filter(r, w, &mut info)?,
        "STL" => stl::filter(r, w, &mut info)?,
        "DjVu" => djvu::filter(r, w, &mut info)?,
        "KDBX" => {
            sealed::refuse("KeePass databases authenticate their header and cannot be rewritten.")?
        }
        "Flatpak" => {
            sealed::refuse("Flatpak bundles are content-addressed and cannot be rewritten.")?
        }
        "RAR" => sealed::refuse("RAR archives checksum their headers and cannot be rewritten.")?,
        "3GP" => {
            sealed::refuse("3GP files are refused. Export an MP4 copy if you need one cleaned.")?
        }
        "M4V" => {
            sealed::refuse("M4V files are refused. Export an MP4 copy if you need one cleaned.")?
        }
        _ => unreachable!(),
    }
    require(
        r.fill_buf()?.is_empty(),
        "Unexpected trailing content. Multi-image files are unsupported.",
    )?;
    Ok(info)
}

/// Discard the filtered stream, including any WebP size fixups, during preview.
/// No output buffer or temporary file is needed.
pub fn inspect(r: &mut (impl BufRead + Seek)) -> io::Result<Report> {
    inspect_with(r, Policy::default())
}

pub fn inspect_with(r: &mut (impl BufRead + Seek), policy: Policy) -> io::Result<Report> {
    scan(r, policy, false)
}

/// Reparse the actual bytes on the output descriptor before committing them.
/// This checks the cleaner's rules, not pixel or document equivalence.
pub fn verify(r: &mut (impl BufRead + Seek), expected: &Report) -> io::Result<()> {
    let found = scan(r, expected.policy, true)?;
    let family = |format: &'static str| match format {
        // Camera make tags used to detect these TIFF variants may have been erased.
        "NEF" | "ARW" | "PEF" | "SRW" => "TIFF",
        _ => format,
    };
    require(
        !found.excluded && family(expected.format) == family(found.format),
        "Verification failed. The output format changed.",
    )?;
    require(
        found.orientations == expected.orientations,
        "Verification failed. The retained orientation changed.",
    )?;
    require(
        found.blocks == 0,
        "Verification failed. Selected metadata remains.",
    )
}

fn scan(r: &mut (impl BufRead + Seek), policy: Policy, verifying: bool) -> io::Result<Report> {
    struct Discard;
    impl Write for Discard {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Discard {
        fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
            Ok(0)
        }
    }
    run(r, &mut Discard, true, policy, verifying)
}

/// A small read-ahead window. Filters that scan text must work when the
/// caller only fills a few bytes at a time.
struct Ahead<R> {
    inner: R,
    buf: Vec<u8>,
    pos: usize,
}

impl<R: BufRead> Ahead<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Vec::new(),
            pos: 0,
        }
    }

    fn available(&self) -> usize {
        self.buf.len() - self.pos
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    fn pull(&mut self, want: usize) -> io::Result<usize> {
        while self.available() < want {
            let chunk = self.inner.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            let n = chunk.len().min(SAMPLE);
            self.buf.extend_from_slice(&chunk[..n]);
            self.inner.consume(n);
        }
        Ok(self.available())
    }

    fn advance(&mut self, n: usize) {
        self.pos += n;
        if self.pos >= SAMPLE && self.pos * 2 >= self.buf.len() {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
    }

    fn copy(&mut self, n: usize, w: &mut impl Write) -> io::Result<()> {
        w.write_all(&self.bytes()[..n])?;
        self.advance(n);
        Ok(())
    }

    fn copy_rest(&mut self, w: &mut impl Write) -> io::Result<()> {
        loop {
            if self.available() == 0 && self.pull(1)? == 0 {
                return Ok(());
            }
            let n = self.available().min(SAMPLE);
            self.copy(n, w)?;
        }
    }
}
