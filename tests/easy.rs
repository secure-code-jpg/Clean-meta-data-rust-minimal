// SPDX-License-Identifier: GPL-3.0-only
use plain_clean::formats::{inspect, process};
use std::io::{BufReader, Cursor};

fn hex(s: &str) -> Vec<u8> {
    s.lines()
        .flat_map(|line| {
            (0..line.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&line[i..i + 2], 16).unwrap())
        })
        .collect()
}

fn fixture(name: &str) -> Vec<u8> {
    match name {
        "image.png" => hex(include_str!("fixtures/image.png.hex")),
        other => panic!("unknown fixture {other}"),
    }
}

fn filtered(bytes: &[u8]) -> std::io::Result<(plain_clean::formats::Report, Vec<u8>)> {
    let mut input = BufReader::with_capacity(7, Cursor::new(bytes));
    let mut out = Cursor::new(Vec::new());
    let report = process(&mut input, &mut out, false)?;
    Ok((report, out.into_inner()))
}

fn verify(bytes: &[u8], expected: &[u8]) -> plain_clean::formats::Report {
    let mut peek = Cursor::new(bytes);
    let preview = inspect(&mut peek).unwrap();
    let (report, first) = filtered(bytes).unwrap();
    plain_clean::formats::verify(&mut Cursor::new(&first), &report).unwrap();
    assert_eq!(first, expected, "payload changed");
    assert_eq!(preview.blocks, report.blocks);
    assert!(report.blocks > 0, "expected metadata in {}", report.format);
    let (second, again) = filtered(&first).unwrap();
    assert_eq!(
        second.blocks, 0,
        "second pass still found {}",
        second.format
    );
    assert_eq!(again, first);
    preview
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

fn png_chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_be_bytes().to_vec();
    v.extend_from_slice(name);
    v.extend_from_slice(body);
    let mut hashed = name.to_vec();
    hashed.extend_from_slice(body);
    v.extend_from_slice(&crc32(&hashed).to_be_bytes());
    v
}

#[test]
fn gzip_strips_name_and_time_without_touching_deflate() {
    let original = hex("1f8b0808d202964902ff7365637265742e74787400cb48cdc9c9070086a6103605000000");
    let expected = hex("1f8b08000000000002ffcb48cdc9c9070086a6103605000000");
    let report = verify(&original, &expected);
    assert!(report.rows.iter().any(|(_, v)| v.contains("secret.txt")));
    let mut broken = original.clone();
    broken[2] = 0;
    assert!(filtered(&broken).is_err());
}

#[test]
fn gzip_refuses_multiple_members_and_corrupt_trailers() {
    let first = hex("1f8b08000000000002ffcb48cdc9c9070086a6103605000000");
    let named = hex("1f8b0808d202964902ff7365637265742e74787400cb48cdc9c9070086a6103605000000");
    let joined = [first.clone(), named.clone()].concat();
    let mut damaged = named;
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    for bytes in [joined, damaged, [first, vec![0]].concat()] {
        assert!(inspect(&mut Cursor::new(&bytes)).is_err());
        let mut out = Cursor::new(Vec::new());
        assert!(process(&mut Cursor::new(&bytes), &mut out, false).is_err());
        assert!(out.into_inner().is_empty());
    }
}

