//! `harness::accounts::sign_in::*` (contract §2.3, §5): the one sign-in
//! state machine (D107), over tmux's `login_start` / `login_code` /
//! `login_cancel` in F2a.
//!
//! The facade keeps, in memory, the sign-ins it knows and which accounts
//! are provisional (D108): made for a sign-in, and removed with their
//! folder when it ends without `done`, unless they hold a sign-in all the
//! same (D154). A restarted harness adopts the
//! sign-ins still under way from tmux, without what only it knew
//! (`client_ref`, `make_default`, that it made the account); an account it
//! made before stays `signed_out` until the person removes it or signs it
//! in (D143).
//!
//! A sign-in's link leaves only in the answers to the client that runs it,
//! and what the person types is passed on and forgotten.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::{RwLock, watch};

use super::calls::{self, CallError};
use super::feed::{Subject, changed};
use super::tmux::{self, LoginStarted, Snapshot, TmuxAccount, TmuxLogin};
use super::wire::{
    Browser, ChangeKind, InputAs, Problem, RetryHint, Shape, SignIn, SignInCancelRequest,
    SignInCancelResponse, SignInInputRequest, SignInResult, SignInStartRequest, SignInState,
    SignInStatusRequest, SignInSummary,
};
use super::{
    Hub, INPUT_MS, OWNER_MS, START_MS, STATUS_WAIT_MAX_MS, SWITCH_MS, Served, Timings, ask,
    conversations, handlers, invalid_input, now_ms, owner_failed, owner_unavailable, owners,
    refused, served, unknown_account,
};
use crate::deps::Deps;
use crate::error::HarnessError;

/// The colours an account can have, in the order a new one takes them.
const COLORS: [&str; 5] = ["blue", "green", "violet", "orange", "pink"];
/// How many looks after its link's end a sign-in tmux doesn't end is given
/// up.
const LOST_AFTER: usize = 20;
/// How long the switch of a `make_default` sign-in may hold its answer.
const SWITCH_IN_SIGN_IN: Duration = Duration::from_secs(60);
/// How many times tmux is asked for the account a sign-in landed on.
const READ_TRIES: usize = 3;
/// How long after the wait asked of it an owner has to answer a status.
const STATUS_ANSWER_MS: u64 = 3_000;
/// How long a sign-in's link works (tmux's `LINK_TTL_MS`).
const LINK_MS: u64 = 600_000;

/// One sign-in the facade follows.
struct Tracked {
    /// What `status` answers. No `browser_url`: only `start` gives it.
    shown: SignIn,
    client_ref: Option<String>,
    /// The account its start named; `None` for a new one.
    asked: Option<String>,
    make_default: bool,
    started: Instant,
    ended: Option<Instant>,
    /// tmux says it is done, and the answer is being completed (the
    /// default account switched, the account read).
    finishing: bool,
    /// The last code was refused: nothing more comes of it.
    refused: bool,
    /// The person cancelled it while Claude Code checked a code, which it
    /// may still save: told as checking until that is known.
    given_up: bool,
    /// Something here follows it to its end ([`watch_end`]).
    watched: bool,
    before: Before,
    version: watch::Sender<u64>,
}

impl Tracked {
    fn new(shown: SignIn, before: Before) -> Self {
        let (version, _) = watch::channel(shown.version);
        Self {
            shown,
            client_ref: None,
            asked: None,
            make_default: false,
            started: Instant::now(),
            ended: None,
            finishing: false,
            refused: false,
            given_up: false,
            watched: false,
            before,
            version,
        }
    }

    fn live(&self) -> bool {
        self.ended.is_none()
    }

    /// Neither over nor being completed.
    fn open(&self) -> bool {
        self.live() && !self.finishing
    }

    /// tmux has the sign-in, and the caller its completing. Told as still
    /// checking until `done` can say what came of it. One the person gave
    /// up is not made the default account any more.
    fn take_on(&mut self, cancelling: bool) {
        self.finishing = true;
        self.make_default &= !(cancelling || self.given_up);
        self.set(SignInState::Checking, None);
    }

    /// How it ended, for one no longer [`open`](Self::open).
    fn outcome(&self) -> SignInCancelResponse {
        SignInCancelResponse {
            state: if self.finishing {
                SignInState::Done
            } else {
                self.shown.state
            },
        }
    }

    /// Set the state and wake whoever waits for it.
    fn set(&mut self, state: SignInState, problem: Option<Problem>) {
        if self.shown.state == state && self.shown.problem == problem {
            return;
        }
        self.shown.state = state;
        self.shown.problem = problem;
        if state.ended() {
            self.ended = Some(Instant::now());
            // The link works no more.
            self.shown.url = None;
        }
        self.shown.version += 1;
        self.version.send_replace(self.shown.version);
    }

    fn subject(&self) -> Subject {
        Subject {
            account: Some(self.shown.account.clone()),
            login_id: Some(self.shown.login_id.clone()),
            state: Some(self.shown.state),
        }
    }
}

/// tmux's side of an account before a sign-in of it, to tell what the
/// sign-in changed there.
#[derive(Default)]
struct Before {
    /// `None` for an account made for it.
    account: Option<TmuxAccount>,
    /// The default account, whose sign-in runs on ~/.claude: it lands on
    /// whoever signs in there. Any other account's runs in its own folder.
    default: String,
    last_switch: Option<Value>,
    /// When the default account had last changed (tmux's `global_history`).
    changed_at_ms: u64,
    /// When the sign-in began, by tmux's clock: a switch before it is no
    /// part of it. 0 when not known yet.
    began_ms: u64,
}

fn at_ms(change: &Value) -> u64 {
    change["at_ms"].as_u64().unwrap_or_default()
}

/// Whether two of tmux's `last_switch` are the same switch: tmux changes one
/// after the fact (a choice of the same account clears its `back_at_ms`, a
/// late listing sets `sessions_error`).
fn same_switch(one: Option<&Value>, other: Option<&Value>) -> bool {
    match (one, other) {
        (None, None) => true,
        (Some(one), Some(other)) => one["at_ms"] == other["at_ms"] && one["to"] == other["to"],
        _ => false,
    }
}

impl Before {
    fn of(snapshot: &Snapshot, account: &str) -> Self {
        Self {
            account: snapshot.account(account).cloned(),
            default: snapshot.global.clone(),
            last_switch: snapshot.last_switch.clone(),
            changed_at_ms: snapshot.global_history.last().map_or(0, at_ms),
            began_ms: 0,
        }
    }

    /// Its sign-in began when the link that expires at `expires_at_ms` was
    /// made.
    fn began(self, expires_at_ms: u64) -> Self {
        Self {
            began_ms: expires_at_ms.saturating_sub(LINK_MS),
            ..self
        }
    }

    /// The same for a sign-in only seen now, which began a while ago: what
    /// tmux changed since is no part of it.
    fn of_earlier(snapshot: &Snapshot, login: &TmuxLogin) -> Self {
        let began = login.expires_at_ms.saturating_sub(LINK_MS);
        let earlier = |change: &&Value| at_ms(change) <= began;
        let last_switch = snapshot.last_switch.as_ref().filter(earlier).cloned();
        let default = snapshot.global_history.iter().rfind(earlier);
        let of_now = Self::of(snapshot, &login.account);
        Self {
            default: default
                .and_then(|change| change["account"].as_str())
                .map_or(of_now.default, str::to_string),
            changed_at_ms: default.map_or(0, at_ms),
            last_switch,
            account: of_now.account,
            began_ms: began,
        }
    }

    /// The account a sign-in of `account` landed on, when tmux's accounts
    /// show that one landed. `None` proves nothing: the same person signed
    /// in again looks the same.
    fn landed(&self, account: &str, now: &Snapshot) -> Option<String> {
        self.became_default(account, now).or_else(|| {
            let after = now.account(account).filter(|after| after.signed_in)?;
            let gained = self.account.as_ref().is_none_or(|before| {
                let other = |before: &Option<String>, after: &Option<String>| {
                    before.is_some() && after.is_some() && before != after
                };
                !before.signed_in
                    || (before.sign_in_refused && !after.sign_in_refused)
                    || other(&before.email, &after.email)
                    || other(&before.organization, &after.organization)
            });
            gained.then(|| account.to_string())
        })
    }

