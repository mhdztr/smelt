# smelt

[![CI](https://github.com/mhdztr/smelt/actions/workflows/ci.yml/badge.svg)](https://github.com/mhdztr/smelt/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/github/license/mhdztr/smelt)](LICENSE)
![Rust 2024 edition](https://img.shields.io/badge/rust-2024%20edition-orange?logo=rust&logoColor=white)
![Version: 2.0.0](https://img.shields.io/badge/version-2.0.0-blue)

**Melt any document into any other.**

`smelt` is a fast, local-first document converter built in Rust. Every input is
parsed into a normalized Intermediate Document Model (IDM) and written out to
any supported target format, turning N x M format pairs into N + M native
converters with no required Python, Node, or external office suite runtime.

## Contents

- [Interfaces](#interfaces)
- [Supported Formats](#supported-formats)
- [Key Capabilities](#key-capabilities)
- [Install](#install)
- [Quickstart](#quickstart)
- [Local Browser Studio & WASM Demo](#local-browser-studio--wasm-demo)
- [Documentation](#documentation)
- [Contributing](#contributing)
- [License](#license)

## Interfaces

Use the interface that fits your task. All three run completely offline on your
machine with zero telemetry and zero remote servers.

| Interface | Command | Best for |
| --- | --- | --- |
| **CLI** | `smelt convert`, `info`, `diff`, `watch`, `ocr` | Scripting, pipelines, stdin/stdout, CI, parallel batches |
| **TUI** | `smelt` (on a TTY) or `smelt tui [DIR]` | Interactive browsing, multi-select batching, preview, live `web [w]` toggle |
| **Local Browser Studio** | `smelt ui` | Drag-and-drop conversion on `127.0.0.1` with live HTML preview and copy/download |

## Supported Formats

Twenty native converters ship directly inside the compiled binary. Optional
external tools are detected on `PATH` by `smelt doctor` to accelerate legacy
edge cases, never required.

| Format | Read | Write | Engine |
| --- | --- | --- | --- |
| Markdown (GFM / CommonMark) | yes | yes | native (`comrak`) |
| HTML | yes | yes | native (`scraper` / `html5ever`) |
| Plain text | yes | yes | native |
| CSV / TSV | yes | yes | native |
| JSON (IDM / table arrays) | yes | yes | native (`serde_json`) |
| DOCX / ODT | yes | yes | native (`zip` + XML) |
| XLSX / ODS | yes | yes | native (`zip` + XML, multi-sheet, `sharedStrings`) |
| PPTX / ODP | yes | yes | native (`zip` + XML, multi-slide) |
| EPUB | yes | yes | native (`zip` + XHTML) |
| PDF | yes | yes | native (`lopdf`, multi-page pagination, stream/CMap decode, rayon) |
| RTF | yes | yes | native |
| LaTeX / man (troff) | yes | yes | native (optional pandoc/groff fallback) |
| Org-mode / reStructuredText / AsciiDoc | yes | yes | native |
| Searchable PDF | yes | yes | `lopdf` + `tesseract` CLI (optional) |
| MOBI / AZW | yes | yes | calibre `ebook-convert` (optional) |

See [FORMATS.md](FORMATS.md) for magic-byte detection rules and documented
lossy cases.

## Key Capabilities

- **N + M IDM pipeline**: roundtrip-tested on `Document` AST values instead of
  raw text snapshots.
- **Structural fidelity scoring (`--fidelity`)**: re-parses the written target
  and reports preservation percentage plus any lost constructs.
- **Semantic LCS diff (`smelt diff`)**: compares normalized document ASTs using
  Longest Common Subsequence matching across blocks and metadata.
- **Event-driven watching (`smelt watch -r -o`)**: OS notifications via `notify`
  with 150 ms debouncing and infinite-loop protection.
- **Lazy Lua IDM filters (`--filter`)**: embedded Lua 5.4 (`mlua`, vendored)
  initialized only when `--filter` is passed so normal CLI startup stays fast.
  See [examples/uppercase-headings.lua](examples/uppercase-headings.lua).
- **Searchable PDF OCR (`smelt ocr -t pdf`)**: injects an invisible `3 Tr`
  text layer onto scanned PDFs via `lopdf` when `tesseract` is installed.
- **Warm LibreOffice worker pool**: bounded queue with isolated per-worker
  `UserInstallation` profiles shared across parallel batch conversions.
- **Content-hash caching & predictable exit codes**: SHA-256 keyed cache,
  documented exit codes (`0`/`1`/`2`/`3`/`4`), `NO_COLOR`, `SMELT_ASCII=1`,
  and `SMELT_REDUCE_MOTION=1` support.

## Install

### PyPI (`smelt-doc`)

Prebuilt binary wheels are packaged via `maturin` (`bindings = "bin"`) under
the PyPI package name **`smelt-doc`**, which installs the `smelt` executable
directly onto your `PATH`:

```sh
uv tool install smelt-doc
# or
pipx install smelt-doc
# or
pip install smelt-doc
```

See [docs/PYPI.md](docs/PYPI.md) for the Trusted Publishing and local wheel
build runbook.

### From source (Rust)

Requires a stable Rust toolchain (2024 edition) and a C compiler for the
default vendored Lua filter feature:

```sh
git clone https://github.com/mhdztr/smelt
cd smelt
cargo build --release
cargo install --path crates/smelt-cli
```

To build without Lua filter support:

```sh
cargo install --path crates/smelt-cli --no-default-features
```

### GitHub Release artifacts

Tagged `v*` releases publish:

- `smelt-x86_64-unknown-linux-gnu.tar.gz`
- `smelt-aarch64-unknown-linux-gnu.tar.gz`
- `smelt-x86_64-unknown-linux-musl.tar.gz`
- `smelt-aarch64-unknown-linux-musl.tar.gz`
- `smelt-wasm-web-pkg.tar.gz`

Extract the archive and place the `smelt` binary on your `PATH`.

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

Common extras after installation:

```sh
# Open the interactive TUI in the current folder
smelt

# Launch the offline browser studio on http://127.0.0.1:8000
smelt ui

# Report roundtrip structural fidelity
smelt convert README.md -t html -o README.html --fidelity

# Transform the document AST with a Lua filter
smelt convert README.md -t html -o - --filter examples/uppercase-headings.lua

# Watch a directory recursively and mirror outputs
smelt watch -r -o out/ -t html docs/
```

## Local Browser Studio & WASM Demo

`smelt ui` serves the offline Warm Studio Paper / Cast Iron studio strictly on
`127.0.0.1` with drag-and-drop multi-file upload, automatic format detection,
all 20 native formats, live sandboxed HTML preview, and copy/download actions.

The static `demo/` directory ships the exact same studio UI powered purely
client-side by `smelt-wasm` (`md`, `html`, `txt`, `csv`, `tsv`, `json`, `rtf`,
`tex`, `man`, `org`, `rst`, `adoc`):

```sh
# Build the wasm package (requires wasm-pack)
wasm-pack build crates/smelt-wasm --target web --out-dir ../../demo/pkg --release

# Serve locally (ES modules require HTTP)
python3 -m http.server --directory demo 8000
```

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

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Keep changes minimal and strictly
scoped, sync docs alongside behavior changes, and verify with:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

MIT. See [LICENSE](LICENSE).
