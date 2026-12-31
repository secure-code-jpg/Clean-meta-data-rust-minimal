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
    files::clean(&items[0], &Target::Folder(output.clone()), &stop).unwrap();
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
    assert!(files::clean(&item, &Target::Replace, &stop).is_err());
    stop.store(false, Ordering::Relaxed);
    assert_eq!(files::preview(&item, &stop).unwrap().blocks, 1);
    let new = files::clean(&item, &Target::Replace, &stop)
        .unwrap()
        .updated
        .unwrap();
    assert_eq!(files::preview(&new, &stop).unwrap().blocks, 0);
    assert_eq!(fs::read(&path).unwrap(), fixture!("image.png"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::write(&path, tagged_png()).unwrap();
    fs::hard_link(&path, temp.0.join("linked")).unwrap();
    assert!(files::clean(&pick(&path), &Target::Replace, &stop).is_err());
}

#[test]
fn failed_writes_and_changed_sources_are_safe() {
    let temp = Temp::new();
    let path = temp.0.join("p.png");
    fs::write(&path, tagged_png()).unwrap();
    let before = pick(&path);
    let stop = AtomicBool::new(false);
    assert!(files::clean(&before, &Target::File(path.clone()), &stop).is_err());
    let broken = &tagged_png()[..50];
    fs::write(&path, broken).unwrap();
    assert!(files::clean(&before, &Target::Replace, &stop).is_err());
    let item = pick(&path);
    assert!(files::clean(&item, &Target::Replace, &stop).is_err());
    assert!(files::clean(&item, &Target::File(temp.0.join("copy.png")), &stop).is_err());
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
    assert!(files::clean(&item, &Target::Replace, &AtomicBool::new(false)).is_err());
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
        files::clean(&item, &target, &stop).unwrap();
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