    /// The account a finished sign-in of `account` is in; `None` when
    /// nothing tells, as after another change of the default account.
    fn holder(&self, account: &str, now: Option<&Snapshot>) -> Option<String> {
        let now = now?;
        if let Some(landed) = self.became_default(account, now) {
            return Some(landed);
        }
        let since = now.global_history.iter();
        let since: Vec<&Value> = since
            .filter(|change| at_ms(change) > self.changed_at_ms)
            .collect();
        if !self.default.is_empty() && self.default != account {
            // In its own folder, unless it was made the default before tmux
            // placed the sign-in, which tmux does under its own gate: then
            // it was on ~/.claude, and whoever signed in there has it.
            let made_default =
                now.global == account || since.iter().any(|change| change["account"] == account);
            return (!made_default).then(|| account.to_string());
        }
        let last = now.last_switch.as_ref();
        // The default one still, or until somebody chose another.
        let stayed = same_switch(last, self.last_switch.as_ref())
            || (last.is_some_and(|last| last["from"] == account) && since.len() < 2);
        stayed.then(|| account.to_string())
    }

    /// The account that a sign-in on ~/.claude as another one made the
    /// default (tmux's `login` and `login_new` switches).
    fn became_default(&self, account: &str, now: &Snapshot) -> Option<String> {
        let since_began = |last: &&Value| at_ms(last) > self.began_ms;
        let last = now.last_switch.as_ref().filter(since_began)?;
        let by_sign_in = matches!(last["reason"].as_str(), Some("login" | "login_new"));
        let new = !same_switch(self.last_switch.as_ref(), Some(last));
        (by_sign_in && last["from"] == account && new)
            .then(|| last["to"].as_str().map(str::to_string))?
    }
}

/// The sign-ins and the provisional accounts, in memory.
#[derive(Default)]
pub(super) struct Book {
    sign_ins: BTreeMap<String, Tracked>,
    provisional: BTreeMap<String, Provisional>,
    gates: BTreeMap<Gate, Arc<RwLock<()>>>,
    marks: BTreeMap<Mark, u32>,
}

/// What is under way, by the sign-in or the account it is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    /// Another sign-in of this account is starting: tmux ends the one
    /// before it, and what it lists of the new one is known in a moment.
    Starting(String),
    /// A code passed on for this sign-in is not answered yet.
    Checking(String),
    /// The person is cancelling this sign-in: whatever ends it now is that.
    Cancelling(String),
}

/// A [`Mark`] that stands until this is dropped, however its work ends.
struct Marked {
    hub: Hub,
    mark: Mark,
}

impl Marked {
    fn new(hub: &Hub, mark: Mark) -> Self {
        let hub = hub.clone();
        *hub.book().marks.entry(mark.clone()).or_insert(0) += 1;
        Self { hub, mark }
    }
}

impl Drop for Marked {
    fn drop(&mut self) {
        {
            let mut book = self.hub.book();
            if let Some(count) = book.marks.get_mut(&self.mark) {
                *count -= 1;
                if *count == 0 {
                    book.marks.remove(&self.mark);
                }
            }
        }
        self.hub.0.settled.notify_waiters();
    }
}

/// Wait until nothing stands under `mark`; `false` when something still does
/// at `deadline`.
async fn unmarked(hub: &Hub, mark: Mark, deadline: Instant) -> bool {
    loop {
        // Told of what ends from here on, also before it is waited for.
        let mut settled = std::pin::pin!(hub.0.settled.notified());
        settled.as_mut().enable();
        if !hub.book().marked(mark.clone()) {
            return true;
        }
        if tokio::time::timeout_at(deadline.into(), settled)
            .await
            .is_err()
        {
            return false;
        }
    }
}

/// An account made for a sign-in that isn't done.
struct Provisional {
    made: Instant,
    /// Its latest removal: an earlier one stands down.
    removal: u64,
    /// Until then a Claude Code being stopped may still save a sign-in
    /// there: tmux's list doesn't tell before.
    settles: Option<Instant>,
}

/// What must not run at the same time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Gate {
    /// The starts with one `client_ref`: the second answers the first
    /// one's sign-in.
    ClientRef(String),
    /// The removal of a provisional account, and the starts on it.
    Account(String),
}

/// A gate held, and forgotten with its last holder.
struct Held {
    hub: Hub,
    gate: Gate,
    guard: Option<Box<dyn Send>>,
}

impl Held {
    /// At the gate, not through it yet: whoever gives up waiting leaves no
    /// gate behind either.
    fn at(hub: &Hub, gate: Gate) -> (Self, Arc<RwLock<()>>) {
        let hub = hub.clone();
        let lock = hub.book().gates.entry(gate.clone()).or_default().clone();
        let held = Self {
            hub,
            gate,
            guard: None,
        };
        (held, lock)
    }

    async fn alone(hub: &Hub, gate: Gate) -> Self {
        let (mut held, lock) = Self::at(hub, gate);
        held.guard = Some(Box::new(lock.write_owned().await));
        held
    }

    /// Beside the others that share it.
    async fn shared(hub: &Hub, gate: Gate) -> Self {
        let (mut held, lock) = Self::at(hub, gate);
        held.guard = Some(Box::new(lock.read_owned().await));
        held
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.guard = None;
        let mut book = self.hub.book();
        let lock = book.gates.get(&self.gate);
        if lock.is_some_and(|lock| Arc::strong_count(lock) == 1) {
            book.gates.remove(&self.gate);
        }
    }
}

impl Book {
    fn purge(&mut self, kept: Duration) {
        self.sign_ins
            .retain(|_, tracked| tracked.ended.is_none_or(|ended| ended.elapsed() < kept));
    }

    fn marked(&self, mark: Mark) -> bool {
        self.marks.contains_key(&mark)
    }

    /// Whether the person is ending this sign-in, by a cancel or by
    /// starting another in its place.
    fn being_ended(&self, login_id: &str) -> bool {
        self.marked(Mark::Cancelling(login_id.to_string()))
            || self
                .sign_ins
                .get(login_id)
                .is_some_and(|of| self.marked(Mark::Starting(of.shown.account.clone())))
    }

    fn live_on(&self, account: &str) -> bool {
        self.sign_ins
            .values()
            .any(|tracked| tracked.live() && tracked.shown.account == account)
    }

    /// The sign-in `client_ref` started, for as long as it is told: under
    /// way, or over a moment ago. With another `account` than its start named,
    /// the ref isn't that sign-in's to have.
    fn started_by(
        &self,
        client_ref: &str,
        account: Option<&str>,
    ) -> Result<Option<SignIn>, HarnessError> {
        let mut told = self.sign_ins.values();
        let tracked = told.find(|tracked| tracked.client_ref.as_deref() == Some(client_ref));
        let Some(tracked) = tracked else {
            return Ok(None);
        };
        let same = match account {
            None => tracked.asked.is_none(),
            Some(account) => {
                tracked.asked.as_deref() == Some(account) || tracked.shown.account == account
            }
        };
        if same {
            return Ok(Some(tracked.shown.clone()));
        }
        Err(invalid_input(
            "This client_ref is another sign-in's: a new sign-in needs its own.",
        ))
    }

    /// tmux is stopping a Claude Code that signed `account` in.
    fn stopping(&mut self, account: &str, timings: &Timings, checking: bool) {
        let within = if checking {
            timings.check_grace
        } else {
            timings.stop_grace
        };
        if let Some(provisional) = self.provisional.get_mut(account) {
            let settles = Instant::now() + within;
            provisional.settles = provisional.settles.max(Some(settles));
        }
    }

    /// The family's sign-ins as `list` shows them: the facade's, then the
    /// ones only tmux knows.
    pub fn summaries(&self, snapshot: &Snapshot) -> Vec<SignInSummary> {
        let known = self.sign_ins.values().map(|tracked| SignInSummary {
            login_id: tracked.shown.login_id.clone(),
            account: tracked.shown.account.clone(),
            shape: tracked.shown.shape,
            state: tracked.shown.state,
            expires_at_ms: tracked.shown.expires_at_ms,
        });
        let others = snapshot
            .logins
            .iter()
            .filter(|login| !self.sign_ins.contains_key(&login.login_id))
            .map(tmux::summary);
        known.chain(others).collect()
    }
}

