//! PDF converter: lopdf stream/operator/ToUnicode CMap extraction,
//! text-layer writing, and searchable PDF text-layer injection.

use std::collections::HashMap;

use lopdf::content::Content;
use lopdf::{Dictionary, Document as LopdfDoc, Object, ObjectId, Stream};
#[cfg(feature = "rayon")]
use rayon::prelude::*;
use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The pdf reader.
pub struct PdfReader;

/// The pdf writer.
pub struct PdfWriter;

impl Reader for PdfReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let doc = LopdfDoc::load_mem(input).map_err(|e| ReadError::Parse {
            format: "pdf".to_string(),
            message: format!("pdf parse error: {e}"),
        })?;

        let meta = extract_metadata(&doc);
        let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
        if pages.is_empty() {
            return Err(ReadError::Parse {
                format: "pdf".to_string(),
                message: "empty pdf".to_string(),
            });
        }

        // Page-parallel content stream decoding with rayon when enabled.
        #[cfg(feature = "rayon")]
        let page_texts: Vec<Option<String>> = pages
            .par_iter()
            .map(|&(_num, page_id)| extract_page_text(&doc, page_id))
            .collect();
        #[cfg(not(feature = "rayon"))]
        let page_texts: Vec<Option<String>> = pages
            .iter()
            .map(|&(_num, page_id)| extract_page_text(&doc, page_id))
            .collect();

        let mut blocks: Vec<Block> = Vec::new();
        for text in page_texts.into_iter().flatten() {
            for para in text.split("\n\n") {
                let cleaned = para
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !cleaned.is_empty() {
                    blocks.push(Block::Paragraph {
                        inlines: vec![Inline::Text(cleaned)],
                    });
                }
            }
        }

        if blocks.is_empty() {
            return Err(ReadError::Parse {
                format: "pdf".to_string(),
                message: "no text content extracted from pdf".to_string(),
            });
        }

        Ok(Document { meta, blocks })
    }
}

fn extract_metadata(doc: &LopdfDoc) -> Metadata {
    let mut meta = Metadata::default();
    let Ok(info_ref) = doc.trailer.get(b"Info") else {
        return meta;
    };
    let Ok(info) = resolve_dict(doc, info_ref) else {
        return meta;
    };
    if let Ok(obj) = info.get(b"Title") {
        let val = decode_pdf_object_string(obj);
        if !val.trim().is_empty() {
            meta.title = Some(val.trim().to_string());
        }
    }
    if let Ok(obj) = info.get(b"Author") {
        let val = decode_pdf_object_string(obj);
        if !val.trim().is_empty() {
            meta.author = Some(val.trim().to_string());
        }
    }
    meta
}

fn resolve_dict<'a>(doc: &'a LopdfDoc, obj: &'a Object) -> Result<&'a Dictionary, ()> {
    match obj {
        Object::Dictionary(d) => Ok(d),
        Object::Reference(id) => doc.get_dictionary(*id).map_err(|_| ()),
        _ => Err(()),
    }
}

