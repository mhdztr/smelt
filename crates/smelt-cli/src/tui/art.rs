//! Sculpted 3-line `SMELT` wordmark and living Crucible character art.
//!
//! Every wordmark line has uniform display width so the letters are never
//! clipped, misaligned, or cut off. Pure Unicode geometric blocks with a
//! crisp 7-bit ASCII fallback (`SMELT_ASCII=1`). Zero emojis, zero em dashes.

use ratatui::text::{Line, Span};

use crate::tui::theme::{self, Palette};

/// Complete, uncut 3-line `SMELT` wordmark (uniform 21 columns wide).
pub const WORDMARK_UNICODE: [&str; 3] = [
    "█▀▀ █▄ ▄█ █▀▀ █   ▀█▀",
    "▀▀█ █ ▀ █ █▀▀ █    █ ",
    "▀▀▀ ▀   ▀ ▀▀▀ ▀▀▀  ▀ ",
];

/// Complete 3-line pure 7-bit ASCII `SMELT` wordmark (uniform 23 columns wide).
pub const WORDMARK_ASCII: [&str; 3] = [
    " ___ _____ ___ _   ___ ",
    "|_ -|     | -_| |_|_ _|",
    "|___|_|_|_|___|___| |_|",
];

/// Compact 1-line wordmark for narrow terminals (< 42 cols).
pub const WORDMARK_COMPACT: &str = "S M E L T";

/// Emotional pose for the living Crucible sprite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrucibleMood {
    Idle,
    Blink,
    GlanceRight,
    BatchReady,
    Pouring,
    Cast,
    Error,
}

/// Steam / spark frames above the Crucible pot (9 display cols each).
const STEAM_UNICODE: [&str; 4] = [
    "   · ° ~ ",
    "  °  ~ · ",
    "   ~ · ° ",
    "  · ~  ° ",
];
const SPARK_UNICODE: [&str; 4] = [
    "  ✦ ° ⠁  ",
    "  ° ✦ ⠂  ",
    "  ⠁ ° ✦  ",
    "  ⠂ ✦ °  ",
];
const CAST_UNICODE: [&str; 2] = ["  ✦   ✦  ", "    ✦    "];
const STEAM_ASCII: [&str; 4] = ["   . o ~ ", "  o  ~ . ", "   ~ . o ", "  . ~  o "];
const SPARK_ASCII: [&str; 4] = ["  * o '  ", "  o * .  ", "  ' o *  ", "  . * o  "];
const CAST_ASCII: [&str; 2] = ["  *   *  ", "    *    "];

/// Return the 3-line wordmark matching Unicode capability.
pub const fn wordmark(unicode: bool) -> &'static [&'static str; 3] {
    if unicode {
        &WORDMARK_UNICODE
    } else {
        &WORDMARK_ASCII
    }
}

/// Render the sculpted 3-line wordmark with a copper -> amber -> gold gradient.
pub fn wordmark_lines(palette: Palette, compact: bool) -> Vec<Line<'static>> {
    if compact {
        return vec![Line::from(palette.gradient_spans(WORDMARK_COMPACT, true))];
    }
    wordmark(palette.unicode)
        .iter()
        .map(|row| Line::from(palette.gradient_spans(row, true)))
        .collect()
}