/// A problem tmux's error code names, and how to go on after it.
fn problem(code: &str, message: impl Into<String>) -> Problem {
    Problem {
        code: code.to_string(),
        message: message.into(),
        retry: if code == "invalid_code" {
            RetryHint::Input
        } else {
            RetryHint::NewLink
        },
    }
}

fn gone(message: &str) -> HarnessError {
    refused("gone", message)
}

fn cancelled() -> HarnessError {
    gone("The sign-in was cancelled.")
}

fn no_such_sign_in() -> HarnessError {
    gone("This sign-in is over: start it again.")
}

/// A refused value as the client reads it: tmux's code, and `retry` saying
/// how to go on (contract §2.3).
fn refused_value(problem: &Problem) -> HarnessError {
    HarnessError::rejected(
        &problem.code,
        problem.message.clone(),
        json!({ "retry": problem.retry }),
    )
}

async fn tmux_list(deps: &Deps) -> Result<Snapshot, HarnessError> {
    let value = ask(deps, tmux::LIST_ID, json!({}), OWNER_MS).await?;
    super::parse(tmux::LIST_ID, value)
}

/// Ask tmux, and bring the sign-ins up to its answer.
pub(super) async fn look(deps: &Deps) -> Result<Snapshot, HarnessError> {
    let asked = Instant::now();
    let snapshot = tmux_list(deps).await?;
    follow_tmux(deps, &snapshot, Some(asked));
    Ok(snapshot)
}

// ── start ──

pub(super) async fn start(
    deps: &Deps,
    request: SignInStartRequest,
) -> Result<SignIn, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "sign in").await? {
        return owners::pass(deps, &owned, "sign_in::start", &request, START_MS).await;
    }
    if request.shape.is_some_and(|shape| shape != Shape::PasteCode) {
        return Err(refused(
            "not_supported",
            "Claude Code signs in with the code its page shows (paste_code).",
        ));
    }
    let given = |field: &Option<String>| {
        field
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let client_ref = given(&request.client_ref);
    let account = given(&request.account);
    if account.is_none() && client_ref.is_none() {
        return Err(invalid_input(
            "A new account's sign-in needs a `client_ref`: starting it twice then makes one account.",
        ));
    }
    let _one = match &client_ref {
        Some(client_ref) => {
            Some(Held::alone(&deps.accounts_facade, Gate::ClientRef(client_ref.clone())).await)
        }
        None => None,
    };
    // Its removal, when it is a provisional one, waits for this start.
    let _kept = match &account {
        Some(account) => {
            Some(Held::shared(&deps.accounts_facade, Gate::Account(account.clone())).await)
        }
        None => None,
    };
    start_one(deps, &request, account, client_ref).await
}

async fn start_one(
    deps: &Deps,
    request: &SignInStartRequest,
    account: Option<String>,
    client_ref: Option<String>,
) -> Result<SignIn, HarnessError> {
    let snapshot = look(deps).await?;
    if let Some(client_ref) = &client_ref {
        let mut book = deps.accounts_facade.book();
        book.purge(deps.accounts_facade.timings().ended_kept);
        if let Some(told) = book.started_by(client_ref, account.as_deref())? {
            return Ok(told);
        }
    }
    let asked = account.clone();
    let made = account.is_none();
    let account = match account {
        Some(account) if snapshot.account(&account).is_none() => {
            return Err(unknown_account(&account));
        }
        Some(account) => account,
        None => make_account(deps, request, &snapshot).await?,
    };
    let before = Before::of(&snapshot, &account);
    let browser = request.browser.unwrap_or_default();
    let payload = json!({ "account": account, "browser": browser });
    // tmux ends the one it replaces first, then answers in seconds.
    let starting = Marked::new(&deps.accounts_facade, Mark::Starting(account.clone()));
    let started = ask(deps, tmux::LOGIN_START_ID, payload, START_MS)
        .await
        .and_then(|value| super::parse::<LoginStarted>(tmux::LOGIN_START_ID, value));
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            drop(starting);
            if made {
                forsake(deps, &account).await;
            }
            return Err(error);
        }
    };
    let mut told = Vec::new();
    let shown = {
        let mut book = deps.accounts_facade.book();
        // The one it replaces (contract §1.5).
        let mut replaced = None;
        for tracked in book.sign_ins.values_mut() {
            if tracked.open()
                && tracked.shown.account == account
                && tracked.shown.login_id != started.login_id
            {
                let checking = tracked.shown.state == SignInState::Checking;
                replaced = replaced.max(Some(checking));
                tracked.set(SignInState::Cancelled, None);
                told.push(tracked.subject());
            }
        }
        if let Some(checking) = replaced {
            book.stopping(&account, deps.accounts_facade.timings(), checking);
        }
        let shown = SignIn {
            login_id: started.login_id.clone(),
            harness: tmux::CLAUDE_CODE.into(),
            // Provisional still when its first sign-in failed a moment ago
            // and this is the new link.
            new: book.provisional.contains_key(&account),
            account: account.clone(),
            shape: Shape::PasteCode,
            state: SignInState::Waiting,
            version: 1,
            expires_at_ms: started.expires_at_ms,
            url: Some(started.url),
            user_code: None,
            interval_s: None,
            browser: Some(browser),
            browser_url: None,
            email: started.email,
            choices: None,
            terminal: None,
            problem: None,
            result: None,
        };
        // Nobody took it up before ([`Mark::Starting`]).
        let mut tracked = Tracked::new(shown, before.began(started.expires_at_ms));
        tracked.client_ref = client_ref;
        tracked.asked = asked;
        tracked.make_default = request.make_default.unwrap_or(false);
        let login_id = started.login_id.clone();
        let tracked = book.sign_ins.entry(login_id).insert_entry(tracked);
        let tracked = tracked.get();
        told.push(tracked.subject());
        tracked.shown.clone()
    };
    drop(starting);
    for subject in told {
        changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    }
    watch_end(deps, &started.login_id);
    Ok(SignIn {
        browser_url: started.browser_url,
        ..shown
    })
}

/// Make the new account its sign-in is for, provisional until it is done.
async fn make_account(
    deps: &Deps,
    request: &SignInStartRequest,
    snapshot: &Snapshot,
) -> Result<String, HarnessError> {
    if !snapshot.available {
        return Err(refused(
            "failed",
            "Claude Code is not installed on the engine's computer.",
        ));
    }
    let named = request
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let color = request
        .color
        .as_deref()
        .map(str::trim)
        .filter(|color| !color.is_empty());
    // One at a time: two new accounts at once would take the same name.
    let _adding = deps.accounts_facade.0.adding.lock().await;
    let fresh = tmux_list(deps).await?;
    let name = named.map_or_else(|| next_name(&fresh), str::to_string);
    let color = color.map_or_else(|| next_color(&fresh), str::to_string);
    let payload = json!({ "name": name, "color": color });
    // Without tmux's answer the account may be there all the same. It stays:
    // one with this name may be another client's (D280).
    let maybe_made = "The new account may be in the list all the same, signed out: look there \
                      before you try again.";
    match calls::call(&deps.iii, tmux::ADD_ID, payload, OWNER_MS).await {
        Ok(value) => match value["account"]["id"].as_str() {
            Some(id) => {
                let mut book = deps.accounts_facade.book();
                let provisional = Provisional {
                    made: Instant::now(),
                    removal: 0,
                    settles: None,
                };
                book.provisional.insert(id.to_string(), provisional);
                Ok(id.to_string())
            }
            None => Err(refused(
                "failed",
                format!(
                    "The tmux worker answered {} in a shape this harness can't read. {maybe_made}",
                    tmux::ADD_ID
                ),
            )),
        },
        Err(CallError::Timeout | CallError::Bus(_)) => Err(owner_unavailable(format!(
            "The tmux worker did not answer {}. {maybe_made}",
            tmux::ADD_ID
        ))),
        Err(error) => Err(owner_failed(deps, tmux::ADD_ID, error).await),
    }
}

/// "Account <n>": the next number no account has.
fn next_name(snapshot: &Snapshot) -> String {
    let taken = |name: &str| {
        snapshot
            .accounts
            .iter()
            .any(|account| account.name.eq_ignore_ascii_case(name))
    };
    (snapshot.accounts.len() + 1..)
        .map(|n| format!("Account {n}"))
        .find(|name| !taken(name))
        .expect("an endless range")
}

