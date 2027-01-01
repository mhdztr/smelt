//! Native ODS converter: reads and writes OpenDocument Spreadsheets via ZIP + XML.
//! Zero external runtime required (LibreOffice not needed).

use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

const ODS_MIMETYPE: &str = "application/vnd.oasis.opendocument.spreadsheet";
const MAX_COL_REPEAT: usize = 256;

/// The native ODS reader.
pub struct OdsReader;

/// The native ODS writer.
pub struct OdsWriter;

impl Reader for OdsReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let mut archive = ZipArchive::new(Cursor::new(input)).map_err(|e| ReadError::Parse {
            format: "ods".to_string(),
            message: format!("invalid ods archive: {e}"),
        })?;

        let mut content_file = archive
            .by_name("content.xml")
            .map_err(|e| ReadError::Parse {
                format: "ods".to_string(),
                message: format!("content.xml missing in ods: {e}"),
            })?;
        let mut xml = String::new();
        content_file
            .read_to_string(&mut xml)
            .map_err(|e| ReadError::Parse {
                format: "ods".to_string(),
                message: format!("failed to read content.xml: {e}"),
            })?;

        let tables = parse_ods_tables(&xml);
        if tables.is_empty() {
            return Err(ReadError::Parse {
                format: "ods".to_string(),
                message: "no tables found in ods".to_string(),
            });
        }

        let multi = tables.len() > 1;
        let mut blocks = Vec::new();
        for (name, grid) in tables {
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
                        .map(|c| {
                            if c.is_empty() {
                                Vec::new()
                            } else {
                                vec![Inline::Text(c)]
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
                format: "ods".to_string(),
                message: "ods spreadsheet contains no readable rows".to_string(),
            });
        }

        Ok(Document {
            meta: Metadata::default(),
            blocks,
        })
    }
}

impl Writer for OdsWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let sheets = collect_sheets(doc);
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let stored = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .unix_permissions(0o644);
            let deflated = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o644);

            write_entry(&mut zip, "mimetype", stored, ODS_MIMETYPE)?;
            write_entry(&mut zip, "META-INF/manifest.xml", deflated, MANIFEST_XML)?;
            write_entry(&mut zip, "meta.xml", deflated, META_XML)?;
            write_entry(
                &mut zip,
                "content.xml",
                deflated,
                &build_content_xml(&sheets),
            )?;

            zip.finish().map_err(|e| WriteError::Serialize {
                format: "ods".to_string(),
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
            format: "ods".to_string(),
            message: format!("zip error: {e}"),
        })?;
    zip.write_all(body.as_bytes())
        .map_err(|e| WriteError::Serialize {
            format: "ods".to_string(),
            message: format!("zip write error: {e}"),
        })
}

fn parse_ods_tables(xml: &str) -> Vec<(String, Vec<Vec<String>>)> {
    let mut tables = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<table:table ") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let open = &after[..gt];
        let name = extract_attr(open, "table:name")
            .map(|s| unescape_xml(&s))
            .unwrap_or_else(|| format!("Sheet{}", tables.len() + 1));
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</table:table>") else {
            break;
        };
        let table_body = &body_start[..end];
        let rows = parse_rows(table_body);
        if !rows.is_empty() {
            tables.push((name, rows));
        }
        rest = &body_start[end + 14..];
    }
    tables
}

fn parse_rows(xml: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<table:table-row") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</table:table-row>") else {
            break;
        };
        let row_body = &body_start[..end];
        let mut cells = parse_cells(row_body);
        while cells.last().is_some_and(String::is_empty) {
            cells.pop();
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
        rest = &body_start[end + 18..];
    }
    rows
}

