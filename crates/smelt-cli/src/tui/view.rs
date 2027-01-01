//! Pure immediate-mode renderer for the minimalist Foundry TUI.
//!
//! Zero outer boxes, zero dashboard walls, generous breathing room. Focus is
//! carried by thickness contrast (`┃`, `━━━▶`, solid `█ H T M L █`, `▐ ⏎ M E L T ▌`),
//! intentional color (copper -> gold gradient, molten amber, verdigris, coral),
//! and a real italic mood line beneath the complete, uncut 3-line `SMELT` wordmark.

use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::tui::app::{App, HitMap, Phase, TARGET_FORMATS, human_size, output_path_for};
use crate::tui::art;
use crate::tui::theme::{self, Palette};

pub fn draw(frame: &mut Frame, app: &mut App) {
    app.hit_map = HitMap::default();
    let area = frame.area();
    if area.width < 24 || area.height < 12 {
        let p = Paragraph::new("S M E L T  (resize >= 24x12)")
            .alignment(Alignment::Center)
            .style(app.palette.amber_bold());
        frame.render_widget(p, area);
        return;
    }

    let pal = app.palette;
    let g = pal.glyphs();

    // Top-right web toggle whisper (`web [w] ↗` or `● web :PORT [w] ↗`).
    let web_label = if let Some(ref srv) = app.web_server {
        format!("{} web :{} [w] {}", g.dot, srv.port(), g.web_arrow)
    } else {
        format!("web [w] {}", g.web_arrow)
    };
    let web_w = web_label.chars().count() as u16;
    if area.width > web_w + 4 {
        let web_x = area.right().saturating_sub(web_w + 2);
        let web_rect = Rect::new(web_x, area.y, web_w, 1);
        let web_style = if app.web_server.is_some() {
            pal.verdigris_bold()
        } else {
            pal.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(web_label, web_style)), web_rect);
        app.hit_map.web_toggle = Some(web_rect);
    }

    // Centered floating content column with calm horizontal breathing room.
    let stage_w = area.width.saturating_sub(4).min(86);
    let stage_x = area.x + (area.width.saturating_sub(stage_w)) / 2;

    // Hero height (5 rows: Crucible + 3-line wordmark + italic mood).
    let hero_h: u16 = 5;
    let list_rows_avail = if app.show_preview || app.diff_lines.is_some() {
        area.height.saturating_sub(hero_h + 12).clamp(3, 8)
    } else {
        area.height.saturating_sub(hero_h + 8).clamp(3, 9)
    };

    // Vertical centering so idle screens float effortlessly.
    let content_h = hero_h + 2 + list_rows_avail + 3;
    let top_pad = area
        .height
        .saturating_sub(content_h)
        .min(6)
        .saturating_div(2)
        .max(1);
    let mut y = area.y + top_pad;

    // 1. Hero cluster: living Crucible + uncut 3-line SMELT wordmark + italic mood.
    draw_hero(frame, app, Rect::new(stage_x, y, stage_w, hero_h));
    y = y.saturating_add(hero_h + 2);

    // 2. Interactive core (files + target rail, or melting/done rows).
    let core_rect = Rect::new(stage_x, y, stage_w, list_rows_avail);
    match app.phase {
        Phase::Idle => draw_idle_list(frame, app, core_rect),
        Phase::Melting => draw_melting_list(frame, app, core_rect),
        Phase::Done => draw_done_list(frame, app, core_rect),
    }
    y = y.saturating_add(list_rows_avail + 1);

    // 3. Single grounding rule (or molten progress bar when melting).
    if y < area.bottom() {
        draw_ground_rule(frame, app, Rect::new(stage_x, y, stage_w, 1));
        y = y.saturating_add(1);
    }

    // 4. Bottom action line / prompt.
    if y < area.bottom() {
        draw_action_line(frame, app, Rect::new(stage_x, y, stage_w, 1));
        y = y.saturating_add(1);
    }

    // 5. Optional quiet borderless preview or diff slice (hidden until requested).
    if y + 1 < area.bottom() {
        let extra = Rect::new(stage_x, y + 1, stage_w, area.bottom().saturating_sub(y + 1));
        if let Some(ref lines) = app.diff_lines {
            draw_diff_lines(frame, pal, lines, extra);
        } else if app.show_preview {
            app.refresh_preview();
            let lines = app.preview_cache.2.clone();
            draw_preview_lines(frame, pal, &lines, extra);
        }
    }
}

