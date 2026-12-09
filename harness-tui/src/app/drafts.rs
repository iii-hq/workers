//! The ordinary draft belongs to its session. Draft I/O of every pane runs
//! in one queue, so an older save cannot overtake a newer one or a read,
//! whichever pane issued them.
use super::pending::Pending;
use super::{
    App, AppEvent, Composer, ImageStore, PastedImage, Reply, SessionMeta, Suggest, SuggestKind,
    Tone, UnboundedSender, err, images, parse, session_init, text,
};
use crate::engine::Call;
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

#[derive(Default)]
struct Slot {
    text: String,
    revision: u64,
    dirty: Option<Instant>,
    loaded: bool,
    file_refs: Vec<(String, String)>,
    create: Option<Value>,
    retry: Option<super::field::DraftKey>,
    /// The save that failed, to be repeated: the slot's revision then and
    /// the queue's number for it. Another pane may save the conversation
    /// meanwhile, and a retry must not land over that newer save.
    failed_save: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    text: String,
    attachments: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct Stored {
    unchanged: bool,
    stamp: Stamp,
    meta: SessionMeta,
    text: String,
    images: Vec<(Option<u32>, PastedImage)>,
    files: Vec<(String, String)>,
}

#[derive(Debug)]
pub(crate) enum Response {
    Read {
        id: String,
        nav: u64,
        revision: u64,
        result: Result<Box<Stored>, String>,
    },
    Saved {
        id: String,
        revision: u64,
        /// The queue's number for this save of the conversation.
        save: u64,
        result: Result<(), String>,
    },
}

enum Work {
    Read {
        id: String,
        nav: u64,
        revision: u64,
    },
    Save {
        id: String,
        revision: u64,
        text: String,
        images: Vec<(u32, Arc<PastedImage>)>,
        files: Vec<String>,
        create: Option<Value>,
        /// The queue's number of the failed save this one repeats.
        repeats: Option<u64>,
    },
    /// A full read at shutdown, answered here rather than as an event.
    Load {
        id: String,
        done: oneshot::Sender<Result<Box<Stored>, String>>,
    },
    Flush(oneshot::Sender<Result<(), String>>),
}

/// One draft request, and the pane whose events take its answer.
struct Job {
    pane: u64,
    events: UnboundedSender<AppEvent>,
    work: Work,
}

/// What the writer keeps for one pane: its uploads by its own image
/// numbers, the drafts it last saw, and its failed saves.
#[derive(Default)]
struct PaneState {
    uploaded: HashMap<(String, u32), String>,
    failures: HashMap<String, String>,
    known: HashMap<String, Stamp>,
}

/// The one queue the draft reads and writes of every pane go through: two
/// panes can show the same conversation, and its reads and writes must keep
/// their order whichever pane issued them. It also holds the sends kept at
/// quit (`Pending`), which both panes read and change.
#[derive(Clone)]
pub(super) struct Writer {
    tx: mpsc::UnboundedSender<Job>,
    panes: Arc<AtomicU64>,
    pending: Arc<Mutex<Pending>>,
}

impl Writer {
    /// A queue on `io`; the sends kept at quit last only as long as it.
    pub(super) fn spawn(io: impl Call) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(run(io, rx));
        Self {
            tx,
            panes: Arc::default(),
            pending: Arc::default(),
        }
    }

    /// Keep the sends left at quit in `pending` instead.
    pub(super) fn with_pending(mut self, pending: Pending) -> Self {
        self.pending = Arc::new(Mutex::new(pending));
        self
    }

