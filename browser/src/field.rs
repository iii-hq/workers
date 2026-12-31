//! The field a person types in (`browser::field::*`,
//! `browser::on-field-event`).
//!
//! A phone opens its keyboard for a field it knows: what kind it is, what is
//! written in it, where the caret is. A picture of the page says none of it,
//! so while somebody watches a tab a script (`field.js`) runs in each of its
//! documents, in a world the page cannot see, and says what has the focus.
//! Here:
//!
//! - the documents are followed, also the frames of other sites, which
//!   Chromium runs in processes of their own (payment forms live there), and
//!   the field of a frame gets its place in the page;
//! - what the viewers write arrives as numbered edits, by function or over the
//!   video (`crate::live`), and is applied in order and once, inside the page;
//! - the state goes out as `browser::on-field-event`: whole, never a
//!   difference, and at most one each `EVERY`.
//!
//! The value of a password never leaves its page, and nothing written is ever
//! in a log or in an error.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::{page as browser_page, target};
use chromiumoxide::cdp::js_protocol::runtime;
use futures::StreamExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::Instant;

use crate::config::SharedConfig;
use crate::events::{Emitter, EventKind};
use crate::functions::field::Edit;
use crate::session::holds::Leave;
use crate::session::{Session, Tab, now_ms};

pub mod ask;

const SCRIPT: &str = include_str!("field.js");
/// The world the script runs in, and the binding it reports through, which
/// only that world sees.
const WORLD: &str = "iii-field";
const BINDING: &str = "__iiiField";

/// Between two events of a tab.
const EVERY: Duration = Duration::from_millis(50);
/// The focus leaves one field a moment before it is in the next, and a page
/// that draws a field anew takes it away and gives it back: no field is said
/// once it lasts.
const GONE: Duration = Duration::from_millis(60);
/// A field is a person's when it got the focus this soon after what they did.
const THEIRS_MS: i64 = 1_000;
/// How long the page may take to answer. It may be busy with its own script,
/// and what was sent to it still arrives then.
const PATIENCE: Duration = Duration::from_secs(5);
/// Whoever asked for the field without watching counts as there this long.
const ASKED: Duration = Duration::from_secs(60);
/// The last number of a viewer that went is kept this long: it may come back
/// and send again what it does not know arrived.
const REMEMBERED: Duration = Duration::from_secs(600);
const MAX_VIEWERS: usize = 64;
/// Refused edits still named for each viewer once an event had them, and
/// before one did.
const MAX_REFUSED: usize = 64;
const MAX_UNSAID: usize = 10_000;
/// Events remembered, for the edits that were made on what they said.
const MAX_SAID: usize = 64;
/// Edits that wait for their turn.
const MAX_WAITING: usize = 2_000;
/// Frames in frames.
const MAX_DEPTH: usize = 8;
/// Frames of other sites a tab's script runs in at once.
const MAX_TARGETS: usize = 24;
/// Documents of a tab.
const MAX_DOCS: usize = 1_000;
/// Times a frame's script is looked for, each `EVERY` times ten after the last.
const MAX_LOOKS: u32 = 10;

/// Who gave a field the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// Somebody who watches, within a second of what they did.
    Person,
    Agent,
    /// The page itself.
    Page,
}

/// The field that has the focus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FieldState {
    /// Names the field for `browser::field::edit`, as long as its page lives.
    pub id: String,
    /// `text`: `secret_value` is all that is written in it. `rich`: an editor
    /// of the page's own, or a text over 20000 characters, which has none.
    pub kind: String,
    /// The keyboard it takes: `text`, `email`, `url`, `tel`, `number`,
    /// `decimal`, `search`, or `none` (the page draws its own).
    pub mode: String,
    /// What the keyboard's own key does: `next`, `go`, `search`, `send`,
    /// `done`, or `enter` (a new line).
    pub action: String,
    /// The tokens of the field's `autocomplete`.
    pub autofill: Vec<String>,
    pub label: String,
    pub placeholder: String,
    /// Its place among the fields of the page, from 1, in the order of Tab.
    pub index: u32,
    pub count: u32,
    /// What is written in the field. Named so because the engine's traces keep
    /// no value with `secret` in its name. None for a `secret` or `rich` field.
    pub secret_value: Option<String>,
    /// The selection in UTF-16 units: its start and end. None for `rich`.
    pub selection: Option<[u32; 2]>,
    /// The value's length in UTF-16 units. None for `rich`.
    pub length: Option<u32>,
    /// A password, or another field the page hides: only its `length` is said.
    pub secret: bool,
    pub multiline: bool,
    /// The most characters it takes, when the page says so.
    pub max: Option<u32>,
    /// Whether the keyboard may correct what is written.
    pub correct: bool,
    /// `none`, `sentences`, `words` or `characters`.
    pub capitalize: String,
    /// Where it is in the picture of the page: x, y, width and height, in CSS
    /// px.
    pub rect: [f64; 4],
    /// The host the field's own document comes from.
    pub site: String,
    pub by: By,
}

/// `browser::on-field-event`, and what `browser::field::get` answers: the
/// field of a tab that has the focus, whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FieldEvent {
    pub session_id: String,
    /// Grows with every change. An event with a lower one is old.
    pub rev: u64,
    /// None while nothing that takes letters has the focus.
    pub field: Option<FieldState>,
    /// For each viewer that is there, the number of the last of its edits that
    /// was taken, a refused one too.
    pub ack: BTreeMap<String, u64>,
    /// The numbers of the edits that came for a field that was not there any
    /// more, by viewer.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused: BTreeMap<String, Vec<u64>>,
}

/// What the script says of its document.
#[derive(Debug, Clone, Deserialize)]
struct Said {
    seq: u64,
    state: Option<State>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum State {
    Field(Box<InPage>),
    /// A frame has the focus: which, where its own viewport begins and at what
    /// scale, the fields before it and in all, and whether any comes after.
    Frame {
        frame: u64,
        place: [f64; 3],
        before: u32,
        count: u32,
        later: bool,
    },
    /// Something in an element that hides what is in it.
    Host {
        host: u64,
    },
}

#[derive(Debug, Clone, Deserialize)]
struct InPage {
    id: u64,
    kind: String,
    mode: String,
    action: String,
    autofill: Vec<String>,
    label: String,
    placeholder: String,
    index: u32,
    count: u32,
    value: Option<String>,
    selection: Option<[u32; 2]>,
    length: Option<u32>,
    secret: bool,
    multiline: bool,
    max: Option<u32>,
    correct: bool,
    capitalize: String,
    rect: [f64; 4],
    site: String,
    clicks: u64,
}

/// The script's answer to `edit` and `step`.
#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(flatten)]
    said: Said,
    #[serde(default)]
    refused: Vec<u64>,
    #[serde(default)]
    moved: bool,
    #[serde(default)]
    frame: Option<u64>,
}

/// A document the script runs in: the CDP session of its target (None for the
/// page's own) and its context there.
type DocKey = (Option<String>, i64);

/// Documents are numbered on through tabs that sleep and workers that start
/// again: an edit that comes late finds no other field by its field's id.
static DOCS: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(now_ms().unsigned_abs()));

