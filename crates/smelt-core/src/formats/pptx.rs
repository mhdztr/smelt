//! Native PPTX converter: reads and writes PresentationML via OpenXML ZIP container.
//! Zero external runtime required (LibreOffice not needed).

use std::io::{Cursor, Read, Write};

use smelt_detect::Format;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native PPTX reader.
pub struct PptxReader;

/// The native PPTX writer.
pub struct PptxWriter;

impl Reader for PptxReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let mut archive = ZipArchive::new(Cursor::new(input)).map_err(|e| ReadError::Parse {
            format: "pptx".to_string(),
            message: format!("invalid pptx archive: {e}"),
        })?;

        let mut meta = Metadata::default();
        if let Ok(mut core) = archive.by_name("docProps/core.xml") {
            let mut xml = String::new();
            if core.read_to_string(&mut xml).is_ok() {
                if let Some(t) = extract_tag(&xml, "dc:title")
                    && !t.trim().is_empty()
                {
                    meta.title = Some(unescape_xml(t.trim()));
                }
                if let Some(a) = extract_tag(&xml, "dc:creator")
                    && !a.trim().is_empty()
                {
                    meta.author = Some(unescape_xml(a.trim()));
                }
            }
        }

        let mut slide_paths: Vec<(u32, String)> = Vec::new();
        for i in 0..archive.len() {
            if let Ok(entry) = archive.by_index(i) {
                let name = entry.name().to_string();
                if let Some(rest) = name.strip_prefix("ppt/slides/slide")
                    && let Some(num_s) = rest.strip_suffix(".xml")
                    && let Ok(num) = num_s.parse::<u32>()
                {
                    slide_paths.push((num, name));
                }
            }
        }
        slide_paths.sort_by_key(|(n, _)| *n);
        if slide_paths.is_empty() {
            return Err(ReadError::Parse {
                format: "pptx".to_string(),
                message: "no slides found in pptx archive".to_string(),
            });
        }

        let mut blocks = Vec::new();
        for (idx, (_, path)) in slide_paths.iter().enumerate() {
            let Ok(mut f) = archive.by_name(path) else {
                continue;
            };
            let mut xml = String::new();
            if f.read_to_string(&mut xml).is_err() {
                continue;
            }
            if idx > 0 && !blocks.is_empty() {
                blocks.push(Block::Rule);
            }
            blocks.extend(parse_slide_blocks(&xml));
        }

        if blocks.is_empty() {
            return Err(ReadError::Parse {
                format: "pptx".to_string(),
                message: "pptx contains no readable slide text".to_string(),
            });
        }

        Ok(Document { meta, blocks })
    }
}

impl Writer for PptxWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let slides = split_doc_into_slides(&doc.blocks);
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .unix_permissions(0o644);

            write_entry(
                &mut zip,
                "[Content_Types].xml",
                opts,
                &content_types_xml(slides.len()),
            )?;
            write_entry(&mut zip, "_rels/.rels", opts, ROOT_RELS_XML)?;
            write_entry(&mut zip, "docProps/core.xml", opts, &core_xml(&doc.meta))?;
            write_entry(&mut zip, "ppt/theme/theme1.xml", opts, THEME_XML)?;
            write_entry(
                &mut zip,
                "ppt/slideMasters/slideMaster1.xml",
                opts,
                SLIDE_MASTER_XML,
            )?;
            write_entry(
                &mut zip,
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                opts,
                SLIDE_MASTER_RELS_XML,
            )?;
            write_entry(
                &mut zip,
                "ppt/slideLayouts/slideLayout1.xml",
                opts,
                SLIDE_LAYOUT_XML,
            )?;
            write_entry(
                &mut zip,
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                opts,
                SLIDE_LAYOUT_RELS_XML,
            )?;
            write_entry(
                &mut zip,
                "ppt/presentation.xml",
                opts,
                &presentation_xml(slides.len()),
            )?;
            write_entry(
                &mut zip,
                "ppt/_rels/presentation.xml.rels",
                opts,
                &presentation_rels_xml(slides.len()),
            )?;
            for (idx, slide_blocks) in slides.iter().enumerate() {
                let n = idx + 1;
                let path = format!("ppt/slides/slide{n}.xml");
                write_entry(&mut zip, &path, opts, &slide_xml(slide_blocks))?;
                let rels_path = format!("ppt/slides/_rels/slide{n}.xml.rels");
                write_entry(&mut zip, &rels_path, opts, SLIDE_RELS_XML)?;
            }
            zip.finish().map_err(|e| WriteError::Serialize {
                format: "pptx".to_string(),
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
            format: "pptx".to_string(),
            message: format!("zip error: {e}"),
        })?;
    zip.write_all(body.as_bytes())
        .map_err(|e| WriteError::Serialize {
            format: "pptx".to_string(),
            message: format!("zip write error: {e}"),
        })
}