    /// The sends kept at quit. A pane that panicked holding them left them
    /// whole: each change is applied at once.
    pub(super) fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn run(io: impl Call, mut rx: mpsc::UnboundedReceiver<Job>) {
    let mut panes: HashMap<u64, PaneState> = HashMap::new();
    // Per conversation, the number of the last save taken, whichever pane
    // asked: a retry of an older one is dropped (see `superseded`).
    let mut saves: HashMap<String, u64> = HashMap::new();
    while let Some(Job { pane, events, work }) = rx.recv().await {
        let state = panes.entry(pane).or_default();
        let response = match work {
            Work::Read { id, nav, revision } => {
                let result = read(&io, &id, state.known.get(&id))
                    .await
                    .map(Box::new)
                    .map_err(err);
                if let Ok(saved) = &result {
                    state.known.insert(id.clone(), saved.stamp.clone());
                }
                Response::Read {
                    id,
                    nav,
                    revision,
                    result,
                }
            }
            Work::Save {
                id,
                revision,
                text,
                images,
                files,
                create,
                repeats,
            } => {
                let latest = saves.get(&id).copied();
                if superseded(latest, repeats) {
                    // A newer save of this conversation went through since
                    // the one this repeats: the older text must not land
                    // over it, and the failure it repeats is moot.
                    state.failures.remove(&id);
                    Response::Saved {
                        id,
                        revision,
                        save: latest.unwrap_or_default(),
                        result: Ok(()),
                    }
                } else {
                    let save = latest.unwrap_or_default().saturating_add(1);
                    saves.insert(id.clone(), save);
                    let result = async {
                        if let Some(create) = create {
                            io.call("session::ensure", create).await?;
                        }
                        write(&io, &id, &text, images, files, &mut state.uploaded).await
                    }
                    .await
                    .map_err(err);
                    if let Err(e) = &result {
                        state.failures.insert(id.clone(), e.clone());
                    } else if let Ok(stamp) = &result {
                        state.known.insert(id.clone(), stamp.clone());
                        state.failures.remove(&id);
                    }
                    Response::Saved {
                        id,
                        revision,
                        save,
                        result: result.map(|_| ()),
                    }
                }
            }
            Work::Load { id, done } => {
                let result = read(&io, &id, None).await.map(Box::new).map_err(err);
                if let Ok(saved) = &result {
                    state.known.insert(id, saved.stamp.clone());
                }
                let _ = done.send(result);
                continue;
            }
            Work::Flush(done) => {
                let _ = done.send(state.failures.values().next().cloned().map_or(Ok(()), Err));
                continue;
            }
        };
        let _ = events.send(AppEvent::Reply(Reply::Draft(response)));
    }
}

/// Whether repeating save `repeats` would land over a newer save of its
/// conversation: `latest` is the last save the queue took for it, from
/// either pane. A first try (`None`) is never superseded.
fn superseded(latest: Option<u64>, repeats: Option<u64>) -> bool {
    repeats.is_some_and(|repeats| latest.is_some_and(|latest| latest > repeats))
}

pub(super) struct Drafts {
    slots: HashMap<String, Slot>,
    writer: Writer,
    /// This pane in the writer's queue.
    pane: u64,
    events: UnboundedSender<AppEvent>,
    append: Option<(String, String)>,
}

impl Drafts {
    pub(super) fn new(writer: &Writer, events: UnboundedSender<AppEvent>) -> Self {
        Self {
            slots: HashMap::new(),
            pane: writer.panes.fetch_add(1, Ordering::Relaxed),
            writer: writer.clone(),
            events,
            append: None,
        }
    }

    /// Queue `work` behind every earlier request of any pane. False when
    /// the writer stopped.
    fn send(&self, work: Work) -> bool {
        let job = Job {
            pane: self.pane,
            events: self.events.clone(),
            work,
        };
        self.writer.tx.send(job).is_ok()
    }

    /// Read conversation `id` in full, behind every request already
    /// queued: a draft that must be loaded before it can be saved.
    async fn load(&self, id: &str) -> Result<Box<Stored>, String> {
        let (done, rx) = oneshot::channel();
        let stopped = || "Draft writer stopped".to_string();
        if !self.send(Work::Load {
            id: id.into(),
            done,
        }) {
            return Err(stopped());
        }
        rx.await.map_err(|_| stopped())?
    }