fn extract_page_text(doc: &LopdfDoc, page_id: ObjectId) -> Option<String> {
    let content_bytes = doc.get_page_content(page_id).ok()?;
    let content = Content::decode(&content_bytes).ok()?;
    let cmaps = collect_page_cmaps(doc, page_id);

    let mut out = String::new();
    let mut current_font: Option<Vec<u8>> = None;
    let mut in_text = false;
    let mut current_y: Option<f64> = None;

    for op in &content.operations {
        match op.operator.as_str() {
            "BT" => {
                in_text = true;
            }
            "ET" => {
                in_text = false;
                if !out.ends_with("\n\n") && !out.is_empty() {
                    out.push_str("\n\n");
                }
            }
            "Tf" if in_text => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    current_font = Some(name.clone());
                }
            }
            "Td" | "TD" if in_text => {
                if let Some(dy) = op.operands.get(1).and_then(obj_to_f64) {
                    push_vertical_break(&mut out, dy);
                }
            }
            "Tm" if in_text => {
                if let Some(new_y) = op.operands.get(5).and_then(obj_to_f64) {
                    if let Some(prev_y) = current_y {
                        let dy = new_y - prev_y;
                        push_vertical_break(&mut out, dy);
                    }
                    current_y = Some(new_y);
                }
            }
            "T*" if in_text => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
            }
            "Tj" if in_text => {
                if let Some(obj) = op.operands.first() {
                    let cmap = current_font.as_ref().and_then(|f| cmaps.get(f.as_slice()));
                    push_pdf_string(&mut out, obj, cmap);
                }
            }
            "'" if in_text => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                if let Some(obj) = op.operands.first() {
                    let cmap = current_font.as_ref().and_then(|f| cmaps.get(f.as_slice()));
                    push_pdf_string(&mut out, obj, cmap);
                }
            }
            "\"" if in_text => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                if let Some(obj) = op.operands.get(2) {
                    let cmap = current_font.as_ref().and_then(|f| cmaps.get(f.as_slice()));
                    push_pdf_string(&mut out, obj, cmap);
                }
            }
            "TJ" if in_text => {
                if let Some(Object::Array(items)) = op.operands.first() {
                    let cmap = current_font.as_ref().and_then(|f| cmaps.get(f.as_slice()));
                    for item in items {
                        match item {
                            Object::String(..) => push_pdf_string(&mut out, item, cmap),
                            other => {
                                // Negative kerning adjustment larger than ~120 units separates words.
                                if let Some(adj) = obj_to_f64(other)
                                    && adj < -120.0
                                    && !out.ends_with(' ')
                                    && !out.ends_with('\n')
                                {
                                    out.push(' ');
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn push_vertical_break(out: &mut String, dy: f64) {
    if out.is_empty() {
        return;
    }
    let abs = dy.abs();
    if abs >= 20.0 {
        if !out.ends_with("\n\n") {
            if out.ends_with('\n') {
                out.push('\n');
            } else {
                out.push_str("\n\n");
            }
        }
    } else if abs >= 2.0 && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn obj_to_f64(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(f64::from(*r)),
        _ => None,
    }
}

fn push_pdf_string(out: &mut String, obj: &Object, cmap: Option<&HashMap<Vec<u8>, String>>) {
    let Object::String(bytes, _) = obj else {
        return;
    };
    if let Some(map) = cmap {
        let mut decoded = String::new();
        let mut i = 0;
        while i < bytes.len() {
            if i + 2 <= bytes.len()
                && let Some(ch) = map.get(&bytes[i..i + 2])
            {
                decoded.push_str(ch);
                i += 2;
                continue;
            }
            if let Some(ch) = map.get(&bytes[i..i + 1]) {
                decoded.push_str(ch);
                i += 1;
                continue;
            }
            let b = bytes[i];
            if (0x20..0x7f).contains(&b) {
                decoded.push(b as char);
            }
            i += 1;
        }
        out.push_str(&decoded);
        return;
    }
    out.push_str(&decode_pdf_bytes(bytes));
}

fn decode_pdf_object_string(obj: &Object) -> String {
    match obj {
        Object::String(bytes, _) => decode_pdf_bytes(bytes),
        _ => String::new(),
    }
}

fn decode_pdf_bytes(bytes: &[u8]) -> String {
    // UTF-16BE BOM
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (chunks, _) = bytes[2..].as_chunks::<2>();
        let units: Vec<u16> = chunks
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // UTF-8 BOM or valid UTF-8
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(slice) {
        return s.to_string();
    }
    // Fallback PDFDocEncoding / Latin-1
    bytes.iter().map(|&b| b as char).collect()
}

fn collect_page_cmaps(
    doc: &LopdfDoc,
    page_id: ObjectId,
) -> HashMap<Vec<u8>, HashMap<Vec<u8>, String>> {
    let mut result = HashMap::new();
    let Ok((Some(resources), _)) = doc.get_page_resources(page_id) else {
        return result;
    };
    let Ok(fonts_obj) = resources.get(b"Font") else {
        return result;
    };
    let Ok(fonts) = resolve_dict(doc, fonts_obj) else {
        return result;
    };
    for (font_name, font_ref) in fonts.iter() {
        let Ok(font_dict) = resolve_dict(doc, font_ref) else {
            continue;
        };
        let Ok(to_uni_ref) = font_dict.get(b"ToUnicode") else {
            continue;
        };
        let stream = match to_uni_ref {
            Object::Stream(s) => s,
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(Object::Stream(s)) => s,
                _ => continue,
            },
            _ => continue,
        };
        let data = stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone());
        let map = parse_tounicode_cmap(&data);
        if !map.is_empty() {
            result.insert(font_name.clone(), map);
        }
    }
    result
}

fn parse_tounicode_cmap(data: &[u8]) -> HashMap<Vec<u8>, String> {
    let mut map = HashMap::new();
    let text = String::from_utf8_lossy(data);
    let mut in_bfchar = false;
    let mut in_bfrange = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.ends_with("beginbfchar") {
            in_bfchar = true;
            continue;
        }
        if line == "endbfchar" {
            in_bfchar = false;
            continue;
        }
        if line.ends_with("beginbfrange") {
            in_bfrange = true;
            continue;
        }
        if line == "endbfrange" {
            in_bfrange = false;
            continue;
        }

        if in_bfchar {
            let tokens = extract_angle_hex_tokens(line);
            if tokens.len() >= 2
                && let (Some(src), Some(dst)) =
                    (decode_hex(tokens[0]), decode_utf16be_hex(tokens[1]))
            {
                map.insert(src, dst);
            }
        } else if in_bfrange {
            let tokens = extract_angle_hex_tokens(line);
            if tokens.len() >= 3
                && let (Some(start), Some(end), Some(dst_start)) = (
                    decode_hex(tokens[0]),
                    decode_hex(tokens[1]),
                    decode_hex(tokens[2]),
                )
                && start.len() == end.len()
                && !start.is_empty()
                && dst_start.len() >= 2
            {
                let mut src_val = bytes_to_u32(&start);
                let end_val = bytes_to_u32(&end);
                let mut dst_val = u16::from_be_bytes([dst_start[0], dst_start[1]]) as u32;
                let width = start.len();
                let mut count = 0u32;
                while src_val <= end_val && count < 4096 {
                    let src_bytes = u32_to_bytes(src_val, width);
                    if let Some(ch) = char::from_u32(dst_val) {
                        map.insert(src_bytes, ch.to_string());
                    }
                    src_val += 1;
                    dst_val += 1;
                    count += 1;
                }
            }
        }
    }
    map
}

fn extract_angle_hex_tokens(line: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            break;
        };
        tokens.push(after[..close].trim());
        rest = &after[close + 1..];
    }
    tokens
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for i in (0..clean.len()).step_by(2) {
        let b = u8::from_str_radix(&clean[i..i + 2], 16).ok()?;
        out.push(b);
    }
    Some(out)
}

fn decode_utf16be_hex(s: &str) -> Option<String> {
    let bytes = decode_hex(s)?;
    if bytes.len() % 2 == 0 {
        let (chunks, _) = bytes.as_chunks::<2>();
        let units: Vec<u16> = chunks
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units))
    } else {
        Some(bytes.into_iter().map(|b| b as char).collect())
    }
}

