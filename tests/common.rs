// SPDX-License-Identifier: GPL-3.0-only
use flate2::write::DeflateEncoder;
use flate2::Compression;
use plain_clean::formats::{inspect, process, sniff};
use std::io::{BufReader, Cursor, Write};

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
    assert_eq!(preview.blocks, report.blocks, "{}", report.format);
    assert_eq!(preview.format, report.format);
    let (second, again) = filtered(&first).unwrap();
    assert_eq!(
        second.blocks, 0,
        "second pass still found {}",
        second.format
    );
    assert_eq!(second.format, report.format);
    assert_eq!(again, first);
    (preview, first)
}

fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    sniff(&mut Cursor::new(bytes)).unwrap()
}

fn font(magic: &[u8; 4]) -> Vec<u8> {
    let mut name = Vec::new();
    name.extend(&0u16.to_be_bytes());
    name.extend(&2u16.to_be_bytes());
    name.extend(&30u16.to_be_bytes());
    let mut record = |id: u16, len: u16, off: u16| {
        let mut row = vec![0u8; 12];
        row[6..8].copy_from_slice(&id.to_be_bytes());
        row[8..10].copy_from_slice(&len.to_be_bytes());
        row[10..12].copy_from_slice(&off.to_be_bytes());
        name.extend(row);
    };
    record(0, 8, 0);
    record(1, 6, 8);
    name.extend(b"Secret!!Family");
    let mut dir = Vec::new();
    dir.extend(magic);
    dir.extend(&2u16.to_be_bytes());
    dir.extend(&[0u8; 6]);
    let mut table = |tag: &[u8; 4], off: u32, len: u32| {
        dir.extend(tag);
        dir.extend(&[0u8; 4]);
        dir.extend(&off.to_be_bytes());
        dir.extend(&len.to_be_bytes());
    };
    table(b"head", 44, 54);
    table(b"name", 98, name.len() as u32);
    dir.extend_from_slice(&[0u8; 54]);
    dir.extend(name);
    dir
}

fn guid_obj(guid: &[u8; 16], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(guid);
    out.extend(&(24 + payload.len() as u64).to_le_bytes());
    out.extend(payload);
    out
}

fn asf(video: bool, audio: bool) -> Vec<u8> {
    const HEADER: [u8; 16] = [
        0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE,
        0x6C,
    ];
    const FILE_PROPS: [u8; 16] = [
        0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53,
        0x65,
    ];
    const STREAM: [u8; 16] = [
        0x91, 0x07, 0xDC, 0xB7, 0xB7, 0xA9, 0xCF, 0x11, 0x8E, 0xE6, 0x00, 0xC0, 0x0C, 0x20, 0x53,
        0x65,
    ];
    const CONTENT: [u8; 16] = [
        0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE,
        0x6C,
    ];
    const AUDIO: [u8; 16] = [
        0x40, 0x9E, 0x69, 0xF8, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44,
        0x2B,
    ];
    const VIDEO: [u8; 16] = [
        0xC0, 0xEF, 0x19, 0xBC, 0x4D, 0x5B, 0xCF, 0x11, 0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44,
        0x2B,
    ];
    let mut props = vec![0u8; 80];
    props[24..32].fill(0x22);
    let mut description = vec![0u8; 10];
    description[..2].copy_from_slice(&8u16.to_le_bytes());
    description.extend(b"Secret!!");
    let mut stream = vec![0u8; 54];
    if video {
        stream[..16].copy_from_slice(&VIDEO);
    } else if audio {
        stream[..16].copy_from_slice(&AUDIO);
    }
    let mut objects = Vec::new();
    objects.extend(guid_obj(&FILE_PROPS, &props));
    objects.extend(guid_obj(&CONTENT, &description));
    objects.extend(guid_obj(&STREAM, &stream));
    let mut file = Vec::new();
    file.extend(HEADER);
    file.extend(&(30 + objects.len() as u64).to_le_bytes());
    file.extend(&3u32.to_le_bytes());
    file.extend(&[1, 2]);
    file.extend(objects);
    file.extend(b"FRAME");
    file
}

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(id);
    out.extend(&(data.len() as u32).to_be_bytes());
    out.extend(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn djvu() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(b"DJVU");
    body.extend(chunk(b"ANTa", b"(Author \"Secret\")"));
    body.extend(chunk(b"ANTz", b"Secret!!"));
    body.extend(chunk(b"INFO", b"PAGE"));
    let mut file = Vec::new();
    file.extend(b"AT&TFORM");
    file.extend(&(body.len() as u32).to_be_bytes());
    file.extend(body);
    file
}