#[test]
fn bmp_drops_resolution_and_trailing_bytes() {
    let mut dib = vec![0u8; 40];
    dib[..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&1i32.to_le_bytes());
    dib[8..12].copy_from_slice(&1i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&24u16.to_le_bytes());
    dib[24..28].copy_from_slice(&1000u32.to_le_bytes());
    dib[28..32].copy_from_slice(&1000u32.to_le_bytes());
    let mut clean_dib = dib.clone();
    clean_dib[24..32].fill(0);
    let pixel = [9u8, 8, 7, 0];
    let off = 54u32;
    let mut tagged = Vec::new();
    tagged.extend_from_slice(b"BM");
    tagged.extend_from_slice(&(off + 8).to_le_bytes());
    tagged.extend_from_slice(&[0; 4]);
    tagged.extend_from_slice(&off.to_le_bytes());
    tagged.extend_from_slice(&dib);
    tagged.extend_from_slice(&pixel);
    tagged.extend_from_slice(b"META");
    let mut expected = Vec::new();
    expected.extend_from_slice(b"BM");
    expected.extend_from_slice(&(off + 4).to_le_bytes());
    expected.extend_from_slice(&[0; 4]);
    expected.extend_from_slice(&off.to_le_bytes());
    expected.extend_from_slice(&clean_dib);
    expected.extend_from_slice(&pixel);
    let report = verify(&tagged, &expected);
    assert!(report.rows.iter().any(|(k, _)| k == "Pixels per meter"));
    tagged[30] = 1;
    assert!(filtered(&tagged).is_err());
}

