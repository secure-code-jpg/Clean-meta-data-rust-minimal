// SPDX-License-Identifier: GPL-3.0-only
//! All inputs are generated in memory. Exercise the shared preview, verification
//! and writer on tiny buffers so boundaries do not depend on read size.
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use plain_clean::{
    files,
    formats::{self, Category, Policy},
};
use std::io::{self, BufReader, Cursor, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

fn filter(input: &[u8]) -> io::Result<(formats::Report, Vec<u8>)> {
    let mut buf = BufReader::with_capacity(5, Cursor::new(input));
    let mut out = Cursor::new(Vec::new());
    let report = formats::process(&mut buf, &mut out, false)?;
    Ok((report, out.into_inner()))
}

fn checked(input: &[u8], kind: &str) -> Vec<u8> {
    let peek = formats::inspect(&mut Cursor::new(input)).unwrap();
    assert_eq!(peek.format, kind);
    assert!(peek.blocks > 0, "{kind} should contain tags");
    let (report, bytes) = filter(input).unwrap();
    assert_eq!((report.format, report.blocks), (peek.format, peek.blocks));
    formats::verify(&mut Cursor::new(&bytes), &report).unwrap();
    let (clean, second) = filter(&bytes).unwrap();
    assert_eq!(clean.format, kind);
    assert_eq!(clean.blocks, 0, "{kind} still has tags");
    assert_eq!(bytes, second, "unstable {kind}");
    bytes
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    for &(name, data) in entries {
        z.start_file(
            name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn member(data: &[u8], name: &str) -> Vec<u8> {
    let mut a = ZipArchive::new(Cursor::new(data)).unwrap();
    let mut bytes = Vec::new();
    a.by_name(name).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

fn visio(kind: &str) -> Vec<u8> {
    let types = format!(
        r#"<Types><Override PartName="/visio/document.xml" ContentType="application/vnd.ms-visio.{kind}.main+xml"/></Types>"#
    );
    zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", b"<Relationships/>"),
        ("visio/document.xml", b"<VisioDocument/>"),
        (
            "visio/pages/page1.xml",
            b"<PageContents>KEEP</PageContents>",
        ),
        (
            "docProps/core.xml",
            b"<props><Author>Private</Author></props>",
        ),
        (
            "docProps/app.xml",
            b"<props><Company>Company</Company></props>",
        ),
    ])
}

fn odf(kind: &str) -> Vec<u8> {
    let body = if kind == "graphics" { "drawing" } else { kind };
    format!(r#"<?xml version="1.0"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" office:mimetype="application/vnd.oasis.opendocument.{kind}"><office:meta><creator>Private</creator></office:meta><office:body><office:{body}><note>A &amp; B</note></office:{body}></office:body></office:document>"#).into_bytes()
}

fn krita() -> Vec<u8> {
    zip(&[("mimetype",b"application/x-krita"),("maindoc.xml",b"<DOC/>"),("paint/layers/layer1",b"\0keep\xff"),("documentinfo.xml",br#"<!DOCTYPE document-info PUBLIC "Krita" "document-info.dtd"><document-info><about><title>KEEP</title><initial-creator>Private</initial-creator><editing-cycles>7</editing-cycles></about><author><full-name>Private</full-name></author></document-info>"#)])
}

const TCX:&[u8]=br#"<TrainingCenterDatabase xmlns="http://www.garmin.com/xmlschemas/TrainingCenterDatabase/v2"><Activities><Activity Sport="Running"><Track><Position>KEEP</Position></Track><Creator><UnitId>Private</UnitId></Creator></Activity></Activities><Author><Name>Private</Name></Author></TrainingCenterDatabase>"#;
const XSPF:&[u8]=br#"<playlist xmlns="http://xspf.org/ns/0/" version="1"><creator>Private</creator><date>Private</date><annotation>Private</annotation><trackList><track><creator>KEEP</creator><location>file:///music/test.wav</location></track></trackList></playlist>"#;
const DRAW:&[u8]=br#"<mxfile host="Private" agent="Private" modified="Private" etag="Private" type="device" version="2" other='a"b'><diagram id="x">KEEP&amp;data</diagram></mxfile>"#;
const OBJ: &[u8] =
    b"# Private\nmtllib item.mtl\nv 1 0 -2.5\r\nv 1 0 0\nv 2 2 0\n#MRGB ffff0000\nf 1 2 3\n";
const MTL: &[u8] = b"# Private\nnewmtl glass\nKd 0.9 0.8 0.7\nmap_Kd file#1.png\n";
const CUE:&[u8]=b"\xef\xbb\xbfREM COMMENT Private\r\nPERFORMER \"Private\"\r\nFILE \"song.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    ISRC Private\r\n    INDEX 01 00:00:00\r\n";

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::default());
    out.write_all(bytes).unwrap();
    out.finish().unwrap()
}
fn svgz() -> Vec<u8> {
    gzip(br#"<svg xmlns="http://www.w3.org/2000/svg"><metadata>Private</metadata><rect width="2" height="1"/></svg>"#)
}

fn mp2() -> Vec<u8> {
    let mut data = b"ID3\x03\0\0\0\0\0\x07Private".to_vec();
    // MPEG-1 Layer II, 128 kbps at 48 kHz.
    data.extend_from_slice(&[0xff, 0xfd, 0x84, 0]);
    data.extend_from_slice(&[0x55; 380]);
    data
}

fn ogg_page(seq: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut p = vec![0; 27];
    p[..4].copy_from_slice(b"OggS");
    p[5] = flags;
    p[14] = 1;
    p[18..22].copy_from_slice(&seq.to_le_bytes());
    p[26] = 1 + (data.len() / 255) as u8;
    if data.len() >= 255 {
        p.push(255);
    }
    p.push((data.len() % 255) as u8);
    p.extend_from_slice(data);
    let mut crc = 0u32;
    for b in &p {
        crc ^= u32::from(*b) << 24;
        for _ in 0..8 {
            crc = (crc << 1)
                ^ if crc & 0x8000_0000 != 0 {
                    0x04c1_1db7
                } else {
                    0
                };
        }
    }
    p[22..26].copy_from_slice(&crc.to_le_bytes());
    p
}

fn speex() -> Vec<u8> {
    let mut ident = [0; 80];
    ident[..8].copy_from_slice(b"Speex   ");
    ident[32] = 80;
    let mut comment = 260u32.to_le_bytes().to_vec();
    comment.extend_from_slice(&[b'P'; 260]);
    comment.extend_from_slice(&1u32.to_le_bytes());
    comment.extend_from_slice(&14u32.to_le_bytes());
    comment.extend_from_slice(b"ARTIST=Private");
    [
        ogg_page(0, 2, &ident),
        ogg_page(1, 0, &comment),
        ogg_page(2, 4, b"KEEP"),
    ]
    .concat()
}

fn put32(data: &mut [u8], at: usize, n: u32) {
    data[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn wavpack() -> Vec<u8> {
    let mut data = vec![0; 36];
    data[..4].copy_from_slice(b"wvpk");
    put32(&mut data, 4, 28);
    data[8..10].copy_from_slice(&0x410u16.to_le_bytes());
    put32(&mut data, 20, 1);
    data[32..].copy_from_slice(b"KEEP");
    data
}

fn monkey() -> Vec<u8> {
    let mut data = vec![0; 84];
    data[..4].copy_from_slice(b"MAC ");
    data[4..6].copy_from_slice(&3990u16.to_le_bytes());
    for (at, n) in [
        (8, 52),
        (12, 24),
        (16, 4),
        (24, 4),
        (56, 73728),
        (60, 1),
        (64, 1),
        (72, 44100),
        (76, 80),
    ] {
        put32(&mut data, at, n);
    }
    data[80..].copy_from_slice(b"KEEP");
    data
}

fn tagged(mut data: Vec<u8>, header: bool) -> Vec<u8> {
    let field = b"\x07\0\0\0\0\0\0\0Artist\0Private";
    let mut tag = [0; 32];
    tag[..8].copy_from_slice(b"APETAGEX");
    put32(&mut tag, 8, 2000);
    put32(&mut tag, 12, 32 + field.len() as u32);
    tag[16] = 1;
    if header {
        tag[23] = 0xa0;
        data.extend_from_slice(&tag);
        tag[23] = 0x80;
    }
    data.extend_from_slice(field);
    data.extend_from_slice(&tag);
    data.extend_from_slice(b"TAG");
    data.extend_from_slice(&[0; 125]);
    data
}

fn exr() -> Vec<u8> {
    let mut data = b"\x76\x2f\x31\x01\x02\0\0\0".to_vec();
    let mut attr = |key: &str, kind: &str, value: &[u8]| {
        data.extend_from_slice(key.as_bytes());
        data.push(0);
        data.extend_from_slice(kind.as_bytes());
        data.push(0);
        data.extend_from_slice(&(value.len() as u32).to_le_bytes());
        data.extend_from_slice(value);
    };
    attr(
        "channels",
        "chlist",
        b"Y\0\x01\0\0\0\0\0\0\0\x01\0\0\0\x01\0\0\0\0",
    );
    attr("compression", "compression", &[0]);
    attr("dataWindow", "box2i", &[0; 16]);
    attr("displayWindow", "box2i", &[0; 16]);
    attr("lineOrder", "lineOrder", &[0]);
    attr("pixelAspectRatio", "float", &1f32.to_le_bytes());
    attr("screenWindowCenter", "v2f", &[0; 8]);
    attr("screenWindowWidth", "float", &1f32.to_le_bytes());
    attr("owner", "string", b"Private");
    attr("longitude", "float", &22f32.to_le_bytes());
    data.push(0);
    data.extend_from_slice(&(data.len() as u64 + 8).to_le_bytes());
    data.extend_from_slice(b"\0\0\0\0\x02\0\0\0\x00\x3c");
    data
}

#[test]
fn flat_office_cleans_only_metadata_and_honors_core_options() {
    for (kind, expected) in [
        ("text", "FODT"),
        ("spreadsheet", "FODS"),
        ("presentation", "FODP"),
        ("graphics", "FODG"),
    ] {
        let data = odf(kind);
        let after = checked(&data, expected);
        let exact = String::from_utf8(data.clone())
            .unwrap()
            .replace("<office:meta><creator>Private</creator></office:meta>", "");
        assert_eq!(after, exact.as_bytes());
        let mut policy = Policy::default();
        policy.set(Category::OfficeCore, false);
        let preview = formats::inspect_with(&mut Cursor::new(data), policy).unwrap();
        assert!(preview.excluded);
    }
}

#[test]
fn libreoffice_empty_basic_library_is_preserved_but_scripts_are_refused() {
    let scripts = r#"<office:scripts>
        <office:script script:language="ooo:Basic">
            <ooo:libraries xmlns:ooo="http://openoffice.org/2004/office" xmlns:xlink="http://www.w3.org/1999/xlink"/>
        </office:script>
    </office:scripts>"#;
    let doc = String::from_utf8(odf("text"))
        .unwrap()
        .replace("<office:body>", &format!("{scripts}<office:body>"));
    let clean = String::from_utf8(checked(doc.as_bytes(), "FODT")).unwrap();
    assert!(clean.contains(scripts));
    for altered in [
        doc.replace("<ooo:libraries ", "<ooo:libraries xlink:href='file:///x' "),
        doc.replace("</office:script>", "command</office:script>"),
        doc.replace("/>", "><ooo:module/></ooo:libraries>"),
    ] {
        assert!(filter(altered.as_bytes()).is_err());
    }
}

#[test]
fn visio_keeps_page_contents_rejects_macros_and_respects_property_selection() {
    for (doc, kind) in [
        ("drawing", "VSDX"),
        ("stencil", "VSSX"),
        ("template", "VSTX"),
    ] {
        let raw = visio(doc);
        let after = checked(&raw, kind);
        let page = "visio/pages/page1.xml";
        assert_eq!(member(&after, page), member(&raw, page));
        assert!(!String::from_utf8(member(&after, "docProps/core.xml"))
            .unwrap()
            .contains("Private"));
        let mut policy = Policy::default();
        policy.set(Category::OfficeApp, false);
        let mut out = Cursor::new(Vec::new());
        let report = formats::clean_with(&mut Cursor::new(&raw), &mut out, policy).unwrap();
        assert_eq!(report.blocks, 1);
        assert_eq!(
            member(out.get_ref(), "docProps/app.xml"),
            member(&raw, "docProps/app.xml")
        );
        formats::verify(&mut Cursor::new(out.into_inner()), &report).unwrap();
    }
    assert!(filter(&visio("drawing.macroEnabled")).is_err());
    assert!(filter(&visio("unknown")).is_err());
}

#[test]
fn scoped_xml_removal_retains_diagrams_routes_and_track_artists() {
    for (raw, kind, keep) in [
        (
            DRAW,
            "draw.io",
            r#"other='a"b'><diagram id="x">KEEP&amp;data</diagram>"#,
        ),
        (
            XSPF,
            "XSPF",
            "<creator>KEEP</creator><location>file:///music/test.wav</location>",
        ),
        (TCX, "TCX", "<Track><Position>KEEP</Position></Track>"),
    ] {
        let output = String::from_utf8(checked(raw, kind)).unwrap();
        assert!(!output.contains("Private"));
        assert!(output.contains(keep));
    }
    let raw = krita();
    let output = checked(&raw, "KRA");
    for path in ["mimetype", "maindoc.xml", "paint/layers/layer1"] {
        assert_eq!(member(&output, path), member(&raw, path));
    }
    let meta = String::from_utf8(member(&output, "documentinfo.xml")).unwrap();
    assert!(meta.contains("<title>KEEP</title>"));
    assert!(!meta.contains("Private") && !meta.contains("editing-cycles"));
}

#[test]
fn xml_missing_body_signatures_truncation_and_dtd_are_refused() {
    let data = String::from_utf8(odf("text")).unwrap();
    for damaged in [
        data.replace("office:body", "office:none"),
        data.replace("<creator>", "<ds:Signature/><creator>"),
        data.replace("</office:meta>", ""),
        data.replace("<office:body>", "<!DOCTYPE document><office:body>"),
    ] {
        assert!(filter(damaged.as_bytes()).is_err());
    }
    assert!(filter(b"<mxfile host='hidden'></mxfile>").is_err());
    assert!(filter(b"<mxfile><diagram>broken").is_err());
}

#[test]
fn wavefront_material_and_cue_lines_keep_references_colors_and_timing() {
    assert_eq!(checked(OBJ, "OBJ"), &OBJ[10..]);
    assert_eq!(checked(MTL, "MTL"), &MTL[10..]);
    assert_eq!(
        checked(CUE, "CUE"),
        b"\xef\xbb\xbfFILE \"song.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    INDEX 01 00:00:00\r\n"
    );
    assert!(filter(b"# Private\nv 1 2 3\nfile\0\n").is_err());
    assert!(filter(b"v 1 2 3\n# Private\rv 4 5 6\n").is_err());
}

#[test]
fn gzip_svg_preserves_drawing_validates_checksum_and_refuses_concatenation() {
    let mut raw = svgz();
    let clean = checked(&raw, "SVGZ");
    let mut decoded = String::new();
    GzDecoder::new(clean.as_slice())
        .read_to_string(&mut decoded)
        .unwrap();
    assert_eq!(
        decoded,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="2" height="1"/></svg>"#
    );
    assert!(filter(&[raw.clone(), gzip(b"extra")].concat()).is_err());
    let crc = raw.len() - 8;
    raw[crc] ^= 1;
    assert!(filter(&raw).is_err());
    let wrapper =
        gzip(br#"<?xml version="1.0"?><outer><svg><metadata>stay</metadata></svg></outer>"#);
    let (report, output) = filter(&wrapper).unwrap();
    assert_eq!(report.format, "GZIP");
    assert_eq!(&output[10..], &wrapper[10..]);
}

#[test]
fn exr_keeps_offsets_pixels_and_rejects_invalid_layouts() {
    let mut raw = exr();
    let clean = checked(&raw, "EXR");
    assert_eq!(raw.len(), clean.len());
    assert_eq!(raw[raw.len() - 18..], clean[clean.len() - 18..]);
    assert!(!clean.windows(7).any(|s| s == b"Private"));
    let off = raw.len() - 18;
    raw[off..off + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(filter(&raw).is_err());
    let mut multi = exr();
    multi[5] = 0x10;
    assert!(filter(&multi).is_err());
}

#[test]
fn lossless_tag_boundaries_must_match_the_end_of_the_audio() {
    for (raw, kind) in [(wavpack(), "WavPack"), (monkey(), "APE")] {
        for header in [true, false] {
            let mut input = tagged(raw.clone(), header);
            let report = formats::inspect(&mut Cursor::new(&input)).unwrap();
            assert!(report
                .rows
                .iter()
                .any(|(key, value)| key == "Artist" && value == "Private"));
            assert_eq!(checked(&input, kind), raw);
            let footer = input.len() - 128 - 32;
            put32(&mut input, footer + 12, u32::MAX);
            assert!(filter(&input).is_err());
        }
    }
    let mut block = wavpack();
    block.resize(256, 0);
    put32(&mut block, 4, 248);
    block[128..131].copy_from_slice(b"TAG");
    assert_eq!(filter(&block).unwrap().1, block);
    put32(&mut block, 4, u32::MAX);
    assert!(filter(&block).is_err());
    let mut desc = monkey();
    put32(&mut desc, 24, u32::MAX);
    assert!(filter(&desc).is_err());
}

#[test]
fn mp2_and_speex_keep_encoded_data_and_check_frame_boundaries() {
    let mut raw = mp2();
    assert_eq!(checked(&raw, "MP2"), &raw[17..]);
    raw.pop();
    assert!(filter(&raw).is_err());
    let mut spx = speex();
    let clean = checked(&spx, "Ogg Speex");
    assert_eq!(clean.len(), spx.len());
    assert_eq!(clean[..108], spx[..108]);
    assert_eq!(clean[clean.len() - 32..], spx[spx.len() - 32..]);
    assert!(!clean.windows(7).any(|s| s == b"Private"));
    spx[150] ^= 1;
    assert!(filter(&spx).is_err());
}

#[test]
fn all_twenty_types_survive_folder_discovery_isolated_preview_copy_and_verification() {
    use std::{fs, path::Path};
    let root = std::env::temp_dir().join(format!("plain-clean-extended-{}", std::process::id()));
    let out = root.join("copies");
    fs::create_dir(&root).unwrap();
    let cases = [
        ("fodt", "FODT", odf("text")),
        ("fods", "FODS", odf("spreadsheet")),
        ("fodp", "FODP", odf("presentation")),
        ("fodg", "FODG", odf("graphics")),
        ("vsdx", "VSDX", visio("drawing")),
        ("vssx", "VSSX", visio("stencil")),
        ("vstx", "VSTX", visio("template")),
        ("kra", "KRA", krita()),
        ("drawio", "draw.io", DRAW.to_vec()),
        ("tcx", "TCX", TCX.to_vec()),
        ("xspf", "XSPF", XSPF.to_vec()),
        ("obj", "OBJ", OBJ.to_vec()),
        ("mtl", "MTL", MTL.to_vec()),
        ("cue", "CUE", CUE.to_vec()),
        ("exr", "EXR", exr()),
        ("svgz", "SVGZ", svgz()),
        ("mp2", "MP2", mp2()),
        ("spx", "Ogg Speex", speex()),
        ("wv", "WavPack", tagged(wavpack(), true)),
        ("ape", "APE", tagged(monkey(), false)),
    ];
    for (ext, _, bytes) in &cases {
        fs::write(root.join(format!("input.{}", ext.to_uppercase())), bytes).unwrap();
    }
    fs::write(root.join("wrong.bin"), OBJ).unwrap();
    let stop = AtomicBool::new(false);
    let (items, skipped) =
        files::discover(vec![root.clone()], true, &stop, &AtomicUsize::default()).unwrap();
    assert_eq!((items.len(), skipped), (20, 1));
    fs::create_dir(&out).unwrap();
    let dest = files::Target::Folder(out.clone());
    for item in items {
        let name = item.label();
        let (_, kind, input) = cases
            .iter()
            .find(|(ext, _, _)| name.eq_ignore_ascii_case(&format!("input.{ext}")))
            .unwrap();
        let preview = files::preview(&item, &stop, Path::new(env!("CARGO_BIN_EXE_plain-clean")))
            .unwrap_or_else(|e| panic!("{kind} preview: {e}"));
        assert_eq!(preview.format, *kind);
        let saved =
            files::clean(&item, &dest, &stop, false).unwrap_or_else(|e| panic!("{kind} copy: {e}"));
        assert!(preview.blocks > 0);
        assert_eq!(saved.removed, Some(preview.blocks));
        assert_eq!(&fs::read(root.join(&name)).unwrap(), input);
        let copy = fs::read(out.join(item.suggested_name())).unwrap();
        assert_eq!(formats::inspect(&mut Cursor::new(copy)).unwrap().blocks, 0);
    }
    fs::remove_dir_all(root).unwrap();
}