fn raw_files() -> Vec<u8> {
    vec![0x01, 0x05, 0x01, 0x14, 0x01, 0xFF, 0x00, 0x00]
}

fn sevenz(payload: &[u8], packed: &[u8], next: &[u8]) -> Vec<u8> {
    let offset = (payload.len() + packed.len()) as u64;
    let mut file = vec![0u8; 32 + payload.len() + packed.len() + next.len()];
    file[..6].copy_from_slice(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]);
    file[7] = 4;
    file[12..20].copy_from_slice(&offset.to_le_bytes());
    file[20..28].copy_from_slice(&(next.len() as u64).to_le_bytes());
    let start = 32 + payload.len();
    file[32..start].copy_from_slice(payload);
    file[start..start + packed.len()].copy_from_slice(packed);
    file[start + packed.len()..].copy_from_slice(next);
    let hcrc = crc32fast::hash(next);
    file[28..32].copy_from_slice(&hcrc.to_le_bytes());
    let sum = crc32fast::hash(&file[12..32]);
    file[8..12].copy_from_slice(&sum.to_le_bytes());
    file
}

fn num(value: u64) -> Vec<u8> {
    assert!(value < 0x80);
    vec![value as u8]
}

fn encoded_header(
    pack_pos: u64,
    pack_size: u64,
    coder: &[u8],
    props: &[u8],
    unpack: u64,
) -> Vec<u8> {
    let mut out = vec![0x17, 0x06];
    out.extend(num(pack_pos));
    out.extend(num(1));
    out.push(0x09);
    out.extend(num(pack_size));
    out.push(0x00);
    out.push(0x07);
    out.push(0x0B);
    out.extend(num(1));
    out.push(0x00);
    out.push(0x01);
    let flags = coder.len() as u8 | if props.is_empty() { 0 } else { 0x20 };
    out.push(flags);
    out.extend(coder);
    if !props.is_empty() {
        out.extend(num(props.len() as u64));
        out.extend(props);
    }
    out.push(0x0C);
    out.extend(num(unpack));
    out.push(0x00);
    out.push(0x00);
    out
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

fn message() -> Vec<u8> {
    let mut file = vec![0u8; 512 * 5];
    file[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    put_u16(&mut file, 0x18, 0x003E);
    put_u16(&mut file, 0x1A, 3);
    put_u16(&mut file, 0x1C, 0xFFFE);
    put_u16(&mut file, 0x1E, 9);
    put_u16(&mut file, 0x20, 6);
    put_u32(&mut file, 0x2C, 1);
    put_u32(&mut file, 0x30, 1);
    put_u32(&mut file, 0x38, 4096);
    put_u32(&mut file, 0x3C, 2);
    put_u32(&mut file, 0x40, 1);
    put_u32(&mut file, 0x44, 0xFFFF_FFFE);
    for i in 0..109 {
        put_u32(
            &mut file,
            0x4C + i * 4,
            if i == 0 { 0 } else { 0xFFFF_FFFF },
        );
    }
    for i in 0..128 {
        let value = [0xFFFF_FFFD, 0xFFFF_FFFE, 0xFFFF_FFFE, 0xFFFF_FFFE]
            .get(i)
            .copied()
            .unwrap_or(0xFFFF_FFFF);
        put_u32(&mut file, 512 + i * 4, value);
    }
    ole_entry(&mut file[1024..1152], "Root Entry", 5, 3, 192);
    ole_entry(&mut file[1152..1280], "__properties_version1.0", 2, 0, 48);
    ole_entry(&mut file[1280..1408], "__substg1.0_0C1A001F", 2, 1, 8);
    ole_entry(&mut file[1408..1536], "__substg1.0_1000001F", 2, 2, 8);
    for i in 0..3 {
        put_u32(&mut file, 1536 + i * 4, 0xFFFF_FFFE);
    }
    file[2048 + 32..2048 + 34].copy_from_slice(&0x0040u16.to_le_bytes());
    file[2048 + 34..2048 + 36].copy_from_slice(&0x0039u16.to_le_bytes());
    file[2048 + 40..2048 + 48].fill(0x11);
    file[2048 + 64..2048 + 72].copy_from_slice(b"Secret!!");
    file[2048 + 128..2048 + 136].copy_from_slice(b"BODYDATA");
    file
}

fn be_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = (8 + payload.len() as u32).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(payload);
    out
}

fn bmff(brand: &[u8; 4], extra: &[&[u8; 4]]) -> Vec<u8> {
    let mut payload = brand.to_vec();
    payload.extend_from_slice(&[0, 0, 0, 0]);
    for brand in extra {
        payload.extend_from_slice(*brand);
    }
    let mut mvhd = vec![0u8; 100];
    mvhd[4..8].copy_from_slice(&0x0102_0304u32.to_be_bytes());
    [
        be_box(b"ftyp", &payload),
        be_box(b"moov", &be_box(b"mvhd", &mvhd)),
        be_box(b"mdat", b"FRAME"),
    ]
    .concat()
}

fn when() -> zip::DateTime {
    zip::DateTime::from_date_and_time(2020, 1, 2, 3, 4, 6).unwrap()
}

fn package(files: &[(&str, &[u8])], label: &str) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        zip.start_file(
            *name,
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .last_modified_time(when()),
        )
        .unwrap();
        zip.write_all(data).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let (report, clean) = stable(&bytes);
    assert_eq!(report.format, label);
    assert!(report.blocks > 0, "{label}");
    clean
}

