// SPDX-License-Identifier: GPL-3.0-only
use lopdf::{dictionary, Document, Object, Stream};
use plain_clean::formats::{inspect, process};
use std::io::{BufReader, Cursor};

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
    let mut out = (payload.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

fn bmff(brand: &[u8; 4]) -> Vec<u8> {
    let mut payload = brand.to_vec();
    payload.extend_from_slice(&[0, 0, 0, 0]);
    payload.extend_from_slice(brand);
    let mut mvhd = vec![0u8; 100];
    mvhd[4..8].copy_from_slice(&0x0102_0304u32.to_be_bytes());
    [
        be_box(b"ftyp", &payload),
        be_box(b"moov", &be_box(b"mvhd", &mvhd)),
        be_box(b"mdat", b"FRAME"),
    ]
    .concat()
}

#[test]
fn mov_and_m4a_are_labeled_and_m4p_is_refused() {
    let mov = stable(&bmff(b"qt  "));
    assert_eq!(mov.0.format, "MOV");
    assert!(mov.0.blocks >= 1);
    assert_eq!(
        &mov.1[mov.1.windows(4).position(|w| w == b"mvhd").unwrap() + 8..]
            .iter()
            .take(4)
            .copied()
            .collect::<Vec<_>>(),
        &[0, 0, 0, 0]
    );
    let m4a = stable(&bmff(b"M4A "));
    assert_eq!(m4a.0.format, "M4A");
    assert!(filtered(&bmff(b"M4P ")).is_err());
}

#[test]
fn sqlite_refuses_functional_header_rewrites() {
    let mut raw = vec![0u8; 108];
    raw[..16].copy_from_slice(b"SQLite format 3\0");
    raw[60..64].copy_from_slice(&0x0102_0304u32.to_be_bytes());
    raw[68..72].copy_from_slice(&0x0A0B_0C0Du32.to_be_bytes());
    raw[100..].copy_from_slice(b"ROWDATA!");
    let error = inspect(&mut Cursor::new(&raw)).unwrap_err();
    assert!(error.to_string().contains("SQLite databases are refused"));
    let mut out = Cursor::new(Vec::new());
    let error = process(&mut Cursor::new(&raw), &mut out, false).unwrap_err();
    assert!(error.to_string().contains("SQLite databases are refused"));
    assert!(out.into_inner().is_empty());
}

fn adts(payload: &[u8]) -> Vec<u8> {
    let len = 7 + payload.len();
    let mut head = [0u8; 7];
    head[0] = 0xFF;
    head[1] = 0xF1;
    head[2] = 0x50;
    head[3] = ((len >> 11) & 3) as u8;
    head[4] = ((len >> 3) & 0xFF) as u8;
    head[5] = ((len & 7) << 5) as u8;
    let mut out = head.to_vec();
    out.extend_from_slice(payload);
    out
}

fn id3(body: &[u8]) -> Vec<u8> {
    let mut out = b"ID3\x03\x00\x00".to_vec();
    let n = body.len();
    out.push(((n >> 21) & 0x7F) as u8);
    out.push(((n >> 14) & 0x7F) as u8);
    out.push(((n >> 7) & 0x7F) as u8);
    out.push((n & 0x7F) as u8);
    out.extend_from_slice(body);
    out
}

#[test]
fn aac_strips_id3_and_keeps_frames() {
    let audio = [adts(b"FRAME-ONE"), adts(b"FRAME-TWO")].concat();
    let mut raw = id3(b"SECRET!!");
    raw.extend_from_slice(&audio);
    raw.extend_from_slice(b"TAG");
    raw.extend_from_slice(&[b'A'; 125]);
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "AAC");
    assert!(report.blocks >= 2);
    assert_eq!(clean, audio);
    let mpeg = [0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0];
    assert!(filtered(&mpeg).map(|(report, _)| report.format).ok() != Some("AAC"));
}

#[test]
fn sample_mp3_stays_mp3() {
    let bytes = include_str!("fixtures/sample.mp3.hex");
    let raw: Vec<u8> = bytes
        .lines()
        .flat_map(|line| {
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
        })
        .collect();
    let (report, _) = stable(&raw);
    assert_eq!(report.format, "MP3");
}

