//! `harness-tui`: a terminal client for the iii agent harness.
//!
//! The TUI is one more iii worker. It sends turns with `harness::send`,
//! renders sessions from session-manager reads and events, and reads traces
//! from the engine: the same contract the web console uses, so both can
//! follow the same conversation at once.

mod app;
mod composer;
mod demo;
mod engine;
mod event;
mod folder;
mod graphics;
mod images;
mod intro;
mod markdown;
mod mermaid;
mod model;
mod present;
mod terminal_input;
mod text;
mod theme;
mod traces;
mod ui;

use std::io::{self, Stdout, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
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

use crate::app::{Config, Focus, Mode, View, workspace::Workspace};
use crate::engine::Engine;
use crate::event::AppEvent;

const DEFAULT_ENGINE_URL: &str = "ws://127.0.0.1:49134";
const TICK: Duration = Duration::from_millis(120);
/// How long quitting waits for messages still on their way.
const QUIT_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Parser)]
#[command(
    name = "harness-tui",
    version,
    about = "Terminal UI for the iii agent harness"
)]
struct Args {
    /// Try interactive examples without connecting to an engine.
    #[arg(long)]
    demo: bool,
    /// Engine WebSocket URL. Falls back to III_URL, then to `engine.url` in
    /// the nearest worker-compose.yaml, then to ws://127.0.0.1:49134.
    #[arg(long)]
    engine_url: Option<String>,
    /// Open this session instead of the last conversation in this folder.
    /// Wins over --new.
    #[arg(long, short)]
    session: Option<String>,
    /// Start a new conversation instead of reopening the last one of this
    /// folder.
    #[arg(long, short)]
    new: bool,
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

/// What startup opens.
#[derive(Debug, PartialEq, Eq)]
enum Start {
    Session(String),
    New,
    /// The folder's last conversation, or a new one when it has none.
    LastInFolder,
}

/// `--session` names the conversation, so it wins over `--new`; either one
/// skips the folder lookup.
fn start_of(session: Option<&str>, new: bool) -> Start {
    match (session, new) {
        (Some(id), _) => Start::Session(id.to_string()),
        (None, true) => Start::New,
        (None, false) => Start::LastInFolder,
    }
}

/// Button presses and the wheel, in SGR encoding; no motion tracking, so
/// moving the pointer does not redraw the screen.
const MOUSE_ON: &[u8] = b"\x1b[?1000h\x1b[?1006h";
const MOUSE_OFF: &[u8] = b"\x1b[?1006l\x1b[?1000l";

/// `engine.url` from a worker-compose.yaml in `dir` or one of its parents.
fn compose_engine_url(dir: &Path) -> Option<String> {
    dir.ancestors().take(6).find_map(|d| {
        let file = std::fs::read_to_string(d.join("worker-compose.yaml")).ok()?;
        engine_url_from_compose(&file)
    })
}

/// The text before a YAML comment: a `#` outside quotes that starts the line
/// or follows whitespace. No YAML dependency for one key.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && previous.is_whitespace() => return &line[..i],
            None => {}
        }
        previous = c;
    }
    line
}

