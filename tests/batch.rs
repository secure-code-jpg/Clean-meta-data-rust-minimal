// SPDX-License-Identifier: GPL-3.0-only
use flate2::write::ZlibEncoder;
use flate2::Compression;
use plain_clean::formats::{inspect, process};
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

fn tiff(kind: &str) -> Vec<u8> {
    let mut out = Vec::new();
    match kind {
        "CR2" => {
            out.extend_from_slice(b"II");
            out.extend_from_slice(&[42, 0]);
            out.extend_from_slice(&16u32.to_le_bytes());
            out.extend_from_slice(b"CR");
            out.extend_from_slice(&[0; 6]);
        }
        "ORF" => {
            out.extend_from_slice(b"IIRO");
            out.extend_from_slice(&8u32.to_le_bytes());
        }
        "RW2" => {
            out.extend_from_slice(b"IIU\0");
            out.extend_from_slice(&8u32.to_le_bytes());
        }
        _ => {
            out.extend_from_slice(b"II");
            out.extend_from_slice(&[42, 0]);
            out.extend_from_slice(&8u32.to_le_bytes());
        }
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&315u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(b"Ada\0");
    out.extend_from_slice(&0u32.to_le_bytes());
    match kind {
        "NEF" => out.extend_from_slice(b"NIKON"),
        "ARW" => out.extend_from_slice(b"SONY"),
        "PEF" => out.extend_from_slice(b"PENTAX"),
        "SRW" => out.extend_from_slice(b"SAMSUNG"),
        _ => {}
    }
    out.extend_from_slice(b"PIXELS");
    out
}

#[test]
fn camera_raw_labels_keep_pixels() {
    for kind in ["TIFF", "CR2", "NEF", "ARW", "ORF", "RW2", "PEF", "SRW"] {
        let (report, clean) = stable(&tiff(kind));
        assert_eq!(report.format, kind);
        assert_eq!(report.blocks, 1);
        assert!(!clean.windows(4).any(|w| w == b"Ada\0"));
        assert!(clean.windows(6).any(|w| w == b"PIXELS"));
        if kind == "CR2" {
            assert_eq!(&clean[8..10], b"CR");
        }
    }
}

fn psd(version: u16) -> Vec<u8> {
    let mut out = b"8BPS".to_vec();
    out.extend_from_slice(&version.to_be_bytes());
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&8u16.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    let mut resources = b"8BIM".to_vec();
    resources.extend_from_slice(&1028u16.to_be_bytes());
    resources.extend_from_slice(&[0, 0]);
    resources.extend_from_slice(&9u32.to_be_bytes());
    resources.extend_from_slice(b"IPTCDATA!");
    resources.push(0);
    out.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    out.extend_from_slice(&resources);
    out.extend_from_slice(b"PIXELS");
    out
}

#[test]
fn photoshop_and_xcf_zero_metadata_in_place() {
    for version in [1u16, 2] {
        let (report, clean) = stable(&psd(version));
        assert_eq!(report.format, if version == 2 { "PSB" } else { "PSD" });
        assert!(report.blocks >= 1);
        assert!(!clean.windows(9).any(|w| w == b"IPTCDATA!"));
        assert!(clean.windows(6).any(|w| w == b"PIXELS"));
        assert_eq!(clean.len(), psd(version).len());
    }
    let mut xcf = b"gimp xcf file\0".to_vec();
    xcf.extend_from_slice(&1u32.to_be_bytes());
    xcf.extend_from_slice(&1u32.to_be_bytes());
    xcf.extend_from_slice(&0u32.to_be_bytes());
    xcf.extend_from_slice(&21u32.to_be_bytes());
    xcf.extend_from_slice(&8u32.to_be_bytes());
    xcf.extend_from_slice(b"PARASITE");
    xcf.extend_from_slice(&0u32.to_be_bytes());
    xcf.extend_from_slice(&0u32.to_be_bytes());
    xcf.extend_from_slice(b"PIXELS");
    let (report, clean) = stable(&xcf);
    assert_eq!(report.format, "XCF");
    assert_eq!(report.blocks, 1);
    assert!(!clean.windows(8).any(|w| w == b"PARASITE"));
    assert!(clean.windows(6).any(|w| w == b"PIXELS"));
    assert_eq!(clean.len(), xcf.len());
}

#[test]
fn radiance_pfm_and_x_bitmaps_drop_comments() {
    let hdr = b"#?RADIANCE\nSOFTWARE=secret\n# note\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\nPIXEL";
    let (report, clean) = stable(hdr);
    assert_eq!(report.format, "HDR");
    assert!(report.blocks >= 2);
    let text = String::from_utf8(clean).unwrap();
    assert!(text.contains("FORMAT=32-bit_rle_rgbe\n"));
    assert!(text.contains("-Y 1 +X 1\nPIXEL"));
    assert!(!text.contains("secret") && !text.contains("# note"));

    let pfm = b"PF\n# hidden\n1 1\n1.0\nDATA";
    let (report, clean) = stable(pfm);
    assert_eq!(report.format, "PFM");
    assert_eq!(report.blocks, 1);
    assert_eq!(clean, b"PF\n1 1\n1.0\nDATA");

    let xpm = b"/* XPM */static char *xpm[] = {\"pixel\"};";
    let (report, clean) = stable(xpm);
    assert_eq!(report.format, "XPM");
    assert_eq!(clean, b"static char *xpm[] = {\"pixel\"};");

    let xbm =
        b"#define icon_width 1\n#define icon_height 1\n// secret\nstatic char icon_bits[] = {0};\n";
    let (report, clean) = stable(xbm);
    assert_eq!(report.format, "XBM");
    assert!(!clean.windows(6).any(|w| w == b"secret"));
    assert!(clean.windows(6).any(|w| w == b"_width"));
}

fn be_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out
}