struct Doc {
    /// Its number in the ids of its fields.
    number: u64,
    unique: String,
    frame: String,
    seq: u64,
    state: Option<State>,
    /// The frame that has the focus in it, once Chromium said which.
    child: Option<String>,
}

/// The numbered edits of a viewer.
struct Taken {
    n: u64,
    /// Those refused, and whether an event has said so.
    refused: VecDeque<(u64, bool)>,
    at: Instant,
}

/// What an event said, for the edits made on it.
struct Record {
    rev: u64,
    field: Option<String>,
    seq: u64,
}

#[derive(Default)]
struct Inner {
    docs: HashMap<DocKey, Doc>,
    /// The targets of frames of other sites, by their CDP session.
    targets: HashMap<String, String>,
    attaching: HashSet<String>,
    /// The documents `reach` runs for, and whether they spoke again meanwhile.
    reaching: HashMap<DocKey, bool>,
    /// The field said last: its id, who gave it the focus, and the clicks it
    /// had.
    current: Option<(String, By, u64)>,
    taken: HashMap<String, Taken>,
    records: VecDeque<Record>,
    last: Option<FieldEvent>,
    /// Since when there is no field, until an event says so.
    gone: Option<Instant>,
    /// Who is there: by name, those who asked for the field and when, and the
    /// stream of each who gets the video.
    viewers: HashSet<String>,
    asked: HashMap<String, Instant>,
    streams: HashMap<String, String>,
    /// The frame that has the focus and no script, and the times it was looked
    /// for.
    lost: Option<(DocKey, u64, u32)>,
}

impl Inner {
    fn is_there(&self, viewer: &str) -> bool {
        self.viewers.contains(viewer)
            || self.streams.contains_key(viewer)
            || self.asked.contains_key(viewer)
    }

    /// The document of a frame.
    fn doc_of(&self, frame: &str) -> Option<(&DocKey, &Doc)> {
        self.docs.iter().find(|(_, doc)| doc.frame == frame)
    }
}

/// A field and the documents that lead to it, the page's own first, each with
/// its element for the frame of the next.
struct Found {
    field: FieldState,
    clicks: u64,
    path: Vec<(DocKey, Option<u64>)>,
    seq: u64,
}

/// What waits for its turn at the field.
/// `leave`: none for a person's.
enum Work {
    Edit {
        viewer: String,
        field: String,
        edits: Vec<Edit>,
        leave: Option<Leave>,
        done: Done,
    },
    Step {
        field: Option<String>,
        way: i32,
        leave: Option<Leave>,
        done: Done,
    },
}

fn whose(leave: &Option<Leave>) -> By {
    match leave {
        Some(_) => By::Agent,
        None => By::Person,
    }
}

enum Done {
    Answer(oneshot::Sender<()>),
    /// Over the video: the host holds back what came after.
    Host(Box<dyn FnOnce() + Send>),
}

impl Done {
    fn done(self) {
        match self {
            Self::Answer(answer) => {
                let _ = answer.send(());
            }
            Self::Host(applied) => applied(),
        }
    }
}

/// Whether the script runs in the tab's documents.
#[derive(Default)]
struct Watch {
    listening: bool,
    script: Option<String>,
}

/// The fields of a live page.
pub struct Fields {
    page: Page,
    config: SharedConfig,
    /// What the page asks of those who watch.
    pub asks: ask::Asks,
    inner: Mutex<Inner>,
    watch: tokio::sync::Mutex<Watch>,
    watching: AtomicBool,
    changed: Notify,
    work: mpsc::UnboundedSender<Work>,
    todo: Mutex<Option<mpsc::UnboundedReceiver<Work>>>,
    waiting: AtomicUsize,
    /// Commands on their way to frames of other sites.
    calls: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_call: AtomicU64,
    person_at: AtomicI64,
    agent_at: AtomicI64,
    /// The act that the last window was for.
    opened_at: AtomicI64,
}

/// A CDP command by name: what the frames of other sites take is sent by hand,
/// and the page takes the same.
struct Raw {
    method: &'static str,
    params: Value,
}

impl Serialize for Raw {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.params.serialize(serializer)
    }
}

impl chromiumoxide::types::Method for Raw {
    fn identifier(&self) -> chromiumoxide::types::MethodId {
        self.method.into()
    }
}

impl chromiumoxide::types::Command for Raw {
    type Response = Value;
}

/// A rect of a frame as it is in the page: `places` are where the viewports of
/// the frames that lead to it begin and their scales, the outermost first.
fn through(places: Vec<[f64; 3]>, rect: [f64; 4]) -> [f64; 4] {
    let place = |[left, top, width, height]: [f64; 4], [x, y, scale]: [f64; 3]| {
        let [left, top] = [x + left * scale, y + top * scale];
        [left, top, width * scale, height * scale]
    };
    places.into_iter().rev().fold(rect, place)
}