fn draw_hero(frame: &mut Frame, app: &App, area: Rect) {
    let pal = app.palette;
    let mood = app.crucible_mood();
    let crucible = art::crucible_lines(mood, app.motion.tick, pal);
    let compact = area.width < 42;
    let wm_width: u16 = if compact {
        art::WORDMARK_COMPACT.chars().count() as u16
    } else if pal.unicode {
        21
    } else {
        23
    };
    let crucible_w: u16 = 9;
    let gap: u16 = 4;
    let total_w = crucible_w + gap + wm_width;
    let start_x = area.x + area.width.saturating_sub(total_w) / 2;

    if area.width < 34 {
        // Very narrow terminal: stack compact wordmark + mood cleanly.
        let mut lines = art::wordmark_lines(pal, true);
        lines.push(Line::from(Span::styled(
            app.mood_caption(),
            pal.italic(mood_color(app)),
        )));
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
        return;
    }

    let pot_rect = Rect::new(start_x, area.y, crucible_w, 5);
    frame.render_widget(Paragraph::new(crucible), pot_rect);

    let text_x = start_x + crucible_w + gap;
    let text_w = area.right().saturating_sub(text_x);
    let wm = art::wordmark_lines(pal, compact);
    let wm_h = wm.len() as u16;
    let wm_rect = Rect::new(text_x, area.y + 1, text_w.min(wm_width), wm_h);
    frame.render_widget(Paragraph::new(wm), wm_rect);

    let mood_y = area.y + 1 + wm_h;
    if mood_y < area.bottom() {
        let caption = app.mood_caption();
        let mood_rect = Rect::new(text_x, mood_y, text_w, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(caption, pal.italic(mood_color(app)))),
            mood_rect,
        );
    }
}

fn mood_color(app: &App) -> (u8, u8, u8) {
    if app.last_error.is_some() && app.phase != Phase::Melting {
        return theme::CORAL;
    }
    match app.phase {
        Phase::Melting => theme::GOLD,
        Phase::Done => theme::VERDIGRIS,
        Phase::Idle => {
            if app.active_notice().is_some() {
                theme::VERDIGRIS
            } else if app.selected.len() > 1 {
                theme::AMBER
            } else {
                theme::INK_MUTED
            }
        }
    }
}

