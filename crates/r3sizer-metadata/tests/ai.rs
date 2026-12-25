//! `strip_ai()`: known AI markers go, everything else stays.
//!
//! Byte-building helpers are duplicated from `tests/roundtrip.rs` on purpose
//! (see that file's header).

use r3sizer_metadata::*;

const PLAIN_JPG: &[u8] = include_bytes!("fixtures/plain.jpg");
const PLAIN_PNG: &[u8] = include_bytes!("fixtures/plain.png");
const PLAIN_WEBP: &[u8] = include_bytes!("fixtures/plain.webp");
const METADATA_JPG: &[u8] = include_bytes!("fixtures/metadata.jpg");
const METADATA_PNG: &[u8] = include_bytes!("fixtures/metadata.png");
const METADATA_WEBP: &[u8] = include_bytes!("fixtures/metadata.webp");

const A1111: &str = "a cat\nNegative prompt: dog\nSteps: 20, Sampler: Euler a, Seed: 1";

const CV: &str = "http://cv.iptc.org/newscodes/digitalsourcetype/";
const GOOGLE_CREDIT: &str = "Made with Google AI";

fn facts() -> OutputFacts {
    OutputFacts {
        width: 32,
        height: 16,
        orientation: OrientationAction::Normalize,
        color: ColorAction::Srgb,
    }
}

fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn jpeg(segments: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    for s in segments {
        out.extend_from_slice(s);
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

fn xmp_segment(packet: &str) -> Vec<u8> {
    let mut p = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    p.extend_from_slice(packet.as_bytes());
    jpeg_segment(0xE1, &p)
}

fn jpeg_xmp(packet: &str) -> Vec<u8> {
    jpeg(&[xmp_segment(packet)])
}

fn iptc_dataset(record: u8, dataset: u8, value: &[u8]) -> Vec<u8> {
    let mut d = vec![0x1C, record, dataset];
    d.extend_from_slice(&(value.len() as u16).to_be_bytes());
    d.extend_from_slice(value);
    d
}

fn iptc_segment(datasets: &[Vec<u8>]) -> Vec<u8> {
    let data = datasets.concat();
    let mut p = b"Photoshop 3.0\x008BIM".to_vec();
    p.extend_from_slice(&0x0404u16.to_be_bytes());
    p.extend_from_slice(&[0, 0]); // empty Pascal name + pad
    p.extend_from_slice(&(data.len() as u32).to_be_bytes());
    p.extend_from_slice(&data);
    if !data.len().is_multiple_of(2) {
        p.push(0);
    }
    jpeg_segment(0xED, &p)
}

fn packet(attrs: &str, children: &str) -> String {
    format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:e="http://iptc.org/std/Iptc4xmpExt/2008-02-29/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dc="http://purl.org/dc/elements/1.1/" {attrs}><dc:rights>KEEP</dc:rights>{children}</rdf:Description></rdf:RDF></x:xmpmeta>"#
    )
}

fn export(source: &[u8], destination: &[u8], strip: bool) -> MetadataExport {
    let limits = MetadataLimits::default();
    let mut bundle = extract(source, &limits);
    if strip {
        bundle = strip_ai(&bundle, &limits);
    }
    merge(destination.to_vec(), &bundle, &facts(), &limits)
}

/// Strip, merge into a plain JPEG, and return the output as lossy text.
fn run(source: &[u8]) -> (String, MetadataReport) {
    let out = export(source, PLAIN_JPG, true);
    (String::from_utf8_lossy(&out.bytes).into_owned(), out.report)
}

fn removed(report: &MetadataReport, category: MetadataCategory, field: &str) -> bool {
    report.issues.iter().any(|i| {
        i.category == category
            && i.reason == MetadataIssueReason::RemovedByRequest
            && i.field.as_deref() == Some(field)
    })
}

#[test]
fn ai_source_types_are_removed_in_every_xmp_form() {
    for code in [
        "trainedAlgorithmicMedia",
        "compositeWithTrainedAlgorithmicMedia",
        "compositeSynthetic",
    ] {
        for (attrs, children) in [
            (
                format!(r#"e:DigitalSourceType="{CV}{code}""#),
                String::new(),
            ),
            (
                String::new(),
                format!("<e:DigitalSourceType>{CV}{code}</e:DigitalSourceType>"),
            ),
            (
                String::new(),
                format!(r#"<e:DigitalSourceType rdf:resource="{CV}{code}"/>"#),
            ),
        ] {
            let (out, report) = run(&jpeg_xmp(&packet(&attrs, &children)));
            assert!(!out.contains(code), "{code}: {attrs}{children}");
            assert!(out.contains("KEEP"));
            assert!(removed(&report, MetadataCategory::Xmp, "DigitalSourceType"));
        }
    }
}

#[test]
fn camera_source_type_and_human_credit_are_kept() {
    let attrs = format!(
        r#"e:DigitalSourceType="{CV}digitalCapture" photoshop:Credit="Jane Doe" dcterms:provenance="https://example.com/m""#
    );
    let (out, _) = run(&jpeg_xmp(&packet(&attrs, "")));
    for kept in ["digitalCapture", "Jane Doe", "https://example.com/m"] {
        assert!(out.contains(kept), "{kept}");
    }
}

#[test]
fn ai_fields_credit_and_provenance_are_removed() {
    let attrs = format!(
        r#"e:AISystemUsed="SECRET" e:AISystemVersionUsed="SECRET" photoshop:Credit="{GOOGLE_CREDIT}" dcterms:provenance="self#jumbf=c2pa/x""#
    );
    let children = "<e:AIPromptInformation>SECRET &amp; more</e:AIPromptInformation>\
        <e:AIPromptWriterName><rdf:Alt><rdf:li>SECRET</rdf:li></rdf:Alt></e:AIPromptWriterName>";
    let (out, report) = run(&jpeg_xmp(&packet(&attrs, children)));
    for gone in ["SECRET", GOOGLE_CREDIT, "self#jumbf"] {
        assert!(!out.contains(gone), "{gone}");
    }
    assert!(out.contains("KEEP"));
    for field in [
        "AISystemUsed",
        "AISystemVersionUsed",
        "AIPromptInformation",
        "AIPromptWriterName",
        "Credit",
        "provenance",
    ] {
        assert!(removed(&report, MetadataCategory::Xmp, field), "{field}");
    }
    assert!(!format!("{report:?}").contains("SECRET"));
}

#[test]
fn duplicate_marker_is_removed_everywhere() {
    let code = "trainedAlgorithmicMedia";
    let (out, _) = run(&jpeg_xmp(&packet(
        &format!(r#"e:DigitalSourceType="{CV}{code}""#),
        &format!("<e:DigitalSourceType>{CV}{code}</e:DigitalSourceType>"),
    )));
    assert!(!out.contains(code));
    assert!(out.contains("KEEP"));
}

#[test]
fn google_credit_is_removed_from_iptc_and_digest_goes_with_it() {
    let (out, report) = run(&jpeg(&[
        xmp_segment(&packet(r#"photoshop:LegacyIPTCDigest="ABC123""#, "")),
        iptc_segment(&[
            iptc_dataset(2, 110, GOOGLE_CREDIT.as_bytes()),
            iptc_dataset(2, 116, b"KEEPIPTC"),
        ]),
    ]));
    assert!(!out.contains(GOOGLE_CREDIT));
    assert!(!out.contains("ABC123"));
    assert!(out.contains("KEEPIPTC"));
    assert!(removed(&report, MetadataCategory::Iptc, "2:110"));
    assert!(removed(&report, MetadataCategory::Xmp, "LegacyIPTCDigest"));
}

#[test]
fn iptc_digest_is_kept_when_iptc_is_untouched() {
    let (out, _) = run(&jpeg(&[
        xmp_segment(&packet(r#"photoshop:LegacyIPTCDigest="ABC123""#, "")),
        iptc_segment(&[iptc_dataset(2, 110, b"Jane Doe")]),
    ]));
    assert!(out.contains("ABC123"));
    assert!(out.contains("Jane Doe"));
}

#[test]
fn malformed_xmp_is_dropped_not_leaked() {
    let (out, report) = run(&jpeg_xmp(&format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><a>{CV}trainedAlgorithmicMedia</b>"#
    )));
    assert!(!out.contains("trainedAlgorithmicMedia"));
    assert!(report
        .issues
        .iter()
        .any(|i| i.reason == MetadataIssueReason::Malformed));
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32fast::hash(&out[4..]);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

fn png(chunk: Vec<u8>) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend(png_chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0, 0, 0]));
    out.extend(chunk);
    out.extend(png_chunk(b"IEND", &[]));
    out
}

fn compress(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

/// `keyword`/`text` in each of the four PNG text encodings.
fn text_chunks(keyword: &str, text: &str) -> [Vec<u8>; 4] {
    let (k, t) = (keyword.as_bytes(), text.as_bytes());
    [
        png_chunk(b"tEXt", &[k, b"\0", t].concat()),
        png_chunk(b"zTXt", &[k, b"\0\0", &compress(t)].concat()),
        png_chunk(b"iTXt", &[k, b"\0\0\0\0\0", t].concat()),
        png_chunk(b"iTXt", &[k, b"\0\x01\0\0\0", &compress(t)].concat()),
    ]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn png_generator_text_is_removed() {
    for (keyword, text) in [
        ("parameters", A1111),
        ("prompt", r#"{"1":{}}"#),
        ("workflow", " {\"1\":{}}\n"),
        ("Dream", "x"),
        ("sd-metadata", "x"),
        ("invokeai_metadata", "x"),
        ("invokeai_graph", "x"),
    ] {
        for chunk in text_chunks(keyword, text) {
            let out = export(&png(chunk), PLAIN_PNG, true);
            assert!(!contains(&out.bytes, keyword.as_bytes()), "{keyword}");
            assert!(removed(&out.report, MetadataCategory::Text, keyword));
        }
    }
}

#[test]
fn ordinary_png_text_is_kept() {
    for (keyword, text) in [
        ("parameters", "ISO 100"),
        ("prompt", "Describe your day"),
        ("Author", "Jane"),
    ] {
        for chunk in text_chunks(keyword, text) {
            let out = export(&png(chunk), PLAIN_PNG, true);
            assert!(contains(&out.bytes, keyword.as_bytes()), "{keyword}");
        }
    }
}

/// Little-endian TIFF: IFD0 {Artist, ExifIFD}, Exif IFD {UserComment}, then
/// the two values. `alias` points Artist at the UserComment bytes.
fn exif_jpeg(comment: &[u8], alias: bool) -> Vec<u8> {
    const ARTIST: &[u8] = b"Jane Artist\0";
    let (exif_ifd, comment_at) = (8 + 30, 8 + 30 + 18);
    let artist_at = if alias {
        comment_at
    } else {
        comment_at + comment.len()
    };
    let mut t = b"II\x2a\0\x08\0\0\0".to_vec();
    let entry = |t: &mut Vec<u8>, tag: u16, kind: u16, count: usize, value: usize| {
        t.extend(tag.to_le_bytes());
        t.extend(kind.to_le_bytes());
        t.extend((count as u32).to_le_bytes());
        t.extend((value as u32).to_le_bytes());
    };
    t.extend(2u16.to_le_bytes());
    entry(&mut t, 0x013b, 2, ARTIST.len(), artist_at);
    entry(&mut t, 0x8769, 4, 1, exif_ifd);
    t.extend([0; 4]);
    t.extend(1u16.to_le_bytes());
    entry(&mut t, 0x9286, 7, comment.len(), comment_at);
    t.extend([0; 4]);
    t.extend_from_slice(comment);
    t.extend_from_slice(ARTIST);
    jpeg(&[jpeg_segment(0xE1, &[b"Exif\0\0", &t[..]].concat())])
}

fn read_exif(bytes: &[u8]) -> exif::Exif {
    exif::Reader::new()
        .read_from_container(&mut std::io::Cursor::new(bytes))
        .expect("output EXIF must parse")
}

#[test]
fn a1111_user_comment_is_removed() {
    let utf16 = |to_bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let text: Vec<u8> = A1111.encode_utf16().flat_map(to_bytes).collect();
        [b"UNICODE\0", &text[..]].concat()
    };
    for comment in [
        [b"ASCII\0\0\0", A1111.as_bytes()].concat(),
        utf16(u16::to_le_bytes),
        utf16(u16::to_be_bytes),
    ] {
        let out = export(&exif_jpeg(&comment, false), PLAIN_JPG, true);
        assert!(!contains(&out.bytes, &comment[8..]));
        assert!(removed(&out.report, MetadataCategory::Exif, "UserComment"));
        let tags = read_exif(&out.bytes);
        let artist = tags.get_field(exif::Tag::Artist, exif::In::PRIMARY);
        assert!(artist.is_some_and(|f| f.display_value().to_string().contains("Jane Artist")));
        assert!(tags
            .get_field(exif::Tag::UserComment, exif::In::PRIMARY)
            .is_none());
    }
}

#[test]
fn ordinary_user_comment_is_kept() {
    let out = export(
        &exif_jpeg(b"ASCII\0\0\0Family trip", false),
        PLAIN_JPG,
        true,
    );
    assert!(contains(&out.bytes, b"Family trip"));
}

#[test]
fn user_comment_aliasing_a_kept_value_drops_exif() {
    let comment = [b"ASCII\0\0\0", A1111.as_bytes()].concat();
    let out = export(&exif_jpeg(&comment, true), PLAIN_JPG, true);
    assert!(!contains(&out.bytes, b"Exif\0\0"));
    assert!(out.report.issues.iter().any(|i| {
        i.reason == MetadataIssueReason::Malformed && i.field.as_deref() == Some("aliasing")
    }));
}

#[test]
fn source_without_ai_markers_is_byte_identical() {
    for (source, destination) in [
        (METADATA_JPG, PLAIN_JPG),
        (METADATA_PNG, PLAIN_PNG),
        (METADATA_WEBP, PLAIN_WEBP),
    ] {
        let kept = export(source, destination, false);
        let stripped = export(source, destination, true);
        assert_eq!(kept.bytes, stripped.bytes);
        assert_eq!(kept.report, stripped.report);
    }
}

#[test]
fn markers_are_gone_across_all_destinations() {
    let marker = format!(r#"e:DigitalSourceType="{CV}trainedAlgorithmicMedia""#);
    let mut source = METADATA_JPG[..2].to_vec();
    source.extend(xmp_segment(&packet(&marker, "")));
    source.extend_from_slice(&METADATA_JPG[2..]);
    for destination in [PLAIN_JPG, PLAIN_PNG, PLAIN_WEBP] {
        let out = export(&source, destination, true);
        assert!(!contains(&out.bytes, b"trainedAlgorithmicMedia"));
        for kept in ["KEEP", "Fixture Author", "Fixture Copyright"] {
            assert!(contains(&out.bytes, kept.as_bytes()), "{kept}");
        }
    }
}

#[test]
fn webp_source_markers_are_removed() {
    let marker = format!(r#"e:DigitalSourceType="{CV}trainedAlgorithmicMedia""#);
    let mut xmp = packet(&marker, "").into_bytes();
    if !xmp.len().is_multiple_of(2) {
        xmp.push(b' ');
    }
    let body = [b"WEBPXMP ", &(xmp.len() as u32).to_le_bytes()[..], &xmp[..]].concat();
    let source = [b"RIFF", &(body.len() as u32).to_le_bytes()[..], &body[..]].concat();
    let out = export(&source, PLAIN_WEBP, true);
    assert!(!contains(&out.bytes, b"trainedAlgorithmicMedia"));
    assert!(contains(&out.bytes, b"KEEP"));
}

/// ImageMagick's hex text form of a profile: `\\nname\\n   length\\nhex...`.
fn raw_profile(name: &str, data: &[u8]) -> String {
    let hex: Vec<String> = data.iter().map(|b| format!("{b:02x}")).collect();
    let lines: Vec<String> = hex.chunks(36).map(|l| l.concat()).collect();
    format!("\n{name}\n{:8}\n{}\n", data.len(), lines.join("\n"))
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn ai_markers_in_imagemagick_raw_xmp_are_removed() {
    let marker = format!(r#"e:DigitalSourceType="{CV}trainedAlgorithmicMedia""#);
    let text = raw_profile("xmp", packet(&marker, "").as_bytes());
    for chunk in text_chunks("Raw profile type xmp", &text) {
        let out = export(&png(chunk), PLAIN_PNG, true);
        let flat = String::from_utf8_lossy(&out.bytes).replace('\n', "");
        assert!(removed(
            &out.report,
            MetadataCategory::Xmp,
            "DigitalSourceType"
        ));
        assert!(!flat.contains(&hex("trainedAlgorithmicMedia")));
        assert!(flat.contains(&hex("KEEP")));
    }
}

#[test]
fn google_credit_in_imagemagick_raw_iptc_is_removed() {
    let iim = iptc_dataset(2, 110, GOOGLE_CREDIT.as_bytes());
    for chunk in text_chunks("Raw profile type iptc", &raw_profile("iptc", &iim)) {
        let out = export(&png(chunk), PLAIN_PNG, true);
        assert!(!contains(&out.bytes, b"Raw profile type iptc"));
        assert!(removed(
            &out.report,
            MetadataCategory::Text,
            "Raw profile type iptc"
        ));
    }
}

#[test]
fn raw_profiles_without_ai_markers_are_untouched() {
    let xmp = raw_profile("xmp", packet("", "").as_bytes());
    for chunk in text_chunks("Raw profile type xmp", &xmp) {
        let source = png(chunk);
        assert_eq!(
            export(&source, PLAIN_PNG, true).bytes,
            export(&source, PLAIN_PNG, false).bytes
        );
    }
}

#[test]
fn attribute_values_containing_quotes_survive() {
    // The second packet also exercises the ordinary correction pass, which
    // rebuilds any element carrying a managed attribute.
    for managed in [
        "",
        r#"xmlns:tiff="http://ns.adobe.com/tiff/1.0/" tiff:ImageWidth="9""#,
    ] {
        let attrs = format!(
            r#"{managed} photoshop:Headline='say "hi" now' photoshop:Credit="{GOOGLE_CREDIT}""#
        );
        for strip in [false, true] {
            let out = export(&jpeg_xmp(&packet(&attrs, "")), PLAIN_JPG, strip);
            let text = String::from_utf8_lossy(&out.bytes).into_owned();
            assert!(text.contains("KEEP"), "strip={strip}");
            assert!(
                text.contains("say &quot;hi&quot; now") || text.contains(r#"'say "hi" now'"#),
                "strip={strip}"
            );
        }
    }
}

#[test]
fn ai_source_type_is_matched_by_suffix_and_per_text_node() {
    for children in [
        "<e:DigitalSourceType>digsrctype:trainedAlgorithmicMedia</e:DigitalSourceType>".to_string(),
        format!(
            r#"<e:DigitalSourceType rdf:parseType="Resource"><rdf:value>{CV}trainedAlgorithmicMedia</rdf:value><dc:source>note</dc:source></e:DigitalSourceType>"#
        ),
    ] {
        let (out, _) = run(&jpeg_xmp(&packet("", &children)));
        assert!(!out.contains("trainedAlgorithmicMedia"), "{children}");
        assert!(out.contains("KEEP"));
    }
}

#[test]
fn nested_attribute_heavy_xmp_does_not_multiply_the_work() {
    // ~60x the cost of one scan if every wrapper rescans its subtree. A PNG
    // source, because the packet is too big for one JPEG segment.
    let attrs: String = (0..4000).map(|i| format!(r#" a{i}="1""#)).collect();
    let nested = format!(
        "{}<dc:x{attrs}/>{}",
        "<photoshop:A>".repeat(50),
        "</photoshop:A>".repeat(50)
    );
    let xmp = [
        &b"XML:com.adobe.xmp\0\0\0\0\0"[..],
        packet("", &nested).as_bytes(),
    ]
    .concat();
    let source = png(png_chunk(b"iTXt", &xmp));
    let time = |strip| {
        let start = std::time::Instant::now();
        assert!(contains(&export(&source, PLAIN_PNG, strip).bytes, b"KEEP"));
        start.elapsed()
    };
    let (plain, stripped) = (time(false), time(true));
    assert!(stripped < plain * 10, "{stripped:?} vs {plain:?}");
}
