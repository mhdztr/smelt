//! Native LaTeX converter (pure Rust, zero external pandoc dependency).

use smelt_detect::Format;

use crate::error::{ReadError, WriteError};
use crate::idm::{Align, Block, Document, Inline, Metadata};
use crate::{Reader, Writer};

/// The native LaTeX reader.
pub struct LatexReader;

/// The native LaTeX writer.
pub struct LatexWriter;

impl Reader for LatexReader {
    fn read(&self, input: &[u8], _fmt: Format) -> Result<Document, ReadError> {
        let text = std::str::from_utf8(input).map_err(|e| ReadError::Parse {
            format: "latex".to_string(),
            message: format!("invalid utf-8: {e}"),
        })?;

        let mut meta = Metadata::default();
        if let Some(t) = extract_cmd_arg(text, "\\title{") {
            meta.title = Some(t);
        }
        if let Some(a) = extract_cmd_arg(text, "\\author{") {
            meta.author = Some(a);
        }

        let body = if let Some(idx) = text.find("\\begin{document}") {
            let after = &text[idx + "\\begin{document}".len()..];
            after.split("\\end{document}").next().unwrap_or(after)
        } else {
            text
        };

        let mut blocks = Vec::new();
        let mut lines = body.lines().peekable();
        let mut para = Vec::new();

        let flush_para = |buf: &mut Vec<String>, out: &mut Vec<Block>| {
            if !buf.is_empty() {
                let joined = buf.join(" ");
                buf.clear();
                let trimmed = joined.trim();
                if !trimmed.is_empty() {
                    out.push(Block::Paragraph {
                        inlines: parse_inlines(trimmed),
                    });
                }
            }
        };

        while let Some(raw) = lines.next() {
            let line = raw.trim();
            if line.is_empty() {
                flush_para(&mut para, &mut blocks);
                continue;
            }
            if line.starts_with('%') || line == "\\maketitle" {
                continue;
            }
            if line == "\\hrule" || line == "\\hrulefill" {
                flush_para(&mut para, &mut blocks);
                blocks.push(Block::Rule);
                continue;
            }
            if let Some(h) =
                extract_cmd_arg(line, "\\section{").or_else(|| extract_cmd_arg(line, "\\section*{"))
            {
                flush_para(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: 1,
                    inlines: parse_inlines(&h),
                });
                continue;
            }
            if let Some(h) = extract_cmd_arg(line, "\\subsection{")
                .or_else(|| extract_cmd_arg(line, "\\subsection*{"))
            {
                flush_para(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: 2,
                    inlines: parse_inlines(&h),
                });
                continue;
            }
            if let Some(h) = extract_cmd_arg(line, "\\subsubsection{")
                .or_else(|| extract_cmd_arg(line, "\\subsubsection*{"))
            {
                flush_para(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level: 3,
                    inlines: parse_inlines(&h),
                });
                continue;
            }
            if line.starts_with("\\begin{verbatim}") || line.starts_with("\\begin{lstlisting}") {
                flush_para(&mut para, &mut blocks);
                let end_marker = if line.starts_with("\\begin{verbatim}") {
                    "\\end{verbatim}"
                } else {
                    "\\end{lstlisting}"
                };
                let mut code = Vec::new();
                for l in lines.by_ref() {
                    if l.trim().starts_with(end_marker) {
                        break;
                    }
                    code.push(l);
                }
                blocks.push(Block::CodeBlock {
                    lang: None,
                    text: code.join("\n"),
                });
                continue;
            }
            if line.starts_with("\\begin{itemize}") || line.starts_with("\\begin{enumerate}") {
                flush_para(&mut para, &mut blocks);
                let ordered = line.starts_with("\\begin{enumerate}");
                let end_marker = if ordered {
                    "\\end{enumerate}"
                } else {
                    "\\end{itemize}"
                };
                let mut items = Vec::new();
                for l in lines.by_ref() {
                    let t = l.trim();
                    if t.starts_with(end_marker) {
                        break;
                    }
                    if let Some(item_text) = t.strip_prefix("\\item") {
                        items.push(vec![Block::Paragraph {
                            inlines: parse_inlines(item_text.trim()),
                        }]);
                    }
                }
                if !items.is_empty() {
                    blocks.push(Block::List {
                        ordered,
                        start: if ordered { 1 } else { 0 },
                        items,
                    });
                }
                continue;
            }
            if line.starts_with("\\begin{quote}") {
                flush_para(&mut para, &mut blocks);
                let mut q = Vec::new();
                for l in lines.by_ref() {
                    if l.trim().starts_with("\\end{quote}") {
                        break;
                    }
                    if !l.trim().is_empty() {
                        q.push(l.trim());
                    }
                }
                if !q.is_empty() {
                    blocks.push(Block::Blockquote {
                        blocks: vec![Block::Paragraph {
                            inlines: parse_inlines(&q.join(" ")),
                        }],
                    });
                }
                continue;
            }
            if line.starts_with("\\begin{tabular}") {
                flush_para(&mut para, &mut blocks);
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                for l in lines.by_ref() {
                    let t = l.trim();
                    if t.starts_with("\\end{tabular}") {
                        break;
                    }
                    if t.starts_with("\\hline") || t.is_empty() {
                        continue;
                    }
                    let row_str = t.trim_end_matches("\\\\").trim();
                    let cells: Vec<Vec<Inline>> = row_str
                        .split('&')
                        .map(|c| parse_inlines(c.trim()))
                        .collect();
                    if !cells.is_empty() {
                        rows.push(cells);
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
            para.push(line.to_string());
        }
        flush_para(&mut para, &mut blocks);

        Ok(Document { meta, blocks })
    }
}