#[test]
fn jpeg_xl_frees_metadata_boxes() {
    let mut raw = vec![
        0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
    ];
    raw.extend(be_box(b"Exif", b"SecretEXIF"));
    let mut brob = b"xml ".to_vec();
    brob.extend_from_slice(b"SecretXML");
    raw.extend(be_box(b"brob", &brob));
    raw.extend(be_box(b"jxlc", b"CODE"));
    let code_at = raw.windows(4).position(|w| w == b"CODE").unwrap();
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "JXL");
    assert!(report.blocks >= 2);
    assert_eq!(clean.windows(4).position(|w| w == b"CODE"), Some(code_at));
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(clean.windows(4).any(|w| w == b"free"));
    let codestream = b"\xff\x0aBODY";
    let (bare, out) = stable(codestream);
    assert_eq!(bare.format, "JXL");
    assert_eq!(bare.blocks, 0);
    assert_eq!(out, codestream);
}

fn tiff_entry(buf: &mut [u8], at: usize, tag: u16, kind: u16, count: u32, value: u32) {
    buf[at..at + 2].copy_from_slice(&tag.to_le_bytes());
    buf[at + 2..at + 4].copy_from_slice(&kind.to_le_bytes());
    buf[at + 4..at + 8].copy_from_slice(&count.to_le_bytes());
    buf[at + 8..at + 12].copy_from_slice(&value.to_le_bytes());
}

fn tiff(dng: bool) -> Vec<u8> {
    let entries = if dng { 3 } else { 2 };
    let artist = b"Secret\0";
    let value_at = 8 + 2 + entries * 12 + 4;
    let mut raw = vec![0u8; value_at + artist.len()];
    raw[..4].copy_from_slice(b"II*\0");
    raw[4..8].copy_from_slice(&8u32.to_le_bytes());
    raw[8..10].copy_from_slice(&(entries as u16).to_le_bytes());
    tiff_entry(&mut raw, 10, 256, 3, 1, 64);
    tiff_entry(&mut raw, 22, 315, 2, artist.len() as u32, value_at as u32);
    if dng {
        tiff_entry(&mut raw, 34, 50706, 1, 4, 0x0000_0401);
    }
    raw[value_at..].copy_from_slice(artist);
    raw
}

#[test]
fn tiff_and_dng_zero_artist_and_keep_width() {
    let raw = tiff(false);
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "TIFF");
    assert!(report.blocks >= 1);
    assert_eq!(&clean[18..22], &64u32.to_le_bytes());
    assert!(clean[raw.len() - 7..].iter().all(|b| *b == 0));
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    let dng = tiff(true);
    let (report, clean) = stable(&dng);
    assert_eq!(report.format, "DNG");
    assert_eq!(&clean[42..46], &0x0000_0401u32.to_le_bytes());
}

fn font_checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 4 <= data.len() {
        sum = sum.wrapping_add(u32::from_be_bytes(data[i..i + 4].try_into().unwrap()));
        i += 4;
    }
    if i < data.len() {
        let mut tail = [0u8; 4];
        tail[..data.len() - i].copy_from_slice(&data[i..]);
        sum = sum.wrapping_add(u32::from_be_bytes(tail));
    }
    sum
}

fn name_table() -> Vec<u8> {
    let mut table = vec![0u8; 30];
    table[2..4].copy_from_slice(&2u16.to_be_bytes());
    table[4..6].copy_from_slice(&30u16.to_be_bytes());
    table[12..14].copy_from_slice(&1u16.to_be_bytes());
    table[14..16].copy_from_slice(&3u16.to_be_bytes());
    table[24..26].copy_from_slice(&9u16.to_be_bytes());
    table[26..28].copy_from_slice(&6u16.to_be_bytes());
    table[28..30].copy_from_slice(&3u16.to_be_bytes());
    table.extend_from_slice(b"FamSecret");
    table
}