#[test]
fn jp2_fits_and_iff_keep_offsets() {
    let mut jp2 = vec![
        0, 0, 0, 0x0c, b'j', b'P', b' ', b' ', 0x0d, 0x0a, 0x87, 0x0a,
    ];
    jp2.extend(be_box(b"xml ", b"<dc>Ada</dc>"));
    jp2.extend(be_box(b"jp2c", b"CODESTREAM"));
    let (report, clean) = stable(&jp2);
    assert_eq!(report.format, "JP2");
    assert_eq!(report.blocks, 1);
    assert!(clean.windows(4).any(|w| w == b"free"));
    assert!(!clean.windows(3).any(|w| w == b"Ada"));
    assert!(clean.windows(10).any(|w| w == b"CODESTREAM"));
    assert_eq!(clean.len(), jp2.len());

    let mut fits = Vec::new();
    for text in ["SIMPLE  =                    T", "AUTHOR  = 'Ada'", "END"] {
        let mut card = [b' '; 80];
        card[..text.len()].copy_from_slice(text.as_bytes());
        fits.extend_from_slice(&card);
    }
    fits.extend_from_slice(b"PIXELS");
    let (report, clean) = stable(&fits);
    assert_eq!(report.format, "FITS");
    assert_eq!(report.blocks, 1);
    assert!(clean.windows(8).any(|w| w == b"SIMPLE  "));
    assert!(!clean.windows(3).any(|w| w == b"Ada"));
    assert!(clean.windows(3).any(|w| w == b"END"));
    assert!(clean.ends_with(b"PIXELS"));

    for kind in [b"ILBM", b"8SVX"] {
        let mut anno = b"ANNO".to_vec();
        anno.extend_from_slice(&8u32.to_be_bytes());
        anno.extend_from_slice(b"SECRET!!");
        let mut body = b"BODY".to_vec();
        body.extend_from_slice(&6u32.to_be_bytes());
        body.extend_from_slice(b"PIXELS");
        let mut form = kind.to_vec();
        form.extend_from_slice(&anno);
        form.extend_from_slice(&body);
        let mut file = b"FORM".to_vec();
        file.extend_from_slice(&(form.len() as u32).to_be_bytes());
        file.extend_from_slice(&form);
        let (report, clean) = stable(&file);
        assert_eq!(report.format, if kind == b"8SVX" { "8SVX" } else { "ILBM" });
        assert_eq!(report.blocks, 1);
        assert!(clean.windows(4).any(|w| w == b"PAD "));
        assert!(!clean.windows(8).any(|w| w == b"SECRET!!"));
        assert!(clean.windows(6).any(|w| w == b"PIXELS"));
        assert_eq!(clean.len(), file.len());
    }
}