fn draw_idle_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let pal = app.palette;
    let g = pal.glyphs();
    let visible = app.visible_indices();

    if visible.is_empty() {
        let msg = if app.filter.is_empty() {
            "no files in this folder"
        } else {
            "no matching files (press / then /clear)"
        };
        frame.render_widget(
            Paragraph::new(Span::styled(msg, pal.italic(theme::INK_MUTED)))
                .alignment(Alignment::Center),
            area,
        );
        return;
    }

    let max_rows = area.height as usize;
    if app.cursor < app.scroll {
        app.scroll = app.cursor;
    } else if app.cursor >= app.scroll + max_rows {
        app.scroll = app.cursor + 1 - max_rows;
    }

    let name_col = (area.width as usize).clamp(18, 28).min(24);
    let arrow_x = area.x + name_col as u16 + 4;
    let wide_formats = area.width >= 58;

    for (row_offset, &entry_idx) in visible.iter().skip(app.scroll).take(max_rows).enumerate() {
        let abs_pos = app.scroll + row_offset;
        let is_active = abs_pos == app.cursor;
        let entry = &app.entries[entry_idx];
        let is_selected = app.selected.contains(&entry.path);
        let row_y = area.y + row_offset as u16;
        let row_rect = Rect::new(
            area.x,
            row_y,
            arrow_x.saturating_sub(area.x).min(area.width),
            1,
        );
        app.hit_map.rows.push((abs_pos, row_rect));

        let prefix = if is_active {
            Span::styled(format!("{} ", g.rail), pal.amber_bold())
        } else if is_selected {
            Span::styled(format!("{} ", g.selected), pal.verdigris_bold())
        } else {
            Span::raw("  ")
        };

        let display_name = if entry.is_dir {
            format!("{} {}/", g.dir, entry.name)
        } else {
            entry.name.clone()
        };
        let truncated = truncate_middle(&display_name, name_col.saturating_sub(2));
        let name_style = if is_active {
            pal.bright_bold()
        } else if entry.is_dir {
            pal.amber()
        } else {
            pal.muted()
        };

        let mut spans = vec![prefix, Span::styled(truncated, name_style)];

        // Pad to size column on inactive rows.
        let used = 2 + display_name.chars().count().min(name_col.saturating_sub(2));
        let pad = name_col.saturating_sub(used);
        if !is_active {
            spans.push(Span::raw(" ".repeat(pad)));
            if !entry.is_dir {
                spans.push(Span::styled(
                    format!("{:>7}", human_size(entry.size)),
                    pal.dim(),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(spans)),
                Rect::new(area.x, row_y, area.width, 1),
            );
            continue;
        }

        // Active row: thick molten arrow + solid tracked target stamp + quiet choices.
        let target_x = arrow_x;
        let arrow_pad = (name_col + 2).saturating_sub(used);
        spans.push(Span::raw(" ".repeat(arrow_pad)));
        spans.extend(pal.gradient_spans(g.arrow_heavy, true));
        spans.push(Span::raw("  "));
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(area.x, row_y, area.width, 1),
        );

        let mut fx = target_x + g.arrow_heavy.chars().count() as u16 + 2;
        if wide_formats {
            // Centered sliding window keeps the rail minimalist across all 20 formats.
            let n = TARGET_FORMATS.len();
            let start = app.target_idx.saturating_sub(2);
            let mut end = (start + 6).min(n);
            let start = end.saturating_sub(6);
            if start > 0 && fx + 2 <= area.right() {
                let sym = if pal.unicode { "‹" } else { "<" };
                frame.render_widget(
                    Paragraph::new(Span::styled(sym, pal.dim())),
                    Rect::new(fx, row_y, 1, 1),
                );
                fx += 2;
            }
            for (fi, &fmt) in TARGET_FORMATS[start..end].iter().enumerate() {
                let real_idx = start + fi;
                if fx >= area.right() {
                    end = real_idx;
                    break;
                }
                let is_target = real_idx == app.target_idx;
                let text = if is_target {
                    format!(" {} ", art::tracked_upper(fmt.ext()))
                } else {
                    fmt.ext().to_string()
                };
                let w = text.chars().count() as u16;
                if fx + w > area.right() {
                    end = real_idx;
                    break;
                }
                let pill_rect = Rect::new(fx, row_y, w, 1);
                let style = if is_target {
                    pal.stamp_active()
                } else {
                    pal.dim()
                };
                frame.render_widget(Paragraph::new(Span::styled(text, style)), pill_rect);
                app.hit_map.formats.push((real_idx, pill_rect));
                fx += w + 2;
            }
            if end < n && fx < area.right() {
                let sym = if pal.unicode { "›" } else { ">" };
                frame.render_widget(
                    Paragraph::new(Span::styled(sym, pal.dim())),
                    Rect::new(fx, row_y, 1, 1),
                );
            }
        } else {
            let fmt = app.target_format();
            let text = format!(" {} ", art::tracked_upper(fmt.ext()));
            let w = text.chars().count() as u16;
            if fx + w <= area.right() {
                let pill_rect = Rect::new(fx, row_y, w, 1);
                frame.render_widget(
                    Paragraph::new(Span::styled(text, pal.stamp_active())),
                    pill_rect,
                );
                app.hit_map.formats.push((app.target_idx, pill_rect));
            }
        }
    }
}

