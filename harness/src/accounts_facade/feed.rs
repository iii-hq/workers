//! `harness::accounts::on-changed` (harness-hub D106, P48): a hint to read
//! `list` again.
//!
//! Its sources are the facade's own writes, the projects' pins, and tmux's
//! feed, which is observed only while this event is: tmux polls every
//! second while someone observes it. Changes of one family within
//! [`Timings::coalesce`](super::Timings) go out as one event.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use iii_sdk::protocol::Capture;
use iii_sdk::{IIIClient, Observer, Source};
use serde_json::{Value, json};

use super::tmux::{self, Snapshot, UsageSnapshot, WindowPin};
use super::wire::{Ack, ChangeKind, ChangedEvent, SignInState, TmuxOverview};
use super::{ON_CHANGED_ID, ON_TMUX_CHANGED_ID, now_ms};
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
    projects: Option<BTreeMap<String, ProjectPin>>,
}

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
    tmux: tokio::sync::Mutex<Option<Kept>>,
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
    let event = {
        let mut state = deps.accounts_facade.feed().state();
        let Some((change, subject)) = state.pending.remove(family).as_ref().and_then(merged) else {
            return;
        };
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

// ── tmux's feed ──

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

/// Observe tmux's feed while the facade's event is observed, and only then
/// (P48). Called on every observer that comes or goes.
async fn follow(deps: &Deps) {
    let feed = deps.accounts_facade.feed();
    let mut kept = feed.tmux.lock().await;
    let wanted = deps.iii.is_observed(ON_CHANGED_ID);
    if wanted && kept.is_none() {
        let projects = project_pins(deps).await;
        {
            let mut state = feed.state();
            state.seen = None;
            state.newest_ms = 0;
            state.projects = projects;
        }
        let iii = deps.iii.clone();
        *kept = Some(crate::observers::keep(move || {
            iii.observe(
                Source::function(tmux::ON_CHANGED_ID).capture([Capture::Output]),
                ON_TMUX_CHANGED_ID,
            )
        }));
        tracing::debug!("harness::accounts::on-changed is observed: following tmux's feed");
    } else if !wanted && let Some(kept) = kept.take() {
        if let Err(error) = kept.dispose().await {
            tracing::debug!(%error, "tmux's feed could not be left");
        }
        tracing::debug!("nothing observes harness::accounts::on-changed: tmux's feed left");
    }
}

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
    for (family, kind, subject) in changes {
        changed(deps, family, kind, subject);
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

fn differing<V: PartialEq>(before: &BTreeMap<String, V>, now: &BTreeMap<String, V>) -> Vec<String> {
    let ids: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    ids.into_iter()
        .filter(|id| before.get(*id) != now.get(*id))
        .cloned()
        .collect()
}

// ── the projects' pins ──

async fn project_pins(deps: &Deps) -> Option<BTreeMap<String, ProjectPin>> {
    let path = deps.cfg().await.projects_file_path.clone();
    let document = deps.projects.list(&path).await.ok()?;
    Some(
        document
            .projects
            .iter()
            .filter_map(|project| {
                let account = crate::accounts::pinned_account(&project.account)?;
                let pin = ProjectPin {
                    account: account.to_string(),
                    name: project.name.clone(),
                    folder: project.folders.first().cloned(),
                };
                Some((project.id.clone(), pin))
            })
            .collect(),
    )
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
    for id in differing(&before, &now) {
        let pin = now.get(&id);
        changed(
            deps,
            tmux::CLAUDE_CODE,
            ChangeKind::Pins,
            pin.map(|pin| Subject::account(&pin.account))
                .unwrap_or_default(),
        );
    }
}

#[cfg(test)]
#[path = "feed_tests.rs"]
mod tests;
