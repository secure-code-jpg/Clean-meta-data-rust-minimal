// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::formats::{inspect, process};
use std::io::{BufReader, Cursor};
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

fn be_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(payload.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn mp4_sample() -> Vec<u8> {
    let ftyp = be_box(b"ftyp", b"isom\0\0\0\0isom");
    let mut mvhd = vec![0u8; 100];
    mvhd[4..8].copy_from_slice(&0x1122_3344u32.to_be_bytes());
    mvhd[8..12].copy_from_slice(&0x5566_7788u32.to_be_bytes());
    mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
    let udta = be_box(b"udta", b"SecretUDTA");
    let mut xmp = vec![
        0xbe, 0x7a, 0xcf, 0xcb, 0x97, 0xa9, 0x42, 0xe8, 0x9c, 0x71, 0x99, 0x94, 0x91, 0xe3, 0xaf,
        0xac,
    ];
    xmp.extend_from_slice(b"SecretXMP");
    let uuid = be_box(b"uuid", &xmp);
    let moov = be_box(b"moov", &[be_box(b"mvhd", &mvhd), udta, uuid].concat());
    let mdat = be_box(b"mdat", b"FRAME");
    [ftyp, moov, mdat].concat()
}

#[test]
fn mp4_clears_metadata_without_moving_samples() {
    let raw = mp4_sample();
    let frame_at = raw.windows(5).position(|w| w == b"FRAME").unwrap();
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "MP4");
    assert!(report.blocks >= 3);
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert_eq!(clean.windows(5).position(|w| w == b"FRAME"), Some(frame_at));
    assert!(clean.windows(4).any(|w| w == b"free"));
    assert!(clean.windows(4).any(|w| w == b"isom"));
    assert!(!clean.windows(4).any(|w| w == b"\x11\x22\x33\x44"));
}

fn iso_sample() -> Vec<u8> {
    let mut disk = vec![0u8; 18 * 2048];
    let pvd = 16 * 2048;
    disk[pvd] = 1;
    disk[pvd + 1..pvd + 6].copy_from_slice(b"CD001");
    disk[pvd + 6] = 1;
    disk[pvd + 80] = 0x12;
    disk[pvd + 318..pvd + 334].copy_from_slice(b"Secret Publisher");
    disk[pvd + 813..pvd + 829].fill(b'2');
    let svd = pvd + 2048;
    disk[svd] = 2;
    disk[svd + 1..svd + 6].copy_from_slice(b"CD001");
    disk[svd + 6] = 1;
    disk[svd + 88..svd + 91].copy_from_slice(&[0x25, 0x2F, 0x45]);
    disk[svd + 318..svd + 325].copy_from_slice(b"Secret2");
    disk
}

#[test]
fn iso_blanks_identity_and_keeps_structure() {
    let raw = iso_sample();
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "ISO");
    assert!(report.blocks >= 2);
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    let pvd = 16 * 2048;
    assert_eq!(clean[pvd + 80], 0x12);
    assert_eq!(&clean[pvd + 1..pvd + 6], b"CD001");
    assert!(clean[pvd + 318..pvd + 446].iter().all(|b| *b == b' '));
    assert_eq!(&clean[pvd + 813..pvd + 829], &[b'0'; 16]);
    let svd = pvd + 2048;
    assert_eq!(&clean[svd + 88..svd + 91], &[0x25, 0x2F, 0x45]);
}

