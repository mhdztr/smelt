# FORMATS.md -- smelt format matrix

Read/Write capability, engine, and target milestone for every planned
format. "Native" = implemented in Rust inside `smelt-core` (feature-gated;
availability depends on the build). "Optional" = external tool detected at
runtime and never required (warm pools planned; some commands use direct
tool invocation).

| Format | Read | Write | Engine | Milestone | Notes |
| --- | --- | --- | --- | --- | --- |
| Markdown (GFM/CommonMark) | yes | yes | native | M0 | comrak (default-features off in core); tables, strikethrough, autolinks; tasklists degrade (see lossy list) |
| HTML | yes | yes | native | M0 | scraper/html5ever read; hand-rolled serializer write; malformed input auto-repaired (lossy) |
| Plain text | yes | yes | native | M0 | blank-line paragraph splitting on read; minimal structure on write |
| CSV / TSV | yes | yes | native | M1 | first record is the header; each file becomes one strict IDM table; RFC-4180-style quoting |
| EPUB | yes | yes | native (core, `zip`) | M1 | zip + XHTML spine; reuses the HTML converter. Not in wasm subset |
| DOCX | yes | yes | native (core, `zip`) / LibreOffice | M1 | native pure-Rust reader and writer; LibreOffice pool fallback |
| ODT | yes | yes | native (core, `zip`) / LibreOffice | M1 | native pure-Rust reader and writer; LibreOffice pool fallback |
| ODS | yes | yes | native (core, `zip`) / LibreOffice | M1 | OpenDocument spreadsheet; pure-Rust reader/writer (honors repeated columns); LibreOffice fallback |
| ODP | yes | yes | native (core, `zip`) / LibreOffice | M1 | OpenDocument presentation; pure-Rust multi-slide reader/writer |
| PPTX | yes | yes | native (core, `zip`) / LibreOffice | M1 | OpenXML presentation; pure-Rust multi-slide reader/writer |
| XLSX | yes | yes | native (core, `zip`) / LibreOffice | M1 | OpenXML spreadsheet; pure-Rust reader/writer (`sharedStrings`, `inlineStr`, sparse cells, multi-sheet) |
| PDF | yes | yes | native (core, `lopdf`) | M2 | `lopdf` stream decompression, `BT`/`ET` + `Tj`/`TJ` + `ToUnicode` CMap decoding, page-parallel rayon extraction, multi-page A4 pagination, word wrapping, bold table headers |
| Searchable PDF | yes | yes | `lopdf` + `tesseract` CLI (optional) | M2/M3 | invisible `3 Tr` text-layer injection via `smelt ocr <scan.pdf> -t pdf -o out.pdf` |
| LaTeX | yes | yes | native (core) / pandoc (optional) | M3 | pure-Rust reader/writer (`\section`, lists, tables, verbatim, quotes, `\href`, `\textbf`, `\emph`, `\texttt`) |
| man / troff | yes | yes | native (core) / groff (optional) | M3 | pure-Rust reader/writer (`.TH`, `.SH`, `.SS`, `.PP`, `.nf`/`.fi`, `\fB`/`\fI`/`\fR`) |
| Org-mode | yes | yes | native (core) | M3 | pure-Rust reader/writer (`#+TITLE`, `*` headings, `#+BEGIN_SRC`, quotes, tables, lists, links) |
| reStructuredText | yes | yes | native (core) | M3 | pure-Rust reader/writer (underlined headings, `.. code-block::`, lists, rules, links) |
| AsciiDoc | yes | yes | native (core) | M3 | pure-Rust reader/writer (`=` headings, `[source,lang]`, `|===` tables, lists, rules) |
| JSON (IDM / data) | yes | yes | native (core, `serde_json`) | M3 | reads full IDM JSON, array-of-objects as a table (`json -> xlsx/csv/pdf`), or single object as key-value table |
| MOBI / AZW | yes | yes | calibre (optional) | M3 | detected via `BOOKMOBI` magic at offset 60; routed to `CalibrePool` |
| Images / scanned PDF (OCR) | basic | no | `tesseract` CLI (optional) | M3 (basic) | `smelt ocr` shells out to `tesseract <file> stdout`; not Tesseract/Leptonica static FFI |
| RTF | yes | yes | native | M1 | native pure-Rust reader and writer |

Support levels: `yes` = implemented in the default native build unless noted;
`basic` = minimal implementation shipped; `planned` = not shipped in 2.0.0.
Detection for listed formats ships via `smelt-detect` even before converters
exist (so `smelt info` can identify them and conversion can fail with an
actionable exit-3/unsupported message).

**WASM subset (M5 / 2.0.0+):** `smelt-wasm` supports 12 pure-Rust formats:
Markdown, HTML, plain text, CSV, TSV, JSON, RTF, LaTeX, man/troff, Org-mode,
reStructuredText, and AsciiDoc. Binary ZIP/PDF formats (DOCX, ODT, XLSX, ODS,
PPTX, ODP, EPUB, PDF) and optional external engines are available in the CLI,
TUI, and `smelt ui`.

## Detection rules (M0, implemented)

Magic bytes first; extension is only a tiebreak/disambiguator.

