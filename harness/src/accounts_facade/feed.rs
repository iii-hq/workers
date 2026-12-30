//! `harness::accounts::on-changed` (harness-hub D106, P48): a hint to read
//! `list` again.
//!
//! Its sources are the facade's own writes, the projects' pins, tmux's feed
//! and the owners' events ([`super::owners`]). The last two are observed only
//! while this event is: tmux polls every second while someone observes it.
//! Changes of one family within [`Timings::coalesce`](super::Timings) go out
//! as one event.
//!
//! Events can arrive out of order (P81), so an owner's says what to look at
//! and never how it stands: a sign-in's state is read when it is told.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use iii_sdk::protocol::Capture;
use iii_sdk::{IIIClient, Observer, Source};
use serde_json::{Value, json};

use super::owners::{self, Owned};
use super::tmux::{self, Snapshot, UsageSnapshot, WindowPin};
use super::wire::{Ack, ChangeKind, ChangedEvent, OwnerEvent, SignInState, TmuxOverview};
use super::{ON_CHANGED_ID, ON_OWNER_CHANGED_ID, ON_TMUX_CHANGED_ID, now_ms};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::{Delivered, delivered_event};
use crate::observers::Kept;

/// What one change is about, when it is about one thing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Subject {
    pub account: Option<String>,
    pub login_id: Option<String>,
    pub state: Option<SignInState>,
}

impl Subject {
    pub fn account(id: impl Into<String>) -> Self {
        Self {
            account: Some(id.into()),
            ..Self::default()
        }
    }
}

/// A family's changes since its last event: per kind, its subject, `None`
/// once there are two.
type Pending = BTreeMap<ChangeKind, Option<Subject>>;

/// One event for everything that changed: the kind that asks a client to
/// read the most ([`ChangeKind`]'s order), and its subject when it is one.
fn merged(pending: &Pending) -> Option<(ChangeKind, Subject)> {
    let (kind, subject) = pending.iter().next()?;
    Some((*kind, subject.clone().unwrap_or_default()))
}

fn add(pending: &mut Pending, kind: ChangeKind, subject: Subject) {
    pending
        .entry(kind)
        .and_modify(|known| {
            let same = known.as_ref().is_some_and(|known| {
                known.account == subject.account && known.login_id == subject.login_id
            });
            *known = same.then(|| subject.clone());
        })
        .or_insert(Some(subject));
}

/// A family's `revision` (contract §2.7): a counter that moves with every
/// event, and with every `list` that reads something else than the one
/// before it (the changes no event told, with nobody observing).
#[derive(Debug, Clone)]
struct Revision {
    value: u64,
    listed: Option<u64>,
    /// An event went out since the last `list`: what that one reads is
    /// what the event told.
    announced: bool,
}

impl Default for Revision {
    /// From the clock, so a restarted harness never answers an old one.
    fn default() -> Self {
        Self {
            value: now_ms(),
            listed: None,
            announced: false,
        }
    }
}

/// tmux's feed as last seen, in the parts the event tells apart. Links and
/// timestamps are left out.
#[derive(Debug, Clone, Default, PartialEq)]
struct Seen {
    accounts: BTreeMap<String, Value>,
    default: Value,
    sign_ins: BTreeMap<String, (String, SignInState)>,
    usage: BTreeMap<String, Value>,
    rules: Value,
    codex: Option<Value>,
    /// By pane, as `pins` shows them.
    windows: BTreeMap<String, WindowPin>,
}

#[derive(Default)]
struct State {
    pending: BTreeMap<String, Pending>,
    revisions: BTreeMap<String, Revision>,
    /// `None` until the feed's first overview: what it shows is no change.
    seen: Option<Seen>,
    /// The newest overview's time: iii may deliver two of them the other
    /// way round.
    newest_ms: u64,
    projects: Option<ProjectPins>,
    /// Who held which family when the observers were last told of it: as the
    /// last `list` saw it, or the first look.
    owned: Option<Arc<Vec<Owned>>>,
}

/// The projects' pins, by family and project.
type ProjectPins = BTreeMap<(String, String), ProjectPin>;

/// A project's pin, as `pins` shows it.
#[derive(Debug, Clone, PartialEq)]
struct ProjectPin {
    account: String,
    name: String,
    folder: Option<String>,
}

#[derive(Default)]
pub(super) struct Feed {
    state: Mutex<State>,
    /// Held while an overview is taken in: one delivered beside a newer one
    /// never comes after it.
    in_order: Mutex<()>,
    /// An owner said that something changed: [`look_around`] looks again.
    /// However many say so while it looks, it looks once more.
    told: tokio::sync::Notify,
    following: tokio::sync::Mutex<Option<Following>>,
}

