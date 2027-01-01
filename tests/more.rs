// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::formats::{inspect, process};
use std::io::{BufReader, Cursor, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize};

fn filtered(bytes: &[u8]) -> std::io::Result<(plain_clean::formats::Report, Vec<u8>)> {
    let mut input = BufReader::with_capacity(7, Cursor::new(bytes));
    let mut out = Cursor::new(Vec::new());
    let report = process(&mut input, &mut out, false)?;
    Ok((report, out.into_inner()))
}

fn stable(bytes: &[u8]) -> (plain_clean::formats::Report, Vec<u8>) {
    let preview = inspect(&mut Cursor::new(bytes)).unwrap();
    let (report, first) = filtered(bytes).unwrap();
    plain_clean::formats::verify(&mut Cursor::new(&first), &report).unwrap();
    assert_eq!(preview.blocks, report.blocks);
    assert_eq!(preview.format, report.format);
    let (second, again) = filtered(&first).unwrap();
    assert_eq!(
        second.blocks, 0,
        "second pass still found {}",
        second.format
    );
    assert_eq!(again, first);
    (preview, first)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

fn when() -> zip::DateTime {
    zip::DateTime::from_date_and_time(2020, 1, 2, 3, 4, 6).unwrap()
}

fn dirty_zip() -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.set_comment("secret").unwrap();
    let mut opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(when())
        .into_full_options();
    opts.add_extra_field(0x5455, [1, 2, 3, 4], false).unwrap();
    zip.start_file("a.txt", opts.with_file_comment("note"))
        .unwrap();
    zip.write_all(b"hello").unwrap();
    zip.start_file(
        "b.txt",
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(when()),
    )
    .unwrap();
    zip.write_all(b"deflated-payload").unwrap();
    zip.finish().unwrap().into_inner()
}

fn clean_zip() -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "a.txt",
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default()),
    )
    .unwrap();
    zip.write_all(b"hello").unwrap();
    zip.finish().unwrap().into_inner()
}

fn text_in(bytes: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut file = archive.by_name(name).unwrap();
    assert_eq!(
        file.last_modified().unwrap_or_default(),
        zip::DateTime::default()
    );
    assert!(file.comment().is_empty());
    assert!(file.extra_data().is_none());
    let mut body = String::new();
    file.read_to_string(&mut body).unwrap();
    body
}

#[test]
fn zip_strips_time_comment_and_extra_without_changing_payloads() {
    let (report, clean) = stable(&dirty_zip());
    assert_eq!(report.format, "ZIP");
    assert!(report.blocks >= 3);
    assert!(report
        .rows
        .iter()
        .any(|(_, v)| v.contains("secret") || v.contains("note")));
    let archive = zip::ZipArchive::new(Cursor::new(clean)).unwrap();
    assert!(archive.comment().is_empty());
    drop(archive);
    let clean = stable(&dirty_zip()).1;
    assert_eq!(text_in(&clean, "a.txt"), "hello");
    assert_eq!(text_in(&clean, "b.txt"), "deflated-payload");
}

#[test]
fn clean_zip_is_copied_unchanged() {
    let original = clean_zip();
    let (report, out) = filtered(&original).unwrap();
    assert_eq!(report.blocks, 0);
    assert_eq!(out, original);
}

