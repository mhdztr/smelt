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