#[test]
fn woff_blanks_designer_and_woff2_blanks_metadata_only() {
    let table = name_table();
    let sum = font_checksum(&table);
    let meta = b"SECRETMETA";
    let table_off = 64usize;
    let meta_off = table_off + table.len();
    let mut raw = vec![0u8; meta_off + meta.len()];
    raw[..4].copy_from_slice(b"wOFF");
    raw[4] = 0;
    raw[5] = 1;
    raw[12..14].copy_from_slice(&1u16.to_be_bytes());
    raw[16..20].copy_from_slice(&(table.len() as u32).to_be_bytes());
    raw[24..28].copy_from_slice(&(meta_off as u32).to_be_bytes());
    raw[28..32].copy_from_slice(&(meta.len() as u32).to_be_bytes());
    raw[32..36].copy_from_slice(&(meta.len() as u32).to_be_bytes());
    raw[44..48].copy_from_slice(b"name");
    raw[48..52].copy_from_slice(&(table_off as u32).to_be_bytes());
    raw[52..56].copy_from_slice(&(table.len() as u32).to_be_bytes());
    raw[56..60].copy_from_slice(&(table.len() as u32).to_be_bytes());
    raw[60..64].copy_from_slice(&sum.to_be_bytes());
    raw[table_off..table_off + table.len()].copy_from_slice(&table);
    raw[meta_off..].copy_from_slice(meta);
    let file_len = raw.len() as u32;
    raw[8..12].copy_from_slice(&file_len.to_be_bytes());
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "WOFF");
    assert!(report.blocks >= 1);
    assert!(clean.windows(3).any(|w| w == b"Fam"));
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(!clean.windows(6).any(|w| w == b"SECRETM"));

    let mut woff2 = vec![0u8; 48 + meta.len()];
    woff2[..4].copy_from_slice(b"wOF2");
    woff2[4..8].copy_from_slice(b"OTTO");
    woff2[28..32].copy_from_slice(&48u32.to_be_bytes());
    woff2[32..36].copy_from_slice(&(meta.len() as u32).to_be_bytes());
    woff2[36..40].copy_from_slice(&(meta.len() as u32).to_be_bytes());
    woff2[48..].copy_from_slice(meta);
    let file_len = woff2.len() as u32;
    woff2[8..12].copy_from_slice(&file_len.to_be_bytes());
    let (report, clean) = stable(&woff2);
    assert_eq!(report.format, "WOFF2");
    assert!(report.blocks >= 1);
    assert!(clean.windows(6).all(|w| w != b"SECRETM"));
    assert_eq!(&clean[..4], b"wOF2");
}

fn ebml_size(n: usize) -> Vec<u8> {
    if n < 0x7F {
        vec![0x80 | n as u8]
    } else {
        let v = 0x4000 | n;
        vec![(v >> 8) as u8, v as u8]
    }
}

fn em(id: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend(ebml_size(data.len()));
    out.extend_from_slice(data);
    out
}

fn matroska(doctype: &[u8], info_body: &[u8]) -> Vec<u8> {
    let ebml = em(&[0x1A, 0x45, 0xDF, 0xA3], &em(&[0x42, 0x82], doctype));
    let info = em(&[0x15, 0x49, 0xA9, 0x66], info_body);
    let cluster = em(&[0x1F, 0x43, 0xB6, 0x75], b"FRAME");
    let segment = em(&[0x18, 0x53, 0x80, 0x67], &[info, cluster].concat());
    [ebml, segment].concat()
}

#[test]
fn matroska_and_webm_blank_tags_and_keep_clusters() {
    let title = em(&[0x7B, 0xA9], b"Secret");
    let mux = em(&[0x4D, 0x80], b"libwebm");
    let writing = em(&[0x57, 0x41], b"me");
    let body = [title, mux, writing].concat();
    let raw = matroska(b"webm", &body);
    let frame_at = raw.windows(5).position(|w| w == b"FRAME").unwrap();
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "WebM");
    assert!(report.blocks >= 3);
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(!clean.windows(7).any(|w| w == b"libwebm"));
    assert_eq!(clean.windows(5).position(|w| w == b"FRAME"), Some(frame_at));
    let mkv = stable(&matroska(b"matroska", &em(&[0x7B, 0xA9], b"Secret")));
    assert_eq!(mkv.0.format, "MKV");

    let title = em(&[0x7B, 0xA9], b"Secret");
    let info_body = [em(&[0xBF], &[0, 0, 0, 0]), title.clone()].concat();
    let raw = matroska(b"matroska", &info_body);
    let (_, clean) = stable(&raw);
    let spaced = em(&[0x7B, 0xA9], b"      ");
    let expect = crc32fast::hash(&spaced).to_le_bytes();
    let at = clean.windows(2).position(|w| w == [0xBF, 0x84]).unwrap();
    assert_eq!(&clean[at + 2..at + 6], &expect);
}

fn full_box(kind: &[u8; 4], version: u8, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0];
    body.extend_from_slice(payload);
    be_box(kind, &body)
}

fn infe(id: u16, kind: &[u8; 4]) -> Vec<u8> {
    let mut payload = id.to_be_bytes().to_vec();
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(kind);
    payload.push(0);
    full_box(b"infe", 2, &payload)
}

