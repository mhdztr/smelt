#![cfg(feature = "native-full")]

use std::io::{Cursor, Read};

use lopdf::{Dictionary, Document as LopdfDoc, Stream};
use smelt_core::{
    Align, Block, Document, Format, Inline, Metadata, WriteError, read_document, writer_for,
};
use zip::{CompressionMethod, ZipArchive};

const ALL_FORMATS: [Format; 20] = [
    Format::Markdown,
    Format::Html,
    Format::Text,
    Format::Docx,
    Format::Pdf,
    Format::Epub,
    Format::Odt,
    Format::Rtf,
    Format::Csv,
    Format::Tsv,
    Format::Xlsx,
    Format::Ods,
    Format::Pptx,
    Format::Odp,
    Format::Latex,
    Format::Man,
    Format::Org,
    Format::Rst,
    Format::AsciiDoc,
    Format::Json,
];

fn is_zip_office(fmt: Format) -> bool {
    matches!(
        fmt,
        Format::Docx
            | Format::Odt
            | Format::Xlsx
            | Format::Ods
            | Format::Pptx
            | Format::Odp
            | Format::Epub
    )
}

fn needs_uncompressed_mimetype(fmt: Format) -> bool {
    matches!(fmt, Format::Odt | Format::Ods | Format::Odp | Format::Epub)
}

fn is_valid_xml10_char(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}'
    )
}

fn validate_entity(s: &str, ctx: &str) {
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            panic!(
                "{ctx}: unterminated entity reference near {:?}",
                &after[..after.len().min(20)]
            );
        };
        let ent = &after[..semi];
        let valid = matches!(ent, "amp" | "lt" | "gt" | "quot" | "apos")
            || ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .and_then(char::from_u32)
                .is_some_and(is_valid_xml10_char)
            || ent
                .strip_prefix('#')
                .and_then(|d| d.parse::<u32>().ok())
                .and_then(char::from_u32)
                .is_some_and(is_valid_xml10_char);
        assert!(valid, "{ctx}: invalid XML entity &{ent};");
        rest = &after[semi + 1..];
    }
}

fn assert_well_formed_xml(bytes: &[u8], ctx: &str) {
    let xml = std::str::from_utf8(bytes).unwrap_or_else(|e| panic!("{ctx}: invalid UTF-8: {e}"));
    for (idx, ch) in xml.char_indices() {
        assert!(
            is_valid_xml10_char(ch),
            "{ctx}: illegal XML 1.0 char U+{:04X} at byte {idx}",
            ch as u32
        );
    }

    let mut stack: Vec<&str> = Vec::new();
    let mut saw_root = false;
    let mut pos = 0;

    while pos < xml.len() {
        let rest = &xml[pos..];
        let Some(lt_rel) = rest.find('<') else {
            validate_entity(rest, ctx);
            break;
        };
        validate_entity(&rest[..lt_rel], ctx);
        let lt = pos + lt_rel;
        let after = &xml[lt..];

        if after.starts_with("<?") {
            let end = after
                .find("?>")
                .unwrap_or_else(|| panic!("{ctx}: unclosed PI at byte {lt}"));
            pos = lt + end + 2;
        } else if after.starts_with("<!--") {
            let end = after
                .find("-->")
                .unwrap_or_else(|| panic!("{ctx}: unclosed comment at byte {lt}"));
            pos = lt + end + 3;
        } else if after.starts_with("<![CDATA[") {
            let end = after
                .find("]]>")
                .unwrap_or_else(|| panic!("{ctx}: unclosed CDATA at byte {lt}"));
            pos = lt + end + 3;
        } else if let Some(close_after) = after.strip_prefix("</") {
            let gt = close_after
                .find('>')
                .unwrap_or_else(|| panic!("{ctx}: unclosed end tag at byte {lt}"));
            let name = close_after[..gt].trim();
            let top = stack
                .pop()
                .unwrap_or_else(|| panic!("{ctx}: unexpected closing tag </{name}>"));
            assert_eq!(
                top, name,
                "{ctx}: mismatched tag: opened <{top}>, closed </{name}>"
            );
            pos = lt + 2 + gt + 1;
        } else {
            // Opening or self-closing tag: scan respecting quoted attribute values.
            let bytes_after = after.as_bytes();
            let mut i = 1;
            let mut quote: Option<u8> = None;
            let mut gt_rel = None;
            while i < bytes_after.len() {
                let b = bytes_after[i];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    gt_rel = Some(i);
                    break;
                } else if b == b'<' {
                    panic!("{ctx}: unexpected '<' inside tag at byte {}", lt + i);
                }
                i += 1;
            }
            assert!(
                quote.is_none(),
                "{ctx}: unclosed attribute quote at byte {lt}"
            );
            let gt = gt_rel.unwrap_or_else(|| panic!("{ctx}: unclosed start tag at byte {lt}"));
            let raw_tag = &after[1..gt];
            let (inner, self_closing) = match raw_tag.trim_end().strip_suffix('/') {
                Some(trimmed) => (trimmed, true),
                None => (raw_tag, false),
            };
            let name_end = inner
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(inner.len());
            let name = &inner[..name_end];
            assert!(!name.is_empty(), "{ctx}: empty tag name at byte {lt}");

            // Validate attributes in the remainder of the tag.
            let mut attrs = inner[name_end..].trim_start();
            while !attrs.is_empty() {
                let eq = attrs
                    .find('=')
                    .unwrap_or_else(|| panic!("{ctx}: malformed attr in <{name}>: {attrs:?}"));
                let attr_name = attrs[..eq].trim();
                assert!(!attr_name.is_empty(), "{ctx}: empty attr name in <{name}>");
                let after_eq = attrs[eq + 1..].trim_start();
                let mut chs = after_eq.chars();
                let q = chs
                    .next()
                    .filter(|c| *c == '"' || *c == '\'')
                    .unwrap_or_else(|| panic!("{ctx}: unquoted attr {attr_name} in <{name}>"));
                let rest_val = &after_eq[1..];
                let end_q = rest_val
                    .find(q)
                    .unwrap_or_else(|| panic!("{ctx}: unterminated attr {attr_name} in <{name}>"));
                let val = &rest_val[..end_q];
                assert!(
                    !val.contains('<'),
                    "{ctx}: '<' in attr {attr_name} of <{name}>"
                );
                validate_entity(val, ctx);
                attrs = rest_val[end_q + 1..].trim_start();
            }

            if stack.is_empty() {
                saw_root = true;
            }
            if !self_closing {
                stack.push(name);
            }
            pos = lt + gt + 1;
        }
    }

    assert!(saw_root, "{ctx}: XML has no root element");
    assert!(
        stack.is_empty(),
        "{ctx}: unclosed XML tags at EOF: {stack:?}"
    );
}

