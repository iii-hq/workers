//! Application state and everything that changes it: keys, live engine
//! events and the answers to background calls. Drawing lives in `ui`.

use std::collections::HashSet;
use std::future::Future;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

use crate::composer::Composer;
use crate::engine::{Engine, SLOW_CALL_TIMEOUT_MS, Subscription, session_filter};
use crate::event::{AppEvent, Reply, Topic};
use crate::model::{
    AgentInfo, Approval, AskLookup, AskQuestion, ContextReport, Entry, Item, ModelInfo,
    ProviderInfo, QueuedMessage, SessionList, SessionMeta, SkillInfo, StatusReport, TailPage, Tone,
    Transcript, TreeNode, build_items, entries_from, pending_ask,
};
use crate::text::{self, now_ms};
use crate::traces::{self, SpanNode, TraceSummary, TracesState};
use crate::ui::TranscriptCache;

/// The structural floor the console sends too: everything through
/// `agent_call`, minus the control plane a chat must not drive.
const FUNCTION_DENY: &[&str] = &[
    "approval::*",
    "configuration::register",
    "configuration::ensure",
    "shell::workspace::*",
];

pub const EFFORTS: &[&str] = &[
    "default", "off", "minimal", "low", "medium", "high", "xhigh",
];

const SLASH_COMMANDS: &[(&str, &str)] = &[
    ("/compact", "resumir a conversa e liberar contexto"),
    ("/new", "nova conversa"),
    ("/model", "trocar o modelo"),
    ("/effort", "nível de raciocínio"),
    ("/agent", "perfil de agente da próxima conversa"),
    ("/tree", "sub-agentes desta conversa"),
    ("/traces", "explorador de traces"),
    ("/rename", "renomear a conversa"),
    ("/fork", "bifurcar a conversa"),
    ("/help", "atalhos de teclado"),
    ("/quit", "sair"),
];

const COMMANDS: &[(&str, &str, &str)] = &[
    ("new", "Nova conversa", "Ctrl-N"),
    ("model", "Trocar modelo", "Ctrl-P"),
    ("effort", "Nível de raciocínio", "Ctrl-E"),
    ("agent", "Perfil de agente (próxima conversa)", ""),
    ("compact", "Compactar conversa", "/compact"),
    ("tree", "Sub-agentes desta conversa", "Ctrl-G"),
    ("parent", "Ir para a sessão pai", ""),
    ("traces", "Traces", "Ctrl-T"),
    ("session-traces", "Traces desta conversa", ""),
    ("approvals", "Aprovações pendentes", "Ctrl-Y"),
    ("queue", "Remover mensagem da fila", ""),
    ("rename", "Renomear conversa", ""),
    ("fork", "Bifurcar conversa", ""),
    ("delete", "Apagar conversa", ""),
    ("stop", "Parar turno", "Esc"),
    ("reload", "Recarregar", ""),
    ("sidebar", "Mostrar/ocultar conversas", "Ctrl-B"),
    ("help", "Atalhos de teclado", "F1"),
    ("quit", "Sair", "Ctrl-C"),
];

pub struct Config {
    pub cwd: String,
    pub session: Option<String>,
    pub model: Option<String>,
    pub agent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Composer,
    Transcript,
    Sidebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Chat,
    Traces,
}

pub struct Notice {
    pub text: String,
    pub tone: Tone,
    at: Instant,
}

#[derive(Debug, Clone)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Command,
    Model,
    Effort,
    Agent,
    Tree,
    Queue,
}

pub struct Picker {
    pub title: String,
    pub items: Vec<PickItem>,
    pub query: String,
    pub sel: usize,
    pub purpose: Purpose,
}

impl Picker {
    fn new(title: &str, purpose: Purpose, items: Vec<PickItem>) -> Self {
        Self {
            title: title.to_string(),
            items,
            query: String::new(),
            sel: 0,
            purpose,
        }
    }

    /// Indices of the items whose label or detail holds every query word.
    pub fn filtered(&self) -> Vec<usize> {
        let words: Vec<String> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let hay = format!("{} {}", item.label, item.detail).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn chosen(&self) -> Option<&PickItem> {
        self.filtered()
            .get(self.sel)
            .and_then(|&i| self.items.get(i))
    }
}

pub enum ConfirmAction {
    Delete(String),
}

pub enum Popup {
    Help,
    Picker(Picker),
    Approvals {
        sel: usize,
    },
    Confirm {
        message: String,
        action: ConfirmAction,
    },
    Rename {
        input: Composer,
        session_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestKind {
    Slash,
    File,
}

pub struct Suggest {
    pub kind: SuggestKind,
    pub start: usize,
    pub query: String,
    pub items: Vec<PickItem>,
    pub sel: usize,
}

pub struct AskState {
    pub call_id: String,
    pub questions: Vec<AskQuestion>,
    pub index: usize,
    /// Option cursor; `options.len()` is the free-text "Outro".
    pub sel: usize,
    pub checked: Vec<bool>,
    pub answers: Vec<String>,
    /// The composer holds the free-text answer to the current question.
    pub typing_other: bool,
}

impl AskState {
    fn new(call_id: String, questions: Vec<AskQuestion>) -> Self {
        let checked = vec![false; questions.first().map_or(0, |q| q.options.len())];
        Self {
            call_id,
            questions,
            index: 0,
            sel: 0,
            checked,
            answers: Vec::new(),
            typing_other: false,
        }
    }

    pub fn question(&self) -> Option<&AskQuestion> {
        self.questions.get(self.index)
    }
}

pub struct App {
    pub engine: Engine,
    tx: UnboundedSender<AppEvent>,
    pub cwd: String,
    pub should_quit: bool,
    pub view: View,
    pub focus: Focus,
    pub show_sidebar: bool,

    pub sessions: Vec<SessionMeta>,
    pub sessions_loaded: bool,
    pub sidebar_sel: usize,
    sessions_refresh_due: Option<Instant>,

    pub current: Option<String>,
    /// A session this TUI minted that has not run a turn yet: the agent
    /// profile still applies to it.
    fresh: bool,
    pub transcript: Transcript,
    pub items: Vec<Item>,
    items_version: u64,
    pub sel_item: Option<usize>,
    pub expanded: HashSet<String>,
    /// Lines scrolled up from the bottom; 0 follows the newest line.
    pub scroll: usize,
    /// Bumped when what the transcript draws changes without new entries.
    pub view_version: u64,
    pub reveal_selection: bool,
    pub cache: TranscriptCache,
    transcript_subs: Vec<Subscription>,
    pub pending_user: Option<(String, String)>,
    pub queued: Vec<QueuedMessage>,
    pub context: Option<ContextReport>,
    fetching: HashSet<String>,

    pub composer: Composer,
    history: Vec<String>,
    history_pos: Option<usize>,

    pub models: Vec<ModelInfo>,
    pub providers: Vec<ProviderInfo>,
    pub agents: Vec<AgentInfo>,
    pub skills: Vec<SkillInfo>,
    /// The model the next send names, as `provider::model`.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub agent: String,
    approval_gate: bool,

    pub popup: Option<Popup>,
    pub suggest: Option<Suggest>,
    pub ask: Option<AskState>,
    dismissed_asks: HashSet<String>,
    pub approvals: Vec<Approval>,
    pub tree: Vec<TreeNode>,
    pub traces: TracesState,

    pub notice: Option<Notice>,
    pub spinner: usize,
    /// A conversation this TUI started, titled from its first message once
    /// `harness::send` has created it.
    title_for: Option<(String, String)>,
    /// The first Ctrl-C on an empty composer arms quitting for a moment.
    quit_armed: Option<Instant>,
    _global_subs: Vec<Subscription>,
}

fn parse<T: DeserializeOwned>(value: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(value)?)
}

fn list_of<T: DeserializeOwned>(value: &Value, keys: &[&str]) -> Vec<T> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn ctrl(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

fn alt(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::ALT)
}

fn short_model(key: &str) -> &str {
    key.split_once("::").map_or(key, |(_, model)| model)
}

impl App {
    pub fn new(engine: Engine, tx: UnboundedSender<AppEvent>, config: &Config) -> Self {
        Self {
            engine,
            tx,
            cwd: config.cwd.clone(),
            should_quit: false,
            view: View::Chat,
            focus: Focus::Composer,
            show_sidebar: true,
            sessions: Vec::new(),
            sessions_loaded: false,
            sidebar_sel: 0,
            sessions_refresh_due: None,
            current: None,
            fresh: false,
            transcript: Transcript::default(),
            items: Vec::new(),
            items_version: 0,
            sel_item: None,
            expanded: HashSet::new(),
            scroll: 0,
            view_version: 0,
            reveal_selection: false,
            cache: TranscriptCache::default(),
            transcript_subs: Vec::new(),
            pending_user: None,
            queued: Vec::new(),
            context: None,
            fetching: HashSet::new(),
            composer: Composer::default(),
            history: Vec::new(),
            history_pos: None,
            models: Vec::new(),
            providers: Vec::new(),
            agents: Vec::new(),
            skills: Vec::new(),
            model: config.model.clone(),
            effort: None,
            agent: config.agent.clone(),
            approval_gate: false,
            popup: None,
            suggest: None,
            ask: None,
            dismissed_asks: HashSet::new(),
            approvals: Vec::new(),
            tree: Vec::new(),
            traces: TracesState::default(),
            notice: None,
            spinner: 0,
            quit_armed: None,
            title_for: None,
            _global_subs: Vec::new(),
        }
    }

