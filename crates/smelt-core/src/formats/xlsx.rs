//! Native XLSX converter: reads and writes SpreadsheetML via OpenXML ZIP container.
//! Zero external runtime required (LibreOffice not needed).

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native XLSX reader.
pub struct XlsxReader;

/// The native XLSX writer.
pub struct XlsxWriter;

impl Reader for XlsxReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let mut archive = ZipArchive::new(Cursor::new(input)).map_err(|e| ReadError::Parse {
            format: "xlsx".to_string(),
            message: format!("invalid xlsx archive: {e}"),
        })?;

        let shared = read_shared_strings(&mut archive);
        let sheet_list = discover_sheets(&mut archive);
        if sheet_list.is_empty() {
            return Err(ReadError::Parse {
                format: "xlsx".to_string(),
                message: "no worksheets found in xlsx archive".to_string(),
            });
        }

        let multi = sheet_list.len() > 1;
        let mut blocks = Vec::new();
        for (name, path) in sheet_list {
            let Ok(mut f) = archive.by_name(&path) else {
                continue;
            };
            let mut xml = String::new();
            if f.read_to_string(&mut xml).is_err() {
                continue;
            }
            let grid = parse_worksheet_rows(&xml, &shared);
            if grid.is_empty() {
                continue;
            }
            if multi && !name.is_empty() {
                blocks.push(Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text(name)],
                });
            }
            let max_cols = grid.iter().map(Vec::len).max().unwrap_or(0);
            if max_cols == 0 {
                continue;
            }
            let mut norm_rows: Vec<Vec<Vec<Inline>>> = grid
                .into_iter()
                .map(|mut r| {
                    r.resize(max_cols, String::new());
                    r.into_iter()
                        .map(|cell| {
                            if cell.is_empty() {
                                Vec::new()
                            } else {
                                vec![Inline::Text(cell)]
                            }
                        })
                        .collect()
                })
                .collect();
            let header = norm_rows.remove(0);
            blocks.push(Block::Table {
                align: vec![Align::None; max_cols],
                header,
                rows: norm_rows,
            });
        }

        if blocks.is_empty() {
            return Err(ReadError::Parse {
                format: "xlsx".to_string(),
                message: "xlsx workbook contains no readable cells".to_string(),
            });
        }

        Ok(Document {
            meta: Metadata::default(),
            blocks,
        })
    }
}

impl Writer for XlsxWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let sheets = collect_sheets_from_doc(doc);
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);

            write_entry(
                &mut zip,
                "[Content_Types].xml",
                opts,
                &content_types_xml(sheets.len()),
            )?;
            write_entry(&mut zip, "_rels/.rels", opts, ROOT_RELS_XML)?;
            write_entry(&mut zip, "xl/styles.xml", opts, STYLES_XML)?;
            write_entry(&mut zip, "xl/workbook.xml", opts, &workbook_xml(&sheets))?;
            write_entry(
                &mut zip,
                "xl/_rels/workbook.xml.rels",
                opts,
                &workbook_rels_xml(sheets.len()),
            )?;

            for (idx, (_, grid)) in sheets.iter().enumerate() {
                let path = format!("xl/worksheets/sheet{}.xml", idx + 1);
                write_entry(&mut zip, &path, opts, &worksheet_xml(grid))?;
            }

            zip.finish().map_err(|e| WriteError::Serialize {
                format: "xlsx".to_string(),
                message: format!("zip finish error: {e}"),
            })?;
        }
        Ok(buf.into_inner())
    }
}

fn write_entry<W: Write + std::io::Seek>(
    zip: &mut ZipWriter<W>,
    name: &str,
    opts: SimpleFileOptions,
    body: &str,
) -> Result<(), WriteError> {
    zip.start_file(name, opts)
        .map_err(|e| WriteError::Serialize {
            format: "xlsx".to_string(),
            message: format!("zip error: {e}"),
        })?;
    zip.write_all(body.as_bytes())
        .map_err(|e| WriteError::Serialize {
            format: "xlsx".to_string(),
            message: format!("zip write error: {e}"),
        })
}