#[test]
fn raf_and_cr3_keep_sensor_bytes() {
    let mut raf = vec![0u8; 128];
    raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    raf[20..28].copy_from_slice(b"X100S   ");
    let payload = b"EXIFDATA";
    let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe1];
    jpeg.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    jpeg.extend_from_slice(payload);
    jpeg.extend_from_slice(&[0xff, 0xd9]);
    raf[0x54..0x58].copy_from_slice(&128u32.to_be_bytes());
    raf[0x58..0x5c].copy_from_slice(&(jpeg.len() as u32).to_be_bytes());
    raf[64..72].copy_from_slice(b"SENSOR!!");
    raf.extend_from_slice(&jpeg);
    let (report, clean) = stable(&raf);
    assert_eq!(report.format, "RAF");
    assert!(report.blocks >= 2);
    assert_eq!(&clean[20..28], b"        ");
    assert!(!clean.windows(8).any(|w| w == b"EXIFDATA"));
    assert_eq!(&clean[64..72], b"SENSOR!!");
    assert_eq!(clean.len(), raf.len());

    let mut mvhd = vec![0u8; 32];
    mvhd[4..8].copy_from_slice(&0x1111_1111u32.to_be_bytes());
    mvhd[8..12].copy_from_slice(&0x2222_2222u32.to_be_bytes());
    let moov = be_box(
        b"moov",
        &[be_box(b"udta", b"SECRET"), be_box(b"mvhd", &mvhd)].concat(),
    );
    let file = [
        be_box(
            b"ftyp",
            &[b"crx ".as_slice(), &[0, 0, 0, 0], b"crx "].concat(),
        ),
        moov,
        be_box(b"meta", b"KEEP"),
        be_box(b"mdat", b"FRAME"),
    ]
    .concat();
    let (report, clean) = stable(&file);
    assert_eq!(report.format, "CR3");
    assert!(report.blocks >= 2);
    assert!(clean.windows(4).any(|w| w == b"KEEP"));
    assert!(clean.windows(5).any(|w| w == b"FRAME"));
    assert!(!clean.windows(6).any(|w| w == b"SECRET"));
    assert_eq!(clean.len(), file.len());
}

fn le_chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

#[test]
fn avi_caf_dsf_and_dff_do_not_shift_media() {
    let inam = le_chunk(b"INAM", b"NAME");
    let list = le_chunk(b"LIST", &[b"INFO".as_slice(), &inam].concat());
    let frame = le_chunk(b"00db", b"FRAME");
    let body = [b"AVI ".as_slice(), &list, &frame].concat();
    let mut avi = b"RIFF".to_vec();
    avi.extend_from_slice(&(body.len() as u32).to_le_bytes());
    avi.extend_from_slice(&body);
    let frame_at = avi.windows(5).position(|w| w == b"FRAME").unwrap();
    let (report, clean) = stable(&avi);
    assert_eq!(report.format, "AVI");
    assert_eq!(report.blocks, 1);
    assert_eq!(clean.windows(5).position(|w| w == b"FRAME"), Some(frame_at));
    assert!(clean.windows(4).any(|w| w == b"JUNK"));
    assert!(!clean.windows(4).any(|w| w == b"NAME"));
    assert_eq!(clean.len(), avi.len());

    let mut caf = b"caff".to_vec();
    caf.extend_from_slice(&1u16.to_be_bytes());
    caf.extend_from_slice(&0u16.to_be_bytes());
    for (id, data) in [
        (b"desc", &[0u8; 8][..]),
        (b"info", b"SECRET"),
        (b"data", b"AUDIO"),
    ] {
        caf.extend_from_slice(id);
        caf.extend_from_slice(&(data.len() as i64).to_be_bytes());
        caf.extend_from_slice(data);
    }
    let (report, clean) = stable(&caf);
    assert_eq!(report.format, "CAF");
    assert_eq!(report.blocks, 1);
    assert!(clean.windows(5).any(|w| w == b"AUDIO"));
    assert!(!clean.windows(6).any(|w| w == b"SECRET"));

    let audio = b"AUDIOBYTES";
    let meta = 28 + audio.len() as u64;
    let mut dsf = [0u8; 28].to_vec();
    dsf[..4].copy_from_slice(b"DSD ");
    dsf[4..12].copy_from_slice(&28u64.to_le_bytes());
    dsf[12..20].copy_from_slice(&(meta + 3).to_le_bytes());
    dsf[20..28].copy_from_slice(&meta.to_le_bytes());
    dsf.extend_from_slice(audio);
    dsf.extend_from_slice(b"ID3");
    let (report, clean) = stable(&dsf);
    assert_eq!(report.format, "DSF");
    assert_eq!(report.blocks, 1);
    assert_eq!(clean.len(), meta as usize);
    assert_eq!(&clean[12..20], &meta.to_le_bytes());
    assert_eq!(&clean[20..28], &[0; 8]);
    assert!(clean.ends_with(audio));

    let mut diin = b"DIIN".to_vec();
    diin.extend_from_slice(&8u64.to_be_bytes());
    diin.extend_from_slice(b"SECRET!!");
    let mut sound = b"DSD ".to_vec();
    sound.extend_from_slice(&8u64.to_be_bytes());
    sound.extend_from_slice(b"AUDIO!!!");
    let rest = [b"DSD ".as_slice(), &diin, &sound].concat();
    let mut dff = b"FRM8".to_vec();
    dff.extend_from_slice(&(rest.len() as u64).to_be_bytes());
    dff.extend_from_slice(&rest);
    let (report, clean) = stable(&dff);
    assert_eq!(report.format, "DFF");
    assert_eq!(report.blocks, 1);
    assert!(!clean.windows(8).any(|w| w == b"SECRET!!"));
    assert!(clean.windows(8).any(|w| w == b"AUDIO!!!"));
    assert_eq!(clean.len(), dff.len());
}

