//! Native DOCX converter: reads and writes WordprocessingML via OpenXML ZIP container.
//! Zero external runtime required (LibreOffice not needed).

use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native DOCX reader.
pub struct DocxReader;

/// The native DOCX writer.
pub struct DocxWriter;

impl Reader for DocxReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let cursor = Cursor::new(input);
        let mut archive = ZipArchive::new(cursor).map_err(|e| ReadError::Parse {
            format: "docx".to_string(),
            message: format!("invalid docx archive: {e}"),
        })?;

        let mut meta = Metadata::default();

        // 1. Try reading docProps/core.xml for title and author
        if let Ok(mut core_file) = archive.by_name("docProps/core.xml") {
            let mut core_xml = String::new();
            if core_file.read_to_string(&mut core_xml).is_ok() {
                if let Some(title) = extract_tag(&core_xml, "dc:title")
                    && !title.is_empty()
                {
                    meta.title = Some(title);
                }
                if let Some(author) = extract_tag(&core_xml, "dc:creator")
                    && !author.is_empty()
                {
                    meta.author = Some(author);
                }
            }
        }

        // 2. Read word/document.xml
        let mut doc_file = archive
            .by_name("word/document.xml")
            .map_err(|e| ReadError::Parse {
                format: "docx".to_string(),
                message: format!("word/document.xml missing: {e}"),
            })?;

        let mut doc_xml = String::new();
        doc_file
            .read_to_string(&mut doc_xml)
            .map_err(|e| ReadError::Parse {
                format: "docx".to_string(),
                message: format!("failed to read document.xml: {e}"),
            })?;

        let blocks = parse_body(&doc_xml);

        Ok(Document { meta, blocks })
    }
}

