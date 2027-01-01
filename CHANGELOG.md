# Changelog

All notable changes to `smelt` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.0.4] - 2026-12-31

### Changed

- Replaced the rounded SVG Crucible mascot in both `smelt ui` and the WASM
  `demo/` studio with a crisp pixelated Cast-Iron Crucible mascot
  (`shape-rendering="crispEdges"`) featuring pixel steam sparks, dithered
  molten rim states, pixel-snapped pointer tracking, and a stepped pour stream.
- Switched the web studio palette from warm beige to cool neutral off-white
  and dark obsidian with cohesive pixel-foundry styling, pixel `SMELT`
  wordmark, pixel upload icons, zero-flash `<head>` theme init, and instant
  default format-tile rendering.
- Made the README hero Crucible GIF transparent (removing the dark pill
  clutter) and refreshed `docs/assets/screenshot-studio.png`.

## [1.0.3] - 2026-12-31

### Added

- Windows double-click Inno Setup installer (`smelt-windows-x86_64-setup.exe`,
  per-user install, automatic User `PATH`, no admin required).
- macOS universal double-click installer (`smelt-macos-universal.pkg`, Apple
  Silicon + Intel fat binary via `lipo` + `pkgbuild`).
- One-line SHA-256-verified installers: `install.ps1` (Windows PowerShell) and
  `install.sh` (macOS & Linux).
- Auto-generated checksummed Homebrew formula (`smelt.rb`) attached to every
  release.

### Fixed

- Used BSD `script -q /dev/null` flags for macOS PTY integration tests in
  `crates/smelt-cli/tests/cli.rs`.

## [1.0.2] - 2026-12-31

### Added

- Native macOS (`aarch64-apple-darwin`, `x86_64-apple-darwin`) and Windows
  (`x86_64-pc-windows-msvc`) release archives on GitHub Releases alongside
  Linux and WASM, plus Intel macOS PyPI wheel coverage (`smelt-doc`).
- Multi-platform CI test matrix across `ubuntu-latest`, `macos-15`, and
  `windows-latest`.

### Fixed

- Added Windows `%APPDATA%` / `%LOCALAPPDATA%` / `%USERPROFILE%` config and
  cache directory resolution (removing hardcoded `/tmp/smelt-cache` fallback).
- Added Windows `PATHEXT` lookup and standard macOS/Windows/Linux install
  paths for LibreOffice `soffice`, plus RFC 8089 `file:///` URIs for
  `-env:UserInstallation=...` and `USER`/`USERNAME` fallback.
- Fixed Windows browser launch (`cmd /C start "" <url>`).
- Enabled Unicode Crucible glyphs by default on modern Windows terminals
  (`WT_SESSION` / `TERM_PROGRAM`) while still honoring `SMELT_ASCII=1`.
- Gated Unix permission test in `tests/cli.rs` with `#[cfg(unix)]` so the full
  test suite compiles and passes on Windows.

## [1.0.1] - 2026-12-31

### Changed

- Switched repository license to the MIT + No Capture License (`MITNC-1.1`,
  `LicenseRef-MITNC-1.1`) and updated Cargo/PyPI license metadata accordingly.
- Updated `README.md` Rust badge to `Rust 1.85+` and release dates to 2026.

### Fixed

- Updated the macOS PyPI wheel CI runner from retired `macos-14` to `macos-15`.

## [1.0.0] - 2026-12-31

### Added

- **20 native pure-Rust document converters** built around the normalized
  Intermediate Document Model (IDM): Markdown (GFM/CommonMark), HTML, plain text,
  CSV, TSV, JSON, DOCX, ODT, XLSX, ODS, PPTX, ODP, EPUB, PDF, RTF, LaTeX,
  man (troff), Org-mode, reStructuredText, and AsciiDoc.
- **Exhaustive 20 x 20 = 400 conversion matrix test suite** verifying strict
  XML 1.0 well-formedness across every generated OOXML, ODF, and EPUB archive,
  control-character stripping, and valid PDF generation.
- **Minimalist Crucible TUI (`smelt`)**: borderless foundry interface with
  complete 3-line copper-to-gold `SMELT` wordmark, animated Crucible mascot,
  sliding 20-format target rail, inline preview/diff slice, mouse support, and
  a live `web [w]` toggle to start or stop the local browser studio.
- **Offline Browser Studio (`smelt ui`)**: calm Warm Studio Paper / Cast Iron
  drag-and-drop web UI bound strictly to `127.0.0.1` with upload icon badge,
  automatic format detection, all 20 native formats, and sandboxed live HTML
  preview.
- **Client-side WASM package (`smelt-wasm`) & static `demo/`**: runs 12
  pure-Rust formats entirely in the browser with zero network exposure.
- **Power CLI workflows**: roundtrip structural fidelity scoring (`--fidelity`),
  semantic LCS AST diff (`smelt diff`), event-driven recursive watcher
  (`smelt watch -r -o`), lazy embedded Lua 5.4 AST filters (`--filter`),
  searchable PDF OCR layer injection (`smelt ocr -t pdf` via optional
  `tesseract`), and bounded warm LibreOffice worker pool.
- **PyPI binary distribution (`smelt-doc`)**: `maturin` (`bindings = "bin"`)
  packaging for `pip`, `pipx`, `uv tool install`, and `uvx`.
- **Accessibility & scripting**: `SMELT_ASCII=1`, `NO_COLOR` / `--color=never`,
  `SMELT_REDUCE_MOTION=1`, `--json`, and documented exit codes (`0`-`4`).

### Fixed

- Resolved indirect `/Resources` and `/ToUnicode` CMap decoding (including
  array-form `bfrange` and Form XObjects) and same-line `BT..ET` text tracking
  in `PdfReader`, eliminating control-byte leaks in `pdf -> docx`.
- Added `/Encoding /WinAnsiEncoding` with octal escaping in `PdfWriter` and
  shared XML 1.0 control-char stripping across every XML writer.
- Fixed malformed `</w:pBdr></w:pPr>` rule closing tag in `DocxWriter`, added
  `word/styles.xml`, `word/_rels/document.xml.rels`, and `<w:tblGrid>`, and
  hardened `DocxReader` for attributed tags (`w:rsidR`, `<w:br/>`, `<w:tab/>`).
- Fixed stray duplicate `</table:table-row>` in `OdtWriter` and self-closing
  `<text:p .../>` handling in `OdtReader`.
- Switched `EpubWriter` to strict XHTML 1.1 serialization with
  `<dc:identifier id="BookId">`.
- Added PresentationML theme/master/layout parts and ODP `styles.xml` + frame
  geometry so generated `.pptx` and `.odp` decks render visibly in LibreOffice
  Impress.
- Deduplicated sheet names in `XlsxWriter` and `OdsWriter` and added column
  definitions in `OdsWriter`.
