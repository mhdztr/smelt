//! smelt CLI entry point: parse -> dispatch -> documented exit code
//! (docs/cli.md). Per AGENTS.md this crate (and only this crate) touches
//! stdout/stderr, environment variables, and process exit.

mod cache;
mod cli;
mod commands;
mod config;
mod engine;
#[cfg(feature = "lua")]
mod lua_filter;
mod tui;
mod ui;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
use crate::ui::Theme;

/// A failure carrying a documented exit code (docs/cli.md). One line,
/// actionable; `main` prints it -- never a Debug dump, never a panic.
#[derive(Debug)]
pub struct SmeltError {
    pub code: u8,
    pub message: String,
}

impl SmeltError {
    pub fn new(code: u8, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// Usage error: bad flags, missing `-t` where required (exit 2).
    pub fn usage(message: impl Into<String>) -> Self {
        Self::new(2, message)
    }

    /// No reader or writer for a format (exit 3).
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(3, message)
    }

    /// Input path does not exist (exit 4).
    pub fn missing(message: impl Into<String>) -> Self {
        Self::new(4, message)
    }
}

/// Restore the default `SIGPIPE` disposition on Unix.
///
/// Rust's runtime sets `SIGPIPE` to `SIG_IGN` before `main`, so a write to a
/// closed pipe (for example `smelt doctor | head -1`) turns into an `EPIPE`
/// `io::Error`, and the `println!` that hit it panics with a Rust dump -- a
/// violation of the AGENTS.md contract ("never a Debug dump", "no `panic!`").
/// Resetting `SIGPIPE` to `SIG_DFL` makes the process die quietly on the
/// signal, exactly like `cat`, `grep`, and every other Unix filter.
///
/// Declared inline as `extern "C"` to keep `smelt-cli` dependency-free; the
/// libc ABI for `signal(2)` is stable across the platforms this ships on.
/// No-op on non-Unix targets.
///
/// `Option<extern "C" fn(i32)>` cannot represent `SIG_ERR` (`(void
/// (*)(int))-1`), but the return value is discarded and no misbehavior has
/// been observed, so the declaration is intentionally left unchanged in M0.
#[cfg(unix)]
type SignalHandler = Option<extern "C" fn(i32)>;

#[cfg(unix)]
unsafe extern "C" {
    /// C `signal(2)`: returns the previous handler.
    fn signal(signum: i32, handler: SignalHandler) -> SignalHandler;
}

#[cfg(unix)]
fn restore_sigpipe_default() {
    /// `SIGPIPE` (see `signal(7)`); the same value on Linux and the BSDs.
    const SIGPIPE: i32 = 13;
    /// `SIG_DFL` -- the default disposition.
    const SIG_DFL: SignalHandler = None;
    // SAFETY: `signal` with `SIG_DFL` is async-signal-safe and side-effect
    // free; it merely resets a handler we never want installed. The return
    // value (the previous handler) is intentionally discarded.
    unsafe {
        signal(SIGPIPE, SIG_DFL);
    }
}

#[cfg(not(unix))]
fn restore_sigpipe_default() {}

fn main() -> ExitCode {
    restore_sigpipe_default();
    let cli = Cli::parse();
    let config = config::Config::load();
    let color = match cli.color {
        crate::ui::ColorChoice::Auto => {
            if let Some(cfg_color) = &config.color {
                match cfg_color.as_str() {
                    "always" => crate::ui::ColorChoice::Always,
                    "never" => crate::ui::ColorChoice::Never,
                    _ => crate::ui::ColorChoice::Auto,
                }
            } else {
                crate::ui::ColorChoice::Auto
            }
        }
        explicit => explicit,
    };
    let theme = Theme::new(color);
    let preferred_port = config.ui.port.unwrap_or(8000);
    match run(&cli, &theme, color, preferred_port) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{}", theme.fail(&err.message));
            ExitCode::from(err.code)
        }
    }
}

/// Dispatch one parsed command. Owned here (not in `main`) so exit-code
/// handling stays in one place and tests can reason about it.
fn run(
    cli: &Cli,
    theme: &Theme,
    color: crate::ui::ColorChoice,
    preferred_port: u16,
) -> Result<(), SmeltError> {
    use std::io::IsTerminal;
    let Some(ref cmd) = cli.command else {
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            return tui::run(&crate::cli::TuiArgs { dir: None }, color, preferred_port);
        }
        use clap::CommandFactory;
        let _ = Cli::command().print_help();
        eprintln!();
        return Err(SmeltError::usage(
            "pass a subcommand (or run in a TTY for the TUI)",
        ));
    };
    match cmd {
        Command::Convert(args) => commands::convert::run(args, theme, color),
        Command::Info(args) => commands::info::run(args, theme),
        Command::Doctor => commands::doctor::run(theme),
        Command::Completions { shell } => commands::completions::run(*shell),
        Command::Watch(args) => commands::watch::run(args),
        Command::Diff(args) => commands::diff::run(args),
        Command::Ocr(args) => commands::ocr::run(args),
        Command::Man => commands::man::run(),
        Command::Ui(args) => commands::ui_server::run(args),
        Command::Tui(args) => tui::run(args, color, preferred_port),
    }
}