impl Writer for LatexWriter {
    fn write(&self, doc: &Document, _fmt: Format) -> Result<Vec<u8>, WriteError> {
        let mut out = String::from("\\documentclass{article}\n");
        if let Some(ref title) = doc.meta.title {
            out.push_str(&format!("\\title{{{}}}\n", escape_tex(title)));
        }
        if let Some(ref author) = doc.meta.author {
            out.push_str(&format!("\\author{{{}}}\n", escape_tex(author)));
        }
        out.push_str("\\begin{document}\n");
        if doc.meta.title.is_some() {
            out.push_str("\\maketitle\n");
        }
        for b in &doc.blocks {
            write_block(&mut out, b);
        }
        out.push_str("\\end{document}\n");
        Ok(out.into_bytes())
    }
}

fn write_block(out: &mut String, block: &Block) {
    match block {
        Block::Heading { level, inlines } => {
            let cmd = match level {
                1 => "\\section",
                2 => "\\subsection",
                _ => "\\subsubsection",
            };
            out.push_str(&format!("{cmd}{{{}}}\n\n", render_inlines(inlines)));
        }
        Block::Paragraph { inlines } => {
            out.push_str(&format!("{}\n\n", render_inlines(inlines)));
        }
        Block::List { ordered, items, .. } => {
            let env = if *ordered { "enumerate" } else { "itemize" };
            out.push_str(&format!("\\begin{{{env}}}\n"));
            for item in items {
                let text = item
                    .iter()
                    .map(|b| match b {
                        Block::Paragraph { inlines } => render_inlines(inlines),
                        other => format!("{other:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push_str(&format!("  \\item {text}\n"));
            }
            out.push_str(&format!("\\end{{{env}}}\n\n"));
        }
        Block::CodeBlock { text, .. } => {
            out.push_str("\\begin{verbatim}\n");
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("\\end{verbatim}\n\n");
        }
        Block::Blockquote { blocks } => {
            out.push_str("\\begin{quote}\n");
            for b in blocks {
                write_block(out, b);
            }
            out.push_str("\\end{quote}\n\n");
        }
        Block::Table { header, rows, .. } => {
            let spec = "l".repeat(header.len().max(1));
            out.push_str(&format!("\\begin{{tabular}}{{{spec}}}\n\\hline\n"));
            if !header.is_empty() {
                let h = header
                    .iter()
                    .map(|c| render_inlines(c))
                    .collect::<Vec<_>>()
                    .join(" & ");
                out.push_str(&format!("{h} \\\\\n\\hline\n"));
            }
            for r in rows {
                let line = r
                    .iter()
                    .map(|c| render_inlines(c))
                    .collect::<Vec<_>>()
                    .join(" & ");
                out.push_str(&format!("{line} \\\\\n"));
            }
            out.push_str("\\hline\n\\end{tabular}\n\n");
        }
        Block::Rule => out.push_str("\\hrule\n\n"),
        Block::Image { alt, src } => {
            out.push_str(&format!("% image: {} ({})\n\n", escape_tex(alt), src));
        }
    }
}

fn render_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => s.push_str(&escape_tex(t)),
            Inline::Code(t) => s.push_str(&format!("\\texttt{{{}}}", escape_tex(t))),
            Inline::Strong(c) => s.push_str(&format!("\\textbf{{{}}}", render_inlines(c))),
            Inline::Emph(c) => s.push_str(&format!("\\emph{{{}}}", render_inlines(c))),
            Inline::Strikethrough(c) => s.push_str(&format!("\\sout{{{}}}", render_inlines(c))),
            Inline::Link { dest, inlines, .. } => {
                s.push_str(&format!(
                    "\\href{{{}}}{{{}}}",
                    dest,
                    render_inlines(inlines)
                ));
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
        if let Some(after) = rest.strip_prefix("\\textbf{")
            && let Some((inner, tail)) = take_braced(after)
        {
            flush_text(&mut buf, &mut out);
            out.push(Inline::Strong(parse_inlines(inner)));
            rest = tail;
            continue;
        }
        if (rest.starts_with("\\emph{") || rest.starts_with("\\textit{"))
            && let Some(brace) = rest.find('{')
            && let Some((inner, tail)) = take_braced(&rest[brace + 1..])
        {
            flush_text(&mut buf, &mut out);
            out.push(Inline::Emph(parse_inlines(inner)));
            rest = tail;
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\texttt{")
            && let Some((inner, tail)) = take_braced(after)
        {
            flush_text(&mut buf, &mut out);
            out.push(Inline::Code(unescape_tex(inner)));
            rest = tail;
            continue;
        }
        if let Some(after) = rest.strip_prefix("\\href{")
            && let Some((url, mid)) = take_braced(after)
            && let Some(mid_after) = mid.strip_prefix('{')
            && let Some((label, tail)) = take_braced(mid_after)
        {
            flush_text(&mut buf, &mut out);
            out.push(Inline::Link {
                dest: url.to_string(),
                title: None,
                inlines: parse_inlines(label),
            });
            rest = tail;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    flush_text(&mut buf, &mut out);
    out
}

fn flush_text(buf: &mut String, out: &mut Vec<Inline>) {
    if !buf.is_empty() {
        out.push(Inline::Text(unescape_tex(buf)));
        buf.clear();
    }
}

fn take_braced(s: &str) -> Option<(&str, &str)> {
    let mut depth = 1usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[..idx], &s[idx + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_cmd_arg(s: &str, prefix: &str) -> Option<String> {
    let start = s.find(prefix)? + prefix.len();
    let (inner, _) = take_braced(&s[start..])?;
    Some(inner.to_string())
}

fn escape_tex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("\\&"),
            '%' => out.push_str("\\%"),
            '$' => out.push_str("\\$"),
            '#' => out.push_str("\\#"),
            '_' => out.push_str("\\_"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_tex(s: &str) -> String {
    s.replace("\\&", "&")
        .replace("\\%", "%")
        .replace("\\$", "$")
        .replace("\\#", "#")
        .replace("\\_", "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex_roundtrip_preserves_structure() {
        let doc = Document {
            meta: Metadata {
                title: Some("Paper".to_string()),
                author: Some("Ada".to_string()),
            },
            blocks: vec![
                Block::Heading {
                    level: 1,
                    inlines: vec![Inline::Text("Intro".to_string())],
                },
                Block::Paragraph {
                    inlines: vec![
                        Inline::Text("Hello ".to_string()),
                        Inline::Strong(vec![Inline::Text("world".to_string())]),
                    ],
                },
            ],
        };
        let bytes = LatexWriter.write(&doc, Format::Latex).expect("write tex");
        let parsed = LatexReader.read(&bytes, Format::Latex).expect("read tex");
        assert_eq!(parsed, doc);
    }
}