fn bytes_to_u32(b: &[u8]) -> u32 {
    let mut v = 0u32;
    for &byte in b.iter().take(4) {
        v = (v << 8) | u32::from(byte);
    }
    v
}

fn u32_to_bytes(v: u32, width: usize) -> Vec<u8> {
    let full = v.to_be_bytes();
    full[4 - width.min(4)..].to_vec()
}

/// Inject an invisible searchable text layer (`3 Tr`) onto each page of an
/// existing PDF using `lopdf`, preserving the visual page content.
pub fn inject_searchable_text_layer(
    pdf_bytes: &[u8],
    page_texts: &[String],
) -> Result<Vec<u8>, WriteError> {
    let mut doc = LopdfDoc::load_mem(pdf_bytes).map_err(|e| WriteError::Serialize {
        format: "pdf".to_string(),
        message: format!("pdf load error: {e}"),
    })?;

    let pages: Vec<(u32, ObjectId)> = doc.get_pages().into_iter().collect();
    if pages.is_empty() {
        return Err(WriteError::Serialize {
            format: "pdf".to_string(),
            message: "empty pdf".to_string(),
        });
    }

    let font_id = doc.add_object(Dictionary::from_iter(vec![
        ("Type", "Font".into()),
        ("Subtype", "Type1".into()),
        ("BaseFont", "Helvetica".into()),
    ]));

    for (idx, (_num, page_id)) in pages.iter().enumerate() {
        let Some(text) = page_texts.get(idx) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }

        // Register our font under a collision-free name on the page.
        let font_key = b"SmeltOcrF1".to_vec();
        let res_id = {
            let page_dict =
                doc.get_dictionary_mut(*page_id)
                    .map_err(|e| WriteError::Serialize {
                        format: "pdf".to_string(),
                        message: format!("page dictionary error: {e}"),
                    })?;
            match page_dict.get(b"Resources").ok().cloned() {
                Some(Object::Reference(rid)) => Some(rid),
                Some(Object::Dictionary(mut d)) => {
                    let mut fonts = d
                        .get(b"Font")
                        .ok()
                        .and_then(|o| o.as_dict().ok())
                        .cloned()
                        .unwrap_or_default();
                    fonts.set(font_key.clone(), font_id);
                    d.set("Font", fonts);
                    page_dict.set("Resources", d);
                    None
                }
                _ => {
                    let mut fonts = Dictionary::new();
                    fonts.set(font_key.clone(), font_id);
                    let mut d = Dictionary::new();
                    d.set("Font", fonts);
                    page_dict.set("Resources", d);
                    None
                }
            }
        };
        if let Some(rid) = res_id {
            let fonts_ref = if let Ok(res_dict) = doc.get_dictionary_mut(rid) {
                match res_dict.get(b"Font").ok().cloned() {
                    Some(Object::Reference(frid)) => Some(frid),
                    Some(Object::Dictionary(mut fonts)) => {
                        fonts.set(font_key.clone(), font_id);
                        res_dict.set("Font", fonts);
                        None
                    }
                    _ => {
                        let mut fonts = Dictionary::new();
                        fonts.set(font_key.clone(), font_id);
                        res_dict.set("Font", fonts);
                        None
                    }
                }
            } else {
                None
            };
            if let Some(frid) = fonts_ref
                && let Ok(fonts) = doc.get_dictionary_mut(frid)
            {
                fonts.set(font_key.clone(), font_id);
            }
        }

        // Build invisible text layer (`3 Tr` = neither fill nor stroke, selectable/searchable).
        let mut layer = String::from("\nq\nBT\n3 Tr\n/SmeltOcrF1 10 Tf\n12 TL\n36 780 Td\n");
        for line in text.lines() {
            layer.push_str(&format!("({}) Tj T*\n", escape_pdf_str(line)));
        }
        layer.push_str("ET\nQ\n");

        let layer_id = doc.add_object(Stream::new(Dictionary::new(), layer.into_bytes()));
        let page_dict = doc
            .get_dictionary_mut(*page_id)
            .map_err(|e| WriteError::Serialize {
                format: "pdf".to_string(),
                message: format!("page dictionary error: {e}"),
            })?;
        match page_dict.get(b"Contents").ok().cloned() {
            Some(Object::Reference(cid)) => {
                page_dict.set("Contents", Object::Array(vec![cid.into(), layer_id.into()]));
            }
            Some(Object::Array(mut arr)) => {
                arr.push(layer_id.into());
                page_dict.set("Contents", Object::Array(arr));
            }
            _ => {
                page_dict.set("Contents", layer_id);
            }
        }
    }

    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| WriteError::Serialize {
        format: "pdf".to_string(),
        message: format!("pdf save error: {e}"),
    })?;
    Ok(out)
}

