//! Interactive examples run the ordinary workspace against an in-memory engine.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use crossterm::event::{Event, KeyCode, KeyEventKind};
use ratatui::{
    Frame,
    layout::Rect,
    text::Line,
    widgets::{Block, Borders, Clear, Paragraph},
};
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

use crate::app::{Config, Focus, workspace::Workspace};
use crate::engine::Engine;
use crate::event::{AppEvent, Topic};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scene {
    Side,
    Tools,
    Workers,
    Changes,
}

const SCENES: &[(Scene, &str, &str)] = &[
    (
        Scene::Side,
        "Side chat",
        "s open side chat · F3 switch pane",
    ),
    (
        Scene::Tools,
        "Tool activity",
        "Watch tools finish · Enter expands the selected call",
    ),
    (
        Scene::Workers,
        "Subworkers",
        "Ctrl-S sessions · → workers · Enter open · ← return",
    ),
    (
        Scene::Changes,
        "Review changes",
        "Ctrl-K actions · Review changes · s ask about a change",
    ),
];
const ROOT: &str = "demo-main";
const SIDE: &str = "demo-side";
const WORKER: &str = "demo-review";

fn message(id: &str, role: &str, content: Value) -> Value {
    json!({"entry_id":id,"message":{"role":role,"content":content}})
}

fn answer(id: &str, text: &str) -> Value {
    message(id, "assistant", json!([{"type":"text","text":text}]))
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    message(
        id,
        "assistant",
        json!([{"type":"function_call","id":id,"function_id":name,"arguments":arguments}]),
    )
}

fn result(id: &str, body: Value) -> Value {
    json!({"entry_id":format!("{id}-result"),"message":{"role":"function_result","function_call_id":id,"content":[{"type":"text","text":body.to_string()}]}})
}

/// The entries a `session::messages-range` request names: its `entry_ids`,
/// or the inclusive span from `from_entry_id` to `to_entry_id`, an absent
/// end left open. A review of one turn reads only that turn, so an edit
/// seeded earlier never shows under a later reply. An end missing from the
/// history reads nothing.
fn range(history: &[Value], request: &Value) -> Vec<Value> {
    if let Some(ids) = request["entry_ids"].as_array() {
        return history
            .iter()
            .filter(|entry| ids.contains(&entry["entry_id"]))
            .cloned()
            .collect();
    }
    let at = |key: &str, open: usize| match request[key].as_str() {
        None => Some(open),
        Some(id) => history.iter().position(|entry| entry["entry_id"] == id),
    };
    at("from_entry_id", 0)
        .zip(at("to_entry_id", history.len().saturating_sub(1)))
        .and_then(|(from, to)| history.get(from..=to))
        .map_or_else(Vec::new, <[Value]>::to_vec)
}

struct Data {
    sessions: HashMap<String, Value>,
    history: HashMap<String, Vec<Value>>,
}

pub(crate) struct Examples {
    data: Mutex<Data>,
    tx: UnboundedSender<AppEvent>,
}

impl Examples {
    fn new(scene: Scene, tx: UnboundedSender<AppEvent>) -> Self {
        let mut sessions = HashMap::new();
        for (id, title, kind, metadata) in [
            (ROOT, "Review the retry policy", "user", json!({})),
            (SIDE, "Side chat", "user", json!({"side_chat_of":ROOT})),
            (
                WORKER,
                "Migration",
                "automation",
                json!({"parent_session_id":ROOT}),
            ),
            (
                "demo-tests",
                "Tests",
                "automation",
                json!({"parent_session_id":ROOT}),
            ),
        ] {
            sessions.insert(id.to_owned(),json!({"session_id":id,"title":title,"kind":kind,"metadata":metadata,
            "message_count":2,"status":if scene==Scene::Tools && id==ROOT || id!=ROOT && id!=SIDE {"working"} else {"done"}}));
        }
        let root = match scene {
            Scene::Tools => vec![
                message(
                    "start",
                    "user",
                    json!("Read the retry policy and run its tests."),
                ),
                call("read", "coder::read-file", json!({"path":"src/retry.rs"})),
            ],
            Scene::Changes => vec![
                message("start", "user", json!("Increase the retry limit.")),
                call(
                    "edit",
                    "coder::update-file",
                    json!({"files":[{"path":"src/retry.rs","ops":[{"pattern":"const LIMIT: u8 = 2;","replacement":"const LIMIT: u8 = 4;"},{"op":"insert","at_line":8,"content":"// Retry transient failures."}]}]}),
                ),
                result("edit", json!({"results":[{"success":true}]})),
                answer("ready", "The retry policy now allows four attempts."),
            ],
            _ => vec![
                message("start", "user", json!("Review the retry policy.")),
                answer(
                    "ready",
                    "The first retry waits 200 ms. Each subsequent delay doubles.",
                ),
            ],
        };
        let history = HashMap::from([
            (ROOT.to_owned(), root),
            (SIDE.into(), Vec::new()),
            (WORKER.into(), Vec::new()),
        ]);
        Self {
            data: Mutex::new(Data { sessions, history }),
            tx,
        }
    }