impl Fields {
    pub fn new(page: Page, config: SharedConfig) -> Self {
        let (work, todo) = mpsc::unbounded_channel();
        Self {
            page,
            config,
            asks: ask::Asks::default(),
            inner: Mutex::default(),
            watch: tokio::sync::Mutex::default(),
            watching: AtomicBool::new(false),
            changed: Notify::new(),
            work,
            todo: Mutex::new(Some(todo)),
            waiting: AtomicUsize::new(0),
            calls: Mutex::default(),
            next_call: AtomicU64::new(1),
            person_at: AtomicI64::new(0),
            agent_at: AtomicI64::new(0),
            opened_at: AtomicI64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Somebody who watches touched the page or pressed a key, or an agent acts
    /// on it.
    pub fn acted(&self, by: By) {
        match by {
            By::Person => self.person_at.store(now_ms(), Ordering::Relaxed),
            By::Agent => self.agent_at.store(now_ms(), Ordering::Relaxed),
            By::Page => {}
        }
    }

    fn who(&self) -> By {
        let (person, agent) = (
            self.person_at.load(Ordering::Relaxed),
            self.agent_at.load(Ordering::Relaxed),
        );
        let recent = |at: i64| now_ms() - at <= THEIRS_MS;
        match (recent(person) && person >= agent, recent(agent)) {
            (true, _) => By::Person,
            (_, true) => By::Agent,
            _ => By::Page,
        }
    }

    /// Who a window that opens now is for: an act opens one, as in a browser,
    /// and more of them are the page's own.
    pub fn who_opens(&self) -> By {
        let by = self.who();
        let at = match by {
            By::Person => self.person_at.load(Ordering::Relaxed),
            By::Agent => self.agent_at.load(Ordering::Relaxed),
            By::Page => return by,
        };
        match self.opened_at.swap(at, Ordering::Relaxed) == at {
            true => By::Page,
            false => by,
        }
    }

    // -----------------------------------------------------------------------
    // Commands

    /// A command for the page, or for a frame of another site.
    pub(crate) async fn command(
        &self,
        target: Option<&str>,
        method: &'static str,
        params: Value,
    ) -> Result<Value, String> {
        let failed = |what: &str| format!("{method}: {what}");
        let Some(target) = target else {
            let answer = self.page.execute(Raw { method, params });
            return match tokio::time::timeout(PATIENCE, answer).await {
                Ok(Ok(answer)) => Ok(answer.result.clone()),
                // Without the page's own words.
                Ok(Err(_)) => Err(failed("refused")),
                Err(_) => Err(failed("no answer")),
            };
        };
        let id = self.next_call.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.calls().insert(id, answer);
        let message = json!({ "id": id, "method": method, "params": params });
        let send = Raw {
            method: "Target.sendMessageToTarget",
            params: json!({ "sessionId": target, "message": message.to_string() }),
        };
        let answer = async {
            self.page.execute(send).await.map_err(|_| "refused")?;
            answered.await.map_err(|_| "its frame went")
        };
        let answer = tokio::time::timeout(PATIENCE, answer).await;
        self.calls().remove(&id);
        let mut answer = answer.unwrap_or(Err("no answer")).map_err(failed)?;
        match answer.get("error") {
            Some(_) => Err(failed("refused")),
            None => Ok(answer["result"].take()),
        }
    }

    fn calls(&self) -> MutexGuard<'_, HashMap<u64, oneshot::Sender<Value>>> {
        self.calls.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `iiiField.<call>` in a document, by value.
    async fn script(&self, doc: &DocKey, call: &str) -> Result<Value, String> {
        self.evaluate(doc, &format!("globalThis.iiiField.{call}"))
            .await
    }

    async fn evaluate(&self, doc: &DocKey, expression: &str) -> Result<Value, String> {
        let mut answer = self
            .command(
                doc.0.as_deref(),
                runtime::EvaluateParams::IDENTIFIER,
                json!({
                    "expression": expression,
                    "contextId": doc.1,
                    "returnByValue": true,
                }),
            )
            .await?;
        if answer.get("exceptionDetails").is_some() {
            return Err("the field's script failed".to_string());
        }
        Ok(answer["result"]["value"].take())
    }

    /// A node of a document as Chromium knows it: its object there, held by
    /// `group`, and its description.
    async fn node(&self, doc: &DocKey, call: &str, group: &str) -> Result<(Value, Value), String> {
        let target = doc.0.as_deref();
        let element = json!({
            "expression": format!("globalThis.iiiField.{call}"),
            "contextId": doc.1,
            "objectGroup": group,
        });
        let element = self
            .command(target, runtime::EvaluateParams::IDENTIFIER, element)
            .await?;
        let object = element["result"]["objectId"].clone();
        let describe = json!({ "objectId": object, "depth": 1, "pierce": true });
        let mut node = self.command(target, "DOM.describeNode", describe).await?;
        Ok((object, node["node"].take()))
    }

    /// A name for the objects one look holds in the page: looks run beside each
    /// other, and each lets go of its own.
    fn group(&self) -> String {
        format!("{WORLD}-{}", self.next_call.fetch_add(1, Ordering::Relaxed))
    }

    async fn release(&self, doc: &DocKey, group: &str) {
        let group = json!({ "objectGroup": group });
        let _ = self
            .command(doc.0.as_deref(), "Runtime.releaseObjectGroup", group)
            .await;
    }

    // -----------------------------------------------------------------------
    // Documents

    /// Have the script run in every document of the tab, now and from here on.
    /// Nothing once it does.
    async fn install(&self) -> Result<(), String> {
        let mut watch = self.watch.lock().await;
        if watch.script.is_some() {
            return Ok(());
        }
        watch.script = Some(self.install_in(None).await?);
        self.watching.store(true, Ordering::Relaxed);
        Ok(())
    }

    async fn install_in(&self, target: Option<&str>) -> Result<String, String> {
        if target.is_some() {
            self.command(target, "Page.enable", json!({})).await?;
            self.command(target, "Runtime.enable", json!({})).await?;
        }
        let binding = json!({ "name": BINDING, "executionContextName": WORLD });
        self.command(target, "Runtime.addBinding", binding).await?;
        let script = json!({ "source": SCRIPT, "worldName": WORLD, "runImmediately": true });
        let script = self
            .command(target, "Page.addScriptToEvaluateOnNewDocument", script)
            .await?;
        let id = script["identifier"].as_str();
        Ok(id.unwrap_or_default().to_string())
    }

    /// Nobody watches any more: the page runs nothing of ours.
    async fn uninstall(&self) {
        let mut watch = self.watch.lock().await;
        // Somebody came for the page's questions, which need it.
        if self.asks.are_on() {
            return;
        }
        let Some(script) = watch.script.take() else {
            return;
        };
        self.watching.store(false, Ordering::Relaxed);
        let remove = json!({ "identifier": script });
        let _ = self
            .command(None, "Page.removeScriptToEvaluateOnNewDocument", remove)
            .await;
        let (docs, targets) = {
            let mut inner = self.lock();
            let docs: Vec<DocKey> = inner.docs.keys().cloned().collect();
            for doc in inner.docs.values_mut() {
                doc.state = None;
            }
            inner.gone = None;
            inner.last = None;
            inner.current = None;
            let targets = std::mem::take(&mut inner.targets);
            (docs, targets)
        };
        // At once: each may take its whole patience, and other tabs wait.
        let stops = docs.iter().map(|doc| self.script(doc, "stop()"));
        futures::future::join_all(stops).await;
        for target in targets.into_keys() {
            self.forget_target(&target);
            let detach = json!({ "sessionId": target });
            let _ = self
                .command(None, target::DetachFromTargetParams::IDENTIFIER, detach)
                .await;
        }
    }

    fn forget_target(&self, session: &str) {
        let mut inner = self.lock();
        inner.targets.remove(session);
        inner
            .docs
            .retain(|(target, _), _| target.as_deref() != Some(session));
    }

    fn context_created(&self, target: Option<String>, context: &Value) {
        if context["name"] != WORLD {
            return;
        }
        let (Some(id), Some(frame)) = (
            context["id"].as_i64(),
            context["auxData"]["frameId"].as_str(),
        ) else {
            return;
        };
        let mut inner = self.lock();
        if target.is_none() && frame == self.page.target_id().inner() {
            // Another page: the frames of the one before went with it.
            inner.docs.retain(|(of, _), _| of.is_some());
            self.asks.page_went();
        } else if inner.docs.len() >= MAX_DOCS {
            return;
        }
        let doc = Doc {
            number: DOCS.fetch_add(1, Ordering::Relaxed),
            unique: context["uniqueId"].as_str().unwrap_or_default().to_string(),
            frame: frame.to_string(),
            seq: 0,
            state: None,
            child: None,
        };
        // The document before it in that frame is gone.
        inner.docs.retain(|_, old| old.frame != doc.frame);
        inner.docs.insert((target, id), doc);
    }

    fn context_destroyed(&self, unique: &str) {
        self.lock().docs.retain(|_, doc| doc.unique != unique);
        self.changed.notify_one();
    }

    fn contexts_cleared(&self, target: Option<&str>) {
        let mut inner = self.lock();
        inner.docs.retain(|(of, _), _| of.as_deref() != target);
        drop(inner);
        self.changed.notify_one();
    }

    /// What a document says. Which frame of it has the focus, and what hides
    /// in an element, only Chromium knows: the element to ask it about, and
    /// whether it is a frame.
    fn note(&self, key: &DocKey, said: Said) -> Option<(u64, bool)> {
        let mut inner = self.lock();
        let doc = inner.docs.get_mut(key)?;
        if said.seq <= doc.seq {
            return None;
        }
        let before = match &doc.state {
            Some(State::Frame { frame, .. }) => Some(*frame),
            _ => None,
        };
        doc.seq = said.seq;
        doc.state = said.state;
        let ask = match &doc.state {
            Some(State::Frame { frame, .. }) if before != Some(*frame) => {
                doc.child = None;
                Some((*frame, true))
            }
            Some(State::Host { host }) => Some((*host, false)),
            _ => None,
        };
        drop(inner);
        self.changed.notify_one();
        ask
    }

    /// The same, asked beside.
    fn note_and_ask(self: &Arc<Self>, key: DocKey, said: Said) {
        if let Some((element, is_frame)) = self.note(&key, said) {
            let fields = self.clone();
            tokio::spawn(async move { fields.ask_about(&key, element, is_frame).await });
        }
    }

    async fn ask_about(&self, key: &DocKey, element: u64, is_frame: bool) -> Option<DocKey> {
        let found = match is_frame {
            true => self.follow(key, element).await.map(Some),
            false => self.look_inside(key, element).await.map(|_| None),
        };
        if is_frame {
            // The place of what it asks is known from now on.
            self.asks.changed.notify_one();
        }
        if let Err(error) = &found {
            tracing::debug!(%error, is_frame, "a page's field was not found");
        }
        found.ok().flatten()
    }

    /// The document in the frame that has the focus in `doc`.
    async fn follow(&self, doc: &DocKey, element: u64) -> Result<DocKey, String> {
        let frame = self.frame_of(doc, element).await?;
        if let Some(doc) = self.lock().docs.get_mut(doc)
            && matches!(doc.state, Some(State::Frame { frame, .. }) if frame == element)
        {
            doc.child = Some(frame.clone());
        }
        let inside = self.doc_in(frame).await;
        self.changed.notify_one();
        inside
    }

    async fn frame_of(&self, doc: &DocKey, element: u64) -> Result<String, String> {
        let group = self.group();
        let element = format!("element({element})");
        let node = self.node(doc, &element, &group).await;
        self.release(doc, &group).await;
        let (_, node) = node?;
        Ok(node["frameId"].as_str().ok_or("no frame")?.to_string())
    }

    /// The document in a frame, where the script is brought when it is of
    /// another site.
    async fn doc_in(&self, frame: String) -> Result<DocKey, String> {
        self.attach_once(&frame).await?;
        let until = Instant::now() + Duration::from_millis(500);
        loop {
            let found = {
                let inner = self.lock();
                let found = inner.doc_of(&frame).filter(|(_, doc)| doc.seq > 0);
                found.map(|(key, _)| key.clone())
            };
            match found {
                Some(found) => return Ok(found),
                None if Instant::now() > until => return Err("a frame without a script".into()),
                None => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        }
    }

    /// A frame hears nothing when one in it gets the focus, and finds out at
    /// its next look. When `doc` has a field, the documents around it are
    /// asked, from the page's own on, until they lead to it.
    async fn reach(&self, doc: &DocKey) {
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            let mut at = {
                let inner = self.lock();
                let is_field = |doc: &Doc| matches!(doc.state, Some(State::Field(_)));
                if !inner.docs.get(doc).is_some_and(is_field) || self.leads_to(&inner, doc) {
                    return;
                }
                let root = inner.doc_of(self.page.target_id().inner());
                root.map(|(key, _)| key.clone())
            };
            for _ in 0..MAX_DEPTH {
                let Some(key) = at.take() else { break };
                let Ok(said) = self.script(&key, "look()").await else {
                    break;
                };
                let Ok(said) = serde_json::from_value::<Said>(said) else {
                    break;
                };
                if let Some((element, is_frame)) = self.note(&key, said) {
                    at = self.ask_about(&key, element, is_frame).await;
                } else {
                    let inner = self.lock();
                    let child = inner.docs.get(&key).and_then(|doc| doc.child.as_deref());
                    let child = child.and_then(|frame| inner.doc_of(frame));
                    at = child
                        .map(|(key, _)| key.clone())
                        .filter(|child| child != doc);
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn leads_to(&self, inner: &Inner, doc: &DocKey) -> bool {
        let found = self.find(inner);
        found.is_ok_and(|found| found.path.last().is_some_and(|(last, _)| last == doc))
    }

    /// Nothing for a frame whose script is known, or on its way there.
    async fn attach_once(&self, frame: &str) -> Result<(), String> {
        let attach = {
            let mut inner = self.lock();
            let known = inner.doc_of(frame).is_some()
                || inner.targets.values().any(|target| target == frame);
            !known && inner.targets.len() < MAX_TARGETS && inner.attaching.insert(frame.to_string())
        };
        if !attach {
            return Ok(());
        }
        let attached = self.attach(frame).await;
        self.lock().attaching.remove(frame);
        attached
    }

    /// A frame of another site is a target of its own. The page's session
    /// reaches it by messages (`flatten: false`): chromiumoxide follows pages
    /// only.
    async fn attach(&self, frame: &str) -> Result<(), String> {
        let attach = json!({ "targetId": frame, "flatten": false });
        let attached = self
            .command(None, target::AttachToTargetParams::IDENTIFIER, attach)
            .await?;
        let session = attached["sessionId"].as_str().ok_or("no session")?;
        self.lock()
            .targets
            .insert(session.to_string(), frame.to_string());
        let installed = async {
            self.install_in(Some(session)).await?;
            match self.asks.are_on() {
                true => self.install_asks(Some(session)).await,
                false => Ok(()),
            }
        };
        let installed = installed.await;
        if installed.is_err() {
            self.forget_target(session);
        }
        installed
    }

    /// Hand the script the closed shadow root of an element.
    async fn look_inside(&self, doc: &DocKey, element: u64) -> Result<(), String> {
        let group = self.group();
        let found = self.adopt(doc, element, &group).await;
        self.release(doc, &group).await;
        found
    }

    async fn adopt(&self, doc: &DocKey, element: u64, group: &str) -> Result<(), String> {
        let element = format!("element({element})");
        let (host, node) = self.node(doc, &element, group).await?;
        let mut roots = node["shadowRoots"].as_array().into_iter().flatten();
        let Some(root) = roots.find(|root| root["shadowRootType"] == "closed") else {
            return Ok(());
        };
        let root = json!({
            "backendNodeId": root["backendNodeId"],
            "executionContextId": doc.1,
            "objectGroup": group,
        });
        let target = doc.0.as_deref();
        let root = self.command(target, "DOM.resolveNode", root).await?;
        let adopt = json!({
            "objectId": host,
            "functionDeclaration": "function (root) { iiiField.adopt(this, root) }",
            "arguments": [{ "objectId": root["object"]["objectId"] }],
        });
        self.command(target, "Runtime.callFunctionOn", adopt)
            .await?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // The field

    /// The field that has the focus, through the frames that lead to it, or
    /// the frame it is in when no script runs there.
    fn find(&self, inner: &Inner) -> Result<Found, Option<(DocKey, u64)>> {
        let mut frame = self.page.target_id().inner().clone();
        let mut path = Vec::new();
        let (mut before, mut around) = (0, 0);
        let mut places = Vec::new();
        let (mut around_it, mut goes_on) = (None, false);
        for _ in 0..MAX_DEPTH {
            let (key, doc) = inner.doc_of(&frame).ok_or(around_it.take())?;
            path.push((key.clone(), None));
            match doc.state.as_ref().ok_or(None)? {
                State::Host { .. } => return Err(None),
                State::Frame {
                    frame: element,
                    place,
                    before: more,
                    count,
                    later,
                } => {
                    goes_on |= later;
                    before += more;
                    around += count;
                    places.push(*place);
                    path.last_mut().expect("just pushed").1 = Some(*element);
                    around_it = Some((key.clone(), *element));
                    frame = doc.child.clone().ok_or(None)?;
                }
                State::Field(field) => {
                    let rect = through(places, field.rect);
                    let field = field.as_ref().clone();
                    return Ok(Found {
                        clicks: field.clicks,
                        seq: doc.seq,
                        path,
                        field: FieldState {
                            id: format!("f{}-{}", doc.number, field.id),
                            kind: field.kind,
                            mode: field.mode,
                            // The last of its frame, not of the page.
                            action: match field.action.as_str() {
                                "done" if goes_on => "next".to_string(),
                                _ => field.action,
                            },
                            autofill: field.autofill,
                            label: field.label,
                            placeholder: field.placeholder,
                            index: before + field.index,
                            count: around + field.count,
                            secret_value: field.value,
                            selection: field.selection,
                            length: field.length,
                            secret: field.secret,
                            multiline: field.multiline,
                            max: field.max,
                            correct: field.correct,
                            capitalize: field.capitalize,
                            rect: rect.map(|side| (side * 10.0).round() / 10.0),
                            site: field.site,
                            by: By::Page,
                        },
                    });
                }
            }
        }
        Err(None)
    }

    /// The state as an event, a new one when something changed. None: no
    /// field, for too short a time to say so.
    fn event(&self, tab: &Tab, now: bool) -> Option<FieldEvent> {
        let mut inner = self.lock();
        let found = self.find(&inner);
        inner.lost = match &found {
            Err(Some((doc, element))) => {
                let looks = match &inner.lost {
                    Some((of, frame, looks)) if (of, frame) == (doc, element) => *looks,
                    _ => 0,
                };
                Some((doc.clone(), *element, looks))
            }
            _ => None,
        };
        let found = found.ok();
        let time = Instant::now();
        match &found {
            Some(_) => inner.gone = None,
            None => {
                let had = inner.last.as_ref().is_some_and(|last| last.field.is_some());
                let since = *inner.gone.get_or_insert(time);
                if had && !now && time - since < GONE {
                    return None;
                }
            }
        }
        let seq = found.as_ref().map_or(0, |found| found.seq);
        let field = found.map(|found| {
            let mut field = found.field;
            let by = match &inner.current {
                Some((id, by, clicks)) if *id == field.id => {
                    // Touched again: the keyboard may have closed meanwhile.
                    match found.clicks > *clicks && self.who() == By::Person {
                        true => By::Person,
                        false => *by,
                    }
                }
                _ => self.who(),
            };
            inner.current = Some((field.id.clone(), by, found.clicks));
            field.by = by;
            field
        });
        if field.is_none() {
            inner.current = None;
        }
        inner.asked.retain(|_, at| time - *at < ASKED);
        let mut taken = std::mem::take(&mut inner.taken);
        taken.retain(|viewer, taken| {
            if inner.is_there(viewer) {
                taken.at = time;
            }
            time - taken.at < REMEMBERED
        });
        inner.taken = taken;
        let mut ack = BTreeMap::new();
        let mut refused = BTreeMap::new();
        let there = |(viewer, _): &(&String, &Taken)| inner.is_there(viewer);
        for (viewer, taken) in inner.taken.iter().filter(there) {
            ack.insert(viewer.clone(), taken.n);
            if !taken.refused.is_empty() {
                let numbers = taken.refused.iter().map(|(n, _)| *n).collect();
                refused.insert(viewer.clone(), numbers);
            }
        }
        if let Some(last) = &inner.last
            && (&last.field, &last.ack, &last.refused) == (&field, &ack, &refused)
        {
            return Some(last.clone());
        }
        let event = FieldEvent {
            session_id: tab.id.clone(),
            rev: tab.field_rev.fetch_add(1, Ordering::Relaxed) + 1,
            field,
            ack,
            refused,
        };
        for viewer in event.refused.keys() {
            if let Some(taken) = inner.taken.get_mut(viewer) {
                taken.refused.iter_mut().for_each(|(_, said)| *said = true);
            }
        }
        inner.records.push_back(Record {
            rev: event.rev,
            field: event.field.as_ref().map(|field| field.id.clone()),
            seq,
        });
        if inner.records.len() > MAX_SAID {
            inner.records.pop_front();
        }
        inner.last = Some(event.clone());
        // Whoever observes hears it too, also when it is the answer to a call.
        self.changed.notify_one();
        Some(event)
    }

    /// The script's number for the state the viewer's text comes from.
    fn base(inner: &Inner, field: &str, edit: &Edit) -> Option<u64> {
        let rev = edit.rev?;
        let mut records = inner.records.iter().rev();
        let heard = records.find(|record| record.rev <= rev)?;
        (heard.field.as_deref() == Some(field)).then_some(heard.seq)
    }

    // -----------------------------------------------------------------------
    // Edits and steps, one at a time

    /// Edits that came over the video, in the order they came; `applied` once
    /// the page has them.
    pub fn edit_later(
        &self,
        viewer: String,
        field: String,
        edits: Vec<Edit>,
        applied: Box<dyn FnOnce() + Send>,
    ) {
        self.acted(By::Person);
        let work = Work::Edit {
            viewer,
            field,
            edits,
            leave: None,
            done: Done::Host(applied),
        };
        // Without room for it, it is sent again. The host hears nothing then,
        // and holds what follows as for one that is late.
        self.queue(work);
    }

    /// False without room for it.
    fn queue(&self, work: Work) -> bool {
        if self.waiting.fetch_add(1, Ordering::Relaxed) >= MAX_WAITING {
            self.waiting.fetch_sub(1, Ordering::Relaxed);
            return false;
        }
        self.work.send(work).is_ok()
    }

    async fn wait_for(&self, work: impl FnOnce(Done) -> Work) -> Result<(), String> {
        let (done, applied) = oneshot::channel();
        if !self.queue(work(Done::Answer(done))) {
            return Err("too many edits wait for the page".to_string());
        }
        applied.await.map_err(|_| "the page closed".to_string())
    }

    async fn apply(self: &Arc<Self>, viewer: &str, field: &str, edits: Vec<Edit>, by: By) {
        let edits: Vec<Edit> = {
            let mut inner = self.lock();
            if inner.taken.len() >= MAX_VIEWERS && !inner.taken.contains_key(viewer) {
                let oldest = inner.taken.iter().min_by_key(|(_, taken)| taken.at);
                let oldest = oldest.map(|(viewer, _)| viewer.clone());
                oldest.map(|viewer| inner.taken.remove(&viewer));
            }
            let taken = inner
                .taken
                .entry(viewer.to_string())
                .or_insert_with(|| Taken {
                    n: 0,
                    refused: VecDeque::new(),
                    at: Instant::now(),
                });
            taken.at = Instant::now();
            let mut last = taken.n;
            let new = |edit: &Edit| {
                let new = edit.n.is_none_or(|n| n > last);
                last = edit.n.unwrap_or(0).max(last);
                new
            };
            edits.into_iter().filter(new).collect()
        };
        // A key is the browser's to press; what is between two goes at once.
        for run in edits.chunk_by(|a, b| a.is_text() && b.is_text()) {
            let refused = self.apply_run(viewer, field, run, by).await;
            let mut inner = self.lock();
            if let Some(taken) = inner.taken.get_mut(viewer) {
                let numbers = run.iter().filter_map(|edit| edit.n);
                let some = numbers.clone().any(|n| !refused.contains(&n));
                taken.n = numbers.fold(taken.n, u64::max);
                if some {
                    // It goes on after hearing of these.
                    taken.refused.retain(|(_, said)| !said);
                }
                taken.refused.extend(refused.iter().map(|n| (*n, false)));
                let most = |said: bool| if said { MAX_REFUSED } else { MAX_UNSAID };
                while let Some((_, said)) = taken.refused.front()
                    && taken.refused.len() > most(*said)
                {
                    taken.refused.pop_front();
                }
            }
            drop(inner);
            self.changed.notify_one();
        }
    }

    /// The numbers of the edits the field did not take.
    async fn apply_run(
        self: &Arc<Self>,
        viewer: &str,
        field: &str,
        run: &[Edit],
        by: By,
    ) -> Vec<u64> {
        let all = || run.iter().filter_map(|edit| edit.n).collect::<Vec<_>>();
        let (doc, edits) = {
            let inner = self.lock();
            let Some(found) = self
                .find(&inner)
                .ok()
                .filter(|found| found.field.id == field)
            else {
                return all();
            };
            let edits: Vec<Value> = run
                .iter()
                .map(|edit| {
                    json!({
                        "n": edit.n,
                        "rev": edit.rev,
                        "base": Self::base(&inner, field, edit),
                        "from": edit.from.unwrap_or(0),
                        "to": edit.to.or(edit.from).unwrap_or(0),
                        "text": edit.text.as_deref().unwrap_or(""),
                        "select": edit.select,
                    })
                })
                .collect();
            let (doc, _) = found.path.last().expect("a field is in a document");
            (doc.clone(), edits)
        };
        if let Some(way) = run[0].step {
            return match self.walk(Some(field), way, by).await {
                Ok(()) => Vec::new(),
                Err(_) => all(),
            };
        }
        let call = if let Some(key) = run[0].key.as_deref() {
            if self.press(key).await.is_err() {
                return all();
            }
            "look()".to_string()
        } else {
            let id = field
                .rsplit('-')
                .next()
                .and_then(|id| id.parse::<u64>().ok());
            let edits = json!({ "id": id, "viewer": viewer, "edits": edits });
            format!("edit({edits})")
        };
        match self.script(&doc, &call).await {
            Ok(answer) => match serde_json::from_value::<Answer>(answer) {
                Ok(answer) => {
                    self.note_and_ask(doc, answer.said);
                    answer.refused
                }
                Err(_) => Vec::new(),
            },
            // After a key the page may be another. A page that only takes long
            // still gets what was sent.
            Err(_) if run[0].key.is_some() || self.lock().docs.contains_key(&doc) => Vec::new(),
            Err(_) => all(),
        }
    }

    async fn press(&self, name: &str) -> Result<(), String> {
        let spec = crate::functions::act::key_spec(name).ok_or("unknown key")?;
        let key = |r#type: &str, text: Option<&str>| {
            let mut key = json!({
                "type": r#type,
                "key": spec.key,
                "code": spec.code,
                "windowsVirtualKeyCode": spec.windows_virtual_key_code,
                "nativeVirtualKeyCode": spec.windows_virtual_key_code,
            });
            if let Some(text) = text {
                key["text"] = json!(text);
            }
            key
        };
        self.command(None, "Input.dispatchKeyEvent", key("keyDown", spec.text))
            .await?;
        self.command(None, "Input.dispatchKeyEvent", key("keyUp", None))
            .await?;
        Ok(())
    }

    /// Move the focus to the next (1) or the previous (-1) field, or take it
    /// away (0).
    async fn walk(self: &Arc<Self>, field: Option<&str>, way: i32, by: By) -> Result<(), String> {
        let path = {
            let inner = self.lock();
            let found = self.find(&inner).ok();
            if let Some(field) = field
                && found.as_ref().map(|found| found.field.id.as_str()) != Some(field)
            {
                // It has moved on already.
                return Ok(());
            }
            let root = || {
                let root = inner.doc_of(self.page.target_id().inner());
                root.map(|(key, _)| vec![(key.clone(), None)])
            };
            found.map(|found| found.path).or_else(root)
        };
        let mut path = path.ok_or("the page has no script yet")?;
        self.acted(by);
        if way == 0 {
            for (doc, _) in path.iter().rev() {
                self.ask(doc, json!({ "way": 0 })).await?;
            }
            return Ok(());
        }
        let mut from = json!({ "way": way });
        for _ in 0..64 {
            let Some((doc, _)) = path.last().cloned() else {
                return Ok(());
            };
            let answer = self.ask(&doc, from).await?;
            if answer.moved {
                self.reach(&doc).await;
                return Ok(());
            }
            from = match answer.frame {
                // Into the next frame, from its edge.
                Some(element) => {
                    let inside = match self.frame_of(&doc, element).await {
                        Ok(frame) => self.doc_in(frame).await,
                        Err(error) => Err(error),
                    };
                    match inside {
                        Ok(inside) => {
                            path.last_mut().expect("asked").1 = Some(element);
                            path.push((inside, None));
                            json!({ "way": way, "edge": true })
                        }
                        Err(_) => json!({ "way": way, "frame": element }),
                    }
                }
                // Out of this one, from where it stands in the page around it.
                None => {
                    path.pop();
                    let around = path.last().and_then(|(_, element)| *element);
                    json!({ "way": way, "frame": around })
                }
            };
        }
        Ok(())
    }

    /// The page has another size: its field stays in view.
    pub fn reveal(self: &Arc<Self>) {
        let found = self.find(&self.lock()).ok();
        let Some((doc, _)) = found.and_then(|found| found.path.last().cloned()) else {
            return;
        };
        let fields = self.clone();
        tokio::spawn(async move { fields.script(&doc, "reveal()").await });
    }

    async fn ask(self: &Arc<Self>, doc: &DocKey, step: Value) -> Result<Answer, String> {
        let answer = self.script(doc, &format!("step({step})")).await?;
        let answer: Answer =
            serde_json::from_value(answer).map_err(|_| "the field's script failed")?;
        self.note_and_ask(doc.clone(), answer.said.clone());
        Ok(answer)
    }
}

/// A tab's fields, for the functions and for whoever begins to watch.
impl Session {
    /// Whether the page's fields can be told: a page somebody may type in, in
    /// an engine that runs the script.
    fn has_fields(&self) -> bool {
        !self.read_only && self.engine() == crate::config::BrowserEngine::Chromium
    }

    /// Somebody watches: the page's field is followed from now on.
    pub async fn watch_fields(self: &Arc<Self>, emitter: &Arc<Emitter>) -> Result<(), String> {
        if !self.has_fields() || self.fields.watching.load(Ordering::Relaxed) {
            return Ok(());
        }
        {
            let mut watch = self.fields.watch.lock().await;
            if !watch.listening {
                let tasks = listen(self, emitter).await?;
                self.keep(tasks);
                watch.listening = true;
            }
        }
        self.fields.install().await
    }

    /// `watch_fields`, for one who does not wait for it.
    pub fn watch_fields_soon(self: &Arc<Self>, emitter: &Arc<Emitter>) {
        if !self.has_fields() || self.fields.watching.load(Ordering::Relaxed) {
            return;
        }
        let (session, emitter) = (self.clone(), emitter.clone());
        tokio::spawn(async move {
            if let Err(error) = session.watch_fields(&emitter).await {
                tracing::debug!(session_id = %session.id, %error, "the page's fields are not followed");
            }
        });
    }

    /// Called now and then: with nobody there, nothing of ours runs in the
    /// page.
    pub async fn reap_fields(&self) {
        if !self.fields.watching.load(Ordering::Relaxed) {
            return;
        }
        let nobody = || {
            let mut inner = self.fields.lock();
            inner.asked.retain(|_, at| at.elapsed() < ASKED);
            let asks = self.fields.asks.are_on();
            !asks && inner.asked.is_empty() && inner.viewers.is_empty() && inner.streams.is_empty()
        };
        if !nobody() {
            return;
        }
        self.fields.uninstall().await;
        // Somebody came on the way, and took it for followed.
        if !nobody()
            && let Err(error) = self.fields.install().await
        {
            tracing::debug!(session_id = %self.id, %error, "the page's fields are not followed");
        }
    }

    /// The state once it is known: a field that just went may be back at once.
    async fn settled_field(&self) -> FieldEvent {
        if let Some(event) = self.fields.event(&self.tab, false) {
            return event;
        }
        tokio::time::sleep(GONE).await;
        let event = self.fields.event(&self.tab, true);
        event.unwrap_or_else(|| self.tab.no_field())
    }

    fn field_asked(&self, viewer: Option<&str>) {
        let viewer = viewer.unwrap_or_default().to_string();
        let mut inner = self.fields.lock();
        if inner.asked.len() < MAX_VIEWERS || inner.asked.contains_key(&viewer) {
            inner.asked.insert(viewer, Instant::now());
        }
    }

    /// `browser::field::get`.
    pub async fn field(
        self: &Arc<Self>,
        emitter: &Arc<Emitter>,
        viewer: Option<&str>,
    ) -> Result<FieldEvent, String> {
        if !self.has_fields() {
            return Ok(self.tab.no_field());
        }
        self.field_asked(viewer);
        let known = self.fields.watching.load(Ordering::Relaxed);
        self.watch_fields(emitter).await?;
        if !known {
            // The documents answer the script's first run in a moment.
            let until = Instant::now() + Duration::from_millis(300);
            while !self.fields.speaks() && Instant::now() < until {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        Ok(self.settled_field().await)
    }

    /// `browser::field::edit`. Back once the page has them.
    pub async fn edit_field(
        self: &Arc<Self>,
        emitter: &Arc<Emitter>,
        viewer: String,
        field: String,
        edits: Vec<Edit>,
        leave: Option<Leave>,
    ) -> Result<FieldEvent, String> {
        if !self.has_fields() {
            return Ok(self.tab.asleep(Some(&viewer), &edits));
        }
        self.field_asked(Some(&viewer));
        self.watch_fields(emitter).await?;
        self.fields.acted(whose(&leave));
        let edit = |done| Work::Edit {
            viewer,
            field,
            edits,
            leave,
            done,
        };
        self.fields.wait_for(edit).await?;
        Ok(self.settled_field().await)
    }

    /// `browser::field::step`. Back once the focus moved.
    pub async fn step_field(
        self: &Arc<Self>,
        emitter: &Arc<Emitter>,
        viewer: Option<&str>,
        field: Option<String>,
        way: i32,
        leave: Option<Leave>,
    ) -> Result<FieldEvent, String> {
        if !self.has_fields() {
            return Ok(self.tab.no_field());
        }
        self.field_asked(viewer);
        self.watch_fields(emitter).await?;
        let step = |done| Work::Step {
            field,
            way,
            leave,
            done,
        };
        self.fields.wait_for(step).await?;
        Ok(self.settled_field().await)
    }
}

impl Tab {
    fn no_field(&self) -> FieldEvent {
        FieldEvent {
            session_id: self.id.clone(),
            rev: self.field_rev.load(Ordering::Relaxed),
            field: None,
            ack: BTreeMap::new(),
            refused: BTreeMap::new(),
        }
    }

    /// The answer of a tab whose page is not open: no field, and nothing
    /// written lands anywhere.
    pub fn asleep(&self, viewer: Option<&str>, edits: &[Edit]) -> FieldEvent {
        let mut event = self.no_field();
        let numbers: Vec<u64> = edits.iter().filter_map(|edit| edit.n).collect();
        if let (Some(viewer), Some(last)) = (viewer, numbers.iter().max()) {
            event.ack.insert(viewer.to_string(), *last);
            event.refused.insert(viewer.to_string(), numbers);
        }
        event
    }
}

/// Follow the documents of a page, say its field, and apply what is written.
async fn listen(
    session: &Arc<Session>,
    emitter: &Arc<Emitter>,
) -> Result<Vec<tokio::task::JoinHandle<()>>, String> {
    let page = &session.fields.page;
    let failed = |error| format!("the page's fields: {error}");
    let mut created = page
        .event_listener::<runtime::EventExecutionContextCreated>()
        .await
        .map_err(failed)?;
    let mut destroyed = page
        .event_listener::<runtime::EventExecutionContextDestroyed>()
        .await
        .map_err(failed)?;
    let mut cleared = page
        .event_listener::<runtime::EventExecutionContextsCleared>()
        .await
        .map_err(failed)?;
    let mut called = page
        .event_listener::<runtime::EventBindingCalled>()
        .await
        .map_err(failed)?;
    let mut messages = page
        .event_listener::<target::EventReceivedMessageFromTarget>()
        .await
        .map_err(failed)?;
    let mut detached = page
        .event_listener::<target::EventDetachedFromTarget>()
        .await
        .map_err(failed)?;
    let mut attached = page
        .event_listener::<target::EventAttachedToTarget>()
        .await
        .map_err(failed)?;
    let mut files = page
        .event_listener::<browser_page::EventFileChooserOpened>()
        .await
        .map_err(failed)?;

    let fields = session.fields.clone();
    let follow = tokio::spawn(async move {
        loop {
            // In this order: each kind comes in a queue of its own, and a
            // document speaks after it is there.
            tokio::select! {
                biased;
                Some(_) = cleared.next() => fields.contexts_cleared(None),
                Some(event) = destroyed.next() => {
                    fields.context_destroyed(&event.execution_context_unique_id);
                }
                Some(event) = created.next() => {
                    let context = serde_json::to_value(&event.context).unwrap_or_default();
                    fields.context_created(None, &context);
                }
                Some(event) = called.next() => {
                    if event.name == BINDING {
                        let context = *event.execution_context_id.inner();
                        fields.heard((None, context), &event.payload);
                    }
                }
                Some(event) = messages.next() => {
                    fields.message(event.session_id.inner(), &event.message);
                }
                Some(event) = detached.next() => {
                    fields.forget_target(event.session_id.inner());
                    fields.changed.notify_one();
                }
                Some(event) = attached.next() => {
                    let info = &event.target_info;
                    if info.r#type == "iframe" {
                        fields.follow_frames(Some(info.target_id.inner().clone()));
                    }
                }
                Some(event) = files.next() => {
                    let wanted = serde_json::to_value(&*event).unwrap_or_default();
                    fields.files_wanted(&wanted);
                }
                else => return,
            }
        }
    });

    let todo = session.fields.todo.lock();
    let todo = todo.unwrap_or_else(|p| p.into_inner()).take();
    let mut todo = todo.ok_or("the page's fields are followed already")?;
    let fields = session.fields.clone();
    let apply = tokio::spawn(async move {
        while let Some(work) = todo.recv().await {
            fields.waiting.fetch_sub(1, Ordering::Relaxed);
            let (Work::Edit { leave, .. } | Work::Step { leave, .. }) = &work;
            // An agent's, and a person came before it. Who waits hears of it.
            if leave.as_ref().is_some_and(|leave| !leave.is_good()) {
                continue;
            }
            match work {
                Work::Edit {
                    viewer,
                    field,
                    edits,
                    leave,
                    done,
                } => {
                    let by = whose(&leave);
                    fields.apply(&viewer, &field, edits, by).await;
                    done.done();
                }
                Work::Step {
                    field,
                    way,
                    leave,
                    done,
                } => {
                    let by = whose(&leave);
                    if let Err(error) = fields.walk(field.as_deref(), way, by).await {
                        tracing::debug!(%error, "the focus did not move");
                    }
                    done.done();
                }
            }
        }
    });

    let (weak, emitter) = (Arc::downgrade(session), emitter.clone());
    let fields = session.fields.clone();
    let say = tokio::spawn(async move {
        let mut said = 0;
        loop {
            fields.changed.notified().await;
            let Some(session) = weak.upgrade() else {
                return;
            };
            match fields.event(&session.tab, false) {
                Some(event) if event.rev > said => {
                    said = event.rev;
                    emitter
                        .emit(EventKind::FieldEvent, &session.id, &event)
                        .await;
                    tokio::time::sleep(EVERY).await;
                }
                Some(_) => {}
                None => fields.changed_after(GONE),
            }
            fields.look_for_lost();
        }
    });
    Ok(vec![follow, apply, say])
}

impl Fields {
    /// Look again in a while.
    fn changed_after(self: &Arc<Self>, wait: Duration) {
        let fields = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            fields.changed.notify_one();
        });
    }

    /// The frame that has the focus went to another site since, or is on its
    /// way there: its new document is of another process.
    fn look_for_lost(self: &Arc<Self>) {
        let (doc, element) = {
            let mut inner = self.lock();
            match &mut inner.lost {
                Some((doc, element, looks)) if *looks < MAX_LOOKS => {
                    *looks += 1;
                    (doc.clone(), *element)
                }
                _ => return,
            }
        };
        let fields = self.clone();
        tokio::spawn(async move {
            if fields.follow(&doc, element).await.is_err() {
                fields.changed_after(EVERY * 10);
            }
        });
    }

    /// Whether the page's own document has spoken.
    fn speaks(&self) -> bool {
        let inner = self.lock();
        let root = inner.doc_of(self.page.target_id().inner());
        root.is_some_and(|(_, doc)| doc.seq > 0)
    }

    /// Who watches: those with a lease, by name.
    pub fn viewers_are<'a>(&self, viewers: impl Iterator<Item = &'a String>) {
        self.lock().viewers = viewers.cloned().collect();
    }

    /// Those who get the video, each with its stream's id (empty while it
    /// opens).
    pub fn streams_are(&self, streams: HashMap<String, String>) {
        self.lock().streams = streams;
    }

    /// Whose stream it is.
    pub fn viewer_of(&self, stream_id: &str) -> Option<String> {
        let inner = self.lock();
        let mut streams = inner.streams.iter();
        let found = streams.find(|(_, stream)| *stream == stream_id);
        found.map(|(viewer, _)| viewer.clone())
    }

    /// A document speaks.
    fn heard(self: &Arc<Self>, key: DocKey, payload: &str) {
        if payload.starts_with("{\"asks\":") {
            match serde_json::from_str(payload) {
                Ok(said) => self.heard_asks(key, said),
                Err(_) => tracing::debug!("what a page asks came in a form that is not known"),
            }
            return;
        }
        match serde_json::from_str::<Said>(payload) {
            Ok(said) => {
                let has_field = matches!(said.state, Some(State::Field(_)));
                self.note_and_ask(key.clone(), said);
                let mut inner = self.lock();
                if !has_field || self.leads_to(&inner, &key) {
                    return;
                }
                // One at a time for each: a page can move its focus without end.
                if let Some(again) = inner.reaching.get_mut(&key) {
                    *again = true;
                    return;
                }
                inner.reaching.insert(key.clone(), false);
                let fields = self.clone();
                tokio::spawn(async move {
                    loop {
                        fields.reach(&key).await;
                        let mut inner = fields.lock();
                        if !inner.reaching.get_mut(&key).is_some_and(std::mem::take) {
                            inner.reaching.remove(&key);
                            return;
                        }
                    }
                });
            }
            // Not what: it can hold what somebody wrote.
            Err(_) => tracing::debug!("a page's field came in a form that is not known"),
        }
    }

    /// Something a frame of another site answers or says.
    fn message(self: &Arc<Self>, session: &str, message: &str) {
        let Ok(mut message) = serde_json::from_str::<Value>(message) else {
            return;
        };
        if let Some(id) = message["id"].as_u64() {
            if let Some(call) = self.calls().remove(&id) {
                let _ = call.send(message);
            }
            return;
        }
        let params = message["params"].take();
        let target = || Some(session.to_string());
        match message["method"].as_str() {
            Some("Runtime.executionContextCreated") => {
                self.context_created(target(), &params["context"]);
            }
            Some("Runtime.executionContextDestroyed") => {
                let unique = params["executionContextUniqueId"].as_str();
                self.context_destroyed(unique.unwrap_or_default());
            }
            Some("Runtime.executionContextsCleared") => self.contexts_cleared(Some(session)),
            Some("Page.fileChooserOpened") => self.files_wanted(&params),
            Some("Runtime.bindingCalled") if params["name"] == BINDING => {
                let context = params["executionContextId"].as_i64();
                if let (Some(context), Some(payload)) = (context, params["payload"].as_str()) {
                    self.heard((target(), context), payload);
                }
            }
            _ => {}
        }
    }
}