fn parse_slide_blocks(xml: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut saw_heading = false;

    // Extract text shapes while preserving tag boundaries (<p:sp> or <p:sp ...>).
    let mut rest = xml;
    while let Some(pos) = find_open_tag(rest, "p:sp") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        if after[..gt].trim_end().ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</p:sp>") else {
            break;
        };
        let sp = &body[..end];
        let paras = extract_a_paragraphs(sp);
        if !paras.is_empty() {
            let mut iter = paras.into_iter();
            if !saw_heading && let Some(first) = iter.next() {
                blocks.push(Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text(first)],
                });
                saw_heading = true;
            }
            for p in iter {
                blocks.push(Block::Paragraph {
                    inlines: vec![Inline::Text(p)],
                });
            }
        }
        rest = &body[end + 7..];
    }

    // Parse any <a:tbl> elements on the slide.
    let mut trest = xml;
    while let Some(pos) = trest.find("<a:tbl") {
        let after = &trest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</a:tbl>") else {
            break;
        };
        if let Some(table) = parse_a_table(&body[..end]) {
            blocks.push(table);
        }
        trest = &body[end + 8..];
    }

    blocks
}

fn extract_a_paragraphs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<a:p") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let next = after.as_bytes().get(4).copied();
        if !matches!(next, Some(b'>' | b' ' | b'/')) {
            rest = &after[4..];
            continue;
        }
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</a:p>") else {
            break;
        };
        let text = extract_all_a_t(&body[..end]);
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
        rest = &body[end + 6..];
    }
    out
}

fn extract_all_a_t(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<a:t") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let next = after.as_bytes().get(4).copied();
        if !matches!(next, Some(b'>' | b' ' | b'/')) {
            rest = &after[4..];
            continue;
        }
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</a:t>") else {
            break;
        };
        out.push_str(&unescape_xml(&body[..end]));
        rest = &body[end + 6..];
    }
    out
}

fn parse_a_table(xml: &str) -> Option<Block> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<a:tr") {
        let after = &rest[pos..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</a:tr>") else {
            break;
        };
        let mut cells = Vec::new();
        let mut crest = &body[..end];
        while let Some(cpos) = crest.find("<a:tc") {
            let cafter = &crest[cpos..];
            let Some(cgt) = cafter.find('>') else {
                break;
            };
            let cbody = &cafter[cgt + 1..];
            let Some(cend) = cbody.find("</a:tc>") else {
                break;
            };
            let text = extract_a_paragraphs(&cbody[..cend]).join(" ");
            cells.push(text);
            crest = &cbody[cend + 7..];
        }
        if !cells.is_empty() {
            rows.push(cells);
        }
        rest = &body[end + 7..];
    }
    if rows.is_empty() {
        return None;
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return None;
    }
    let mut norm: Vec<Vec<Vec<Inline>>> = rows
        .into_iter()
        .map(|mut r| {
            r.resize(cols, String::new());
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
    let header = norm.remove(0);
    Some(Block::Table {
        align: vec![Align::None; cols],
        header,
        rows: norm,
    })
}

fn split_doc_into_slides(blocks: &[Block]) -> Vec<Vec<&Block>> {
    let mut slides: Vec<Vec<&Block>> = Vec::new();
    let mut current: Vec<&Block> = Vec::new();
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
        Block::Image { alt, .. } if !alt.is_empty() => vec![format!("[Image: {alt}]")],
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

fn extract_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    Some(xml[start..start + end].to_string())
}

fn find_open_tag(xml: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut offset = 0;
    while let Some(pos) = xml[offset..].find(&needle) {
        let abs = offset + pos;
        let next = xml.as_bytes().get(abs + needle.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'/' | b'\t' | b'\r' | b'\n')) {
            return Some(abs);
        }
        offset = abs + needle.len();
    }
    None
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

fn content_types_xml(count: usize) -> String {
    let mut overrides = String::new();
    for i in 1..=count {
        overrides.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
<Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
<Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
{overrides}</Types>"
    )
}

const ROOT_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
</Relationships>";

const SLIDE_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
</Relationships>";

const SLIDE_MASTER_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>\
</Relationships>";

const SLIDE_LAYOUT_RELS_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/>\
</Relationships>";

const SLIDE_MASTER_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:sldMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
<p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>\
<p:spTree>\
<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
</p:spTree></p:cSld>\
<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
</p:sldMaster>";

const SLIDE_LAYOUT_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:sldLayout xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" type=\"blank\" preserve=\"1\">\
<p:cSld name=\"Blank\"><p:spTree>\
<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
</p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\
</p:sldLayout>";

const THEME_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"SmeltTheme\">\
<a:themeElements>\
<a:clrScheme name=\"Smelt\">\
<a:dk1><a:srgbClr val=\"1A1918\"/></a:dk1>\
<a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1>\
<a:dk2><a:srgbClr val=\"333230\"/></a:dk2>\
<a:lt2><a:srgbClr val=\"F4F3EF\"/></a:lt2>\
<a:accent1><a:srgbClr val=\"C85A32\"/></a:accent1>\
<a:accent2><a:srgbClr val=\"527A6E\"/></a:accent2>\
<a:accent3><a:srgbClr val=\"8A6B4F\"/></a:accent3>\
<a:accent4><a:srgbClr val=\"4A6572\"/></a:accent4>\
<a:accent5><a:srgbClr val=\"7A5C61\"/></a:accent5>\
<a:accent6><a:srgbClr val=\"6B7B5E\"/></a:accent6>\
<a:hlink><a:srgbClr val=\"C85A32\"/></a:hlink>\
<a:folHlink><a:srgbClr val=\"7A5C61\"/></a:folHlink>\
</a:clrScheme>\
<a:fontScheme name=\"SmeltFonts\">\
<a:majorFont><a:latin typeface=\"Calibri\"/></a:majorFont>\
<a:minorFont><a:latin typeface=\"Calibri\"/></a:minorFont>\
</a:fontScheme>\
<a:fmtScheme name=\"SmeltFmt\">\
<a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst>\
<a:lnStyleLst><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"25400\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln><a:ln w=\"38100\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln></a:lnStyleLst>\
<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>\
<a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst>\
</a:fmtScheme>\
</a:themeElements>\
<a:objectDefaults/>\
<a:extraClrSchemeLst/>\
</a:theme>";

fn core_xml(meta: &Metadata) -> String {
    let title = meta.title.as_deref().unwrap_or("");
    let author = meta.author.as_deref().unwrap_or("");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\
<dc:title>{}</dc:title><dc:creator>{}</dc:creator></cp:coreProperties>",
        escape_xml(title),
        escape_xml(author)
    )
}