fn read_shared_strings(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Vec<String> {
    let Ok(mut f) = archive.by_name("xl/sharedStrings.xml") else {
        return Vec::new();
    };
    let mut xml = String::new();
    if f.read_to_string(&mut xml).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = xml.as_str();
    while let Some(si_start) = find_open_tag(rest, "si") {
        let after = &rest[si_start..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let content_start = &after[gt + 1..];
        let Some(si_end) = content_start.find("</si>") else {
            break;
        };
        let si_body = &content_start[..si_end];
        out.push(extract_all_t_text(si_body));
        rest = &content_start[si_end + 5..];
    }
    out
}

fn discover_sheets(archive: &mut ZipArchive<Cursor<&[u8]>>) -> Vec<(String, String)> {
    let mut rels: HashMap<String, String> = HashMap::new();
    if let Ok(mut f) = archive.by_name("xl/_rels/workbook.xml.rels") {
        let mut xml = String::new();
        if f.read_to_string(&mut xml).is_ok() {
            let mut rest = xml.as_str();
            while let Some(pos) = rest.find("<Relationship ") {
                let after = &rest[pos..];
                let Some(end) = after.find('>') else {
                    break;
                };
                let tag = &after[..end];
                if let (Some(id), Some(target)) =
                    (extract_attr(tag, "Id"), extract_attr(tag, "Target"))
                {
                    let norm = target.trim_start_matches('/').to_string();
                    let full = if norm.starts_with("xl/") {
                        norm
                    } else {
                        format!("xl/{norm}")
                    };
                    rels.insert(id, full);
                }
                rest = &after[end + 1..];
            }
        }
    }

    let mut sheets = Vec::new();
    if let Ok(mut f) = archive.by_name("xl/workbook.xml") {
        let mut xml = String::new();
        if f.read_to_string(&mut xml).is_ok() {
            let mut rest = xml.as_str();
            while let Some(pos) = rest.find("<sheet ") {
                let after = &rest[pos..];
                let Some(end) = after.find('>') else {
                    break;
                };
                let tag = &after[..end];
                let name = extract_attr(tag, "name")
                    .map(|s| unescape_xml(&s))
                    .unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1));
                let rid = extract_attr(tag, "r:id").or_else(|| extract_attr(tag, "id"));
                if let Some(id) = rid
                    && let Some(target) = rels.get(&id)
                {
                    sheets.push((name, target.clone()));
                }
                rest = &after[end + 1..];
            }
        }
    }

    if !sheets.is_empty() {
        return sheets;
    }

    // Fallback: scan xl/worksheets/sheet*.xml sorted numerically.
    let mut found: Vec<(u32, String)> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            let n = entry.name().to_string();
            if let Some(rest) = n.strip_prefix("xl/worksheets/sheet")
                && let Some(num_s) = rest.strip_suffix(".xml")
                && let Ok(num) = num_s.parse::<u32>()
            {
                found.push((num, n));
            }
        }
    }
    found.sort_by_key(|(num, _)| *num);
    found
        .into_iter()
        .map(|(num, path)| (format!("Sheet{num}"), path))
        .collect()
}

fn parse_worksheet_rows(xml: &str, shared: &[String]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(pos) = find_open_tag(rest, "row") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</row>") else {
            break;
        };
        let row_body = &body_start[..end];
        let row_cells = parse_row_cells(row_body, shared);
        if row_cells.iter().any(|c| !c.is_empty()) {
            rows.push(row_cells);
        }
        rest = &body_start[end + 6..];
    }
    rows
}