    pub fn idle(tx: UnboundedSender<AppEvent>) -> Engine {
        Engine::demo(Arc::new(Self::new(Scene::Side, tx)))
    }

    fn push(&self, data: &mut Data, id: &str, mut entry: Value) {
        data.history
            .entry(id.into())
            .or_default()
            .push(entry.clone());
        entry["session_id"] = json!(id);
        let _ = self.tx.send(AppEvent::Engine(Topic::MessageAdded, entry));
    }

    fn status(&self, data: &mut Data, id: &str, status: &str, reason: Option<&str>) {
        if let Some(meta) = data.sessions.get_mut(id) {
            meta["status"] = json!(status);
            meta["status_reason"] = json!(reason);
            let _ = self
                .tx
                .send(AppEvent::Engine(Topic::SessionStatus, meta.clone()));
        }
    }

    fn step(&self, scene: Scene, step: usize) {
        let Ok(mut data) = self.data.lock() else {
            return;
        };
        match (scene, step) {
            (Scene::Tools, 0) => {
                self.push(&mut data, ROOT, result("read", json!({"lines_returned":8})));
                self.push(
                    &mut data,
                    ROOT,
                    call("tests", "shell::exec", json!({"command":"cargo test"})),
                );
            }
            (Scene::Tools, 1) => {
                self.push(&mut data,ROOT,result("tests",json!({"exit_code":0,"stdout":"test result: ok. 12 passed; 0 failed; 0 ignored"})));
                self.push(
                    &mut data,
                    ROOT,
                    answer("next", "Now checking the release profile."),
                );
                self.push(
                    &mut data,
                    ROOT,
                    call(
                        "check",
                        "shell::exec",
                        json!({"command":"cargo check --release"}),
                    ),
                );
            }
            (Scene::Tools, 2) => {
                self.push(
                    &mut data,
                    ROOT,
                    result(
                        "check",
                        json!({"exit_code":1,"stderr":"error: missing feature retry","stdout":""}),
                    ),
                );
                self.status(&mut data, ROOT, "done", None);
            }
            (Scene::Workers, 0) => {
                self.push(&mut data,WORKER,call("ask","harness::ask",json!({"questions":[{"header":"Migration","question":"Which retry policy should we use?","options":[{"label":"Exponential"},{"label":"Fixed"}]}]})));
                self.push(&mut data, WORKER, result("ask", json!("shown")));
                self.status(&mut data, WORKER, "done", Some("awaiting answer"));
                self.status(&mut data, "demo-tests", "done", None);
            }
            _ => {}
        }
    }