1. `%PDF-` at offset 0 -> PDF (certain).
2. `PK\x03\x04` at offset 0 -> ZIP family; scan the raw prefix for stored
   entry names:
   - `mimetypeapplication/epub+zip` -> EPUB
   - `word/document.xml` -> DOCX
   - `ppt/presentation.xml` -> PPTX
   - `xl/workbook.xml` -> XLSX
   - `mimetype` + `content.xml`, no OOXML marker -> ODT; the stored ODF
     mimetype refines this to ODS (spreadsheet) or ODP (presentation) when
     present, so exit-3 messages name the right subformat
   - nothing matched -> unknown ("zip archive (unrecognized layout)")
3. `{\rtf` at offset 0 (<= 32 bytes of leading whitespace/BOM skipped) -> RTF.
4. Case-insensitive scan of the first 1 KiB for `<!doctype html`, `<html`,
   `<head`, `<body` (after optional BOM/whitespace/XML declaration) -> HTML
   (certain with doctype). A leading `<!--` comment or `<!doctype` is also
   certain. Otherwise a leading HTML tag (`<p>`, `<div>`, `<table>`,
   `<span>`, ... or a stray closer) -> HTML guessed. The tag test requires
   `<` + optional `/` + an ASCII letter and a closing `>` in the scanned
   head, so prose (`a < b`, an unclosed `<name`, C++ `vector<int>`) stays
   text. **Extension guard:** a `.txt`/`.text` file only takes the HTML
   branch when a structural marker (`<!doctype`, `<html`, `<head`, `<body`)
   is present; loose leading tags there stay plain text, so a log line such
   as `<error> disk full` is not mistaken for a document.
5. Valid UTF-8 in the read prefix -> text family, by extension:
   `.md`/`.markdown`/`.mdown` -> Markdown; `.csv` -> CSV; `.tsv` -> TSV;
   `.html`/`.htm`/`.xhtml` -> HTML (a file with no markup in its prefix is
   still HTML by extension); `.txt`/`.text`/none/anything-else -> plain
   text. All guessed -- markdown has no magic bytes. Valid UTF-8 is never
   reported as unknown.
6. Invalid UTF-8 and no magic match -> unknown.

## Known lossy cases (M0)

- **Tasklist checkboxes**: `- [ ]` / `- [x]` become plain list items (IDM v0
  has no checkbox node; reserved for a future `Task` marker).
- **Setext headings** (`===` / `---` underline): parsed correctly by comrak,
  but the smelt writer always emits ATX (`#`) headings.
- **Malformed HTML**: html5ever repairs it silently; the repaired tree is
  what reaches the IDM.
- **HTML-only styling** (`<span style>`, classes, inline styles): dropped;
  the IDM carries structure, not presentation.
- **Loose vs tight lists**: both parse, the writer emits tight style.
- **RTL text**: content is preserved exactly (including combining marks) but
  M0 performs no shaping or bidi reordering -- rendering is the consumer's
  job.
- **Leading tag-like lines in `.txt`**: a `.txt` file is sometimes read
  through the Markdown reader (the plain-text source rule in `docs/cli.md`),
  and Markdown parses a line that opens with an HTML tag as a raw HTML block.
  A log line such as `<error> disk full` therefore loses the `<error>` marker
  when converted. Detection no longer misclassifies the file as HTML, but the
  content of a tag-like leading line is still not preserved verbatim; use a
  non-Markdown `.txt` consumer or remove the angle brackets when the marker
  must survive.
- **Plain text input**: a `.txt` (or any bytes detection lands on plain
  `Text`) is read through the **Markdown reader** (the plain-text source rule
  in `docs/cli.md`), so Markdown constructs -- ATX headings, lists,
  emphasis, code -- are interpreted rather than preserved verbatim. Text
  with no Markdown syntax converts as paragraphs.
- **Soft and hard breaks** (`LineBreak`): both collapse to a single space.
  IDM v0 has no break node, and a space roundtrips identically through HTML
  and plain text (`formats/markdown.rs`).
- **HTML whitespace collapse**: whitespace runs collapse to one space and
  block edges trim, per HTML rendering semantics. Non-breaking space
  (U+00A0) is content, not whitespace, and survives every converter
  (`formats/mod.rs`).
- **Front matter is a key subset**: only `title` and `author` reach
  `Metadata`; every other key and all comments are dropped. Quoted scalars
  are unescaped minimally (backslash escapes only) -- front matter is not
  parsed as full YAML.
- **Plain-text newline collapse**: a paragraph block's internal newlines
  become spaces (blank-line splitting only); line structure inside a
  paragraph is not preserved.
- **Raw HTML blocks in Markdown**: parsed through the same fragment walker
  as standalone HTML documents (`formats::html::fragment_blocks`), so raw
  HTML in Markdown inherits HTML's repair and whitespace rules.
- **CSV / TSV shape**: the first record is the IDM table header and every later
  record must have the same number of fields. Metadata and non-table blocks
  have no delimited representation; the writer rejects documents that are not
  exactly one table. Inline styling markers are rendered as cell text and
  link destinations are appended as `text (destination)`.