/// The first colour the fewest accounts have.
fn next_color(snapshot: &Snapshot) -> String {
    let used = |color: &str| {
        snapshot
            .accounts
            .iter()
            .filter(|account| account.color == color)
            .count()
    };
    COLORS
        .into_iter()
        .min_by_key(|color| used(color))
        .unwrap_or(COLORS[0])
        .to_string()
}

/// A new account whose sign-in could not start: stop whatever sign-in tmux
/// may still have started for it, then remove it.
async fn forsake(deps: &Deps, account: &str) {
    if let Ok(snapshot) = tmux_list(deps).await {
        for login in snapshot
            .logins
            .iter()
            .filter(|login| login.account == account)
        {
            let payload = json!({ "login_id": login.login_id });
            let _ = calls::call(&deps.iii, tmux::LOGIN_CANCEL_ID, payload, OWNER_MS).await;
        }
    }
    let timings = deps.accounts_facade.timings();
    deps.accounts_facade
        .book()
        .stopping(account, timings, false);
    remove_later(deps, account, Duration::ZERO);
}

// ── following ──

/// Bring the sign-ins up to what tmux says of them. Only an answer of
/// tmux's to a question asked (`asked`) after a sign-in started proves it
/// over by not listing it; tmux's feed (`None`) may show what was before.
/// Whether one under way is missing without that proof.
pub(super) fn follow_tmux(deps: &Deps, snapshot: &Snapshot, asked: Option<Instant>) -> bool {
    let mut missing = false;
    let mut told = Vec::new();
    let mut ended = Vec::new();
    let mut done = Vec::new();
    let mut somewhere = Vec::new();
    let mut taken_up = Vec::new();
    {
        let mut book = deps.accounts_facade.book();
        book.purge(deps.accounts_facade.timings().ended_kept);
        // Removed by someone else: another account may get its id.
        book.provisional.retain(|id, provisional| {
            asked.is_none_or(|asked| asked < provisional.made) || snapshot.account(id).is_some()
        });
        for login in &snapshot.logins {
            if !book.sign_ins.contains_key(&login.login_id)
                && !tmux::sign_in_state(&login.state).ended()
                // One started from here says who started it, and what for.
                && !book.marked(Mark::Starting(login.account.clone()))
            {
                let new = book.provisional.contains_key(&login.account);
                book.sign_ins
                    .insert(login.login_id.clone(), adopted(snapshot, login, new));
                taken_up.push(login.login_id.clone());
            }
        }
        let Book {
            sign_ins, marks, ..
        } = &mut *book;
        for tracked in sign_ins.values_mut() {
            if !tracked.open() {
                continue;
            }
            let login_id = tracked.shown.login_id.clone();
            let checking = marks.contains_key(&Mark::Checking(login_id.clone()));
            let cancelling = marks.contains_key(&Mark::Cancelling(login_id));
            let replaced = marks.contains_key(&Mark::Starting(tracked.shown.account.clone()));
            let (state, why) = match snapshot.login(&tracked.shown.login_id) {
                // Its code's answer says so.
                Some(login) if login.unplaced() && checking => continue,
                Some(login) if login.unplaced() => {
                    tracked.take_on(cancelling);
                    somewhere.push(tracked.shown.login_id.clone());
                    continue;
                }
                Some(login) => told_by(login),
                // Its code's answer, or its cancel, says how it ended.
                None if checking || cancelling || replaced || tracked.given_up => continue,
                None if asked.is_none_or(|asked| asked < tracked.started) => {
                    missing = true;
                    continue;
                }
                None => (
                    SignInState::Failed,
                    Some(problem("gone", "The sign-in was stopped: start it again.")),
                ),
            };
            match state {
                // Only the code's answer names the account it landed on.
                SignInState::Done if checking => continue,
                SignInState::Done => {
                    tracked.take_on(cancelling);
                    done.push(tracked.shown.login_id.clone());
                    continue;
                }
                // The code passed on from here is on its way to tmux.
                SignInState::Waiting if checking => continue,
                // Still waiting after a value it could not read: that
                // problem stands until the next one.
                SignInState::Waiting if tracked.shown.state == SignInState::Waiting => continue,
                _ => {}
            }
            let before = tracked.shown.version;
            tracked.set(state, why);
            if tracked.shown.version != before {
                told.push(tracked.subject());
            }
            if state.ended() {
                ended.push(tracked.shown.account.clone());
            }
        }
    }
    for login_id in taken_up {
        watch_end(deps, &login_id);
    }
    for subject in told {
        changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    }
    for account in ended {
        ended_without_account(deps, &account);
    }
    for login_id in somewhere {
        signed_in_somewhere(deps, &login_id);
    }
    for login_id in done {
        let deps = deps.clone();
        let deadline = Instant::now() + SWITCH_IN_SIGN_IN;
        tokio::spawn(async move { complete(&deps, &login_id, None, deadline).await });
    }
    missing
}

fn told_by(login: &TmuxLogin) -> (SignInState, Option<Problem>) {
    let state = tmux::sign_in_state(&login.state);
    let why = match (state, &login.error) {
        (SignInState::Failed | SignInState::Expired, Some(error)) => {
            Some(problem(&error.code, error.message.clone()))
        }
        (SignInState::Expired, None) => Some(problem("expired", "The sign-in link expired.")),
        (SignInState::Failed, None) => Some(problem("failed", "The sign-in failed.")),
        _ => None,
    };
    (state, why)
}

/// A sign-in started before this harness did, or by a client that calls
/// tmux itself.
fn adopted(snapshot: &Snapshot, login: &TmuxLogin, new: bool) -> Tracked {
    let (state, why) = told_by(login);
    let over = state.ended();
    // `done` is told once its account is read ([`finish`]), and one tmux
    // can't place at the next look ([`follow_tmux`]).
    let state = if state == SignInState::Done || login.unplaced() {
        SignInState::Checking
    } else {
        state
    };
    let shown = SignIn {
        login_id: login.login_id.clone(),
        harness: tmux::CLAUDE_CODE.into(),
        account: login.account.clone(),
        new,
        shape: Shape::PasteCode,
        state,
        version: 1,
        expires_at_ms: login.expires_at_ms,
        url: (!over && !login.url.is_empty()).then(|| login.url.clone()),
        user_code: None,
        interval_s: None,
        browser: match login.browser.as_deref() {
            Some("host") => Some(Browser::Host),
            Some(_) => Some(Browser::None),
            None => None,
        },
        browser_url: None,
        email: login.email.clone(),
        choices: None,
        terminal: None,
        problem: why.filter(|_| !login.unplaced()),
        result: None,
    };
    let before = if over {
        Before::of_earlier(snapshot, login)
    } else {
        Before::of(snapshot, &login.account).began(login.expires_at_ms)
    };
    let mut tracked = Tracked::new(shown, before);
    tracked.ended = state.ended().then(Instant::now);
    tracked
}

/// See a sign-in to its end when nobody asks about it: one finished in the
/// browser of the engine's computer is completed while tmux still lists it,
/// and the account made for one that isn't goes once its link is over.
fn watch_end(deps: &Deps, login_id: &str) {
    let (expires_at_ms, mut version) = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        if std::mem::replace(&mut tracked.watched, true) {
            return;
        }
        (tracked.shown.expires_at_ms, tracked.version.subscribe())
    };
    let (deps, login_id) = (deps.clone(), login_id.to_string());
    tokio::spawn(async move {
        let mut late = 0;
        while late < LOST_AFTER {
            let _ = tokio::time::timeout(deps.accounts_facade.timings().watch_poll, async {
                while !over(&deps, &login_id) && version.changed().await.is_ok() {}
            })
            .await;
            if over(&deps, &login_id) {
                return;
            }
            if let Err(error) = look(&deps).await {
                tracing::debug!(%error, "a sign-in under way could not be read; asked again later");
            }
            if now_ms() >= expires_at_ms {
                late += 1;
            }
        }
        let why = problem("gone", "The tmux worker lost this sign-in: start it again.");
        value_refused(&deps, &login_id, &why);
    });
}

fn over(deps: &Deps, login_id: &str) -> bool {
    deps.accounts_facade
        .book()
        .sign_ins
        .get(login_id)
        .is_none_or(|tracked| !tracked.live())
}