    pub fn call(&self, function: &str, payload: Value) -> Result<Value> {
        let mut data = self
            .data
            .lock()
            .map_err(|_| anyhow!("Demo session unavailable"))?;
        let id = payload["session_id"].as_str().unwrap_or(ROOT);
        Ok(match function {
            "session::list" => json!({"sessions":data.sessions.values().collect::<Vec<_>>()}),
            "session::get" => json!({"meta":data.sessions.get(id)}),
            "session::messages-tail" => {
                json!({"messages":data.history.get(id).cloned().unwrap_or_default(),"has_more":false})
            }
            "session::messages-range" => {
                let history = data.history.get(id).map(Vec::as_slice).unwrap_or_default();
                json!({"messages":range(history, &payload)})
            }
            "session::set-draft" => {
                if let Some(meta) = data.sessions.get_mut(id) {
                    meta["draft"] = payload["draft"].clone();
                }
                json!({})
            }
            "harness::session-tree" => {
                json!({"sessions":[{"session_id":ROOT,"depth":0},{"session_id":WORKER,"depth":1},{"session_id":"demo-tests","depth":1}]})
            }
            "harness::side-chat::open" => json!({"session_id":SIDE}),
            "harness::side-chat::close" => json!({}),
            "harness::status" => {
                json!({"status":data.sessions.get(id).and_then(|s|s["status"].as_str()),"queued":[]})
            }
            "harness::send" => {
                let mid = payload
                    .pointer("/options/metadata/message_id")
                    .and_then(Value::as_str)
                    .unwrap_or("local");
                // Published under the id session-manager gives an idempotent
                // send, which the pane's "sending…" echo waits for.
                self.push(
                    &mut data,
                    id,
                    message(&format!("e_idem_{mid}"), "user", payload["message"].clone()),
                );
                self.push(
                    &mut data,
                    id,
                    answer(
                        &format!("{mid}-reply"),
                        "Example reply recorded in this local session.",
                    ),
                );
                self.status(&mut data, id, "done", None);
                json!({"session_id":id,"queued":false})
            }
            "harness::context-items" => {
                json!({"session_id":id,"side_chats":[{"session_id":SIDE,"title":"Side chat"}]})
            }
            "router::models::list"
            | "router::provider::list"
            | "directory::agents::list"
            | "directory::skills::list"
            | "engine::functions::list"
            | "harness::observers::list"
            | "approval::get-settings"
            | "approval::list-pending" => json!({}),
            _ => bail!("{function} is unavailable in this local demo"),
        })
    }
}

struct Session {
    workspace: Workspace,
    main_rx: UnboundedReceiver<AppEvent>,
    side_rx: UnboundedReceiver<AppEvent>,
    examples: Arc<Examples>,
    start: Instant,
    next: usize,
    focus_message: bool,
}

/// Where a key press goes in the demo.
#[derive(Debug, PartialEq, Eq)]
enum Route {
    /// Leave the demo.
    Exit,
    /// Close the scene and show the examples menu.
    Menu,
    /// The examples menu handles it.
    Choose,
    /// The open scene's workspace handles it.
    Workspace,
}

/// F4 returns to the examples menu from a scene. Every other key of an open
/// scene, Esc included, reaches its workspace, so a dialog's "Esc back"
/// works there; the menu is the one place Esc exits.
fn route(scene_open: bool, code: KeyCode) -> Route {
    match (scene_open, code) {
        (true, KeyCode::F(4)) => Route::Menu,
        (true, _) => Route::Workspace,
        (false, KeyCode::Esc | KeyCode::Char('q')) => Route::Exit,
        (false, _) => Route::Choose,
    }
}

#[derive(Default)]
pub(crate) struct Demo {
    selected: usize,
    session: Option<Session>,
}

impl Demo {
    fn start(&mut self, config: &Config) {
        let scene = SCENES[self.selected].0;
        let (tx, main_rx) = mpsc::unbounded_channel();
        let (side, side_rx) = mpsc::unbounded_channel();
        let examples = Arc::new(Examples::new(scene, tx.clone()));
        let mut workspace = Workspace::new(Engine::demo(examples.clone()), tx, side, config);
        workspace.main.start(Some(ROOT.into()));
        self.session = Some(Session {
            workspace,
            main_rx,
            side_rx,
            examples,
            start: Instant::now(),
            next: 0,
            focus_message: scene != Scene::Workers,
        });
    }

    /// True when the demo should return to the live workspace or exit the CLI.
    pub fn input(&mut self, event: Event, config: &Config) -> bool {
        if let Event::Key(key) = &event
            && key.kind != KeyEventKind::Release
        {
            match route(self.session.is_some(), key.code) {
                Route::Exit => return true,
                Route::Menu => {
                    self.session = None;
                    return false;
                }
                Route::Workspace => {}
                Route::Choose => {
                    match key.code {
                        KeyCode::Up | KeyCode::Char('k') => {
                            self.selected = self.selected.saturating_sub(1)
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            self.selected = (self.selected + 1).min(SCENES.len() - 1)
                        }
                        KeyCode::Enter => self.start(config),
                        KeyCode::Char(c @ '1'..='4') => {
                            self.selected = c as usize - '1' as usize;
                            self.start(config);
                        }
                        _ => {}
                    }
                    return false;
                }
            }
        }
        if let Some(s) = &mut self.session {
            s.workspace.handle(AppEvent::Input(event));
            return s.workspace.active().should_quit;
        }
        false
    }

