# DESIGN.md -- CLI UX and document style spec

This is the spec of record for how `smelt` looks and behaves on a terminal
and how this repository's documents are written. UI code lives in
`crates/smelt-cli/src/ui.rs` (a `Theme` struct); call sites never apply
color unconditionally.

## Doc style rules (this repository)

1. **No emojis in any file**: code, docs, commit messages, packaging files,
   completions, help text. Not one. The rationale: output must be safe in
   every terminal, pipe, and package page, and emoji are noise in a tool whose
   job is precise text.
2. **No em dashes (U+2014)**: use `-`, `--`, `:`, or `·`.
3. The CLI sanctioned non-ASCII glyphs are `✓`, `✗`, `▪`, `»`, `─` and
   box-drawing characters (`│ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼`). The interactive Crucible
   TUI additionally uses geometric half-blocks (`█ ▀ ▄ ▌ ▐ ▗ ▟ ▙ ▖ ▝ ▜ ▛ ▓ ▒ ░`),
   heavy/flow arrows (`┃ ━ ╸ ▶ ⟶ ↗ ⏎ ▸ ●`), and subtle mood glyphs (`° ~ ✦ ⠁ ⠂ ◠ ×`).
   Non-unicode terminals and `SMELT_ASCII=1` automatically fall back to pure
   7-bit ASCII.
4. Everything else is plain ASCII.

## Interactive TUI (`smelt` on TTY / `smelt tui`)

- Minimalist floating centered stage: zero outer boxes, generous breathing room.
- Sculpted complete 3-line `SMELT` wordmark painted in a copper -> amber -> gold
  gradient alongside the living Crucible sprite (blinks, glances toward the
  active target format, pours on melt, smiles on cast) and an italic mood line.
- Live `web [w] ↗` toggle in the top-right starts/stops the local `127.0.0.1`
  browser studio and flips to `● web :PORT [w] ↗`.
- Respects `NO_COLOR`, `--color=never`, `SMELT_ASCII=1`, and
  `SMELT_REDUCE_MOTION=1`.

## Ponytail engineering principles

All code and documentation adhere strictly to the Ponytail philosophy
(`.agent/skills/cleancode-ponytail/ponytail`):
- **Lazy senior developer default**: solve the problem with the least new code.
- **YAGNI**: skip unused options, wrappers, and premature abstractions.
- **Standard library and project-native idioms first**: one clean line beats 50 lines.
- **Shortest working diff**: map callers before writing; fix root causes; never break callers.
- **Debt tagging**: any intentional shortcut must be documented in comments:
  `// shortcut: <limit>, <trigger>` for collection by `ponytail-debt`.
- **End-of-change summary**: every prompt response delivering code must state
  what was skipped and any remaining risks.

## CLI-first and Localhost GUI UX

`smelt` is built for the terminal first and foremost. There are no hosted
web domains or remote web servers.

For users who cannot use or prefer not to use the terminal:
- The CLI provides an optional command (`smelt ui` / `--gui`) that launches a
  lightweight graphical interface.
- **Zero domain / hosting requirement**: strictly binds to `127.0.0.1` (`localhost`).
- Automatically opens the default web browser.
- Operates entirely offline and client-side (via `smelt-wasm` or embedded assets).
- Terminal output remains clean and minimal:
  ```
  smelt ui: serving local GUI on http://127.0.0.1:8000 (Ctrl+C to quit)
  ```

### Local GUI & Web Frontend Design Standards

