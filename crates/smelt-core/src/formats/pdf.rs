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

const MAX_XOBJECT_DEPTH: usize = 8;

type FontCmap = HashMap<Vec<u8>, String>;
type FontCmaps = HashMap<Vec<u8>, FontCmap>;

struct TextCursor {
    in_text: bool,
    current_font: Option<Vec<u8>>,
    tm_y: f64,
    leading: f64,
    last_y: Option<f64>,
}

impl TextCursor {
    fn new() -> Self {
        Self {
            in_text: false,
            current_font: None,
            tm_y: 0.0,
            leading: 0.0,
            last_y: None,
        }
    }

    fn emit_chunk(&mut self, out: &mut String, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        if let Some(prev_y) = self.last_y {
            push_vertical_break(out, self.tm_y - prev_y);
        }
        out.push_str(chunk);
        self.last_y = Some(self.tm_y);
    }
}

fn extract_page_text(doc: &LopdfDoc, page_id: ObjectId) -> Option<String> {
    let content_bytes = doc.get_page_content(page_id).ok()?;
    let mut cmaps = FontCmaps::new();
    let mut xobjects: HashMap<Vec<u8>, ObjectId> = HashMap::new();
    if let Ok((res_opt, res_ids)) = doc.get_page_resources(page_id) {
        if let Some(dict) = res_opt {
            collect_cmaps_from_dict(doc, dict, &mut cmaps);
            collect_xobjects_from_dict(doc, dict, &mut xobjects);
        }
        for rid in res_ids {
            if let Ok(dict) = doc.get_dictionary(rid) {
                collect_cmaps_from_dict(doc, dict, &mut cmaps);
                collect_xobjects_from_dict(doc, dict, &mut xobjects);
            }
        }
    }

    let mut out = String::new();
    let mut cursor = TextCursor::new();
    extract_stream_text(
        doc,
        &content_bytes,
        &cmaps,
        &xobjects,
        &mut cursor,
        &mut out,
        0,
    );

    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn extract_stream_text(
    doc: &LopdfDoc,
    content_bytes: &[u8],
    cmaps: &FontCmaps,
    xobjects: &HashMap<Vec<u8>, ObjectId>,
    cursor: &mut TextCursor,
    out: &mut String,
    depth: usize,
) {
    if depth > MAX_XOBJECT_DEPTH {
        return;
    }
    let Ok(content) = Content::decode(content_bytes) else {
        return;
    };

    for op in &content.operations {
        match op.operator.as_str() {
            "BT" => {
                cursor.in_text = true;
                cursor.tm_y = 0.0;
            }
            "ET" => {
                cursor.in_text = false;
            }
            "Tf" if cursor.in_text => {
                if let Some(Object::Name(name)) = op.operands.first() {
                    cursor.current_font = Some(name.clone());
                }
            }
            "TL" if cursor.in_text => {
                if let Some(tl) = op.operands.first().and_then(obj_to_f64) {
                    cursor.leading = tl;
                }
            }
            "Td" if cursor.in_text => {
                if let Some(dy) = op.operands.get(1).and_then(obj_to_f64) {
                    cursor.tm_y += dy;
                }
            }
            "TD" if cursor.in_text => {
                if let Some(dy) = op.operands.get(1).and_then(obj_to_f64) {
                    cursor.leading = -dy;
                    cursor.tm_y += dy;
                }
            }
            "Tm" if cursor.in_text => {
                if let Some(new_y) = op.operands.get(5).and_then(obj_to_f64) {
                    cursor.tm_y = new_y;
                }
            }
            "T*" if cursor.in_text => {
                cursor.tm_y -= cursor.leading;
            }
            "Tj" if cursor.in_text => {
                if let Some(obj) = op.operands.first() {
                    let cmap = cursor
                        .current_font
                        .as_ref()
                        .and_then(|f| cmaps.get(f.as_slice()));
                    let chunk = decode_pdf_text_obj(obj, cmap);
                    cursor.emit_chunk(out, &chunk);
                }
            }
            "'" if cursor.in_text => {
                cursor.tm_y -= cursor.leading;
                if let Some(obj) = op.operands.first() {
                    let cmap = cursor
                        .current_font
                        .as_ref()
                        .and_then(|f| cmaps.get(f.as_slice()));
                    let chunk = decode_pdf_text_obj(obj, cmap);
                    cursor.emit_chunk(out, &chunk);
                }
            }
            "\"" if cursor.in_text => {
                cursor.tm_y -= cursor.leading;
                if let Some(obj) = op.operands.get(2) {
                    let cmap = cursor
                        .current_font
                        .as_ref()
                        .and_then(|f| cmaps.get(f.as_slice()));
                    let chunk = decode_pdf_text_obj(obj, cmap);
                    cursor.emit_chunk(out, &chunk);
                }
            }
            "TJ" if cursor.in_text => {
                if let Some(Object::Array(items)) = op.operands.first() {
                    let cmap = cursor
                        .current_font
                        .as_ref()
                        .and_then(|f| cmaps.get(f.as_slice()));
                    let mut chunk = String::new();
                    for item in items {
                        match item {
                            Object::String(..) => chunk.push_str(&decode_pdf_text_obj(item, cmap)),
                            other => {
                                // Negative kerning adjustment larger than ~120 units separates words.
                                if let Some(adj) = obj_to_f64(other)
                                    && adj < -120.0
                                    && !chunk.ends_with(' ')
                                    && !chunk.ends_with('\n')
                                    && !(chunk.is_empty()
                                        && (out.ends_with(' ') || out.ends_with('\n')))
                                {
                                    chunk.push(' ');
                                }
                            }
                        }
                    }
                    cursor.emit_chunk(out, &chunk);
                }
            }
            "Do" if depth < MAX_XOBJECT_DEPTH => {
                if let Some(Object::Name(name)) = op.operands.first()
                    && let Some(&xobj_id) = xobjects.get(name.as_slice())
                    && let Ok(Object::Stream(stream)) = doc.get_object(xobj_id)
                    && stream
                        .dict
                        .get(b"Subtype")
                        .ok()
                        .and_then(|o| o.as_name().ok())
                        == Some(b"Form")
                {
                    let mut merged_cmaps = cmaps.clone();
                    let mut merged_xobjs = xobjects.clone();
                    if let Ok(res_obj) = stream.dict.get(b"Resources")
                        && let Ok(res_dict) = resolve_dict(doc, res_obj)
                    {
                        collect_cmaps_from_dict(doc, res_dict, &mut merged_cmaps);
                        collect_xobjects_from_dict(doc, res_dict, &mut merged_xobjs);
                    }
                    let data = stream
                        .decompressed_content()
                        .unwrap_or_else(|_| stream.content.clone());
                    extract_stream_text(
                        doc,
                        &data,
                        &merged_cmaps,
                        &merged_xobjs,
                        cursor,
                        out,
                        depth + 1,
                    );
                }
            }
            _ => {}
        }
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

fn decode_pdf_text_obj(obj: &Object, cmap: Option<&FontCmap>) -> String {
    let Object::String(bytes, _) = obj else {
        return String::new();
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
        return super::strip_control_chars(&decoded);
    }
    decode_pdf_bytes(bytes)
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
        return super::strip_control_chars(&String::from_utf16_lossy(&units));
    }
    // UTF-8 BOM or valid UTF-8
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(slice) {
        return super::strip_control_chars(s);
    }
    // Fallback WinAnsi (CP1252) / Latin-1
    let decoded: String = bytes.iter().map(|&b| winansi_to_char(b)).collect();
    super::strip_control_chars(&decoded)
}

fn winansi_to_char(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x82 => '\u{201A}',
        0x83 => '\u{0192}',
        0x84 => '\u{201E}',
        0x85 => '\u{2026}',
        0x86 => '\u{2020}',
        0x87 => '\u{2021}',
        0x88 => '\u{02C6}',
        0x89 => '\u{2030}',
        0x8A => '\u{0160}',
        0x8B => '\u{2039}',
        0x8C => '\u{0152}',
        0x8E => '\u{017D}',
        0x91 => '\u{2018}',
        0x92 => '\u{2019}',
        0x93 => '\u{201C}',
        0x94 => '\u{201D}',
        0x95 => '\u{2022}',
        0x96 => '\u{2013}',
        0x97 => '\u{2014}',
        0x98 => '\u{02DC}',
        0x99 => '\u{2122}',
        0x9A => '\u{0161}',
        0x9B => '\u{203A}',
        0x9C => '\u{0153}',
        0x9E => '\u{017E}',
        0x9F => '\u{0178}',
        _ => b as char,
    }
}

fn char_to_winansi(c: char) -> Option<u8> {
    if c.is_ascii() {
        return Some(c as u8);
    }
    if ('\u{A0}'..='\u{FF}').contains(&c) {
        return Some(c as u8);
    }
    match c {
        '\u{20AC}' => Some(0x80),
        '\u{201A}' => Some(0x82),
        '\u{0192}' => Some(0x83),
        '\u{201E}' => Some(0x84),
        '\u{2026}' => Some(0x85),
        '\u{2020}' => Some(0x86),
        '\u{2021}' => Some(0x87),
        '\u{02C6}' => Some(0x88),
        '\u{2030}' => Some(0x89),
        '\u{0160}' => Some(0x8A),
        '\u{2039}' => Some(0x8B),
        '\u{0152}' => Some(0x8C),
        '\u{017D}' => Some(0x8E),
        '\u{2018}' => Some(0x91),
        '\u{2019}' => Some(0x92),
        '\u{201C}' => Some(0x93),
        '\u{201D}' => Some(0x94),
        '\u{2022}' => Some(0x95),
        '\u{2013}' => Some(0x96),
        '\u{2014}' => Some(0x97),
        '\u{02DC}' => Some(0x98),
        '\u{2122}' => Some(0x99),
        '\u{0161}' => Some(0x9A),
        '\u{203A}' => Some(0x9B),
        '\u{0153}' => Some(0x9C),
        '\u{017E}' => Some(0x9E),
        '\u{0178}' => Some(0x9F),
        _ => None,
    }
}

fn collect_cmaps_from_dict(doc: &LopdfDoc, resources: &Dictionary, result: &mut FontCmaps) {
    let Ok(fonts_obj) = resources.get(b"Font") else {
        return;
    };
    let Ok(fonts) = resolve_dict(doc, fonts_obj) else {
        return;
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
}

fn collect_xobjects_from_dict(
    doc: &LopdfDoc,
    resources: &Dictionary,
    result: &mut HashMap<Vec<u8>, ObjectId>,
) {
    let Ok(xobj_obj) = resources.get(b"XObject") else {
        return;
    };
    let Ok(xobjs) = resolve_dict(doc, xobj_obj) else {
        return;
    };
    for (name, obj) in xobjs.iter() {
        if let Object::Reference(id) = obj {
            result.insert(name.clone(), *id);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CmapToken<'a> {
    Hex(&'a str),
    LBracket,
    RBracket,
}

fn tokenize_cmap_section(section: &str) -> Vec<CmapToken<'_>> {
    let mut tokens = Vec::new();
    let bytes = section.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'<' => {
                if let Some(rel) = section[i + 1..].find('>') {
                    tokens.push(CmapToken::Hex(section[i + 1..i + 1 + rel].trim()));
                    i += rel + 2;
                } else {
                    break;
                }
            }
            b'[' => {
                tokens.push(CmapToken::LBracket);
                i += 1;
            }
            b']' => {
                tokens.push(CmapToken::RBracket);
                i += 1;
            }
            _ => i += 1,
        }
    }
    tokens
}

fn parse_tounicode_cmap(data: &[u8]) -> FontCmap {
    let mut map = HashMap::new();
    let text = String::from_utf8_lossy(data);

    let mut rest = text.as_ref();
    while let Some(start_idx) = rest.find("beginbfchar") {
        let after = &rest[start_idx + "beginbfchar".len()..];
        let Some(end_idx) = after.find("endbfchar") else {
            break;
        };
        let tokens = tokenize_cmap_section(&after[..end_idx]);
        let mut i = 0;
        while i + 1 < tokens.len() {
            if let (CmapToken::Hex(src_h), CmapToken::Hex(dst_h)) = (&tokens[i], &tokens[i + 1])
                && let (Some(src), Some(dst)) = (decode_hex(src_h), decode_utf16be_hex(dst_h))
            {
                map.insert(src, dst);
            }
            i += 2;
        }
        rest = &after[end_idx + "endbfchar".len()..];
    }

    let mut rest = text.as_ref();
    while let Some(start_idx) = rest.find("beginbfrange") {
        let after = &rest[start_idx + "beginbfrange".len()..];
        let Some(end_idx) = after.find("endbfrange") else {
            break;
        };
        let tokens = tokenize_cmap_section(&after[..end_idx]);
        let mut i = 0;
        while i + 2 < tokens.len() {
            let (CmapToken::Hex(start_h), CmapToken::Hex(end_h)) = (&tokens[i], &tokens[i + 1])
            else {
                i += 1;
                continue;
            };
            let (Some(start), Some(end)) = (decode_hex(start_h), decode_hex(end_h)) else {
                i += 2;
                continue;
            };
            if start.is_empty() || start.len() != end.len() {
                i += 3;
                continue;
            }
            let width = start.len();
            let mut src_val = bytes_to_u32(&start);
            let end_val = bytes_to_u32(&end);

            match &tokens[i + 2] {
                CmapToken::Hex(dst_h) => {
                    if let Some(dst_start) = decode_hex(dst_h)
                        && dst_start.len() >= 2
                    {
                        let mut dst_val = u16::from_be_bytes([dst_start[0], dst_start[1]]) as u32;
                        let mut count = 0u32;
                        while src_val <= end_val && count < 4096 {
                            if let Some(ch) = char::from_u32(dst_val) {
                                map.insert(u32_to_bytes(src_val, width), ch.to_string());
                            }
                            src_val += 1;
                            dst_val += 1;
                            count += 1;
                        }
                    }
                    i += 3;
                }
                CmapToken::LBracket => {
                    let mut j = i + 3;
                    let mut count = 0u32;
                    while j < tokens.len() {
                        match &tokens[j] {
                            CmapToken::RBracket => {
                                j += 1;
                                break;
                            }
                            CmapToken::Hex(dst_h) if src_val <= end_val && count < 4096 => {
                                if let Some(dst) = decode_utf16be_hex(dst_h) {
                                    map.insert(u32_to_bytes(src_val, width), dst);
                                }
                                src_val += 1;
                                count += 1;
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    i = j;
                }
                CmapToken::RBracket => {
                    i += 3;
                }
            }
        }
        rest = &after[end_idx + "endbfrange".len()..];
    }

    map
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

struct PdfPageBuilder {
    pages: Vec<String>,
    current: String,
    y: f64,
    in_text: bool,
    current_font: &'static str,
    current_size: u32,
}

impl PdfPageBuilder {
    const LEFT: f64 = 48.0;
    const RIGHT: f64 = 547.0;
    const TOP: f64 = 786.0;
    const BOTTOM: f64 = 54.0;

    fn new() -> Self {
        Self {
            pages: Vec::new(),
            current: String::new(),
            y: Self::TOP,
            in_text: false,
            current_font: "F1",
            current_size: 11,
        }
    }

    fn end_text(&mut self) {
        if self.in_text {
            self.current.push_str("ET\n");
            self.in_text = false;
        }
    }

    fn new_page(&mut self) {
        self.end_text();
        if !self.current.is_empty() {
            self.pages.push(std::mem::take(&mut self.current));
        }
        self.y = Self::TOP;
    }

    fn ensure_space(&mut self, needed: f64) {
        if self.y - needed < Self::BOTTOM {
            self.new_page();
        }
    }

    fn write_line(&mut self, font: &'static str, size: u32, leading: f64, text: &str) {
        self.ensure_space(leading);
        if !self.in_text {
            self.current
                .push_str(&format!("BT {} {} Td\n", Self::LEFT, self.y));
            self.current.push_str(&format!("/{font} {size} Tf\n"));
            self.current_font = font;
            self.current_size = size;
            self.in_text = true;
        } else if self.current_font != font || self.current_size != size {
            self.current.push_str(&format!("/{font} {size} Tf\n"));
            self.current_font = font;
            self.current_size = size;
        }
        self.current.push_str(&format!(
            "({}) Tj 0 -{} Td\n",
            escape_pdf_str(text),
            leading
        ));
        self.y -= leading;
    }

    fn gap(&mut self, height: f64) {
        if self.y - height < Self::BOTTOM {
            self.new_page();
            return;
        }
        if self.in_text {
            self.current.push_str(&format!("0 -{} Td\n", height));
        }
        self.y -= height;
    }

    fn draw_rule(&mut self, thickness: f64) {
        self.ensure_space(10.0);
        self.end_text();
        let line_y = self.y + 4.0;
        self.current.push_str(&format!(
            "q {thickness} w 0.65 0.62 0.58 RG {} {line_y} m {} {line_y} l S Q\n",
            Self::LEFT,
            Self::RIGHT
        ));
        self.y -= 10.0;
    }

    fn finish(mut self) -> Vec<String> {
        self.end_text();
        if !self.current.is_empty() || self.pages.is_empty() {
            self.pages.push(self.current);
        }
        self.pages
    }
}

fn wrap_line(line: &str, max_chars: usize) -> Vec<String> {
    if line.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in line.split_whitespace() {
        if cur.is_empty() {
            if word.chars().count() <= max_chars {
                cur.push_str(word);
            } else {
                let chars: Vec<char> = word.chars().collect();
                for chunk in chars.chunks(max_chars) {
                    out.push(chunk.iter().collect());
                }
            }
        } else if cur.chars().count() + 1 + word.chars().count() <= max_chars {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push(std::mem::take(&mut cur));
            if word.chars().count() <= max_chars {
                cur.push_str(word);
            } else {
                let chars: Vec<char> = word.chars().collect();
                for chunk in chars.chunks(max_chars) {
                    out.push(chunk.iter().collect());
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl Writer for PdfWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut doc_pdf = LopdfDoc::with_version("1.5");
        let pages_id = doc_pdf.new_object_id();
        let font_f1 = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Helvetica".into()),
            ("Encoding", "WinAnsiEncoding".into()),
        ]));
        let font_f2 = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Helvetica-Bold".into()),
            ("Encoding", "WinAnsiEncoding".into()),
        ]));
        let font_f3 = doc_pdf.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "Type1".into()),
            ("BaseFont", "Courier".into()),
            ("Encoding", "WinAnsiEncoding".into()),
        ]));
        let resources_id = doc_pdf.add_object(Dictionary::from_iter(vec![(
            "Font",
            Dictionary::from_iter(vec![
                ("F1", font_f1.into()),
                ("F2", font_f2.into()),
                ("F3", font_f3.into()),
            ])
            .into(),
        )]));

        let mut pb = PdfPageBuilder::new();

        for block in &doc.blocks {
            match block {
                Block::Heading { level, inlines } => {
                    let text = inlines_to_text(inlines);
                    let (font_size, leading, max_chars) = match level {
                        1 => (18, 23.0, 52),
                        2 => (15, 19.0, 62),
                        _ => (13, 17.0, 72),
                    };
                    for raw in text.lines() {
                        for line in wrap_line(raw, max_chars) {
                            pb.write_line("F2", font_size, leading, &line);
                        }
                    }
                    pb.gap(6.0);
                }
                Block::Paragraph { inlines } => {
                    let text = inlines_to_text(inlines);
                    for raw in text.lines() {
                        for line in wrap_line(raw, 86) {
                            pb.write_line("F1", 11, 14.5, &line);
                        }
                    }
                    pb.gap(8.0);
                }
                Block::CodeBlock { text, .. } => {
                    for raw in text.lines() {
                        let chars: Vec<char> = raw.chars().collect();
                        if chars.is_empty() {
                            pb.write_line("F3", 9, 12.0, "");
                        } else {
                            for chunk in chars.chunks(82) {
                                let s: String = chunk.iter().collect();
                                pb.write_line("F3", 9, 12.0, &s);
                            }
                        }
                    }
                    pb.gap(8.0);
                }
                Block::List { .. } => {
                    let text = block_to_text(block);
                    for raw in text.lines() {
                        for line in wrap_line(raw, 84) {
                            pb.write_line("F1", 11, 14.5, &line);
                        }
                    }
                    pb.gap(8.0);
                }
                Block::Table { header, rows, .. } => {
                    if !header.is_empty() {
                        let header_str = header
                            .iter()
                            .map(|cell| inlines_to_text(cell))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        for line in wrap_line(&header_str, 84) {
                            pb.write_line("F2", 10, 14.0, &line);
                        }
                        pb.draw_rule(0.8);
                    }
                    for row in rows {
                        let row_str = row
                            .iter()
                            .map(|cell| inlines_to_text(cell))
                            .collect::<Vec<_>>()
                            .join(" | ");
                        for line in wrap_line(&row_str, 92) {
                            pb.write_line("F1", 9, 13.0, &line);
                        }
                    }
                    pb.gap(10.0);
                }
                Block::Blockquote { blocks } => {
                    for b in blocks {
                        let text = block_to_text(b);
                        for raw in text.lines() {
                            for line in wrap_line(raw, 82) {
                                pb.write_line("F1", 10, 14.0, &format!("> {line}"));
                            }
                        }
                    }
                    pb.gap(8.0);
                }
                Block::Rule => {
                    pb.draw_rule(0.6);
                }
                Block::Image { alt, .. } => {
                    if !alt.is_empty() {
                        pb.write_line("F1", 10, 14.0, &format!("[Image: {alt}]"));
                        pb.gap(6.0);
                    }
                }
            }
        }

        let page_streams = pb.finish();
        let mut kids: Vec<Object> = Vec::with_capacity(page_streams.len());
        for stream_str in page_streams {
            let content_id =
                doc_pdf.add_object(Stream::new(Dictionary::new(), stream_str.into_bytes()));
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
            kids.push(page_id.into());
        }
        let page_count = kids.len() as i64;
        doc_pdf.objects.insert(
            pages_id,
            Dictionary::from_iter(vec![
                ("Type", "Pages".into()),
                ("Kids", kids.into()),
                ("Count", page_count.into()),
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
            '\t' => out.push_str("  "),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c if c.is_ascii_control() => {}
            // shortcut: Type1 Helvetica uses WinAnsiEncoding; embed a Unicode TrueType font subset when non-Latin scripts must render natively in PDF.
            c => match char_to_winansi(c) {
                Some(b) => out.push_str(&format!("\\{b:03o}")),
                None => out.push('?'),
            },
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

    #[test]
    fn pdf_writer_paginates_large_tables_across_multiple_pages() {
        let rows: Vec<Vec<Vec<Inline>>> = (1..=65)
            .map(|i| {
                vec![
                    vec![Inline::Text(format!("Row {i}"))],
                    vec![Inline::Text(format!("Value {}", i * 10))],
                ]
            })
            .collect();
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Large Table Report".to_string())],
                },
                Block::Table {
                    align: vec![Align::Left, Align::Right],
                    header: vec![
                        vec![Inline::Text("Item".to_string())],
                        vec![Inline::Text("Amount".to_string())],
                    ],
                    rows,
                },
            ],
        };
        let bytes = PdfWriter.write(&doc, Format::Pdf).expect("write pdf");
        let loaded = LopdfDoc::load_mem(&bytes).expect("load pdf");
        assert!(
            loaded.get_pages().len() >= 2,
            "expected >= 2 pages, got {}",
            loaded.get_pages().len()
        );
        let parsed = PdfReader.read(&bytes, Format::Pdf).expect("read back");
        let text = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("Row 1"), "missing Row 1");
        assert!(text.contains("Row 65"), "missing Row 65");
    }

    #[test]
    fn pdf_reader_resolves_indirect_resources_and_same_line_bt_blocks() {
        let mut doc = LopdfDoc::with_version("1.5");
        let pages_id = doc.new_object_id();

        let cmap_title = doc.add_object(Stream::new(
            Dictionary::new(),
            b"beginbfchar\n<01><0052> <02><0065> <03><0061> <04><006C>\n<05><0020>\n<06><004C> <07><004F>\n<08><0054> <09><0069> <0A><0074>\nendbfchar".to_vec(),
        ));
        let font_f1 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "TrueType".into()),
            ("ToUnicode", cmap_title.into()),
        ]));

        let cmap_body = doc.add_object(Stream::new(
            Dictionary::new(),
            b"beginbfchar\n<01><0048> <02><0065> <03><006C> <04><006F> <05><0020>\nendbfchar"
                .to_vec(),
        ));
        let font_f2 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "TrueType".into()),
            ("ToUnicode", cmap_body.into()),
        ]));

        let cmap_bold = doc.add_object(Stream::new(
            Dictionary::new(),
            b"beginbfchar\n<01><0077> <02><006F> <03><0072> <04><006C> <05><0064>\nendbfchar"
                .to_vec(),
        ));
        let font_f3 = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Font".into()),
            ("Subtype", "TrueType".into()),
            ("ToUnicode", cmap_bold.into()),
        ]));

        let fonts_id = doc.add_object(Dictionary::from_iter(vec![
            ("F1", font_f1.into()),
            ("F2", font_f2.into()),
            ("F3", font_f3.into()),
        ]));
        let res_id = doc.add_object(Dictionary::from_iter(vec![("Font", fonts_id.into())]));

        let content =
            b"BT 56.8 778.989 Td /F1 24 Tf [<01>1<02030405>-1<060705>-1<08090A0402>] TJ ET\n\
                        BT 56.8 748.589 Td /F2 12 Tf [<010203030405>] TJ ET\n\
                        BT 86.45 748.589 Td /F3 12 Tf [<0102030405>] TJ ET";
        let c_id = doc.add_object(Stream::new(Dictionary::new(), content.to_vec()));
        let page_id = doc.add_object(Dictionary::from_iter(vec![
            ("Type", "Page".into()),
            ("Parent", pages_id.into()),
            ("Resources", res_id.into()),
            ("Contents", c_id.into()),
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

        let mut buf = Vec::new();
        doc.save_to(&mut buf).expect("save pdf");

        let parsed = PdfReader.read(&buf, Format::Pdf).expect("read pdf");
        let text = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n\n");
        assert!(text.contains("Real LO Title"), "got: {text:?}");
        assert!(text.contains("Hello world"), "got: {text:?}");
        assert!(
            !text.chars().any(|c| c < '\x20' && c != '\n' && c != '\t'),
            "control chars leaked: {text:?}"
        );
    }

    #[test]
    fn cmap_array_bfrange_decodes() {
        let cmap =
            parse_tounicode_cmap(b"1 beginbfrange\n<01> <03> [<0041> <0042> <0043>]\nendbfrange\n");
        assert_eq!(cmap.get(&[0x01][..]).map(String::as_str), Some("A"));
        assert_eq!(cmap.get(&[0x02][..]).map(String::as_str), Some("B"));
        assert_eq!(cmap.get(&[0x03][..]).map(String::as_str), Some("C"));
    }

    #[test]
    fn pdf_winansi_roundtrip_preserves_accents() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![Block::Paragraph {
                inlines: vec![Inline::Text("café résumé".to_string())],
            }],
        };
        let bytes = PdfWriter.write(&doc, Format::Pdf).expect("write pdf");
        let parsed = PdfReader.read(&bytes, Format::Pdf).expect("read pdf");
        let text = parsed
            .blocks
            .iter()
            .map(block_to_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("café résumé"), "got: {text:?}");
    }
}