impl Writer for PdfWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut doc_pdf = LopdfDoc::with_version("1.5");
        let pages_id = doc_pdf.new_object_id();
        let font_f1 = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Helvetica".into()),
        ]));
        let font_f2 = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Helvetica-Bold".into()),
        ]));
        let resources_id = doc_pdf.add_object(Dictionary::from_iter(vec![(
            "Font",
            Dictionary::from_iter(vec![("F1", font_f1.into()), ("F2", font_f2.into())]).into(),
        )]));

        let mut content = String::from("BT 50 780 Td /F1 11 Tf 14 TL\n");

        for block in &doc.blocks {
            match block {
                Block::Heading { level, inlines } => {
                    let text = inlines_to_text(inlines);
                    let (font_size, leading) = match level {
                        1 => (18, 22),
                        2 => (15, 18),
                        _ => (13, 16),
                    };
                    content.push_str(&format!("/F2 {} Tf {} TL\n", font_size, leading));
                    for line in text.lines() {
                        let escaped = escape_pdf_str(line);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    content.push_str("/F1 11 Tf 14 TL T*\n");
                }
                Block::Paragraph { inlines } => {
                    let text = inlines_to_text(inlines);
                    for line in text.lines() {
                        let escaped = escape_pdf_str(line);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    content.push_str("T*\n");
                }
                Block::CodeBlock { text, .. } => {
                    for line in text.lines() {
                        let escaped = escape_pdf_str(line);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    content.push_str("T*\n");
                }
                Block::List { .. } => {
                    let text = block_to_text(block);
                    for line in text.lines() {
                        let escaped = escape_pdf_str(line);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    content.push_str("T*\n");
                }
                Block::Table { header, rows, .. } => {
                    if !header.is_empty() {
                        let header_str = header
                            .iter()
                            .map(|cell| inlines_to_text(cell))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        let escaped = escape_pdf_str(&header_str);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    for row in rows {
                        let row_str = row
                            .iter()
                            .map(|cell| inlines_to_text(cell))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        let escaped = escape_pdf_str(&row_str);
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                    }
                    content.push_str("T*\n");
                }
                Block::Blockquote { blocks } => {
                    for b in blocks {
                        let text = block_to_text(b);
                        for line in text.lines() {
                            let escaped = escape_pdf_str(&format!("> {}", line));
                            content.push_str(&format!("({}) Tj T*\n", escaped));
                        }
                    }
                    content.push_str("T*\n");
                }
                Block::Rule => {
                    content.push_str(&format!(
                        "({}) Tj T*\n",
                        escape_pdf_str("----------------------------------------")
                    ));
                }
                Block::Image { alt, .. } => {
                    if !alt.is_empty() {
                        let escaped = escape_pdf_str(&format!("[Image: {}]", alt));
                        content.push_str(&format!("({}) Tj T*\n", escaped));
                        content.push_str("T*\n");
                    }
                }
            }
        }
        content.push_str("ET\n");

        let content_id = doc_pdf.add_object(Stream::new(Dictionary::new(), content.into_bytes()));
        let page_id = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Page".into()),
            ("Parent", pages_id.into()),
            ("Contents", content_id.into()),
            (
                "MediaBox",
                vec![0.into(), 0.into(), 595.into(), 842.into()].into(),
            ),
            ("Resources", resources_id.into()),
        ]));
        doc_pdf.objects.insert(
            pages_id,
            Dictionary::from_iter(vec![
                ("Type", "Pages".into()),
                ("Kids", vec![page_id.into()].into()),
                ("Count", 1.into()),
            ])
            .into(),
        );
        let catalog_id = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Catalog".into()),
            ("Pages", pages_id.into()),
        ]));
        doc_pdf.trailer.set("Root", catalog_id);

        if doc.meta.title.is_some() || doc.meta.author.is_some() {
            let mut info = Dictionary::new();
            if let Some(ref title) = doc.meta.title {
                info.set("Title", Object::string_literal(title.as_str()));
            }
            if let Some(ref author) = doc.meta.author {
                info.set("Author", Object::string_literal(author.as_str()));
            }
            let info_id = doc_pdf.add_object(info);
            doc_pdf.trailer.set("Info", info_id);
        }

        let mut buffer = Vec::new();
        doc_pdf
            .save_to(&mut buffer)
            .map_err(|e| WriteError::Serialize {
                format: "pdf".to_string(),
                message: format!("pdf write error: {e}"),
            })?;
        Ok(buffer)
    }
}

