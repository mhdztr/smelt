//! Native AsciiDoc converter (pure Rust, zero external dependencies).

use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native AsciiDoc reader.
pub struct AsciiDocReader;

/// The native AsciiDoc writer.
pub struct AsciiDocWriter;

impl Reader for AsciiDocReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let text = std::str::from_utf8(input).map_err(|e| ReadError::Parse {
            format: "asciidoc".to_string(),
            message: format!("invalid utf-8: {e}"),
        })?;

        let mut meta = Metadata::default();
        let mut blocks = Vec::new();
        let mut lines = text.lines().peekable();
        let mut para: Vec<String> = Vec::new();
        let mut pending_lang: Option<String> = None;

        let flush = |buf: &mut Vec<String>, out: &mut Vec<Block>| {
            if !buf.is_empty() {
                let s = buf.join(" ");
                buf.clear();
                let t = s.trim();
                if !t.is_empty() {
                    out.push(Block::Paragraph {
                        inlines: parse_inlines(t),
                    });
                }
            }
        };

        while let Some(raw) = lines.next() {
            let line = raw.trim_end();
            let trimmed = line.trim();
            if trimmed.is_empty() {
                flush(&mut para, &mut blocks);
                continue;
            }
            if let Some(rest) = trimmed
                .strip_prefix("[source,")
                .and_then(|r| r.strip_suffix(']'))
            {
                flush(&mut para, &mut blocks);
                pending_lang = Some(rest.trim().to_string());
                continue;
            }
            if trimmed == "----" {
                flush(&mut para, &mut blocks);
                let mut code = Vec::new();
                for l in lines.by_ref() {
                    if l.trim() == "----" {
                        break;
                    }
                    code.push(l);
                }
                blocks.push(Block::CodeBlock {
                    lang: pending_lang.take(),
                    text: code.join("\n"),
                });
                continue;
            }
            if trimmed == "'''" {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Rule);
                continue;
            }
            if trimmed == "|===" {
                flush(&mut para, &mut blocks);
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                for l in lines.by_ref() {
                    let nt = l.trim();
                    if nt == "|===" {
                        break;
                    }
                    if let Some(rest) = nt.strip_prefix('|') {
                        let cells: Vec<Vec<Inline>> = rest
                            .split('|')
                            .map(|c| parse_inlines(c.trim()))
                            .collect();
                        if !cells.is_empty() {
                            rows.push(cells);
                        }
                    }
                }
                if !rows.is_empty() {
                    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                    for r in &mut rows {
                        r.resize(cols, Vec::new());
                    }
                    let header = rows.remove(0);
                    blocks.push(Block::Table {
                        align: vec![Align::None; cols],
                        header,
                        rows,
                    });
                }
                continue;
            }
            let eqs = line.bytes().take_while(|&b| b == b'=').count();
            if (1..=6).contains(&eqs) && line.as_bytes().get(eqs) == Some(&b' ') {
                flush(&mut para, &mut blocks);
                let title = line[eqs + 1..].trim();
                if eqs == 1 && meta.title.is_none() {
                    meta.title = Some(title.to_string());
                }
                blocks.push(Block::Heading {
                    level: eqs as u8,
                    inlines: parse_inlines(title),
                });
                continue;
            }
            if let Some(item) = trimmed.strip_prefix("* ") {
                flush(&mut para, &mut blocks);
                let mut items = vec![vec![Block::Paragraph {
                    inlines: parse_inlines(item),
                }]];
                while let Some(&next) = lines.peek() {
                    if let Some(it) = next.trim().strip_prefix("* ") {
                        lines.next();
                        items.push(vec![Block::Paragraph {
                            inlines: parse_inlines(it),
                        }]);
                    } else {
                        break;
                    }
                }
                blocks.push(Block::List {
                    ordered: false,
                    start: 0,
                    items,
                });
                continue;
            }
            para.push(trimmed.to_string());
        }
        flush(&mut para, &mut blocks);

        Ok(Document { meta, blocks })
    }
}