/// `engine.url` in the text of a worker-compose.yaml.
fn engine_url_from_compose(file: &str) -> Option<String> {
    let mut in_engine = false;
    for raw in file.lines() {
        let line = strip_comment(raw);
        if line.trim().is_empty() {
            continue;
        }
        if !line.starts_with([' ', '\t']) {
            in_engine = line.trim_end() == "engine:";
            continue;
        }
        if in_engine && let Some(url) = line.trim().strip_prefix("url:") {
            let url = url.trim().trim_matches(['"', '\'']);
            return (!url.is_empty()).then(|| url.to_string());
        }
    }
    None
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

// What the terminal setup acquired, so a restore undoes exactly that, from
// the guard's drop or from the panic hook, whichever runs first.
static RAW_MODE: AtomicBool = AtomicBool::new(false);
/// The alternate screen and bracketed paste, entered together.
static ALT_SCREEN: AtomicBool = AtomicBool::new(false);
static KEYBOARD_FLAGS: AtomicBool = AtomicBool::new(false);
static MOUSE: AtomicBool = AtomicBool::new(false);
/// Set by the first restore: the panic hook and the drop never both write.
static RESTORED: AtomicBool = AtomicBool::new(false);

struct TerminalGuard;

impl TerminalGuard {
    /// Acquire the terminal modes one by one. The guard exists from the
    /// first one on, so a failure halfway still restores what was set.
    fn enter(mouse: bool) -> Result<(Self, Terminal<CrosstermBackend<Stdout>>)> {
        RESTORED.store(false, Ordering::SeqCst);
        enable_raw_mode().context("could not switch the terminal to raw mode")?;
        RAW_MODE.store(true, Ordering::SeqCst);
        let guard = Self;
        let mut stdout = io::stdout();
        // Flagged before the write: undoing a mode a partial write did not
        // reach is a no-op for the terminal.
        ALT_SCREEN.store(true, Ordering::SeqCst);
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
        if matches!(supports_keyboard_enhancement(), Ok(true)) {
            KEYBOARD_FLAGS.store(true, Ordering::SeqCst);
            execute!(
                stdout,
                PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
            )?;
        }
        if mouse {
            MOUSE.store(true, Ordering::SeqCst);
            stdout.write_all(MOUSE_ON)?;
            stdout.flush()?;
        }
        let terminal = Terminal::new(CrosstermBackend::new(stdout))?;
        Ok((guard, terminal))
    }

    /// Undo the acquired modes, once.
    fn restore() {
        if RESTORED.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut stdout = io::stdout();
        if MOUSE.swap(false, Ordering::SeqCst) {
            let _ = stdout.write_all(MOUSE_OFF);
            let _ = stdout.flush();
        }
        if KEYBOARD_FLAGS.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, PopKeyboardEnhancementFlags);
        }
        if ALT_SCREEN.swap(false, Ordering::SeqCst) {
            let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
            let _ = execute!(
                stdout,
                SetCursorStyle::DefaultUserShape,
                crossterm::cursor::Show
            );
        }
        if RAW_MODE.swap(false, Ordering::SeqCst) {
            let _ = disable_raw_mode();
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        Self::restore();
    }
}