fn parse_row_cells(row_xml: &str, shared: &[String]) -> Vec<String> {
    let mut cells: Vec<String> = Vec::new();
    let mut rest = row_xml;
    let mut next_col = 0usize;

    while let Some(pos) = find_open_tag(rest, "c") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let open_tag = &after[..gt];
        let col_idx = extract_attr(open_tag, "r")
            .and_then(|r| col_ref_to_index(&r))
            .unwrap_or(next_col);
        let cell_type = extract_attr(open_tag, "t").unwrap_or_default();

        if open_tag.ends_with('/') {
            if col_idx >= cells.len() {
                cells.resize(col_idx + 1, String::new());
            }
            next_col = col_idx + 1;
            rest = &after[gt + 1..];
            continue;
        }

        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</c>") else {
            break;
        };
        let cell_body = &body_start[..end];
        let val = match cell_type.as_str() {
            "s" => {
                let raw = extract_tag(cell_body, "v").unwrap_or_default();
                raw.trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| shared.get(idx))
                    .cloned()
                    .unwrap_or_default()
            }
            "inlineStr" => extract_all_t_text(cell_body),
            "b" => match extract_tag(cell_body, "v").as_deref().map(str::trim) {
                Some("1") => "TRUE".to_string(),
                Some("0") => "FALSE".to_string(),
                Some(other) => other.to_string(),
                None => String::new(),
            },
            _ => extract_tag(cell_body, "v")
                .map(|s| unescape_xml(&s))
                .unwrap_or_default(),
        };

        if col_idx >= cells.len() {
            cells.resize(col_idx + 1, String::new());
        }
        cells[col_idx] = val;
        next_col = col_idx + 1;
        rest = &body_start[end + 4..];
    }

    cells
}

fn col_ref_to_index(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut saw = false;
    for b in cell_ref.bytes() {
        if b.is_ascii_alphabetic() {
            saw = true;
            let digit = (b.to_ascii_uppercase() - b'A') as usize + 1;
            col = col.checked_mul(26)?.checked_add(digit)?;
        } else {
            break;
        }
    }
    saw.then(|| col.saturating_sub(1))
}

fn index_to_col_ref(mut idx: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn find_open_tag(s: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut offset = 0;
    while let Some(pos) = s[offset..].find(&needle) {
        let abs = offset + pos;
        let next = s.as_bytes().get(abs + needle.len()).copied();
        if matches!(next, Some(b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n')) {
            return Some(abs);
        }
        offset = abs + needle.len();
    }
    None
}

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let start = find_open_tag(xml, tag)?;
    let after = &xml[start..];
    let gt = after.find('>')?;
    if after[..gt].ends_with('/') {
        return Some(String::new());
    }
    let body = &after[gt + 1..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    Some(body[..end].to_string())
}

fn extract_all_t_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(pos) = find_open_tag(rest, "t") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</t>") else {
            break;
        };
        out.push_str(&unescape_xml(&body[..end]));
        rest = &body[end + 4..];
    }
    out
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let mut offset = 0;
    while let Some(pos) = tag[offset..].find(&needle) {
        let abs = offset + pos;
        let prev_ok = abs == 0
            || matches!(
                tag.as_bytes().get(abs - 1),
                Some(b' ' | b'\t' | b'\r' | b'\n')
            );
        if prev_ok {
            let val_start = abs + needle.len();
            let rest = &tag[val_start..];
            let end = rest.find('"')?;
            return Some(rest[..end].to_string());
        }
        offset = abs + needle.len();
    }
    None
}

