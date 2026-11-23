//! `harness-tui`: a terminal client for the iii agent harness.
//!
//! The TUI is one more iii worker. It sends turns with `harness::send`,
//! renders sessions from session-manager reads and events, and reads traces
//! from the engine: the same contract the web console uses, so both can
//! follow the same conversation at once.

mod app;
mod composer;
mod engine;
mod event;
mod markdown;
mod model;
mod present;
mod text;
mod theme;
mod traces;
mod ui;

use std::io::{self, Stdout, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::cursor::SetCursorStyle;
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    supports_keyboard_enhancement,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::{App, Config, Focus, Mode, View};
use crate::engine::Engine;
use crate::event::AppEvent;

const DEFAULT_ENGINE_URL: &str = "ws://127.0.0.1:49134";
const TICK: Duration = Duration::from_millis(120);

#[derive(Debug, Parser)]
#[command(
    name = "harness-tui",
    version,
    about = "Terminal UI for the iii agent harness"
)]
struct Args {
    /// Engine WebSocket URL. Falls back to III_URL, then to `engine.url` in
    /// the nearest worker-compose.yaml, then to ws://127.0.0.1:49134.
    #[arg(long)]
    engine_url: Option<String>,
    /// Open this session instead of a new conversation.
    #[arg(long, short)]
    session: Option<String>,
    /// Directory the agent's filesystem scope points at (default: the
    /// current directory).
    #[arg(long)]
    cwd: Option<PathBuf>,
    /// Model for the next sends, as `provider::model`.
    #[arg(long, short)]
    model: Option<String>,
    /// Agent profile for new conversations.
    #[arg(long, short, default_value = "default")]
    agent: String,
    /// Plain editing keys instead of the vim bindings: no NORMAL mode, and
    /// Esc stops the turn.
    #[arg(long)]
    no_vim: bool,
    /// Leave the mouse to the terminal: native text selection, but the
    /// wheel no longer scrolls the transcript.
    #[arg(long)]
    no_mouse: bool,
}

/// Button presses and the wheel, in SGR encoding; no motion tracking, so
/// moving the pointer does not redraw the screen.
const MOUSE_ON: &[u8] = b"\x1b[?1000h\x1b[?1006h";
const MOUSE_OFF: &[u8] = b"\x1b[?1006l\x1b[?1000l";

/// `engine.url` from a worker-compose.yaml in `dir` or one of its parents.
fn compose_engine_url(dir: &Path) -> Option<String> {
    dir.ancestors().take(6).find_map(|d| {
        let file = std::fs::read_to_string(d.join("worker-compose.yaml")).ok()?;
        let mut in_engine = false;
        for line in file.lines() {
            if !line.starts_with(' ') && !line.trim().is_empty() {
                in_engine = line.trim_end() == "engine:";
                continue;
            }
            if in_engine && let Some(url) = line.trim().strip_prefix("url:") {
                return Some(url.trim().trim_matches(['"', '\'']).to_string());
            }
        }
        None
    })
}

fn engine_url(args: &Args, cwd: &Path) -> String {
    let url = args
        .engine_url
        .clone()
        .or_else(|| {
            std::env::var("III_URL")
                .ok()
                .filter(|u| !u.trim().is_empty())
        })
        .or_else(|| compose_engine_url(cwd))
        .unwrap_or_else(|| DEFAULT_ENGINE_URL.to_string());
    // A listener bound to every interface is reached on loopback.
    url.replace("://0.0.0.0", "://127.0.0.1")
}

struct TerminalGuard {
    enhanced: bool,
    mouse: bool,
}

impl TerminalGuard {
    fn enter(mouse: bool) -> Result<(Self, Terminal<CrosstermBackend<Stdout>>)> {
        enable_raw_mode().context("could not switch the terminal to raw mode")?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
        let enhanced = matches!(supports_keyboard_enhancement(), Ok(true));
        if enhanced {
            execute!(
                stdout,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )?;
        }
        if mouse {
            stdout.write_all(MOUSE_ON)?;
            stdout.flush()?;
        }
        let terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        Ok((Self { enhanced, mouse }, terminal))
    }

    fn restore(enhanced: bool, mouse: bool) {
        let mut stdout = io::stdout();
        if mouse {
            let _ = stdout.write_all(MOUSE_OFF);
            let _ = stdout.flush();
        }
        if enhanced {
            let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        }
        let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
        let _ = disable_raw_mode();
        let _ = execute!(
            stdout,
            SetCursorStyle::DefaultUserShape,
            crossterm::cursor::Show
        );
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        Self::restore(self.enhanced, self.mouse);
    }
}

/// Terminal events come from a blocking reader thread.
fn spawn_input(tx: mpsc::UnboundedSender<AppEvent>) {
    std::thread::spawn(move || {
        loop {
            match crossterm::event::poll(Duration::from_millis(200)) {
                Ok(true) => match crossterm::event::read() {
                    Ok(event) => {
                        if tx.send(AppEvent::Input(event)).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Ok(false) => {
                    if tx.is_closed() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let cwd = match &args.cwd {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().context("could not read the current directory")?,
    };
    let cwd = cwd.canonicalize().unwrap_or(cwd);
    let url = engine_url(&args, &cwd);

    let (tx, mut rx) = mpsc::unbounded_channel();
    eprintln!("harness-tui: connecting to {url}…");
    let engine = Engine::connect(&url, tx.clone()).await?;

    let config = Config {
        cwd: cwd.to_string_lossy().into_owned(),
        session: args.session.clone(),
        model: args.model.clone(),
        agent: args.agent.clone(),
        vim: !args.no_vim,
    };
    let mut app = App::new(engine.clone(), tx.clone(), &config);

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        TerminalGuard::restore(true, true);
        hook(info);
    }));
    let (guard, mut terminal) = TerminalGuard::enter(!args.no_mouse)?;
    spawn_input(tx);
    app.start(config.session);

    let mut tick = tokio::time::interval(TICK);
    let mut block_cursor: Option<bool> = None;
    let result: Result<()> = async {
        loop {
            app.sync();
            terminal.draw(|frame| ui::draw(frame, &mut app))?;
            // A block cursor in NORMAL mode, a bar while typing, as in vim.
            let block = app.vim
                && app.view == View::Chat
                && app.focus == Focus::Composer
                && app.mode == Mode::Normal
                && app.command_line.is_none()
                && app.popup.is_none();
            if block_cursor != Some(block) {
                let style = if block {
                    SetCursorStyle::SteadyBlock
                } else {
                    SetCursorStyle::SteadyBar
                };
                execute!(terminal.backend_mut(), style)?;
                block_cursor = Some(block);
            }
            tokio::select! {
                event = rx.recv() => match event {
                    Some(event) => app.handle(event),
                    None => break,
                },
                _ = tick.tick() => app.handle(AppEvent::Tick),
            }
            while let Ok(event) = rx.try_recv() {
                app.handle(event);
            }
            if app.should_quit {
                break;
            }
        }
        Ok(())
    }
    .await;

    drop(terminal);
    drop(guard);
    engine.shutdown();
    if let Some(id) = &app.current {
        println!("harness-tui: session {id}");
    }
    result
}
