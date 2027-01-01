//! EPUB converter: zip + XHTML spine; reuses the HTML converter.

use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

use super::html::HtmlReader;

const EPUB_BOOK_ID: &str = "urn:uuid:smelt-00000000-0000-4000-8000-000000000001";

/// The epub reader.
pub struct EpubReader;

/// The epub writer.
pub struct EpubWriter;

impl Reader for EpubReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let cursor = Cursor::new(input);
        let mut archive = ZipArchive::new(cursor).map_err(|e| ReadError::Parse {
            format: "epub".to_string(),
            message: format!("invalid epub zip: {e}"),
        })?;

        let mut meta = Metadata::default();
        // Try to extract metadata from OPF if present
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| ReadError::Parse {
                format: "epub".to_string(),
                message: format!("epub read error: {e}"),
            })?;
            let name = file.name().to_string();
            if name.ends_with(".opf") {
                let mut contents = String::new();
                file.read_to_string(&mut contents).ok();
                if let Some(title) = extract_tag(&contents, "dc:title") {
                    meta.title = Some(title);
                }
                if let Some(author) = extract_tag(&contents, "dc:creator") {
                    meta.author = Some(author);
                }
                break;
            }
        }

        // Collect HTML/XHTML files from spine - look for common patterns
        let mut html_parts: Vec<String> = Vec::new();
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(|e| ReadError::Parse {
                format: "epub".to_string(),
                message: format!("epub read error: {e}"),
            })?;
            let name = file.name().to_string();
            if name.starts_with("META-INF/") {
                continue;
            }
            if name == "mimetype" || name.ends_with(".opf") || name.ends_with(".ncx") {
                continue;
            }
            if name.ends_with(".xhtml") || name.ends_with(".html") || name.ends_with(".htm") {
                let mut contents = String::new();
                if file.read_to_string(&mut contents).is_ok() {
                    html_parts.push(contents);
                }
            }
        }

        if html_parts.is_empty() {
            return Err(ReadError::Parse {
                format: "epub".to_string(),
                message: "no readable content in epub".to_string(),
            });
        }

        let combined = html_parts.join("\n");
        // Parse as HTML fragment/document
        let html_doc = HtmlReader.read(combined.as_bytes(), Format::Html)?;
        Ok(Document {
            meta,
            blocks: html_doc.blocks,
        })
    }
}

fn extract_tag(s: &str, tag: &str) -> Option<String> {
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(pos) = s[offset..].find(&needle) {
        let abs = offset + pos;
        let next = s.as_bytes().get(abs + needle.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'/' | b'\t' | b'\r' | b'\n')) {
            let gt = abs + s[abs..].find('>')?;
            if s[abs..gt].trim_end().ends_with('/') {
                return None;
            }
            let rest = &s[gt + 1..];
            let end_tag = format!("</{tag}>");
            let end = rest.find(&end_tag)?;
            let content = unesc_xml(strip_tags(&rest[..end]).trim());
            if !content.is_empty() {
                return Some(content);
            }
            return None;
        }
        offset = abs + needle.len();
    }
    None
}

fn unesc_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn strip_tags(s: &str) -> String {
    let mut result = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        if c == '<' {
            in_tag = true;
            continue;
        }
        if c == '>' && in_tag {
            in_tag = false;
            continue;
        }
        if !in_tag {
            result.push(c);
        }
    }
    result.trim().to_string()
}