/// What is observed while the facade's event is.
struct Following {
    tmux: Kept,
    /// The event of every worker with accounts, by prefix: also of one that
    /// holds none now, which may say that it does.
    owners: BTreeMap<String, Kept>,
    /// Looks who holds what as workers come and go ([`look_around`]).
    looking: tokio::task::JoinHandle<()>,
}

impl Feed {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The revision `list` answers for a family that reads as `family`.
    pub fn listed(&self, id: &str, family: &Value) -> u64 {
        let print = fingerprint(family);
        let mut state = self.state();
        let revision = state.revisions.entry(id.to_string()).or_default();
        if revision.listed.is_some_and(|listed| listed != print) && !revision.announced {
            revision.value += 1;
        }
        revision.listed = Some(print);
        revision.announced = false;
        revision.value
    }
}

/// `family`'s content without its timestamps and revision.
fn fingerprint(family: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    timeless(family.clone()).to_string().hash(&mut hasher);
    hasher.finish()
}

fn timeless(mut value: Value) -> Value {
    match &mut value {
        Value::Object(object) => {
            object.remove("as_of_ms");
            object.remove("revision");
            for (_, field) in object.iter_mut() {
                *field = timeless(field.take());
            }
        }
        Value::Array(items) => {
            for item in items {
                *item = timeless(item.take());
            }
        }
        _ => {}
    }
    value
}

/// Tell the observers that something in `family` changed, with whatever
/// else changes within the coalescing window.
pub(super) fn changed(deps: &Deps, family: &str, kind: ChangeKind, subject: Subject) {
    if kind == ChangeKind::Default {
        let deps = deps.clone();
        let family = family.to_string();
        tokio::spawn(async move { crate::limit_wait::default_changed(&deps, &family).await });
    }
    if !deps.iii.is_observed(ON_CHANGED_ID) {
        return;
    }
    let first = {
        let mut state = deps.accounts_facade.feed().state();
        let pending = state.pending.entry(family.to_string()).or_default();
        let first = pending.is_empty();
        add(pending, kind, subject);
        first
    };
    if first {
        let deps = deps.clone();
        let family = family.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(deps.accounts_facade.timings().coalesce).await;
            tell(&deps, &family).await;
        });
    }
}

async fn tell(deps: &Deps, family: &str) {
    let pending = deps.accounts_facade.feed().state().pending.remove(family);
    let Some((change, mut subject)) = pending.as_ref().and_then(merged) else {
        return;
    };
    if family != tmux::CLAUDE_CODE
        && change == ChangeKind::SignIn
        && let Some(login_id) = &subject.login_id
    {
        subject.state = sign_in_state(deps, family, login_id).await;
    }
    let event = {
        let mut state = deps.accounts_facade.feed().state();
        let revision = state.revisions.entry(family.to_string()).or_default();
        revision.value += 1;
        revision.announced = true;
        ChangedEvent {
            revision: revision.value,
            harness: family.to_string(),
            change,
            account: subject.account,
            login_id: subject.login_id,
            state: subject.state,
        }
    };
    let payload = serde_json::to_value(event).unwrap_or(Value::Null);
    crate::events::emit_void(&deps.iii, ON_CHANGED_ID, payload).await;
}

/// How a sign-in of `family` stands now, as its owner lists it.
async fn sign_in_state(deps: &Deps, family: &str, login_id: &str) -> Option<SignInState> {
    let since = Instant::now();
    let owned = owners::find(deps, family).await?;
    let listed = match owners::read(deps, &owned, since).await {
        Ok(family) => family.sign_ins,
        Err(error) => {
            tracing::debug!(%error, "a sign-in's state could not be read; told without it");
            return None;
        }
    };
    let mut listed = listed.into_iter();
    let sign_in = listed.find(|sign_in| sign_in.login_id == login_id)?;
    Some(sign_in.state)
}

// ── what it follows ──