fn collect_sheets_from_doc(doc: &Document) -> Vec<(String, Vec<Vec<String>>)> {
    let mut sheets = Vec::new();
    let mut used_names: HashMap<String, usize> = HashMap::new();
    let mut pending_name: Option<String> = None;

    for block in &doc.blocks {
        match block {
            Block::Heading { inlines, .. } => {
                pending_name = Some(inlines_to_text(inlines));
            }
            Block::Table { header, rows, .. } => {
                let mut grid = Vec::new();
                if !header.is_empty() {
                    grid.push(header.iter().map(|c| inlines_to_text(c)).collect());
                }
                for row in rows {
                    grid.push(row.iter().map(|c| inlines_to_text(c)).collect());
                }
                let raw_name = pending_name
                    .take()
                    .unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1));
                let base = sanitize_sheet_name(&raw_name, sheets.len() + 1);
                let name = unique_sheet_name(&base, &mut used_names);
                sheets.push((name, grid));
            }
            _ => {}
        }
    }

    if !sheets.is_empty() {
        return sheets;
    }

    // No tables in source doc: export structured 2-column (Type, Content) sheet.
    let mut grid = vec![vec!["Type".to_string(), "Content".to_string()]];
    for block in &doc.blocks {
        let (kind, text) = match block {
            Block::Heading { level, inlines } => {
                (format!("Heading {level}"), inlines_to_text(inlines))
            }
            Block::Paragraph { inlines } => ("Paragraph".to_string(), inlines_to_text(inlines)),
            Block::CodeBlock { text, .. } => ("Code".to_string(), text.clone()),
            Block::List { items, .. } => ("List".to_string(), format!("{} items", items.len())),
            Block::Blockquote { blocks } => {
                ("Quote".to_string(), format!("{} blocks", blocks.len()))
            }
            Block::Image { alt, src } => ("Image".to_string(), format!("{alt} ({src})")),
            Block::Rule => ("Rule".to_string(), "---".to_string()),
            Block::Table { .. } => continue,
        };
        grid.push(vec![kind, text]);
    }
    vec![("Sheet1".to_string(), grid)]
}

fn sanitize_sheet_name(name: &str, fallback_idx: usize) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
        .take(31)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        format!("Sheet{fallback_idx}")
    } else {
        trimmed.to_string()
    }
}

fn unique_sheet_name(base: &str, used: &mut HashMap<String, usize>) -> String {
    let key = base.to_lowercase();
    let count = used.entry(key).or_insert(0);
    *count += 1;
    if *count == 1 {
        return base.to_string();
    }
    let suffix = format!(" ({})", *count);
    let max_prefix = 31usize.saturating_sub(suffix.chars().count());
    let prefix: String = base.chars().take(max_prefix).collect();
    format!("{prefix}{suffix}")
}

fn inlines_to_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Strong(c)
            | Inline::Emph(c)
            | Inline::Strikethrough(c)
            | Inline::Link { inlines: c, .. } => s.push_str(&inlines_to_text(c)),
        }
    }
    s
}

fn escape_xml(s: &str) -> String {
    super::escape_xml(s)
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn content_types_xml(sheet_count: usize) -> String {
    let mut overrides = String::new();
    for i in 1..=sheet_count {
        overrides.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\
{overrides}</Types>"
    )
}

const ROOT_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
</Relationships>";

const STYLES_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
<fills count=\"1\"><fill><patternFill patternType=\"none\"/></fill></fills>\
<borders count=\"1\"><border/></borders>\
<cellXfs count=\"1\"><xf fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs>\
</styleSheet>";

fn workbook_xml(sheets: &[(String, Vec<Vec<String>>)]) -> String {
    let mut items = String::new();
    for (idx, (name, _)) in sheets.iter().enumerate() {
        let id = idx + 1;
        items.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{id}\" r:id=\"rId{id}\"/>",
            escape_xml(name)
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<sheets>{items}</sheets></workbook>"
    )
}

fn workbook_rels_xml(sheet_count: usize) -> String {
    let mut items = String::new();
    for i in 1..=sheet_count {
        items.push_str(&format!(
            "<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
        ));
    }
    items.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        sheet_count + 1
    ));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{items}</Relationships>"
    )
}