fn draw_melting_list(frame: &mut Frame, app: &App, area: Rect) {
    let pal = app.palette;
    let g = pal.glyphs();
    let targets = app.targets_for_melt();
    let target_label = format!(" {} ", art::tracked_upper(app.target_format().ext()));
    let flow = app.motion.flow_arrow(pal.unicode);
    let max_rows = area.height as usize;

    for (i, entry) in targets.iter().take(max_rows).enumerate() {
        let row_y = area.y + i as u16;
        let done = app.results.iter().find(|r| r.name == entry.name);
        let spans = if let Some(r) = done {
            if let Some(ref err) = r.error {
                vec![
                    Span::styled(format!("{} ", g.fail), pal.coral()),
                    Span::styled(truncate_middle(&entry.name, 22), pal.coral()),
                    Span::raw("  "),
                    Span::styled(truncate_middle(err, 36), pal.muted()),
                ]
            } else {
                vec![
                    Span::styled(format!("{} ", g.ok), pal.verdigris_bold()),
                    Span::styled(truncate_middle(&entry.name, 22), pal.bright_bold()),
                    Span::raw("  "),
                    Span::styled(g.arrow_thin, pal.verdigris()),
                    Span::raw("  "),
                    Span::styled(r.out_name.clone(), pal.body()),
                    Span::styled(
                        format!("  {} {} {} ms", human_size(r.out_bytes as u64), g.sep, r.ms),
                        pal.muted(),
                    ),
                ]
            }
        } else {
            let mut s = vec![
                Span::styled(format!("{} ", g.rail), pal.amber_bold()),
                Span::styled(
                    format!("{:<22}", truncate_middle(&entry.name, 22)),
                    pal.bright_bold(),
                ),
                Span::raw("  "),
            ];
            s.extend(pal.gradient_spans(flow, true));
            s.push(Span::raw("  "));
            s.push(Span::styled(target_label.clone(), pal.stamp_active()));
            s
        };
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(area.x, row_y, area.width, 1),
        );
    }
}

fn draw_done_list(frame: &mut Frame, app: &App, area: Rect) {
    let pal = app.palette;
    let g = pal.glyphs();
    let max_rows = area.height as usize;

    for (i, r) in app.results.iter().take(max_rows).enumerate() {
        let row_y = area.y + i as u16;
        let spans = if let Some(ref err) = r.error {
            vec![
                Span::styled(format!("{} ", g.fail), pal.coral()),
                Span::styled(format!("{:<20}", truncate_middle(&r.name, 20)), pal.coral()),
                Span::raw("  "),
                Span::styled(truncate_middle(err, 44), pal.muted()),
            ]
        } else {
            let fid = r
                .fidelity_pct
                .map(|p| format!(" {} {p}%", g.sep))
                .unwrap_or_default();
            vec![
                Span::styled(format!("{} ", g.ok), pal.verdigris_bold()),
                Span::styled(
                    format!("{:<20}", truncate_middle(&r.name, 20)),
                    pal.bright_bold(),
                ),
                Span::raw("  "),
                Span::styled(g.arrow_thin, pal.dim()),
                Span::raw("  "),
                Span::styled(
                    format!("{:<20}", truncate_middle(&r.out_name, 20)),
                    pal.body(),
                ),
                Span::styled(
                    format!(
                        "{:>7} {} {} ms{fid}",
                        human_size(r.out_bytes as u64),
                        g.sep,
                        r.ms
                    ),
                    pal.muted(),
                ),
            ]
        };
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(area.x, row_y, area.width, 1),
        );
    }
}

