# smelt demo (static, browser-side conversion)

This demo uses `smelt-wasm` to convert documents entirely in the browser using
the same Warm Studio Paper / Cast Iron Crucible studio UI shipped by `smelt ui`.
There is **no backend conversion server** and **no remote domain hosting**.

## Build the WASM package

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-pack
wasm-pack build crates/smelt-wasm --target web --out-dir ../../demo/pkg --release
```

## Run locally

Most browsers block ES module loading from `file://`. Serve the `demo/`
directory with any static file server (conversion still happens client-side):

```sh
python3 -m http.server --directory demo 8000
```

Then open http://localhost:8000

## Notes

- Supported formats come from `supported_formats()` in `smelt-wasm`.
- The default pure-Rust wasm build supports 12 formats: `md`, `html`, `txt`,
  `csv`, `tsv`, `json`, `rtf`, `tex`, `man`, `org`, `rst`, and `adoc`.
- Native binary formats (DOCX, ODT, XLSX, ODS, PPTX, ODP, EPUB, PDF) and
  optional external engines are available in the CLI, TUI, and `smelt ui`.