// ── ending ──

/// Take the completing of a sign-in on: once per sign-in.
fn claim(deps: &Deps, login_id: &str) -> bool {
    let mut book = deps.accounts_facade.book();
    let cancelling = book.marked(Mark::Cancelling(login_id.to_string()));
    let tracked = book.sign_ins.get_mut(login_id);
    let Some(tracked) = tracked.filter(|tracked| tracked.open()) else {
        return false;
    };
    tracked.take_on(cancelling);
    true
}

/// [`complete`] to its end, even when nobody waits for it any more.
async fn see_completed(
    deps: &Deps,
    login_id: &str,
    landed: Option<TmuxAccount>,
    deadline: Instant,
) {
    let (deps, login_id) = (deps.clone(), login_id.to_string());
    let done = tokio::spawn(async move { complete(&deps, &login_id, landed, deadline).await });
    if let Err(error) = done.await {
        tracing::error!(%error, "a finished sign-in could not be completed");
    }
}

/// tmux has the sign-in, and the caller its completing (`finishing`): read
/// the account, make it the default when asked, then answer `done`, all by
/// `deadline`. `landed` is the account as tmux answered it, when it did.
async fn complete(deps: &Deps, login_id: &str, landed: Option<TmuxAccount>, deadline: Instant) {
    let (account, make_default) = {
        let book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get(login_id) else {
            return;
        };
        (tracked.shown.account.clone(), tracked.make_default)
    };
    let snapshot = read_landed(deps, deadline).await;
    // tmux signed somebody in, and can't tell on which account: nothing
    // else tells better.
    let listed = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.login(login_id));
    if landed.is_none() && listed.is_some_and(TmuxLogin::unplaced) {
        return signed_in_somewhere(deps, login_id);
    }
    // A sign-in on ~/.claude to another account lands on that one (G6).
    let (default_before, holder) = {
        let book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get(login_id) else {
            return;
        };
        let holder = tracked.before.holder(&account, snapshot.as_ref());
        (tracked.before.default.clone(), holder)
    };
    let was_default = default_before == account;
    // Where tmux placed it (W2 on), before what the switches since tell.
    let listed = listed.and_then(|login| login.landed_on.clone());
    let landed_id = landed.as_ref().map(|landed| landed.id.clone());
    let Some(id) = landed_id.or(listed).or(holder) else {
        return signed_in_somewhere(deps, login_id);
    };
    let created = {
        let mut book = deps.accounts_facade.book();
        book.provisional.remove(&id).is_some()
    };
    if id != account {
        ended_without_account(deps, &account);
    }
    // What tmux says, or said last: the default account's sign-in leaves it,
    // or the one it landed on, the default.
    let mut default = match &snapshot {
        Some(snapshot) => snapshot.global == id,
        None => default_before == id,
    };
    let mut why = None;
    if make_default && !default {
        // Another one now is a newer choice.
        if was_default && snapshot.is_some() {
            why = Some("another one was made the default meanwhile.".to_string());
        } else {
            match switch_by(deps, &id, deadline).await {
                Switched::Made => default = true,
                Switched::Open => {}
                Switched::Refused(words) => why = Some(words),
            }
        }
    }
    let why = why.map(|words| Problem {
        code: "default_unchanged".into(),
        message: format!("Signed in, but it isn't the default account: {words}"),
        retry: RetryHint::None,
    });
    let read = snapshot
        .and_then(|snapshot| snapshot.account(&id).cloned())
        .or(landed)
        .unwrap_or_default();
    let subject = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        tracked.shown.result = Some(SignInResult {
            name: Some(read.name)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| id.clone()),
            account: id,
            created,
            default,
            email: read.email,
            organization: read.organization,
            plan: read.plan,
        });
        tracked.set(SignInState::Done, why);
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
}

/// A sign-in is done, and nothing tells any more which account has it:
/// `done` with no `result`, and no account made the default (D321).
fn signed_in_somewhere(deps: &Deps, login_id: &str) {
    let subject = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        let message = "Signed in, but which account has the sign-in can't be told (the accounts \
                       changed meanwhile): look for it in the list.";
        let why = Problem {
            retry: RetryHint::None,
            ..problem("unreadable", message)
        };
        tracked.set(SignInState::Done, Some(why));
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
}

/// tmux's accounts after a sign-in: asked again when it doesn't answer, as
/// `done` tells the account and whether it is the default one.
async fn read_landed(deps: &Deps, deadline: Instant) -> Option<Snapshot> {
    for _ in 0..READ_TRIES {
        match tokio::time::timeout_at(deadline.into(), tmux_list(deps)).await {
            Ok(Ok(snapshot)) => return Some(snapshot),
            Ok(Err(error)) => {
                tracing::debug!(%error, "signed in, but the account could not be read");
            }
            Err(_) => break,
        }
        tokio::time::sleep(deps.accounts_facade.timings().status_poll).await;
    }
    tracing::warn!("signed in; the account is told as its sign-in left it");
    None
}

/// What came of making an account the default.
enum Switched {
    Made,
    /// It waits, goes on in tmux, or tmux went away: the list and the event
    /// tell how it ends.
    Open,
    /// Why another account stays the default.
    Refused(String),
}

/// Make `account` the default by `deadline`.
async fn switch_by(deps: &Deps, account: &str, deadline: Instant) -> Switched {
    let switch = {
        let (deps, account) = (deps.clone(), account.to_string());
        tokio::spawn(async move {
            let payload = json!({ "account": account });
            let answer = ask(&deps, tmux::GLOBAL_ID, payload, SWITCH_MS).await?;
            let default = handlers::default_after(&deps, &answer).await?;
            Ok::<_, HarnessError>((default, answer["state"] == "waiting"))
        })
    };
    match tokio::time::timeout_at(deadline.into(), switch).await {
        Ok(Ok(Ok((default, _)))) if default == account => Switched::Made,
        Ok(Ok(Ok((_, false)))) => Switched::Refused("tmux kept the one there was.".into()),
        Ok(Ok(Err(error))) => {
            tracing::info!(%account, %error, "signed in, but not the default account");
            match handlers::told(&error) {
                (code, _) if code == "owner_unavailable" => Switched::Open,
                (_, words) => Switched::Refused(words),
            }
        }
        _ => Switched::Open,
    }
}

/// A sign-in of `account` ended without signing it in: when the account was
/// made for it, it goes, unless another sign-in of it starts before
/// ("Get a new link").
fn ended_without_account(deps: &Deps, account: &str) {
    if deps
        .accounts_facade
        .book()
        .provisional
        .contains_key(account)
    {
        remove_later(deps, account, deps.accounts_facade.timings().ended_kept);
    }
}

/// The person removed `account`: what comes to have its id isn't ours.
pub(super) fn forget_made(deps: &Deps, account: &str) {
    deps.accounts_facade.book().provisional.remove(account);
}

/// What one try at removing a provisional account came to.
enum Removal {
    /// It is gone, or no longer to be removed.
    Settled,
    /// tmux refused for now, or did not answer.
    Again,
}

/// Remove a provisional account `after` a while, and not before its Claude
/// Code is gone, then after each of `removal_retries` while tmux's guards
/// refuse or its list can't be read. Then it stays, `signed_out`, for the
/// person to remove (D108).
fn remove_later(deps: &Deps, account: &str, after: Duration) {
    let (turn, after) = {
        let mut book = deps.accounts_facade.book();
        let Some(provisional) = book.provisional.get_mut(account) else {
            return;
        };
        provisional.removal += 1;
        let settles = provisional.settles.unwrap_or_else(Instant::now);
        let settled = settles.saturating_duration_since(Instant::now());
        (provisional.removal, after.max(settled))
    };
    let (deps, account) = (deps.clone(), account.to_string());
    tokio::spawn(async move {
        let retries = deps.accounts_facade.timings().removal_retries.clone();
        for wait in std::iter::once(after).chain(retries) {
            tokio::time::sleep(wait).await;
            match remove_provisional(&deps, &account, turn).await {
                Removal::Settled => return,
                Removal::Again => {}
            }
        }
        deps.accounts_facade.book().provisional.remove(&account);
        tracing::info!(%account, "the account of a sign-in that ended could not be removed; it stays signed out");
    });
}