    /// Wait until every queued request ran; the first save that failed.
    async fn flush(&self) -> Result<()> {
        let (done, rx) = oneshot::channel();
        anyhow::ensure!(self.send(Work::Flush(done)), "Draft writer stopped");
        rx.await
            .context("Draft writer stopped")?
            .map_err(anyhow::Error::msg)
    }
}

async fn read(engine: &impl Call, id: &str, previous: Option<&Stamp>) -> Result<Stored> {
    let value = super::browse::get_meta(engine, id).await?;
    let mut text = value["draft"].as_str().unwrap_or("").to_owned();
    let mut images = Vec::new();
    let mut files = Vec::new();
    let attachments = value["draft_attachments"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let stamp = Stamp {
        text: text.clone(),
        attachments: attachments
            .iter()
            .filter_map(|a| a["attachment_id"].as_str().map(str::to_owned))
            .collect(),
    };
    let unchanged = previous == Some(&stamp);
    for attachment in attachments.iter().filter(|_| !unchanged) {
        let aid = attachment["attachment_id"]
            .as_str()
            .context("Missing draft attachment id")?;
        let mime = attachment["mime"].as_str().unwrap_or("");
        if mime.starts_with("image/") {
            let data = engine
                .call(
                    "session::get-attachment",
                    json!({"session_id":id,"attachment_id":aid}),
                )
                .await?;
            let name = attachment["name"].as_str().unwrap_or("");
            let number = name
                .strip_prefix("harness-tui-image-")
                .and_then(|s| s.split('.').next())
                .and_then(|s| s.parse().ok());
            images.push((
                number,
                images::import(mime, data["data"].as_str().context("Draft image missing")?),
            ));
        } else {
            let token = format!("@attachment(id=\"{aid}\")");
            if !text.contains(&token) {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&token);
            }
            files.push((aid.into(), token));
        }
    }
    Ok(Stored {
        unchanged,
        stamp,
        meta: parse(value)?,
        text,
        images,
        files,
    })
}

async fn write(
    engine: &impl Call,
    id: &str,
    text: &str,
    images: Vec<(u32, Arc<PastedImage>)>,
    mut files: Vec<String>,
    uploaded: &mut HashMap<(String, u32), String>,
) -> Result<Stamp> {
    for (n, image) in images {
        let key = (id.to_owned(), n);
        if let Some(aid) = uploaded.get(&key) {
            files.push(aid.clone());
            continue;
        }
        let ext = image.mime.strip_prefix("image/").unwrap_or("img");
        let value = engine.call("session::put-attachment",json!({"session_id":id,"name":format!("harness-tui-image-{n}.{ext}"),"mime":image.mime,"data":image.data})).await?;
        let aid = value
            .pointer("/attachment/attachment_id")
            .and_then(Value::as_str)
            .context("Missing uploaded draft image id")?
            .to_owned();
        files.push(aid.clone());
        uploaded.insert(key, aid);
    }
    engine
        .call(
            "session::set-draft",
            json!({"session_id":id,"draft":text,"attachment_ids":files}),
        )
        .await?;
    Ok(Stamp {
        text: if text.trim().is_empty() {
            String::new()
        } else {
            text.into()
        },
        attachments: files,
    })
}

fn restored_text(
    store: &mut ImageStore,
    text: &str,
    images: Vec<(Option<u32>, PastedImage)>,
) -> String {
    let mut named = HashMap::new();
    let mut unnamed = Vec::new();
    for (original, image) in images {
        // A draft read again brings the same pictures: no copy each time.
        let n = store.intern(image);
        if let Some(original) = original {
            named.insert(original, n);
        } else {
            unnamed.push(n);
        }
    }
    let mut unclaimed = unnamed.into_iter();
    let mut numbers = Vec::new();
    let mut seen = HashSet::new();
    for old in images::placeholder_numbers(text) {
        if seen.insert(old) {
            numbers.push(
                named
                    .remove(&old)
                    .or_else(|| unclaimed.next())
                    .unwrap_or_else(|| store.reserve()),
            );
        }
    }
    numbers.extend(unclaimed);
    let mut extra: Vec<_> = named.into_iter().collect();
    extra.sort_by_key(|(old, _)| *old);
    numbers.extend(extra.into_iter().map(|(_, n)| n));
    images::renumber(text, &numbers, || store.reserve())
}

/// A fresh `@` file suggestion for the token the cursor follows in
/// `composer`, its matches still to come; none when it follows no `@` token.
fn file_suggestion(composer: &Composer) -> Option<Suggest> {
    let (start, query) = composer.token('@')?;
    Some(Suggest {
        kind: SuggestKind::File,
        start,
        query,
        items: Vec::new(),
        sel: 0,
    })
}

/// What each conversation's draft becomes when quitting: what `draft` holds
/// for it, then each of its messages in `left` (conversation and text, in
/// the order sent), apart by a blank line. Conversations with nothing left
/// are not listed: their drafts stay as they are.
fn with_unsent(left: &[(String, String)], draft: impl Fn(&str) -> String) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (id, text) in left.iter().filter(|(_, text)| !text.trim().is_empty()) {
        let at = match out.iter().position(|(seen, _)| seen == id) {
            Some(at) => at,
            None => {
                out.push((id.clone(), draft(id)));
                out.len() - 1
            }
        };
        let saved = &mut out[at].1;
        if !saved.trim().is_empty() {
            saved.push_str("\n\n");
        } else {
            saved.clear();
        }
        saved.push_str(text);
    }
    out
}

/// The first message left at quit per conversation, with its key: the one
/// a kept send is for. A conversation's first send comes before the
/// messages held behind it.
fn first_sends(
    left: &[(String, String, Option<String>)],
) -> Vec<&(String, String, Option<String>)> {
    let mut seen = HashSet::new();
    left.iter()
        .filter(|(id, text, _)| !text.trim().is_empty() && seen.insert(id.as_str()))
        .collect()
}

impl App {
    pub(super) fn read_session(&self, id: &str) {
        self.drafts.send(Work::Read {
            id: id.into(),
            nav: self.navigation,
            revision: self.drafts.slots.get(id).map_or(0, |s| s.revision),
        });
    }

    pub(super) fn switch_draft(&mut self, next: Option<&str>) {
        self.observe_draft();
        if let Some(id) = self.current.clone() {
            self.drafts.slots.entry(id.clone()).or_default().retry = self.field.draft_key.take();
            self.queue_draft(&id);
        } else {
            self.park_new_draft();
        }
        self.composer = Composer::default();
        if let Some(id) = next {
            let slot = self.drafts.slots.entry(id.into()).or_default();
            self.composer.set(&slot.text);
            self.field.draft_key = slot.retry.take();
        }
        self.field.change_conversation();
        self.drafts.append = None;
    }

    pub(super) fn observe_draft(&mut self) {
        let Some(id) = self.current.as_ref() else {
            return;
        };
        if !self.field.on_draft() || self.sessions.is_deleted(id) {
            return;
        }
        let slot = self.drafts.slots.entry(id.clone()).or_default();
        if !self.composer.has_text(&slot.text) {
            slot.text = self.composer.text();
            slot.revision += 1;
            slot.dirty = Some(Instant::now() + Duration::from_millis(450));
        }
    }