/// Set the event's hooks and register it. The hooks go first: an observer
/// waiting for the function is added as it registers.
pub(super) fn register(iii: &IIIClient, deps: &Arc<Deps>) {
    let on_added = deps.clone();
    iii.on_observer_added_for(ON_CHANGED_ID, move |observer: Observer| {
        let deps = on_added.clone();
        async move {
            crate::events::refuse_spawn_target(observer.clone()).await?;
            tokio::spawn(async move {
                if observer.accepted().await.is_ok() {
                    follow(&deps).await;
                }
            });
            Ok(())
        }
    });
    let on_removed = deps.clone();
    iii.on_observer_removed_for(ON_CHANGED_ID, move |_observer: Observer| {
        let deps = on_removed.clone();
        async move { follow(&deps).await }
    });
    iii.register_function(
        ON_CHANGED_ID,
        crate::events::event_registration(
            super::ON_CHANGED_DESC,
            crate::surface::schema_value::<ChangedEvent>(),
        ),
    );
}

/// Observe tmux's feed and the owners' events while the facade's event is
/// observed, and only then (P48). Called on every observer that comes or
/// goes.
async fn follow(deps: &Deps) {
    let feed = deps.accounts_facade.feed();
    let mut following = feed.following.lock().await;
    let wanted = deps.iii.is_observed(ON_CHANGED_ID);
    if wanted && following.is_none() {
        let projects = project_pins(deps).await;
        {
            let mut state = feed.state();
            state.seen = None;
            state.newest_ms = 0;
            state.projects = projects;
            state.owned = deps.accounts_facade.owners().known();
        }
        *following = Some(Following {
            tmux: listen(deps, tmux::ON_CHANGED_ID.into(), ON_TMUX_CHANGED_ID),
            owners: BTreeMap::new(),
            looking: tokio::spawn(look_around(deps.clone())),
        });
        tracing::debug!("harness::accounts::on-changed is observed: following its sources");
    } else if !wanted && let Some(followed) = following.take() {
        followed.looking.abort();
        for kept in std::iter::once(followed.tmux).chain(followed.owners.into_values()) {
            leave(kept).await;
        }
        tracing::debug!("nothing observes harness::accounts::on-changed: its sources left");
    }
}

/// Have the event `source` call `target`.
fn listen(deps: &Deps, source: String, target: &'static str) -> Kept {
    let iii = deps.iii.clone();
    crate::observers::keep(move || {
        let source = Source::function(source.clone()).capture([Capture::Output]);
        iii.observe(source, target)
    })
}

async fn leave(kept: Kept) {
    if let Err(error) = kept.dispose().await {
        tracing::debug!(%error, "an event the accounts facade followed could not be left");
    }
}

// ── the owners' events ──