#[test]
fn tracker_titles_and_swf_tags() {
    let mut module = vec![0u8; 1100];
    module[..4].copy_from_slice(b"Song");
    module[1080..1084].copy_from_slice(b"M.K.");
    module[1090] = 0x5a;
    let (report, clean) = stable(&module);
    assert_eq!(report.format, "MOD");
    assert_eq!(report.blocks, 1);
    assert_eq!(&clean[..4], &[0; 4]);
    assert_eq!(&clean[1080..1084], b"M.K.");
    assert_eq!(clean[1090], 0x5a);

    let mut xm = vec![0u8; 80];
    xm[..17].copy_from_slice(b"Extended Module: ");
    xm[17..21].copy_from_slice(b"Tune");
    xm[37] = 0x1a;
    xm[70] = 9;
    let (report, clean) = stable(&xm);
    assert_eq!(report.format, "XM");
    assert_eq!(&clean[17..21], &[0; 4]);
    assert_eq!(clean[37], 0x1a);
    assert_eq!(clean[70], 9);

    let mut s3m = vec![0u8; 64];
    s3m[..4].copy_from_slice(b"Tune");
    s3m[44..48].copy_from_slice(b"SCRM");
    s3m[60] = 7;
    let (report, clean) = stable(&s3m);
    assert_eq!(report.format, "S3M");
    assert_eq!(&clean[..4], &[0; 4]);
    assert_eq!(&clean[44..48], b"SCRM");
    assert_eq!(clean[60], 7);

    let mut it = vec![0u8; 40];
    it[..4].copy_from_slice(b"IMPM");
    it[4..8].copy_from_slice(b"Tune");
    it[36] = 3;
    let (report, clean) = stable(&it);
    assert_eq!(report.format, "IT");
    assert_eq!(&clean[4..8], &[0; 4]);
    assert_eq!(&clean[..4], b"IMPM");
    assert_eq!(clean[36], 3);

    let body = [
        0u8, 1, 0, 1, 0, 0x45, 0x13, b'H', b'E', b'L', b'L', b'O', 0x40, 0x00, 0, 0,
    ];
    let mut swf = b"FWS\x01".to_vec();
    swf.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
    swf.extend_from_slice(&body);
    let (report, clean) = stable(&swf);
    assert_eq!(report.format, "SWF");
    assert_eq!(report.blocks, 1);
    assert!(!clean.windows(5).any(|w| w == b"HELLO"));
    assert!(clean.windows(2).any(|w| w == [0x40, 0x00]));

    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&body).unwrap();
    let zipped = enc.finish().unwrap();
    let mut cws = b"CWS\x01".to_vec();
    cws.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
    cws.extend_from_slice(&zipped);
    let (report, clean) = stable(&cws);
    assert_eq!(report.format, "SWF");
    assert!(clean.starts_with(b"CWS"));
    assert!(!clean.windows(5).any(|w| w == b"HELLO"));
    assert!(filtered(b"ZWS\x01\x08\x00\x00\x00").is_err());
}