    pub(super) fn save_due_draft(&mut self) {
        let ids: Vec<String> = self
            .drafts
            .slots
            .iter()
            .filter(|(_, s)| s.dirty.is_some_and(|t| t <= Instant::now()))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.queue_draft(&id);
        }
    }

    fn queue_draft(&mut self, id: &str) {
        let Some(slot) = self.drafts.slots.get_mut(id) else {
            return;
        };
        if !slot.loaded || slot.dirty.take().is_none() || self.sessions.is_deleted(id) {
            return;
        }
        let mut seen = HashSet::new();
        let images = images::placeholder_numbers(&slot.text)
            .into_iter()
            .filter(|n| seen.insert(*n))
            .filter_map(|n| Some((n, self.images.share(n)?)))
            .collect();
        let files = slot
            .file_refs
            .iter()
            .filter(|(_, token)| slot.text.contains(token))
            .map(|(id, _)| id.clone())
            .collect();
        // Repeating the save that failed carries its number, so it cannot
        // land over a newer save; a newer edit is a save of its own.
        let repeats = slot
            .failed_save
            .take()
            .filter(|(revision, _)| *revision == slot.revision)
            .map(|(_, save)| save);
        let work = Work::Save {
            id: id.into(),
            revision: slot.revision,
            text: slot.text.clone(),
            images,
            files,
            create: slot.create.clone(),
            repeats,
        };
        self.drafts.send(work);
    }

    pub(super) fn draft_created(&mut self, id: &str) {
        self.drafts.slots.entry(id.into()).or_default().loaded = true;
    }

    pub(super) fn draft_reply(&mut self, reply: Response) {
        match reply {
            Response::Saved {
                id,
                revision,
                save,
                result: Err(e),
            } => {
                if self.sessions.is_deleted(&id) {
                    return;
                }
                if let Some(slot) = self.drafts.slots.get_mut(&id)
                    && slot.revision == revision
                {
                    slot.dirty = Some(Instant::now() + Duration::from_secs(5));
                    slot.failed_save = Some((revision, save));
                }
                self.notify(format!("Could not save draft: {e}"), Tone::Warn);
            }
            Response::Saved { id, .. } => {
                if let Some(slot) = self.drafts.slots.get_mut(&id) {
                    slot.create = None;
                }
            }
            Response::Read {
                id,
                nav,
                revision,
                result,
            } => {
                if self.sessions.is_deleted(&id) {
                    return;
                }
                let active = self.current.as_deref() == Some(&id) && nav == self.navigation;
                let saved = match result {
                    Ok(saved) => saved,
                    Err(e) => {
                        if active {
                            self.notify(format!("Could not load conversation: {e}"), Tone::Warn);
                        }
                        return;
                    }
                };
                if active {
                    self.direct_meta = Some(saved.meta);
                }
                let slot = self.drafts.slots.entry(id.clone()).or_default();
                let first_load = !slot.loaded;
                let mut restored = false;
                if !saved.unchanged
                    && (!slot.loaded || (slot.revision == revision && slot.dirty.is_none()))
                {
                    let remote = restored_text(&mut self.images, &saved.text, saved.images);
                    // If the user started typing while the first read was in flight,
                    // keep both the parked draft and the new text.
                    if slot.loaded || slot.revision == 0 {
                        slot.text = remote;
                    } else if !remote.is_empty() && !slot.text.is_empty() {
                        slot.text = format!("{remote}\n\n{}", slot.text);
                    }
                    slot.file_refs = saved.files;
                    slot.loaded = true;
                    if self.current.as_deref() == Some(&id) {
                        // Only a draft on top is in the composer; under an
                        // edit or an answer it waits in the field's stack.
                        restored = self.field.on_draft();
                        self.field.set_base(&mut self.composer, &slot.text);
                    }
                }
                if first_load
                    && self.current.as_deref() == Some(&id)
                    && self.drafts.slots.get(&id).is_some_and(|s| s.loaded)
                {
                    self.recover_send(&id);
                }
                if active && let Some((_, summary)) = self.drafts.append.take() {
                    self.append_summary(summary);
                }
                if restored {
                    self.resuggest_files();
                } else if active
                    && let Some(s) = &self.suggest
                    && s.kind == SuggestKind::File
                {
                    self.search_files(s.query.clone());
                }
            }
        }
    }

    /// A saved draft replaced the composer's text under an open suggestion,
    /// whose start and query belonged to the text that left. A file
    /// suggestion follows the restored text; anything else closes.
    fn resuggest_files(&mut self) {
        // Handled here, so the end of the event does not close it again.
        self.field.take_owner_changed();
        let was_files = self
            .suggest
            .take()
            .is_some_and(|s| s.kind == SuggestKind::File);
        if was_files && let Some(suggest) = file_suggestion(&self.composer) {
            let query = suggest.query.clone();
            self.suggest = Some(suggest);
            self.search_files(query);
        }
    }

    pub(super) fn append_summary(&mut self, summary: String) {
        let Some(id) = self.current.clone() else {
            return;
        };
        let slot = self.drafts.slots.entry(id.clone()).or_default();
        if !slot.loaded {
            self.drafts.append = Some((id, summary));
            return;
        }
        let text = if slot.text.is_empty() {
            summary
        } else {
            format!("{}\n\n{summary}", slot.text)
        };
        self.field.set_base(&mut self.composer, &text);
        slot.text = text;
        slot.revision += 1;
        slot.dirty = Some(Instant::now());
        self.summary_light = crate::ui::Highlight::Pending;
        self.notify(
            if self.aside_parent.is_some() {
                "Selected change added to draft · edit your question and press Enter"
            } else {
                "Summary added to the parent draft · Enter sends it"
            },
            Tone::Info,
        );
    }

    // A conversation with no sent turn has no id yet. Give its draft a
    // discoverable session when the person leaves it or quits the terminal.
    fn park_new_draft(&mut self) {
        let text = self.field.base_text(&self.composer);
        if text.trim().is_empty() {
            return;
        }
        let id = format!("tui-{}", Uuid::new_v4());
        let create = self.draft_session(&id, &text);
        self.drafts.slots.insert(
            id.clone(),
            Slot {
                text,
                revision: 1,
                dirty: Some(Instant::now()),
                loaded: true,
                create: Some(create),
                ..Slot::default()
            },
        );
        self.queue_draft(&id);
    }

    /// What `session::ensure` needs to give the draft of `id`, a
    /// conversation with no sent turn, a discoverable session.
    fn draft_session(&self, id: &str, text: &str) -> Value {
        let mut create = session_init(&self.cwd);
        create["session_id"] = json!(id);
        create["title"] = json!(text::truncate(&text::one_line(text), 60));
        create["metadata"]["tui_draft_agent"] = json!(self.agent);
        if let Some(model) = self
            .model
            .clone()
            .or_else(|| self.default_model().map(|(p, m)| format!("{p}::{m}")))
        {
            create["metadata"]["tui_draft_model"] = json!(model);
        }
        create
    }

    /// Apply `change` to the sends kept at quit. A file that cannot be
    /// written is told; the change still holds for this run.
    pub(super) fn change_pending(
        &mut self,
        change: impl FnOnce(&mut Pending) -> Result<(), String>,
    ) {
        let changed = change(&mut self.drafts.writer.pending());
        if let Err(e) = changed {
            self.notify(e, Tone::Warn);
        }
    }

    /// Opening conversation `id`, whose first message was kept at quit with
    /// a permission choice not confirmed yet: the choice applies again
    /// before anything can be submitted, so a first send still writes it
    /// and waits for its confirmation, or is held. It goes again if the
    /// draft turns out not to hold that message (`recover_send`).
    pub(super) fn restore_pending_mode(&mut self, id: &str) {
        let mode = self
            .drafts
            .writer
            .pending()
            .get(id)
            .and_then(|entry| entry.mode.clone());
        if let Some(mode) = mode
            && self.mode_writes.chosen(id).is_none()
        {
            self.mode_writes.pick(id, &mode);
        }
    }

    /// The conversation shown loaded its draft. A send kept at quit for it
    /// is recovered while the draft still holds its text: its key, so the
    /// text sent again unchanged is the same message to the engine. A draft
    /// that no longer holds it makes the entry stale: it goes, and so does
    /// the choice restored on opening.
    fn recover_send(&mut self, id: &str) {
        let Some(entry) = self.drafts.writer.pending().get(id).cloned() else {
            return;
        };
        let draft = self.drafts.slots.get(id).map_or("", |s| s.text.as_str());
        if entry.matches(draft) {
            if let Some(message_id) = &entry.message_id {
                self.field.keep_key(id, &entry.text, message_id);
            }
            return;
        }
        if let Some(mode) = &entry.mode {
            self.mode_writes.unpick(id, mode);
        }
        self.change_pending(|pending| pending.remove(id));
    }

    /// Quitting: every message that did not go out (unconfirmed, failed
    /// while quitting, or still held) goes back to its conversation's
    /// draft, after what the draft holds. What the draft cannot hold (a key
    /// the engine may know, a first send's unconfirmed mode) is kept beside
    /// it; the error is a file that could not be written.
    fn keep_unsent(&mut self) -> Result<(), String> {
        let mut sends: Vec<(String, String, Option<String>)> = self
            .submissions
            .left()
            .map(|(id, text, key)| (id.to_owned(), text.to_owned(), key.map(str::to_owned)))
            .collect();
        for id in self.outbox.sessions() {
            for held in self.outbox.held(&id) {
                sends.push((id.clone(), held.text.clone(), held.message_id.clone()));
            }
        }
        let left: Vec<(String, String)> = sends
            .iter()
            .map(|(id, text, _)| (id.clone(), text.clone()))
            .collect();
        let drafts = with_unsent(&left, |id| {
            if self.current.as_deref() == Some(id) {
                self.field.base_text(&self.composer)
            } else {
                self.drafts
                    .slots
                    .get(id)
                    .map_or_else(String::new, |s| s.text.clone())
            }
        });
        for (id, text) in drafts {
            if self.sessions.is_deleted(&id) {
                continue;
            }
            // Its first message never went out: the session may not exist.
            let create = self
                .outbox
                .is_unsent(&id)
                .then(|| self.draft_session(&id, &text));
            let slot = self.drafts.slots.entry(id).or_default();
            if create.is_some() {
                slot.create = create;
                slot.loaded = true;
            }
            slot.text = text;
            slot.revision += 1;
            slot.dirty = Some(Instant::now());
        }
        let mut kept = Ok(());
        for (id, text, key) in first_sends(&sends) {
            if self.sessions.is_deleted(id) {
                continue;
            }
            // The mode belongs with the conversation's first send only.
            let mode = if self.outbox.is_unsent(id) {
                self.mode_writes.chosen(id)
            } else {
                None
            };
            let change = self
                .drafts
                .writer
                .pending()
                .keep(id, text, key.as_deref(), mode);
            kept = kept.and(change);
        }
        kept
    }

    pub async fn flush_drafts(&mut self) -> Result<()> {
        if self.current.is_none() {
            self.park_new_draft();
        }
        self.observe_draft();
        let kept = self.keep_unsent();
        let ids: Vec<_> = self.drafts.slots.keys().cloned().collect();
        // A draft that cannot be loaded is kept out of the queue, so it is
        // not saved over what its conversation holds; the others still are.
        let mut failed = kept.err().map(anyhow::Error::msg);
        for id in ids {
            if self.sessions.is_deleted(&id) {
                continue;
            }
            if self
                .drafts
                .slots
                .get(&id)
                .is_some_and(|s| !s.loaded && s.dirty.is_some())
            {
                match self.drafts.load(&id).await {
                    Ok(saved) => self.draft_reply(Response::Read {
                        id: id.clone(),
                        nav: self.navigation,
                        revision: self.drafts.slots.get(&id).map_or(0, |s| s.revision),
                        result: Ok(saved),
                    }),
                    Err(e) => {
                        failed.get_or_insert_with(|| {
                            anyhow::anyhow!("Could not finish saving draft: {e}")
                        });
                        continue;
                    }
                }
            }
            self.queue_draft(&id);
        }
        let flushed = self.drafts.flush().await;
        failed.map_or(flushed, Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers the draft calls from memory. A save whose text starts with
    /// "slow" takes a while, as a busy engine would; conversation "broken"
    /// cannot be read; while `down`, no draft can be saved.
    #[derive(Clone, Default)]
    struct Store {
        drafts: Arc<std::sync::Mutex<HashMap<String, String>>>,
        down: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Store {
        fn draft(&self, id: &str) -> Option<String> {
            self.drafts.lock().unwrap().get(id).cloned()
        }

        fn set_down(&self, down: bool) {
            self.down.store(down, Ordering::SeqCst);
        }
    }

    impl Call for Store {
        fn call(
            &self,
            function_id: &str,
            payload: Value,
        ) -> impl Future<Output = Result<Value>> + Send {
            let store = self.clone();
            let function_id = function_id.to_owned();
            async move {
                let id = payload["session_id"].as_str().unwrap().to_owned();
                match function_id.as_str() {
                    "session::get" => {
                        anyhow::ensure!(id != "broken", "session::get failed");
                        let draft = store.draft(&id).unwrap_or_default();
                        Ok(json!({"meta": {"session_id": id, "draft": draft}}))
                    }
                    "session::set-draft" => {
                        anyhow::ensure!(
                            !store.down.load(Ordering::SeqCst),
                            "session::set-draft failed"
                        );
                        let draft = payload["draft"].as_str().unwrap().to_owned();
                        if draft.starts_with("slow") {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        store.drafts.lock().unwrap().insert(id, draft);
                        Ok(json!({}))
                    }
                    other => anyhow::bail!("unexpected call {other}"),
                }
            }
        }
    }

    fn save(id: &str, text: &str) -> Work {
        Work::Save {
            id: id.into(),
            revision: 1,
            text: text.into(),
            images: Vec::new(),
            files: Vec::new(),
            create: None,
            repeats: None,
        }
    }

    /// Two panes on one draft queue, and the main pane's answers.
    fn panes(
        store: &Store,
    ) -> (
        Drafts,
        mpsc::UnboundedReceiver<AppEvent>,
        Drafts,
        mpsc::UnboundedReceiver<AppEvent>,
    ) {
        let writer = Writer::spawn(store.clone());
        let (main_tx, main_rx) = mpsc::unbounded_channel();
        let (side_tx, side_rx) = mpsc::unbounded_channel();
        (
            Drafts::new(&writer, main_tx),
            main_rx,
            Drafts::new(&writer, side_tx),
            side_rx,
        )
    }

    async fn answer(rx: &mut mpsc::UnboundedReceiver<AppEvent>) -> Response {
        match rx.recv().await {
            Some(AppEvent::Reply(Reply::Draft(response))) => response,
            _ => panic!("no draft answer"),
        }
    }

    /// A pane on the draft queue `writer`, and its events.
    fn pane_app(writer: &Writer) -> (App, mpsc::UnboundedReceiver<AppEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let config = super::super::Config {
            cwd: "/work".into(),
            session: None,
            model: None,
            agent: "default".into(),
            vim: true,
        };
        let engine = crate::engine::Engine::offline(tx.clone());
        (App::new(engine, tx, &config, writer), rx)
    }

    /// The next draft answer among `rx`'s events.
    async fn next_draft(rx: &mut mpsc::UnboundedReceiver<AppEvent>) -> Response {
        loop {
            match rx.recv().await {
                Some(AppEvent::Reply(Reply::Draft(response))) => return response,
                Some(_) => {}
                None => panic!("no draft answer"),
            }
        }
    }

    /// `app` saves `text` as the draft of conversation "c" (with `None`,
    /// what its slot holds, as a due retry does) and takes the answer.
    async fn save_in(
        app: &mut App,
        rx: &mut mpsc::UnboundedReceiver<AppEvent>,
        text: Option<&str>,
    ) {
        let slot = app.drafts.slots.entry("c".into()).or_default();
        if let Some(text) = text {
            slot.text = text.into();
            slot.revision += 1;
            slot.loaded = true;
        }
        slot.dirty = Some(Instant::now());
        app.queue_draft("c");
        let answer = next_draft(rx).await;
        app.draft_reply(answer);
    }

    #[tokio::test]
    async fn a_draft_that_cannot_load_does_not_stop_the_others_from_saving() {
        let store = Store::default();
        let (mut app, _rx) = pane_app(&Writer::spawn(store.clone()));
        for (id, loaded) in [("broken", false), ("fine", true)] {
            let slot = Slot {
                text: format!("typed in {id}"),
                revision: 1,
                dirty: Some(Instant::now()),
                loaded,
                ..Slot::default()
            };
            app.drafts.slots.insert(id.into(), slot);
        }
        let flushed = app.flush_drafts().await;
        assert_eq!(
            (
                flushed.is_err(),
                store.draft("fine").as_deref(),
                store.draft("broken")
            ),
            (true, Some("typed in fine"), None)
        );
    }

    #[test]
    fn messages_that_did_not_go_out_follow_their_conversations_draft() {
        let left: Vec<(String, String)> = [("a", "one"), ("b", "two"), ("a", "three"), ("c", " ")]
            .iter()
            .map(|(id, text)| (id.to_string(), text.to_string()))
            .collect();
        let drafts = with_unsent(&left, |id| {
            if id == "a" { "typing" } else { "\n" }.to_string()
        });
        assert_eq!(
            drafts,
            vec![
                ("a".to_string(), "typing\n\none\n\nthree".to_string()),
                ("b".to_string(), "two".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn a_delayed_side_save_lands_before_a_later_main_save() {
        let store = Store::default();
        let (main, mut main_rx, side, _side_rx) = panes(&store);
        side.send(save("c", "slow, from the side pane"));
        main.send(save("c", "from the main pane"));
        answer(&mut main_rx).await;
        assert_eq!(store.draft("c").as_deref(), Some("from the main pane"));
    }

    #[tokio::test]
    async fn a_side_retry_never_overwrites_a_newer_main_save() {
        let store = Store::default();
        let writer = Writer::spawn(store.clone());
        let (mut main, mut main_rx) = pane_app(&writer);
        let (mut side, mut side_rx) = pane_app(&writer);
        store.set_down(true);
        save_in(&mut side, &mut side_rx, Some("older, from the side pane")).await;
        store.set_down(false);
        save_in(&mut main, &mut main_rx, Some("newer, from the main pane")).await;
        save_in(&mut side, &mut side_rx, None).await;
        assert_eq!(
            store.draft("c").as_deref(),
            Some("newer, from the main pane")
        );
    }

    #[tokio::test]
    async fn a_lone_failed_save_is_retried() {
        let store = Store::default();
        let (mut side, mut side_rx) = pane_app(&Writer::spawn(store.clone()));
        store.set_down(true);
        save_in(&mut side, &mut side_rx, Some("typed in the side pane")).await;
        store.set_down(false);
        save_in(&mut side, &mut side_rx, None).await;
        assert_eq!(store.draft("c").as_deref(), Some("typed in the side pane"));
    }

    #[test]
    fn the_first_message_left_per_conversation_carries_its_send() {
        let left: Vec<(String, String, Option<String>)> = [
            ("a", " ", None),
            ("a", "first", Some("m1")),
            ("b", "other", None),
            ("a", "held behind it", None),
        ]
        .iter()
        .map(|(id, text, key)| (id.to_string(), text.to_string(), key.map(str::to_string)))
        .collect();
        let firsts: Vec<_> = first_sends(&left)
            .into_iter()
            .map(|(id, text, key)| (id.as_str(), text.as_str(), key.as_deref()))
            .collect();
        assert_eq!(
            firsts,
            vec![("a", "first", Some("m1")), ("b", "other", None)]
        );
    }

    #[tokio::test]
    async fn quitting_keeps_an_unanswered_sends_key_and_its_unconfirmed_mode() {
        let writer = Writer::spawn(Store::default());
        let (mut app, _rx) = pane_app(&writer);
        app.outbox.created("s");
        app.mode_writes.pick("s", "manual");
        app.submissions.submitted("s", "msg-1", "hello");
        app.submissions.on_wire("msg-1");
        app.begin_quit();
        // The mock cannot create the session: only what is kept matters.
        let _ = app.flush_drafts().await;
        let kept = writer.pending().get("s").cloned();
        assert_eq!(
            kept.map(|e| (e.text, e.message_id, e.mode)),
            Some((
                "hello".to_string(),
                Some("msg-1".to_string()),
                Some("manual".to_string())
            ))
        );
    }

    #[tokio::test]
    async fn a_kept_mode_holds_the_reopened_conversations_first_send() {
        let mut pending = Pending::default();
        pending.keep("s", "hello", None, Some("manual")).unwrap();
        let writer = Writer::spawn(Store::default()).with_pending(pending);
        let (mut app, _rx) = pane_app(&writer);
        app.current = Some("s".into());
        app.restore_pending_mode("s");
        app.send_text("hello".into(), None);
        assert_eq!(app.outbox.held("s").len(), 1);
    }

    #[tokio::test]
    async fn a_reopened_draft_restores_its_kept_key_or_drops_a_stale_entry() {
        let store = Store::default();
        for (id, draft) in [("c", "typing\n\nhello"), ("d", "edited elsewhere")] {
            store.drafts.lock().unwrap().insert(id.into(), draft.into());
        }
        let mut pending = Pending::default();
        pending.keep("c", "hello", Some("msg-1"), None).unwrap();
        pending
            .keep("d", "hello", Some("msg-2"), Some("manual"))
            .unwrap();
        let writer = Writer::spawn(store).with_pending(pending);
        let (mut app, mut rx) = pane_app(&writer);
        for id in ["d", "c"] {
            app.current = Some(id.into());
            app.restore_pending_mode(id);
            app.read_session(id);
            let answer = next_draft(&mut rx).await;
            app.draft_reply(answer);
        }
        let key = app.field.take_key("c", "hello");
        let stale = (
            writer.pending().get("d").is_none(),
            app.mode_writes.chosen("d").is_none(),
        );
        assert_eq!((key.as_deref(), stale), (Some("msg-1"), (true, true)));
    }

    #[tokio::test]
    async fn a_side_read_after_a_main_save_returns_the_saved_text() {
        let store = Store::default();
        let (main, _main_rx, side, mut side_rx) = panes(&store);
        main.send(save("c", "slow, saved in the main pane"));
        side.send(Work::Read {
            id: "c".into(),
            nav: 0,
            revision: 0,
        });
        let Response::Read {
            result: Ok(saved), ..
        } = answer(&mut side_rx).await
        else {
            panic!("the read failed")
        };
        assert_eq!(
            (saved.unchanged, saved.text.as_str()),
            (false, "slow, saved in the main pane")
        );
    }

    #[test]
    fn a_restored_image_cannot_point_to_another_conversations_image() {
        let mut store = ImageStore::default();
        store.add(images::import("image/png", "b2xk"));
        let restored = restored_text(
            &mut store,
            "literal [Image #1], screenshot [Image #7], again [Image #7]",
            vec![(Some(7), images::import("image/png", "bmV3"))],
        );
        let ids = images::placeholder_numbers(&restored);
        assert!(store.get(ids[0]).is_none());
        assert_eq!(store.get(ids[1]).unwrap().data, "bmV3");
        assert_eq!(ids[1], ids[2]);
    }

    #[test]
    fn a_restored_draft_moves_the_file_suggestion_to_its_own_token() {
        let mut field = super::super::Field::default();
        let mut composer = Composer::default();
        composer.insert_str("@ol");
        field.set_base(&mut composer, "look at @src/ma");
        let reopened = file_suggestion(&composer).map(|s| (s.start, s.query));
        field.set_base(&mut composer, "look at @src/main.rs please");
        let closed = file_suggestion(&composer).is_none();
        assert_eq!((reopened, closed), (Some((8, "src/ma".to_string())), true));
    }

    #[test]
    fn restoring_a_draft_under_an_answer_keeps_the_question_editor_intact() {
        let mut editor = Composer::default();
        let mut field = super::super::Field::default();
        field.begin_answer(&mut editor, "in progress");
        field.set_base(&mut editor, "saved draft");
        assert_eq!(editor.text(), "in progress");
        field.end_answer(&mut editor);
        assert_eq!(editor.text(), "saved draft");
    }
}