/// Look who holds what each time the registry changes or an owner says that
/// something did, and again while a worker doesn't answer: one look at a time.
async fn look_around(deps: Deps) {
    let mut registry = crate::discovery::subscribe_changes();
    loop {
        look(&deps).await;
        let due = deps.accounts_facade.owners().due();
        let later = async {
            match due {
                Some(due) => tokio::time::sleep_until(due.into()).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            changed = registry.changed() => if changed.is_err() { return },
            () = deps.accounts_facade.feed().told.notified() => {}
            () = later => {}
        }
    }
}

/// Listen to every worker with accounts, and tell the families that came,
/// went, or changed hands since this was last told.
async fn look(deps: &Deps) {
    let feed = deps.accounts_facade.feed();
    let prefixes = owners::prefixes(&*deps.functions().await);
    let gone: Vec<Kept> = {
        let mut following = feed.following.lock().await;
        let Some(following) = following.as_mut() else {
            return;
        };
        for prefix in &prefixes {
            following.owners.entry(prefix.clone()).or_insert_with(|| {
                let source = format!("{prefix}::accounts::on-changed");
                listen(deps, source, ON_OWNER_CHANGED_ID)
            });
        }
        let known: Vec<String> = following.owners.keys().cloned().collect();
        let gone = known.iter().filter(|prefix| !prefixes.contains(*prefix));
        gone.filter_map(|prefix| following.owners.remove(prefix))
            .collect()
    };
    for kept in gone {
        leave(kept).await;
    }
    // After the events are listened to: what changes from here on is told.
    let now = owners::owned(deps).await;
    let before = feed.state().owned.replace(now.clone());
    for family in before.map_or_else(Vec::new, |before| changed_hands(&before, &now)) {
        changed(deps, &family, ChangeKind::Accounts, Subject::default());
    }
}

/// The families whose entry in `list` differs between two looks.
fn changed_hands(before: &[Owned], now: &[Owned]) -> Vec<String> {
    let by_id = |owned: &[Owned]| -> BTreeMap<String, Owned> {
        let owned = owned.iter();
        owned.map(|of| (of.info.id.clone(), of.clone())).collect()
    };
    differing(&by_id(before), &by_id(now))
}

/// An owner's event: what it says to look at, passed on. One about a family
/// its worker doesn't hold isn't: it may hold it from now on, which looking
/// again tells.
pub(super) async fn on_owner_changed(
    deps: &Deps,
    delivered: Delivered<OwnerEvent>,
) -> Result<Ack, HarnessError> {
    let source = delivered.function_id.clone();
    let prefix = source.strip_suffix("::accounts::on-changed");
    let (Some(prefix), Some(event)) = (prefix, delivered_event(delivered)) else {
        return Ok(Ack { ok: true });
    };
    let owners = deps.accounts_facade.owners();
    let holds = |owned: &Owned| owned.prefix == prefix && owned.info.id == event.family;
    let held = owners.known().is_some_and(|known| known.iter().any(holds));
    owners.doubt(prefix);
    if held {
        let subject = Subject {
            account: event.account,
            login_id: event.login_id,
            state: None,
        };
        changed(deps, &event.family, event.change, subject);
    }
    deps.accounts_facade.feed().told.notify_one();
    Ok(Ack { ok: true })
}

/// An event of `source` as the engine delivers it here.
#[cfg(test)]
pub(crate) async fn deliver(deps: &Deps, source: &str, output: Value) {
    let envelope = crate::observed::envelope(source, output);
    if source == tmux::ON_CHANGED_ID {
        on_tmux_changed(deps, serde_json::from_value(envelope).unwrap()).await
    } else {
        on_owner_changed(deps, serde_json::from_value(envelope).unwrap()).await
    }
    .unwrap();
}

// ── tmux's feed ──

/// tmux's overview: tell what changed since the one before.
pub(super) async fn on_tmux_changed(
    deps: &Deps,
    delivered: Delivered<TmuxOverview>,
) -> Result<Ack, HarnessError> {
    let Some(overview) = delivered_event(delivered) else {
        return Ok(Ack { ok: true });
    };
    let at_ms = ["sessions", "usage"]
        .iter()
        .filter_map(|part| match *part {
            "sessions" => overview.sessions.as_ref(),
            _ => overview.usage.as_ref(),
        })
        .filter_map(|part| part.get("generated_at_ms")?.as_u64())
        .max()
        .unwrap_or(0);
    // An overview without usage says nothing about the accounts.
    let usage = overview
        .usage
        .and_then(|usage| serde_json::from_value::<UsageSnapshot>(usage).ok());
    let in_order = deps.accounts_facade.feed().in_order.lock();
    let in_order = in_order.unwrap_or_else(|p| p.into_inner());
    let changes = {
        let mut state = deps.accounts_facade.feed().state();
        // Delivered late: what it shows is over, for the sign-ins as well.
        if at_ms < state.newest_ms {
            return Ok(Ack { ok: true });
        }
        state.newest_ms = at_ms;
        let before = state.seen.clone();
        let mut now = before.clone().unwrap_or_default();
        if let Some(usage) = &usage {
            now.read_usage(usage);
        }
        if let Some(sessions) = &overview.sessions {
            now.windows = tmux::window_pins(sessions)
                .into_iter()
                .map(|pin| (pin.pane.clone(), pin))
                .collect();
        }
        let changes = before
            .map(|before| before.changes(&now))
            .unwrap_or_default();
        state.seen = Some(now);
        changes
    };
    if let Some(claude) = usage.as_ref().and_then(|usage| usage.claude.as_ref())
        && super::sign_in::follow_tmux(deps, claude, None)
    {
        // Gone from tmux, or not there yet when this was written: ask.
        let deps = deps.clone();
        tokio::spawn(async move {
            if let Err(error) = super::sign_in::look(&deps).await {
                tracing::debug!(%error, "a sign-in tmux's feed no longer shows could not be read");
            }
        });
    }
    let owned = deps.accounts_facade.owners().known().unwrap_or_default();
    // Codex's is what tmux reads only while no worker holds it.
    let elsewhere = |family: &str| owned.iter().any(|owned| owned.info.id == family);
    for (family, kind, subject) in changes {
        if !elsewhere(family) {
            changed(deps, family, kind, subject);
        }
    }
    drop(in_order);
    Ok(Ack { ok: true })
}

impl Seen {
    fn read_usage(&mut self, usage: &UsageSnapshot) {
        if let Some(claude) = &usage.claude {
            self.read_claude(claude);
        }
        self.codex = usage
            .codex
            .as_ref()
            .map(|codex| timeless(json!(tmux::codex_usage(codex))));
    }

    fn read_claude(&mut self, claude: &Snapshot) {
        let now = now_ms();
        self.accounts.clear();
        self.usage.clear();
        for account in &claude.accounts {
            let mut shown = json!(tmux::account(account, 0, now));
            let usage = shown["usage"].take();
            // How many windows run on it is no change of the account.
            shown["used_by"] = Value::Null;
            self.accounts.insert(account.id.clone(), shown);
            self.usage.insert(account.id.clone(), timeless(usage));
        }
        self.default = json!([claude.available, claude.global, claude.pending_account()]);
        self.sign_ins = claude
            .logins
            .iter()
            .map(|login| {
                let state = tmux::sign_in_state(&login.state);
                (login.login_id.clone(), (login.account.clone(), state))
            })
            .collect();
        self.rules = json!([claude.rules, claude.suggestion]);
    }

    /// What differs in `now`, by family and kind.
    fn changes(&self, now: &Seen) -> Vec<(&'static str, ChangeKind, Subject)> {
        let mut changes = Vec::new();
        let mut claude = |kind, subject| changes.push((tmux::CLAUDE_CODE, kind, subject));
        for id in differing(&self.accounts, &now.accounts) {
            claude(ChangeKind::Accounts, Subject::account(id));
        }
        if self.default != now.default {
            let account = now.default[1].as_str().filter(|id| !id.is_empty());
            claude(
                ChangeKind::Default,
                account.map(Subject::account).unwrap_or_default(),
            );
        }
        for id in differing(&self.sign_ins, &now.sign_ins) {
            // One gone from the list ended a while ago, and said so then.
            if let Some((account, state)) = now.sign_ins.get(&id) {
                claude(
                    ChangeKind::SignIn,
                    Subject {
                        account: Some(account.clone()),
                        state: Some(*state),
                        login_id: Some(id),
                    },
                );
            }
        }
        for pane in differing(&self.windows, &now.windows) {
            let pin = now.windows.get(&pane);
            claude(
                ChangeKind::Pins,
                pin.map(|pin| Subject::account(&pin.account))
                    .unwrap_or_default(),
            );
        }
        if self.rules != now.rules {
            claude(ChangeKind::Rules, Subject::default());
        }
        for id in differing(&self.usage, &now.usage) {
            // A new or removed account is told as `accounts`.
            if self.usage.contains_key(&id) && now.usage.contains_key(&id) {
                claude(ChangeKind::Usage, Subject::account(id));
            }
        }
        if self.codex != now.codex {
            changes.push((
                tmux::CODEX,
                ChangeKind::Usage,
                Subject::account(tmux::BUILTIN),
            ));
        }
        changes
    }
}

fn differing<K: Ord + Clone, V: PartialEq>(
    before: &BTreeMap<K, V>,
    now: &BTreeMap<K, V>,
) -> Vec<K> {
    let ids: BTreeSet<&K> = before.keys().chain(now.keys()).collect();
    ids.into_iter()
        .filter(|id| before.get(*id) != now.get(*id))
        .cloned()
        .collect()
}

// ── the projects' pins ──

async fn project_pins(deps: &Deps) -> Option<ProjectPins> {
    let path = deps.cfg().await.projects_file_path.clone();
    let document = deps.projects.list(&path).await.ok()?;
    let mut pins = ProjectPins::new();
    for project in &document.projects {
        let others = project.accounts.as_object().into_iter().flatten();
        let others = others.map(|(family, _)| family.as_str());
        for family in std::iter::once(tmux::CLAUDE_CODE).chain(others) {
            let Some(account) = crate::accounts::pinned_in(project, family) else {
                continue;
            };
            let pin = ProjectPin {
                account: account.to_string(),
                name: project.name.clone(),
                folder: project.folders.first().cloned(),
            };
            pins.insert((family.to_string(), project.id.clone()), pin);
        }
    }
    Some(pins)
}

/// The projects changed, whoever wrote them: tell when a pin did.
pub async fn projects_changed(deps: &Deps) {
    if !deps.iii.is_observed(ON_CHANGED_ID) {
        return;
    }
    let Some(now) = project_pins(deps).await else {
        return;
    };
    let before = deps
        .accounts_facade
        .feed()
        .state()
        .projects
        .replace(now.clone());
    let Some(before) = before else {
        return;
    };
    for of in differing(&before, &now) {
        let pin = now.get(&of);
        changed(
            deps,
            &of.0,
            ChangeKind::Pins,
            pin.map(|pin| Subject::account(&pin.account))
                .unwrap_or_default(),
        );
    }
}

#[cfg(test)]
#[path = "feed_tests.rs"]
mod tests;