fn presentation_xml(count: usize) -> String {
    let mut ids = String::new();
    for i in 1..=count {
        ids.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            255 + i,
            i + 2
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
<p:sldIdLst>{ids}</p:sldIdLst>\
<p:sldSz cx=\"9144000\" cy=\"6858000\" type=\"screen4x3\"/>\
<p:notesSz cx=\"6858000\" cy=\"9144000\"/>\
</p:presentation>"
    )
}

fn presentation_rels_xml(count: usize) -> String {
    let mut items = String::from(
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>",
    );
    for i in 1..=count {
        items.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{i}.xml\"/>",
            i + 2
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{items}</Relationships>"
    )
}

fn slide_xml(blocks: &[&Block]) -> String {
    let mut paras = String::new();
    for b in blocks {
        let (sz, bold) = match b {
            Block::Heading { level: 1, .. } => (2800, true),
            Block::Heading { .. } => (2200, true),
            Block::CodeBlock { .. } | Block::Table { .. } => (1400, false),
            _ => (1800, false),
        };
        let b_attr = if bold { " b=\"1\"" } else { "" };
        for line in block_to_lines(b) {
            paras.push_str(&format!(
                "<a:p><a:r><a:rPr lang=\"en-US\" sz=\"{sz}\"{b_attr}/><a:t>{}</a:t></a:r></a:p>",
                escape_xml(&line)
            ));
        }
    }
    if paras.is_empty() {
        paras.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
<p:cSld><p:spTree>\
<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
<p:sp>\
<p:nvSpPr><p:cNvPr id=\"2\" name=\"Content\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
<p:spPr><a:xfrm><a:off x=\"457200\" y=\"457200\"/><a:ext cx=\"8229600\" cy=\"5943600\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>\
<p:txBody><a:bodyPr wrap=\"square\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\"/><a:lstStyle/>{paras}</p:txBody>\
</p:sp>\
</p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>\
</p:sld>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pptx_multislide_roundtrip() {
        let doc = Document {
            meta: Metadata {
                title: Some("Deck".to_string()),
                author: Some("smelt".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text("Slide One".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("First body".to_string())],
                },
                Block::Rule,
                Block::Heading {
                    level: 2,
                    inlines: vec![Inline::Text("Slide Two".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("Second body".to_string())],
                },
            ],
        };
        let bytes = PptxWriter.write(&doc, Format::Pptx).expect("write pptx");
        let parsed = PptxReader.read(&bytes, Format::Pptx).expect("read pptx");
        assert_eq!(parsed, doc);
    }
}