fn heif(brand: &[u8; 4], bad_count: bool) -> Vec<u8> {
    let image = b"IMAGE!!!!";
    let exif = b"EXIFDATA!";
    let pitm = full_box(b"pitm", 0, &1u16.to_be_bytes());
    let mut entries = infe(1, b"hvc1");
    entries.extend(infe(2, b"Exif"));
    let mut listed = 2u16.to_be_bytes().to_vec();
    listed.extend(&entries);
    let iinf = full_box(b"iinf", 0, &listed);
    let mut iloc_body = vec![0x44, 0x00];
    iloc_body.extend_from_slice(&if bad_count { 5u16 } else { 2 }.to_be_bytes());
    for id in [1u16, 2] {
        iloc_body.extend_from_slice(&id.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u16.to_be_bytes()); // data_reference_index
        iloc_body.extend_from_slice(&1u16.to_be_bytes());
        iloc_body.extend_from_slice(&0u32.to_be_bytes());
        iloc_body.extend_from_slice(&9u32.to_be_bytes());
    }
    let iloc = full_box(b"iloc", 1, &iloc_body);
    let mut children = pitm.clone();
    children.extend(&iinf);
    children.extend(&iloc);
    let meta = full_box(b"meta", 0, &children);
    let mut brand_body = brand.to_vec();
    brand_body.extend_from_slice(&[0, 0, 0, 0]);
    brand_body.extend_from_slice(b"mif1");
    let mut raw = be_box(b"ftyp", &brand_body);
    raw.extend(be_box(b"udta", b"SecretUD"));
    let iloc_at = raw.len() + 12 + pitm.len() + iinf.len();
    raw.extend(&meta);
    let image_at = raw.len() + 8;
    raw.extend(be_box(
        b"mdat",
        &[image.as_slice(), exif.as_slice()].concat(),
    ));
    raw[iloc_at + 24..iloc_at + 28].copy_from_slice(&(image_at as u32).to_be_bytes());
    raw[iloc_at + 40..iloc_at + 44]
        .copy_from_slice(&((image_at + image.len()) as u32).to_be_bytes());
    raw
}

#[test]
fn heic_zeros_exif_item_and_keeps_the_image() {
    let raw = heif(b"heic", false);
    let image_at = raw.windows(9).position(|w| w == b"IMAGE!!!!").unwrap();
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "HEIC");
    assert!(report.blocks >= 2);
    assert_eq!(&clean[image_at..image_at + 9], b"IMAGE!!!!");
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(!clean.windows(4).any(|w| w == b"EXIF"));
    assert!(filtered(&heif(b"heic", true)).is_err());
    let mut brand = b"avif".to_vec();
    brand.extend_from_slice(&[0, 0, 0, 0]);
    brand.extend_from_slice(b"avif");
    let avif = [be_box(b"ftyp", &brand), be_box(b"mdat", b"IMAGE")].concat();
    let (report, clean) = stable(&avif);
    assert_eq!(report.format, "AVIF");
    assert_eq!(report.blocks, 0);
    assert_eq!(clean, avif);
}

#[test]
fn heif_checks_item_references_and_protects_image_ranges() {
    let raw = heif(b"avif", false);
    let base = raw.windows(4).position(|w| w == b"iloc").unwrap() - 4;
    let image = raw.windows(9).position(|w| w == b"IMAGE!!!!").unwrap() as u32;
    let (_, clean) = stable(&raw);
    assert!(clean.windows(9).any(|w| w == b"IMAGE!!!!"));
    assert!(!clean.windows(9).any(|w| w == b"EXIFDATA!"));
    for at in [0, image - 1, image, image + 4, image + 10, u32::MAX] {
        let mut bad = raw.clone();
        bad[base + 40..base + 44].copy_from_slice(&at.to_be_bytes());
        assert!(inspect(&mut Cursor::new(&bad)).is_err());
        assert!(filtered(&bad).is_err());
    }
    let mut external = raw.clone();
    external[base + 37] = 1;
    assert!(filtered(&external).is_err());
    let mut duplicate = raw;
    duplicate[base + 33] = 1;
    assert!(filtered(&duplicate).is_err());
}