#[test]
fn ico_cleans_embedded_png_and_keeps_the_directory() {
    let png = fixture("image.png");
    let mut tagged_png = png.clone();
    tagged_png.splice(33..33, png_chunk(b"tEXt", b"Author\0Person"));
    let wrap = |image: &[u8]| {
        let mut ico = vec![0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&(image.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(image);
        ico
    };
    let report = verify(&wrap(&tagged_png), &wrap(&png));
    assert_eq!(report.format, "ICO");
    assert!(report.blocks >= 1);
}

#[test]
fn tga_removes_identifier_and_extension_but_keeps_the_footer() {
    let mut head = [0u8; 18];
    head[0] = 4;
    head[2] = 2;
    head[12..14].copy_from_slice(&1u16.to_le_bytes());
    head[14..16].copy_from_slice(&1u16.to_le_bytes());
    head[16] = 24;
    let mut tagged = head.to_vec();
    tagged.extend_from_slice(b"NAME");
    tagged.extend_from_slice(&[1, 2, 3]);
    tagged.extend_from_slice(b"SECRET!!");
    let mut footer = [0u8; 26];
    footer[..4].copy_from_slice(&25u32.to_le_bytes());
    footer[8..].copy_from_slice(b"TRUEVISION-XFILE.\0");
    tagged.extend_from_slice(&footer);
    head[0] = 0;
    let mut expected = head.to_vec();
    expected.extend_from_slice(&[1, 2, 3]);
    footer[..8].fill(0);
    expected.extend_from_slice(&footer);
    let report = verify(&tagged, &expected);
    assert_eq!(report.format, "TGA");
    assert!(report.rows.iter().any(|(_, v)| v.contains("NAME")));
}

#[test]
fn svg_html_and_rtf_keep_the_visible_bytes() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" inkscape:version="1"><metadata>secret</metadata><!-- c --><rect width="1" height="1"/></svg>"#;
    let clean_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1"/></svg>"#;
    verify(svg, clean_svg);
    let html = b"<!DOCTYPE html><html><head><meta name=\"generator\" content=\"Secret\"><meta charset=\"utf-8\"><!-- note --><title>T</title></head><body>Hi</body></html>";
    let clean_html = b"<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>T</title></head><body>Hi</body></html>";
    verify(html, clean_html);
    let rtf = br#"{\rtf1\ansi{\info{\author Secret}}Hi}"#;
    verify(rtf, br#"{\rtf1\ansiHi}"#);
    assert!(filtered(b"<!DOCTYPE html><html><!--").is_err());
    assert!(filtered(br#"{\rtf1\ansi{\info Secret}"#).is_err());
}

#[test]
fn midi_drops_text_and_keeps_the_note() {
    let mut file = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0f".to_vec();
    file.extend_from_slice(&[0x00, 0xff, 0x01, 0x03, b'A', b'B', b'C']);
    file.extend_from_slice(&[0x00, 0x90, 0x3c, 0x40, 0x00, 0xff, 0x2f, 0x00]);
    let mut expected = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x08".to_vec();
    expected.extend_from_slice(&[0x00, 0x90, 0x3c, 0x40, 0x00, 0xff, 0x2f, 0x00]);
    let report = verify(&file, &expected);
    assert!(report.rows.iter().any(|(_, v)| v.contains("ABC")));
}

#[test]
fn email_strips_transport_headers_only() {
    let original = b"Received: spy\r\nFrom: a@b\r\nSubject: Hi\r\nX-Mailer: Tool\r\n\r\nBody\r\n";
    let expected = b"From: a@b\r\nSubject: Hi\r\n\r\nBody\r\n";
    let report = verify(original, expected);
    assert_eq!(report.format, "EML");
    assert!(report
        .rows
        .iter()
        .any(|(k, _)| k == "Received" || k == "X-Mailer"));
}

fn tar_sum(header: &[u8; 512]) -> u32 {
    header.iter().enumerate().fold(0, |total, (i, &b)| {
        total + u32::from(if (148..156).contains(&i) { b' ' } else { b })
    })
}

fn seal(header: &mut [u8; 512]) {
    let text = format!("{:06o}\0 ", tar_sum(header));
    header[148..156].copy_from_slice(text.as_bytes());
}

#[test]
fn tar_clears_owner_fields_and_keeps_the_file_bytes() {
    let mut header = [0u8; 512];
    header[..2].copy_from_slice(b"hi");
    header[100..108].copy_from_slice(b"0000644\0");
    header[108..116].copy_from_slice(b"0001750\0");
    header[116..124].copy_from_slice(b"0001750\0");
    header[124..136].copy_from_slice(b"00000000002\0");
    header[136..148].copy_from_slice(b"00000000012\0");
    header[156] = b'0';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    header[265..270].copy_from_slice(b"alice");
    seal(&mut header);
    let mut file = header.to_vec();
    file.extend_from_slice(b"hi");
    file.extend_from_slice(&[0; 510]);
    file.extend_from_slice(&[0; 1024]);
    let (report, out) = filtered(&file).unwrap();
    assert!(report.blocks > 0);
    assert_eq!(&out[512..514], b"hi");
    assert!(out[265..297].iter().all(|&b| b == 0));
    assert_eq!(&out[136..148], b"00000000000\0");
    let (again, second) = filtered(&out).unwrap();
    assert_eq!(again.blocks, 0);
    assert_eq!(second, out);
    file[148] ^= 1;
    assert!(filtered(&file).is_err());
}

#[test]
fn tar_rejects_overflowing_pax_length_after_valid_record() {
    let body = format!("8 uid=1\n{} x=y\n", usize::MAX);
    let mut header = [0u8; 512];
    header[..3].copy_from_slice(b"pax");
    header[100..108].copy_from_slice(b"0000644\0");
    let size = format!("{:011o}\0", body.len());
    header[124..136].copy_from_slice(size.as_bytes());
    header[156] = b'x';
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    seal(&mut header);
    let mut bytes = header.to_vec();
    bytes.extend_from_slice(body.as_bytes());
    bytes.resize(1024 + 1024, 0);
    assert!(inspect(&mut Cursor::new(&bytes)).is_err());
    assert!(filtered(&bytes).is_err());
}

#[test]
fn overlapping_icon_entries_cannot_exceed_the_total_budget() {
    let mut icon = vec![0, 0, 1, 0, 0, 1];
    let offset = 6 + 256 * 16;
    let len = 32768;
    for _ in 0..256 {
        icon.extend_from_slice(&[1, 1, 0, 0, 1, 0, 1, 0]);
        icon.extend_from_slice(&(len as u32).to_le_bytes());
        icon.extend_from_slice(&(offset as u32).to_le_bytes());
    }
    icon.resize(offset + len, 0);
    assert!(inspect(&mut Cursor::new(&icon)).is_err());
}
