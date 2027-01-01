//! Minimalist Foundry TUI entrypoint: crossterm event loop, mouse support,
//! `tachyonfx` warm gleam transitions, and clean terminal/web-server teardown.

pub mod app;
pub mod art;
pub mod motion;
pub mod theme;
pub mod view;

use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use tachyonfx::{Duration as FxDuration, EffectManager, Interpolation, fx};

use crate::SmeltError;
use crate::cli::TuiArgs;
use crate::tui::app::{App, Phase};
use crate::tui::theme::Palette;
use crate::ui::ColorChoice;

pub fn run(args: &TuiArgs, color: ColorChoice, preferred_port: u16) -> Result<(), SmeltError> {
    let dir = match &args.dir {
        Some(p) => p.clone(),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    if !dir.is_dir() {
        return Err(SmeltError::usage(format!(
            "tui: not a directory: {}",
            dir.display()
        )));
    }

    let palette = resolve_palette(color);
    let mut app = App::new(dir, palette, preferred_port);

    enable_raw_mode().map_err(|e| SmeltError::new(1, format!("tui init failed: {e}")))?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)
        .map_err(|e| SmeltError::new(1, format!("tui screen init failed: {e}")))?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)
        .map_err(|e| SmeltError::new(1, format!("tui backend failed: {e}")))?;

    let res = run_loop(&mut terminal, &mut app);

    // Always restore terminal and stop any background web server cleanly.
    if let Some(mut srv) = app.web_server.take() {
        srv.shutdown();
    }
    let _ = disable_raw_mode();
    let _ = execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    );
    let _ = terminal.show_cursor();

    res
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> Result<(), SmeltError> {
    let mut fx_mgr: EffectManager<()> = EffectManager::default();
    let mut last_tick = Instant::now();
    let mut last_frame = Instant::now();
    let frame_step = Duration::from_millis(125);

    loop {
        app.poll_melt();
        if app.effect_trigger && app.palette.color && !app.motion.reduce_motion {
            app.effect_trigger = false;
            let fx = fx::fade_from_fg(
                theme::rgb(theme::VERDIGRIS),
                (380, Interpolation::QuadOut),
            );
            fx_mgr.add_effect(fx);
        } else {
            app.effect_trigger = false;
        }

        let dt = last_frame.elapsed();
        last_frame = Instant::now();
        terminal
            .draw(|frame| {
                let area = frame.area();
                view::draw(frame, app);
                if fx_mgr.is_running() {
                    let fx_dt = FxDuration::from_millis(dt.as_millis().min(100) as u32);
                    fx_mgr.process_effects(fx_dt, frame.buffer_mut(), area);
                }
            })
            .map_err(|e| SmeltError::new(1, format!("tui draw failed: {e}")))?;

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(50))
            .map_err(|e| SmeltError::new(1, format!("tui poll failed: {e}")))?
        {
            match event::read().map_err(|e| SmeltError::new(1, format!("tui read failed: {e}")))? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key(app, key.code, key.modifiers);
                }
                Event::Mouse(mouse) => {
                    handle_mouse(app, mouse.kind, mouse.column, mouse.row);
                }
                _ => {}
            }
        }

        if last_tick.elapsed() >= frame_step {
            app.motion.advance();
            last_tick = Instant::now();
        }
    }

    Ok(())
}

fn handle_key(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    if app.prompt_active {
        match code {
            KeyCode::Esc => {
                app.prompt_active = false;
                app.prompt_buf.clear();
            }
            KeyCode::Enter => app.submit_prompt(),
            KeyCode::Backspace => {
                app.prompt_buf.pop();
            }
            KeyCode::Char(c) if !mods.contains(KeyModifiers::CONTROL) => {
                app.prompt_buf.push(c);
            }
            _ => {}
        }
        return;
    }

    if mods.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('c') | KeyCode::Char('q'))
    {
        app.should_quit = true;
        return;
    }

    match code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Esc => app.cancel_melt(),
        KeyCode::Up | KeyCode::Char('k') => app.move_cursor(-1),
        KeyCode::Down | KeyCode::Char('j') => app.move_cursor(1),
        KeyCode::Left | KeyCode::Char('h') => {
            if app.phase == Phase::Idle {
                app.cycle_format(-1);
            }
        }
        KeyCode::Right | KeyCode::Char('l') => {
            if app.phase == Phase::Idle {
                app.cycle_format(1);
            }
        }
        KeyCode::Char(' ') => app.toggle_select(),
        KeyCode::Enter => {
            if app.phase == Phase::Idle
                && app.selected.is_empty()
                && app.current_entry().is_some_and(|e| e.is_dir)
            {
                app.enter_dir();
            } else {
                app.start_melt();
            }
        }
        KeyCode::Backspace => {
            if app.phase == Phase::Idle {
                app.go_parent_dir();
            }
        }
        KeyCode::Char('w') | KeyCode::Char('W') => app.toggle_web(),
        KeyCode::Char('p') => app.toggle_preview(),
        KeyCode::Char('d') => app.run_quick_diff(),
        KeyCode::Char('/') => {
            app.prompt_active = true;
            app.prompt_buf.clear();
        }
        _ => {}
    }
}