fn escape_pdf_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\r' | '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

fn block_to_text(block: &Block) -> String {
    match block {
        Block::Heading { inlines, .. } => inlines_to_text(inlines),
        Block::Paragraph { inlines } => inlines_to_text(inlines),
        Block::List {
            items,
            ordered,
            start,
        } => {
            let mut idx = *start;
            let mut lines = Vec::new();
            for item in items {
                let bullet = if *ordered {
                    let b = format!("{}. ", idx);
                    idx += 1;
                    b
                } else {
                    "- ".to_string()
                };
                for (i, b) in item.iter().enumerate() {
                    let t = block_to_text(b);
                    for (j, line) in t.lines().enumerate() {
                        let prefix = if i == 0 && j == 0 { &bullet } else { "  " };
                        lines.push(format!("{}{}", prefix, line));
                    }
                }
            }
            lines.join("\n")
        }
        Block::CodeBlock { text, .. } => text.clone(),
        Block::Table { header, rows, .. } => {
            let mut tbl = Vec::new();
            if !header.is_empty() {
                let header_str = header
                    .iter()
                    .map(|cell| inlines_to_text(cell))
                    .collect::<Vec<_>>()
                    .join(" | ");
                tbl.push(header_str);
            }
            for row in rows {
                let row_str = row
                    .iter()
                    .map(|cell| inlines_to_text(cell))
                    .collect::<Vec<_>>()
                    .join(" | ");
                tbl.push(row_str);
            }
            tbl.join("\n")
        }
        Block::Image { alt, .. } => {
            if alt.is_empty() {
                String::new()
            } else {
                format!("[Image: {}]", alt)
            }
        }
        Block::Rule => "----------------------------------------".to_string(),
        Block::Blockquote { blocks } => blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn inlines_to_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) => s.push_str(t),
            Inline::Code(t) => s.push_str(t),
            Inline::Strong(inner) | Inline::Emph(inner) | Inline::Strikethrough(inner) => {
                s.push_str(&inlines_to_text(inner))
            }
            Inline::Link { inlines, .. } => s.push_str(&inlines_to_text(inlines)),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idm::{Align, Metadata};

    #[test]
    fn pdf_writer_and_reader_roundtrip_blocks() {
        let doc = Document {
            meta: Metadata {
                title: Some("PDF Test".to_string()),
                author: Some("smelt".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Main Heading".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("A simple paragraph.".to_string())],
                },
                Block::Table {
                    align: vec![Align::Left, Align::Left],
                    header: vec![
                        vec![Inline::Text("Header 1".to_string())],
                        vec![Inline::Text("Header 2".to_string())],
                    ],
                    rows: vec![vec![
                        vec![Inline::Text("Val 1".to_string())],
                        vec![Inline::Text("Val 2".to_string())],
                    ]],
                },
            ],
        };

        let writer = PdfWriter;
        let bytes = writer.write(&doc, Format::Pdf).expect("write pdf");
        assert!(bytes.starts_with(b"%PDF-"));

        let reader = PdfReader;
        let parsed = reader.read(&bytes, Format::Pdf).expect("read pdf");
        assert_eq!(parsed.meta.title.as_deref(), Some("PDF Test"));
        assert_eq!(parsed.meta.author.as_deref(), Some("smelt"));
        let all_text = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all_text.contains("Main Heading"),
            "contains heading: {all_text}"
        );
        assert!(
            all_text.contains("A simple paragraph"),
            "contains paragraph: {all_text}"
        );
        assert!(
            all_text.contains("Header 1"),
            "contains table cell: {all_text}"
        );
    }

    #[test]
    fn pdf_reader_decodes_flate_compressed_multipage_and_tj_arrays() {
        let mut doc = LopdfDoc::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Helvetica".into()),
        ]));
        let res_id = doc.add_object(Dictionary::from_iter(vec![(
            "Font",
            Dictionary::from_iter(vec![("F1", font_id.into())]).into(),
        )]));

        let mut p1 = Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 750 Td [(Hello) -250 (World)] TJ ET".to_vec(),
        );
        p1.compress().expect("compress page 1");
        let c1 = doc.add_object(p1);
        let page1 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Page".into()),
            ("Parent", pages_id.into()),
            ("Contents", c1.into()),
            (
                "MediaBox",
                vec![0.into(), 0.into(), 595.into(), 842.into()].into(),
            ),
            ("Resources", res_id.into()),
        ]));

        let mut p2 = Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 750 Td (Second page escaped \\(ok\\)) Tj ET".to_vec(),
        );
        p2.compress().expect("compress page 2");
        let c2 = doc.add_object(p2);
        let page2 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Page".into()),
            ("Parent", pages_id.into()),
            ("Contents", c2.into()),
            (
                "MediaBox",
                vec![0.into(), 0.into(), 595.into(), 842.into()].into(),
            ),
            ("Resources", res_id.into()),
        ]));

        doc.objects.insert(
            pages_id,
            Dictionary::from_iter(vec![
                ("Type", "Pages".into()),
                ("Kids", vec![page1.into(), page2.into()].into()),
                ("Count", 2.into()),
            ])
            .into(),
        );
        let catalog_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Catalog".into()),
            ("Pages", pages_id.into()),
        ]));
        doc.trailer.set("Root", catalog_id);

        let mut buf = Vec::new();
        doc.save_to(&mut buf).expect("save pdf");

        let parsed = PdfReader.read(&buf, Format::Pdf).expect("read compressed");
        let joined = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n---\n");
        assert!(joined.contains("Hello World"), "got: {joined}");
        assert!(joined.contains("Second page escaped (ok)"), "got: {joined}");
    }

    #[test]
    fn searchable_pdf_layer_roundtrips_through_reader() {
        let mut doc = LopdfDoc::with_version("1.5");
        let pages_id = doc.new_object_id();
        let blank_content = doc.add_object(Stream::new(Dictionary::new(), Vec::new()));
        let page_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Page".into()),
            ("Parent", pages_id.into()),
            ("Contents", blank_content.into()),
            (
                "MediaBox",
                vec![0.into(), 0.into(), 595.into(), 842.into()].into(),
            ),
        ]));
        doc.objects.insert(
            pages_id,
            Dictionary::from_iter(vec![
                ("Type", "Pages".into()),
                ("Kids", vec![page_id.into()].into()),
                ("Count", 1.into()),
            ])
            .into(),
        );
        let catalog_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Catalog".into()),
            ("Pages", pages_id.into()),
        ]));
        doc.trailer.set("Root", catalog_id);

        let mut raw = Vec::new();
        doc.save_to(&mut raw).expect("save blank pdf");

        let searchable =
            inject_searchable_text_layer(&raw, &["Scanned invoice total 42.00".to_string()])
                .expect("inject layer");
        let parsed = PdfReader
            .read(&searchable, Format::Pdf)
            .expect("read searchable pdf");
        let text = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Scanned invoice total 42.00"), "got: {text}");
    }
}