    pub fn start(&mut self, session: Option<String>) {
        let subs = vec![
            self.engine
                .subscribe(Topic::SessionCreated, "session::on-created", None),
            self.engine
                .subscribe(Topic::SessionMeta, "session::on-meta-updated", None),
            self.engine
                .subscribe(Topic::SessionStatus, "session::on-status-changed", None),
            self.engine
                .subscribe(Topic::SessionDeleted, "session::on-deleted", None),
            self.engine
                .subscribe(Topic::MessageQueued, "harness::on-message-queued", None),
            self.engine
                .subscribe(Topic::ApprovalCreated, "approval::on-pending-created", None),
            self.engine.subscribe(
                Topic::ApprovalResolved,
                "approval::on-pending-resolved",
                None,
            ),
        ];
        self._global_subs = subs;
        self.load_sessions();
        self.load_catalogs();
        if let Some(id) = session {
            self.open_session(id);
        }
    }

    // ------------------------------------------------------------ plumbing

    fn spawn<F>(&self, future: F)
    where
        F: Future<Output = Reply> + Send + 'static,
    {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let reply = future.await;
            let _ = tx.send(AppEvent::Reply(reply));
        });
    }

    pub fn notify(&mut self, text: impl Into<String>, tone: Tone) {
        self.notice = Some(Notice {
            text: text.into(),
            tone,
            at: Instant::now(),
        });
    }

    pub fn current_meta(&self) -> Option<&SessionMeta> {
        let id = self.current.as_deref()?;
        self.sessions.iter().find(|s| s.session_id == id)
    }

    pub fn session_title(&self, id: &str) -> String {
        self.sessions
            .iter()
            .find(|s| s.session_id == id)
            .map_or_else(|| id.to_string(), |s| s.display_title().to_string())
    }

    pub fn is_working(&self) -> bool {
        self.current_meta().is_some_and(SessionMeta::is_working)
    }

    /// Root sessions, newest first: sub-agents live in the tree view.
    pub fn sidebar_sessions(&self) -> Vec<&SessionMeta> {
        self.sessions
            .iter()
            .filter(|s| s.parent_id().is_none())
            .collect()
    }

    pub fn model_label(&self) -> String {
        if let Some(key) = &self.model {
            return short_model(key).to_string();
        }
        if let Some(key) = self.current_meta().and_then(SessionMeta::model_key) {
            return short_model(key).to_string();
        }
        if let Some(model) = self.agent_info().and_then(|a| a.model.as_deref()) {
            return short_model(model).to_string();
        }
        self.default_model()
            .map_or_else(|| "modelo padrão".to_string(), |(_, m)| m)
    }

    fn agent_info(&self) -> Option<&AgentInfo> {
        self.agents.iter().find(|a| a.id == self.agent)
    }

    /// First configured provider's default model.
    fn default_model(&self) -> Option<(String, String)> {
        self.providers
            .iter()
            .filter(|p| p.available && p.configured)
            .find_map(|p| Some((p.id.clone(), p.default_model.clone()?)))
    }

    pub fn context_window(&self) -> Option<u64> {
        let key = self
            .model
            .as_deref()
            .or_else(|| self.current_meta().and_then(SessionMeta::model_key))?;
        let (provider, id) = key.split_once("::")?;
        self.models
            .iter()
            .find(|m| m.provider == provider && m.id == id)
            .and_then(|m| m.context_window)
    }

    // --------------------------------------------------------------- loads

