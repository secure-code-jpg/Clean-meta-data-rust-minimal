// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::{
    files::{self, Item, Target},
    formats::{process, Report},
};
use std::{
    fs,
    io::{BufReader, Cursor},
    os::unix::fs::{symlink, DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

fn hex(s: &str) -> Vec<u8> {
    s.lines()
        .flat_map(|line| {
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
        })
        .collect()
}
macro_rules! fixture {
    ($name:literal) => {
        hex(include_str!(concat!("fixtures/", $name, ".hex")))
    };
}

fn filtered(bytes: &[u8]) -> std::io::Result<(Report, Vec<u8>)> {
    // Seven-byte reads force marker, length, CRC and text boundaries across buffers.
    let mut input = BufReader::with_capacity(7, Cursor::new(bytes));
    let mut out = Cursor::new(Vec::new());
    let report = process(&mut input, &mut out, false)?;
    Ok((report, out.into_inner()))
}

fn verify(bytes: &[u8], expected: &[u8]) -> Report {
    let mut peek = Cursor::new(bytes);
    let preview = plain_clean::formats::inspect(&mut peek).unwrap();
    let (report, first) = filtered(bytes).unwrap();
    plain_clean::formats::verify(&mut Cursor::new(&first), &report).unwrap();
    assert_eq!(first, expected, "media payload changed");
    assert_eq!(preview.blocks, report.blocks);
    assert!(report.blocks > 0);
    let (second, again) = filtered(&first).unwrap();
    assert_eq!(second.blocks, 0);
    assert_eq!(again, first);
    preview
}

fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![0xff, marker];
    v.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(body);
    v
}

#[test]
fn jpeg_exif_values_comments_iptc_and_xmp() {
    let original = fixture!("photo.jpg");
    let mut tagged = original.clone();
    let exif =
        b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x07\0\0\0\x1a\0\0\0\0\0\0\0Camera\0";
    for (marker, payload) in [
        (0xe1, &exif[..]),
        (0xed, b"Photoshop 3.0\0owner"),
        (0xe1, b"http://ns.adobe.com/xap/1.0/\0private"),
        (0xfe, b"Private comment"),
    ] {
        tagged.splice(2..2, segment(marker, payload));
    }
    let report = verify(&tagged, &original);
    assert_eq!(report.blocks, 4);
    assert!(report
        .rows
        .iter()
        .any(|(k, v)| k == "Make" && v.contains("Camera")));
}

#[test]
fn progressive_jpeg_finds_comments_across_scans_and_rejects_trailers() {
    let original = fixture!("progressive.jpg");
    let second = original
        .windows(2)
        .enumerate()
        .filter(|(_, w)| *w == [0xff, 0xda])
        .nth(1)
        .unwrap()
        .0;
    let mut tagged = original.clone();
    tagged.splice(second..second, segment(0xfe, b"private"));
    let pos = tagged.len() - 2;
    tagged.splice(pos..pos, segment(0xfe, b"late"));
    assert_eq!(verify(&tagged, &original).blocks, 2);
    tagged.push(0);
    assert!(filtered(&tagged).is_err());
}

fn png_chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(name);
    v.extend_from_slice(body);
    v.extend_from_slice(&crc32fast::hash(&v[4..]).to_be_bytes());
    v
}
fn tagged_png() -> Vec<u8> {
    let mut image = fixture!("image.png");
    image.splice(33..33, png_chunk(b"tEXt", b"Author\0Test person"));
    image
}

#[test]
fn png_remove_ancillary_check_crc_and_reject_unknown_critical() {
    let original = fixture!("image.png");
    let mut tagged = tagged_png();
    tagged.splice(33..33, png_chunk(b"iTXt", b"Title\0\0\0\0\0A title"));
    tagged.splice(33..33, png_chunk(b"zTXt", b"Key\0\0compressed data"));
    let report = verify(&tagged, &original);
    assert!(report
        .rows
        .iter()
        .any(|(k, v)| k == "Author" && v == "Test person"));
    assert!(report
        .rows
        .iter()
        .any(|(k, v)| k == "Title" && v == "A title"));
    tagged[42] ^= 4;
    assert!(filtered(&tagged).is_err());
    let mut unknown = original;
    unknown.splice(33..33, png_chunk(b"ZZZZ", b"critical"));
    assert!(filtered(&unknown).is_err());
}

#[test]
fn metadata_preview_and_untrusted_lengths_are_bounded() {
    let mut file = fixture!("image.png");
    for _ in 0..60 {
        file.splice(33..33, png_chunk(b"tEXt", b"Title\0private"));
    }
    let preview = verify(&file, &fixture!("image.png"));
    assert!(preview.truncated && preview.rows.len() <= 48);
    file[33..37].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(filtered(&file).is_err());
    assert_eq!(plain_clean::plain("a\nb\u{202e}c"), "a b c");
}