#[test]
fn heif_location_versions_and_inline_data() {
    for version in [0, 1, 2] {
        let mut info = 2u16.to_be_bytes().to_vec();
        info.extend(infe(1, b"hvc1"));
        info.extend(infe(2, b"Exif"));
        let mut loc = vec![0x44, 0];
        let id = |n: u32| {
            if version < 2 {
                (n as u16).to_be_bytes().to_vec()
            } else {
                n.to_be_bytes().to_vec()
            }
        };
        loc.extend(id(2));
        let mut file = be_box(b"ftyp", b"heic\0\0\0\0mif1");
        let base = file.len() as u32 + 8;
        file.extend(be_box(b"mdat", b"IMAGEsecret"));
        for n in [1, 2] {
            loc.extend(id(n));
            let inline = n == 2 && version != 0;
            if version != 0 {
                loc.extend(u16::from(inline).to_be_bytes());
            }
            loc.extend([0, 0, 0, 1]);
            let offset = if inline {
                0
            } else if n == 1 {
                base
            } else {
                base + 5
            };
            loc.extend(offset.to_be_bytes());
            loc.extend((if n == 1 { 5u32 } else { 6u32 }).to_be_bytes());
        }
        let mut children = full_box(b"iinf", 0, &info);
        children.extend(full_box(b"iloc", version, &loc));
        if version != 0 {
            children.extend(be_box(b"idat", b"secret"));
        }
        file.extend(full_box(b"meta", 0, &children));
        let (report, clean) = stable(&file);
        assert_eq!(report.blocks, 1);
        let count = clean.windows(6).filter(|w| *w == b"secret").count();
        assert_eq!(count, usize::from(version != 0));
        assert!(clean.windows(5).any(|w| w == b"IMAGE"));
    }
}

fn pdf_bytes(author: bool, signed: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut content = Stream::new(dictionary! {}, b"BT (Hello) Tj ET".to_vec());
    content.allows_compression = false;
    let content_id = doc.add_object(content);
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "MediaBox" => vec![Object::Integer(0), Object::Integer(0), Object::Integer(200), Object::Integer(200)],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => Object::Integer(1),
        }),
    );
    let mut meta = Stream::new(
        dictionary! { "Type" => "Metadata", "Subtype" => "XML" },
        b"<x:xmpmeta>SecretXMP</x:xmpmeta>".to_vec(),
    );
    meta.allows_compression = false;
    let meta_id = doc.add_object(meta);
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "Metadata" => meta_id,
    });
    doc.trailer.set("Root", catalog_id);
    if author {
        let info_id = doc.add_object(dictionary! {
            "Author" => Object::string_literal("Secret"),
            "Creator" => Object::string_literal("Creator"),
            "Producer" => Object::string_literal("Producer"),
            "Title" => Object::string_literal(vec![0xfe, 0xff, 0, 84, 0, 0xe9]),
        });
        doc.trailer.set("Info", info_id);
    }
    if signed {
        doc.add_object(dictionary! {
            "Type" => "Sig",
            "ByteRange" => vec![Object::Integer(0), Object::Integer(1), Object::Integer(2), Object::Integer(3)],
        });
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn pdf_removes_info_and_xmp_and_keeps_page_text() {
    let raw = pdf_bytes(true, false);
    assert!(raw.windows(6).any(|w| w == b"Secret"));
    let (report, clean) = stable(&raw);
    assert_eq!(report.format, "PDF");
    assert!(report.rows.iter().any(|(k, v)| k == "Title" && v == "Té"));
    assert!(report.blocks >= 2);
    assert!(clean.windows(5).any(|w| w == b"Hello"));
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    let again = Document::load_mem(&clean).unwrap();
    assert!(again.trailer.get(b"Info").is_err());
    assert!(again.catalog().unwrap().get(b"Metadata").is_err());
    assert!(filtered(&pdf_bytes(true, true)).is_err());
    let mut bare = Document::with_version("1.4");
    let pages_id = bare.new_object_id();
    bare.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<Object>::new(),
            "Count" => Object::Integer(0),
        }),
    );
    let catalog_id = bare.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    bare.trailer.set("Root", catalog_id);
    let mut bytes = Vec::new();
    bare.save_to(&mut bytes).unwrap();
    let (report, clean) = stable(&bytes);
    assert_eq!(report.blocks, 0);
    assert_eq!(clean, bytes);
}

#[test]
fn pdf_info_and_catalog_metadata_are_independent() {
    use plain_clean::formats::{self, Category, Policy};
    for keep_xmp in [true, false] {
        let mut policy = Policy::default();
        policy.set(Category::Xmp, !keep_xmp);
        policy.set(Category::PdfInfo, keep_xmp);
        let mut out = Cursor::new(Vec::new());
        let report =
            formats::clean_with(&mut Cursor::new(pdf_bytes(true, false)), &mut out, policy)
                .unwrap();
        assert_eq!(report.blocks, 1);
        let bytes = out.into_inner();
        formats::verify(&mut Cursor::new(&bytes), &report).unwrap();
        let doc = Document::load_mem(&bytes).unwrap();
        assert_eq!(doc.trailer.has(b"Info"), !keep_xmp);
        assert_eq!(doc.catalog().unwrap().has(b"Metadata"), keep_xmp);
    }
}