    fn load_sessions(&self) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::list",
                    json!({ "limit": 200, "kinds": ["user"], "order": "updated_desc" }),
                )
                .await
                .and_then(parse::<SessionList>)
                .map(|list| list.sessions)
                .map_err(err);
            Reply::Sessions(result)
        });
    }

    fn load_catalogs(&self) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine.call("router::models::list", json!({})).await;
            Reply::Models(result.map(|v| list_of(&v, &["models"])).map_err(err))
        });
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine.call("router::provider::list", json!({})).await;
            Reply::Providers(result.map(|v| list_of(&v, &["providers"])).map_err(err))
        });
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine.call("directory::agents::list", json!({})).await;
            Reply::Agents(result.map(|v| list_of(&v, &["agents"])).map_err(err))
        });
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "directory::skills::list",
                    json!({ "include_description": false }),
                )
                .await;
            Reply::Skills(
                result
                    .map(|v| list_of(&v, &["skills", "items"]))
                    .map_err(err),
            )
        });
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::functions::list", json!({ "prefix": "approval::" }))
                .await
                .map(|v| {
                    v.get("functions")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(|f| f.get("function_id")?.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .map_err(err);
            Reply::Functions(result)
        });
    }

    fn load_tail(&mut self, older: bool) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let mut payload = json!({
            "session_id": session_id,
            "limit": 40,
            "include_image_data": false,
        });
        if older {
            let Some(oldest) = self.transcript.oldest_id() else {
                return;
            };
            payload["before_entry_id"] = json!(oldest);
            self.transcript.loading_older = true;
        }
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("session::messages-tail", payload)
                .await
                .and_then(parse::<TailPage>)
                .map_err(err);
            Reply::Tail {
                session_id,
                older,
                result,
            }
        });
    }

    fn load_status(&self) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "harness::status",
                    json!({ "session_id": session_id, "verbose": true }),
                )
                .await
                .map(|v| serde_json::from_value::<StatusReport>(v).unwrap_or_default())
                .map_err(err);
            Reply::Status { session_id, result }
        });
    }

    fn load_tree(&self) {
        let Some(root) = self.current.clone() else {
            return;
        };
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("harness::session-tree", json!({ "root_session_id": root }))
                .await
                .map(|v| list_of(&v, &["sessions"]))
                .map_err(err);
            Reply::Tree { root, result }
        });
    }

    fn load_approvals(&self) {
        if !self.approval_gate {
            return;
        }
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("approval::list-pending", json!({ "limit": 500 }))
                .await
                .map(|v| list_of(&v, &["pending"]))
                .map_err(err);
            Reply::Approvals(result)
        });
    }

    fn fetch_entries(&mut self, ids: Vec<String>) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.fetching.insert(id.clone()))
            .collect();
        if ids.is_empty() {
            return;
        }
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::messages-range",
                    json!({ "session_id": session_id, "entry_ids": ids, "include_image_data": false }),
                )
                .await
                .map(|v| entries_from(&v))
                .map_err(err);
            Reply::Range { session_id, result }
        });
    }

    fn load_traces(&mut self) {
        self.traces.generation += 1;
        self.traces.loading = true;
        let generation = self.traces.generation;
        let request = self.traces.request();
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::traces::list", request)
                .await
                .map(|v| list_of::<TraceSummary>(&v, &["traces"]))
                .map_err(err);
            Reply::Traces { generation, result }
        });
    }

    fn load_trace_tree(&self, trace_id: String) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::traces::tree", json!({ "trace_id": trace_id }))
                .await
                .map(|v| list_of::<SpanNode>(&v, &["roots"]))
                .map_err(err);
            Reply::TraceTree { trace_id, result }
        });
    }

    /// Fire an action whose answer is only a notice.
    fn act(
        &self,
        function_id: &'static str,
        payload: Value,
        done: &'static str,
        timeout_ms: Option<u64>,
    ) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = match timeout_ms {
                Some(ms) => engine.call_with_timeout(function_id, payload, ms).await,
                None => engine.call(function_id, payload).await,
            };
            Reply::Done(result.map(|_| done.to_string()).map_err(err))
        });
    }

    // ------------------------------------------------------------ sessions

    fn dispose_transcript_subs(&mut self) {
        let subs = std::mem::take(&mut self.transcript_subs);
        if !subs.is_empty() {
            tokio::spawn(async move {
                for sub in subs {
                    sub.dispose().await;
                }
            });
        }
    }

    fn reset_transcript(&mut self, session_id: Option<&str>) {
        self.dispose_transcript_subs();
        self.transcript = session_id.map(Transcript::new).unwrap_or_default();
        self.items.clear();
        self.items_version = u64::MAX;
        self.sel_item = None;
        self.expanded.clear();
        self.scroll = 0;
        self.view_version += 1;
        self.pending_user = None;
        self.queued.clear();
        self.context = None;
        self.fetching.clear();
        self.ask = None;
        self.suggest = None;
        self.tree.clear();
        if let Some(id) = session_id {
            self.transcript_subs = vec![
                self.engine.subscribe(
                    Topic::MessageAdded,
                    "session::on-message-added",
                    Some(session_filter(id)),
                ),
                self.engine.subscribe(
                    Topic::MessageUpdated,
                    "session::on-message-updated",
                    Some(session_filter(id)),
                ),
            ];
        }
    }

    pub fn open_session(&mut self, session_id: String) {
        if self.current.as_deref() == Some(session_id.as_str()) {
            self.focus = Focus::Composer;
            return;
        }
        self.reset_transcript(Some(&session_id));
        self.current = Some(session_id);
        self.fresh = false;
        self.view = View::Chat;
        self.focus = Focus::Composer;
        self.load_tail(false);
        self.load_status();
        self.load_tree();
    }

    pub fn new_chat(&mut self) {
        self.reset_transcript(None);
        self.current = None;
        self.fresh = false;
        self.view = View::Chat;
        self.focus = Focus::Composer;
    }

    // ---------------------------------------------------------------- send

    fn submit(&mut self) {
        let text = self.composer.text();
        if text.trim().is_empty() {
            return;
        }
        if self.ask.as_ref().is_some_and(|a| a.typing_other) {
            self.composer.clear();
            self.record_answer(text.trim().to_string());
            return;
        }
        if let Some(command) = text.trim().strip_prefix('/') {
            let (name, rest) = command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""));
            if self.slash_command(name, rest.trim()) {
                self.composer.clear();
                return;
            }
        }
        self.composer.clear();
        self.history.push(text.clone());
        self.history_pos = None;
        self.send_text(text);
    }

    /// TUI-local `/commands`; false when the text is a message after all.
    fn slash_command(&mut self, name: &str, rest: &str) -> bool {
        match name {
            "compact" => self.compact(rest),
            "new" => self.new_chat(),
            "model" => self.open_models(),
            "effort" => self.open_efforts(),
            "agent" => self.open_agents(),
            "tree" => self.open_tree(),
            "traces" => self.open_traces(None),
            "rename" => self.open_rename(),
            "fork" => self.fork(),
            "help" => self.popup = Some(Popup::Help),
            "quit" | "exit" => self.should_quit = true,
            _ => return false,
        }
        true
    }

    fn send_text(&mut self, text: String) {
        let session_id = match &self.current {
            Some(id) => id.clone(),
            None => {
                let id = format!("tui-{}", Uuid::new_v4());
                self.reset_transcript(Some(&id));
                self.transcript.loaded = true;
                self.current = Some(id.clone());
                self.fresh = true;
                self.title_for = Some((id.clone(), text::truncate(&text::one_line(&text), 60)));
                id
            }
        };
        let message_id = format!("msg-{}", Uuid::new_v4());
        self.pending_user = Some((format!("e_idem_{message_id}"), text.clone()));
        self.scroll = 0;
        self.sel_item = None;
        self.view_version += 1;

        let mut options = json!({
            "functions": { "allow": ["*"], "deny": FUNCTION_DENY, "expose": "agent_call" },
            "metadata": {
                "session_id": session_id,
                "message_id": message_id,
                "fs_scope": { "root": self.cwd },
            },
        });
        let mut request = json!({
            "session_id": session_id,
            "message": text,
            "idempotency_key": message_id,
            "session": { "metadata": { "surface": "tui" } },
        });

        let explicit = self
            .model
            .as_deref()
            .and_then(|k| k.split_once("::"))
            .map(|(p, m)| (p.to_string(), m.to_string()));
        let agent_has_model = self.agent_info().is_some_and(|a| a.model.is_some());
        let model = match explicit {
            Some(pair) => Some(pair),
            None if self.fresh && !agent_has_model => self.default_model(),
            None => None,
        };
        if self.fresh {
            options["agent"] = json!(self.agent);
        }
        let provider = model.as_ref().map(|(p, _)| p.clone()).or_else(|| {
            self.current_meta()
                .and_then(SessionMeta::model_key)
                .and_then(|k| k.split_once("::"))
                .map(|(p, _)| p.to_string())
        });
        if let Some((provider, model)) = &model {
            request["provider"] = json!(provider);
            request["model"] = json!(model);
        }
        match self.effort.as_deref() {
            Some("default") => options["provider_options"] = json!({}),
            Some(level) => {
                options["thinking_level"] = json!(level);
                if let (Some(provider), false) = (&provider, level == "off") {
                    options["provider_options"] =
                        json!({ provider.as_str(): { "reasoning_effort": level } });
                }
            }
            None => {}
        }
        request["options"] = options;

        let skill_ids: Vec<String> = text
            .split_whitespace()
            .filter_map(|word| word.strip_prefix("/skill:"))
            .map(|id| id.trim_end_matches(['.', ',', ')']).to_string())
            .filter(|id| self.skills.iter().any(|s| &s.id == id))
            .collect();

        let engine = self.engine.clone();
        self.spawn(async move {
            if !skill_ids.is_empty() {
                let mut content = vec![json!({ "type": "text", "text": text })];
                for id in skill_ids {
                    if let Ok(skill) = engine.call("directory::skills::get", json!({ "id": id })).await {
                        let body = skill.get("body").and_then(Value::as_str).unwrap_or("");
                        content.push(json!({
                            "type": "text",
                            "text": format!(
                                "<skill id=\"{id}\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\n{body}\n</skill>"
                            ),
                        }));
                    }
                }
                request["message"] = json!({ "role": "user", "content": content, "timestamp": now_ms() });
            }
            let result = engine
                .call("harness::send", request)
                .await
                .map(|_| ())
                .map_err(err);
            Reply::Sent { session_id, result }
        });
    }

    fn stop(&mut self) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        self.act(
            "harness::stop",
            json!({ "session_id": session_id, "quiet_deadlines": true }),
            "parando o turno…",
            None,
        );
    }

    fn compact(&mut self, instructions: &str) {
        let Some(session_id) = self.current.clone() else {
            self.notify("não há conversa para compactar", Tone::Warn);
            return;
        };
        let mut payload = json!({ "session_id": session_id });
        if !instructions.is_empty() {
            payload["instructions"] = json!(instructions);
        }
        self.notify("compactando a conversa…", Tone::Info);
        self.act(
            "harness::compact",
            payload,
            "conversa compactada",
            Some(SLOW_CALL_TIMEOUT_MS),
        );
    }

    fn fork(&mut self) {
        let (Some(session_id), Some(entry)) = (
            self.current.clone(),
            self.transcript.entries().last().map(|e| e.entry_id.clone()),
        ) else {
            self.notify("não há conversa para bifurcar", Tone::Warn);
            return;
        };
        let title = format!("{} (fork)", self.session_title(&session_id));
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::fork",
                    json!({ "session_id": session_id, "entry_id": entry, "title": title }),
                )
                .await
                .map_err(err)
                .and_then(|v| {
                    v.get("session_id")
                        .or_else(|| v.pointer("/session/session_id"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| "session::fork não devolveu a nova sessão".to_string())
                });
            Reply::Forked(result)
        });
    }

    // ------------------------------------------------------------- pickers

    pub fn open_palette(&mut self) {
        let items = COMMANDS
            .iter()
            .map(|(value, label, keys)| PickItem {
                label: (*label).to_string(),
                detail: (*keys).to_string(),
                value: (*value).to_string(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(
            "Comandos",
            Purpose::Command,
            items,
        )));
    }

    fn open_models(&mut self) {
        if self.models.is_empty() {
            self.notify(
                "catálogo de modelos vazio (router::models::list)",
                Tone::Warn,
            );
            return;
        }
        let configured: HashSet<&str> = self
            .providers
            .iter()
            .filter(|p| p.available && p.configured)
            .map(|p| p.id.as_str())
            .collect();
        let mut models: Vec<&ModelInfo> = self.models.iter().collect();
        models.sort_by_key(|m| {
            (
                !configured.contains(m.provider.as_str()),
                m.provider.clone(),
            )
        });
        let items = models
            .into_iter()
            .map(|m| PickItem {
                label: m.label().to_string(),
                detail: format!(
                    "{}{}",
                    m.provider,
                    m.context_window
                        .map(|w| format!(" · {} ctx", text::tokens(w)))
                        .unwrap_or_default()
                ),
                value: m.key(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new("Modelo", Purpose::Model, items)));
    }

    fn open_efforts(&mut self) {
        let items = EFFORTS
            .iter()
            .map(|e| PickItem {
                label: (*e).to_string(),
                detail: if *e == "default" {
                    "o provider decide".to_string()
                } else {
                    String::new()
                },
                value: (*e).to_string(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(
            "Nível de raciocínio",
            Purpose::Effort,
            items,
        )));
    }

    fn open_agents(&mut self) {
        let items = self
            .agents
            .iter()
            .filter(|a| !a.hidden || a.id == self.agent)
            .map(|a| PickItem {
                label: format!("{} {}", a.logo.as_deref().unwrap_or("·"), a.label()),
                detail: a
                    .description
                    .as_deref()
                    .map(|d| text::truncate(&text::one_line(d), 70))
                    .unwrap_or_default(),
                value: a.id.clone(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(
            "Perfil de agente",
            Purpose::Agent,
            items,
        )));
    }

    fn open_tree(&mut self) {
        if self.current.is_none() {
            self.notify("abra uma conversa para ver os sub-agentes", Tone::Warn);
            return;
        }
        self.load_tree();
        let items = self.tree_items();
        self.popup = Some(Popup::Picker(Picker::new(
            "Sub-agentes",
            Purpose::Tree,
            items,
        )));
    }

    fn tree_items(&self) -> Vec<PickItem> {
        self.tree
            .iter()
            .map(|node| {
                let meta = self
                    .sessions
                    .iter()
                    .find(|s| s.session_id == node.session_id);
                let status = meta.map_or("", |m| m.status.as_str());
                let glyph = match status {
                    "working" => "◐",
                    "error" => "✖",
                    _ => "○",
                };
                PickItem {
                    label: format!(
                        "{}{glyph} {}",
                        "  ".repeat(node.depth),
                        self.session_title(&node.session_id)
                    ),
                    detail: status.to_string(),
                    value: node.session_id.clone(),
                }
            })
            .collect()
    }

    fn open_queue(&mut self) {
        let items: Vec<PickItem> = self
            .queued
            .iter()
            .filter(|q| q.is_direct())
            .map(|q| PickItem {
                label: text::truncate(&text::one_line(&q.text()), 70),
                detail: String::new(),
                value: q.entry_id.clone(),
            })
            .collect();
        if items.is_empty() {
            self.notify("a fila está vazia", Tone::Info);
            return;
        }
        self.popup = Some(Popup::Picker(Picker::new(
            "Remover da fila",
            Purpose::Queue,
            items,
        )));
    }

    fn open_rename(&mut self) {
        let Some(session_id) = self.current.clone() else {
            self.notify("não há conversa para renomear", Tone::Warn);
            return;
        };
        let mut input = Composer::default();
        input.set(&self.session_title(&session_id));
        self.popup = Some(Popup::Rename { input, session_id });
    }

    pub fn open_traces(&mut self, session: Option<String>) {
        self.view = View::Traces;
        if session.is_some() || self.traces.session.is_some() {
            self.traces.session = session;
        }
        self.load_traces();
    }

    fn run_command(&mut self, command: &str) {
        match command {
            "new" => self.new_chat(),
            "model" => self.open_models(),
            "effort" => self.open_efforts(),
            "agent" => self.open_agents(),
            "compact" => self.compact(""),
            "tree" => self.open_tree(),
            "parent" => {
                match self
                    .current_meta()
                    .and_then(SessionMeta::parent_id)
                    .map(str::to_string)
                {
                    Some(parent) => self.open_session(parent),
                    None => self.notify("esta conversa não tem sessão pai", Tone::Info),
                }
            }
            "traces" => self.open_traces(None),
            "session-traces" => match self.current.clone() {
                Some(id) => self.open_traces(Some(id)),
                None => self.notify("abra uma conversa primeiro", Tone::Warn),
            },
            "approvals" => self.open_approvals(),
            "queue" => self.open_queue(),
            "rename" => self.open_rename(),
            "fork" => self.fork(),
            "delete" => {
                if let Some(id) = self.current.clone() {
                    self.confirm_delete(id);
                }
            }
            "stop" => self.stop(),
            "reload" => {
                self.load_sessions();
                self.load_catalogs();
                if let Some(id) = self.current.take() {
                    self.open_session(id);
                }
            }
            "sidebar" => self.show_sidebar = !self.show_sidebar,
            "help" => self.popup = Some(Popup::Help),
            "quit" => self.should_quit = true,
            _ => {}
        }
    }

    fn open_approvals(&mut self) {
        if self.approvals.is_empty() {
            self.notify("nenhuma aprovação pendente", Tone::Info);
        } else {
            self.popup = Some(Popup::Approvals { sel: 0 });
        }
    }

    fn confirm_delete(&mut self, session_id: String) {
        let title = self.session_title(&session_id);
        self.popup = Some(Popup::Confirm {
            message: format!("Apagar “{title}” e os sub-agentes dela?"),
            action: ConfirmAction::Delete(session_id),
        });
    }

    fn choose(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::Command => self.run_command(&value),
            Purpose::Model => {
                self.notify(format!("modelo: {}", short_model(&value)), Tone::Info);
                self.model = Some(value);
            }
            Purpose::Effort => {
                self.notify(format!("raciocínio: {value}"), Tone::Info);
                self.effort = Some(value);
            }
            Purpose::Agent => {
                let applies_now = self.current.is_none() || self.fresh;
                self.agent = value;
                if applies_now {
                    self.notify(format!("perfil: {}", self.agent), Tone::Info);
                } else {
                    self.notify(
                        format!(
                            "perfil {} vale a partir da próxima conversa (Ctrl-N)",
                            self.agent
                        ),
                        Tone::Info,
                    );
                }
            }
            Purpose::Tree => self.open_session(value),
            Purpose::Queue => {
                if let Some(session_id) = self.current.clone() {
                    self.queued.retain(|q| q.entry_id != value);
                    self.act(
                        "harness::unqueue",
                        json!({ "session_id": session_id, "entry_id": value }),
                        "mensagem removida da fila",
                        None,
                    );
                }
            }
        }
    }

    // ---------------------------------------------------------------- ask

    fn refresh_ask(&mut self) {
        if self.is_working() {
            self.ask = None;
            return;
        }
        match pending_ask(&self.items) {
            Some(AskLookup::Ready { call_id, questions }) => {
                if self.dismissed_asks.contains(&call_id) {
                    return;
                }
                if self.ask.as_ref().is_none_or(|a| a.call_id != call_id) {
                    self.ask = Some(AskState::new(call_id, questions));
                    self.focus = Focus::Composer;
                }
            }
            Some(AskLookup::NeedsFetch(ids)) => self.fetch_entries(ids),
            None => self.ask = None,
        }
    }

    fn record_answer(&mut self, answer: String) {
        let Some(ask) = self.ask.as_mut() else {
            return;
        };
        ask.answers.push(answer);
        ask.index += 1;
        ask.sel = 0;
        ask.typing_other = false;
        ask.checked = vec![false; ask.question().map_or(0, |q| q.options.len())];
        if ask.index < ask.questions.len() {
            return;
        }
        let Some(ask) = self.ask.take() else {
            return;
        };
        self.dismissed_asks.insert(ask.call_id.clone());
        let message = ask
            .questions
            .iter()
            .zip(&ask.answers)
            .map(|(q, a)| format!("{}: {a}", q.header))
            .collect::<Vec<_>>()
            .join("\n");
        self.send_text(message);
    }

    fn ask_key(&mut self, key: &KeyEvent) -> bool {
        let Some(ask) = self.ask.as_mut() else {
            return false;
        };
        if ask.typing_other {
            if key.code == KeyCode::Esc {
                ask.typing_other = false;
                self.composer.clear();
                return true;
            }
            return false;
        }
        let Some(question) = ask.question().cloned() else {
            return false;
        };
        let count = question.options.len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') if !ctrl(key) => ask.sel = ask.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if !ctrl(key) => ask.sel = (ask.sel + 1).min(count),
            KeyCode::Char(' ') if question.multi_select && ask.sel < count => {
                ask.checked[ask.sel] = !ask.checked[ask.sel];
            }
            KeyCode::Char(c @ '1'..='9') if !question.multi_select => {
                let i = c as usize - '1' as usize;
                if i < count {
                    let label = question.options[i].label.clone();
                    self.record_answer(label);
                }
            }
            KeyCode::Enter => {
                if ask.sel >= count {
                    ask.typing_other = true;
                    self.composer.clear();
                } else if question.multi_select {
                    let mut picked: Vec<String> = question
                        .options
                        .iter()
                        .zip(&ask.checked)
                        .filter(|(_, c)| **c)
                        .map(|(o, _)| o.label.clone())
                        .collect();
                    if picked.is_empty() {
                        picked.push(question.options[ask.sel].label.clone());
                    }
                    self.record_answer(picked.join(", "));
                } else {
                    let label = question.options[ask.sel].label.clone();
                    self.record_answer(label);
                }
            }
            KeyCode::Esc => {
                self.dismissed_asks.insert(ask.call_id.clone());
                self.ask = None;
                self.notify(
                    "pergunta dispensada: responda no texto, se quiser",
                    Tone::Info,
                );
            }
            KeyCode::Char(c) if !ctrl(key) && !alt(key) => {
                ask.typing_other = true;
                ask.sel = count;
                self.composer.clear();
                self.composer.insert(c);
            }
            _ => return false,
        }
        true
    }

    // ----------------------------------------------------------- suggest

    fn update_suggest(&mut self) {
        if let Some((start, query)) = self.composer.token('/') {
            if query.contains('/') && !query.starts_with("skill:") {
                self.suggest = None;
                return;
            }
            let q = query.to_lowercase();
            let mut items: Vec<PickItem> = SLASH_COMMANDS
                .iter()
                .filter(|(c, d)| c[1..].contains(q.as_str()) || d.contains(q.as_str()))
                .map(|(c, d)| PickItem {
                    label: (*c).to_string(),
                    detail: (*d).to_string(),
                    value: format!("{c} "),
                })
                .collect();
            items.extend(
                self.skills
                    .iter()
                    .filter(|s| format!("skill:{}", s.id).contains(q.as_str()))
                    .take(30)
                    .map(|s| PickItem {
                        label: format!("/skill:{}", s.id),
                        detail: s.title.clone().unwrap_or_default(),
                        value: format!("/skill:{} ", s.id),
                    }),
            );
            self.suggest = (!items.is_empty()).then_some(Suggest {
                kind: SuggestKind::Slash,
                start,
                query,
                items,
                sel: 0,
            });
            return;
        }
        if let Some((start, query)) = self.composer.token('@') {
            let changed = self
                .suggest
                .as_ref()
                .is_none_or(|s| s.kind != SuggestKind::File || s.query != query);
            if changed {
                let items = match self.suggest.take() {
                    Some(s) if s.kind == SuggestKind::File => s.items,
                    _ => Vec::new(),
                };
                self.suggest = Some(Suggest {
                    kind: SuggestKind::File,
                    start,
                    query: query.clone(),
                    items,
                    sel: 0,
                });
                self.search_files(query);
            }
            return;
        }
        self.suggest = None;
    }

    fn search_files(&self, query: String) {
        let engine = self.engine.clone();
        let cwd = self.cwd.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "coder::search",
                    json!({
                        "path": cwd,
                        "query": query,
                        "search_content": false,
                        "search_paths": true,
                        "fuzzy_paths": true,
                        "respect_gitignore": true,
                        "include_hidden": false,
                        "max_matches": 30,
                    }),
                )
                .await
                .map(|v| {
                    v.get("path_matches")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter(|m| m.get("kind").and_then(Value::as_str) != Some("dir"))
                                .filter_map(|m| {
                                    m.as_str()
                                        .or_else(|| m.get("path").and_then(Value::as_str))
                                        .map(|p| {
                                            p.strip_prefix(&cwd)
                                                .map_or(p, |r| r.trim_start_matches('/'))
                                                .to_string()
                                        })
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .map_err(err);
            Reply::Files { query, result }
        });
    }

    fn accept_suggest(&mut self) {
        let Some(suggest) = self.suggest.take() else {
            return;
        };
        let Some(item) = suggest.items.get(suggest.sel) else {
            return;
        };
        let replacement = match suggest.kind {
            SuggestKind::Slash => item.value.clone(),
            SuggestKind::File => format!("#file({}) ", item.value),
        };
        self.composer.replace_token(suggest.start, &replacement);
    }

    // --------------------------------------------------------------- keys

    fn on_paste(&mut self, text: &str) {
        match self.popup.as_mut() {
            Some(Popup::Picker(picker)) => picker.query.push_str(text.trim()),
            Some(Popup::Rename { input, .. }) => input.insert_str(text),
            Some(_) => {}
            None if self.view == View::Chat => {
                self.focus = Focus::Composer;
                self.composer.insert_str(text);
                self.update_suggest();
            }
            None => {}
        }
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if ctrl(&key) && key.code == KeyCode::Char('c') {
            if self.popup.take().is_some() {
                return;
            }
            if !self.composer.is_empty() {
                self.composer.clear();
                self.suggest = None;
                return;
            }
            if self
                .quit_armed
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
            {
                self.should_quit = true;
            } else {
                self.quit_armed = Some(Instant::now());
                self.notify("Ctrl-C de novo para sair", Tone::Warn);
            }
            return;
        }
        if let Some(popup) = self.popup.take() {
            self.popup_key(popup, &key);
            return;
        }
        if self.global_key(&key) {
            return;
        }
        if self.view == View::Traces {
            match self.traces.on_key(key) {
                traces::Action::None => {}
                traces::Action::Reload => self.load_traces(),
                traces::Action::LoadTree(id) => self.load_trace_tree(id),
                traces::Action::Close => self.view = View::Chat,
            }
            return;
        }
        match self.focus {
            Focus::Composer => self.composer_key(&key),
            Focus::Transcript => self.transcript_key(&key),
            Focus::Sidebar => self.sidebar_key(&key),
        }
    }

    /// Keys that work from any focus. True when consumed.
    fn global_key(&mut self, key: &KeyEvent) -> bool {
        if ctrl(key) {
            match key.code {
                KeyCode::Char('k') => self.open_palette(),
                KeyCode::Char('n') => self.new_chat(),
                KeyCode::Char('t') => {
                    if self.view == View::Traces {
                        self.view = View::Chat;
                    } else {
                        self.open_traces(None);
                    }
                }
                KeyCode::Char('b') => self.show_sidebar = !self.show_sidebar,
                KeyCode::Char('p') => self.open_models(),
                KeyCode::Char('e') if self.focus != Focus::Composer || self.composer.is_empty() => {
                    self.open_efforts();
                }
                KeyCode::Char('g') => self.open_tree(),
                KeyCode::Char('y') => self.open_approvals(),
                KeyCode::Char('d') if self.composer.is_empty() => self.should_quit = true,
                _ => return false,
            }
            return true;
        }
        match key.code {
            KeyCode::F(1) => self.popup = Some(Popup::Help),
            KeyCode::Tab if self.view == View::Chat && self.suggest.is_none() => {
                self.focus = match self.focus {
                    Focus::Composer => Focus::Transcript,
                    Focus::Transcript if self.show_sidebar => Focus::Sidebar,
                    _ => Focus::Composer,
                };
                if self.focus == Focus::Transcript && self.sel_item.is_none() {
                    self.select_last();
                }
                self.view_version += 1;
            }
            KeyCode::BackTab if self.view == View::Chat => {
                self.focus = match self.focus {
                    Focus::Composer if self.show_sidebar => Focus::Sidebar,
                    Focus::Composer | Focus::Sidebar => Focus::Transcript,
                    Focus::Transcript => Focus::Composer,
                };
                if self.focus == Focus::Transcript && self.sel_item.is_none() {
                    self.select_last();
                }
                self.view_version += 1;
            }
            KeyCode::PageUp if self.view == View::Chat => {
                self.scroll += self.cache.page.max(1);
            }
            KeyCode::PageDown if self.view == View::Chat => {
                self.scroll = self.scroll.saturating_sub(self.cache.page.max(1));
            }
            KeyCode::Esc if self.view == View::Chat => {
                if self.suggest.take().is_some() || self.ask.is_some() {
                    return false;
                }
                if self.focus != Focus::Composer {
                    self.focus = Focus::Composer;
                    self.view_version += 1;
                } else if self.is_working() {
                    self.stop();
                }
            }
            _ => return false,
        }
        true
    }

    fn composer_key(&mut self, key: &KeyEvent) {
        if self.ask_key(key) {
            return;
        }
        if let Some(suggest) = self.suggest.as_mut() {
            match key.code {
                KeyCode::Up => {
                    suggest.sel = suggest.sel.saturating_sub(1);
                    return;
                }
                KeyCode::Down => {
                    suggest.sel = (suggest.sel + 1).min(suggest.items.len().saturating_sub(1));
                    return;
                }
                KeyCode::Tab | KeyCode::Enter if !suggest.items.is_empty() => {
                    self.accept_suggest();
                    return;
                }
                KeyCode::Esc => {
                    self.suggest = None;
                    return;
                }
                _ => {}
            }
        }
        let newline = matches!(key.code, KeyCode::Enter)
            && (alt(key) || key.modifiers.contains(KeyModifiers::SHIFT))
            || (ctrl(key) && key.code == KeyCode::Char('j'));
        if newline {
            self.composer.insert('\n');
            return;
        }
        match key.code {
            KeyCode::Enter => self.submit(),
            KeyCode::Char('a') if ctrl(key) => self.composer.home(),
            KeyCode::Char('e') if ctrl(key) => self.composer.end(),
            KeyCode::Char('w') if ctrl(key) => self.composer.delete_word_back(),
            KeyCode::Char('u') if ctrl(key) => self.composer.delete_to_line_start(),
            KeyCode::Char('l') if ctrl(key) => self.composer.delete_to_line_end(),
            KeyCode::Char('b') if alt(key) => self.composer.word_left(),
            KeyCode::Char('f') if alt(key) => self.composer.word_right(),
            KeyCode::Left if ctrl(key) || alt(key) => self.composer.word_left(),
            KeyCode::Right if ctrl(key) || alt(key) => self.composer.word_right(),
            KeyCode::Char(c) if !ctrl(key) && !alt(key) => self.composer.insert(c),
            KeyCode::Backspace if alt(key) => self.composer.delete_word_back(),
            KeyCode::Backspace => self.composer.backspace(),
            KeyCode::Delete => self.composer.delete(),
            KeyCode::Left => self.composer.left(),
            KeyCode::Right => self.composer.right(),
            KeyCode::Home => self.composer.home(),
            KeyCode::End => self.composer.end(),
            KeyCode::Up => {
                if self.composer.on_first_line()
                    && (self.composer.is_empty() || self.history_pos.is_some())
                {
                    self.history_back();
                } else {
                    self.composer.up();
                }
            }
            KeyCode::Down => {
                if self.history_pos.is_some() && self.composer.on_last_line() {
                    self.history_forward();
                } else {
                    self.composer.down();
                }
            }
            _ => return,
        }
        self.update_suggest();
    }

    fn history_back(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let pos = match self.history_pos {
            Some(0) => 0,
            Some(p) => p - 1,
            None => self.history.len() - 1,
        };
        self.history_pos = Some(pos);
        self.composer.set(&self.history[pos]);
    }

    fn history_forward(&mut self) {
        match self.history_pos {
            Some(p) if p + 1 < self.history.len() => {
                self.history_pos = Some(p + 1);
                self.composer.set(&self.history[p + 1]);
            }
            _ => {
                self.history_pos = None;
                self.composer.clear();
            }
        }
    }

    fn select_last(&mut self) {
        self.sel_item = self.items.len().checked_sub(1);
        self.reveal_selection = true;
    }

    fn transcript_key(&mut self, key: &KeyEvent) {
        let len = self.items.len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.sel_item = Some(
                    self.sel_item
                        .map_or(len.saturating_sub(1), |i| i.saturating_sub(1)),
                );
                self.reveal_selection = true;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.sel_item = Some(self.sel_item.map_or(len.saturating_sub(1), |i| {
                    (i + 1).min(len.saturating_sub(1))
                }));
                self.reveal_selection = true;
            }
            KeyCode::Char('g') | KeyCode::Home => {
                self.sel_item = (len > 0).then_some(0);
                self.reveal_selection = true;
                if self.transcript.has_more && !self.transcript.loading_older {
                    self.load_tail(true);
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.select_last();
                self.scroll = 0;
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.toggle_selected(),
            KeyCode::Char('o') => {
                let child = self.selected_item().and_then(|item| match item {
                    Item::Call(call) => call.child_session(),
                    _ => None,
                });
                match child {
                    Some(id) => self.open_session(id),
                    None => self.notify(
                        "selecione um harness::spawn para abrir o sub-agente",
                        Tone::Info,
                    ),
                }
            }
            KeyCode::Char('t') => {
                if let Some(id) = self.current.clone() {
                    self.open_traces(Some(id));
                }
            }
            KeyCode::Char('i') | KeyCode::Char('a') => self.focus = Focus::Composer,
            _ => return,
        }
        self.view_version += 1;
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.sel_item.and_then(|i| self.items.get(i))
    }

    fn toggle_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        if !item.expandable() {
            return;
        }
        let key = item.key().to_string();
        let elided = match item {
            Item::Call(call) => call.elided_entries(),
            _ => Vec::new(),
        };
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
            if !elided.is_empty() {
                self.fetch_entries(elided);
            }
        }
        self.reveal_selection = true;
    }

    fn sidebar_key(&mut self, key: &KeyEvent) {
        let count = self.sidebar_sessions().len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.sidebar_sel = self.sidebar_sel.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.sidebar_sel = (self.sidebar_sel + 1).min(count.saturating_sub(1));
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                let id = self
                    .sidebar_sessions()
                    .get(self.sidebar_sel)
                    .map(|s| s.session_id.clone());
                if let Some(id) = id {
                    self.open_session(id);
                }
            }
            KeyCode::Char('n') => self.new_chat(),
            KeyCode::Char('r') => {
                let id = self
                    .sidebar_sessions()
                    .get(self.sidebar_sel)
                    .map(|s| s.session_id.clone());
                if let Some(session_id) = id {
                    let mut input = Composer::default();
                    input.set(&self.session_title(&session_id));
                    self.popup = Some(Popup::Rename { input, session_id });
                }
            }
            KeyCode::Char('d') | KeyCode::Delete => {
                let id = self
                    .sidebar_sessions()
                    .get(self.sidebar_sel)
                    .map(|s| s.session_id.clone());
                if let Some(id) = id {
                    self.confirm_delete(id);
                }
            }
            _ => {}
        }
    }

    fn popup_key(&mut self, popup: Popup, key: &KeyEvent) {
        match popup {
            Popup::Help => {}
            Popup::Picker(mut picker) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Some(item) = picker.chosen() {
                        let value = item.value.clone();
                        self.choose(picker.purpose, value);
                    }
                }
                KeyCode::Up => {
                    picker.sel = picker.sel.saturating_sub(1);
                    self.popup = Some(Popup::Picker(picker));
                }
                KeyCode::Down => {
                    let len = picker.filtered().len();
                    picker.sel = (picker.sel + 1).min(len.saturating_sub(1));
                    self.popup = Some(Popup::Picker(picker));
                }
                KeyCode::Backspace => {
                    picker.query.pop();
                    picker.sel = 0;
                    self.popup = Some(Popup::Picker(picker));
                }
                KeyCode::Char(c) if !ctrl(key) => {
                    picker.query.push(c);
                    picker.sel = 0;
                    self.popup = Some(Popup::Picker(picker));
                }
                _ => self.popup = Some(Popup::Picker(picker)),
            },
            Popup::Approvals { mut sel } => {
                let decision = match key.code {
                    KeyCode::Char('y') | KeyCode::Char('a') | KeyCode::Enter => Some("allow"),
                    KeyCode::Char('n') | KeyCode::Char('d') => Some("deny"),
                    KeyCode::Up | KeyCode::Char('k') => {
                        sel = sel.saturating_sub(1);
                        None
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        sel = (sel + 1).min(self.approvals.len().saturating_sub(1));
                        None
                    }
                    KeyCode::Esc => return,
                    _ => None,
                };
                if let (Some(decision), Some(approval)) =
                    (decision, self.approvals.get(sel).cloned())
                {
                    self.approvals.remove(sel);
                    self.act(
                        "approval::resolve",
                        json!({
                            "session_id": approval.session_id,
                            "function_call_id": approval.function_call_id,
                            "decision": decision,
                        }),
                        if decision == "allow" {
                            "chamada aprovada"
                        } else {
                            "chamada negada"
                        },
                        None,
                    );
                }
                if !self.approvals.is_empty() {
                    let sel = sel.min(self.approvals.len() - 1);
                    self.popup = Some(Popup::Approvals { sel });
                }
            }
            Popup::Confirm { message, action } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('s') | KeyCode::Enter => match action {
                    ConfirmAction::Delete(session_id) => {
                        self.act(
                            "harness::delete-session-tree",
                            json!({ "session_id": session_id }),
                            "conversa apagada",
                            None,
                        );
                    }
                },
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.popup = Some(Popup::Confirm { message, action }),
            },
            Popup::Rename {
                mut input,
                session_id,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    let title = input.text().trim().to_string();
                    if !title.is_empty() {
                        if let Some(meta) = self
                            .sessions
                            .iter_mut()
                            .find(|s| s.session_id == session_id)
                        {
                            meta.title = title.clone();
                        }
                        self.act(
                            "session::set-meta",
                            json!({ "session_id": session_id, "title": title }),
                            "conversa renomeada",
                            None,
                        );
                    }
                }
                code => {
                    match code {
                        KeyCode::Char(c) if !ctrl(key) => input.insert(c),
                        KeyCode::Backspace => input.backspace(),
                        KeyCode::Delete => input.delete(),
                        KeyCode::Left => input.left(),
                        KeyCode::Right => input.right(),
                        KeyCode::Home => input.home(),
                        KeyCode::End => input.end(),
                        KeyCode::Char('u') if ctrl(key) => input.delete_to_line_start(),
                        _ => {}
                    }
                    self.popup = Some(Popup::Rename { input, session_id });
                }
            },
        }
    }

    // ------------------------------------------------------------- events

    pub fn handle(&mut self, event: AppEvent) {
        match event {
            AppEvent::Input(Event::Key(key)) => self.on_key(key),
            AppEvent::Input(Event::Paste(text)) => self.on_paste(&text),
            AppEvent::Input(_) => {}
            AppEvent::Tick => self.on_tick(),
            AppEvent::Engine(topic, value) => self.on_engine(topic, &value),
            AppEvent::Reply(reply) => self.on_reply(reply),
        }
    }

    fn on_tick(&mut self) {
        self.spinner = self.spinner.wrapping_add(1);
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.at.elapsed() > Duration::from_secs(6))
        {
            self.notice = None;
        }
        if self
            .sessions_refresh_due
            .is_some_and(|due| Instant::now() >= due)
        {
            self.sessions_refresh_due = None;
            self.load_sessions();
        }
        if self.cache.at_top && self.transcript.has_more && !self.transcript.loading_older {
            self.load_tail(true);
        }
    }

    fn refresh_sessions_soon(&mut self) {
        if self.sessions_refresh_due.is_none() {
            self.sessions_refresh_due = Some(Instant::now() + Duration::from_millis(300));
        }
    }

    fn on_engine(&mut self, topic: Topic, event: &Value) {
        let session_id = event
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let is_current = self.current.as_deref() == Some(session_id.as_str());
        match topic {
            Topic::SessionCreated => self.refresh_sessions_soon(),
            Topic::SessionMeta => {
                match self
                    .sessions
                    .iter_mut()
                    .find(|s| s.session_id == session_id)
                {
                    Some(meta) => {
                        if let Some(title) = event.get("title").and_then(Value::as_str) {
                            meta.title = title.to_string();
                        }
                        if let Some(metadata) = event.get("metadata").filter(|m| m.is_object()) {
                            meta.metadata = metadata.clone();
                        }
                    }
                    None => self.refresh_sessions_soon(),
                }
            }
            Topic::SessionStatus => {
                let status = event.get("status").and_then(Value::as_str).unwrap_or("");
                let reason = event
                    .get("status_reason")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let now = now_ms();
                match self
                    .sessions
                    .iter()
                    .position(|s| s.session_id == session_id)
                {
                    Some(i) => {
                        let mut meta = self.sessions.remove(i);
                        meta.status = status.to_string();
                        meta.status_reason = reason;
                        meta.updated_at = now;
                        self.sessions.insert(0, meta);
                    }
                    None => {
                        self.sessions.insert(
                            0,
                            SessionMeta {
                                session_id: session_id.clone(),
                                status: status.to_string(),
                                status_reason: reason,
                                updated_at: now,
                                ..SessionMeta::default()
                            },
                        );
                        self.refresh_sessions_soon();
                    }
                }
                if is_current {
                    if status != "working" {
                        self.fresh = false;
                        self.load_status();
                    }
                    self.refresh_ask();
                }
            }
            Topic::SessionDeleted => {
                self.sessions.retain(|s| s.session_id != session_id);
                if is_current {
                    self.new_chat();
                    self.notify("a conversa foi apagada", Tone::Warn);
                }
            }
            Topic::MessageAdded | Topic::MessageUpdated => {
                if self.transcript.session_id != session_id {
                    return;
                }
                if let Some(entry) = Entry::from_event(event) {
                    if self
                        .pending_user
                        .as_ref()
                        .is_some_and(|(id, _)| *id == entry.entry_id)
                    {
                        self.pending_user = None;
                    }
                    self.transcript.upsert(entry);
                }
            }
            Topic::MessageQueued => {
                if is_current {
                    self.load_status();
                }
            }
            Topic::ApprovalCreated => {
                if let Ok(approval) = serde_json::from_value::<Approval>(event.clone()) {
                    let known = self.approvals.iter().any(|a| {
                        a.session_id == approval.session_id
                            && a.function_call_id == approval.function_call_id
                    });
                    if !known {
                        self.approvals.push(approval);
                        if self.popup.is_none() {
                            self.popup = Some(Popup::Approvals {
                                sel: self.approvals.len() - 1,
                            });
                        }
                    }
                }
            }
            Topic::ApprovalResolved => {
                let call_id = event
                    .get("function_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.approvals
                    .retain(|a| !(a.session_id == session_id && a.function_call_id == call_id));
            }
        }
    }

    fn on_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Sessions(Ok(sessions)) => {
                self.sessions = sessions;
                self.sessions_loaded = true;
                let count = self.sidebar_sessions().len();
                self.sidebar_sel = self.sidebar_sel.min(count.saturating_sub(1));
            }
            Reply::Tail {
                session_id,
                older,
                result,
            } => {
                if self.current.as_deref() != Some(session_id.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        self.transcript.load_page(page, older);
                        if older {
                            self.cache.at_top = false;
                        }
                    }
                    Err(e) => {
                        self.transcript.loaded = true;
                        self.transcript.loading_older = false;
                        self.notify(e, Tone::Error);
                    }
                }
            }
            Reply::Range { session_id, result } => {
                self.fetching.clear();
                if self.current.as_deref() != Some(session_id.as_str()) {
                    return;
                }
                match result {
                    Ok(entries) => self.transcript.replace_entries(entries),
                    Err(e) => self.notify(e, Tone::Error),
                }
            }
            Reply::Sent { session_id, result } => match result {
                Ok(()) => {
                    if let Some((id, title)) = self.title_for.take() {
                        if id == session_id {
                            self.act(
                                "session::set-meta",
                                json!({ "session_id": id, "title": title }),
                                "",
                                None,
                            );
                        } else {
                            self.title_for = Some((id, title));
                        }
                    }
                    if self.current.as_deref() == Some(session_id.as_str()) {
                        self.load_status();
                    }
                    self.refresh_sessions_soon();
                }
                Err(e) => {
                    if let Some((_, text)) = self.pending_user.take()
                        && self.composer.is_empty()
                    {
                        self.composer.set(&text);
                    }
                    self.notify(e, Tone::Error);
                }
            },
            Reply::Status { session_id, result } => {
                if self.current.as_deref() == Some(session_id.as_str())
                    && let Ok(report) = result
                {
                    self.queued = report.queued;
                    if report.context.is_some_and(|c| c.usable > 0) {
                        self.context = report.context;
                    }
                }
            }
            Reply::Models(Ok(models)) => self.models = models,
            Reply::Providers(Ok(providers)) => self.providers = providers,
            Reply::Agents(Ok(agents)) => self.agents = agents,
            Reply::Skills(Ok(skills)) => self.skills = skills,
            Reply::Functions(Ok(functions)) => {
                self.approval_gate = functions.iter().any(|f| f == "approval::list-pending");
                self.load_approvals();
            }
            Reply::Approvals(Ok(approvals)) => self.approvals = approvals,
            Reply::Tree { root, result } => {
                if self.current.as_deref() != Some(root.as_str()) {
                    return;
                }
                if let Ok(tree) = result {
                    self.tree = tree;
                    let items = self.tree_items();
                    if let Some(Popup::Picker(picker)) = self.popup.as_mut()
                        && picker.purpose == Purpose::Tree
                    {
                        picker.items = items;
                    }
                }
            }
            Reply::Files { query, result } => {
                if let Some(suggest) = self.suggest.as_mut()
                    && suggest.kind == SuggestKind::File
                    && suggest.query == query
                {
                    suggest.items = result
                        .unwrap_or_default()
                        .into_iter()
                        .map(|path| PickItem {
                            label: path.clone(),
                            detail: String::new(),
                            value: path,
                        })
                        .collect();
                    suggest.sel = suggest.sel.min(suggest.items.len().saturating_sub(1));
                }
            }
            Reply::Traces { generation, result } => {
                if generation != self.traces.generation {
                    return;
                }
                match result {
                    Ok(list) => self.traces.set_list(list),
                    Err(e) => {
                        self.traces.loading = false;
                        self.traces.error = Some(e);
                    }
                }
            }
            Reply::TraceTree { trace_id, result } => match result {
                Ok(roots) => self.traces.set_tree(trace_id, roots),
                Err(e) => {
                    self.traces.tree_loading = false;
                    self.traces.tree_error = Some(e);
                }
            },
            Reply::Forked(result) => match result {
                Ok(id) => {
                    self.refresh_sessions_soon();
                    self.open_session(id);
                    self.notify("conversa bifurcada", Tone::Info);
                }
                Err(e) => self.notify(e, Tone::Error),
            },
            Reply::Done(Ok(message)) => {
                if !message.is_empty() {
                    self.notify(message, Tone::Info);
                }
            }
            Reply::Done(Err(e)) => self.notify(e, Tone::Error),
            Reply::Sessions(Err(e))
            | Reply::Models(Err(e))
            | Reply::Providers(Err(e))
            | Reply::Agents(Err(e))
            | Reply::Approvals(Err(e)) => self.notify(e, Tone::Error),
            Reply::Skills(Err(_)) | Reply::Functions(Err(_)) => {}
        }
    }

    /// Rebuild display items after the transcript changed. Called before
    /// every draw.
    pub fn sync(&mut self) {
        if self.items_version == self.transcript.version {
            return;
        }
        self.items_version = self.transcript.version;
        self.items = build_items(self.transcript.entries());
        if let Some(sel) = self.sel_item {
            self.sel_item = (!self.items.is_empty()).then(|| sel.min(self.items.len() - 1));
        }
        self.refresh_ask();
    }
}