fn assert_valid_zip_office(fmt: Format, bytes: &[u8], ctx: &str) {
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .unwrap_or_else(|e| panic!("{ctx}: invalid ZIP for {fmt:?}: {e}"));
    assert!(!zip.is_empty(), "{ctx}: empty ZIP for {fmt:?}");

    if needs_uncompressed_mimetype(fmt) {
        let first = zip.by_index(0).expect("first zip entry");
        assert_eq!(
            first.name(),
            "mimetype",
            "{ctx}: {fmt:?} first entry must be mimetype, got {}",
            first.name()
        );
        assert_eq!(
            first.compression(),
            CompressionMethod::Stored,
            "{ctx}: {fmt:?} mimetype must be Stored"
        );
    }

    let names: Vec<String> = (0..zip.len())
        .map(|i| zip.by_index(i).expect("entry").name().to_string())
        .collect();
    for name in names {
        if name.ends_with(".xml")
            || name.ends_with(".rels")
            || name.ends_with(".xhtml")
            || name.ends_with(".opf")
            || name.ends_with(".ncx")
        {
            let mut data = Vec::new();
            zip.by_name(&name)
                .expect("open entry")
                .read_to_end(&mut data)
                .expect("read entry");
            assert_well_formed_xml(&data, &format!("{ctx} [{name}]"));
        }
    }
}

fn validate_output(fmt: Format, bytes: &[u8], ctx: &str) {
    assert!(!bytes.is_empty(), "{ctx}: empty output");
    if is_zip_office(fmt) {
        assert_valid_zip_office(fmt, bytes, ctx);
    }
    if fmt == Format::Pdf {
        let loaded =
            LopdfDoc::load_mem(bytes).unwrap_or_else(|e| panic!("{ctx}: invalid PDF: {e}"));
        assert!(!loaded.get_pages().is_empty(), "{ctx}: PDF has zero pages");
    }
    let doc = read_document(fmt, bytes)
        .unwrap_or_else(|e| panic!("{ctx}: failed to re-read {fmt:?}: {e}"));
    doc.validate()
        .unwrap_or_else(|e| panic!("{ctx}: invalid IDM after re-reading {fmt:?}: {e}"));
}