impl Writer for EpubWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut buffer = Cursor::new(Vec::new());
        let mut zip = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o644);

        // mimetype must be first and uncompressed
        zip.start_file("mimetype", options)
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(b"application/epub+zip")
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;

        let options_deflated = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);

        zip.start_file("META-INF/container.xml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#,
        )
        .map_err(|e| WriteError::Serialize {
            format: "epub".to_string(),
            message: format!("zip error: {e}"),
        })?;

        // Convert document to strict XHTML 1.1
        let xhtml = serialize_xhtml(doc);

        zip.start_file("OEBPS/content.xhtml", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(xhtml.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;

        let title = doc.meta.title.as_deref().unwrap_or("Untitled");
        let author = doc.meta.author.as_deref().unwrap_or("Unknown");
        let opf = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" unique-identifier="BookId" version="2.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="BookId">{EPUB_BOOK_ID}</dc:identifier>
    <dc:title>{}</dc:title>
    <dc:creator>{}</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="content" href="content.xhtml" media-type="application/xhtml+xml"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="content"/>
  </spine>
</package>
"#,
            esc_xml(title),
            esc_xml(author)
        );
        zip.start_file("OEBPS/content.opf", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(opf.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;

        let ncx = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head>
    <meta name="dtb:uid" content="{EPUB_BOOK_ID}"/>
  </head>
  <docTitle><text>{}</text></docTitle>
  <navMap>
    <navPoint id="navPoint-1" playOrder="1">
      <navLabel><text>{}</text></navLabel>
      <content src="content.xhtml"/>
    </navPoint>
  </navMap>
</ncx>
"#,
            esc_xml(title),
            esc_xml(title)
        );
        zip.start_file("OEBPS/toc.ncx", options_deflated)
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;
        zip.write_all(ncx.as_bytes())
            .map_err(|e| WriteError::Serialize {
                format: "epub".to_string(),
                message: format!("zip error: {e}"),
            })?;

        zip.finish().map_err(|e| WriteError::Serialize {
            format: "epub".to_string(),
            message: format!("zip error: {e}"),
        })?;
        Ok(buffer.into_inner())
    }
}

fn esc_xml(s: &str) -> String {
    super::escape_xml(s)
}

fn serialize_xhtml(doc: &Document) -> String {
    let mut out = String::with_capacity(1024);
    out.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <html xmlns=\"http://www.w3.org/1999/xhtml\">\n<head>\n",
    );
    let title = doc.meta.title.as_deref().unwrap_or("Untitled");
    out.push_str("<title>");
    super::escape_xml_to(&mut out, title);
    out.push_str("</title>\n");
    if let Some(author) = &doc.meta.author {
        out.push_str("<meta name=\"author\" content=\"");
        super::escape_xml_to(&mut out, author);
        out.push_str("\"/>\n");
    }
    out.push_str("</head>\n<body>\n");
    for block in &doc.blocks {
        write_xhtml_block(block, &mut out);
    }
    out.push_str("</body>\n</html>\n");
    out
}

fn write_xhtml_block(block: &Block, out: &mut String) {
    match block {
        Block::Heading { level, inlines } => {
            let lvl = (*level).clamp(1, 6);
            out.push_str(&format!("<h{lvl}>"));
            write_xhtml_inlines(inlines, out);
            out.push_str(&format!("</h{lvl}>\n"));
        }
        Block::Paragraph { inlines } => {
            out.push_str("<p>");
            write_xhtml_inlines(inlines, out);
            out.push_str("</p>\n");
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            if *ordered {
                if *start != 1 {
                    out.push_str(&format!("<ol start=\"{start}\">\n"));
                } else {
                    out.push_str("<ol>\n");
                }
            } else {
                out.push_str("<ul>\n");
            }
            for item in items {
                out.push_str("<li>");
                for b in item {
                    write_xhtml_block(b, out);
                }
                out.push_str("</li>\n");
            }
            out.push_str(if *ordered { "</ol>\n" } else { "</ul>\n" });
        }
        Block::Blockquote { blocks } => {
            out.push_str("<blockquote>\n");
            for b in blocks {
                write_xhtml_block(b, out);
            }
            out.push_str("</blockquote>\n");
        }
        Block::CodeBlock { lang, text } => {
            out.push_str("<pre><code");
            if let Some(l) = lang
                && !l.is_empty()
            {
                out.push_str(" class=\"language-");
                super::escape_xml_to(out, l);
                out.push('"');
            }
            out.push('>');
            super::escape_xml_to(out, text);
            out.push_str("</code></pre>\n");
        }
        Block::Table {
            header,
            rows,
            align,
        } => {
            out.push_str("<table>\n<thead><tr>");
            for (i, cell) in header.iter().enumerate() {
                write_xhtml_cell("th", cell, align.get(i).copied(), out);
            }
            out.push_str("</tr></thead>\n<tbody>\n");
            for row in rows {
                out.push_str("<tr>");
                for (i, cell) in row.iter().enumerate() {
                    write_xhtml_cell("td", cell, align.get(i).copied(), out);
                }
                out.push_str("</tr>\n");
            }
            out.push_str("</tbody>\n</table>\n");
        }
        Block::Image { src, alt } => {
            out.push_str("<img src=\"");
            super::escape_xml_to(out, src);
            out.push_str("\" alt=\"");
            super::escape_xml_to(out, alt);
            out.push_str("\"/>\n");
        }
        Block::Rule => out.push_str("<hr/>\n"),
    }
}

