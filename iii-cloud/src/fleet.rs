//! This machine's link to iii cloud: the worker's side of the federation. The
//! control plane (`control-plane::*`) decides what is shared and judges every
//! command; this module only carries. While sharing is on it enrolls the machine
//! once, sends the view when it changes and now and then, keeps the commands
//! stream open and hands each command to `control-plane::remote::execute`, passes
//! the budgets iii cloud sends back, and sends or deletes the synced history.
//! The names of the work go beside the view, sealed by the control plane for the
//! person's browsers. Nothing here reads a seal or logs a view: only ids.
//!
//! The credential is the worker's own iii cloud sign-in (the device flow); there is
//! no other secret. One task (`start`) reconciles after every
//! `control-plane::on-federation-changed`, on a timer, and after a failure; the
//! commands stream is a second task that `reconcile` opens and closes.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinHandle;

use crate::cloud::{Req, cloud_error};
use crate::ctx::Ctx;
use crate::error::{Res, cut};
use crate::sse::SseEvent;
use crate::types::{EventKind, MachineState, MachineStatus};

pub const GET_FN: &str = "control-plane::federation::get";
pub const VIEW_FN: &str = "control-plane::federation::view";
pub const HISTORY_FN: &str = "control-plane::federation::history";
pub const BUDGETS_FN: &str = "control-plane::federation::budgets";
pub const EXECUTE_FN: &str = "control-plane::remote::execute";
pub const CHANGED_FN: &str = "control-plane::on-federation-changed";
pub const OTHERS_FN: &str = "control-plane::federation::others";
pub const CHAT_KEYS_FN: &str = "control-plane::federation::chat_keys";
/// What a command may take: an order to fix something makes a worktree first.
const EXECUTE_MS: u64 = 150_000;
/// The control plane's private event with frames sealed for the browsers.
pub const CHAT_FRAMES_FN: &str = "control-plane::on-chat-frames";
/// The internal handler that observes `CHAT_FRAMES_FN`.
pub const ON_CHAT_FRAMES_FN: &str = "iii-cloud::on-chat-frames";
/// The internal handler that observes `CHANGED_FN`.
pub const ON_FEDERATION_FN: &str = "iii-cloud::on-federation";

/// A view is sent at least this often (seconds) while sharing, even when its revision did not
/// change: iii cloud counts the machine online only from what this worker sends, within a few
/// of these intervals, so a machine that slept goes offline. Fixed, not a setting.
pub const KEEPALIVE_S: u64 = 30;
/// The most history entries one `fleet.history_put` takes.
const HISTORY_BATCH: u64 = 500;
/// Batches of history one pass sends before it lets go (the next pass goes on).
const HISTORY_BATCHES_PER_PASS: usize = 20;
/// Commands answered in this process, kept so a command iii cloud sends again is not run twice.
const ANSWERED_KEPT: usize = 256;
/// The most frames one `fleet.chat_frames_put` takes.
const FRAME_BATCH: usize = 50;
/// Seconds a sealed frame may wait for iii cloud: older ones are dropped, never sent late.
const FRAME_TTL: u64 = 120;
/// Frames held at once while iii cloud can't be reached; the oldest go first.
const FRAMES_KEPT: usize = 1000;

/// What the worker keeps on disk about the link: only what a restart needs to finish what it began.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetRecord {
    /// The cloud these ids belong to.
    pub cloud_url: String,
    /// The machine's id in iii cloud. Set from enrollment until its removal there is done: with
    /// sharing off, a set id is a removal that waits.
    pub machine_id: Option<String>,
    /// The person removed the machine in iii cloud: no new enrollment until sharing is turned on
    /// again.
    pub removed: bool,
    /// The control plane's `sharing_since` when the removal was recorded: a later one means the
    /// person turned sharing off and on again, even too quickly for a pass to see it off.
    pub removed_since: Option<i64>,
    /// History reached iii cloud since the last deletion: turning the sync off must delete it.
    pub history_dirty: bool,
}

#[derive(Default)]
struct Inner {
    state: MachineState,
    error: Option<String>,
    last_push_at: Option<String>,
    sharing: bool,
    /// When sharing was last turned on, as the control plane says.
    sharing_since: Option<i64>,
    history_sync: bool,
    /// Enrolled in this process with the current session.
    linked: bool,
    sent_revision: Option<i64>,
    sent_at: Option<Instant>,
    /// The sets of names iii cloud answered it has: `[{key_id, rev}]`.
    names_have: Vec<Value>,
    /// iii cloud did not take the names it was sent: an older one. It is not asked again until
    /// it opens the stream anew, which it does after it is updated.
    names_unknown: bool,
    /// The highest history `seq` iii cloud has (it keeps the cursor).
    history_seq: Option<u64>,
    stream: Option<JoinHandle<()>>,
    /// The commands stream's last event id, with the machine it belongs to.
    last_event: Option<(String, String)>,
    answered: VecDeque<(String, Value)>,
    /// Commands that run now: one sent again meanwhile is answered when it ends.
    running: HashSet<String>,
    failures: u32,
    /// The newest browser key list from the stream that the control plane has not taken yet.
    chat_keys: Option<Value>,
    /// The newest count of the person's other machines the control plane has not taken yet.
    others: Option<Value>,
    /// The control plane may still show counts from this link: zeros must reach it once.
    others_shown: bool,
    /// Sealed frames waiting for iii cloud, with when they came. Held in memory only.
    frames: VecDeque<(Instant, Value)>,
    /// A task is sending `frames`.
    sending_frames: bool,
}

