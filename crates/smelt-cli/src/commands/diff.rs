//! Diff command: semantic structural diff on the IDM.
//! Compares normalized document ASTs using an LCS block diff instead of
//! index-paired comparison or raw byte streams.

use std::fs;

use smelt_core::idm::{Block, Inline};
use smelt_core::{Format, read_document};

use crate::SmeltError;
use crate::cli::DiffArgs;

/// One semantic difference entry between two IDM block sequences.
#[derive(Debug, Clone, PartialEq)]
pub enum DiffOp<'a> {
    Remove(usize, &'a Block),
    Add(usize, &'a Block),
}

pub fn run(args: &DiffArgs) -> Result<(), SmeltError> {
    let b1 = fs::read(&args.file1)
        .map_err(|e| SmeltError::new(1, format!("cannot read {}: {}", args.file1.display(), e)))?;
    let b2 = fs::read(&args.file2)
        .map_err(|e| SmeltError::new(1, format!("cannot read {}: {}", args.file2.display(), e)))?;

    let fmt1 = smelt_detect::detect_path(&args.file1)
        .map(|d| d.format)
        .unwrap_or(Format::Text);
    let fmt2 = smelt_detect::detect_path(&args.file2)
        .map(|d| d.format)
        .unwrap_or(Format::Text);

    let doc1 = read_document(fmt1, &b1).map_err(|e| SmeltError::new(1, format!("diff: {}", e)))?;
    let doc2 = read_document(fmt2, &b2).map_err(|e| SmeltError::new(1, format!("diff: {}", e)))?;

    if doc1 == doc2 {
        println!("identical");
        return Ok(());
    }

    println!(
        "different ({} has {} blocks, {} has {} blocks):",
        args.file1.display(),
        doc1.blocks.len(),
        args.file2.display(),
        doc2.blocks.len()
    );

    if doc1.meta != doc2.meta {
        if doc1.meta.title != doc2.meta.title {
            println!(
                "  [~] metadata.title: {:?} -> {:?}",
                doc1.meta.title, doc2.meta.title
            );
        }
        if doc1.meta.author != doc2.meta.author {
            println!(
                "  [~] metadata.author: {:?} -> {:?}",
                doc1.meta.author, doc2.meta.author
            );
        }
    }

    for op in diff_blocks(&doc1.blocks, &doc2.blocks) {
        match op {
            DiffOp::Remove(idx, b) => {
                println!("  [-] block {}: {}", idx + 1, summarize_block(b));
            }
            DiffOp::Add(idx, b) => {
                println!("  [+] block {}: {}", idx + 1, summarize_block(b));
            }
        }
    }

    Ok(())
}

/// Compute a minimal insertion/deletion sequence over IDM blocks via LCS.
pub fn diff_blocks<'a>(a: &'a [Block], b: &'a [Block]) -> Vec<DiffOp<'a>> {
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];

    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut ops = Vec::new();
    let mut i = 0;
    let mut j = 0;
    while i < n && j < m {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(DiffOp::Remove(i, &a[i]));
            i += 1;
        } else {
            ops.push(DiffOp::Add(j, &b[j]));
            j += 1;
        }
    }
    while i < n {
        ops.push(DiffOp::Remove(i, &a[i]));
        i += 1;
    }
    while j < m {
        ops.push(DiffOp::Add(j, &b[j]));
        j += 1;
    }
    ops
}

fn inlines_to_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Strong(children)
            | Inline::Emph(children)
            | Inline::Strikethrough(children)
            | Inline::Link {
                inlines: children, ..
            } => {
                s.push_str(&inlines_to_text(children));
            }
        }
    }
    s
}

pub fn summarize_block(b: &Block) -> String {
    match b {
        Block::Heading { level, inlines } => {
            let txt = inlines_to_text(inlines);
            format!("Heading(level {level}, \"{}\")", truncate_preview(&txt, 40))
        }
        Block::Paragraph { inlines } => {
            let txt = inlines_to_text(inlines);
            format!("Paragraph(\"{}\")", truncate_preview(&txt, 40))
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            format!(
                "List(ordered={ordered}, start={start}, items={})",
                items.len()
            )
        }
        Block::Table { header, rows, .. } => {
            format!("Table(cols={}, rows={})", header.len(), rows.len())
        }
        Block::CodeBlock { lang, text } => {
            format!(
                "CodeBlock(lang={}, lines={})",
                lang.as_deref().unwrap_or("none"),
                text.lines().count()
            )
        }
        Block::Image { src, alt } => {
            format!(
                "Image(src=\"{}\", alt=\"{}\")",
                truncate_preview(src, 30),
                truncate_preview(alt, 30)
            )
        }
        Block::Rule => "Rule".to_string(),
        Block::Blockquote { blocks } => {
            format!("Blockquote({} inner blocks)", blocks.len())
        }
    }
}

fn truncate_preview(s: &str, max_len: usize) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    if clean.chars().count() <= max_len {
        clean
    } else {
        let truncated: String = clean.chars().take(max_len).collect();
        format!("{truncated}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(s: &str) -> Block {
        Block::Paragraph {
            inlines: vec![Inline::Text(s.to_string())],
        }
    }

    #[test]
    fn identical_blocks_produce_no_ops() {
        let a = vec![para("one"), para("two")];
        assert!(diff_blocks(&a, &a).is_empty());
    }

    #[test]
    fn insertion_at_start_emits_only_one_add() {
        let a = vec![para("one"), para("two"), para("three")];
        let b = vec![para("zero"), para("one"), para("two"), para("three")];
        let ops = diff_blocks(&a, &b);
        assert_eq!(ops.len(), 1, "expected 1 add, got {ops:?}");
        assert!(matches!(ops[0], DiffOp::Add(0, _)));
    }

    #[test]
    fn deletion_in_middle_emits_only_one_remove() {
        let a = vec![para("one"), para("two"), para("three")];
        let b = vec![para("one"), para("three")];
        let ops = diff_blocks(&a, &b);
        assert_eq!(ops.len(), 1, "expected 1 remove, got {ops:?}");
        assert!(matches!(ops[0], DiffOp::Remove(1, _)));
    }
}