#[test]
fn webp_updates_size_flags_and_padding() {
    let base = fixture!("still.webp");
    let mut tagged = base.clone();
    tagged.splice(
        12..12,
        b"VP8X\x0a\0\0\0\x2c\0\0\0\x0f\0\0\x0d\0\0".iter().copied(),
    );
    let set_len = |bytes: &mut Vec<u8>| {
        let n = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&n.to_le_bytes());
    };
    let mut expected = tagged.clone();
    expected[20] = 0;
    set_len(&mut expected);
    tagged.splice(30..30, b"ICCP\x02\0\0\0ab".iter().copied());
    tagged.extend_from_slice(b"EXIF\x03\0\0\0abc\0XMP \x02\0\0\0xy");
    set_len(&mut tagged);
    assert_eq!(verify(&tagged, &expected).blocks, 3);
    tagged[20] |= 2;
    assert!(filtered(&tagged).is_err());
}

#[test]
fn gif_keeps_loop_timing_and_frames() {
    let original = fixture!("loop.gif");
    let mut tagged = original.clone();
    tagged.splice(
        19..19,
        b"\x21\xfe\x04name\x03abc\0\x21\xff\x0bXMP DataXMP\x03abc\0"
            .iter()
            .copied(),
    );
    assert_eq!(verify(&tagged, &original).blocks, 2);
}

#[test]
fn flac_keeps_streaminfo_and_audio_and_rejects_appended_tags() {
    let mut tagged = fixture!("track.flac");
    let mut expected = tagged[..42].to_vec();
    expected[4] = 0x80;
    expected.extend_from_slice(&tagged[46 + 67..]);
    let info = verify(&tagged, &expected);
    assert!(info.rows.iter().any(|(_, v)| v == "PERSONAL_TAG"));
    tagged.extend_from_slice(b"TAG");
    tagged.extend_from_slice(&[0; 125]);
    assert!(filtered(&tagged).is_err());
}

