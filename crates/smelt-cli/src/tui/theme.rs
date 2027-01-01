//! Cast-iron and molten-amber color theme for the minimalist `smelt` TUI.
//!
//! Colors are placed intentionally on important parts: molten copper-to-gold
//! gradient on the sculpted `SMELT` wordmark, warm ember on the active focus
//! rail, target ingot block, and Melt trigger, verdigris on cast success and
//! live web indicator, coral on errors, and quiet warm pewter everywhere else.
//! Supports `NO_COLOR`, `--color=never`, and `SMELT_ASCII=1`.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

pub const INK_BRIGHT: (u8, u8, u8) = (0xf4, 0xec, 0xe1);
pub const INK_BODY: (u8, u8, u8) = (0xc7, 0xbd, 0xb0);
pub const INK_MUTED: (u8, u8, u8) = (0x85, 0x7a, 0x6f);
pub const INK_DIM: (u8, u8, u8) = (0x4b, 0x43, 0x3d);

pub const IRON_BODY: (u8, u8, u8) = (0xb8, 0xb0, 0xa8);
pub const COPPER: (u8, u8, u8) = (0xd9, 0x62, 0x26);
pub const AMBER: (u8, u8, u8) = (0xf0, 0x9a, 0x36);
pub const GOLD: (u8, u8, u8) = (0xff, 0xd1, 0x66);
pub const VERDIGRIS: (u8, u8, u8) = (0x5c, 0xd6, 0x9a);
pub const CORAL: (u8, u8, u8) = (0xf0, 0x65, 0x65);
pub const CHILL: (u8, u8, u8) = (0x7f, 0x9b, 0xb8);
pub const INK_ON_ACCENT: (u8, u8, u8) = (0x18, 0x13, 0x0f);

pub const fn rgb(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Linear RGB interpolation between two colors (`t` clamped to `0.0..=1.0`).
pub fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

/// Sample the signature copper -> molten amber -> gold ramp (`t` in `0.0..=1.0`).
pub fn molten_ramp(t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        lerp_rgb(COPPER, AMBER, t * 2.0)
    } else {
        lerp_rgb(AMBER, GOLD, (t - 0.5) * 2.0)
    }
}

/// Palette bound to `(color, unicode)` terminal capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub color: bool,
    pub unicode: bool,
}

impl Palette {
    pub const fn new(color: bool, unicode: bool) -> Self {
        Self { color, unicode }
    }

    pub const fn glyphs(self) -> Glyphs {
        if self.unicode {
            Glyphs::UNICODE
        } else {
            Glyphs::ASCII
        }
    }

    pub fn fg(self, c: (u8, u8, u8)) -> Style {
        if self.color {
            Style::default().fg(rgb(c))
        } else {
            Style::default()
        }
    }

    pub fn bright_bold(self) -> Style {
        let s = Style::default().add_modifier(Modifier::BOLD);
        if self.color {
            s.fg(rgb(INK_BRIGHT))
        } else {
            s
        }
    }

    pub fn body(self) -> Style {
        self.fg(INK_BODY)
    }

    pub fn muted(self) -> Style {
        self.fg(INK_MUTED)
    }

    pub fn dim(self) -> Style {
        self.fg(INK_DIM)
    }

    pub fn amber(self) -> Style {
        self.fg(AMBER)
    }

    pub fn amber_bold(self) -> Style {
        let s = Style::default().add_modifier(Modifier::BOLD);
        if self.color { s.fg(rgb(AMBER)) } else { s }
    }

    pub fn gold_bold(self) -> Style {
        let s = Style::default().add_modifier(Modifier::BOLD);
        if self.color { s.fg(rgb(GOLD)) } else { s }
    }

    pub fn verdigris(self) -> Style {
        self.fg(VERDIGRIS)
    }

    pub fn verdigris_bold(self) -> Style {
        let s = Style::default().add_modifier(Modifier::BOLD);
        if self.color { s.fg(rgb(VERDIGRIS)) } else { s }
    }

    pub fn coral(self) -> Style {
        self.fg(CORAL)
    }

    pub fn italic(self, c: (u8, u8, u8)) -> Style {
        let s = Style::default().add_modifier(Modifier::ITALIC);
        if self.color { s.fg(rgb(c)) } else { s }
    }

    /// Solid inverted target format stamp or primary Melt trigger button.
    pub fn stamp_active(self) -> Style {
        if self.color {
            Style::default()
                .bg(rgb(AMBER))
                .fg(rgb(INK_ON_ACCENT))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .add_modifier(Modifier::REVERSED)
                .add_modifier(Modifier::BOLD)
        }
    }

    /// Subtle inverted button used in done state (`MORE`).
    pub fn stamp_done(self) -> Style {
        if self.color {
            Style::default()
                .bg(rgb(VERDIGRIS))
                .fg(rgb(INK_ON_ACCENT))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .add_modifier(Modifier::REVERSED)
                .add_modifier(Modifier::BOLD)
        }
    }

    /// Paint a single line across the horizontal copper -> amber -> gold ramp.
    pub fn gradient_spans(self, text: &str, bold: bool) -> Vec<Span<'static>> {
        let chars: Vec<char> = text.chars().collect();
        if !self.color || chars.is_empty() {
            let mut style = Style::default();
            if bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            return vec![Span::styled(text.to_string(), style)];
        }
        let denom = (chars.len().saturating_sub(1)).max(1) as f32;
        chars
            .into_iter()
            .enumerate()
            .map(|(i, ch)| {
                let mut style = Style::default().fg(rgb(molten_ramp(i as f32 / denom)));
                if bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                Span::styled(ch.to_string(), style)
            })
            .collect()
    }
}

/// Complete Unicode vs pure 7-bit ASCII glyph table for the TUI.
/// Zero pictographic emojis and zero em dashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyphs {
    pub rail: &'static str,
    pub arrow_heavy: &'static str,
    pub arrow_thin: &'static str,
    pub arrow_to: &'static str,
    pub rule: char,
    pub bar_fill: char,
    pub bar_head: char,
    pub bar_empty: char,
    pub ok: &'static str,
    pub fail: &'static str,
    pub selected: &'static str,
    pub dir: &'static str,
    pub dot: &'static str,
    pub web_arrow: &'static str,
    pub enter: &'static str,
    pub cap_left: &'static str,
    pub cap_right: &'static str,
    pub block_pad: &'static str,
    pub sep: &'static str,
}

impl Glyphs {
    pub const UNICODE: Self = Self {
        rail: "┃",
        arrow_heavy: "━━━▶",
        arrow_thin: "───▶",
        arrow_to: "⟶",
        rule: '─',
        bar_fill: '━',
        bar_head: '╸',
        bar_empty: '─',
        ok: "✓",
        fail: "✗",
        selected: "▪",
        dir: "▸",
        dot: "●",
        web_arrow: "↗",
        enter: "⏎",
        cap_left: "▐",
        cap_right: "▌",
        block_pad: "█",
        sep: "·",
    };

    pub const ASCII: Self = Self {
        rail: "|",
        arrow_heavy: "===>",
        arrow_thin: "--->",
        arrow_to: "->",
        rule: '-',
        bar_fill: '=',
        bar_head: '>',
        bar_empty: '-',
        ok: "[ok]",
        fail: "[fail]",
        selected: "*",
        dir: ">",
        dot: "*",
        web_arrow: "^",
        enter: "RET",
        cap_left: "[",
        cap_right: "]",
        block_pad: " ",
        sep: ".",
    };
}