#[test]
fn full_20x20_rich_document_matrix() {
    let rich_md = r#"# Quarterly Report

Intro with **bold**, *italic*, ~~strike~~, `code`, and [a link](https://example.com).

## Highlights

- Item one
- Item two

1. First
2. Second

> A quoted line.

```rust
fn main() { println!("hi"); }
```

---

| Region | Revenue | Notes |
| --- | --- | --- |
| APAC | 120 | Strong & steady |
| EMEA | 95 | Good <growth> |

Unicode: café, 日本語, مرحبا.
"#
    .as_bytes();
    let table_csv = b"Region,Revenue,Notes\nAPAC,120,Strong & steady\nEMEA,95,Good <growth>\n";

    let rich_doc = read_document(Format::Markdown, rich_md).expect("read rich md");
    let table_doc = read_document(Format::Csv, table_csv).expect("read table csv");

    let mut seeds: Vec<(Format, Vec<u8>)> = Vec::new();
    for fmt in ALL_FORMATS {
        let src = if matches!(fmt, Format::Csv | Format::Tsv) {
            &table_doc
        } else {
            &rich_doc
        };
        let bytes = writer_for(fmt)
            .expect("writer")
            .write(src, fmt)
            .unwrap_or_else(|e| panic!("seed write {fmt:?}: {e}"));
        validate_output(fmt, &bytes, &format!("seed({fmt:?})"));
        seeds.push((fmt, bytes));
    }

    for (src_fmt, src_bytes) in &seeds {
        let parsed = read_document(*src_fmt, src_bytes)
            .unwrap_or_else(|e| panic!("read seed {src_fmt:?}: {e}"));
        for dst_fmt in ALL_FORMATS {
            let ctx = format!("{src_fmt:?} -> {dst_fmt:?}");
            let res = writer_for(dst_fmt).expect("writer").write(&parsed, dst_fmt);
            match res {
                Ok(out) => validate_output(dst_fmt, &out, &ctx),
                Err(WriteError::Serialize { message, .. })
                    if matches!(dst_fmt, Format::Csv | Format::Tsv)
                        && message.contains("requires exactly one table block") => {}
                Err(e) => panic!("{ctx}: unexpected write error: {e}"),
            }
        }
    }
}

#[test]
fn full_20x20_table_document_matrix() {
    let table_csv = b"Region,Revenue,Notes\nAPAC,120,Strong & steady\nEMEA,95,\"Quoted, <tag>\"\n";
    let table_doc = read_document(Format::Csv, table_csv).expect("read table csv");

    let mut seeds: Vec<(Format, Vec<u8>)> = Vec::new();
    for fmt in ALL_FORMATS {
        let bytes = writer_for(fmt)
            .expect("writer")
            .write(&table_doc, fmt)
            .unwrap_or_else(|e| panic!("table seed write {fmt:?}: {e}"));
        validate_output(fmt, &bytes, &format!("table_seed({fmt:?})"));
        seeds.push((fmt, bytes));
    }

    for (src_fmt, src_bytes) in &seeds {
        let parsed = read_document(*src_fmt, src_bytes)
            .unwrap_or_else(|e| panic!("read table seed {src_fmt:?}: {e}"));
        let is_single_table = matches!(parsed.blocks.as_slice(), [Block::Table { .. }]);
        for dst_fmt in ALL_FORMATS {
            let ctx = format!("table {src_fmt:?} -> {dst_fmt:?}");
            let res = writer_for(dst_fmt).expect("writer").write(&parsed, dst_fmt);
            match res {
                Ok(out) => validate_output(dst_fmt, &out, &ctx),
                Err(WriteError::Serialize { message, .. })
                    if matches!(dst_fmt, Format::Csv | Format::Tsv)
                        && !is_single_table
                        && message.contains("requires exactly one table block") => {}
                Err(e) => panic!("{ctx}: unexpected error: {e}"),
            }
        }
    }
}

#[test]
fn xml_writers_strip_illegal_control_characters() {
    let bad = "A\x00B\x01C\x07D\x0BE\x0CF\x1FG\u{FFFE}H";
    let doc = Document {
        meta: Metadata {
            title: Some(format!("Title {bad}")),
            author: Some(format!("Author {bad}")),
        },
        blocks: vec![
            Block::Heading {
                level: 1,
                inlines: vec![Inline::Text(format!("Head {bad}"))],
            },
            Block::Paragraph {
                inlines: vec![Inline::Text(format!("Body {bad}"))],
            },
            Block::CodeBlock {
                lang: Some(format!("rs{bad}")),
                text: format!("line1 {bad}\nline2 {bad}"),
            },
            Block::Rule,
            Block::Table {
                align: vec![Align::Left, Align::Right],
                header: vec![
                    vec![Inline::Text(format!("Col{bad}"))],
                    vec![Inline::Text("Val".to_string())],
                ],
                rows: vec![vec![
                    vec![Inline::Text(format!("R1{bad}"))],
                    vec![Inline::Text("42".to_string())],
                ]],
            },
        ],
    };

    for fmt in ALL_FORMATS.into_iter().filter(|f| is_zip_office(*f)) {
        let bytes = writer_for(fmt)
            .expect("writer")
            .write(&doc, fmt)
            .unwrap_or_else(|e| panic!("write {fmt:?}: {e}"));
        assert_valid_zip_office(fmt, &bytes, &format!("control_chars({fmt:?})"));
    }
}

#[test]
fn indirect_resources_pdf_to_docx_is_valid() {
    let mut pdf = LopdfDoc::with_version("1.5");
    let pages_id = pdf.new_object_id();

    let cmap_title = pdf.add_object(Stream::new(
        Dictionary::new(),
        b"beginbfchar\n<01><0052> <02><0065> <03><0061> <04><006C>\n<05><0020>\n<06><004C> <07><004F>\n<08><0054> <09><0069> <0A><0074>\nendbfchar".to_vec(),
    ));
    let f1 = pdf.add_object(Dictionary::from_iter(vec![
        ("Type", "Font".into()),
        ("Subtype", "TrueType".into()),
        ("ToUnicode", cmap_title.into()),
    ]));
    let cmap_body = pdf.add_object(Stream::new(
        Dictionary::new(),
        b"beginbfchar\n<01><0048> <02><0065> <03><006C> <04><006F> <05><0020>\nendbfchar".to_vec(),
    ));
    let f2 = pdf.add_object(Dictionary::from_iter(vec![
        ("Type", "Font".into()),
        ("Subtype", "TrueType".into()),
        ("ToUnicode", cmap_body.into()),
    ]));
    let cmap_world = pdf.add_object(Stream::new(
        Dictionary::new(),
        b"beginbfchar\n<01><0077> <02><006F> <03><0072> <04><006C> <05><0064>\nendbfchar".to_vec(),
    ));
    let f3 = pdf.add_object(Dictionary::from_iter(vec![
        ("Type", "Font".into()),
        ("Subtype", "TrueType".into()),
        ("ToUnicode", cmap_world.into()),
    ]));
    let fonts_id = pdf.add_object(Dictionary::from_iter(vec![
        ("F1", f1.into()),
        ("F2", f2.into()),
        ("F3", f3.into()),
    ]));
    let res_id = pdf.add_object(Dictionary::from_iter(vec![("Font", fonts_id.into())]));
    let content = b"BT 56.8 778.989 Td /F1 24 Tf [<01>1<02030405>-1<060705>-1<08090A0402>] TJ ET\n\
                    BT 56.8 748.589 Td /F2 12 Tf [<010203030405>] TJ ET\n\
                    BT 86.45 748.589 Td /F3 12 Tf [<0102030405>] TJ ET";
    let c_id = pdf.add_object(Stream::new(Dictionary::new(), content.to_vec()));
    let page_id = pdf.add_object(Dictionary::from_iter(vec![
        ("Type", "Page".into()),
        ("Parent", pages_id.into()),
        ("Resources", res_id.into()),
        ("Contents", c_id.into()),
        (
            "MediaBox",
            vec![0.into(), 0.into(), 595.into(), 842.into()].into(),
        ),
    ]));
    pdf.objects.insert(
        pages_id,
        Dictionary::from_iter(vec![
            ("Type", "Pages".into()),
            ("Kids", vec![page_id.into()].into()),
            ("Count", 1.into()),
        ])
        .into(),
    );
    let catalog_id = pdf.add_object(Dictionary::from_iter(vec![
        ("Type", "Catalog".into()),
        ("Pages", pages_id.into()),
    ]));
    pdf.trailer.set("Root", catalog_id);

    let mut pdf_bytes = Vec::new();
    pdf.save_to(&mut pdf_bytes).expect("save pdf");

    let doc = read_document(Format::Pdf, &pdf_bytes).expect("read pdf");
    let docx_bytes = writer_for(Format::Docx)
        .expect("docx writer")
        .write(&doc, Format::Docx)
        .expect("write docx");
    assert_valid_zip_office(Format::Docx, &docx_bytes, "pdf->docx");

    let back = read_document(Format::Docx, &docx_bytes).expect("re-read docx");
    let txt = String::from_utf8(
        writer_for(Format::Text)
            .expect("txt writer")
            .write(&back, Format::Text)
            .expect("write txt"),
    )
    .expect("utf8");
    assert!(txt.contains("Real LO Title"), "got: {txt:?}");
    assert!(txt.contains("Hello world"), "got: {txt:?}");
    assert!(
        !txt.chars().any(|c| c < '\x20' && c != '\n' && c != '\t'),
        "control char leaked: {txt:?}"
    );
}