fn handle_mouse(app: &mut App, kind: MouseEventKind, col: u16, row: u16) {
    match kind {
        MouseEventKind::ScrollUp => app.move_cursor(-1),
        MouseEventKind::ScrollDown => app.move_cursor(1),
        MouseEventKind::Down(MouseButton::Left) => {
            if hit(app.hit_map.web_toggle, col, row) {
                app.toggle_web();
                return;
            }
            if hit(app.hit_map.melt_btn, col, row) {
                if app.phase == Phase::Idle
                    && app.selected.is_empty()
                    && app.current_entry().is_some_and(|e| e.is_dir)
                {
                    app.enter_dir();
                } else {
                    app.start_melt();
                }
                return;
            }
            for &(idx, rect) in &app.hit_map.formats.clone() {
                if hit(Some(rect), col, row) {
                    app.set_format_idx(idx);
                    return;
                }
            }
            for &(pos, rect) in &app.hit_map.rows.clone() {
                if hit(Some(rect), col, row) {
                    app.cursor = pos;
                    app.last_error = None;
                    app.diff_lines = None;
                    return;
                }
            }
        }
        _ => {}
    }
}

fn hit(rect: Option<Rect>, col: u16, row: u16) -> bool {
    rect.is_some_and(|r| col >= r.x && col < r.right() && row >= r.y && row < r.bottom())
}

fn resolve_palette(choice: ColorChoice) -> Palette {
    let resolved = crate::ui::Theme::new(choice);
    Palette::new(resolved.color, resolved.unicode)
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use std::fs;

    use crate::tui::app::MeltResult;
    use crate::tui::art;

    fn render_to_string(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test backend");
        terminal
            .draw(|f| view::draw(f, app))
            .expect("draw succeeds");
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    fn temp_sample_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("smelt-tui-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(dir.join("notes.md"), "# Hi\n\n**bold**\n").expect("write md");
        fs::write(dir.join("budget.csv"), "a,b\n1,2\n").expect("write csv");
        dir
    }

    fn assert_clean_text(rendered: &str, ascii_only: bool) {
        assert!(!rendered.contains('\u{2014}'), "em dash leaked:\n{rendered}");
        for ch in rendered.chars() {
            assert!(
                !matches!(ch as u32, 0x1F300..=0x1FAFF),
                "emoji leaked {ch:?}:\n{rendered}"
            );
            if ascii_only {
                assert!(ch.is_ascii(), "non-ascii leaked {ch:?}:\n{rendered}");
            }
        }
    }

    #[test]
    fn wide_unicode_renders_complete_uncut_wordmark_and_core() {
        let dir = temp_sample_dir("wide");
        let mut app = App::new(dir.clone(), Palette::new(true, true), 0);
        let out = render_to_string(&mut app, 96, 26);
        for row in art::WORDMARK_UNICODE {
            assert!(out.contains(row), "missing wordmark row {row:?}:\n{out}");
        }
        assert!(out.contains("notes.md"));
        assert!(out.contains("web [w]"));
        assert!(out.contains("H T M L"));
        assert!(out.contains("M E L T"));
        assert_clean_text(&out, false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn medium_and_narrow_terminals_do_not_panic_or_truncate_compact_mark() {
        let dir = temp_sample_dir("narrow");
        let mut app = App::new(dir.clone(), Palette::new(true, true), 0);
        let med = render_to_string(&mut app, 64, 22);
        assert!(med.contains("notes.md"));
        assert_clean_text(&med, false);

        let narrow = render_to_string(&mut app, 32, 16);
        assert!(narrow.contains(art::WORDMARK_COMPACT));
        assert_clean_text(&narrow, false);

        let tiny = render_to_string(&mut app, 20, 10);
        assert!(tiny.contains("S M E L T"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ascii_and_no_color_modes_are_pure_ascii() {
        let dir = temp_sample_dir("ascii");
        let mut app = App::new(dir.clone(), Palette::new(false, false), 0);
        let out = render_to_string(&mut app, 90, 24);
        for row in art::WORDMARK_ASCII {
            assert!(out.contains(row), "missing ascii row {row:?}:\n{out}");
        }
        assert_clean_text(&out, true);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn melting_done_and_web_toggled_states_render_cleanly() {
        let dir = temp_sample_dir("states");
        let mut app = App::new(dir.clone(), Palette::new(true, true), 0);
        app.phase = Phase::Melting;
        app.melt_total = 2;
        let melting = render_to_string(&mut app, 92, 24);
        assert!(melting.contains("p o u r i n g"));
        assert_clean_text(&melting, false);

        app.phase = Phase::Done;
        app.total_ms = 12;
        app.results = vec![MeltResult {
            name: "notes.md".to_string(),
            out_name: "notes.html".to_string(),
            out_bytes: 1200,
            ms: 12,
            fidelity_pct: Some(100),
            error: None,
        }];
        let done = render_to_string(&mut app, 92, 24);
        assert!(done.contains("fresh out the pot"));
        assert!(done.contains("notes.html"));
        assert!(done.contains("100%"));
        assert_clean_text(&done, false);

        // Live web server toggle flips indicator to active port and shuts down cleanly.
        app.web_server = Some(crate::commands::ui_server::spawn_background(0).expect("srv"));
        let port = app.web_server.as_ref().unwrap().port();
        let web_on = render_to_string(&mut app, 92, 24);
        assert!(web_on.contains(&format!("web :{port}")));
        if let Some(mut srv) = app.web_server.take() {
            srv.shutdown();
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