async fn remove_provisional(deps: &Deps, account: &str, turn: u64) -> Removal {
    // A new link on its way ("Get a new link") keeps the account, if it
    // comes.
    let _alone = Held::alone(&deps.accounts_facade, Gate::Account(account.to_string())).await;
    let stands = |deps: &Deps| {
        let book = deps.accounts_facade.book();
        let latest = book.provisional.get(account);
        latest.is_some_and(|latest| latest.removal == turn) && !book.live_on(account)
    };
    if !stands(deps) {
        return Removal::Settled;
    }
    // Only a tmux that keeps an account holding a sign-in (`only_if_signed_out`)
    // removes one by itself: with an older one, a sign-in that lands after
    // the look below would go with it.
    match super::takes(deps, tmux::REMOVE_ID, "only_if_signed_out").await {
        Some(true) => {}
        Some(false) => {
            forget_made(deps, account);
            tracing::info!(%account, "tmux can't keep a sign-in on removal; the account stays signed out");
            return Removal::Settled;
        }
        None => return Removal::Again,
    }
    let Ok(reserved) = conversations::reserve(deps, account).await else {
        return Removal::Again;
    };
    // The last thing asked before it goes: nothing that holds a sign-in is
    // removed but by the person, and what can't be read may hold one.
    let Ok(snapshot) = look(deps).await else {
        return Removal::Again;
    };
    if !stands(deps) {
        return Removal::Settled;
    }
    match snapshot.account(account) {
        Some(found) if !found.signed_in && snapshot.global != account => {
            if snapshot.unreadable() {
                return Removal::Again;
            }
        }
        // Gone, signed in after all, or the default account.
        _ => {
            deps.accounts_facade.book().provisional.remove(account);
            return Removal::Settled;
        }
    }
    match handlers::remove_with_files(deps, account, reserved, true).await {
        Ok(_) => {
            forget_made(deps, account);
            Removal::Settled
        }
        // It holds a sign-in after all: the person's now.
        Err(CallError::Refused(object)) if object["code"] == "signed_in" => {
            forget_made(deps, account);
            Removal::Settled
        }
        // `signing_in`, `unreadable`, and tmux's other refusals: again.
        Err(error) => {
            tracing::debug!(%account, ?error, "the account of a sign-in that ended is not removed yet");
            Removal::Again
        }
    }
}

// ── status, input, cancel ──

/// Follow tmux now, then make sure `login_id` is known here. One whose start
/// tmux hasn't answered yet isn't taken up: that says who it is for and
/// whether it makes the default account. It is answered as tmux shows it.
async fn refresh(deps: &Deps, login_id: &str) -> Result<Option<SignIn>, HarnessError> {
    let snapshot = look(deps).await?;
    let mut book = deps.accounts_facade.book();
    if !book.sign_ins.contains_key(login_id)
        && let Some(login) = snapshot.login(login_id)
    {
        let new = book.provisional.contains_key(&login.account);
        let tracked = adopted(&snapshot, login, new);
        if book.marked(Mark::Starting(login.account.clone())) {
            // Whatever `start` tells of it is newer.
            let version = 0;
            return Ok(Some(SignIn {
                version,
                ..tracked.shown
            }));
        }
        // One that ended before anybody here followed it.
        book.sign_ins.insert(login_id.to_string(), tracked);
        drop(book);
        watch_end(deps, login_id);
        follow_tmux(deps, &snapshot, None);
    }
    Ok(None)
}

/// [`refresh`], and wait for the start of a sign-in that isn't answered yet.
async fn started(deps: &Deps, login_id: &str) -> Result<(), HarnessError> {
    let deadline = Instant::now() + Duration::from_millis(OWNER_MS);
    while let Some(starting) = refresh(deps, login_id).await? {
        let mark = Mark::Starting(starting.account);
        if !unmarked(&deps.accounts_facade, mark, deadline).await {
            let busy = "The sign-in is still starting: try again.";
            return Err(HarnessError::rejected(
                "busy",
                busy,
                json!({ "retry": true }),
            ));
        }
    }
    Ok(())
}

fn shown(deps: &Deps, login_id: &str) -> Option<(SignIn, watch::Receiver<u64>)> {
    let mut book = deps.accounts_facade.book();
    book.purge(deps.accounts_facade.timings().ended_kept);
    let tracked = book.sign_ins.get(login_id)?;
    Some((tracked.shown.clone(), tracked.version.subscribe()))
}

pub(super) async fn status(
    deps: &Deps,
    request: SignInStatusRequest,
) -> Result<SignIn, HarnessError> {
    let wait = match request.version {
        Some(_) => request.wait_ms.unwrap_or(0).min(STATUS_WAIT_MAX_MS),
        None => 0,
    };
    if let Served::Owner(owned) = served(deps, &request.harness, "sign in").await? {
        let request = SignInStatusRequest {
            wait_ms: Some(wait),
            ..request
        };
        let timeout = OWNER_MS.max(wait + STATUS_ANSWER_MS);
        return owners::pass(deps, &owned, "sign_in::status", &request, timeout).await;
    }
    let login_id = request.login_id.trim();
    let deadline = Instant::now() + Duration::from_millis(wait);
    loop {
        // What is known here may already be newer than what the client has,
        // and a sign-in that ended changes no more.
        if let Some((sign_in, _)) = shown(deps, login_id)
            && (sign_in.state.ended() || request.version.is_some_and(|v| sign_in.version > v))
        {
            return Ok(sign_in);
        }
        let mut read = refresh(deps, login_id).await;
        let starting = read.as_mut().ok().and_then(Option::take);
        let known = shown(deps, login_id);
        let (sign_in, version) = match (known, starting) {
            (Some((sign_in, version)), _) => (sign_in, Some(version)),
            (None, Some(sign_in)) => (sign_in, None),
            (None, None) => {
                read?;
                return Err(no_such_sign_in());
            }
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if request.version.is_none_or(|v| sign_in.version > v) || left.is_zero() {
            read?;
            return Ok(sign_in);
        }
        let pause = left.min(deps.accounts_facade.timings().status_poll);
        match version {
            Some(mut version) => {
                let _ = tokio::time::timeout(pause, version.changed()).await;
            }
            None => tokio::time::sleep(pause).await,
        }
    }
}

pub(super) async fn input(
    deps: &Deps,
    request: SignInInputRequest,
) -> Result<SignIn, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "sign in").await? {
        return owners::pass(deps, &owned, "sign_in::input", &request, INPUT_MS).await;
    }
    if !matches!(request.input_as, None | Some(InputAs::Code)) {
        return Err(invalid_input(
            "This sign-in takes the code its page shows (`as: \"code\"`).",
        ));
    }
    if request.secret_value.trim().is_empty() {
        return Err(invalid_input(
            "`secret_value` is the code the sign-in page shows.",
        ));
    }
    let login_id = request.login_id.trim();
    if shown(deps, login_id).is_none() {
        started(deps, login_id).await?;
    }
    // Until its answer stands here: a cancel waits for that.
    let checking = Marked::new(&deps.accounts_facade, Mark::Checking(login_id.to_string()));
    let subject = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if !tracked.live() {
            return answer(&tracked.shown);
        }
        if tracked.given_up {
            return Err(cancelled());
        }
        tracked.refused = false;
        tracked.set(SignInState::Checking, None);
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    let began = Instant::now();
    let checked = pass_code(deps, login_id, &request.secret_value).await;
    // `failed` may be a sign-in tmux can't place: its list says which.
    let unplaced = match &checked {
        Err(CallError::Refused(object)) if object["code"] == "failed" => {
            unplaced_in_tmux(deps, login_id).await
        }
        _ => Some(false),
    };
    let claimed = (checked.is_ok() || unplaced == Some(true)) && claim(deps, login_id);
    match (&checked, unplaced) {
        (_, Some(true)) if claimed => signed_in_somewhere(deps, login_id),
        (Err(CallError::Refused(object)), Some(false)) => {
            value_refused(deps, login_id, &refusal_of(object));
        }
        // Unread: still checking, until a look at tmux settles it.
        _ => {}
    }
    drop(checking);
    match checked {
        Err(_) if unplaced != Some(false) => shown(deps, login_id)
            .ok_or_else(no_such_sign_in)
            .and_then(|(sign_in, _)| answer(&sign_in)),
        Ok(value) => {
            let deadline = (began + Duration::from_millis(INPUT_MS))
                .max(Instant::now() + Duration::from_secs(2));
            if claimed {
                see_completed(deps, login_id, landed(&value), deadline).await;
            }
            // Another call, or tmux's feed, may be completing it.
            let (sign_in, mut version) = shown(deps, login_id).ok_or_else(no_such_sign_in)?;
            if sign_in.state.ended() {
                return answer(&sign_in);
            }
            let _ = tokio::time::timeout_at(deadline.into(), version.changed()).await;
            shown(deps, login_id)
                .ok_or_else(no_such_sign_in)
                .and_then(|(sign_in, _)| answer(&sign_in))
        }
        Err(CallError::Refused(object)) => Err(refused_value(&refusal_of(&object))),
        Err(error) => {
            // Whatever became of it, tmux says so on the next look.
            let error = owner_failed(deps, tmux::LOGIN_CODE_ID, error).await;
            if let Err(unread) = refresh(deps, login_id).await {
                tracing::debug!(%unread, "the sign-in could not be read after its code");
            }
            Err(error)
        }
    }
}

