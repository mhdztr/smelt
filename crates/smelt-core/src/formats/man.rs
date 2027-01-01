//! Native man/troff converter (pure Rust, zero external groff dependency).

use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native man/troff reader.
pub struct ManReader;

/// The native man/troff writer.
pub struct ManWriter;

impl Reader for ManReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let text = std::str::from_utf8(input).map_err(|e| ReadError::Parse {
            format: "man".to_string(),
            message: format!("invalid utf-8: {e}"),
        })?;

        let mut meta = Metadata::default();
        let mut blocks = Vec::new();
        let mut para: Vec<String> = Vec::new();
        let mut in_pre = false;
        let mut pre_lines: Vec<String> = Vec::new();

        let flush = |buf: &mut Vec<String>, out: &mut Vec<Block>| {
            if !buf.is_empty() {
                let s = buf.join(" ");
                buf.clear();
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.push(Block::Paragraph {
                        inlines: parse_roff_inlines(trimmed),
                    });
                }
            }
        };

        for raw in text.lines() {
            let line = raw.trim_end();
            if in_pre {
                if line == ".fi" {
                    blocks.push(Block::CodeBlock {
                        lang: None,
                        text: pre_lines.join("\n"),
                    });
                    pre_lines.clear();
                    in_pre = false;
                } else {
                    pre_lines.push(line.to_string());
                }
                continue;
            }

            if line.starts_with(".\\\"") || line.is_empty() {
                flush(&mut para, &mut blocks);
                continue;
            }
            if let Some(rest) = line.strip_prefix(".TH ") {
                let title = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches('"');
                if !title.is_empty() {
                    meta.title = Some(title.to_string());
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix(".SH ") {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: 1,
                    inlines: parse_roff_inlines(rest.trim_matches('"')),
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix(".SS ") {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: 2,
                    inlines: parse_roff_inlines(rest.trim_matches('"')),
                });
                continue;
            }
            if line == ".PP" || line == ".P" || line == ".LP" {
                flush(&mut para, &mut blocks);
                continue;
            }
            if line == ".nf" {
                flush(&mut para, &mut blocks);
                in_pre = true;
                continue;
            }
            if let Some(rest) = line.strip_prefix(".B ") {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Paragraph {
                    inlines: vec![Inline::Strong(vec![Inline::Text(
                        rest.trim_matches('"').to_string(),
                    )])],
                });
                continue;
            }
            if let Some(rest) = line.strip_prefix(".I ") {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Paragraph {
                    inlines: vec![Inline::Emph(vec![Inline::Text(
                        rest.trim_matches('"').to_string(),
                    )])],
                });
                continue;
            }
            if line.starts_with('.') {
                continue;
            }
            para.push(line.to_string());
        }
        flush(&mut para, &mut blocks);
        if in_pre && !pre_lines.is_empty() {
            blocks.push(Block::CodeBlock {
                lang: None,
                text: pre_lines.join("\n"),
            });
        }

        Ok(Document { meta, blocks })
    }
}

impl Writer for ManWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let title = doc
            .meta
            .title
            .as_deref()
            .unwrap_or("DOCUMENT")
            .to_uppercase();
        let mut out = format!(".TH \"{title}\" 1\n");
        for b in &doc.blocks {
            match b {
                Block::Heading { level: 1, inlines } => {
                    out.push_str(&format!(".SH \"{}\"\n", render_roff_inlines(inlines)));
                }
                Block::Heading { inlines, .. } => {
                    out.push_str(&format!(".SS \"{}\"\n", render_roff_inlines(inlines)));
                }
                Block::Paragraph { inlines } => {
                    out.push_str(".PP\n");
                    out.push_str(&format!("{}\n", render_roff_inlines(inlines)));
                }
                Block::CodeBlock { text, .. } => {
                    out.push_str(".nf\n");
                    out.push_str(text);
                    if !text.ends_with('\n') {
                        out.push('\n');
                    }
                    out.push_str(".fi\n");
                }
                Block::List { items, .. } => {
                    for item in items {
                        let line = item
                            .iter()
                            .filter_map(|ib| match ib {
                                Block::Paragraph { inlines } => Some(render_roff_inlines(inlines)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        out.push_str(&format!(".IP \\(bu 2\n{line}\n"));
                    }
                }
                Block::Rule => out.push_str(".PP\n---\n"),
                Block::Table { header, rows, .. } => {
                    out.push_str(".nf\n");
                    if !header.is_empty() {
                        out.push_str(
                            &header
                                .iter()
                                .map(|c| render_roff_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        out.push('\n');
                    }
                    for r in rows {
                        out.push_str(
                            &r.iter()
                                .map(|c| render_roff_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        out.push('\n');
                    }
                    out.push_str(".fi\n");
                }
                Block::Blockquote { blocks } => {
                    for inner in blocks {
                        if let Block::Paragraph { inlines } = inner {
                            out.push_str(&format!(
                                ".IP \"\" 4\n{}\n",
                                render_roff_inlines(inlines)
                            ));
                        }
                    }
                }
                Block::Image { alt, .. } if !alt.is_empty() => {
                    out.push_str(&format!(".PP\n[Image: {alt}]\n"));
                }
                _ => {}
            }
        }
        Ok(out.into_bytes())
    }
}

fn render_roff_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Strong(c) => s.push_str(&format!("\\fB{}\\fR", render_roff_inlines(c))),
            Inline::Emph(c) | Inline::Strikethrough(c) => {
                s.push_str(&format!("\\fI{}\\fR", render_roff_inlines(c)))
            }
            Inline::Link { inlines, dest, .. } => {
                s.push_str(&format!("{} ({dest})", render_roff_inlines(inlines)));
            }
        }
    }
    s
}

fn parse_roff_inlines(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("\\fB")
            && let Some(end) = after.find("\\fR")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Strong(vec![Inline::Text(after[..end].to_string())]));
            rest = &after[end + 3..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\fI")
            && let Some(end) = after.find("\\fR")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Emph(vec![Inline::Text(after[..end].to_string())]));
            rest = &after[end + 3..];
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
    fn man_roundtrip_preserves_headings_and_code() {
        let doc = Document {
            meta: Metadata {
                title: Some("SMELT".to_string()),
                author: None,
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("NAME".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Text("Convert documents.".to_string())],
                },
                Block::CodeBlock {
                    lang: None,
                    text: "smelt convert a.md -t html".to_string(),
                },
            ],
        };
        let bytes = ManWriter.write(&doc, Format::Man).expect("write man");
        let parsed = ManReader.read(&bytes, Format::Man).expect("read man");
        assert_eq!(parsed, doc);
    }
}