fn write_xhtml_cell(tag: &str, inlines: &[Inline], align: Option<Align>, out: &mut String) {
    out.push('<');
    out.push_str(tag);
    match align {
        Some(Align::Left) => out.push_str(" align=\"left\""),
        Some(Align::Center) => out.push_str(" align=\"center\""),
        Some(Align::Right) => out.push_str(" align=\"right\""),
        Some(Align::None) | None => {}
    }
    out.push('>');
    write_xhtml_inlines(inlines, out);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn write_xhtml_inlines(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(t) => {
                let mut lines = t.split('\n');
                if let Some(first) = lines.next() {
                    super::escape_xml_to(out, first);
                    for line in lines {
                        out.push_str("<br/>");
                        super::escape_xml_to(out, line);
                    }
                }
            }
            Inline::Code(c) => {
                out.push_str("<code>");
                super::escape_xml_to(out, c);
                out.push_str("</code>");
            }
            Inline::Strong(c) => {
                out.push_str("<strong>");
                write_xhtml_inlines(c, out);
                out.push_str("</strong>");
            }
            Inline::Emph(c) => {
                out.push_str("<em>");
                write_xhtml_inlines(c, out);
                out.push_str("</em>");
            }
            Inline::Strikethrough(c) => {
                out.push_str("<del>");
                write_xhtml_inlines(c, out);
                out.push_str("</del>");
            }
            Inline::Link {
                dest,
                title,
                inlines,
            } => {
                out.push_str("<a href=\"");
                super::escape_xml_to(out, dest);
                out.push('"');
                if let Some(t) = title {
                    out.push_str(" title=\"");
                    super::escape_xml_to(out, t);
                    out.push('"');
                }
                out.push('>');
                write_xhtml_inlines(inlines, out);
                out.push_str("</a>");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epub_emits_strict_xhtml_and_book_identifier() {
        let doc = Document {
            meta: Metadata {
                title: Some("EPUB <Title>".to_string()),
                author: Some("Jane & Bob".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Hello\nWorld".to_string())],
                },
                Block::Rule,
                Block::Image {
                    src: "a.png".to_string(),
                    alt: "pic".to_string(),
                },
            ],
        };
        let bytes = EpubWriter.write(&doc, Format::Epub).expect("write epub");
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).expect("open epub");
        let mut xhtml = String::new();
        zip.by_name("OEBPS/content.xhtml")
            .unwrap()
            .read_to_string(&mut xhtml)
            .unwrap();
        assert!(xhtml.contains("xmlns=\"http://www.w3.org/1999/xhtml\""));
        assert!(xhtml.contains("<hr/>"));
        assert!(xhtml.contains("<br/>"));
        assert!(xhtml.contains("/>"));
        assert!(!xhtml.contains("<!DOCTYPE"));

        let mut opf = String::new();
        zip.by_name("OEBPS/content.opf")
            .unwrap()
            .read_to_string(&mut opf)
            .unwrap();
        assert!(opf.contains("<dc:identifier id=\"BookId\">"));

        let parsed = EpubReader.read(&bytes, Format::Epub).expect("read epub");
        assert_eq!(parsed.meta.title.as_deref(), Some("EPUB <Title>"));
        assert_eq!(parsed.meta.author.as_deref(), Some("Jane & Bob"));
    }
}