#[test]
fn unsafe_zip_names_are_rejected() {
    let data = b"A";
    let name = b"../x";
    let crc = crc32(data);
    let mut local = Vec::new();
    local.extend_from_slice(b"PK\x03\x04");
    local.extend_from_slice(&20u16.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(&0x0021u16.to_le_bytes());
    local.extend_from_slice(&crc.to_le_bytes());
    local.extend_from_slice(&(data.len() as u32).to_le_bytes());
    local.extend_from_slice(&(data.len() as u32).to_le_bytes());
    local.extend_from_slice(&(name.len() as u16).to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    local.extend_from_slice(name);
    local.extend_from_slice(data);
    let mut cd = Vec::new();
    cd.extend_from_slice(b"PK\x01\x02");
    cd.extend_from_slice(&20u16.to_le_bytes());
    cd.extend_from_slice(&20u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0x0021u16.to_le_bytes());
    cd.extend_from_slice(&crc.to_le_bytes());
    cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
    cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
    cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes());
    cd.extend_from_slice(&0u32.to_le_bytes());
    cd.extend_from_slice(&0u32.to_le_bytes());
    cd.extend_from_slice(name);
    let cd_off = local.len() as u32;
    let cd_len = cd.len() as u32;
    local.extend_from_slice(&cd);
    local.extend_from_slice(b"PK\x05\x06");
    local.extend_from_slice(&0u32.to_le_bytes());
    local.extend_from_slice(&1u16.to_le_bytes());
    local.extend_from_slice(&1u16.to_le_bytes());
    local.extend_from_slice(&cd_len.to_le_bytes());
    local.extend_from_slice(&cd_off.to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes());
    assert!(filtered(&local).is_err());
}

fn package(files: &[(&str, &[u8], bool)], label_check: &str) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, stored) in files {
        let method = if *stored {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        zip.start_file(
            name,
            SimpleFileOptions::default()
                .compression_method(method)
                .last_modified_time(when()),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let (report, clean) = stable(&bytes);
    assert_eq!(report.format, label_check);
    clean
}

#[test]
fn epub_strips_opf_identity_and_keeps_the_text() {
    let opf = br#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book-id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book-id">urn:example:book</dc:identifier><dc:language>en</dc:language><dc:title>Kept</dc:title><dc:creator>Secret</dc:creator><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta><meta property="generator">Tool</meta></metadata><manifest><item id="nav" href="chap.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest><spine><itemref idref="nav"/></spine></package>"#;
    let clean = package(
        &[
            ("mimetype", b"application/epub+zip" as &[u8], true),
            ("OEBPS/content.opf", opf, false),
            ("OEBPS/chap.xhtml", b"<p>kept</p>", true),
        ],
        "EPUB",
    );
    let opf = text_in(&clean, "OEBPS/content.opf");
    assert!(!opf.contains("Secret") && !opf.contains("Tool"));
    assert!(opf.contains("Kept"));
    assert!(opf.contains(r#"<meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>"#));
    assert!(opf.contains(r#"<dc:identifier id="book-id">urn:example:book</dc:identifier>"#));
    assert!(opf.contains("<dc:language>en</dc:language>"));
    assert_eq!(text_in(&clean, "OEBPS/chap.xhtml"), "<p>kept</p>");
    assert_eq!(text_in(&clean, "mimetype"), "application/epub+zip");
}

#[test]
fn jar_and_cbz_only_reset_container_metadata() {
    let manifest = b"Manifest-Version: 1.0\r\nName: A.class\r\n";
    let clean = package(
        &[
            ("META-INF/MANIFEST.MF", manifest as &[u8], true),
            ("A.class", b"\xca\xfe", false),
        ],
        "JAR",
    );
    assert_eq!(text_in(&clean, "META-INF/MANIFEST.MF").as_bytes(), manifest);
    let info = b"<ComicInfo><Writer>Secret</Writer></ComicInfo>";
    let clean = package(
        &[
            ("ComicInfo.xml", info, true),
            ("page.jpg", b"\xff\xd8\xff", false),
        ],
        "CBZ",
    );
    assert!(text_in(&clean, "ComicInfo.xml").contains("Secret"));
}

#[test]
fn apk_manifest_refuses_rewrite_before_other_package_classification() {
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    // Synthetic APK-shaped archives, not cryptographically signed APKs.
    // An Office marker must not bypass the refusal.
    for mixed in [false, true] {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.set_comment("private").unwrap();
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(when());
        if mixed {
            zip.start_file("[Content_Types].xml", options).unwrap();
            zip.write_all(b"<Types/>").unwrap();
        }
        zip.start_file("AndroidManifest.xml", options).unwrap();
        zip.write_all(b"<manifest/>").unwrap();
        let bytes = zip.finish().unwrap().into_inner();

        let err = inspect(&mut Cursor::new(&bytes)).unwrap_err();
        assert!(err.to_string().contains("Android APKs are refused"));
        let mut input = BufReader::with_capacity(7, Cursor::new(&bytes));
        let mut out = Cursor::new(Vec::new());
        let err = process(&mut input, &mut out, false).unwrap_err();
        assert!(err.to_string().contains("Android APKs are refused"));
        assert!(out.into_inner().is_empty());
    }
}

#[test]
fn text_containers_drop_identity_fields_only() {
    let ics = b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Secret//EN\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Meet\r\nX-FOO:bar\r\n more\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let (report, clean) = stable(ics);
    assert_eq!(report.format, "ICS");
    assert!(!clean.windows(6).any(|w| w == b"Secret" || w == b"X-FOO"));
    assert!(clean.windows(4).any(|w| w == b"Meet"));
    let card = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada\r\nTEL:1\r\nPRODID:Tool\r\nEND:VCARD\r\n";
    let (report, clean) = stable(card);
    assert_eq!(report.format, "vCard");
    assert!(!clean.windows(4).any(|w| w == b"Tool"));
    assert!(clean.windows(3).any(|w| w == b"Ada"));
    let mbox = b"From a@b Mon Jan 1\nReceived: spy\nFrom: a@b\nSubject: Hi\n\nBody\nFrom c@d Mon Jan 1\nFrom: c@d\nMessage-ID: <z>\n\nSecond\n";
    let (report, clean) = stable(mbox);
    assert_eq!(report.format, "MBOX");
    let text = String::from_utf8(clean).unwrap();
    assert!(!text.contains("spy") && !text.contains("Message-ID"));
    assert!(text.contains("From a@b") && text.contains("Subject: Hi") && text.contains("Second"));
    let rss = br#"<?xml version="1.0"?><rss version="2.0"><channel><title>T</title><generator>Secret</generator><lastBuildDate>yesterday</lastBuildDate><item><title>A</title></item></channel></rss>"#;
    let (report, clean) = stable(rss);
    assert_eq!(report.format, "RSS");
    assert!(!clean.windows(6).any(|w| w == b"Secret" || w == b"yester"));
    assert!(clean.windows(5).any(|w| w == b"<item"));
    let atom = br#"<?xml version="1.0"?><feed><generator uri="u">Secret</generator><title>T</title></feed>"#;
    let (report, clean) = stable(atom);
    assert_eq!(report.format, "Atom");
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(clean.windows(7).any(|w| w == b"<title>"));
    let dsc = b"Format: 3.0 (quilt)\nSource: demo\nVersion: 1.0\nMaintainer: Secret <s@example>\nChecksums-Sha256:\n abc 1 file\n";
    let (report, clean) = stable(dsc);
    assert_eq!(report.format, "Debian");
    let text = String::from_utf8(clean).unwrap();
    assert!(!text.contains("Secret"));
    assert!(text.contains("Checksums-Sha256:") && text.contains("abc 1 file"));
    assert!(filtered(
        b"-----BEGIN PGP SIGNED MESSAGE-----\nFormat: 3.0 (quilt)\nSource: demo\nVersion: 1\n"
    )
    .is_err());
}

#[test]
fn animated_webp_keeps_frames_and_drops_exif() {
    let mut flags = [0u8; 10];
    flags[0] = 0x0a;
    let anim = [0u8; 6];
    let mut frame = vec![0u8; 16];
    frame.extend_from_slice(b"frame");
    let tagged = riff(&[
        (b"VP8X", &flags),
        (b"ANIM", &anim),
        (b"ANMF", frame.as_slice()),
        (b"EXIF", b"abc"),
    ]);
    flags[0] = 0x02;
    let expected = riff(&[
        (b"VP8X", &flags),
        (b"ANIM", &anim),
        (b"ANMF", frame.as_slice()),
    ]);
    let (report, clean) = stable(&tagged);
    assert_eq!(clean, expected);
    assert!(report.blocks >= 1);
    flags[0] = 0x02;
    let broken = riff(&[(b"VP8X", &flags), (b"VP8 ", b"still")]);
    assert!(filtered(&broken).is_err());
}

fn riff(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    for (id, data) in chunks {
        body.extend_from_slice(&id[..]);
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(body.len() as u32).to_le_bytes());
    file.extend(body);
    file
}

#[test]
fn compressed_streams_keep_payload_bytes() {
    let bz2 =
        hex("425a68393141592653591931653d00000081000244a000219a68334d07338bb9229c28480c98b29e80");
    let (report, out) = filtered(&bz2).unwrap();
    assert_eq!(report.format, "BZ2");
    assert_eq!(report.blocks, 0);
    assert_eq!(out, bz2);
    assert_eq!(filtered(&out).unwrap().1, bz2);
    let xz = hex("fd377a585a000004e6d6b4460200210116000000742fe5a301000468656c6c6f00000000b137b9dbe5da1e9b00011d05b82d80af1fb6f37d010000000004595a");
    let (report, out) = filtered(&xz).unwrap();
    assert_eq!(report.format, "XZ");
    assert_eq!(report.blocks, 0);
    assert_eq!(out, xz);
    let mut bad = xz.clone();
    bad[8] ^= 1;
    assert!(filtered(&bad).is_err());
    let frame = zstd_frame(b"hi", true);
    let (report, out) = filtered(&frame).unwrap();
    assert_eq!(report.blocks, 0);
    assert_eq!(out, frame);
    let mut skip = vec![0x50, 0x2a, 0x4d, 0x18, 4, 0, 0, 0];
    skip.extend_from_slice(b"meta");
    let plain = zstd_frame(b"hi", false);
    skip.extend_from_slice(&plain);
    let (report, out) = stable(&skip);
    assert_eq!(report.format, "Zstd");
    assert_eq!(out, plain);
    assert!(report.rows.iter().any(|(_, v)| v.contains("meta")));
}

fn zstd_frame(payload: &[u8], single: bool) -> Vec<u8> {
    let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd];
    if single {
        frame.push(0x20);
        frame.push(payload.len() as u8);
    } else {
        frame.push(0);
        frame.push(0);
    }
    let packed = 1u32 | ((payload.len() as u32) << 3);
    frame.extend_from_slice(&packed.to_le_bytes()[..3]);
    frame.extend_from_slice(payload);
    frame
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("plain-clean-more-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn folder_scan_accepts_named_archives_and_other_signatures() {
    let dir = Temp::new();
    let zip = clean_zip();
    std::fs::write(dir.0.join("note.zip"), &zip).unwrap();
    std::fs::write(dir.0.join("note.bin"), &zip).unwrap();
    std::fs::write(dir.0.join("book.epub"), &zip).unwrap();
    std::fs::write(dir.0.join("data.bin"), b"\x1f\x8b\x08\x00rest").unwrap();
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let (items, skipped) =
        plain_clean::files::discover(vec![dir.0.clone()], true, &stop, &count).unwrap();
    let mut names: Vec<_> = items.iter().map(|item| item.label()).collect();
    names.sort();
    assert_eq!(names, vec!["book.epub", "data.bin", "note.zip"]);
    assert!(skipped >= 1);
}

#[test]
fn epub_property_budget_applies_across_entries() {
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", opts).unwrap();
    zip.write_all(b"application/epub+zip").unwrap();
    let chunk = vec![b' '; 1024 * 1024];
    for n in 0..9 {
        zip.start_file(format!("part{n}.opf"), opts).unwrap();
        zip.write_all(&chunk).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    assert!(inspect(&mut Cursor::new(&bytes)).is_err());
    assert!(filtered(&bytes).is_err());
}