    pub fn animating_transition(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.workspace.animating_transition())
    }

    pub fn tick(&mut self) {
        if let Some(s) = &mut self.session {
            let scene = SCENES[self.selected].0;
            while let Some(&ms) = [800, 5200, 6800].get(s.next) {
                if s.start.elapsed().as_millis() < ms {
                    break;
                }
                s.examples.step(scene, s.next);
                s.next += 1;
            }
            s.workspace.handle(AppEvent::Tick);
        }
    }

    pub fn draw(&mut self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if let Some(s) = &mut self.session {
            while let Ok(e) = s.main_rx.try_recv() {
                s.workspace.handle(e);
            }
            while let Ok(e) = s.side_rx.try_recv() {
                s.workspace.handle_side(e);
            }
            if s.focus_message && s.workspace.main.transcript.loaded {
                s.workspace.main.sync();
                s.workspace.main.focus = Focus::Transcript;
                s.workspace.main.select_last();
                s.focus_message = false;
            }
            s.workspace.draw(frame);
            // A tall review dialog can start on the first row. Keep its title visible.
            let y = if s.workspace.active().popup.is_some() {
                area.bottom().saturating_sub(1)
            } else {
                area.y
            };
            let line = Rect::new(area.x, y, area.width, area.height.min(1));
            frame.render_widget(Clear, line);
            frame.render_widget(
                Paragraph::new(format!(
                    " DEMO · F4 returns to the menu · {}",
                    SCENES[self.selected].2
                ))
                .style(theme::accent()),
                line,
            );
        } else {
            let box_area = crate::ui::centered(area, 60, 10);
            let mut rows = vec![Line::default()];
            rows.extend(SCENES.iter().enumerate().map(|(n, (_, title, _))| {
                Line::styled(
                    format!(
                        " {}  {}  {title}",
                        if n == self.selected { "›" } else { " " },
                        n + 1
                    ),
                    if n == self.selected {
                        theme::accent()
                    } else {
                        theme::muted()
                    },
                )
            }));
            rows.extend([
                Line::default(),
                Line::from("  ↑↓ choose · Enter open · Esc exit"),
            ]);
            frame.render_widget(
                Paragraph::new(rows).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(theme::accent())
                        .title(" Local demos "),
                ),
                box_area,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry ids of a `messages` answer, in order.
    fn ids(answer: &Value) -> Vec<&str> {
        answer["messages"].as_array().map_or_else(Vec::new, |rows| {
            rows.iter().filter_map(|e| e["entry_id"].as_str()).collect()
        })
    }

    #[test]
    fn a_range_read_answers_only_the_entries_it_names() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let examples = Examples::new(Scene::Changes, tx);
        let read = |request: Value| examples.call("session::messages-range", request).unwrap();
        let turn =
            read(json!({"session_id":ROOT,"from_entry_id":"edit-result","to_entry_id":"ready"}));
        let named = read(json!({"session_id":ROOT,"entry_ids":["ready","start"]}));
        assert_eq!(
            (ids(&turn), ids(&named)),
            (vec!["edit-result", "ready"], vec!["start", "ready"])
        );
    }

    #[test]
    fn a_sent_message_is_published_under_the_id_its_echo_waits_for() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let examples = Examples::new(Scene::Side, tx);
        let send =
            json!({"session_id":ROOT,"message":"hi","options":{"metadata":{"message_id":"m1"}}});
        examples.call("harness::send", send).unwrap();
        let mut added = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if let AppEvent::Engine(Topic::MessageAdded, entry) = event {
                added.push(entry["entry_id"].as_str().unwrap_or_default().to_string());
            }
        }
        assert_eq!(added, ["e_idem_m1", "m1-reply"]);
    }

    #[test]
    fn esc_reaches_an_open_scene_and_exits_only_from_the_menu() {
        let routes = [
            route(true, KeyCode::Esc),
            route(true, KeyCode::F(4)),
            route(false, KeyCode::Esc),
        ];
        assert_eq!(routes, [Route::Workspace, Route::Menu, Route::Exit]);
    }
}