#[test]
fn fonts_blank_copyright_and_keep_the_family() {
    for (magic, label) in [(b"\0\x01\0\0", "TTF"), (b"OTTO", "OTF")] {
        let (report, clean) = stable(&font(magic));
        assert_eq!(report.format, label);
        assert!(report.blocks >= 1);
        assert!(!clean.windows(8).any(|w| w == b"Secret!!"));
        assert!(clean.windows(6).any(|w| w == b"Family"));
    }
}

#[test]
fn asf_labels_audio_and_video_and_keeps_frames() {
    for (bytes, label) in [
        (asf(false, true), "WMA"),
        (asf(true, false), "WMV"),
        (asf(false, false), "ASF"),
    ] {
        let (report, clean) = stable(&bytes);
        assert_eq!(report.format, label);
        assert!(report.blocks >= 2);
        assert!(!clean.windows(8).any(|w| w == b"Secret!!"));
        assert!(!clean.windows(8).any(|w| w == [0x22; 8]));
        assert!(clean.windows(5).any(|w| w == b"FRAME"));
    }
}

#[test]
fn stl_names_are_removed_and_facets_stay() {
    let ascii = b"solid Secret\nfacet normal 0 0 0\nendfacet\nendsolid Secret\n";
    let (report, clean) = stable(ascii);
    assert_eq!(report.format, "STL");
    assert!(report.blocks >= 2);
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(clean.windows(5).any(|w| w == b"facet"));
    let mut binary = vec![0u8; 84 + 50];
    binary[..8].copy_from_slice(b"Secret!!");
    binary[80..84].copy_from_slice(&1u32.to_le_bytes());
    binary[84..90].copy_from_slice(b"KEEP!!");
    let (report, clean) = stable(&binary);
    assert_eq!(report.format, "STL");
    assert_eq!(report.blocks, 1);
    assert_eq!(&clean[..80], &[0; 80]);
    assert_eq!(&clean[80..84], &1u32.to_le_bytes());
    assert_eq!(&clean[84..90], b"KEEP!!");
}

#[test]
fn djvu_blanks_plain_annotations_and_keeps_bzz() {
    let (report, clean) = stable(&djvu());
    assert_eq!(report.format, "DjVu");
    assert_eq!(report.blocks, 1);
    let spaced = b"(Author \"      \")";
    assert!(clean.windows(spaced.len()).any(|w| w == spaced));
    assert!(clean.windows(8).any(|w| w == b"Secret!!"));
    assert!(clean.windows(4).any(|w| w == b"PAGE"));
}

