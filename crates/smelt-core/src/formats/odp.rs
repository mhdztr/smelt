//! Native ODP converter: reads and writes OpenDocument Presentations via ZIP + XML.
//! Zero external runtime required (LibreOffice not needed).

use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

const ODP_MIMETYPE: &str = "application/vnd.oasis.opendocument.presentation";

/// The native ODP reader.
pub struct OdpReader;

/// The native ODP writer.
pub struct OdpWriter;

impl Reader for OdpReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let mut archive = ZipArchive::new(Cursor::new(input)).map_err(|e| ReadError::Parse {
            format: "odp".to_string(),
            message: format!("invalid odp archive: {e}"),
        })?;

        let mut content_file = archive
            .by_name("content.xml")
            .map_err(|e| ReadError::Parse {
                format: "odp".to_string(),
                message: format!("content.xml missing in odp: {e}"),
            })?;
        let mut xml = String::new();
        content_file
            .read_to_string(&mut xml)
            .map_err(|e| ReadError::Parse {
                format: "odp".to_string(),
                message: format!("failed to read content.xml: {e}"),
            })?;

        let blocks = parse_pages(&xml);
        if blocks.is_empty() {
            return Err(ReadError::Parse {
                format: "odp".to_string(),
                message: "odp presentation contains no readable text".to_string(),
            });
        }

        Ok(Document {
            meta: Metadata::default(),
            blocks,
        })
    }
}

impl Writer for OdpWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let slides = split_slides(&doc.blocks);
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let stored = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .unix_permissions(0o644);
            let deflated = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o644);

            write_entry(&mut zip, "mimetype", stored, ODP_MIMETYPE)?;
            write_entry(&mut zip, "META-INF/manifest.xml", deflated, MANIFEST_XML)?;
            write_entry(&mut zip, "meta.xml", deflated, META_XML)?;
            write_entry(&mut zip, "styles.xml", deflated, STYLES_XML)?;
            write_entry(
                &mut zip,
                "content.xml",
                deflated,
                &build_content_xml(&slides),
            )?;
            zip.finish().map_err(|e| WriteError::Serialize {
                format: "odp".to_string(),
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
            format: "odp".to_string(),
            message: format!("zip error: {e}"),
        })?;
    zip.write_all(body.as_bytes())
        .map_err(|e| WriteError::Serialize {
            format: "odp".to_string(),
            message: format!("zip write error: {e}"),
        })
}

fn parse_pages(xml: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rest = xml;
    let mut page_idx = 0usize;
    while let Some(pos) = rest.find("<draw:page") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</draw:page>") else {
            break;
        };
        let page_xml = &body[..end];
        let paras = extract_text_p(page_xml);
        if !paras.is_empty() {
            if page_idx > 0 {
                blocks.push(Block::Rule);
            }
            let mut iter = paras.into_iter();
            if let Some(first) = iter.next() {
                blocks.push(Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text(first)],
                });
            }
            for p in iter {
                blocks.push(Block::Paragraph {
                    inlines: vec![Inline::Text(p)],
                });
            }
            page_idx += 1;
        }
        rest = &body[end + 12..];
    }
    blocks
}

fn extract_text_p(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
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
        let text = unescape_xml(&strip_tags(&body[..end]));
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
        rest = &body[end + 9..];
    }
    out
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

fn split_slides(blocks: &[Block]) -> Vec<Vec<&Block>> {
    let mut slides = Vec::new();
    let mut current = Vec::new();
    for b in blocks {
        match b {
            Block::Rule => {
                if !current.is_empty() {
                    slides.push(std::mem::take(&mut current));
                }
            }
            Block::Heading { level, .. } if *level <= 2 && !current.is_empty() => {
                slides.push(std::mem::take(&mut current));
                current.push(b);
            }
            _ => current.push(b),
        }
    }
    if !current.is_empty() || slides.is_empty() {
        slides.push(current);
    }
    slides
}

fn block_to_lines(b: &Block) -> Vec<String> {
    match b {
        Block::Heading { inlines, .. } | Block::Paragraph { inlines } => {
            vec![inlines_to_text(inlines)]
        }
        Block::CodeBlock { text, .. } => text.lines().map(str::to_string).collect(),
        Block::List { items, .. } => items
            .iter()
            .flat_map(|item| item.iter().flat_map(block_to_lines))
            .collect(),
        Block::Blockquote { blocks } => blocks.iter().flat_map(block_to_lines).collect(),
        Block::Table { header, rows, .. } => {
            let mut out = Vec::new();
            if !header.is_empty() {
                out.push(
                    header
                        .iter()
                        .map(|c| inlines_to_text(c))
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
            }
            for r in rows {
                out.push(
                    r.iter()
                        .map(|c| inlines_to_text(c))
                        .collect::<Vec<_>>()
                        .join(" | "),
                );
            }
            out
        }
        _ => Vec::new(),
    }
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

fn build_content_xml(slides: &[Vec<&Block>]) -> String {
    let mut body = String::new();
    for (idx, slide) in slides.iter().enumerate() {
        body.push_str(&format!(
            "<draw:page draw:name=\"page{}\" draw:master-page-name=\"Default\">\
<draw:frame svg:x=\"1.5cm\" svg:y=\"1.5cm\" svg:width=\"25cm\" svg:height=\"18cm\"><draw:text-box>",
            idx + 1
        ));
        for b in slide {
            for line in block_to_lines(b) {
                body.push_str(&format!("<text:p>{}</text:p>", escape_xml(&line)));
            }
        }
        body.push_str("</draw:text-box></draw:frame></draw:page>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" \
xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\" \
office:version=\"1.2\">\
<office:body><office:presentation>{body}</office:presentation></office:body></office:document-content>"
    )
}

const MANIFEST_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
<manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"application/vnd.oasis.opendocument.presentation\"/>\
<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
<manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/>\
<manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>\
</manifest:manifest>";

const STYLES_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<office:document-styles xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
office:version=\"1.2\">\
<office:automatic-styles>\
<style:page-layout style:name=\"PM1\">\
<style:page-layout-properties fo:page-width=\"28cm\" fo:page-height=\"21cm\" style:print-orientation=\"landscape\" fo:margin-top=\"1cm\" fo:margin-bottom=\"1cm\" fo:margin-left=\"1cm\" fo:margin-right=\"1cm\"/>\
</style:page-layout>\
</office:automatic-styles>\
<office:master-styles>\
<style:master-page style:name=\"Default\" style:page-layout-name=\"PM1\"/>\
</office:master-styles>\
</office:document-styles>";

const META_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<office:document-meta xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" office:version=\"1.2\">\
<office:meta/></office:document-meta>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odp_multislide_roundtrip() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![
                Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text("Intro".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("Welcome".to_string())],
                },
                Block::Rule,
                Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text("Summary".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("Done".to_string())],
                },
            ],
        };
        let bytes = OdpWriter.write(&doc, Format::Odp).expect("write odp");
        let parsed = OdpReader.read(&bytes, Format::Odp).expect("read odp");
        assert_eq!(parsed, doc);
    }
}