Any frontend implementation (the WASM demo in `demo/` or the planned `smelt ui`)
must strictly adhere to the skills in `.agent/skills/`:
- **Anti-AI Slop ([`.agent/skills/frontend-design.md`](file:///home/pinefeast/Projects/smelt/.agent/skills/frontend-design.md))**:
  - No generic AI tropes: no cyan/purple neon gradient text, no glassmorphism abuse, no repetitive card grids with generic icons, no modals when inline flows work.
  - Perceptually uniform OKLCH palettes: tint neutrals toward the brand hue; avoid pure `#000` and `#fff`.
  - Intentional typography: modular scale using `clamp()`, clear visual hierarchy, distinctive typefaces over overused defaults (avoid Inter, Roboto, Arial).
- **Anti-Slop Structure ([`.agent/skills/design-taste-frontend/`](file:///home/pinefeast/Projects/smelt/.agent/skills/design-taste-frontend/))**:
  - figma.com and x.ai bar: clean copy, one section per screen, equal left/right content edges.
  - Real product UI renders rather than generic illustrations or empty containers.
  - Quiet micro-interactions (subtle 2px hover lifts, gentle button press steps).
- **Fluid Motion & Interaction ([`.agent/skills/design-kowalski/`](file:///home/pinefeast/Projects/smelt/.agent/skills/design-kowalski/))**:
  - Apple-grade fluid physical motion: natural deceleration (exponential / ease-out curves), never bouncy or elastic.
  - Strict performance: animate `transform` and `opacity` only; never animate layout properties (`width`, `height`, `padding`, `margin`).
  - Choreographed transitions: clear lead and follow timing; respect `prefers-reduced-motion`.
  - Responsive ergonomics: touch targets >= 44x44px, safe area insets on mobile.
- **Workflows ([`.agent/workflows/`](file:///home/pinefeast/Projects/smelt/.agent/workflows/))**:
  - Use `audit.md`, `polish.md`, and `harden.md` to review accessibility, performance, and responsive integrity.

## Glyph table

| Meaning | Unicode | ASCII fallback |
| --- | --- | --- |
| success / found / ok | `✓` | `[ok]` |
| failure / missing / fail | `✗` | `[fail]` |
| bullet | `▪` | `*` |
| separator (list-ish) | `»` | `>` |
| horizontal rule / line | `─` | `-` |
| box corners/edges | `┌ ┐ └ ┘ │` | `+`, `-`, `\|` |

Unicode mode (`ui::unicode_mode()`) requires ALL of:

- stdout or stderr is a terminal (`std::io::IsTerminal`),
- `TERM` is not `linux` (the Linux console has poor Unicode coverage),
- the first defined of `LC_ALL`, `LC_CTYPE`, `LANG` contains `utf-8`/`utf8`
  (case-insensitive),
- `SMELT_ASCII` is unset (setting `SMELT_ASCII=1` forces ASCII).

`--color=always` does **not** force unicode; `--color` controls color only.

## Color

- Library: owo-colors, applied only through `Theme { color: bool, unicode: bool }`.
- Precedence, highest first: `--color=never` > `NO_COLOR` (any value,
  including empty) > `--color=always` > TTY autodetect.
- `CLICOLOR_FORCE` is **not** supported (documented in docs/cli.md).
- Styling: **filenames bold**, secondary info dim (sizes, timings, evidence,
  paths in the doctor table). Success green `✓`, failure red `✗`.

## Human units

- Bytes: `B`, `KB`, `MB`, `GB` -- decimal (1 KB = 1000 B), integers below
  1 KB, one decimal place for KB and up. Examples: `512 B`, `3.1 KB`,
  `2.1 MB`.
- Durations: `120 ms` below one second, then `1.4 s`, `2 m 05 s`.

## Output samples (normative)

Single-file success, printed to stderr unless `-q` (dim trailing detail):

```
a.md -> a.html (3.1 KB, 4 ms)
```

Errors: one line, actionable, prefixed `✗` / `[fail]`, never a Debug dump:

```
✗ no native writer for pdf in v0; run 'smelt doctor' for available engines
✗ failed: soffice pool: no workers. run 'smelt doctor'
✗ no such file: /nonexistent.md
```

Batch summary box (end of every directory run):

```
┌───────────────────────────────┐
│ converted   12 files          │
│ ok         11                 │
│ failed      1                 │
│ elapsed     1.4 s             │
└───────────────────────────────┘
```

Alignment: label column left-aligned and padded to the widest label;
values left-aligned in the value column; box padded to content width.
ASCII fallback uses `-`, `|`, `+` in the same layout.

`smelt doctor` table (aligned columns, dim paths, optional-engine misses as
`✗ ... (optional)` so they never read as errors; the version banner is
whatever the engine reports):

```
✓ soffice       /usr/bin/soffice (<version banner>)
✓ tesseract     /usr/bin/tesseract (<version banner>)
✗ pandoc        not found (optional)

smelt M0 uses no external engines; these are reported for future milestones.
```

`smelt info` human output:

```
path      README.md
format    Markdown (guessed: extension .md)
size      3.4 KB
lines     120
words     640
bytes     3481
```

`smelt info --json` prints one JSON object:
`{"path","format","confidence","evidence","size_bytes","lines","words","bytes"}`
with `null` for fields that do not apply.

## Progress policy

- TTY stderr: `indicatif::MultiProgress` with one bar per file; each bar's
  message is `converting <name>`.
- Non-TTY stderr (pipes, logs): plain lines,
  `converting a.md -> a.html ... ok (4 ms)` / `... failed (reason)`. Plain
  lines are also used under `--color=never`.
- `-q` suppresses progress and success lines; errors always print.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | success |
| 1 | partial failure (batch: at least one ok, at least one failed); also input read errors other than "not found" (e.g. permission denied) |
| 2 | usage error (bad flags, missing `-t` where required, output path equals input path -- including a hardlink alias on Unix) |
| 3 | unsupported conversion (no reader/writer for a format) |
| 4 | missing input path |

Implementation: `main` returns `ExitCode` derived from a `SmeltError`
carrying the code; user input never triggers a panic.

## Pipes

A closed reader (for example `smelt doctor | head -1`) must not produce a
panic dump or a broken-pipe message. The process restores the default
`SIGPIPE` disposition at startup (`main::restore_sigpipe_default`), so it
dies quietly on the signal like `cat` or `grep`. Output is written with
`println!`/`eprintln!` and is never routed through a custom error path on
`EPIPE`.