#[test]
fn sevenz_drops_times_and_keeps_the_packed_prefix() {
    let header = raw_files();
    let plain = sevenz(b"KEEPME!!", b"", &header);
    let (report, clean) = stable(&plain);
    assert_eq!(report.format, "7z");
    assert_eq!(report.blocks, 1);
    assert!(clean.windows(8).any(|w| w == b"KEEPME!!"));
    assert_eq!(&clean[clean.len() - 5..], &[0x01, 0x05, 0x01, 0x00, 0x00]);
    let copy = encoded_header(8, header.len() as u64, &[0x00], b"", header.len() as u64);
    let copied = sevenz(b"KEEPME!!", &header, &copy);
    let (report, clean) = stable(&copied);
    assert_eq!(report.blocks, 1, "{:?}", report.rows);
    assert!(clean.windows(8).any(|w| w == b"KEEPME!!"));
    assert_eq!(&clean[clean.len() - 5..], &[0x01, 0x05, 0x01, 0x00, 0x00]);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&header).unwrap();
    let deflated = encoder.finish().unwrap();
    let encoded = encoded_header(
        8,
        deflated.len() as u64,
        &[0x04, 0x01, 0x08],
        b"",
        header.len() as u64,
    );
    let deflated_file = sevenz(b"KEEPME!!", &deflated, &encoded);
    let (report, clean) = stable(&deflated_file);
    assert!(report.blocks >= 1);
    assert!(clean.windows(8).any(|w| w == b"KEEPME!!"));
    let mut lzma = Vec::new();
    lzma_rs::lzma_compress(&mut Cursor::new(header.clone()), &mut lzma).unwrap();
    let props = lzma[..5].to_vec();
    let packed = lzma[13..].to_vec();
    let encoded = encoded_header(
        8,
        packed.len() as u64,
        &[0x03, 0x01, 0x01],
        &props,
        header.len() as u64,
    );
    let lzma_file = sevenz(b"KEEPME!!", &packed, &encoded);
    let (report, clean) = stable(&lzma_file);
    assert!(report.blocks >= 1);
    assert!(clean.windows(8).any(|w| w == b"KEEPME!!"));
    assert_eq!(&clean[clean.len() - 5..], &[0x01, 0x05, 0x01, 0x00, 0x00]);
}

#[test]
fn outlook_clears_sender_and_keeps_the_body() {
    let (report, clean) = stable(&message());
    assert_eq!(report.format, "MSG");
    assert!(report.blocks >= 3);
    assert!(!clean.windows(8).any(|w| w == b"Secret!!"));
    assert!(clean.windows(8).any(|w| w == b"BODYDATA"));
    assert_eq!(&clean[2048 + 40..2048 + 48], &[0; 8]);
}

#[test]
fn kml_and_kmz_clear_author_and_keep_the_placemark() {
    let kml = br#"<?xml version="1.0"?><kml><Document><atom:author><atom:name>Secret</atom:name></atom:author><atom:link href="https://secret.example/me"/><Placemark><name>Keep</name><TimeStamp><when>2020-01-01T00:00:00Z</when></TimeStamp></Placemark></Document></kml>"#;
    let (report, clean) = stable(kml);
    assert_eq!(report.format, "KML");
    assert!(report.blocks >= 2);
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(!clean.windows(6).any(|w| w == b"secret"));
    assert!(clean.windows(4).any(|w| w == b"Keep"));
    assert!(clean.windows(20).any(|w| w == b"2020-01-01T00:00:00Z"));
    let kmz = package(&[("doc.kml", kml)], "KMZ");
    assert!(!kmz.windows(6).any(|w| w == b"Secret"));
    assert!(kmz.windows(4).any(|w| w == b"Keep"));
    assert!(kmz.windows(20).any(|w| w == b"2020-01-01T00:00:00Z"));
}

