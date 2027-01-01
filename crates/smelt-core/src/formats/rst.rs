//! Native reStructuredText (RST) converter (pure Rust, zero external deps).

use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native RST reader.
pub struct RstReader;

/// The native RST writer.
pub struct RstWriter;

impl Reader for RstReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let text = std::str::from_utf8(input).map_err(|e| ReadError::Parse {
            format: "rst".to_string(),
            message: format!("invalid utf-8: {e}"),
        })?;

        let raw_lines: Vec<&str> = text.lines().collect();
        let mut i = 0usize;
        let mut blocks = Vec::new();
        let mut para: Vec<String> = Vec::new();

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

        while i < raw_lines.len() {
            let line = raw_lines[i].trim_end();
            let trimmed = line.trim();
            if trimmed.is_empty() {
                flush(&mut para, &mut blocks);
                i += 1;
                continue;
            }
            if trimmed.len() >= 4 && trimmed.chars().all(|c| c == '-') && para.is_empty() {
                blocks.push(Block::Rule);
                i += 1;
                continue;
            }
            // Underlined heading: text followed by `====`, `----`, `~~~~`, `^^^^`
            if i + 1 < raw_lines.len() {
                let next = raw_lines[i + 1].trim();
                if next.len() >= 3
                    && let Some(first) = next.chars().next()
                    && matches!(first, '=' | '-' | '~' | '^')
                    && next.chars().all(|c| c == first)
                {
                    flush(&mut para, &mut blocks);
                    let level = match first {
                        '=' => 1,
                        '-' => 2,
                        '~' => 3,
                        _ => 4,
                    };
                    blocks.push(Block::Heading {
                        level,
                        inlines: parse_inlines(trimmed),
                    });
                    i += 2;
                    continue;
                }
            }
            if let Some(rest) = trimmed.strip_prefix(".. code-block::") {
                flush(&mut para, &mut blocks);
                let lang = {
                    let l = rest.trim();
                    if l.is_empty() {
                        None
                    } else {
                        Some(l.to_string())
                    }
                };
                i += 1;
                if i < raw_lines.len() && raw_lines[i].trim().is_empty() {
                    i += 1;
                }
                let mut code = Vec::new();
                while i < raw_lines.len() {
                    let cl = raw_lines[i];
                    if cl.starts_with("   ") || cl.starts_with('\t') || cl.trim().is_empty() {
                        code.push(
                            cl.strip_prefix("   ")
                                .unwrap_or(cl.trim_start_matches('\t')),
                        );
                        i += 1;
                    } else {
                        break;
                    }
                }
                while code.last().is_some_and(|l| l.is_empty()) {
                    code.pop();
                }
                blocks.push(Block::CodeBlock {
                    lang,
                    text: code.join("\n"),
                });
                continue;
            }
            if let Some(item) = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
            {
                flush(&mut para, &mut blocks);
                let mut items = vec![vec![Block::Paragraph {
                    inlines: parse_inlines(item),
                }]];
                i += 1;
                while i < raw_lines.len() {
                    let nt = raw_lines[i].trim();
                    if let Some(it) = nt.strip_prefix("- ").or_else(|| nt.strip_prefix("* ")) {
                        items.push(vec![Block::Paragraph {
                            inlines: parse_inlines(it),
                        }]);
                        i += 1;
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
            i += 1;
        }
        flush(&mut para, &mut blocks);

        Ok(Document {
            meta: Metadata::default(),
            blocks,
        })
    }
}

impl Writer for RstWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut out = String::new();
        for b in &doc.blocks {
            match b {
                Block::Heading { level, inlines } => {
                    let text = render_inlines(inlines);
                    let ch = match level {
                        1 => '=',
                        2 => '-',
                        3 => '~',
                        _ => '^',
                    };
                    let bar = ch.to_string().repeat(text.chars().count().max(3));
                    out.push_str(&format!("{text}\n{bar}\n\n"));
                }
                Block::Paragraph { inlines } => {
                    out.push_str(&format!("{}\n\n", render_inlines(inlines)));
                }
                Block::CodeBlock { lang, text } => {
                    let l = lang.as_deref().unwrap_or("text");
                    out.push_str(&format!(".. code-block:: {l}\n\n"));
                    for line in text.lines() {
                        out.push_str(&format!("   {line}\n"));
                    }
                    out.push('\n');
                }
                Block::List { ordered, items, .. } => {
                    for (idx, item) in items.iter().enumerate() {
                        let m = if *ordered {
                            format!("{}. ", idx + 1)
                        } else {
                            "- ".to_string()
                        };
                        let text = item
                            .iter()
                            .filter_map(|ib| match ib {
                                Block::Paragraph { inlines } => Some(render_inlines(inlines)),
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join(" ");
                        out.push_str(&format!("{m}{text}\n"));
                    }
                    out.push('\n');
                }
                Block::Rule => out.push_str("----\n\n"),
                Block::Table { header, rows, .. } => {
                    if !header.is_empty() {
                        out.push_str(
                            &header
                                .iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        out.push('\n');
                    }
                    for r in rows {
                        out.push_str(
                            &r.iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        out.push('\n');
                    }
                    out.push('\n');
                }
                Block::Blockquote { blocks } => {
                    for inner in blocks {
                        if let Block::Paragraph { inlines } = inner {
                            out.push_str(&format!("   {}\n\n", render_inlines(inlines)));
                        }
                    }
                }
                Block::Image { src, .. } => out.push_str(&format!(".. image:: {src}\n\n")),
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
            Inline::Code(t) => s.push_str(&format!("``{t}``")),
            Inline::Strong(c) => s.push_str(&format!("**{}**", render_inlines(c))),
            Inline::Emph(c) | Inline::Strikethrough(c) => {
                s.push_str(&format!("*{}*", render_inlines(c)))
            }
            Inline::Link { dest, inlines, .. } => {
                s.push_str(&format!("`{} <{dest}>`_", render_inlines(inlines)));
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
        if let Some(after) = rest.strip_prefix("``")
            && let Some(end) = after.find("``")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Code(after[..end].to_string()));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Strong(vec![Inline::Text(after[..end].to_string())]));
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find("`_")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            let inner = &after[..end];
            if let Some((label, dest_part)) = inner.rsplit_once('<') {
                out.push(Inline::Link {
                    dest: dest_part.trim_end_matches('>').to_string(),
                    title: None,
                    inlines: vec![Inline::Text(label.trim().to_string())],
                });
            } else {
                out.push(Inline::Text(inner.to_string()));
            }
            rest = &after[end + 2..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && let Some(end) = after.find('*')
            && end > 0
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Emph(vec![Inline::Text(after[..end].to_string())]));
            rest = &after[end + 1..];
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
    fn rst_roundtrip_preserves_headings_and_code() {
        let doc = Document {
            meta: Metadata::default(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Title".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![Inline::Strong(vec![Inline::Text("bold".to_string())])],
                },
                Block::CodeBlock {
                    lang: Some("rust".to_string()),
                    text: "fn main() {}".to_string(),
                },
            ],
        };
        let bytes = RstWriter.write(&doc, Format::Rst).expect("write rst");
        let parsed = RstReader.read(&bytes, Format::Rst).expect("read rst");
        assert_eq!(parsed, doc);
    }
}
