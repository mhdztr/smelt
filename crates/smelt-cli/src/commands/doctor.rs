//! `smelt doctor`: report optional external engines found on PATH.
//! Always exits 0 (docs/cli.md); never runs on the convert path
//! (PERFORMANCE.md guardrail 1).

use crate::SmeltError;
use crate::engine::{ENGINES, probe};
use crate::ui::Theme;
use smelt_formats::pool::EnginePool;
use smelt_formats::{SofficePool, check_soffice_preconditions};

/// Name column width from DESIGN.md's normative sample (`soffice` padded
/// so every path starts in the same column).
const NAME_WIDTH: usize = 14;

pub fn run(theme: &Theme) -> Result<(), SmeltError> {
    for name in ENGINES {
        let engine = probe(name);
        let (found, detail) = match (&engine.path, &engine.version) {
            // Found: path, optionally with the --version banner. Paths are
            // secondary info (DESIGN.md color rules): dim.
            (Some(path), Some(version)) => {
                (true, theme.dim(&format!("{} ({version})", path.display())))
            }
            (Some(path), None) => (true, theme.dim(&path.display().to_string())),
            (None, _) => (false, "not found (optional)".to_string()),
        };
        println!("{}", row(theme, found, engine.name, &detail));
    }

    // Pool preconditions (M1)
    let pre = check_soffice_preconditions();
    let pool = SofficePool::new();
    let health = pool.health();
    let (pool_ok, pool_detail) = match health {
        Ok(h) => {
            if h.ok {
                (true, theme.dim(&format!("{} workers ready", h.workers)))
            } else {
                let msg = h.message.unwrap_or_else(|| "no workers".to_string());
                (false, msg)
            }
        }
        Err(e) => (false, format!("error: {e}")),
    };
    println!("{}", row(theme, pool_ok, "soffice-pool", &pool_detail));
    if !pre.ok && pool_ok {
        // shouldn't happen
    }

    println!();
    println!(
        "native converters require no external engines; optional tools accelerate legacy formats."
    );
    Ok(())
}

/// One doctor row. The mark goes through `Theme::ok`/`Theme::fail`
/// (DESIGN.md: success green `✓`, failure red `✗`); the mark is padded to
/// `theme.mark_width()` so the name column starts at the same offset in
/// both glyph modes (the ASCII fallbacks `[ok]` and `[fail]` differ in
/// length); the name is padded to `NAME_WIDTH`; `detail` arrives already
/// styled by the caller.
fn row(theme: &Theme, found: bool, name: &str, detail: &str) -> String {
    let mark = if found { theme.ok("") } else { theme.fail("") };
    // Measure the mark before styling: with color on, `mark` contains ANSI
    // escapes, so counting its chars saturated the pad to zero and the ASCII
    // fallbacks lost their alignment. The visible mark is the raw glyph plus
    // its trailing space.
    let visible = if found {
        theme.ok_mark()
    } else {
        theme.fail_mark()
    };
    let pad = theme
        .mark_width()
        .saturating_sub(visible.chars().count() + 1);
    let spacing = " ".repeat(pad);
    format!(
        "{mark}{spacing}{name:name_width$}{detail}",
        name_width = NAME_WIDTH
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(color: bool, unicode: bool) -> Theme {
        Theme { color, unicode }
    }

    #[test]
    fn row_layout_matches_docs_sample() {
        // docs/cli.md: `✓ soffice       /usr/bin/soffice (LibreOffice 26.8.1.1)`
        let t = theme(false, true);
        // mark `✓ ` (2 cols) + pad 0 + name padded 14.
        assert_eq!(
            row(
                &t,
                true,
                "soffice",
                "/usr/bin/soffice (LibreOffice 26.8.1.1)"
            ),
            "✓ soffice       /usr/bin/soffice (LibreOffice 26.8.1.1)"
        );
        // docs/cli.md: `✗ pandoc        not found (optional)`
        assert_eq!(
            row(&t, false, "pandoc", "not found (optional)"),
            "✗ pandoc        not found (optional)"
        );
    }

    #[test]
    fn row_marks_are_colored_through_theme() {
        // DESIGN.md: success green, failure red -- only when color is on.
        let on = theme(true, true);
        let green = row(&on, true, "soffice", "/usr/bin/soffice");
        let red = row(&on, false, "pandoc", "not found (optional)");
        assert!(green.contains("\u{1b}[32m"), "green mark: {green:?}");
        assert!(red.contains("\u{1b}[31m"), "red mark: {red:?}");

        let off = theme(false, true);
        assert!(!row(&off, true, "soffice", "/x").contains('\u{1b}'));
        assert!(!row(&off, false, "pandoc", "not found (optional)").contains('\u{1b}'));
    }

    #[test]
    fn row_ascii_fallback() {
        // ASCII marks differ in length (`[ok]` vs `[fail]`); both must be
        // padded to the same column so the detail text lines up.
        let t = theme(false, false);
        assert_eq!(
            row(&t, true, "tesseract", "/usr/bin/tesseract"),
            "[ok]   tesseract     /usr/bin/tesseract"
        );
        assert_eq!(
            row(&t, false, "pandoc", "not found (optional)"),
            "[fail] pandoc        not found (optional)"
        );
    }

    #[test]
    fn row_ascii_fallback_with_color_aligns() {
        // Regression: padding was computed from `theme.ok("")`/`fail("")`,
        // whose char count includes ANSI escapes when color is on, so the
        // pad saturated to zero and `[ok]`/`[fail]` put the name column at
        // different offsets on a colored ASCII terminal.
        let t = theme(true, false);
        let ok = row(&t, true, "tesseract", "/usr/bin/tesseract");
        let fail = row(&t, false, "pandoc", "not found (optional)");
        assert!(ok.contains("\u{1b}"), "color is on: {ok:?}");
        assert!(fail.contains("\u{1b}"), "color is on: {fail:?}");
        let name_col = |s: &str| s.find("tesseract").or_else(|| s.find("pandoc")).unwrap();
        assert_eq!(
            name_col(&ok),
            name_col(&fail),
            "name column misaligned with color on: {ok:?} / {fail:?}"
        );
        let detail_col = |s: &str| {
            if let Some(i) = s.find("/usr/bin/tesseract") {
                i
            } else {
                s.find("not found").unwrap()
            }
        };
        assert_eq!(
            detail_col(&ok),
            detail_col(&fail),
            "detail column misaligned with color on: {ok:?} / {fail:?}"
        );
    }

    #[test]
    fn row_ascii_detail_columns_align() {
        // Regression: before the mark-column pad, `[ok]` (5) and `[fail]`
        // (7) put the name/detail at different offsets. Both rows must now
        // place the name at the same byte offset.
        let t = theme(false, false);
        let ok = row(&t, true, "tesseract", "/usr/bin/tesseract");
        let fail = row(&t, false, "pandoc", "not found (optional)");
        let name_col = |s: &str| s.find("tesseract").or_else(|| s.find("pandoc")).unwrap();
        assert_eq!(name_col(&ok), name_col(&fail), "name column misaligned");
        let detail_col = |s: &str| {
            if let Some(i) = s.find("/usr/bin/tesseract") {
                i
            } else {
                s.find("not found").unwrap()
            }
        };
        assert_eq!(
            detail_col(&ok),
            detail_col(&fail),
            "detail column misaligned"
        );
    }
}