#[test]
fn models_and_iwork_clear_package_metadata() {
    let model = br#"<?xml version="1.0"?><model><metadata name="Title">Keep</metadata><metadata name="Author">Secret</metadata><mesh>TRIANGLE</mesh></model>"#;
    let clean = package(
        &[
            ("[Content_Types].xml", b"<Types></Types>" as &[u8]),
            ("3D/3dmodel.model", model),
        ],
        "3MF",
    );
    assert!(!clean.windows(6).any(|w| w == b"Secret"));
    assert!(clean.windows(4).any(|w| w == b"Keep"));
    assert!(clean.windows(8).any(|w| w == b"TRIANGLE"));
    let plist = br#"<?xml version="1.0"?><plist><dict><key>Author</key><string>Secret</string><key>Title</key><string>Keep</string></dict></plist>"#;
    for (files, label) in [
        (
            vec![
                ("Index/Document.iwa", &b"PROTODATA"[..]),
                ("Metadata/Properties.plist", &plist[..]),
                ("Index.zip", b"NESTED!!"),
            ],
            "Pages",
        ),
        (
            vec![
                ("Index/CalculationEngine.iwa", &b"PROTODATA"[..]),
                ("Metadata/Properties.plist", &plist[..]),
            ],
            "Numbers",
        ),
        (
            vec![
                ("Index/Slide-1.iwa", &b"PROTODATA"[..]),
                ("Metadata/Properties.plist", &plist[..]),
            ],
            "Keynote",
        ),
    ] {
        let clean = package(&files, label);
        assert!(!clean.windows(6).any(|w| w == b"Secret"), "{label}");
        assert!(clean.windows(4).any(|w| w == b"Keep"), "{label}");
        assert!(clean.windows(9).any(|w| w == b"PROTODATA"), "{label}");
    }
    let pages = package(
        &[
            ("Index/Document.iwa", b"PROTODATA"),
            ("Metadata/Properties.plist", plist),
            ("Index.zip", b"NESTED!!"),
        ],
        "Pages",
    );
    assert!(pages.windows(8).any(|w| w == b"NESTED!!"));
}

#[test]
fn srt_drops_identity_notes_and_keeps_cue_times() {
    let text = b"# created by Secret\n1\n00:00:01,000 --> 00:00:02,000\ncreated by Secret Tool\n\n2\n00:00:03,000 --> 00:00:04,000\nHello\n";
    let (report, clean) = stable(text);
    assert_eq!(report.format, "SRT");
    assert!(report.blocks >= 2);
    let text = String::from_utf8(clean).unwrap();
    assert_eq!(text, "2\n00:00:03,000 --> 00:00:04,000\nHello\n");
    assert!(!text.contains("Secret"));
}

#[test]
fn rar_phone_video_are_refused_and_mp4_still_cleans() {
    assert_eq!(kind_of(b"Rar!\x1a\x07\x00"), Some("RAR"));
    assert_eq!(kind_of(b"Rar!\x1a\x07\x01\x00"), Some("RAR"));
    assert!(filtered(b"Rar!\x1a\x07\x00rest").is_err());
    assert!(filtered(b"Rar!\x1a\x07\x01\x00rest").is_err());
    assert_eq!(kind_of(&bmff(b"3gp4", &[b"3gp4"])), Some("3GP"));
    assert!(filtered(&bmff(b"3gp4", &[b"3gp4"])).is_err());
    assert_eq!(kind_of(&bmff(b"M4V ", &[b"mp42"])), Some("M4V"));
    assert!(filtered(&bmff(b"M4V ", &[b"mp42"])).is_err());
    let (report, clean) = stable(&bmff(b"isom", &[b"mp42"]));
    assert_eq!(report.format, "MP4");
    assert!(clean.windows(5).any(|w| w == b"FRAME"));
}

#[test]
fn sevenz_rejects_overflow_and_header_size_mismatches() {
    let mut bad = vec![1, 5, 1, 0x12, 0xff];
    bad.extend_from_slice(&u64::MAX.to_le_bytes());
    assert!(filtered(&sevenz(b"", b"", &bad)).is_err());
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw_files()).unwrap();
    let packed = encoder.finish().unwrap();
    let head = encoded_header(0, packed.len() as u64, &[4, 1, 8], b"", 1);
    assert!(filtered(&sevenz(b"", &packed, &head)).is_err());
    let head = encoded_header(0, 1, &[3, 1, 1], &[0x5d, 0xff, 0xff, 0xff, 0xff], 16);
    assert!(filtered(&sevenz(b"", b"A", &head)).is_err());
}

#[test]
fn sevenz_lzma2_headers_must_fit_their_declared_output() {
    let raw = raw_files();
    let mut packed = vec![1, 0, (raw.len() - 1) as u8];
    packed.extend_from_slice(&raw);
    packed.push(0);
    let wrap = |size| {
        sevenz(
            b"",
            &packed,
            &encoded_header(0, packed.len() as u64, &[0x21], &[16], size),
        )
    };
    let (report, _) = stable(&wrap(raw.len() as u64));
    assert_eq!(report.blocks, 1);
    assert!(filtered(&wrap(1)).is_err());
    assert!(filtered(&wrap(raw.len() as u64 + 1)).is_err());
}