/// The runtime half of the link, held by the context.
pub struct Fleet {
    keepalive: Mutex<Duration>,
    wake: Notify,
    /// Held while an order for work starts.
    offers: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fleet {
    pub fn new(keepalive: Duration) -> Self {
        Self {
            keepalive: Mutex::new(keepalive),
            wake: Notify::new(),
            offers: tokio::sync::Mutex::default(),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Run the next pass now.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// How often a view goes out when nothing changed (tests shrink it).
    pub fn set_keepalive(&self, every: Duration) {
        *lock(&self.keepalive) = every;
    }

    fn keepalive(&self) -> Duration {
        *lock(&self.keepalive)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    fn set(&self, state: MachineState, error: Option<String>) {
        let mut inner = self.inner();
        if state == MachineState::Linked {
            inner.failures = 0;
        }
        inner.state = state;
        inner.error = error;
    }

    /// The link is gone (sharing off, signed out, removed): the control plane must stop showing
    /// the other machines' counts.
    fn reset_others(&self) {
        let mut inner = self.inner();
        if inner.others_shown {
            inner.others =
                Some(json!({ "machines": 0, "needing_you": 0, "offline": 0, "waiting": 0 }));
        } else {
            inner.others = None;
        }
    }

    fn stop_stream(&self) {
        if let Some(task) = self.inner().stream.take() {
            task.abort();
        }
    }

    /// How long the loop rests before the next pass when nobody wakes it.
    fn rest(&self, ctx: &Ctx) -> Duration {
        let mut inner = self.inner();
        match inner.state {
            MachineState::Offline
            | MachineState::Error
            | MachineState::SignedOut
            | MachineState::Linking => {
                inner.failures = (inner.failures + 1).min(5);
                ctx.secs(5 << (inner.failures - 1)).min(ctx.secs(60))
            }
            _ => self.keepalive(),
        }
    }
}

/// Why a call to iii cloud did not give its answer.
#[derive(Debug)]
enum Fail {
    /// The worker is not signed in, or iii cloud turned its session down.
    SignedOut,
    /// iii cloud can't be reached.
    Offline,
    /// iii cloud has no such machine (the person removed it).
    Removed,
    /// The machine is linked to another session of this person.
    NotLinked,
    /// Something else, in words for the person.
    Other(String),
}

impl Fail {
    fn other(e: impl std::fmt::Display) -> Self {
        Fail::Other(cut(&e.to_string(), 300))
    }
}

/// One call to iii cloud's machine routes, as the worker's own credential.
async fn http(
    ctx: &Ctx,
    verb: Method,
    path: String,
    body: Option<Value>,
    key: Option<String>,
) -> Result<Value, Fail> {
    let req = Req {
        verb: Some(verb),
        path,
        body,
        idempotency_key: key,
        ..Req::default()
    };
    let (status, body) = match ctx.raw(&req).await {
        Ok(answer) => answer,
        Err(e) => {
            return Err(match e.code.as_str() {
                "NOT_CONNECTED" | "KEY_REJECTED" | "NEEDS_BROWSER_SIGN_IN" => Fail::SignedOut,
                "CLOUD_UNREACHABLE" => Fail::Offline,
                _ => Fail::other(e.message),
            });
        }
    };
    match status {
        200..=299 => Ok(body),
        404 => Err(Fail::Removed),
        403 if body.get("code").and_then(Value::as_str) == Some("MACHINE_NOT_LINKED") => {
            Err(Fail::NotLinked)
        }
        502..=504 => Err(Fail::Offline),
        _ => {
            let e = cloud_error(status, &body);
            Err(Fail::Other(match e.fix {
                Some(fix) => format!("{} {fix}", e.message),
                None => e.message,
            }))
        }
    }
}

/// At most `max` characters, as iii cloud's fields take.
fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

// ------------------------------------------------------------------ the pass

/// One pass: read what the control plane says about sharing, and make iii cloud agree.
pub async fn reconcile(ctx: &Arc<Ctx>) {
    pass(ctx).await;
    give_others(ctx).await;
}

async fn pass(ctx: &Arc<Ctx>) {
    let get = match ctx.plat.call(GET_FN, json!({})).await {
        Ok(get) => get,
        Err(e) => {
            // The control plane is not there (or restarting): it is not "sharing off". Nothing
            // is removed and the link stays as it is until it answers.
            tracing::debug!(code = %e.code, "control plane did not answer federation::get");
            if ctx.credential().await.is_err() {
                return settle(ctx, Fail::SignedOut);
            }
            if ctx.store.read(|s| s.fleet.machine_id.is_none()) {
                ctx.fleet.set(MachineState::Off, None);
            }
            return;
        }
    };
    let sharing = get.get("sharing").and_then(Value::as_bool) == Some(true);
    let history_sync = get.get("history_sync").and_then(Value::as_bool) == Some(true);
    {
        let mut inner = ctx.fleet.inner();
        inner.sharing = sharing;
        inner.sharing_since = get.get("sharing_since").and_then(Value::as_i64);
        inner.history_sync = history_sync;
    }
    let cloud_url = ctx.config().await.cloud_url.clone();
    // Ids of another cloud mean nothing here.
    ctx.store.update(|s| {
        if s.fleet.cloud_url != cloud_url {
            s.fleet = FleetRecord {
                cloud_url: cloud_url.clone(),
                ..FleetRecord::default()
            };
        }
    });
    for attempt in 0..2 {
        let outcome = if sharing {
            share(ctx, &get, history_sync).await
        } else {
            unshare(ctx, &get).await
        };
        match outcome {
            Ok(()) => return,
            // Another session of this person holds the machine: enrolling again takes it over.
            Err(Fail::NotLinked) if attempt == 0 => ctx.fleet.inner().linked = false,
            Err(Fail::NotLinked) => {
                ctx.fleet.set(
                    MachineState::Error,
                    Some("This machine is linked to another iii cloud session. Turn sharing off and on again in Activity › Sharing.".into()),
                );
                return;
            }
            Err(fail) => return settle(ctx, fail),
        }
    }
}

/// Tells the pages that the link changed state, so the Sharing view follows
/// without a reload.
fn tell(ctx: &Ctx, summary: &str) {
    ctx.emit(
        EventKind::Machine,
        "current",
        true,
        summary.to_owned(),
        &status(ctx),
    );
}

/// What a failure means for the state of the link.
fn settle(ctx: &Ctx, fail: Fail) {
    match fail {
        Fail::SignedOut => {
            ctx.fleet.stop_stream();
            ctx.fleet.reset_others();
            let was = {
                let mut inner = ctx.fleet.inner();
                inner.linked = false;
                inner.state
            };
            ctx.fleet.set(
                MachineState::SignedOut,
                Some("Sign in to iii cloud again (iii-cloud::connect) to keep sharing.".into()),
            );
            if was != MachineState::SignedOut {
                tell(ctx, "this machine is signed out of iii cloud");
            }
        }
        Fail::Offline => ctx.fleet.set(MachineState::Offline, None),
        Fail::Removed => removed(ctx),
        Fail::NotLinked => {}
        Fail::Other(message) => ctx.fleet.set(MachineState::Error, Some(message)),
    }
}

/// iii cloud has no such machine any more: stop, and do not enroll again until sharing is turned off.
fn removed(ctx: &Ctx) {
    ctx.fleet.stop_stream();
    ctx.fleet.reset_others();
    {
        let mut inner = ctx.fleet.inner();
        inner.linked = false;
        inner.sent_revision = None;
        inner.last_event = None;
        inner.chat_keys = None;
        inner.frames.clear();
    }
    let (sharing, since) = {
        let inner = ctx.fleet.inner();
        (inner.sharing, inner.sharing_since)
    };
    ctx.store.update(|s| {
        s.fleet.machine_id = None;
        s.fleet.history_dirty = false;
        s.fleet.removed = sharing;
        s.fleet.removed_since = since;
        crate::leave::withdraw(&mut s.handoffs, None);
    });
    if sharing {
        ctx.fleet.set(
            MachineState::Removed,
            Some("This machine was removed in iii cloud. Turn sharing off and on again in Activity › Sharing to share it again.".into()),
        );
    } else {
        ctx.fleet.set(MachineState::Off, None);
    }
    tell(ctx, "this machine was removed in iii cloud");
}

/// Sharing is off: what iii cloud has of this machine goes, when it is reachable.
async fn unshare(ctx: &Arc<Ctx>, get: &Value) -> Result<(), Fail> {
    ctx.fleet.stop_stream();
    ctx.fleet.reset_others();
    {
        let mut inner = ctx.fleet.inner();
        inner.linked = false;
        inner.sent_revision = None;
        inner.last_event = None;
        inner.chat_keys = None;
        inner.frames.clear();
    }
    ctx.store.update(|s| {
        s.fleet.removed = false;
        s.fleet.removed_since = None;
    });
    // A person who is not signed in is `signed_out` whatever sharing says: the screen asks them to sign in.
    if ctx.credential().await.is_err() {
        return Err(Fail::SignedOut);
    }
    let Some(id) = ctx.store.read(|s| s.fleet.machine_id.clone()) else {
        ctx.fleet.set(MachineState::Off, None);
        return Ok(());
    };
    let mut result = http(ctx, Method::DELETE, machine_path(&id), None, None).await;
    if matches!(result, Err(Fail::NotLinked)) {
        // The session that enrolled it is gone: this one takes it over, then removes it.
        let view = ctx
            .plat
            .call(VIEW_FN, json!({}))
            .await
            .unwrap_or(Value::Null);
        let taken = enroll(ctx, get, &view).await?;
        result = http(ctx, Method::DELETE, machine_path(&taken), None, None).await;
    }
    match result {
        Ok(_) | Err(Fail::Removed) => {
            ctx.store.update(|s| {
                s.fleet.machine_id = None;
                s.fleet.history_dirty = false;
            });
            ctx.fleet.set(MachineState::Off, None);
            Ok(())
        }
        Err(fail) => Err(fail),
    }
}

/// Sharing is on: enroll, send the view, the history, and keep the commands stream open.
async fn share(ctx: &Arc<Ctx>, get: &Value, history_sync: bool) -> Result<(), Fail> {
    if ctx.credential().await.is_err() {
        return Err(Fail::SignedOut);
    }
    // Sharing turned on after the removal (off and on again, however quickly): share again.
    let since = get.get("sharing_since").and_then(Value::as_i64);
    ctx.store.update(|s| {
        if s.fleet.removed && since > s.fleet.removed_since {
            s.fleet.removed = false;
            s.fleet.removed_since = None;
        }
    });
    if ctx.store.read(|s| s.fleet.removed) {
        ctx.fleet.stop_stream();
        ctx.fleet.set(
            MachineState::Removed,
            Some("This machine was removed in iii cloud. Turn sharing off and on again in Activity › Sharing to share it again.".into()),
        );
        return Ok(());
    }
    let ask = {
        let inner = ctx.fleet.inner();
        match inner.names_unknown {
            true => json!({}),
            false => json!({ "names_have": inner.names_have }),
        }
    };
    let mut view = match ctx.plat.call(VIEW_FN, ask).await {
        Ok(view) => view,
        Err(e) => {
            return Err(Fail::Other(format!(
                "The control plane did not give the view ({}).",
                e.code
            )));
        }
    };
    let names = view
        .as_object_mut()
        .and_then(|v| v.remove("names"))
        .filter(|names| names.as_array().is_some_and(|n| !n.is_empty()));
    // The control plane does not run `iii --version`; this worker does.
    if view["machine"]["iii_version"].is_null()
        && let Some(machine) = view.get_mut("machine").and_then(Value::as_object_mut)
        && let Some(version) = crate::linked::iii_version(ctx).await
    {
        machine.insert("iii_version".into(), json!(version));
    }
    let linked = ctx.fleet.inner().linked;
    let id = match ctx.store.read(|s| s.fleet.machine_id.clone()) {
        Some(id) if linked => id,
        _ => {
            ctx.fleet.set(MachineState::Linking, None);
            enroll(ctx, get, &view).await?
        }
    };

    // The view: when its revision changed, when there are names iii cloud lacks, and every
    // keepalive.
    let revision = view.get("revision").and_then(Value::as_i64).unwrap_or(0);
    let due = {
        let inner = ctx.fleet.inner();
        names.is_some()
            || inner.sent_revision != Some(revision)
            || inner
                .sent_at
                .is_none_or(|at| at.elapsed() >= ctx.fleet.keepalive())
    };
    if due {
        let mut body = json!({ "revision": revision, "view": view });
        let named = names.is_some();
        if let Some(names) = names {
            body["names"] = names;
        }
        let answer = http(
            ctx,
            Method::PUT,
            format!("{}/view", machine_path(&id)),
            Some(body),
            None,
        )
        .await?;
        {
            let mut inner = ctx.fleet.inner();
            match answer.get("names").and_then(Value::as_array) {
                Some(kept) => inner.names_have = kept.clone(),
                None if named => inner.names_unknown = true,
                None => {}
            }
            inner.sent_revision = Some(revision);
            inner.sent_at = Some(Instant::now());
            inner.last_push_at = Some(crate::ctx::now());
        }
        if let Some(allowance) = answer.get("budgets").filter(|b| !b.is_null()) {
            give_budgets(ctx, allowance).await;
        }
    }

    if history_sync {
        send_history(ctx, &id).await?;
    } else if ctx.store.read(|s| s.fleet.history_dirty) {
        match http(
            ctx,
            Method::DELETE,
            format!("{}/history", machine_path(&id)),
            None,
            None,
        )
        .await
        {
            Ok(_) => ctx.store.update(|s| s.fleet.history_dirty = false),
            Err(fail) => return Err(fail),
        }
    }

    ensure_stream(ctx, &id);
    give_chat_keys(ctx).await;
    ctx.fleet.set(MachineState::Linked, None);
    Ok(())
}

fn machine_path(id: &str) -> String {
    format!("/me/machines/{id}")
}

/// `POST /me/machines`: idempotent by the control plane's machine id, so a restart or a new
/// session enrolls again and gets the same machine.
async fn enroll(ctx: &Arc<Ctx>, get: &Value, view: &Value) -> Result<String, Fail> {
    let machine = view.get("machine").cloned().unwrap_or(Value::Null);
    let pick = |key: &str| str_of(&machine, key).map(str::to_owned);
    let local_id = str_of(get, "machine_id")
        .map(str::to_owned)
        .or_else(|| pick("local_id"))
        .ok_or_else(|| Fail::Other("The control plane has no machine id yet.".into()))?;
    let public_key = str_of(get, "public_key")
        .map(str::to_owned)
        .or_else(|| pick("public_key"))
        .ok_or_else(|| Fail::Other("The control plane has no machine key yet.".into()))?;
    let name = str_of(get, "machine_name")
        .map(str::to_owned)
        .or_else(|| pick("name"))
        .unwrap_or_else(|| "This machine".into());
    let mut body = Map::new();
    body.insert("local_id".into(), json!(clip(&local_id, 64)));
    body.insert("name".into(), json!(clip(&name, 64)));
    body.insert(
        "os".into(),
        json!(pick("os").unwrap_or_else(|| std::env::consts::OS.to_string())),
    );
    body.insert(
        "arch".into(),
        json!(pick("arch").unwrap_or_else(|| std::env::consts::ARCH.to_string())),
    );
    for key in ["iii_version", "control_plane_version"] {
        if let Some(v) = pick(key) {
            body.insert(key.into(), json!(v));
        }
    }
    body.insert("public_key".into(), json!(public_key));
    let answer = match http(
        ctx,
        Method::POST,
        "/me/machines".into(),
        Some(Value::Object(body)),
        None,
    )
    .await
    {
        // Enrolling is what makes the machine exist: a 404 here is not a removal.
        Err(Fail::Removed) => {
            return Err(Fail::Other(
                "iii cloud has no machines route. Update iii cloud or this worker.".into(),
            ));
        }
        other => other?,
    };
    let id = str_of(&answer, "id")
        .map(str::to_owned)
        .ok_or_else(|| Fail::Other("iii cloud answered the enrollment without an id.".into()))?;
    {
        let mut inner = ctx.fleet.inner();
        inner.linked = true;
        inner.sent_revision = None;
        inner.names_have.clear();
        inner.names_unknown = false;
        inner.history_seq = Some(
            answer
                .get("history_seq")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
        if inner.last_event.as_ref().is_some_and(|(m, _)| *m != id) {
            inner.last_event = None;
        }
    }
    ctx.store.update(|s| {
        s.fleet.machine_id = Some(id.clone());
        s.fleet.removed = false;
    });
    Ok(id)
}

async fn give_budgets(ctx: &Ctx, allowance: &Value) {
    if let Err(e) = ctx
        .plat
        .call(BUDGETS_FN, json!({ "allowance": allowance }))
        .await
    {
        tracing::debug!(code = %e.code, "control plane did not take the budgets");
    }
}

/// Read the control plane's history from the cursor iii cloud keeps, and send it in batches.
async fn send_history(ctx: &Arc<Ctx>, id: &str) -> Result<(), Fail> {
    for _ in 0..HISTORY_BATCHES_PER_PASS {
        let after = ctx.fleet.inner().history_seq.unwrap_or(0);
        let page = match ctx
            .plat
            .call(
                HISTORY_FN,
                json!({ "after_seq": after, "limit": HISTORY_BATCH }),
            )
            .await
        {
            Ok(page) => page,
            Err(e) => {
                tracing::debug!(code = %e.code, "control plane did not give the history");
                return Ok(());
            }
        };
        let entries = page
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if entries.is_empty() {
            return Ok(());
        }
        let seq = |e: &Value| e.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let key = format!(
            "history-{id}-{}-{}",
            seq(&entries[0]),
            seq(entries.last().unwrap_or(&entries[0]))
        );
        let count = entries.len() as u64;
        let answer = http(
            ctx,
            Method::POST,
            format!("{}/history", machine_path(id)),
            Some(json!({ "entries": entries })),
            Some(key),
        )
        .await?;
        let received = answer
            .get("history_seq")
            .and_then(Value::as_u64)
            .unwrap_or(after);
        ctx.store.update(|s| s.fleet.history_dirty = true);
        ctx.fleet.inner().history_seq = Some(received.max(after));
        if received <= after || count < HISTORY_BATCH {
            return Ok(());
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ commands

fn ensure_stream(ctx: &Arc<Ctx>, id: &str) {
    let mut inner = ctx.fleet.inner();
    if inner.stream.as_ref().is_some_and(|t| !t.is_finished()) {
        return;
    }
    inner.stream = Some(tokio::spawn(run_stream(ctx.clone(), id.to_owned())));
}

/// The commands stream until it ends, then the reason in the state, and a pass to decide what next.
async fn run_stream(ctx: Arc<Ctx>, id: String) {
    let (tx, mut rx) = mpsc::unbounded_channel::<SseEvent>();
    let since = ctx
        .fleet
        .inner()
        .last_event
        .clone()
        .filter(|(m, _)| *m == id)
        .map(|(_, e)| e);
    let path = format!("{}/commands/stream", machine_path(&id));
    let reader = {
        let ctx = ctx.clone();
        let id = id.clone();
        async move {
            ctx.follow_sse_from(&path, &[], since, |event| {
                if let Some(last) = &event.id {
                    ctx.fleet.inner().last_event = Some((id.clone(), last.clone()));
                }
                tx.send(event).is_ok()
            })
            .await
        }
    };
    let consumer = async {
        while let Some(event) = rx.recv().await {
            on_event(&ctx, &id, event).await;
        }
    };
    let (ended, ()) = tokio::join!(reader, consumer);
    let fail = match ended {
        "not_connected" => Fail::SignedOut,
        "not_found" => Fail::Removed,
        "unreachable" => Fail::Offline,
        "error" => Fail::Other("iii cloud refused the commands stream.".into()),
        "not_allowed" => {
            // 401 and 403 look alike on a stream: ask a route that tells them apart.
            match http(&ctx, Method::GET, machine_path(&id), None, None).await {
                Ok(_) => Fail::Other("iii cloud closed the commands stream.".into()),
                Err(fail) => fail,
            }
        }
        _ => {
            ctx.fleet.wake();
            return;
        }
    };
    if matches!(fail, Fail::NotLinked) {
        ctx.fleet.inner().linked = false;
    } else {
        settle(&ctx, fail);
    }
    ctx.fleet.wake();
}

async fn on_event(ctx: &Arc<Ctx>, machine_id: &str, event: SseEvent) {
    match event.kind() {
        // Work that starts may take as long as a clone of the repository: the chat does not wait.
        "command" if str_of(&event.data, "kind") == Some("work.offer") => {
            let (ctx, machine_id) = (ctx.clone(), machine_id.to_owned());
            tokio::spawn(async move {
                // One at a time, as each is judged by what already runs here.
                let _one = ctx.fleet.offers.lock().await;
                command(&ctx, &machine_id, event.data).await;
            });
        }
        "command" => command(ctx, machine_id, event.data).await,
        "budgets" => {
            if let Some(allowance) = event.data.get("allowance") {
                give_budgets(ctx, allowance).await;
            }
        }
        "others" => {
            let count = |k: &str| event.data.get(k).and_then(Value::as_u64);
            // An older iii cloud counts neither the ones that are off nor what waits.
            let (offline, waiting) = (count("offline").unwrap_or(0), count("waiting").unwrap_or(0));
            if let (Some(machines), Some(needing_you)) = (count("machines"), count("needing_you")) {
                {
                    let mut inner = ctx.fleet.inner();
                    inner.others = Some(json!({
                        "machines": machines, "needing_you": needing_you,
                        "offline": offline, "waiting": waiting,
                    }));
                    inner.others_shown = true;
                }
                give_others(ctx).await;
            }
        }
        "chat_keys" => {
            let keys = event.data.get("keys").filter(|k| k.is_array()).cloned();
            if let Some(keys) = keys {
                // The newest list always wins: a list the control plane has not taken is replaced.
                {
                    let mut inner = ctx.fleet.inner();
                    inner.chat_keys = Some(keys);
                    // The first event of every stream: the iii cloud behind it may be a new one.
                    inner.names_unknown = false;
                }
                give_chat_keys(ctx).await;
            }
        }
        _ => {}
    }
}

/// Hand the other machines' counts to the control plane; kept for the next pass when it is away.
async fn give_others(ctx: &Ctx) {
    let Some(counts) = ctx.fleet.inner().others.clone() else {
        return;
    };
    match ctx.plat.call(OTHERS_FN, counts.clone()).await {
        Ok(_) => {
            let mut inner = ctx.fleet.inner();
            if inner.others.as_ref() == Some(&counts) {
                inner.others = None;
                inner.others_shown = counts["machines"] != 0 || counts["needing_you"] != 0;
            }
        }
        Err(e) => tracing::debug!(code = %e.code, "control plane did not take the other machines"),
    }
}

/// Hand the browsers' keys to the control plane. When it does not answer the list stays, and the
/// next pass, event or reconnect delivers it again.
async fn give_chat_keys(ctx: &Ctx) {
    let Some(keys) = ctx.fleet.inner().chat_keys.clone() else {
        return;
    };
    match ctx
        .plat
        .call(CHAT_KEYS_FN, json!({ "keys": keys.clone() }))
        .await
    {
        Ok(_) => {
            let mut inner = ctx.fleet.inner();
            // A newer list may have come while this one was on its way.
            if inner.chat_keys.as_ref() == Some(&keys) {
                inner.chat_keys = None;
            }
        }
        Err(e) => {
            tracing::debug!(code = %e.code, "control plane did not take the chat keys");
        }
    }
}

// ------------------------------------------------------------------ chat frames

/// `control-plane::on-chat-frames`: queue the frames for the machine this worker is linked to and
/// send them. Without a link, or signed out, they are dropped. Only counts and codes are logged:
/// `enc` and `ct` are never read here.
pub fn on_chat_frames(ctx: &Arc<Ctx>, input: &Value) {
    // The observer gets the payload wrapped as `{input: {frames}, function_id, ...}`.
    let frames = input
        .get("input")
        .and_then(|i| i.get("frames"))
        .or_else(|| input.get("frames"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if frames.is_empty() {
        return;
    }
    let start = {
        let mut inner = ctx.fleet.inner();
        let linked = inner.sharing && inner.linked && inner.state != MachineState::SignedOut;
        if !linked {
            tracing::debug!(count = frames.len(), "chat frames dropped: not linked");
            return;
        }
        let now = Instant::now();
        inner.frames.extend(frames.into_iter().map(|f| (now, f)));
        while inner.frames.len() > FRAMES_KEPT {
            inner.frames.pop_front();
        }
        !std::mem::replace(&mut inner.sending_frames, true)
    };
    if start {
        tokio::spawn(send_frames(ctx.clone()));
    }
}

/// Send the queue in batches until it is empty. An unreachable iii cloud is tried again until the
/// frames are `FRAME_TTL` old; any other answer drops the batch.
async fn send_frames(ctx: Arc<Ctx>) {
    let ttl = ctx.secs(FRAME_TTL);
    let mut wait = 0u64;
    loop {
        let (batch, machine) = {
            let mut inner = ctx.fleet.inner();
            while inner
                .frames
                .front()
                .is_some_and(|(at, _)| at.elapsed() >= ttl)
            {
                inner.frames.pop_front();
                tracing::debug!("chat frame dropped: too old");
            }
            let machine = ctx.store.read(|s| s.fleet.machine_id.clone());
            if inner.frames.is_empty() || machine.is_none() || !inner.linked {
                inner.frames.clear();
                inner.sending_frames = false;
                return;
            }
            let n = inner.frames.len().min(FRAME_BATCH);
            let batch: Vec<Value> = inner
                .frames
                .iter()
                .take(n)
                .map(|(_, f)| f.clone())
                .collect();
            (batch, machine.unwrap_or_default())
        };
        let count = batch.len();
        let path = format!("{}/chat/frames", machine_path(&machine));
        let result = http(
            &ctx,
            Method::POST,
            path,
            Some(json!({ "frames": batch })),
            None,
        )
        .await;
        let mut inner = ctx.fleet.inner();
        match result {
            Ok(_) => {
                for _ in 0..count.min(inner.frames.len()) {
                    inner.frames.pop_front();
                }
                tracing::debug!(count, "chat frames sent");
                wait = 0;
            }
            Err(Fail::Offline) => {
                drop(inner);
                tracing::debug!(count, "chat frames not sent: iii cloud unreachable");
                wait = (wait * 2).clamp(1, 8);
                tokio::time::sleep(ctx.secs(wait)).await;
            }
            Err(fail) => {
                tracing::debug!(count, reason = %fail_name(&fail), "chat frames dropped");
                if matches!(fail, Fail::SignedOut | Fail::Removed | Fail::NotLinked) {
                    inner.frames.clear();
                } else {
                    for _ in 0..count.min(inner.frames.len()) {
                        inner.frames.pop_front();
                    }
                }
            }
        }
    }
}

fn fail_name(fail: &Fail) -> &'static str {
    match fail {
        Fail::SignedOut => "signed_out",
        Fail::Offline => "offline",
        Fail::Removed => "removed",
        Fail::NotLinked => "not_linked",
        Fail::Other(_) => "refused",
    }
}

/// A command: to the control plane (which judges it, opens a seal, decides), and its answer to iii cloud.
async fn command(ctx: &Arc<Ctx>, machine_id: &str, data: Value) {
    let Some(id) = str_of(&data, "id").map(str::to_owned) else {
        return;
    };
    let known = ctx
        .fleet
        .inner()
        .answered
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, answer)| answer.clone());
    let answer = match known {
        Some(answer) => answer,
        None => {
            if !ctx.fleet.inner().running.insert(id.clone()) {
                return;
            }
            let mut cmd = data;
            if let Some(map) = cmd.as_object_mut() {
                map.remove("type");
            }
            let run = ctx
                .plat
                .call_within(EXECUTE_FN, json!({ "command": cmd }), EXECUTE_MS);
            let answer = match run.await {
                Ok(done) => result_of(&done),
                Err(e) => {
                    tracing::debug!(code = %e.code, command = %id, "control plane did not run the command");
                    json!({ "status": "failed", "reason": "control_plane_unavailable" })
                }
            };
            {
                let mut inner = ctx.fleet.inner();
                inner.running.remove(&id);
                inner.answered.push_back((id.clone(), answer.clone()));
                while inner.answered.len() > ANSWERED_KEPT {
                    inner.answered.pop_front();
                }
            }
            // What it changed (an ask approved, work stopped) goes out in the
            // view now, not at the next keepalive (D-41).
            ctx.fleet.wake();
            answer
        }
    };
    let path = format!("{}/commands/{id}/result", machine_path(machine_id));
    for attempt in 0..5u64 {
        match http(
            ctx,
            Method::POST,
            path.clone(),
            Some(answer.clone()),
            Some(format!("result-{id}")),
        )
        .await
        {
            Err(Fail::Offline) => tokio::time::sleep(ctx.secs(1 << attempt)).await,
            // Answered, or nothing more to say: a stream that ends tells the pass what happened.
            _ => return,
        }
    }
}

/// `remote::execute`'s answer as iii cloud's `FleetCommandResult`.
fn result_of(done: &Value) -> Value {
    let status = str_of(done, "status")
        .filter(|s| matches!(*s, "completed" | "refused" | "failed"))
        .unwrap_or("failed");
    let mut out = Map::new();
    out.insert("status".into(), json!(status));
    if let Some(reason) = str_of(done, "reason") {
        out.insert("reason".into(), json!(clip(reason, 64)));
    }
    if let Some(result) = done.get("result").filter(|r| r.is_object()) {
        out.insert("result".into(), result.clone());
    }
    Value::Object(out)
}

// ------------------------------------------------------------------ status, task, observer

/// `iii-cloud::machine::status`.
pub fn status(ctx: &Ctx) -> MachineStatus {
    let record = ctx.store.read(|s| s.fleet.clone());
    let inner = ctx.fleet.inner();
    let mut pending = Vec::new();
    if !inner.sharing && record.machine_id.is_some() {
        pending.push("machine_removal".to_string());
    }
    if inner.sharing && !inner.history_sync && record.history_dirty {
        pending.push("history_deletion".to_string());
    }
    MachineStatus {
        url: ctx.cloud_url_now(),
        state: inner.state,
        machine_id: record.machine_id,
        last_push_at: inner.last_push_at.clone(),
        error: inner.error.clone(),
        pending,
    }
}

/// The task: a pass now, then after each wake and each rest.
pub fn start(ctx: &Arc<Ctx>) {
    let ctx = ctx.clone();
    tokio::spawn(async move {
        loop {
            reconcile(&ctx).await;
            let rest = ctx.fleet.rest(&ctx);
            tokio::select! {
                () = ctx.fleet.wake.notified() => {}
                () = tokio::time::sleep(rest) => {}
            }
        }
    });
}

/// Register the internal handler and observe the control plane's `on-federation-changed` with it.
pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let federation_ctx = ctx.clone();
    iii.register_function(
        ON_FEDERATION_FN,
        RegisterFunction::new_async(move |_event: Value| {
            let ctx = federation_ctx.clone();
            async move {
                // The event only says "look again": what to send is read from the control plane.
                ctx.fleet.wake();
                crate::leave::check_orders(&ctx).await;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "ok": { "type": "boolean" } },
        }))
        .description("Internal: the control plane's view or sharing settings changed; reconcile the link to iii cloud.")
        .metadata(json!({ "internal": true })),
    );
    iii.observe(
        Source::function(CHANGED_FN).capture([Capture::Input]),
        ON_FEDERATION_FN,
    );

    let ctx = ctx.clone();
    iii.register_function(
        ON_CHAT_FRAMES_FN,
        RegisterFunction::new_async(move |event: Value| {
            let ctx = ctx.clone();
            async move {
                on_chat_frames(&ctx, &event);
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        })
        .request_format(json!({ "type": "object" }))
        .response_format(json!({
            "type": "object",
            "properties": { "ok": { "type": "boolean" } },
        }))
        .description("Internal: frames the control plane sealed for the person's browsers; carried to iii cloud as they are.")
        .metadata(json!({ "internal": true })),
    );
    iii.observe(
        Source::function(CHAT_FRAMES_FN).capture([Capture::Input]),
        ON_CHAT_FRAMES_FN,
    );
}

/// For `functions::register`: the status handler's result type.
pub async fn machine_status(ctx: &Arc<Ctx>) -> Res<MachineStatus> {
    Ok(status(ctx))
}