/// The code to tmux: as `secret_code`, which iii masks in its traces,
/// unless tmux's schema says it takes `code` only; once more as `code` when
/// a tmux whose schema couldn't be read turns `secret_code` down.
async fn pass_code(deps: &Deps, login_id: &str, code: &str) -> Result<Value, CallError> {
    let send = |field: &str| {
        let mut payload = json!({ "login_id": login_id });
        payload[field] = json!(code);
        calls::call(&deps.iii, tmux::LOGIN_CODE_ID, payload, INPUT_MS)
    };
    match super::takes(deps, tmux::LOGIN_CODE_ID, "secret_code").await {
        Some(true) => send("secret_code").await,
        Some(false) => send("code").await,
        None => match send("secret_code").await {
            Err(error) if calls::refused_shape(&error) => send("code").await,
            checked => checked,
        },
    }
}

/// Whether tmux lists `login_id` as signed in on an account nobody can
/// tell (W2 on); `None` when its list can't be read.
async fn unplaced_in_tmux(deps: &Deps, login_id: &str) -> Option<bool> {
    let snapshot = tmux_list(deps).await.ok()?;
    Some(snapshot.login(login_id).is_some_and(TmuxLogin::unplaced))
}

fn refusal_of(object: &Value) -> Problem {
    let text = |field: &str| object[field].as_str().unwrap_or_default().to_string();
    problem(&text("code"), text("message"))
}

/// The account tmux's `login_code` answers, whatever of it can be read.
fn landed(answer: &Value) -> Option<TmuxAccount> {
    let account = &answer["account"];
    let id = account["id"].as_str()?;
    let read = serde_json::from_value(account.clone());
    Some(read.unwrap_or_else(|_| TmuxAccount {
        id: id.to_string(),
        ..TmuxAccount::default()
    }))
}

/// tmux refused what the person typed: the sign-in waits for another
/// (`invalid_code`) or is over.
fn value_refused(deps: &Deps, login_id: &str, why: &Problem) {
    let state = match why.code.as_str() {
        "invalid_code" => SignInState::Waiting,
        "expired" => SignInState::Expired,
        _ => SignInState::Failed,
    };
    let subject = {
        let mut book = deps.accounts_facade.book();
        let being_ended = book.being_ended(login_id);
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        // `gone` is the cancel's: Claude Code may still save the sign-in.
        tracked.refused = why.code != "gone";
        // The cancel says how it ends.
        if !tracked.open() || being_ended || tracked.given_up {
            return;
        }
        tracked.set(state, Some(why.clone()));
        tracked.subject()
    };
    let account = subject.account.clone().unwrap_or_default();
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    if state.ended() {
        ended_without_account(deps, &account);
    }
}

/// An ended sign-in as `input` answers it: signed in, or why not.
fn answer(sign_in: &SignIn) -> Result<SignIn, HarnessError> {
    match (&sign_in.state, &sign_in.problem) {
        (SignInState::Cancelled, _) => Err(cancelled()),
        (SignInState::Failed | SignInState::Expired, Some(why)) => Err(refused_value(why)),
        _ => Ok(sign_in.clone()),
    }
}

/// Stop a sign-in, and say how it ended. One that finished all the same is
/// `done`: the account has it, but isn't made the default any more. One
/// whose code Claude Code is still checking may yet finish: `checking`, and
/// `status` and the event tell which it was (D281). An account made for the
/// sign-in goes either way, so that one is `cancelled` at once.
pub(super) async fn cancel(
    deps: &Deps,
    request: SignInCancelRequest,
) -> Result<SignInCancelResponse, HarnessError> {
    if let Served::Owner(owned) = served(deps, &request.harness, "sign in").await? {
        return owners::pass(deps, &owned, "sign_in::cancel", &request, OWNER_MS).await;
    }
    let login_id = request.login_id.trim();
    let answered = |deps: &Deps| {
        let mut book = deps.accounts_facade.book();
        book.purge(deps.accounts_facade.timings().ended_kept);
        let tracked = book.sign_ins.get(login_id)?;
        (!tracked.open() || tracked.given_up).then(|| tracked.outcome())
    };
    if let Some(answer) = answered(deps) {
        return Ok(answer);
    }
    // From here on nothing makes it the default account.
    let _cancelling = Marked::new(
        &deps.accounts_facade,
        Mark::Cancelling(login_id.to_string()),
    );
    started(deps, login_id).await?;
    if let Some(answer) = answered(deps) {
        return Ok(answer);
    }
    let Some((sign_in, _)) = shown(deps, login_id) else {
        return Err(no_such_sign_in());
    };
    let payload = json!({ "login_id": login_id });
    ask(deps, tmux::LOGIN_CANCEL_ID, payload, OWNER_MS).await?;
    let checking = sign_in.state == SignInState::Checking;
    let timings = deps.accounts_facade.timings();
    deps.accounts_facade
        .book()
        .stopping(&sign_in.account, timings, checking);
    code_answered(deps, login_id).await;
    if let Some(answer) = answered(deps) {
        return Ok(answer);
    }
    // tmux says nothing of a sign-in it dropped: the account does.
    if landed_all_the_same(deps, login_id).await == Some(true) {
        let deadline = Instant::now() + Duration::from_millis(OWNER_MS);
        see_completed(deps, login_id, None, deadline).await;
    }
    let undecided = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if !tracked.open() {
            return Ok(tracked.outcome());
        }
        tracked.given_up = tracked.shown.state == SignInState::Checking && !tracked.refused;
        tracked.given_up.then(|| tracked.outcome())
    };
    if let Some(answer) = undecided {
        see_given_up(deps, login_id);
        return Ok(answer);
    }
    end_cancelled(deps, login_id);
    answered(deps).ok_or_else(no_such_sign_in)
}

/// The sign-in ended as cancelled, unless it ended otherwise.
fn end_cancelled(deps: &Deps, login_id: &str) {
    let subject = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        if !tracked.open() {
            return;
        }
        tracked.set(SignInState::Cancelled, None);
        tracked.subject()
    };
    let account = subject.account.clone().unwrap_or_default();
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    remove_later(deps, &account, Duration::ZERO);
}

/// Wait for the answer to a code passed on from here, if one is being
/// checked: it says whether tmux took it before the cancel.
async fn code_answered(deps: &Deps, login_id: &str) {
    let deadline = Instant::now() + deps.accounts_facade.timings().code_answer;
    let mark = Mark::Checking(login_id.to_string());
    unmarked(&deps.accounts_facade, mark, deadline).await;
}

/// Whether tmux's accounts show that the sign-in finished; it is then the
/// caller's to complete. `None` when they could not be read.
async fn landed_all_the_same(deps: &Deps, login_id: &str) -> Option<bool> {
    let snapshot = tmux_list(deps).await.ok()?;
    // Signed in on an account tmux can't tell is finished too.
    let unplaced = snapshot.login(login_id).is_some_and(TmuxLogin::unplaced);
    let landed = {
        let book = deps.accounts_facade.book();
        book.sign_ins.get(login_id).is_some_and(|tracked| {
            let landed = tracked.before.landed(&tracked.shown.account, &snapshot);
            landed.is_some()
        })
    };
    Some((landed || unplaced) && claim(deps, login_id))
}

