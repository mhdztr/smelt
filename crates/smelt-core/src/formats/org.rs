//! Native Org-mode converter (pure Rust, zero external dependencies).

use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native Org-mode reader.
pub struct OrgReader;

/// The native Org-mode writer.
pub struct OrgWriter;

impl Reader for OrgReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let text = std::str::from_utf8(input).map_err(|e| ReadError::Parse {
            format: "org".to_string(),
            message: format!("invalid utf-8: {e}"),
        })?;

        let mut meta = Metadata::default();
        let mut blocks = Vec::new();
        let mut lines = text.lines().peekable();
        let mut para: Vec<String> = Vec::new();

        let flush = |buf: &mut Vec<String>, out: &mut Vec<Block>| {
            if !buf.is_empty() {
                let joined = buf.join(" ");
                buf.clear();
                let t = joined.trim();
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
            let upper = trimmed.to_ascii_uppercase();
            if let Some(rest) = upper.strip_prefix("#+TITLE:") {
                let val = trimmed[trimmed.len() - rest.len()..].trim();
                meta.title = Some(val.to_string());
                continue;
            }
            if let Some(rest) = upper.strip_prefix("#+AUTHOR:") {
                let val = trimmed[trimmed.len() - rest.len()..].trim();
                meta.author = Some(val.to_string());
                continue;
            }
            if upper.starts_with("#+BEGIN_SRC") {
                flush(&mut para, &mut blocks);
                let lang = trimmed.split_whitespace().nth(1).map(str::to_string);
                let mut code = Vec::new();
                for l in lines.by_ref() {
                    if l.trim().to_ascii_uppercase().starts_with("#+END_SRC") {
                        break;
                    }
                    code.push(l);
                }
                blocks.push(Block::CodeBlock {
                    lang,
                    text: code.join("\n"),
                });
                continue;
            }
            if upper.starts_with("#+BEGIN_QUOTE") {
                flush(&mut para, &mut blocks);
                let mut q = Vec::new();
                for l in lines.by_ref() {
                    if l.trim().to_ascii_uppercase().starts_with("#+END_QUOTE") {
                        break;
                    }
                    if !l.trim().is_empty() {
                        q.push(l.trim());
                    }
                }
                blocks.push(Block::Blockquote {
                    blocks: vec![Block::Paragraph {
                        inlines: parse_inlines(&q.join(" ")),
                    }],
                });
                continue;
            }
            if trimmed == "-----" || trimmed.chars().all(|c| c == '-') && trimmed.len() >= 5 {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Rule);
                continue;
            }
            // Headings: `* ` .. `****** `
            let stars = line.bytes().take_while(|&b| b == b'*').count();
            if (1..=6).contains(&stars) && line.as_bytes().get(stars) == Some(&b' ') {
                flush(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: stars as u8,
                    inlines: parse_inlines(line[stars + 1..].trim()),
                });
                continue;
            }
            // Tables: `| a | b |`
            if trimmed.starts_with('|') && trimmed.ends_with('|') {
                flush(&mut para, &mut blocks);
                let mut rows = vec![parse_table_row(trimmed)];
                while let Some(&next) = lines.peek() {
                    let nt = next.trim();
                    if !(nt.starts_with('|') && nt.ends_with('|')) {
                        break;
                    }
                    lines.next();
                    if !is_table_sep(nt) {
                        rows.push(parse_table_row(nt));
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
            // Unordered list `- `
            if let Some(item) = trimmed.strip_prefix("- ") {
                flush(&mut para, &mut blocks);
                let mut items = vec![vec![Block::Paragraph {
                    inlines: parse_inlines(item),
                }]];
                while let Some(&next) = lines.peek() {
                    if let Some(it) = next.trim().strip_prefix("- ") {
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

impl Writer for OrgWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut out = String::new();
        if let Some(ref title) = doc.meta.title {
            out.push_str(&format!("#+TITLE: {title}\n"));
        }
        if let Some(ref author) = doc.meta.author {
            out.push_str(&format!("#+AUTHOR: {author}\n"));
        }
        if doc.meta.title.is_some() || doc.meta.author.is_some() {
            out.push('\n');
        }
        for b in &doc.blocks {
            match b {
                Block::Heading { level, inlines } => {
                    out.push_str(&format!(
                        "{} {}\n\n",
                        "*".repeat(*level as usize),
                        render_inlines(inlines)
                    ));
                }
                Block::Paragraph { inlines } => {
                    out.push_str(&format!("{}\n\n", render_inlines(inlines)));
                }
                Block::CodeBlock { lang, text } => {
                    let l = lang.as_deref().unwrap_or("");
                    out.push_str(&format!("#+BEGIN_SRC {l}\n{text}\n#+END_SRC\n\n"));
                }
                Block::Blockquote { blocks } => {
                    out.push_str("#+BEGIN_QUOTE\n");
                    for inner in blocks {
                        if let Block::Paragraph { inlines } = inner {
                            out.push_str(&format!("{}\n", render_inlines(inlines)));
                        }
                    }
                    out.push_str("#+END_QUOTE\n\n");
                }
                Block::List { ordered, items, .. } => {
                    for (idx, item) in items.iter().enumerate() {
                        let marker = if *ordered {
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
                        out.push_str(&format!("{marker}{text}\n"));
                    }
                    out.push('\n');
                }
                Block::Table { header, rows, .. } => {
                    if !header.is_empty() {
                        out.push_str(&format!(
                            "| {} |\n",
                            header
                                .iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ));
                        out.push_str(&format!(
                            "|{}|\n",
                            header
                                .iter()
                                .map(|_| "---")
                                .collect::<Vec<_>>()
                                .join("+")
                        ));
                    }
                    for r in rows {
                        out.push_str(&format!(
                            "| {} |\n",
                            r.iter()
                                .map(|c| render_inlines(c))
                                .collect::<Vec<_>>()
                                .join(" | ")
                        ));
                    }
                    out.push('\n');
                }
                Block::Rule => out.push_str("-----\n\n"),
                Block::Image { src, .. } => out.push_str(&format!("[[{src}]]\n\n")),
            }
        }
        Ok(out.into_bytes())
    }
}

fn is_table_sep(line: &str) -> bool {
    line.chars()
        .all(|c| matches!(c, '|' | '-' | '+' | ' ' | '\t'))
}

fn parse_table_row(line: &str) -> Vec<Vec<Inline>> {
    line.trim_matches('|')
        .split('|')
        .map(|c| parse_inlines(c.trim()))
        .collect()
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => s.push_str(t),
            Inline::Code(t) => s.push_str(&format!("~{t}~")),
            Inline::Strong(c) => s.push_str(&format!("*{}*", render_inlines(c))),
            Inline::Emph(c) => s.push_str(&format!("/{}/", render_inlines(c))),
            Inline::Strikethrough(c) => s.push_str(&format!("+{}+", render_inlines(c))),
            Inline::Link { dest, inlines, .. } => {
                s.push_str(&format!("[[{dest}][{}]]", render_inlines(inlines)));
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
        if let Some(after) = rest.strip_prefix("[[")
            && let Some(end) = after.find("]]")
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            let inner = &after[..end];
            if let Some((dest, label)) = inner.split_once("][") {
                out.push(Inline::Link {
                    dest: dest.to_string(),
                    title: None,
                    inlines: parse_inlines(label),
                });
            } else {
                out.push(Inline::Link {
                    dest: inner.to_string(),
                    title: None,
                    inlines: vec![Inline::Text(inner.to_string())],
                });
            }
            rest = &after[end + 2..];
            continue;
        }
        if let Some((delim, maker)) = [
            ('*', 0u8),
            ('/', 1u8),
            ('~', 2u8),
            ('+', 3u8),
        ]
        .into_iter()
        .find(|(d, _)| rest.starts_with(*d))
            && let Some(end) = rest[1..].find(delim)
            && end > 0
        {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            let inner = &rest[1..1 + end];
            let node = match maker {
                0 => Inline::Strong(vec![Inline::Text(inner.to_string())]),
                1 => Inline::Emph(vec![Inline::Text(inner.to_string())]),
                2 => Inline::Code(inner.to_string()),
                _ => Inline::Strikethrough(vec![Inline::Text(inner.to_string())]),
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
    fn org_roundtrip_preserves_document() {
        let doc = Document {
            meta: Metadata {
                title: Some("Notes".to_string()),
                author: Some("Ada".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Heading".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![
                        Inline::Text("See ".to_string()),
                        Inline::Strong(vec![Inline::Text("org".to_string())]),
                    ],
                },
            ],
        };
        let bytes = OrgWriter.write(&doc, Format::Org).expect("write org");
        let parsed = OrgReader.read(&bytes, Format::Org).expect("read org");
        assert_eq!(parsed, doc);
    }
}