fn worksheet_xml(grid: &[Vec<String>]) -> String {
    let mut body = String::new();
    for (r_idx, row) in grid.iter().enumerate() {
        let r_num = r_idx + 1;
        body.push_str(&format!("<row r=\"{r_num}\">"));
        for (c_idx, val) in row.iter().enumerate() {
            let cell_ref = format!("{}{r_num}", index_to_col_ref(c_idx));
            body.push_str(&format!(
                "<c r=\"{cell_ref}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                escape_xml(val)
            ));
        }
        body.push_str("</row>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<sheetData>{body}</sheetData></worksheet>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn col_ref_roundtrips() {
        assert_eq!(col_ref_to_index("A1"), Some(0));
        assert_eq!(col_ref_to_index("C2"), Some(2));
        assert_eq!(col_ref_to_index("Z9"), Some(25));
        assert_eq!(col_ref_to_index("AA1"), Some(26));
        assert_eq!(index_to_col_ref(0), "A");
        assert_eq!(index_to_col_ref(25), "Z");
        assert_eq!(index_to_col_ref(26), "AA");
    }

    #[test]
    fn xlsx_roundtrip_preserves_table() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![Block::Table {
                align: vec![Align::None, Align::None],
                header: vec![
                    vec![Inline::Text("Name".to_string())],
                    vec![Inline::Text("Score".to_string())],
                ],
                rows: vec![
                    vec![
                        vec![Inline::Text("Alice".to_string())],
                        vec![Inline::Text("95".to_string())],
                    ],
                    vec![
                        vec![Inline::Text("Bob".to_string())],
                        vec![Inline::Text("88".to_string())],
                    ],
                ],
            }],
        };

        let bytes = XlsxWriter.write(&doc, Format::Xlsx).expect("write xlsx");
        let parsed = XlsxReader.read(&bytes, Format::Xlsx).expect("read xlsx");
        assert_eq!(parsed, doc);
    }

    #[test]
    fn xlsx_reads_shared_strings_and_sparse_cells() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            write_entry(
                &mut zip,
                "xl/sharedStrings.xml",
                opts,
                "<sst><si><t>Product</t></si><si><t>Price</t></si><si><t>Apple</t></si></sst>",
            )
            .unwrap();
            write_entry(
                &mut zip,
                "xl/worksheets/sheet1.xml",
                opts,
                "<worksheet><sheetData>\
<row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"s\"><v>1</v></c></row>\
<row r=\"2\"><c r=\"A2\" t=\"s\"><v>2</v></c><c r=\"C2\"><v>1.5</v></c></row>\
</sheetData></worksheet>",
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let doc = XlsxReader
            .read(&buf.into_inner(), Format::Xlsx)
            .expect("read sparse xlsx");
        assert_eq!(doc.blocks.len(), 1);
        match &doc.blocks[0] {
            Block::Table { header, rows, .. } => {
                assert_eq!(header.len(), 3);
                assert_eq!(header[0], vec![Inline::Text("Product".to_string())]);
                assert!(header[1].is_empty());
                assert_eq!(header[2], vec![Inline::Text("Price".to_string())]);
                assert_eq!(rows[0][0], vec![Inline::Text("Apple".to_string())]);
                assert_eq!(rows[0][2], vec![Inline::Text("1.5".to_string())]);
            }
            other => panic!("expected table, got {other:?}"),
        }
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn xlsx_to_pdf_converts_cleanly() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![Block::Table {
                align: vec![Align::None, Align::None],
                header: vec![
                    vec![Inline::Text("Item".to_string())],
                    vec![Inline::Text("Total".to_string())],
                ],
                rows: vec![vec![
                    vec![Inline::Text("Widget".to_string())],
                    vec![Inline::Text("42".to_string())],
                ]],
            }],
        };
        let xlsx = XlsxWriter.write(&doc, Format::Xlsx).expect("write xlsx");
        let parsed = XlsxReader.read(&xlsx, Format::Xlsx).expect("read xlsx");
        let pdf = crate::formats::pdf::PdfWriter
            .write(&parsed, Format::Pdf)
            .expect("write pdf");
        assert!(pdf.starts_with(b"%PDF-"));
        let re_read = crate::formats::pdf::PdfReader
            .read(&pdf, Format::Pdf)
            .expect("read pdf");
        assert!(!re_read.blocks.is_empty());
    }
}