fn put_u16(buf: &mut [u8], at: usize, value: u16) {
    buf[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(buf: &mut [u8], at: usize, value: u64) {
    buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn ole_entry(entry: &mut [u8], name: &str, kind: u8, start: u32, size: u64) {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    units.push(0);
    for (i, unit) in units.iter().enumerate() {
        put_u16(entry, i * 2, *unit);
    }
    put_u16(entry, 64, (units.len() * 2) as u16);
    entry[66] = kind;
    entry[100..116].fill(0x11);
    put_u32(entry, 116, start);
    put_u64(entry, 120, size);
}

fn ole_header(file: &mut [u8], cutoff: u32, mini_count: u32, mini_start: u32) {
    file[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    put_u16(file, 0x18, 0x003E);
    put_u16(file, 0x1A, 3);
    put_u16(file, 0x1C, 0xFFFE);
    put_u16(file, 0x1E, 9);
    put_u16(file, 0x20, 6);
    put_u32(file, 0x2C, 1);
    put_u32(file, 0x30, 1);
    put_u32(file, 0x38, cutoff);
    put_u32(file, 0x3C, mini_start);
    put_u32(file, 0x40, mini_count);
    put_u32(file, 0x44, 0xFFFF_FFFE);
    for i in 0..109 {
        put_u32(file, 0x4C + i * 4, if i == 0 { 0 } else { 0xFFFF_FFFF });
    }
}

fn fill_fat(file: &mut [u8], at: usize, entries: &[u32]) {
    for i in 0..128 {
        let value = entries.get(i).copied().unwrap_or(0xFFFF_FFFF);
        put_u32(file, at + i * 4, value);
    }
}

fn ole_doc() -> Vec<u8> {
    let mut file = vec![0u8; 512 * 5];
    ole_header(&mut file, 4096, 1, 2);
    fill_fat(
        &mut file,
        512,
        &[0xFFFF_FFFD, 0xFFFF_FFFE, 0xFFFF_FFFE, 0xFFFF_FFFE],
    );
    ole_entry(&mut file[1024..1152], "Root Entry", 5, 3, 192);
    ole_entry(
        &mut file[1152..1280],
        "\u{0005}SummaryInformation",
        2,
        0,
        128,
    );
    ole_entry(&mut file[1280..1408], "WordDocument", 2, 2, 8);
    fill_fat(&mut file, 1536, &[1, 0xFFFF_FFFE, 0xFFFF_FFFE]);
    file[2048 + 60..2048 + 66].copy_from_slice(b"Secret");
    file[2048 + 128..2048 + 136].copy_from_slice(b"BODYDATA");
    file
}

fn ole_xls() -> Vec<u8> {
    let mut file = vec![0u8; 512 * 5];
    ole_header(&mut file, 0, 0, 0xFFFF_FFFE);
    fill_fat(
        &mut file,
        512,
        &[0xFFFF_FFFD, 0xFFFF_FFFE, 0xFFFF_FFFE, 0xFFFF_FFFE],
    );
    ole_entry(&mut file[1024..1152], "Root Entry", 5, 0xFFFF_FFFE, 0);
    ole_entry(
        &mut file[1152..1280],
        "\u{0005}SummaryInformation",
        2,
        2,
        128,
    );
    ole_entry(&mut file[1280..1408], "Workbook", 2, 3, 8);
    file[1536 + 60..1536 + 66].copy_from_slice(b"Secret");
    file[2048..2056].copy_from_slice(b"BODYDATA");
    file
}

#[test]
fn legacy_office_clears_summary_and_keeps_the_document() {
    for (bytes, format) in [(ole_doc(), "DOC"), (ole_xls(), "XLS")] {
        let (report, clean) = stable(&bytes);
        assert_eq!(report.format, format);
        assert!(report.blocks >= 2);
        assert!(!clean.windows(6).any(|w| w == b"Secret"));
        assert!(clean.windows(8).any(|w| w == b"BODYDATA"));
        assert!(report.rows.iter().any(|(key, _)| key == "OLE time"));
    }
}

#[test]
fn checksum_patch_shell_text_and_board_are_stable() {
    let hash = format!("# Author note\n{}  notes.txt\n", "ab".repeat(32));
    let (report, clean) = stable(hash.as_bytes());
    assert_eq!(report.format, "SHA256");
    assert_eq!(report.blocks, 1);
    assert_eq!(
        clean,
        format!("{}  notes.txt\n", "ab".repeat(32)).into_bytes()
    );

    let patch = b"\
From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001
From: Alice <alice@example.com>
Date: Thu, 1 Jan 2026 00:00:00 +0000
Subject: Keep me
Message-ID: <abc@example.com>
X-Secret: hide

The message.
---
 file.txt | 1 +
diff --\x20git a/file.txt b/file.txt
--- a/file.txt\t2020-01-02 03:04:05.000000000 +0000
+++ b/file.txt\t2020-01-02 03:04:06.000000000 +0000
@@ -1 +1 @@
-old
--- not a header
+new
";
    let standard = String::from_utf8_lossy(patch).replace("diff -- git ", "diff --git ");
    let (_, real) = stable(standard.as_bytes());
    assert_eq!(inspect(&mut Cursor::new(real)).unwrap().format, "Patch");
    let (report, clean) = stable(patch);
    assert_eq!(report.format, "Patch");
    let text = String::from_utf8(clean).unwrap();
    assert!(text.contains("Subject: Keep me\n"));
    assert!(text.contains("The message.\n"));
    assert!(text.contains("--- a/file.txt\n"));
    assert!(text.contains("+++ b/file.txt\n"));
    assert!(text.contains("--- not a header\n"));
    assert!(!text.contains("Alice"));
    assert!(!text.contains("2020-01-02"));
    assert!(!text.contains("X-Secret"));

    let script = b"#!/bin/sh\n# Author: Alice\necho hi\n# keep this\n# Copyright 2020\n";
    let (report, clean) = stable(script);
    assert_eq!(report.format, "Shell");
    assert_eq!(clean, b"#!/bin/sh\necho hi\n# keep this\n");

    let note = b"Hello from a note.\n";
    let (report, clean) = stable(note);
    assert_eq!(report.format, "TXT");
    assert_eq!(report.blocks, 0);
    assert_eq!(clean, note);

    let board = br#"{"format":"open-board-0.1","name":"Board","email":"a@b.c","license":{"author_name":"Secret","author_url":"https://example.invalid","author_email":""},"buttons":[{"label":"Hello"}]}"#;
    let (report, clean) = stable(board);
    assert_eq!(report.format, "OBF");
    let text = String::from_utf8(clean).unwrap();
    assert!(text.contains("\"author_name\":\"\""));
    assert!(text.contains("\"author_url\":\"\""));
    assert!(text.contains("\"email\":\"\""));
    assert!(text.contains("\"author_email\":\"\""));
    assert!(text.contains("\"name\":\"Board\""));
    assert!(text.contains("\"label\":\"Hello\""));
    assert!(!text.contains("Secret"));
    assert!(!text.contains("a@b.c"));
}

#[test]
fn sealed_containers_are_refused() {
    let mut kdbx = vec![0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5, 1, 0, 4, 0];
    kdbx.extend_from_slice(b"header");
    let err = filtered(&kdbx).unwrap_err().to_string();
    assert!(err.contains("KeePass"), "{err}");

    let mut bundle = b"OSTSGNDT".to_vec();
    bundle.extend_from_slice(&[0u8; 40]);
    let err = filtered(&bundle).unwrap_err().to_string();
    assert!(err.contains("Flatpak"), "{err}");
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("plain-clean-extra-{}", std::process::id()));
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
fn folder_scan_gates_text_office_and_bundles() {
    let dir = Temp::new();
    let note = b"Hello from a note.\n";
    std::fs::write(dir.0.join("hello.txt"), note).unwrap();
    std::fs::write(dir.0.join("hello.md"), note).unwrap();
    std::fs::write(dir.0.join("notes.doc"), ole_doc()).unwrap();
    std::fs::write(dir.0.join("notes.bin"), ole_doc()).unwrap();
    let mut bundle = b"OSTSGNDT".to_vec();
    bundle.extend_from_slice(&[0u8; 40]);
    std::fs::write(dir.0.join("app.flatpak"), &bundle).unwrap();
    std::fs::write(dir.0.join("app.bin"), &bundle).unwrap();
    std::fs::write(dir.0.join("clip.bin"), mp4_sample()).unwrap();
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let (items, skipped) =
        plain_clean::files::discover(vec![dir.0.clone()], true, &stop, &count).unwrap();
    let mut names: Vec<_> = items.iter().map(|item| item.label()).collect();
    names.sort();
    assert_eq!(
        names,
        vec!["app.flatpak", "clip.bin", "hello.txt", "notes.doc"]
    );
    assert!(skipped >= 3);
}

#[test]
fn preview_skips_media_and_still_finds_metadata_after_it() {
    use std::io::{Read, Seek, SeekFrom};

    struct Counted {
        cursor: Cursor<Vec<u8>>,
        read: usize,
    }
    impl Read for Counted {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            let n = self.cursor.read(bytes)?;
            self.read += n;
            Ok(n)
        }
    }
    impl Seek for Counted {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.cursor.seek(pos)
        }
    }
    let mut file = be_box(b"ftyp", b"M4B \0\0\0\0M4A ");
    file.extend(be_box(b"mdat", &vec![0x5a; 4 * 1024 * 1024]));
    file.extend(be_box(b"moov", &be_box(b"udta", b"Personal")));
    let mut input = BufReader::with_capacity(
        4096,
        Counted {
            cursor: Cursor::new(file),
            read: 0,
        },
    );
    let report = inspect(&mut input).unwrap();
    assert_eq!(report.format, "M4B");
    assert_eq!(report.blocks, 1);
    let count = input.get_ref().read;
    println!("Audiobook preview read {count} bytes for a 4 MiB audio payload");
    assert!(count < 64 * 1024);
    let raw = input.into_inner().cursor.into_inner();
    let (_, clean) = stable(&raw);
    assert_eq!(raw.len(), clean.len());
    assert_eq!(&raw[..raw.len() - 16], &clean[..clean.len() - 16]);
    assert!(clean.ends_with(b"free\0\0\0\0\0\0\0\0"));
}

#[test]
fn invalid_box_boundaries_are_rejected_in_both_modes() {
    let ftyp = be_box(b"ftyp", b"isom\0\0\0\0");
    let mut wide = b"\0\0\0\x01udta".to_vec();
    wide.extend_from_slice(&u64::MAX.to_be_bytes());
    for malformed in [
        wide,
        be_box(b"uuid", b"short"),
        be_box(b"moov", b"\0\0\0\x10meta"),
        be_box(b"moov", b"\0\0\0\x01meta"),
        be_box(b"mvhd", &[1; 12]),
    ] {
        let data = [ftyp.clone(), malformed].concat();
        assert!(inspect(&mut Cursor::new(&data)).is_err());
        assert!(filtered(&data).is_err());
    }
    let mut data = ftyp;
    data.extend_from_slice(b"\0\0\0\x01udta");
    data.extend_from_slice(&22u64.to_be_bytes());
    data.extend_from_slice(b"secret");
    data.extend(be_box(b"mdat", b"kept"));
    let (_, clean) = stable(&data);
    assert_eq!(&clean[16..24], b"\0\0\0\x01free");
    assert_eq!(&clean[24..32], &22u64.to_be_bytes());
    assert_eq!(&clean[32..38], &[0; 6]);
    assert_eq!(&clean[38..], &data[38..]);
}