/// Terminal events come from a blocking reader thread. A read error ends
/// the app: without input the person could not even quit.
fn spawn_input(tx: mpsc::UnboundedSender<AppEvent>) {
    std::thread::spawn(move || {
        let mut input = terminal_input::Input::default();
        let emit = |message| {
            let _ = tx.send(message);
        };
        while !tx.is_closed() {
            let event = match crossterm::event::poll(input.poll_timeout()) {
                Ok(true) => crossterm::event::read(),
                Ok(false) => {
                    input.idle(emit);
                    continue;
                }
                Err(error) => Err(error),
            };
            match event {
                Ok(event) => input.route(event, emit),
                Err(error) => {
                    emit(AppEvent::InputError(error.to_string()));
                    break;
                }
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
    let engine = if args.demo {
        demo::Examples::idle(tx.clone())
    } else {
        eprintln!("harness-tui: connecting to {url}…");
        Engine::connect(&url, tx.clone()).await?
    };
    let cwd_text = cwd.to_string_lossy().into_owned();

    // The folder's last conversation is read before the terminal switches
    // to the UI.
    let (session, notice) = match if args.demo {
        Start::New
    } else {
        start_of(args.session.as_deref(), args.new)
    } {
        Start::Session(id) => (Some(id), None),
        Start::New => (None, None),
        Start::LastInFolder => {
            eprintln!(
                "harness-tui: opening the last conversation in {}…",
                cwd.display()
            );
            let found = folder::last_conversation(&engine, &cwd_text)
                .await
                .map_err(|error| format!("{error:#}"));
            folder::after_lookup(found)
        }
    };

    let config = Config {
        cwd: cwd_text,
        session,
        model: args.model.clone(),
        agent: args.agent.clone(),
        vim: !args.no_vim,
    };
    let (side_tx, mut side_rx) = mpsc::unbounded_channel();
    let mut workspace = Workspace::new(engine.clone(), tx.clone(), side_tx, &config);

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A diagram renderer's panic is caught and its source shown: the
        // UI goes on, and the message would be printed over it.
        if mermaid::panic_is_caught() {
            return;
        }
        TerminalGuard::restore();
        hook(info);
    }));
    let (guard, mut terminal) = TerminalGuard::enter(!args.no_mouse)?;
    graphics::Graphics::query(terminal.backend_mut())?;
    let mut displayed = graphics::Display::default();
    spawn_input(tx);
    if !args.demo {
        workspace.main.start(config.session.clone());
    }
    let mut demo = args.demo.then(demo::Demo::default);
    if let Some((text, tone)) = notice {
        workspace.main.notify(text, tone);
    }

    let mut tick = tokio::time::interval(TICK);
    let mut block_cursor: Option<bool> = None;
    let mut intro_started = (!args.demo).then(Instant::now);
    let result: Result<()> = async {
        loop {
            let intro_elapsed = intro_started
                .map(|start| start.elapsed())
                .filter(|&elapsed| elapsed < intro::DURATION);
            terminal.draw(|frame| {
                if let Some(example) = &mut demo {
                    example.draw(frame);
                } else if let Some(elapsed) = intro_elapsed {
                    intro::draw(frame, elapsed);
                } else {
                    intro_started = None;
                    workspace.draw(frame);
                }
            })?;
            let app = workspace.active();
            if let Some(graphics) = app.graphics {
                let target = match app.popup.as_ref().filter(|_| demo.is_none()) {
                    Some(app::Popup::Detail {
                        preview: Some(app::preview::Preview::Ready(ticket, picture)),
                        ..
                    }) => Some((*ticket, picture)),
                    _ => None,
                };
                if displayed.sync(terminal.backend_mut(), graphics, target)? {
                    workspace.pixels_released();
                }
            }
            let app = workspace.active();
            // A block cursor in NORMAL mode, a bar while typing, as in vim.
            let block = demo.is_none()
                && app.vim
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
            let animate = intro_elapsed.is_some()
                || match &demo {
                    Some(example) => example.animating_transition(),
                    None => workspace.animating_transition(),
                };
            let first = tokio::select! {
                event = rx.recv() => match event {
                    Some(event) => Some(event),
                    None => break,
                },
                Some(event) = side_rx.recv() => {
                    workspace.handle_side(event);
                    None
                },
                _ = tick.tick() => Some(AppEvent::Tick),
                _ = tokio::time::sleep(intro::FRAME_TIME), if animate => None,
            };
            for event in first
                .into_iter()
                .chain(std::iter::from_fn(|| rx.try_recv().ok()))
            {
                if let AppEvent::InputError(error) = event {
                    bail!("could not read the terminal: {error}");
                }
                if intro_started.is_some()
                    && let AppEvent::Input(input) = &event
                    && intro::dismisses(input)
                {
                    intro_started = None;
                }
                if let Some(example) = &mut demo {
                    match event {
                        AppEvent::Input(input) => {
                            if example.input(input, &config) {
                                demo = None;
                                if args.demo {
                                    break;
                                }
                            }
                            continue;
                        }
                        AppEvent::Tick => example.tick(),
                        _ => {}
                    }
                }
                workspace.handle(event);
                if workspace.take_demo_request() {
                    demo = Some(demo::Demo::default());
                }
            }
            if workspace.active().should_quit || args.demo && demo.is_none() {
                break;
            }
        }
        Ok(())
    }
    .await;

    if let Some(graphics) = workspace.main.graphics {
        let _ = displayed.sync(terminal.backend_mut(), graphics, None);
    }
    drop(terminal);
    drop(guard);
    // Quitting never loses a message on its way: input is no longer read,
    // sends still in flight get a moment to settle, and what does not go
    // out is kept as its conversation's draft.
    workspace.begin_quit();
    if workspace.sending() {
        eprintln!("harness-tui: waiting for messages on their way…");
    }
    let deadline = tokio::time::Instant::now() + QUIT_WAIT;
    while workspace.sending() {
        tokio::select! {
            event = rx.recv() => match event {
                Some(AppEvent::Input(_) | AppEvent::InputError(_)) => {}
                Some(event) => workspace.handle(event),
                None => break,
            },
            Some(event) = side_rx.recv() => workspace.handle_side(event),
            () = tokio::time::sleep_until(deadline) => break,
        }
    }
    let drafts = workspace.flush_drafts().await;
    engine.shutdown();
    if let Some(id) = &workspace.main.current {
        println!("harness-tui: session {id}");
    }
    result.and(drafts)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{Args, Start, engine_url_from_compose, start_of};

    #[test]
    fn n_is_short_for_new() {
        let args = Args::try_parse_from(["harness-tui", "-n"]).map(|a| a.new);
        assert!(matches!(args, Ok(true)));
    }

    #[test]
    fn without_flags_startup_looks_up_the_folder() {
        assert_eq!(start_of(None, false), Start::LastInFolder);
    }

    #[test]
    fn new_skips_the_folder_lookup() {
        assert_eq!(start_of(None, true), Start::New);
    }

    #[test]
    fn session_wins_over_new() {
        assert_eq!(start_of(Some("s1"), true), Start::Session("s1".to_string()));
    }

    #[test]
    fn compose_url_ignores_yaml_comments() {
        let file = "# compose\nengine: # the engine\n  url: ws://x:1 # local\nworkers: []\n";
        assert_eq!(engine_url_from_compose(file), Some("ws://x:1".to_string()));
    }

    #[test]
    fn compose_url_keeps_a_hash_inside_quotes() {
        let file = "engine:\n  url: \"ws://x:1/#a b\"\n";
        assert_eq!(
            engine_url_from_compose(file),
            Some("ws://x:1/#a b".to_string())
        );
    }
}