#[test]
fn all_incomplete_image_prefixes_fail_without_panic() {
    for file in [
        tagged_png(),
        fixture!("photo.jpg"),
        fixture!("progressive.jpg"),
        fixture!("loop.gif"),
        fixture!("still.webp"),
    ] {
        for i in 0..file.len() {
            assert!(
                filtered(&file[..i]).is_err(),
                "accepted prefix of {i} bytes"
            );
        }
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "plain-clean-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn preview(item: &Item, stop: &AtomicBool) -> std::io::Result<plain_clean::preview::Preview> {
    files::preview(item, stop, Path::new(env!("CARGO_BIN_EXE_plain-clean")))
}

fn pick(path: &Path) -> Item {
    files::discover(
        vec![path.to_owned()],
        false,
        &AtomicBool::new(false),
        &AtomicUsize::new(0),
    )
    .unwrap()
    .0
    .remove(0)
}

#[test]
fn recursive_copy_skips_links_hidden_and_unsupported_and_never_clobbers() {
    let temp = Temp::new();
    let stop = AtomicBool::new(false);
    let input = temp.0.join("input");
    let output = temp.0.join("output");
    fs::create_dir_all(input.join("sub")).unwrap();
    fs::create_dir_all(output.join("sub")).unwrap();
    fs::write(input.join("sub/image.notpng"), tagged_png()).unwrap();
    fs::write(input.join("other.png"), b"this is not a picture").unwrap();
    fs::write(input.join(".secret"), tagged_png()).unwrap();
    symlink(&input, input.join("circular")).unwrap();
    symlink(input.join("sub/image.notpng"), input.join("linked.png")).unwrap();
    fs::write(output.join("sub/image-clean.notpng"), b"existing").unwrap();
    let (items, skips) =
        files::discover(vec![input.clone()], true, &stop, &AtomicUsize::new(0)).unwrap();
    assert_eq!((items.len(), skips), (1, 4));
    files::clean(&items[0], &Target::Folder(output.clone()), &stop, false).unwrap();
    assert_eq!(
        fs::read(output.join("sub/image-clean.notpng")).unwrap(),
        b"existing"
    );
    assert_eq!(
        fs::read(output.join("sub/image-clean-1.notpng")).unwrap(),
        fixture!("image.png")
    );
    assert_eq!(
        fs::read(input.join("sub/image.notpng")).unwrap(),
        tagged_png()
    );
}

#[test]
fn replace_refreshes_metadata_and_respects_cancellation_and_hard_links() {
    let temp = Temp::new();
    let path = temp.0.join("photo.png");
    fs::write(&path, tagged_png()).unwrap();
    let item = pick(&path);
    let stop = AtomicBool::new(true);
    assert!(files::clean(&item, &Target::Replace, &stop, false).is_err());
    stop.store(false, Ordering::Relaxed);
    assert_eq!(preview(&item, &stop).unwrap().blocks, 1);
    let mut new = item.clone();
    let stamp = files::clean(&item, &Target::Replace, &stop, false)
        .unwrap()
        .updated
        .unwrap();
    new.refresh(stamp);
    assert_eq!(preview(&new, &stop).unwrap().blocks, 0);
    assert_eq!(fs::read(&path).unwrap(), fixture!("image.png"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::write(&path, tagged_png()).unwrap();
    fs::hard_link(&path, temp.0.join("linked")).unwrap();
    assert!(files::clean(&pick(&path), &Target::Replace, &stop, false).is_err());
}

#[test]
fn apk_and_renamed_zip_refuse_preview_copy_and_replacement() {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.set_comment("private").unwrap();
    zip.start_file(
        "AndroidManifest.xml",
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(b"<manifest/>").unwrap();
    let bytes = zip.finish().unwrap().into_inner();

    for name in ["app.apk", "renamed.zip"] {
        let temp = Temp::new();
        let path = temp.0.join(name);
        let copy = temp.0.join("cleaned.zip");
        fs::write(&path, &bytes).unwrap();
        let item = pick(&path);
        let stop = AtomicBool::new(false);
        let error = preview(&item, &stop).err().expect("APK preview must fail");
        assert!(error.to_string().contains("Android APKs are refused"));

        for force in [false, true] {
            let error = files::clean(&item, &Target::Replace, &stop, force)
                .err()
                .expect("APK replacement must fail");
            assert!(error.to_string().contains("Android APKs are refused"));
            let error = files::clean(&item, &Target::File(copy.clone()), &stop, force)
                .err()
                .expect("APK copy must fail");
            assert!(error.to_string().contains("Android APKs are refused"));
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(!copy.exists());
            assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
        }
    }
}

#[test]
fn unsafe_gzip_and_sqlite_refuse_copy_and_replacement() {
    let member = hex("1f8b0808d202964902ff7365637265742e74787400cb48cdc9c9070086a6103605000000");
    let gzip = [member.clone(), member].concat();
    let mut sqlite = vec![0u8; 108];
    sqlite[..16].copy_from_slice(b"SQLite format 3\0");
    sqlite[60..64].copy_from_slice(&1u32.to_be_bytes());

    for (name, bytes, message) in [
        ("joined.gz", gzip, "Concatenated gzip members"),
        ("data.sqlite", sqlite, "SQLite databases are refused"),
    ] {
        let temp = Temp::new();
        let path = temp.0.join(name);
        let copy = temp.0.join("cleaned");
        fs::write(&path, &bytes).unwrap();
        let item = pick(&path);
        let stop = AtomicBool::new(false);
        let error = preview(&item, &stop).err().expect("Preview must fail");
        assert!(error.to_string().contains(message));
        for force in [false, true] {
            for target in [Target::Replace, Target::File(copy.clone())] {
                let error = files::clean(&item, &target, &stop, force)
                    .err()
                    .expect("Unsafe rewrite must fail");
                assert!(error.to_string().contains(message));
                assert_eq!(fs::read(&path).unwrap(), bytes);
                assert!(!copy.exists());
                assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
            }
        }
    }
}

#[test]
fn failed_writes_and_changed_sources_are_safe() {
    let temp = Temp::new();
    let path = temp.0.join("p.png");
    fs::write(&path, tagged_png()).unwrap();
    let before = pick(&path);
    let stop = AtomicBool::new(false);
    assert!(files::clean(&before, &Target::File(path.clone()), &stop, false).is_err());
    let broken = &tagged_png()[..50];
    fs::write(&path, broken).unwrap();
    assert!(files::clean(&before, &Target::Replace, &stop, false).is_err());
    let item = pick(&path);
    assert!(files::clean(&item, &Target::Replace, &stop, false).is_err());
    assert!(files::clean(&item, &Target::File(temp.0.join("copy.png")), &stop, false).is_err());
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    assert_eq!(fs::read(path).unwrap(), broken);
}

#[test]
fn swapped_parent_symlink_is_refused() {
    let temp = Temp::new();
    let dir = temp.0.join("before");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("a"), tagged_png()).unwrap();
    let item = pick(&dir.join("a"));
    let after = temp.0.join("after");
    fs::rename(&dir, &after).unwrap();
    symlink(&after, &dir).unwrap();
    assert!(files::clean(&item, &Target::Replace, &AtomicBool::new(false), false).is_err());
    assert_eq!(fs::read(after.join("a")).unwrap(), tagged_png());
}

#[test]
fn many_files_flatten_safely_and_same_names_remain_distinct() {
    let temp = Temp::new();
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let out = temp.0.join("output");
    fs::create_dir(&out).unwrap();
    let mut paths = Vec::new();
    for i in 0..32 {
        let from = temp.0.join(format!("source-{i}"));
        fs::create_dir(&from).unwrap();
        let path = from.join("shared.png");
        fs::write(&path, tagged_png()).unwrap();
        paths.push(path);
    }
    let (items, skipped) = files::discover(paths, false, &stop, &count).unwrap();
    assert_eq!((items.len(), skipped), (32, 0));
    let target = Target::Folder(out.clone());
    for item in items {
        files::clean(&item, &target, &stop, false).unwrap();
    }
    let outputs: Vec<_> = fs::read_dir(out).unwrap().collect();
    assert_eq!(outputs.len(), 32);
    for entry in outputs {
        assert_eq!(
            fs::read(entry.unwrap().path()).unwrap(),
            fixture!("image.png")
        );
    }
}

#[test]
fn clean_without_known_metadata_stays_off_unless_forced() {
    let temp = Temp::new();
    let path = temp.0.join("plain.pgm");
    let bytes = b"P5\n1 1\n255\nX";
    fs::write(&path, bytes).unwrap();
    let item = pick(&path);
    let stop = AtomicBool::new(false);
    assert_eq!(preview(&item, &stop).unwrap().blocks, 0);
    let kept = files::clean(&item, &Target::Replace, &stop, false).unwrap();
    assert!(kept.updated.is_none());
    assert!(kept.note.contains("left unchanged"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    let copy = temp.0.join("copy.pgm");
    let skipped = files::clean(&item, &Target::File(copy.clone()), &stop, false).unwrap();
    assert!(skipped.note.contains("left unchanged"));
    assert!(!copy.exists());
    let forced = files::clean(&item, &Target::File(copy.clone()), &stop, true).unwrap();
    assert!(forced.note.contains("dangerous"));
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    let replaced = files::clean(&item, &Target::Replace, &stop, true).unwrap();
    assert!(replaced.updated.is_some());
    assert!(replaced.note.contains("dangerous"));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn netpbm_comments_never_consume_raster_bytes() {
    for (header, raster) in [
        ("P1\n2 1\n", &b"01\n"[..]),
        ("P2\n1 1\n255\n", b"35\n"),
        ("P3\n1 1\n255\n", b"1 2 3\n"),
        ("P4\n8 1\n", b"#"),
        ("P5\n1 1\n255\n", b"#"),
        ("P6\n1 1\n255\n", b"#\n "),
        (
            "P7\nWIDTH 1\nHEIGHT 1\nDEPTH 3\nMAXVAL 255\nTUPLTYPE RGB\nENDHDR\n",
            b"#\n ",
        ),
    ] {
        let mut tagged = header.as_bytes().to_vec();
        tagged.splice(3..3, b"#private\n".iter().copied());
        tagged.extend_from_slice(raster);
        let expected = if header.starts_with("P7") {
            header.to_owned()
        } else {
            header.replacen('\n', "\n\n", 1)
        };
        let clean = [expected.as_bytes(), raster].concat();
        let report = verify(&tagged, &clean);
        assert!(report.rows.iter().any(|(_, v)| v == "private"));
    }
    assert!(filtered(b"P6\n800 500\n255\nshort").is_err());
    assert!(filtered(b"P6\n1 1\n255\nabcEXTRA").is_err());
}

#[test]
fn au_annotation_is_removed_without_touching_audio() {
    let mut clean = b".snd".to_vec();
    for field in [24u32, 4, 2, 8000, 1] {
        clean.extend_from_slice(&field.to_be_bytes());
    }
    clean.extend_from_slice(&[1, 2, 3, 4]);
    let mut tagged = clean.clone();
    tagged[7] = 32;
    tagged.splice(24..24, b"private\0".iter().copied());
    verify(&tagged, &clean);
    tagged[7] = 18;
    assert!(filtered(&tagged).is_err());
}

fn chunk_audio(magic: &[u8; 4], tagged: bool) -> Vec<u8> {
    let wav = magic == b"WAVE";
    let mut data = if wav {
        b"RIFF".to_vec()
    } else {
        b"FORM".to_vec()
    };
    let size = |n: usize| {
        if wav {
            (n as u32).to_le_bytes()
        } else {
            (n as u32).to_be_bytes()
        }
    };
    data.extend_from_slice(&[0; 4]);
    data.extend_from_slice(magic);
    let mut add = |key: &[u8; 4], payload: &[u8]| {
        data.extend_from_slice(key);
        data.extend_from_slice(&size(payload.len()));
        data.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            data.push(0);
        }
    };
    if wav {
        add(
            b"fmt ",
            &[1, 0, 1, 0, 64, 31, 0, 0, 64, 31, 0, 0, 1, 0, 8, 0],
        );
        if tagged {
            add(b"LIST", b"INFOINAM\x07\0\0\0private\0");
            add(b"bext", b"owner");
        }
        add(b"data", &[0, 1, 2, 3]);
    } else {
        let mut comm = vec![0, 1, 0, 0, 0, 4, 0, 8, 64, 11, 250, 0, 0, 0, 0, 0, 0, 0];
        if magic == b"AIFC" {
            add(b"FVER", &[0xa2, 0x80, 0x51, 0x40]);
            comm.extend_from_slice(b"NONE\0\0");
        }
        add(b"COMM", &comm);
        if tagged {
            add(b"AUTH", b"private");
            add(b"ANNO", b"location");
        }
        add(b"SSND", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3]);
    }
    let n = data.len() - 8;
    data[4..8].copy_from_slice(&size(n));
    data
}

#[test]
fn audio_chunk_sizes_include_padding_and_follow_byte_order() {
    for magic in [b"WAVE", b"AIFF", b"AIFC"] {
        let mut tagged = chunk_audio(magic, true);
        let expected = chunk_audio(magic, false);
        assert_eq!(verify(&tagged, &expected).blocks, 2);
        tagged.pop();
        assert!(filtered(&tagged).is_err());
    }
}

#[test]
fn mp3_removes_both_id3_versions_and_ape_but_keeps_every_frame() {
    let mut data = fixture!("sample.mp3");
    let audio = data[68..].to_vec();
    let mut ape = [0u8; 32];
    ape[..8].copy_from_slice(b"APETAGEX");
    ape[8..12].copy_from_slice(&2000u32.to_le_bytes());
    ape[12] = 32;
    data.extend_from_slice(&ape);
    data.extend_from_slice(b"TAG");
    data.extend_from_slice(&[0; 125]);
    let report = verify(&data, &audio);
    assert_eq!(report.blocks, 3);
    assert!(report
        .rows
        .iter()
        .any(|(k, v)| k == "Artist" && v.contains("PERSONAL_TAG")));
    data[7] = 0xff;
    assert!(filtered(&data).is_err());
    assert!(filtered(&audio[..audio.len() - 1]).is_err());
}

#[test]
fn ogg_comments_removed_without_moving_setup_or_audio_packets() {
    for (mut input, format, sig) in [
        (fixture!("sample.opus"), "Ogg Opus", &b"OpusTags"[..]),
        (fixture!("sample.ogg"), "Ogg Vorbis", b"\x03vorbis"),
    ] {
        let report = plain_clean::formats::inspect(&mut Cursor::new(&input)).unwrap();
        assert_eq!(report.format, format);
        assert!(report.rows.iter().any(|(_, v)| v == "PERSONAL_TAG"));
        let (_, out) = filtered(&input).unwrap();
        assert_eq!(out.len(), input.len());
        assert!(!out.windows(12).any(|v| v == b"PERSONAL_TAG"));
        let pos = input.windows(sig.len()).position(|s| s == sig).unwrap();
        let packet_size = if format == "Ogg Opus" { 84 } else { 86 };
        assert_eq!(&out[pos + packet_size..], &input[pos + packet_size..]);
        assert_eq!(filtered(&out).unwrap().0.blocks, 0);
        input[pos + 12] ^= 1;
        assert!(filtered(&input).is_err());
    }
}

fn package(kind: &str, extra: Option<&str>) -> Vec<u8> {
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, data: &str| {
        let method = if name == "mimetype" {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    };
    let properties = r#"<properties><author>PERSONAL_TAG</author></properties>"#;
    if kind.starts_with('O') {
        let suffix = match kind {
            "ODT" => "text",
            "ODS" => "spreadsheet",
            "ODP" => "presentation",
            "ODG" => "graphics",
            "ODF" => "formula",
            "ODC" => "chart",
            "ODI" => "image",
            "ODM" => "text-master",
            "OTT" => "text-template",
            "OTS" => "spreadsheet-template",
            "OTP" => "presentation-template",
            "OTG" => "graphics-template",
            _ => "presentation",
        };
        add(
            "mimetype",
            &format!("application/vnd.oasis.opendocument.{suffix}"),
        );
        add(
            "META-INF/manifest.xml",
            if extra == Some("encrypted") {
                "<manifest><encryption-data/></manifest>"
            } else {
                "<manifest/>"
            },
        );
        add("content.xml", "<document>preserved</document>");
        add("meta.xml", properties);
    } else {
        let (part, suffix) = match kind {
            "DOCX" => ("word/document.xml", "wordprocessingml.document"),
            "DOTX" => ("word/document.xml", "wordprocessingml.template"),
            "XLSX" => ("xl/workbook.xml", "spreadsheetml.sheet"),
            "XLTX" => ("xl/workbook.xml", "spreadsheetml.template"),
            "PPTX" => ("ppt/presentation.xml", "presentationml.presentation"),
            "POTX" => ("ppt/presentation.xml", "presentationml.template"),
            "PPSX" => ("ppt/presentation.xml", "presentationml.slideshow"),
            _ => panic!("unknown test package"),
        };
        let mime = format!("application/vnd.openxmlformats-officedocument.{suffix}.main+xml");
        let types =
            format!(r#"<Types><Override PartName="/{part}" ContentType="{mime}"/></Types>"#);
        let invalid = r#"<Types><Override PartName="/word/document.xml" ContentType="application/vnd.ms-word.document.macroEnabled.main+xml"/></Types>"#;
        add(
            "[Content_Types].xml",
            if extra == Some("macro") {
                invalid
            } else {
                &types
            },
        );
        add("_rels/.rels", "<Relationships/>");
        add(part, "<document>preserved</document>");
        for file in [
            "docProps/core.xml",
            "docProps/app.xml",
            "docProps/custom.xml",
        ] {
            add(file, properties);
        }
    }
    if let Some(extra) = extra {
        add(extra, "extra");
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn all_office_properties_cleaned_without_changing_content() {
    use std::io::Read;
    for kind in [
        "DOCX", "XLSX", "PPTX", "ODT", "ODS", "ODP", "ODG", "ODF", "ODC", "ODI", "ODM", "OTT",
        "OTS", "OTP", "OTG", "DOTX", "XLTX", "POTX", "PPSX",
    ] {
        let data = package(kind, None);
        let preview = plain_clean::formats::inspect(&mut Cursor::new(&data)).unwrap();
        assert!(preview
            .rows
            .iter()
            .any(|(k, v)| k == "author" && v == "PERSONAL_TAG"));
        let (info, clean) = filtered(&data).unwrap();
        assert_eq!(info.format, kind);
        assert_eq!(info.blocks, if kind.starts_with('O') { 1 } else { 3 });
        let mut archive = zip::ZipArchive::new(Cursor::new(&clean)).unwrap();
        let mut preserved = false;
        for i in 0..archive.len() {
            let mut s = String::new();
            archive.by_index(i).unwrap().read_to_string(&mut s).unwrap();
            assert!(!s.contains("PERSONAL_TAG"));
            preserved |= s == "<document>preserved</document>";
        }
        assert!(preserved);
        let (second, again) = filtered(&clean).unwrap();
        assert_eq!(second.format, kind);
        assert_eq!(second.blocks, 0);
        assert_eq!(again, clean);
    }
}

#[test]
fn discover_templates_and_slideshows_with_mixed_case_extensions() {
    let temp = Temp::new();
    for kind in ["OTT", "OTS", "OTP", "OTG", "DOTX", "XLTX", "POTX", "PPSX"] {
        let file = temp.0.join(format!("template.{kind}"));
        fs::write(&file, package(kind, None)).unwrap();
        let report = preview(&pick(&file), &AtomicBool::new(false)).unwrap();
        assert_eq!(report.format, kind);
        assert!(report.blocks > 0);
    }
    assert!(filtered(&package("POTX", Some("ppt/vbaProject.bin"))).is_err());
    assert!(filtered(&package("OTS", Some("encrypted"))).is_err());
}

#[test]
fn risky_packages_are_rejected() {
    for name in [
        "_xmlsignatures/sig1.xml",
        "word/vbaProject.bin",
        "../escape",
    ] {
        assert!(filtered(&package("DOCX", Some(name))).is_err());
    }
    assert!(filtered(&package("ODT", Some("encrypted"))).is_err());
    assert!(filtered(&package("DOTX", Some("macro"))).is_err());
    let mut truncated = package("XLSX", None);
    truncated.pop();
    assert!(filtered(&truncated).is_err());
}

#[test]
fn discover_short_pbm_without_a_filename_extension() {
    let temp = Temp::new();
    let file = temp.0.join("small");
    fs::write(&file, b"P4\n8 1\n#").unwrap();
    let report = preview(&pick(&file), &AtomicBool::new(false)).unwrap();
    assert_eq!(report.format, "PBM");
    assert_eq!(report.blocks, 0);
}

#[test]
fn preview_worker_reads_tags_without_changing_the_original_and_rejects_stale_input() {
    let temp = Temp::new();
    let path = temp.0.join("photo #1.pgm");
    let data = b"P5\n#Sample camera\n1 1\n255\nX";
    fs::write(&path, data).unwrap();
    let item = pick(&path);
    let stop = AtomicBool::new(false);
    let report = preview(&item, &stop).unwrap();
    assert_eq!(report.format, "PGM");
    assert!(report
        .rows
        .iter()
        .any(|(_, value)| value == "Sample camera"));
    assert_eq!(fs::read(&path).unwrap(), data);
    assert!(preview(&item, &AtomicBool::new(true)).is_err());
    fs::write(&path, b"P5\n1 1\n255\nY").unwrap();
    assert!(preview(&item, &stop).is_err());
    let current = pick(&path);
    let result = files::clean(&current, &Target::Replace, &stop, false).unwrap();
    assert!(result.updated.is_none());
    assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    assert_eq!(preview(&current, &stop).unwrap().blocks, 0);
}

#[test]
fn mixed_selection_counts_unique_files_and_skips_special_entries() {
    let temp = Temp::new();
    let good = temp.0.join("sample.TXT");
    let other = temp.0.join("sample.bin");
    let link = temp.0.join("link");
    let socket = temp.0.join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::write(&good, b"plain text\n").unwrap();
    fs::write(&other, b"plain text\n").unwrap();
    symlink(&good, &link).unwrap();
    let count = AtomicUsize::new(0);
    let (items, skipped) = files::discover(
        vec![good.clone(), other, good, link, socket],
        false,
        &AtomicBool::new(false),
        &count,
    )
    .unwrap();
    assert_eq!(
        (items.len(), skipped, count.load(Ordering::Relaxed)),
        (1, 3, 1)
    );
}

#[test]
fn isolated_previews_match_in_memory_reports() {
    let temp = Temp::new();
    let stop = AtomicBool::new(false);
    for (name, data) in [
        ("image.png", tagged_png()),
        ("photo.jpg", fixture!("photo.jpg")),
        ("track.flac", fixture!("track.flac")),
        ("office.docx", package("DOCX", None)),
    ] {
        let path = temp.0.join(name);
        fs::write(&path, &data).unwrap();
        let expected = plain_clean::formats::inspect(&mut Cursor::new(&data)).unwrap();
        let actual = preview(&pick(&path), &stop).unwrap();
        assert_eq!(actual.format, expected.format);
        assert_eq!(actual.blocks, expected.blocks);
        assert_eq!(actual.rows, expected.rows);
        assert_eq!(actual.truncated, expected.truncated);
    }
}

fn selective(bytes: &[u8], policy: plain_clean::formats::Policy) -> (Report, Vec<u8>) {
    use plain_clean::formats;
    let mut out = Cursor::new(Vec::new());
    let mut input = BufReader::with_capacity(3, Cursor::new(bytes));
    let report = formats::clean_with(&mut input, &mut out, policy).unwrap();
    let preview = formats::inspect_with(&mut Cursor::new(bytes), policy).unwrap();
    assert_eq!(report.blocks, preview.blocks);
    let cleaned = out.into_inner();
    formats::verify(&mut Cursor::new(&cleaned), &report).unwrap();
    (report, cleaned)
}

fn rotated(value: u8, big: bool) -> Vec<u8> {
    let mut data = if big {
        b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\0\0\0\0\0\0\0".to_vec()
    } else {
        b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\0\0\0\0\0\0\0\0".to_vec()
    };
    data[if big { 19 } else { 18 }] = value;
    data
}

#[test]
fn orientation_rebuilt_without_private_offsets_or_bytes() {
    use plain_clean::formats::{self, Category, Policy};
    for big in [false, true] {
        for n in 1..=9 {
            let mut raw = rotated(n, big);
            raw.extend_from_slice(b"Private data");
            let mut jpeg = fixture!("photo.jpg");
            let mut expected = jpeg.clone();
            jpeg.splice(2..2, segment(0xe1, &[&b"Exif\0\0"[..], &raw].concat()));
            if (2..=8).contains(&n) {
                expected.splice(
                    2..2,
                    segment(0xe1, &[&b"Exif\0\0"[..], &rotated(n, false)].concat()),
                );
            }
            verify(&jpeg, &expected);
            let mut png = fixture!("image.png");
            let mut clean = png.clone();
            png.splice(33..33, png_chunk(b"eXIf", &raw));
            if (2..=8).contains(&n) {
                clean.splice(33..33, png_chunk(b"eXIf", &rotated(n, false)));
            }
            verify(&png, &clean);
            let mut policy = Policy::default();
            policy.set(Category::KeepOrientation, false);
            assert_eq!(selective(&png, policy).1, fixture!("image.png"));
            assert_eq!(selective(&jpeg, policy).1, fixture!("photo.jpg"));
        }
    }
    let mut png = fixture!("image.png");
    let mut raw = rotated(6, false);
    raw.extend_from_slice(b"private");
    png.splice(33..33, png_chunk(b"eXIf", &raw));
    let report = filtered(&png).unwrap().0;
    for bad in [
        png,
        fixture!("image.png"),
        fixture!("photo.jpg"),
        vec![0],
        tagged_png(),
    ] {
        assert!(formats::verify(&mut Cursor::new(&bad), &report).is_err());
    }
}

#[test]
fn webp_keeps_rotation_and_selected_profile_with_correct_riff_flags() {
    use plain_clean::formats::{Category, Policy};
    let mut webp = fixture!("still.webp");
    webp.splice(
        12..12,
        b"VP8X\x0a\0\0\0\x2c\0\0\0\x0f\0\0\x0d\0\0".iter().copied(),
    );
    webp.splice(30..30, b"ICCP\x02\0\0\0ab".iter().copied());
    let mut expected = webp.clone();
    let mut raw = rotated(8, true);
    raw.extend_from_slice(b"owner");
    webp.extend_from_slice(b"EXIF\x1f\0\0\0");
    webp.extend(raw);
    webp.extend_from_slice(b"\0XMP \x02\0\0\0xy");
    expected[20] = 0x28;
    expected.extend_from_slice(b"EXIF\x1a\0\0\0");
    expected.extend(rotated(8, false));
    for data in [&mut webp, &mut expected] {
        let n = (data.len() - 8) as u32;
        data[4..8].copy_from_slice(&n.to_le_bytes());
    }
    let mut policy = Policy::default();
    policy.set(Category::Color, false);
    let (report, cleaned) = selective(&webp, policy);
    assert_eq!(report.blocks, 2);
    assert_eq!(cleaned, expected);
    assert_eq!(selective(&cleaned, policy).0.blocks, 0);
    assert_eq!(selective(&webp, Policy::default()).1[20], 8);
}

#[test]
fn unchecked_categories_stay_byte_for_byte_and_preview_matches() {
    use plain_clean::formats::{Category, Policy};
    let mut policy = Policy::default();
    policy.set(Category::Text, false);
    let mut png = tagged_png();
    png.splice(
        33..33,
        png_chunk(b"iTXt", b"XML:com.adobe.xmp\0\0\0\0\0private"),
    );
    let (report, kept) = selective(&png, policy);
    assert_eq!(report.blocks, 1);
    assert_eq!(kept, tagged_png());
    let mut jpeg = fixture!("photo.jpg");
    jpeg.splice(2..2, segment(0xfe, b"keep"));
    jpeg.splice(2..2, segment(0xe1, b"Exif\0\0private"));
    let mut tagged = jpeg.clone();
    tagged.splice(2..2, segment(0xed, b"remove"));
    policy.set(Category::Exif, false);
    assert_eq!(selective(&tagged, policy).1, jpeg);
    let temp = Temp::new();
    let path = temp.0.join("test.png");
    fs::write(&path, &png).unwrap();
    let item = pick(&path);
    let stop = AtomicBool::new(false);
    let preview = files::preview_with(
        &item,
        &stop,
        Path::new(env!("CARGO_BIN_EXE_plain-clean")),
        policy,
    )
    .unwrap();
    assert_eq!(preview.blocks, 1);
    let saved = files::clean_with(&item, &Target::Replace, &stop, false, policy).unwrap();
    assert_eq!(saved.removed, Some(1));
    assert_eq!(fs::read(path).unwrap(), kept);
}

#[test]
fn office_selection_keeps_custom_properties() {
    use plain_clean::formats::{Category, Policy};
    let mut policy = Policy::default();
    policy.set(Category::OfficeCustom, false);
    let (report, cleaned) = selective(&package("DOCX", None), policy);
    assert_eq!(report.blocks, 2);
    let preview = plain_clean::formats::inspect(&mut Cursor::new(cleaned)).unwrap();
    assert_eq!(preview.blocks, 1);
    assert!(preview.rows.iter().any(|(k, _)| k == "docProps/custom.xml"));
}

#[test]
fn excluded_formats_are_never_replaced_even_with_force() {
    use plain_clean::formats::{Category, Policy};
    let mut policy = Policy::default();
    policy.set(Category::Other, false);
    let temp = Temp::new();
    let path = temp.0.join("test.pgm");
    let data = b"P5\n#camera\n1 1\n255\nX";
    fs::write(&path, data).unwrap();
    let saved = files::clean_with(
        &pick(&path),
        &Target::Replace,
        &AtomicBool::new(false),
        true,
        policy,
    )
    .unwrap();
    assert_eq!(saved.removed, None);
    assert_eq!(fs::read(path).unwrap(), data);
}