fn draw_ground_rule(frame: &mut Frame, app: &App, area: Rect) {
    let pal = app.palette;
    let g = pal.glyphs();
    if app.phase == Phase::Melting {
        let done = app.results.len();
        let total = app.melt_total.max(1);
        let elapsed = app
            .melt_started
            .map(|t| t.elapsed().as_millis())
            .unwrap_or(0);
        let suffix = format!("  {done}/{total} {} {elapsed} ms", g.sep);
        let bar_w = (area.width as usize).saturating_sub(suffix.chars().count());
        let filled = ((done as f64 / total as f64) * bar_w as f64).round() as usize;
        let fill_str = g.bar_fill.to_string().repeat(filled.min(bar_w));
        let mut spans = pal.gradient_spans(&fill_str, true);
        if filled < bar_w {
            spans.push(Span::styled(g.bar_head.to_string(), pal.gold_bold()));
            let rem = bar_w.saturating_sub(filled + 1);
            if rem > 0 {
                spans.push(Span::styled(g.bar_empty.to_string().repeat(rem), pal.dim()));
            }
        }
        spans.push(Span::styled(suffix, pal.muted()));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    let line = g.rule.to_string().repeat(area.width as usize);
    frame.render_widget(Paragraph::new(Span::styled(line, pal.dim())), area);
}

fn draw_action_line(frame: &mut Frame, app: &mut App, area: Rect) {
    let pal = app.palette;
    let g = pal.glyphs();

    if app.prompt_active {
        let spans = vec![
            Span::styled("/ ", pal.amber_bold()),
            Span::styled(app.prompt_buf.clone(), pal.bright_bold()),
            Span::styled(g.block_pad, pal.amber()),
        ];
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        return;
    }

    match app.phase {
        Phase::Idle => {
            let left = if app.selected.len() > 1 {
                format!(
                    "{} selected {} {} {}  [/] cmd  [p] peek  [d] diff",
                    app.selected.len(),
                    g.arrow_to,
                    app.target_format().ext().to_uppercase(),
                    g.sep
                )
            } else if let Some(entry) = app.current_entry() {
                if entry.is_dir {
                    format!("{}/  (Enter open, Backspace up)", entry.name)
                } else {
                    let out = output_path_for(&entry.path, app.target_format());
                    let out_name = out.file_name().and_then(|s| s.to_str()).unwrap_or("out");
                    format!("{} {} {}", entry.name, g.arrow_to, out_name)
                }
            } else {
                "[/] cmd  [q] quit".to_string()
            };

            let btn_label =
                if app.current_entry().is_some_and(|e| e.is_dir) && app.selected.is_empty() {
                    format!(" {} O P E N ", g.enter)
                } else {
                    format!(" {} {} ", g.enter, art::tracked_upper("melt"))
                };
            let btn_w = btn_label.chars().count() as u16;
            let btn_x = area.right().saturating_sub(btn_w);
            let left_w = btn_x.saturating_sub(area.x + 1);

            frame.render_widget(
                Paragraph::new(Span::styled(
                    truncate_middle(&left, left_w as usize),
                    pal.muted(),
                )),
                Rect::new(area.x, area.y, left_w, 1),
            );
            let btn_rect = Rect::new(btn_x, area.y, btn_w, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(btn_label, pal.stamp_active())),
                btn_rect,
            );
            app.hit_map.melt_btn = Some(btn_rect);
        }
        Phase::Melting => {
            frame.render_widget(
                Paragraph::new(Span::styled("esc cancel", pal.muted())),
                area,
            );
        }
        Phase::Done => {
            let ok = app.results.iter().filter(|r| r.error.is_none()).count();
            let fail = app.results.len() - ok;
            let summary = if fail > 0 {
                format!("{ok} cast {} {fail} failed", g.sep)
            } else if ok == 1 {
                "1 cast & cooled".to_string()
            } else {
                format!("{ok} cast & cooled")
            };
            let btn_label = format!(" {} {} ", g.enter, art::tracked_upper("more"));
            let btn_w = btn_label.chars().count() as u16;
            let tail = "  q";
            let btn_x = area.right().saturating_sub(btn_w + tail.len() as u16);

            frame.render_widget(
                Paragraph::new(Span::styled(summary, pal.verdigris())),
                Rect::new(area.x, area.y, btn_x.saturating_sub(area.x), 1),
            );
            let btn_rect = Rect::new(btn_x, area.y, btn_w, 1);
            frame.render_widget(
                Paragraph::new(Span::styled(btn_label, pal.stamp_done())),
                btn_rect,
            );
            frame.render_widget(
                Paragraph::new(Span::styled(tail, pal.muted())),
                Rect::new(btn_x + btn_w, area.y, tail.len() as u16, 1),
            );
            app.hit_map.melt_btn = Some(btn_rect);
        }
    }
}

fn draw_preview_lines(frame: &mut Frame, pal: Palette, lines: &[String], area: Rect) {
    let rows: Vec<Line<'static>> = lines
        .iter()
        .take(area.height as usize)
        .map(|l| Line::from(Span::styled(l.clone(), pal.dim())))
        .collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn draw_diff_lines(frame: &mut Frame, pal: Palette, lines: &[String], area: Rect) {
    let rows: Vec<Line<'static>> = lines
        .iter()
        .take(area.height as usize)
        .map(|l| {
            let style: Style = if l.starts_with('+') {
                pal.verdigris()
            } else if l.starts_with('-') {
                pal.coral()
            } else if l.starts_with('~') {
                pal.amber()
            } else {
                pal.muted()
            };
            Line::from(Span::styled(l.clone(), style))
        })
        .collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn truncate_middle(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars || max_chars < 4 {
        return s.chars().take(max_chars).collect();
    }
    let keep = max_chars - 3;
    let head: String = s.chars().take(keep / 2 + 1).collect();
    let tail: String = s
        .chars()
        .rev()
        .take(keep - (keep / 2 + 1))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}...{tail}")
}
