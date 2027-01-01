<div align="center">

<img src="https://raw.githubusercontent.com/mhdztr/smelt/main/docs/assets/logo.gif?v=2" alt="smelt - Animated Cast-iron Crucible mascot and wordmark" width="560" />

<br />

**Melt any document into any other.**
<br />
Single-binary Rust converter with 20 native formats, a minimalist Crucible TUI, and an offline `127.0.0.1` studio.

<br />

[![CI](https://github.com/mhdztr/smelt/actions/workflows/ci.yml/badge.svg)](https://github.com/mhdztr/smelt/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/mhdztr/smelt?display_name=tag)](https://github.com/mhdztr/smelt/releases/latest)
[![PyPI](https://img.shields.io/pypi/v/smelt-doc)](https://pypi.org/project/smelt-doc/)
[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-d96226)](LICENSE)
![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-3a3d4a?logo=rust&logoColor=white)
![20 Native Formats](https://img.shields.io/badge/native%20formats-20-d96226)
![Linux, macOS, Windows, and WASM](https://img.shields.io/badge/platform-linux%20%7C%20macos%20%7C%20windows%20%7C%20wasm-3a3d4a)

<br />

<img src="https://raw.githubusercontent.com/mhdztr/smelt/main/docs/assets/screenshot-tui.png" alt="smelt interactive Crucible TUI workspace screenshot" width="880" />

</div>

---

## Why `smelt`?

Document converters usually split into two extremes: fragile glue scripts wrapping Python, Node, and office suites, or hosted websites that ask you to upload private files to someone else's server. `smelt` is one fast Rust binary built for people who want **zero setup, valid output, and complete privacy**:

- **N + M IDM Pipeline:** Every input parses into a normalized Intermediate Document Model (IDM) and serializes out to any target format. Twenty native readers and writers turn 400 format pairs into one consistent, roundtrip-tested codebase with zero required Python, Node, or LibreOffice runtime.
- **20 Native Formats, Matrix-Validated:** Built-in support for Markdown, HTML, plain text, CSV, TSV, JSON, DOCX, ODT, XLSX, ODS, PPTX, ODP, EPUB, PDF, RTF, LaTeX, man (troff), Org-mode, reStructuredText, and AsciiDoc. Tested across the full 20 x 20 = 400 pair matrix with strict XML 1.0 well-formedness checks and real LibreOffice, poppler, `xmllint`, and `unzip` validation.
- **Minimalist Crucible TUI:** Launch `smelt` on a TTY for a borderless foundry interface with a sculpted copper-to-gold `SMELT` wordmark, living Crucible mascot, live target rail, inline preview slice, and mouse support. Press `w` at any time to spin up or stop the local web studio.
- **Offline Browser Studio (`smelt ui`):** A calm off-white / dark obsidian pixel-foundry drag-and-drop interface bound strictly to `127.0.0.1`. Converts all 20 native formats locally with live sandboxed HTML preview and zero network exposure.
- **Power Workflows Built In:** Structural fidelity scoring (`--fidelity`), semantic LCS AST diff (`smelt diff`), event-driven recursive watching (`smelt watch -r -o`), lazy embedded Lua 5.4 AST filters (`--filter`), searchable PDF OCR layer injection (`smelt ocr -t pdf`), and warm LibreOffice worker pools for optional legacy acceleration.
- **Accessible Everywhere:** First-class `SMELT_ASCII=1` (pure 7-bit ASCII wordmark, Crucible, and glyphs), `NO_COLOR` / `--color=never`, `SMELT_REDUCE_MOTION=1`, `--json` machine output, and documented exit codes (`0` / `1` / `2` / `3` / `4`).

---

## Visual Tour

<table>
  <tr>
    <td align="center" width="50%">
      <img src="https://raw.githubusercontent.com/mhdztr/smelt/main/docs/assets/screenshot-pouring.png" alt="smelt cast complete TUI screen with live web server toggle" width="100%" />
      <br />
      <sub><strong>Cast Complete &amp; Live Toggle</strong> - smiling verdigris Crucible, per-file fidelity scores, and active <code>web :PORT [w]</code> indicator.</sub>
    </td>
    <td align="center" width="50%">
      <img src="https://raw.githubusercontent.com/mhdztr/smelt/main/docs/assets/screenshot-studio.png?v=2" alt="smelt offline localhost browser studio screenshot" width="100%" />
      <br />
      <sub><strong>Offline Browser Studio (<code>smelt ui</code>)</strong> - drag-and-drop multi-file conversion bound strictly to <code>127.0.0.1</code> with zero uploads.</sub>
    </td>
  </tr>
</table>

---

## Quickstart

Every command below works on a fresh clone after `cargo build --release`.
Examples use `./target/release/smelt`; substitute `smelt` once installed.

```sh
# Convert one file. The output format is inferred from the -o extension.
./target/release/smelt convert README.md -o README.html

# Explicit target format; stdin/stdout streaming with -
printf '# Hi\n\n**bold**\n' | ./target/release/smelt convert - -t html

# Round-trip the other way
printf '<h1>Hi</h1><p>text</p>' | ./target/release/smelt convert - -t md

# Inspect a file: detected format, size, and basic stats
./target/release/smelt info README.md
./target/release/smelt info README.md --json

# Environment report: which optional engines are available
./target/release/smelt doctor

# Batch-convert a directory (parallel, with a summary box)
mkdir -p docs-in
printf '# One\n' > docs-in/one.md
printf 'Two\n\nsome text\n' > docs-in/two.md
./target/release/smelt convert docs-in -t html -o docs-out
```

Explore the rest of the CLI:

```sh
smelt                                                      # launch interactive Crucible TUI
smelt ui                                                   # open offline studio on 127.0.0.1
smelt convert report.md -o report.pdf --fidelity           # roundtrip fidelity score
smelt diff v1.md v2.docx                                   # semantic LCS document diff
smelt watch -r -o out/ -t html docs/                       # event-driven recursive watcher
smelt convert README.md -t html -o - --filter examples/uppercase-headings.lua
smelt ocr scan.pdf -t pdf -o scan-searchable.pdf           # inject 3 Tr text layer (tesseract)
```

### Display Modes

```sh
SMELT_ASCII=1 smelt           # strict 7-bit ASCII wordmark, Crucible, and glyphs
NO_COLOR=1 smelt              # monochrome output (zero ANSI color sequences)
SMELT_REDUCE_MOTION=1 smelt   # freeze Crucible animation and transitions
```

---

## Interactive Controls

| Key / Input | Action |
| --- | --- |
| `Up` / `Down` / `j` / `k` | Move cursor through files and folders |
| `Left` / `Right` / `h` / `l` | Slide target format rail across all 20 native formats |
| `Space` / Click row | Toggle file selection for batch melting |
| `Enter` | Enter directory, toggle melt batch, or start pouring |
| `Backspace` | Go up to parent directory (or clear active filter) |
| `p` | Toggle quiet inline preview slice |
| `d` | Run quick semantic diff against converted output |
| `/` | Open command prompt (`/diff`, `/web`, `/clear`, `/<fmt>`) |
| `w` / Click `web [w]` | Start or stop the live `127.0.0.1` Browser Studio |
| `Esc` | Cancel melt / close preview, diff, or prompt |
| `q` / `Ctrl-C` | Quit cleanly (shuts down any active `smelt ui` server) |

---

## Install

### Windows (PowerShell or Setup `.exe`)

One-line PowerShell installer (verifies SHA-256 and adds `smelt` to your User `PATH`, no admin required):

```powershell
irm https://github.com/mhdztr/smelt/releases/latest/download/install.ps1 | iex
```

Or download and double-click **`smelt-windows-x86_64-setup.exe`** from [Releases](https://github.com/mhdztr/smelt/releases/latest).

### macOS & Linux (One-liner, Universal `.pkg`, or Homebrew)

One-line shell installer (auto-detects Apple Silicon, Intel Mac, Linux `x86_64`/`aarch64`, and verifies SHA-256):

```sh
curl -fsSL https://github.com/mhdztr/smelt/releases/latest/download/install.sh | sh
```

- **macOS double-click installer**: download **`smelt-macos-universal.pkg`** (Apple Silicon + Intel) from [Releases](https://github.com/mhdztr/smelt/releases/latest). Because release installers are unsigned open-source binaries, right-click and choose **Open** on first launch if Gatekeeper prompts (or use the shell installer above).
- **Windows SmartScreen note**: the setup `.exe` is unsigned; click **More info -> Run anyway** if SmartScreen prompts, or use the PowerShell installer above.
- **Homebrew formula**: every release attaches a checksummed **`smelt.rb`** formula (`brew install ./smelt.rb`).

### pip / pipx / uv (Cross-Platform PyPI)

Install the prebuilt native Rust `smelt` binary from PyPI (`smelt-doc`, wheels for Linux, macOS Apple Silicon & Intel, and Windows):

```sh
pip install smelt-doc          # or: pipx install smelt-doc
uv tool install smelt-doc      # installs the `smelt` command
uvx --from smelt-doc smelt     # run without installing
```

See [docs/PYPI.md](docs/PYPI.md) for the Trusted Publishing and local wheel build runbook.

### Portable Archives (GitHub Releases)

Tagged `v*` releases also publish portable archives and installers on [Releases](https://github.com/mhdztr/smelt/releases/latest):

- `smelt-windows-x86_64-setup.exe` (Windows installer, auto-PATH, no admin)
- `smelt-x86_64-pc-windows-msvc.zip` (Windows portable)
- `smelt-macos-universal.pkg` (macOS Apple Silicon + Intel installer)
- `smelt-aarch64-apple-darwin.tar.gz` / `smelt-x86_64-apple-darwin.tar.gz` (macOS portable)
- `smelt-x86_64-unknown-linux-gnu.tar.gz` / `smelt-aarch64-unknown-linux-gnu.tar.gz` (Linux glibc)
- `smelt-x86_64-unknown-linux-musl.tar.gz` / `smelt-aarch64-unknown-linux-musl.tar.gz` (Linux static)
- `smelt-wasm-web-pkg.tar.gz` (WASM web package)
- `install.ps1`, `install.sh`, `smelt.rb`, `checksums.sha256`

Verify any downloaded archive with:

```sh
sha256sum -c checksums.sha256
```

### From Source (Cargo)

Requires Rust **1.85+** (2024 language edition) and a C compiler for the default vendored Lua filter feature:

```sh
cargo install --path crates/smelt-cli --locked
```

Build without Lua filter support:

```sh
cargo install --path crates/smelt-cli --no-default-features --locked
```

---

## Supported Formats

All 20 native converters ship directly inside the compiled binary. Optional external tools are detected by `smelt doctor` to handle legacy edge cases and are never required.

| Format | Read | Write | WASM | Engine |
| --- | --- | --- | --- | --- |
| Markdown (GFM / CommonMark) | yes | yes | yes | native (`comrak`) |
| HTML | yes | yes | yes | native (`scraper` / `html5ever`) |
| Plain text | yes | yes | yes | native |
| CSV / TSV | yes | yes | yes | native |
| JSON (IDM / table arrays) | yes | yes | yes | native (`serde_json`) |
| RTF | yes | yes | yes | native |
| LaTeX (`tex`) | yes | yes | yes | native (optional `pandoc` fallback) |
| man (troff) | yes | yes | yes | native (optional `groff` fallback) |
| Org-mode (`org`) | yes | yes | yes | native |
| reStructuredText (`rst`) | yes | yes | yes | native |
| AsciiDoc (`adoc`) | yes | yes | yes | native |
| DOCX | yes | yes | no | native (`zip` + WordprocessingML + `styles.xml`) |
| ODT | yes | yes | no | native (`zip` + OpenDocument XML) |
| XLSX | yes | yes | no | native (`zip` + SpreadsheetML, multi-sheet, `sharedStrings`) |
| ODS | yes | yes | no | native (`zip` + OpenDocument XML, multi-sheet) |
| PPTX | yes | yes | no | native (`zip` + PresentationML, themes/masters/layouts) |
| ODP | yes | yes | no | native (`zip` + OpenDocument XML, `styles.xml`) |
| EPUB | yes | yes | no | native (`zip` + strict XHTML 1.1) |
| PDF | yes | yes | no | native (`lopdf`, indirect `ToUnicode` CMaps, WinAnsi, multi-page, rayon) |
| Searchable PDF (OCR) | yes | yes | no | `lopdf` + `tesseract` CLI (optional) |
| MOBI / AZW | yes | yes | no | calibre `ebook-convert` (optional) |

Note: `csv` and `tsv` writers intentionally require a single table block and fail cleanly on multi-block documents. See [FORMATS.md](FORMATS.md) for magic-byte detection rules and documented lossy cases.

---

## Offline Browser Studio & WASM

`smelt ui` serves the Warm Studio Paper / Cast Iron interface strictly on `127.0.0.1` with drag-and-drop multi-file upload, automatic format detection, all 20 native formats, live sandboxed HTML preview, and copy/download actions.

The static `demo/` directory ships the same studio UI powered purely client-side by `smelt-wasm` (12 pure-Rust formats: `md`, `html`, `txt`, `csv`, `tsv`, `json`, `rtf`, `tex`, `man`, `org`, `rst`, `adoc`):

```sh
# Build the wasm package (requires wasm-pack)
wasm-pack build crates/smelt-wasm --target web --out-dir ../../demo/pkg --release

# Serve locally (ES modules require HTTP)
python3 -m http.server --directory demo 8000
```

---

## Automation, Config & JSON

```sh
# Machine-readable file inspection
smelt info README.md --json

# Semantic structural diff between two formats
smelt diff draft.md published.docx

# Transform documents with an embedded Lua 5.4 filter
smelt convert input.md -o output.html --filter examples/uppercase-headings.lua

# Watch recursively and mirror outputs with debouncing
smelt watch -r -o dist/ -t html docs/
```

Configuration lives in `~/.config/smelt/config.toml` on Linux/macOS and `%APPDATA%\smelt\config.toml` on Windows (TOML). Documented exit codes:

| Code | Meaning |
| --- | --- |
| `0` | Success |
| `1` | Conversion or runtime failure |
| `2` | Invalid CLI usage or arguments |
| `3` | Unsupported format or missing required engine |
| `4` | Missing input file or unreadable path |

---

## Documentation

| Document | Contents |
| --- | --- |
| [PLAN.md](PLAN.md) | Master roadmap, milestones M0-M5, risks |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Crate graph, IDM pipeline, worker pools, local UI |
| [DESIGN.md](DESIGN.md) | CLI and TUI UX spec: glyphs, colors, accessibility |
| [FORMATS.md](FORMATS.md) | Full format matrix, detection rules, lossy cases |
| [PERFORMANCE.md](PERFORMANCE.md) | Speed targets and performance guardrails |
| [docs/cli.md](docs/cli.md) | Full command reference and exit codes |
| [docs/idm-spec.md](docs/idm-spec.md) | Intermediate Document Model specification |
| [docs/PYPI.md](docs/PYPI.md) | PyPI (`smelt-doc`) publish and wheel build runbook |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Development workflow, checks, commit style |

---

## Development

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines, crate dependency boundaries, and commit style.

## License

MIT + No Capture License (MITNC-1.1) - see [LICENSE](LICENSE).