impl Writer for DocxWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut buffer = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(&mut buffer);

        let options_deflated = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);

        // [Content_Types].xml
        zip.start_file("[Content_Types].xml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(CONTENT_TYPES_XML.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        // _rels/.rels
        zip.start_file("_rels/.rels", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(RELS_XML.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        // docProps/core.xml
        zip.start_file("docProps/core.xml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        let core_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
            <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
            xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n  \
              <dc:title>{}</dc:title>\n  \
              <dc:creator>{}</dc:creator>\n\
            </cp:coreProperties>",
            xml_escape(doc.meta.title.as_deref().unwrap_or("")),
            xml_escape(doc.meta.author.as_deref().unwrap_or(""))
        );
        zip.write_all(core_xml.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        // word/styles.xml
        zip.start_file("word/styles.xml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(STYLES_XML.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        // word/_rels/document.xml.rels
        zip.start_file("word/_rels/document.xml.rels", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(DOCUMENT_RELS_XML.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        // word/document.xml
        zip.start_file("word/document.xml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;
        let doc_xml = serialize_document(doc);
        zip.write_all(doc_xml.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "docx".to_string(),
                message: format!("zip error: {e}"),
            })?;

        zip.finish().map_err(|e| WriteError::Serialize {
            format: "docx".to_string(),
            message: format!("zip finish error: {e}"),
        })?;

        Ok(buffer.into_inner())
    }
}

const CONTENT_TYPES_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n  \
  <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n  \
  <Default Extension=\"xml\" ContentType=\"application/xml\"/>\n  \
  <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\n  \
  <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\n  \
  <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\n\
</Types>";

const RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n  \
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\n  \
  <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\n\
</Relationships>";

const DOCUMENT_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n  \
  <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\n\
</Relationships>";

const STYLES_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n  \
  <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\n    \
    <w:name w:val=\"Normal\"/>\n  \
  </w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"36\"/></w:rPr></w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"30\"/></w:rPr></w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading3\"><w:name w:val=\"heading 3\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"26\"/></w:rPr></w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading4\"><w:name w:val=\"heading 4\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"24\"/></w:rPr></w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading5\"><w:name w:val=\"heading 5\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"22\"/></w:rPr></w:style>\n  \
  <w:style w:type=\"paragraph\" w:styleId=\"Heading6\"><w:name w:val=\"heading 6\"/><w:basedOn w:val=\"Normal\"/><w:rPr><w:b/><w:sz w:val=\"20\"/></w:rPr></w:style>\n\
</w:styles>";

fn xml_escape(s: &str) -> String {
    super::escape_xml(s)
}

fn find_open_tag(xml: &str, name: &str) -> Option<(usize, usize, bool)> {
    let needle = format!("<{name}");
    let mut offset = 0;
    while let Some(pos) = xml[offset..].find(&needle) {
        let abs = offset + pos;
        let next = xml.as_bytes().get(abs + needle.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'/' | b'\t' | b'\r' | b'\n')) {
            let gt_rel = xml[abs..].find('>')?;
            let gt = abs + gt_rel;
            let self_closing = xml[abs..gt].trim_end().ends_with('/');
            return Some((abs, gt + 1, self_closing));
        }
        offset = abs + needle.len();
    }
    None
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let (_, body_start, self_closing) = find_open_tag(xml, tag)?;
    if self_closing {
        return Some(String::new());
    }
    let close = format!("</{tag}>");
    let end = xml[body_start..].find(&close)? + body_start;
    Some(unescape_xml(xml[body_start..end].trim()))
}

// ---------------- XML Parsing (Reader) ----------------

fn parse_body(xml: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let (_, body_start, self_closing) = match find_open_tag(xml, "w:body") {
        Some(t) => t,
        None => return blocks,
    };
    if self_closing {
        return blocks;
    }
    let body_end = xml.rfind("</w:body>").unwrap_or(xml.len());
    let body_content = &xml[body_start..body_end];

    let mut cursor = 0;
    while cursor < body_content.len() {
        let rest = &body_content[cursor..];
        let p_pos = find_open_tag(rest, "w:p");
        let tbl_pos = find_open_tag(rest, "w:tbl");

        match (p_pos, tbl_pos) {
            (Some((_, _, _)), Some((tbl, gt, sc)))
                if tbl < p_pos.map_or(usize::MAX, |(p, _, _)| p) =>
            {
                let start = cursor + tbl;
                if sc {
                    cursor += gt;
                    continue;
                }
                if let Some(end_offset) = body_content[start..].find("</w:tbl>") {
                    let end = start + end_offset + 8;
                    if let Some(table) = parse_table(&body_content[start..end]) {
                        blocks.push(table);
                    }
                    cursor = end;
                } else {
                    break;
                }
            }
            (Some((p, gt, sc)), _) => {
                let start = cursor + p;
                if sc {
                    cursor += gt;
                    continue;
                }
                if let Some(end_offset) = body_content[start..].find("</w:p>") {
                    let end = start + end_offset + 6;
                    if let Some(block) = parse_paragraph(&body_content[start..end]) {
                        blocks.push(block);
                    }
                    cursor = end;
                } else {
                    break;
                }
            }
            (None, Some((tbl, gt, sc))) => {
                let start = cursor + tbl;
                if sc {
                    cursor += gt;
                    continue;
                }
                if let Some(end_offset) = body_content[start..].find("</w:tbl>") {
                    let end = start + end_offset + 8;
                    if let Some(table) = parse_table(&body_content[start..end]) {
                        blocks.push(table);
                    }
                    cursor = end;
                } else {
                    break;
                }
            }
            (None, None) => break,
        }
    }

    blocks
}

fn parse_paragraph(p_xml: &str) -> Option<Block> {
    // Check for horizontal rule (bottom border on paragraph with no runs)
    if p_xml.contains("<w:bottom") && !p_xml.contains("<w:t") {
        return Some(Block::Rule);
    }

    // Check heading style: e.g. <w:pStyle w:val="Heading1"/> or "heading 1"
    let mut heading_level: Option<u8> = None;
    if let Some(idx) = p_xml.find("<w:pStyle ") {
        let rest = &p_xml[idx..];
        if let Some(val_idx) = rest.find("w:val=\"") {
            let val_str = &rest[val_idx + 7..];
            if let Some(quote_idx) = val_str.find('"') {
                let val = &val_str[..quote_idx];
                let lower = val.to_lowercase();
                if let Some(rest_num) = lower.strip_prefix("heading") {
                    let num = rest_num.trim();
                    if let Ok(lvl) = num.parse::<u8>() {
                        heading_level = Some(lvl.clamp(1, 6));
                    }
                } else if lower == "title" {
                    heading_level = Some(1);
                }
            }
        }
    }

    let inlines = parse_inlines(p_xml);
    if inlines.is_empty() {
        return None;
    }

    if let Some(lvl) = heading_level {
        Some(Block::Heading {
            level: lvl,
            inlines,
        })
    } else {
        Some(Block::Paragraph { inlines })
    }
}

fn parse_inlines(p_xml: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    let mut cursor = 0;

    while let Some((r_start, r_gt, sc)) = find_open_tag(&p_xml[cursor..], "w:r") {
        if sc {
            cursor += r_gt;
            continue;
        }
        let start = cursor + r_start;
        let end = match p_xml[start..].find("</w:r>") {
            Some(e) => start + e + 6,
            None => break,
        };
        cursor = end;
        let run_xml = &p_xml[start..end];

        let bold = run_xml.contains("<w:b/>") || run_xml.contains("<w:b ");
        let italic = run_xml.contains("<w:i/>") || run_xml.contains("<w:i ");
        let strike = run_xml.contains("<w:strike/>") || run_xml.contains("<w:strike ");
        let code = run_xml.contains("Consolas") || run_xml.contains("Courier");

        let text = extract_text_content(run_xml);
        if text.is_empty() {
            continue;
        }

        let mut node = if code {
            Inline::Code(text)
        } else {
            Inline::Text(text)
        };

        if bold {
            node = Inline::Strong(vec![node]);
        }
        if italic {
            node = Inline::Emph(vec![node]);
        }
        if strike {
            node = Inline::Strikethrough(vec![node]);
        }
        inlines.push(node);
    }

    inlines
}

fn extract_text_content(run_xml: &str) -> String {
    let mut text = String::new();
    let mut cursor = 0;
    while cursor < run_xml.len() {
        let rest = &run_xml[cursor..];
        let t_pos = find_open_tag(rest, "w:t");
        let br_pos = find_open_tag(rest, "w:br");
        let tab_pos = find_open_tag(rest, "w:tab");

        let next_t = t_pos.map_or(usize::MAX, |(p, _, _)| p);
        let next_br = br_pos.map_or(usize::MAX, |(p, _, _)| p);
        let next_tab = tab_pos.map_or(usize::MAX, |(p, _, _)| p);
        let min_pos = next_t.min(next_br).min(next_tab);
        if min_pos == usize::MAX {
            break;
        }

        if min_pos == next_t {
            let Some((_, gt, sc)) = t_pos else {
                break;
            };
            if sc {
                cursor += gt;
                continue;
            }
            let open_tag_end = cursor + gt;
            let close_tag = match run_xml[open_tag_end..].find("</w:t>") {
                Some(ct) => open_tag_end + ct,
                None => break,
            };
            text.push_str(&run_xml[open_tag_end..close_tag]);
            cursor = close_tag + 6;
        } else if min_pos == next_br {
            let Some((_, gt, sc)) = br_pos else {
                break;
            };
            text.push('\n');
            if sc {
                cursor += gt;
            } else if let Some(ct) = run_xml[cursor + gt..].find("</w:br>") {
                cursor = cursor + gt + ct + 7;
            } else {
                cursor += gt;
            }
        } else {
            let Some((_, gt, sc)) = tab_pos else {
                break;
            };
            text.push('\t');
            if sc {
                cursor += gt;
            } else if let Some(ct) = run_xml[cursor + gt..].find("</w:tab>") {
                cursor = cursor + gt + ct + 8;
            } else {
                cursor += gt;
            }
        }
    }
    unescape_xml(&text)
}

fn unescape_xml(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn parse_table(tbl_xml: &str) -> Option<Block> {
    let mut rows_raw = Vec::new();
    let mut cursor = 0;

    while let Some((tr_start, tr_gt, tr_sc)) = find_open_tag(&tbl_xml[cursor..], "w:tr") {
        if tr_sc {
            cursor += tr_gt;
            continue;
        }
        let start = cursor + tr_start;
        let end = match tbl_xml[start..].find("</w:tr>") {
            Some(e) => start + e + 7,
            None => break,
        };
        cursor = end;
        let tr_xml = &tbl_xml[start..end];

        let mut row_cells = Vec::new();
        let mut cell_cursor = 0;
        while let Some((tc_start, tc_gt, tc_sc)) = find_open_tag(&tr_xml[cell_cursor..], "w:tc") {
            if tc_sc {
                row_cells.push(Vec::new());
                cell_cursor += tc_gt;
                continue;
            }
            let tc_abs = cell_cursor + tc_start;
            let tc_end = match tr_xml[tc_abs..].find("</w:tc>") {
                Some(e) => tc_abs + e + 7,
                None => break,
            };
            cell_cursor = tc_end;
            let inlines = parse_inlines(&tr_xml[tc_abs..tc_end]);
            row_cells.push(inlines);
        }

        if !row_cells.is_empty() {
            rows_raw.push(row_cells);
        }
    }

    if rows_raw.is_empty() {
        return None;
    }

    let header = rows_raw.remove(0);
    let cols = header.len();
    if cols == 0 {
        return None;
    }

    // Ensure all data rows have identical column length to uphold IDM invariants
    let mut valid_rows = Vec::new();
    for mut row in rows_raw {
        if row.len() > cols {
            row.truncate(cols);
        } else {
            while row.len() < cols {
                row.push(Vec::new());
            }
        }
        valid_rows.push(row);
    }

    let align = vec![Align::None; cols];
    Some(Block::Table {
        header,
        rows: valid_rows,
        align,
    })
}

// ---------------- XML Serialization (Writer) ----------------

fn serialize_document(doc: &Document) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
        <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\n  \
          <w:body>\n",
    );

    for block in &doc.blocks {
        serialize_block(&mut xml, block);
    }

    xml.push_str("    <w:sectPr/>\n  </w:body>\n</w:document>");
    xml
}

fn serialize_block(xml: &mut String, block: &Block) {
    match block {
        Block::Heading { level, inlines } => {
            xml.push_str(&format!(
                "    <w:p>\n      <w:pPr><w:pStyle w:val=\"Heading{level}\"/></w:pPr>\n"
            ));
            serialize_inlines(xml, inlines, false, false, false, false);
            xml.push_str("    </w:p>\n");
        }
        Block::Paragraph { inlines } => {
            xml.push_str("    <w:p>\n");
            serialize_inlines(xml, inlines, false, false, false, false);
            xml.push_str("    </w:p>\n");
        }
        Block::CodeBlock { text, .. } => {
            xml.push_str(
                "    <w:p>\n      <w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F4\"/></w:pPr>\n      \
                     <w:r><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/></w:rPr>",
            );
            let mut lines = text.split('\n');
            if let Some(first) = lines.next() {
                xml.push_str("<w:t xml:space=\"preserve\">");
                xml.push_str(&xml_escape(first.trim_end_matches('\r')));
                xml.push_str("</w:t>");
                for line in lines {
                    xml.push_str("<w:br/><w:t xml:space=\"preserve\">");
                    xml.push_str(&xml_escape(line.trim_end_matches('\r')));
                    xml.push_str("</w:t>");
                }
            } else {
                xml.push_str("<w:t xml:space=\"preserve\"></w:t>");
            }
            xml.push_str("</w:r>\n    </w:p>\n");
        }
        Block::Rule => {
            xml.push_str(
                "    <w:p>\n      <w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"auto\"/></w:pBdr></w:pPr>\n    </w:p>\n",
            );
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            let mut num = *start;
            for item in items {
                for inner_block in item {
                    match inner_block {
                        Block::Paragraph { inlines } => {
                            let prefix = if *ordered {
                                let p = format!("{num}. ");
                                num += 1;
                                p
                            } else {
                                "• ".to_string()
                            };
                            xml.push_str("    <w:p>\n      <w:r><w:t>");
                            xml.push_str(&xml_escape(&prefix));
                            xml.push_str("</w:t></w:r>\n");
                            serialize_inlines(xml, inlines, false, false, false, false);
                            xml.push_str("    </w:p>\n");
                        }
                        other => serialize_block(xml, other),
                    }
                }
            }
        }
        Block::Blockquote { blocks } => {
            for inner in blocks {
                match inner {
                    Block::Paragraph { inlines } => {
                        xml.push_str(
                            "    <w:p>\n      <w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"12\" w:color=\"CCCCCC\"/></w:pBdr></w:pPr>\n",
                        );
                        serialize_inlines(xml, inlines, false, false, false, false);
                        xml.push_str("    </w:p>\n");
                    }
                    other => serialize_block(xml, other),
                }
            }
        }
        Block::Table { header, rows, .. } => {
            let cols = header.len().max(rows.first().map_or(0, Vec::len));
            xml.push_str(
                "    <w:tbl>\n      <w:tblPr><w:tblBorders>\
                <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                <w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                <w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"CCCCCC\"/>\
                </w:tblBorders></w:tblPr>\n",
            );
            xml.push_str("      <w:tblGrid>");
            for _ in 0..cols {
                xml.push_str("<w:gridCol w:w=\"2400\"/>");
            }
            xml.push_str("</w:tblGrid>\n");

            // Header row
            xml.push_str("      <w:tr>\n");
            for cell in header {
                xml.push_str("        <w:tc><w:p>\n");
                serialize_inlines(xml, cell, true, false, false, false);
                xml.push_str("        </w:p></w:tc>\n");
            }
            xml.push_str("      </w:tr>\n");

            // Data rows
            for row in rows {
                xml.push_str("      <w:tr>\n");
                for cell in row {
                    xml.push_str("        <w:tc><w:p>\n");
                    serialize_inlines(xml, cell, false, false, false, false);
                    xml.push_str("        </w:p></w:tc>\n");
                }
                xml.push_str("      </w:tr>\n");
            }
            xml.push_str("    </w:tbl>\n");
        }
        Block::Image { src, alt } => {
            xml.push_str(&format!(
                "    <w:p><w:r><w:t>[Image: {} ({})]</w:t></w:r></w:p>\n",
                xml_escape(alt),
                xml_escape(src)
            ));
        }
    }
}

fn serialize_inlines(
    xml: &mut String,
    inlines: &[Inline],
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
) {
    for inline in inlines {
        match inline {
            Inline::Text(t) => {
                xml.push_str("      <w:r><w:rPr>");
                if bold {
                    xml.push_str("<w:b/>");
                }
                if italic {
                    xml.push_str("<w:i/>");
                }
                if strike {
                    xml.push_str("<w:strike/>");
                }
                if code {
                    xml.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F0F0F0\"/>");
                }
                xml.push_str("</w:rPr><w:t xml:space=\"preserve\">");
                xml.push_str(&xml_escape(t));
                xml.push_str("</w:t></w:r>\n");
            }
            Inline::Code(c) => {
                xml.push_str(
                    "      <w:r><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/>\
                    <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F0F0F0\"/></w:rPr>\
                    <w:t xml:space=\"preserve\">",
                );
                xml.push_str(&xml_escape(c));
                xml.push_str("</w:t></w:r>\n");
            }
            Inline::Strong(children) => {
                serialize_inlines(xml, children, true, italic, strike, code);
            }
            Inline::Emph(children) => {
                serialize_inlines(xml, children, bold, true, strike, code);
            }
            Inline::Strikethrough(children) => {
                serialize_inlines(xml, children, bold, italic, true, code);
            }
            Inline::Link {
                inlines: children, ..
            } => {
                serialize_inlines(xml, children, bold, italic, strike, code);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docx_roundtrip_preserves_document() {
        let doc = Document {
            meta: Metadata {
                title: Some("My Document".to_string()),
                author: Some("Jane Doe".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Introduction".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![
                        Inline::Text("Here is a ".to_string()),
                        Inline::Strong(vec![Inline::Text("bold".to_string())]),
                        Inline::Text(" and ".to_string()),
                        Inline::Emph(vec![Inline::Text("italic".to_string())]),
                        Inline::Text(" test.".to_string()),
                    ],
                },
                Block::Rule,
                Block::Table {
                    header: vec![
                        vec![Inline::Text("Col A".to_string())],
                        vec![Inline::Text("Col B".to_string())],
                    ],
                    rows: vec![vec![
                        vec![Inline::Text("Val 1".to_string())],
                        vec![Inline::Text("Val 2".to_string())],
                    ]],
                    align: vec![Align::None, Align::None],
                },
            ],
        };

        let writer = DocxWriter;
        let bytes = writer.write(&doc, Format::Docx).expect("docx written");
        assert!(!bytes.is_empty());

        let reader = DocxReader;
        let parsed = reader.read(&bytes, Format::Docx).expect("docx read");

        assert_eq!(parsed.meta.title.as_deref(), Some("My Document"));
        assert_eq!(parsed.meta.author.as_deref(), Some("Jane Doe"));
        assert_eq!(parsed.blocks.len(), 4);
        assert!(matches!(parsed.blocks[0], Block::Heading { level: 1, .. }));
        assert!(matches!(parsed.blocks[1], Block::Paragraph { .. }));
        assert!(matches!(parsed.blocks[2], Block::Rule));
        assert!(matches!(parsed.blocks[3], Block::Table { .. }));
    }

    #[test]
    fn docx_rule_xml_and_control_char_stripping() {
        let doc = Document {
            meta: Metadata {
                title: Some("A\x01B".to_string()),
                author: None,
            },
            blocks: vec![
                Block::Paragraph {
                    inlines: vec![Inline::Text("hi\x00\x0Cthere".to_string())],
                },
                Block::Rule,
            ],
        };
        let bytes = DocxWriter.write(&doc, Format::Docx).expect("write docx");
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).expect("open zip");
        let mut doc_xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut doc_xml)
            .unwrap();
        assert!(
            doc_xml.contains("</w:pBdr></w:pPr>"),
            "bad rule xml: {doc_xml}"
        );
        assert!(!doc_xml.contains("</w:pPr></w:pPr>"));
        assert!(doc_xml.contains("hithere"));
        assert!(!doc_xml.contains('\x00') && !doc_xml.contains('\x0C'));
        assert!(zip.by_name("word/styles.xml").is_ok());
        assert!(zip.by_name("word/_rels/document.xml.rels").is_ok());
    }

    #[test]
    fn docx_reader_handles_rsid_attributes_and_breaks() {
        let xml = r#"<w:document><w:body w:rsid="1"><w:p><w:r w:rsidR="001"><w:t>Hello</w:t><w:br/><w:t>World</w:t></w:r></w:p><w:tbl><w:tr w:rsidR="002"><w:tc w:rsid="003"><w:p><w:r w:rsidR="004"><w:t>C1</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
        let blocks = parse_body(xml);
        assert_eq!(blocks.len(), 2);
        assert_eq!(
            blocks[0],
            Block::Paragraph {
                inlines: vec![Inline::Text("Hello\nWorld".to_string())]
            }
        );
        assert!(matches!(blocks[1], Block::Table { .. }));
    }
}