impl Writer for AsciiDocWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut out = String::new();
        for b in &doc.blocks {
            match b {
                Block::Heading { level, inlines } => {
                    out.push_str(&format!(
                        "{} {}\n\n",
                        "=".repeat(*level as usize),
                        render_inlines(inlines)
                    ));
                }
                Block::Paragraph { inlines } => {
                    out.push_str(&format!("{}\n\n", render_inlines(inlines)));
                }
                Block::CodeBlock { lang, text } => {
                    if let Some(l) = lang {
                        out.push_str(&format!("[source,{l}]\n"));
                    }
                    out.push_str(&format!("----\n{text}\n----\n\n"));
                }
                Block::List { ordered, items, .. } => {
                    let marker = if *ordered { ". " } else { "* " };
                    for item in items {
                        let text = item
                            .iter()
                            .filter_map(|ib| match ib {
                                Block::Paragraph { inlines } => Some(render_inlines(inlines)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        out.push_str(&format!("{marker}{text}\n"));
                    }
                    out.push('\n');
                }
                Block::Table { header, rows, .. } => {
                    out.push_str("|===\n");
                    if !header.is_empty() {
                        out.push_str(&format!(
                            "| {}\n",
                            header
                                .iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ));
                    }
                    for r in rows {
                        out.push_str(&format!(
                            "| {}\n",
                            r.iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ));
                    }
                    out.push_str("|===\n\n");
                }
                Block::Rule => out.push_str("'''\n\n"),
                Block::Blockquote { blocks } => {
                    out.push_str("____\n");
                    for inner in blocks {
                        if let Block::Paragraph { inlines } = inner {
                            out.push_str(&format!("{}\n", render_inlines(inlines)));
                        }
                    }
                    out.push_str("____\n\n");
                }
                Block::Image { src, alt } => out.push_str(&format!("image::{src}[{alt}]\n\n")),
            }
        }
        Ok(out.into_bytes())
    }
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => s.push_str(t),
            Inline::Code(t) => s.push_str(&format!("`{t}`")),
            Inline::Strong(c) => s.push_str(&format!("*{}*", render_inlines(c))),
            Inline::Emph(c) | Inline::Strikethrough(c) => {
                s.push_str(&format!("_{}_", render_inlines(c)))
            }
            Inline::Link { dest, inlines, .. } => {
                s.push_str(&format!("{dest}[{}]", render_inlines(inlines)));
            }
        }
    }
    s
}

fn parse_inlines(input: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut rest = input;
    while !rest.is_empty() {
        if let Some((delim, kind)) = [('*', 0u8), ('_', 1u8), ('`', 2u8)]
            .into_iter()
            .find(|(d, _)| rest.starts_with(*d))
            && let Some(end) = rest[1..].find(delim)
            && end > 0
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            let inner = &rest[1..1 + end];
            let node = match kind {
                0 => Inline::Strong(vec![Inline::Text(inner.to_string())]),
                1 => Inline::Emph(vec![Inline::Text(inner.to_string())]),
                _ => Inline::Code(inner.to_string()),
            };
            out.push(node);
            rest = &rest[2 + end..];
            continue;
        }
        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    if !buf.is_empty() {
        out.push(Inline::Text(buf));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asciidoc_roundtrip_preserves_document() {
        let doc = Document {
            meta: Metadata {
                title: Some("Guide".to_string()),
                author: None,
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Guide".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Strong(vec![Inline::Text("fast".to_string())])],
                },
                Block::CodeBlock {
                    lang: Some("sh".to_string()),
                    text: "smelt --version".to_string(),
                },
            ],
        };
        let bytes = AsciiDocWriter
            .write(&doc, Format::AsciiDoc)
            .expect("write adoc");
        let parsed = AsciiDocReader
            .read(&bytes, Format::AsciiDoc)
            .expect("read adoc");
        assert_eq!(parsed, doc);
    }
}
