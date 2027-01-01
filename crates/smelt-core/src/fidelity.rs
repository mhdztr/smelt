//! Structural IDM fidelity scoring.
//!
//! Compares a source `Document` with a re-parsed roundtrip `Document` and
//! reports preserved percentage plus human-readable lost construct names.

use crate::idm::{Block, Document, Inline};

/// Summary of structural preservation across a conversion roundtrip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FidelityReport {
    pub score_pct: u8,
    pub source_blocks: usize,
    pub target_blocks: usize,
    pub lost: Vec<String>,
}

impl FidelityReport {
    /// Short human-readable one-line summary.
    pub fn summary(&self) -> String {
        if self.lost.is_empty() {
            format!("{}% (lossless)", self.score_pct)
        } else {
            format!("{}% (lost: {})", self.score_pct, self.lost.join(", "))
        }
    }
}

#[derive(Default)]
struct Counts {
    headings: usize,
    paragraphs: usize,
    lists: usize,
    tables: usize,
    code_blocks: usize,
    images: usize,
    rules: usize,
    blockquotes: usize,
    links: usize,
    strong: usize,
    emph: usize,
    strike: usize,
    code_inline: usize,
    title: usize,
    author: usize,
}

impl Counts {
    fn from_doc(doc: &Document) -> Self {
        let mut c = Self {
            title: usize::from(doc.meta.title.is_some()),
            author: usize::from(doc.meta.author.is_some()),
            ..Self::default()
        };
        for b in &doc.blocks {
            c.walk_block(b);
        }
        c
    }

    fn walk_block(&mut self, block: &Block) {
        match block {
            Block::Heading { inlines, .. } => {
                self.headings += 1;
                self.walk_inlines(inlines);
            }
            Block::Paragraph { inlines } => {
                self.paragraphs += 1;
                self.walk_inlines(inlines);
            }
            Block::List { items, .. } => {
                self.lists += 1;
                for item in items {
                    for b in item {
                        self.walk_block(b);
                    }
                }
            }
            Block::Table { header, rows, .. } => {
                self.tables += 1;
                for cell in header {
                    self.walk_inlines(cell);
                }
                for row in rows {
                    for cell in row {
                        self.walk_inlines(cell);
                    }
                }
            }
            Block::CodeBlock { .. } => {
                self.code_blocks += 1;
            }
            Block::Image { .. } => {
                self.images += 1;
            }
            Block::Rule => {
                self.rules += 1;
            }
            Block::Blockquote { blocks } => {
                self.blockquotes += 1;
                for b in blocks {
                    self.walk_block(b);
                }
            }
        }
    }

    fn walk_inlines(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(_) => {}
                Inline::Code(_) => self.code_inline += 1,
                Inline::Strong(children) => {
                    self.strong += 1;
                    self.walk_inlines(children);
                }
                Inline::Emph(children) => {
                    self.emph += 1;
                    self.walk_inlines(children);
                }
                Inline::Strikethrough(children) => {
                    self.strike += 1;
                    self.walk_inlines(children);
                }
                Inline::Link { inlines, .. } => {
                    self.links += 1;
                    self.walk_inlines(inlines);
                }
            }
        }
    }
}

/// Compare `source` against a re-parsed `roundtrip` document.
pub fn assess(source: &Document, roundtrip: &Document) -> FidelityReport {
    if source == roundtrip {
        return FidelityReport {
            score_pct: 100,
            source_blocks: source.blocks.len(),
            target_blocks: roundtrip.blocks.len(),
            lost: Vec::new(),
        };
    }

    let s = Counts::from_doc(source);
    let t = Counts::from_doc(roundtrip);
    let metrics = [
        ("title metadata", s.title, t.title),
        ("author metadata", s.author, t.author),
        ("heading", s.headings, t.headings),
        ("paragraph", s.paragraphs, t.paragraphs),
        ("list", s.lists, t.lists),
        ("table", s.tables, t.tables),
        ("code block", s.code_blocks, t.code_blocks),
        ("image", s.images, t.images),
        ("rule", s.rules, t.rules),
        ("blockquote", s.blockquotes, t.blockquotes),
        ("link", s.links, t.links),
        ("strong", s.strong, t.strong),
        ("emph", s.emph, t.emph),
        ("strikethrough", s.strike, t.strike),
        ("inline code", s.code_inline, t.code_inline),
    ];

    let mut total = 0usize;
    let mut kept = 0usize;
    let mut lost = Vec::new();
    for (label, src_n, dst_n) in metrics {
        total += src_n;
        kept += src_n.min(dst_n);
        if dst_n < src_n {
            let diff = src_n - dst_n;
            if diff == 1 {
                lost.push(format!("1 {label}"));
            } else if label.ends_with("metadata") || label == "strong" || label == "emph" {
                lost.push(format!("{diff} {label}"));
            } else {
                lost.push(format!("{diff} {label}s"));
            }
        }
    }

    let score_pct = (kept * 100)
        .checked_div(total)
        .map_or(100, |v| v.min(100) as u8);

    FidelityReport {
        score_pct,
        source_blocks: source.blocks.len(),
        target_blocks: roundtrip.blocks.len(),
        lost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read_document;
    use smelt_detect::Format;

    #[test]
    fn identical_documents_score_100() {
        let doc = read_document(
            Format::Markdown,
            b"# Hi\n\n**bold** [link](https://a.test)\n",
        )
        .expect("parse md");
        let rep = assess(&doc, &doc);
        assert_eq!(rep.score_pct, 100);
        assert!(rep.lost.is_empty());
        assert_eq!(rep.summary(), "100% (lossless)");
    }

    #[cfg(feature = "html")]
    #[test]
    fn md_to_html_roundtrip_is_lossless() {
        use crate::writer_for;
        let md = b"---\ntitle: Hello\nauthor: Ada\n---\n\n# Heading\n\nA **bold** [link](https://a.test).\n";
        let src = read_document(Format::Markdown, md).expect("parse md");
        let html = writer_for(Format::Html)
            .expect("html writer")
            .write(&src, Format::Html)
            .expect("write html");
        let dst = read_document(Format::Html, &html).expect("parse html");
        let rep = assess(&src, &dst);
        assert_eq!(rep.score_pct, 100, "lost: {:?}", rep.lost);
    }

    #[test]
    fn md_to_txt_reports_expected_losses() {
        use crate::writer_for;
        let md = b"---\ntitle: Lost\n---\n\n# Title\n\nA **bold** [link](https://a.test).\n";
        let src = read_document(Format::Markdown, md).expect("parse md");
        let txt = writer_for(Format::Text)
            .expect("txt writer")
            .write(&src, Format::Text)
            .expect("write txt");
        let dst = read_document(Format::Text, &txt).expect("parse txt");
        let rep = assess(&src, &dst);
        assert!(rep.score_pct < 100, "expected loss, got {}", rep.score_pct);
        assert!(
            rep.lost.iter().any(|s| s.contains("title metadata")),
            "lost: {:?}",
            rep.lost
        );
        assert!(
            rep.lost.iter().any(|s| s.contains("link")),
            "lost: {:?}",
            rep.lost
        );
    }
}