/// Render the 5-line living Crucible sprite (9 columns wide every line).
pub fn crucible_lines(mood: CrucibleMood, frame: usize, palette: Palette) -> Vec<Line<'static>> {
    let steam_line = match mood {
        CrucibleMood::Idle | CrucibleMood::Blink | CrucibleMood::GlanceRight => {
            if palette.unicode {
                STEAM_UNICODE[frame % STEAM_UNICODE.len()]
            } else {
                STEAM_ASCII[frame % STEAM_ASCII.len()]
            }
        }
        CrucibleMood::BatchReady => {
            if palette.unicode {
                SPARK_UNICODE[frame % 2]
            } else {
                SPARK_ASCII[frame % 2]
            }
        }
        CrucibleMood::Pouring => {
            if palette.unicode {
                SPARK_UNICODE[frame % SPARK_UNICODE.len()]
            } else {
                SPARK_ASCII[frame % SPARK_ASCII.len()]
            }
        }
        CrucibleMood::Cast => {
            if palette.unicode {
                CAST_UNICODE[frame % CAST_UNICODE.len()]
            } else {
                CAST_ASCII[frame % CAST_ASCII.len()]
            }
        }
        CrucibleMood::Error => "         ",
    };

    let (rim_color, body_color, steam_color) = match mood {
        CrucibleMood::Cast => (theme::VERDIGRIS, theme::IRON_BODY, theme::VERDIGRIS),
        CrucibleMood::Error => (theme::CHILL, theme::CHILL, theme::CORAL),
        CrucibleMood::Pouring => (theme::GOLD, theme::IRON_BODY, theme::GOLD),
        CrucibleMood::BatchReady => (theme::GOLD, theme::IRON_BODY, theme::AMBER),
        _ => (theme::AMBER, theme::IRON_BODY, theme::INK_MUTED),
    };

    let (rim, eyes, base, feet) = if palette.unicode {
        let rim = match mood {
            CrucibleMood::Pouring => " ▗▟███▙▖ ",
            CrucibleMood::Cast => " ▗▟▒▒▒▙▖ ",
            CrucibleMood::BatchReady => {
                if frame.is_multiple_of(2) {
                    " ▗▟█▓█▙▖ "
                } else {
                    " ▗▟▓█▓▙▖ "
                }
            }
            CrucibleMood::Error => " ▗▟░░░▙▖ ",
            _ => {
                if frame.is_multiple_of(2) {
                    " ▗▟▓█▓▙▖ "
                } else {
                    " ▗▟█▓█▙▖ "
                }
            }
        };
        let eyes = match mood {
            CrucibleMood::Idle => ("▜█ ", "▀ ▀", " █▛"),
            CrucibleMood::Blink => ("▜█ ", "─ ─", " █▛"),
            CrucibleMood::GlanceRight => ("▜█  ", "▪ ▪", "█▛"),
            CrucibleMood::BatchReady => ("▜█ ", "▪ ▪", " █▛"),
            CrucibleMood::Pouring => ("▜█ ", "● ●", " █▛"),
            CrucibleMood::Cast => ("▜█ ", "◠ ◠", " █▛"),
            CrucibleMood::Error => ("▜█ ", "× ×", " █▛"),
        };
        (rim, eyes, " ▝▟▄▄▄▙▘ ", "  ▘   ▝  ")
    } else {
        let rim = match mood {
            CrucibleMood::Pouring => " /#####\\ ",
            CrucibleMood::Cast => " /:::::\\ ",
            CrucibleMood::Error => " /-----\\ ",
            _ => " /====\\  ",
        };
        let eyes = match mood {
            CrucibleMood::Idle => ("[| ", "o o", " |]"),
            CrucibleMood::Blink => ("[| ", "- -", " |]"),
            CrucibleMood::GlanceRight => ("[|  ", "o o", "|]"),
            CrucibleMood::BatchReady => ("[| ", "* *", " |]"),
            CrucibleMood::Pouring => ("[| ", "O O", " |]"),
            CrucibleMood::Cast => ("[| ", "^ ^", " |]"),
            CrucibleMood::Error => ("[| ", "x x", " |]"),
        };
        (rim, eyes, " \\_____/ ", "  ^   ^  ")
    };

    let eye_color = match mood {
        CrucibleMood::Error => theme::CORAL,
        CrucibleMood::Cast => theme::VERDIGRIS,
        CrucibleMood::Pouring => theme::GOLD,
        _ => theme::INK_BRIGHT,
    };

    vec![
        Line::from(Span::styled(steam_line, palette.fg(steam_color))),
        Line::from(Span::styled(rim, palette.fg(rim_color))),
        Line::from(vec![
            Span::styled(eyes.0, palette.fg(body_color)),
            Span::styled(eyes.1, palette.fg(eye_color)),
            Span::styled(eyes.2, palette.fg(body_color)),
        ]),
        Line::from(Span::styled(base, palette.fg(body_color))),
        Line::from(Span::styled(feet, palette.fg(theme::INK_MUTED))),
    ]
}

/// Space out uppercase letters for stamped cast-metal labels (`"html"` -> `"H T M L"`).
pub fn tracked_upper(label: &str) -> String {
    label
        .chars()
        .map(|c| c.to_ascii_uppercase().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wordmarks_have_uniform_uncut_widths() {
        let uw = WORDMARK_UNICODE[0].chars().count();
        assert_eq!(uw, 21, "unicode wordmark width");
        for row in WORDMARK_UNICODE {
            assert_eq!(row.chars().count(), uw, "ragged unicode row: {row:?}");
            assert!(!row.contains('\u{2014}'));
        }
        let aw = WORDMARK_ASCII[0].chars().count();
        assert_eq!(aw, 23, "ascii wordmark width");
        for row in WORDMARK_ASCII {
            assert!(row.is_ascii(), "non-ascii in ascii wordmark: {row:?}");
            assert_eq!(row.chars().count(), aw, "ragged ascii row: {row:?}");
        }
    }

    #[test]
    fn crucible_lines_are_uniform_height_and_no_emoji() {
        let moods = [
            CrucibleMood::Idle,
            CrucibleMood::Blink,
            CrucibleMood::GlanceRight,
            CrucibleMood::BatchReady,
            CrucibleMood::Pouring,
            CrucibleMood::Cast,
            CrucibleMood::Error,
        ];
        for unicode in [true, false] {
            let pal = Palette::new(false, unicode);
            for mood in moods {
                let lines = crucible_lines(mood, 0, pal);
                assert_eq!(lines.len(), 5, "mood {mood:?} height");
                for line in &lines {
                    let s: String = line.spans.iter().map(|sp| sp.content.as_ref()).collect();
                    assert!(!s.contains('\u{2014}'));
                    for ch in s.chars() {
                        assert!(
                            !matches!(ch as u32, 0x1F300..=0x1FAFF),
                            "unexpected emoji {ch:?}"
                        );
                    }
                    if !unicode {
                        assert!(s.is_ascii(), "non-ascii in ascii crucible: {s:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn tracked_upper_formats_stamps() {
        assert_eq!(tracked_upper("html"), "H T M L");
        assert_eq!(tracked_upper("melt"), "M E L T");
    }
}