/// Follow a sign-in given up while Claude Code checked its code until it is
/// known how that ended: by the code's late answer (`input`), or by the
/// account, for as long as tmux lets the check go on.
fn see_given_up(deps: &Deps, login_id: &str) {
    let (deps, login_id) = (deps.clone(), login_id.to_string());
    let timings = deps.accounts_facade.timings().clone();
    let deadline = Instant::now() + timings.check_grace;
    tokio::spawn(async move {
        let mut late = 0;
        while late < READ_TRIES {
            tokio::time::sleep(timings.status_poll).await;
            let refused = {
                let book = deps.accounts_facade.book();
                match book.sign_ins.get(&login_id) {
                    Some(tracked) if tracked.open() => tracked.refused,
                    _ => return,
                }
            };
            let over = Instant::now() >= deadline;
            match landed_all_the_same(&deps, &login_id).await {
                Some(true) => {
                    let deadline = Instant::now() + Duration::from_millis(OWNER_MS);
                    return complete(&deps, &login_id, None, deadline).await;
                }
                Some(false) if over || refused => break,
                Some(false) => {}
                None => late += usize::from(over),
            }
        }
        end_cancelled(&deps, &login_id);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a gate or a mark left for good by a call that ended early,
    // which would hold every later one on that account.
    #[tokio::test]
    async fn what_is_held_ends_with_whoever_held_it() {
        let hub = Hub::default();
        let gate = || Gate::Account("a".into());
        let first = Held::alone(&hub, gate()).await;
        let mut waiting = Box::pin(Held::shared(&hub, gate()));
        assert!(futures_util::poll!(&mut waiting).is_pending());
        // The first one goes, then the one that waited gives up.
        drop(first);
        drop(waiting);
        assert!(hub.book().gates.is_empty());

        let mark = || Mark::Starting("a".into());
        let one = Marked::new(&hub, mark());
        let two = Marked::new(&hub, mark());
        drop(one);
        assert!(hub.book().marked(mark()));
        drop(two);
        assert!(hub.book().marks.is_empty());
    }

    // Prevents: a sign-in told as its account's own when that account was
    // made the default before tmux placed it, and it landed on another one;
    // or a sign-in of the default account told as nobody's because tmux
    // touched up the switch it knew of.
    #[test]
    fn a_sign_in_is_where_tmux_placed_it() {
        let switch = |from: &str, to: &str, reason: &str, at_ms: u64| json!({ "from": from, "to": to, "reason": reason, "at_ms": at_ms });
        let at = |global: &str, history: &[(&str, u64)], last: Value| -> Snapshot {
            let history: Vec<Value> = history
                .iter()
                .map(|(account, at_ms)| json!({ "account": account, "at_ms": at_ms }))
                .collect();
            serde_json::from_value(
                json!({ "accounts": [{ "id": "a" }, { "id": "b" }, { "id": "c" }],
                "global": global, "global_history": history, "last_switch": last }),
            )
            .unwrap()
        };
        // `b` is the default when `a`'s sign-in starts.
        let before = Before::of(&at("b", &[("a", 0), ("b", 1)], Value::Null), "a");
        let holder = |now: &Snapshot| before.holder("a", Some(now));
        let to_a = [("a", 0), ("b", 1), ("a", 2)];
        for (now, holder_is) in [
            // In its own folder.
            (at("b", &[("a", 0), ("b", 1)], Value::Null), Some("a")),
            (
                at(
                    "c",
                    &[("a", 0), ("b", 1), ("c", 3)],
                    switch("b", "c", "manual", 3),
                ),
                Some("a"),
            ),
            // Made the default meanwhile, then signed in as `c` on ~/.claude.
            (
                at(
                    "c",
                    &[("a", 0), ("b", 1), ("a", 2), ("c", 3)],
                    switch("a", "c", "login", 3),
                ),
                Some("c"),
            ),
            // The same, and then somebody chose `b`: nothing tells.
            (
                at(
                    "b",
                    &[("a", 0), ("b", 1), ("a", 2), ("c", 3), ("b", 4)],
                    switch("c", "b", "manual", 4),
                ),
                None,
            ),
            // Made the default, and still the default: it may be on either.
            (at("a", &to_a, switch("b", "a", "manual", 2)), None),
        ] {
            assert_eq!(
                holder(&now).as_deref(),
                holder_is,
                "{:?}",
                now.global_history
            );
        }
        assert_eq!(before.holder("a", None), None);

        // The default account's own, with the switch tmux knew of touched up
        // since: choosing that account again clears `back_at_ms`.
        let mut earlier = switch("a", "b", "login", 1);
        earlier["back_at_ms"] = json!(9);
        let before = Before::of(&at("b", &[("a", 0), ("b", 1)], earlier.clone()), "b");
        let mut touched = earlier.clone();
        touched["back_at_ms"] = Value::Null;
        touched["sessions_error"] = json!("listing failed");
        let now = at("b", &[("a", 0), ("b", 1)], touched.clone());
        assert_eq!(before.holder("b", Some(&now)).as_deref(), Some("b"));
        // A sign-in of `a` that tmux's old switch from `a` doesn't place.
        let before = Before::of(&at("b", &[("a", 0), ("b", 1)], earlier), "a");
        assert_eq!(before.became_default("a", &now), None);
        // Taken up after a restart from a list that showed no switch: one
        // from before it began is no part of it.
        let began = 50;
        let login = json!({ "login_id": "l1", "account": "a", "state": "done",
            "expires_at_ms": began + LINK_MS });
        let login: TmuxLogin = serde_json::from_value(login).unwrap();
        let before = Before::of_earlier(&at("a", &[("a", 0)], Value::Null), &login);
        let old = at("c", &[("a", 0), ("c", 40)], switch("a", "c", "login", 40));
        assert_eq!(before.became_default("a", &old), None);
        let new = at("c", &[("a", 0), ("c", 60)], switch("a", "c", "login", 60));
        assert_eq!(before.became_default("a", &new).as_deref(), Some("c"));
        assert!(same_switch(None, None));
        assert!(!same_switch(Some(&touched), None));
    }

    fn snapshot(accounts: Value, last_switch: Value) -> Snapshot {
        serde_json::from_value(json!({ "accounts": accounts, "last_switch": last_switch })).unwrap()
    }

    // Prevents: a cancelled sign-in told as done because the account's token
    // was renewed, or one that landed told as cancelled.
    #[test]
    fn an_account_shows_that_a_sign_in_landed() {
        let of = |email: &str, more: Value| {
            let mut account = json!({ "id": "a", "signed_in": true, "email": email });
            for (field, value) in more.as_object().unwrap() {
                account[field] = value.clone();
            }
            json!([account])
        };
        let switch = json!({ "from": "a", "to": "b", "reason": "login_new", "at_ms": 1 });
        let ana = || of("ana@acme.example", json!({}));
        for (before, after, landed) in [
            (ana(), ana(), None),
            // An ordinary renewal.
            (
                of("ana@acme.example", json!({ "token_expired": true })),
                ana(),
                None,
            ),
            (ana(), of("ana@team.example", json!({})), Some("a")),
            (
                of("ana@acme.example", json!({ "sign_in_refused": true })),
                ana(),
                Some("a"),
            ),
            (json!([{ "id": "a" }]), ana(), Some("a")),
            (json!([]), json!([{ "id": "a" }]), None),
            (json!([]), ana(), Some("a")),
        ] {
            let before = Before::of(&snapshot(before, Value::Null), "a");
            let after = snapshot(after, Value::Null);
            assert_eq!(before.landed("a", &after).as_deref(), landed);
        }
        // On ~/.claude, as another account (G6): that one is the default now.
        let after = snapshot(json!([{ "id": "a" }]), switch.clone());
        let before = Before::of(&snapshot(ana(), Value::Null), "a");
        assert_eq!(before.landed("a", &after).as_deref(), Some("b"));
        // A switch from before, or by a person.
        let before = Before::of(&snapshot(ana(), switch.clone()), "a");
        assert_eq!(before.landed("a", &after), None);
        let mut by_hand = switch;
        by_hand["reason"] = Value::Null;
        let after = snapshot(ana(), by_hand);
        let before = Before::of(&snapshot(ana(), Value::Null), "a");
        assert_eq!(before.landed("a", &after), None);
    }
}