#[test]
fn documents_subtitles_and_models() {
    let ps = b"%!PS-Adobe-3.0\n%%Creator: Ada\n%%+ extra\nshowpage\n";
    let (report, clean) = stable(ps);
    assert_eq!(report.format, "PS");
    assert!(report.blocks >= 1);
    let text = String::from_utf8(clean).unwrap();
    assert!(text.starts_with("%!PS-Adobe-3.0\n"));
    assert!(text.contains("showpage\n"));
    assert!(!text.contains("Ada"));

    let eps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%Creator: Ada\nshowpage\n";
    assert_eq!(stable(eps).0.format, "EPS");

    let ass =
        b"[Script Info]\nScriptType: v4.00+\nOriginal Script: Ada\n[Events]\nDialogue: kept\n";
    let (report, clean) = stable(ass);
    assert_eq!(report.format, "ASS");
    let text = String::from_utf8(clean).unwrap();
    assert!(text.contains("ScriptType: v4.00+\n"));
    assert!(text.contains("Dialogue: kept\n"));
    assert!(!text.contains("Ada"));
    let ssa = b"[Script Info]\nScriptType: v4.00\nOriginal Script: Ada\n";
    assert_eq!(stable(ssa).0.format, "SSA");

    let vtt = b"WEBVTT\n\nNOTE secret\nhidden\n\n00:00.000 --> 00:01.000\nHello\n";
    let (report, clean) = stable(vtt);
    assert_eq!(report.format, "VTT");
    let text = String::from_utf8(clean).unwrap();
    assert!(!text.contains("secret"));
    assert!(text.contains("Hello\n"));

    let lrc = b"[ar:Ada]\n[00:01.00]Hello\n";
    let (report, clean) = stable(lrc);
    assert_eq!(report.format, "LRC");
    assert_eq!(clean, b"[ar:   ]\n[00:01.00]Hello\n");

    let opml = b"<opml><head><ownerEmail>ada@x</ownerEmail></head><body><outline text=\"kept\"/></body></opml>";
    let (report, clean) = stable(opml);
    assert_eq!(report.format, "OPML");
    assert!(!clean.windows(5).any(|w| w == b"ada@x"));
    assert!(clean.windows(4).any(|w| w == b"kept"));

    let gpx = b"<gpx><metadata><author>Ada</author><time>2020</time></metadata><trk><name>Trail</name><time>keep</time></trk></gpx>";
    let (report, clean) = stable(gpx);
    assert_eq!(report.format, "GPX");
    let text = String::from_utf8(clean).unwrap();
    assert!(!text.contains(">Ada<") && !text.contains(">2020<"));
    assert!(text.contains(">Trail<") && text.contains(">keep<"));

    let fb2 = b"<FictionBook><description><author>Ada</author><program-used>tool</program-used></description><body><p>kept</p></body></FictionBook>";
    let (report, clean) = stable(fb2);
    assert_eq!(report.format, "FB2");
    let text = String::from_utf8(clean).unwrap();
    assert!(!text.contains(">Ada<") && !text.contains(">tool<"));
    assert!(text.contains("<p>kept</p>"));

    let abw = b"<abiword><m key=\"dc.creator\">Ada</m><p>kept</p></abiword>";
    let (report, clean) = stable(abw);
    assert_eq!(report.format, "ABW");
    assert!(!clean.windows(3).any(|w| w == b"Ada"));
    assert!(clean.windows(4).any(|w| w == b"kept"));

    let dae = b"<COLLADA><asset><author>Ada</author></asset><geometry>mesh</geometry></COLLADA>";
    let (report, clean) = stable(dae);
    assert_eq!(report.format, "DAE");
    assert!(!clean.windows(3).any(|w| w == b"Ada"));
    assert!(clean.windows(4).any(|w| w == b"mesh"));

    let ply = b"ply\nformat ascii 1.0\ncomment secret\nend_header\nvertex\n";
    let (report, clean) = stable(ply);
    assert_eq!(report.format, "PLY");
    assert_eq!(clean, b"ply\nformat ascii 1.0\nend_header\nvertex\n");

    let gltf = br#"{"asset":{"generator":"Blender","version":"2"},"scenes":[{"name":"mesh"}]}"#;
    let (report, clean) = stable(gltf);
    assert_eq!(report.format, "GLTF");
    let text = String::from_utf8(clean).unwrap();
    assert!(text.contains("\"generator\":\"       \""));
    assert!(text.contains("\"name\":\"mesh\""));

    let json = br#"{"asset":{"generator":"Blender","version":"2"},"scenes":[]}"#;
    let mut glb = b"glTF".to_vec();
    glb.extend_from_slice(&2u32.to_le_bytes());
    let total = 20 + json.len() + 8 + 4;
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(json);
    glb.extend_from_slice(&4u32.to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(b"MESH");
    let mesh_at = glb.windows(4).position(|w| w == b"MESH").unwrap();
    let (report, clean) = stable(&glb);
    assert_eq!(report.format, "GLB");
    assert_eq!(clean.windows(4).position(|w| w == b"MESH"), Some(mesh_at));
    assert!(!clean.windows(7).any(|w| w == b"Blender"));
}

#[test]
fn mobi_torrent_ar_and_cpio() {
    let data = b"Ada";
    let rec_len = 8 + data.len();
    let mut exth = b"EXTH".to_vec();
    exth.extend_from_slice(&((12 + rec_len) as u32).to_be_bytes());
    exth.extend_from_slice(&1u32.to_be_bytes());
    exth.extend_from_slice(&100u32.to_be_bytes());
    exth.extend_from_slice(&(rec_len as u32).to_be_bytes());
    exth.extend_from_slice(data);
    let header_len = 78 + 16;
    let rec0 = header_len;
    let rec1 = rec0 + exth.len();
    let mut mobi = vec![0u8; header_len];
    mobi[..12].copy_from_slice(b"Secret Name!");
    mobi[36..40].copy_from_slice(&1u32.to_be_bytes());
    mobi[60..68].copy_from_slice(b"BOOKMOBI");
    mobi[76..78].copy_from_slice(&2u16.to_be_bytes());
    mobi[78..82].copy_from_slice(&(rec0 as u32).to_be_bytes());
    mobi[86..90].copy_from_slice(&(rec1 as u32).to_be_bytes());
    mobi.extend_from_slice(&exth);
    mobi.extend_from_slice(b"BODYTEXT");
    let (report, clean) = stable(&mobi);
    assert_eq!(report.format, "MOBI");
    assert!(report.blocks >= 2);
    assert_eq!(&clean[..12], &[0; 12]);
    assert!(!clean.windows(3).any(|w| w == b"Ada"));
    assert!(clean.windows(8).any(|w| w == b"BODYTEXT"));
    assert_eq!(&clean[60..68], b"BOOKMOBI");

    let info = b"d6:lengthi1e4:name4:filee";
    let torrent = [
        b"d7:comment5:hello10:created by3:Ada13:creation datei99e4:info".as_slice(),
        info,
        b"e",
    ]
    .concat();
    let (report, clean) = stable(&torrent);
    assert_eq!(report.format, "Torrent");
    assert_eq!(report.blocks, 3);
    assert!(clean.windows(info.len()).any(|w| w == info));
    assert!(!clean.windows(5).any(|w| w == b"hello"));
    assert!(!clean.windows(3).any(|w| w == b"Ada"));

    let mut archive = b"!<arch>\n".to_vec();
    let mut header = [b' '; 60];
    header[..10].copy_from_slice(b"hello.txt/");
    header[16..28].copy_from_slice(b"1600000000  ");
    header[28..34].copy_from_slice(b"1000  ");
    header[34..40].copy_from_slice(b"1000  ");
    header[40..48].copy_from_slice(b"100644  ");
    header[48..58].copy_from_slice(b"5         ");
    header[58..60].copy_from_slice(b"`\n");
    archive.extend_from_slice(&header);
    archive.extend_from_slice(b"hello\n");
    let (report, clean) = stable(&archive);
    assert_eq!(report.format, "AR");
    assert!(report.blocks >= 1);
    assert!(clean.windows(5).any(|w| w == b"hello"));
    assert!(!clean.windows(10).any(|w| w == b"1600000000"));
    assert_eq!(clean.len(), archive.len());

    let mut deb = b"!<arch>\n".to_vec();
    let mut name = [b' '; 60];
    name[..14].copy_from_slice(b"debian-binary/");
    name[16..28].copy_from_slice(b"1600000000  ");
    name[28..34].copy_from_slice(b"0     ");
    name[34..40].copy_from_slice(b"0     ");
    name[40..48].copy_from_slice(b"100644  ");
    name[48..58].copy_from_slice(b"4         ");
    name[58..60].copy_from_slice(b"`\n");
    deb.extend_from_slice(&name);
    deb.extend_from_slice(b"2.0\n");
    assert_eq!(stable(&deb).0.format, "DEB");

    let (report, clean) = stable(&cpio_newc());
    assert_eq!(report.format, "CPIO");
    assert!(report.blocks >= 1);
    assert!(clean.windows(4).any(|w| w == b"DATA"));
    assert!(!clean.windows(8).any(|w| w == b"0000002a"));

    let (report, clean) = stable(&cpio_odc());
    assert_eq!(report.format, "CPIO");
    assert!(clean.windows(4).any(|w| w == b"DATA"));
    assert!(!clean.windows(6).any(|w| w == b"000052"));
}

fn hex8(n: usize) -> [u8; 8] {
    let text = format!("{n:08x}");
    text.as_bytes().try_into().unwrap()
}

fn cpio_newc() -> Vec<u8> {
    let mut out = Vec::new();
    let mut add = |name: &str, data: &[u8], uid: usize| {
        let mut named = name.as_bytes().to_vec();
        named.push(0);
        let mut header = b"070701".to_vec();
        header.extend_from_slice(&hex8(1));
        header.extend_from_slice(&hex8(0o100644));
        header.extend_from_slice(&hex8(uid));
        header.extend_from_slice(&hex8(0x2a));
        header.extend_from_slice(&hex8(1));
        header.extend_from_slice(&hex8(0x2a));
        header.extend_from_slice(&hex8(data.len()));
        for _ in 0..4 {
            header.extend_from_slice(&hex8(0));
        }
        header.extend_from_slice(&hex8(named.len()));
        header.extend_from_slice(&hex8(0));
        out.extend_from_slice(&header);
        out.extend_from_slice(&named);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        if name != "TRAILER!!!" {
            out.extend_from_slice(data);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
    };
    add("file", b"DATA", 0x2a);
    add("TRAILER!!!", b"", 0);
    out
}

fn oct(n: usize, width: usize) -> Vec<u8> {
    format!("{n:0width$o}").into_bytes()
}

fn cpio_odc() -> Vec<u8> {
    let mut out = Vec::new();
    let mut add = |name: &str, data: &[u8], uid: usize| {
        let mut named = name.as_bytes().to_vec();
        named.push(0);
        out.extend_from_slice(b"070707");
        out.extend_from_slice(&oct(0, 6));
        out.extend_from_slice(&oct(1, 6));
        out.extend_from_slice(&oct(0o100644, 6));
        out.extend_from_slice(&oct(uid, 6));
        out.extend_from_slice(&oct(0o52, 6));
        out.extend_from_slice(&oct(1, 6));
        out.extend_from_slice(&oct(0, 6));
        out.extend_from_slice(&oct(0o52, 11));
        out.extend_from_slice(&oct(named.len(), 6));
        out.extend_from_slice(&oct(if name == "TRAILER!!!" { 0 } else { data.len() }, 11));
        out.extend_from_slice(&named);
        if name != "TRAILER!!!" {
            out.extend_from_slice(data);
        }
    };
    add("file", b"DATA", 0o52);
    add("TRAILER!!!", b"", 0);
    out
}