fn parse_cells(row_xml: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut rest = row_xml;
    while let Some(pos) = rest.find("<table:table-cell") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let open = &after[..gt];
        let repeat = extract_attr(open, "table:number-columns-repeated")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, MAX_COL_REPEAT);
        if open.ends_with('/') {
            for _ in 0..repeat {
                cells.push(String::new());
            }
            rest = &after[gt + 1..];
            continue;
        }
        let body_start = &after[gt + 1..];
        let Some(end) = body_start.find("</table:table-cell>") else {
            break;
        };
        let cell_body = &body_start[..end];
        let text = extract_text_p(cell_body);
        for _ in 0..repeat {
            cells.push(text.clone());
        }
        rest = &body_start[end + 19..];
    }
    cells
}

fn extract_text_p(xml: &str) -> String {
    let mut parts = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<text:p") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</text:p>") else {
            break;
        };
        parts.push(unescape_xml(&strip_tags(&body[..end])));
        rest = &body[end + 9..];
    }
    parts.join(" ")
}

fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let pos = tag.find(&needle)?;
    let rest = &tag[pos + needle.len()..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn collect_sheets(doc: &Document) -> Vec<(String, Vec<Vec<String>>)> {
    let mut sheets = Vec::new();
    let mut used_names: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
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
                let raw = pending_name
                    .take()
                    .unwrap_or_else(|| format!("Sheet{}", sheets.len() + 1));
                let trimmed = raw.trim();
                let base = if trimmed.is_empty() {
                    format!("Sheet{}", sheets.len() + 1)
                } else {
                    trimmed.to_string()
                };
                let key = base.to_lowercase();
                let count = used_names.entry(key).or_insert(0);
                *count += 1;
                let name = if *count == 1 {
                    base
                } else {
                    format!("{base} ({count})")
                };
                sheets.push((name, grid));
            }
            _ => {}
        }
    }
    if !sheets.is_empty() {
        return sheets;
    }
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

fn inlines_to_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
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

fn build_content_xml(sheets: &[(String, Vec<Vec<String>>)]) -> String {
    let mut body = String::new();
    for (name, grid) in sheets {
        let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
        body.push_str(&format!(
            "<table:table table:name=\"{}\">",
            escape_xml(name)
        ));
        if cols > 0 {
            body.push_str(&format!(
                "<table:table-column table:number-columns-repeated=\"{cols}\"/>"
            ));
        }
        for row in grid {
            body.push_str("<table:table-row>");
            for cell in row {
                body.push_str(&format!(
                    "<table:table-cell office:value-type=\"string\"><text:p>{}</text:p></table:table-cell>",
                    escape_xml(cell)
                ));
            }
            body.push_str("</table:table-row>");
        }
        body.push_str("</table:table>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" office:version=\"1.2\">\
<office:body><office:spreadsheet>{body}</office:spreadsheet></office:body></office:document-content>"
    )
}

const MANIFEST_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
<manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\"/>\
<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
<manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>\
</manifest:manifest>";

const META_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<office:document-meta xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" office:version=\"1.2\">\
<office:meta/></office:document-meta>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ods_roundtrip_preserves_table() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![Block::Table {
                align: vec![Align::None, Align::None],
                header: vec![
                    vec![Inline::Text("City".to_string())],
                    vec![Inline::Text("Pop".to_string())],
                ],
                rows: vec![vec![
                    vec![Inline::Text("Jakarta".to_string())],
                    vec![Inline::Text("10M".to_string())],
                ]],
            }],
        };
        let bytes = OdsWriter.write(&doc, Format::Ods).expect("write ods");
        let parsed = OdsReader.read(&bytes, Format::Ods).expect("read ods");
        assert_eq!(parsed, doc);
    }

    #[test]
    fn ods_expands_repeated_columns() {
        let xml = "<office:spreadsheet><table:table table:name=\"S1\">\
<table:table-row><table:table-cell><text:p>A</text:p></table:table-cell>\
<table:table-cell table:number-columns-repeated=\"2\"><text:p>B</text:p></table:table-cell></table:table-row>\
</table:table></office:spreadsheet>";
        let tables = parse_ods_tables(xml);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].1[0], vec!["A", "B", "B"]);
    }
}
