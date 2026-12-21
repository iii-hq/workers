//! `harness::accounts::sign_in::*` (contract §2.3, §5): the one sign-in
//! state machine (D107), over tmux's `login_start` / `login_code` /
//! `login_cancel` in F2a.
//!
//! The facade keeps, in memory, the sign-ins it knows and which accounts
//! are provisional (D108): made for a sign-in, and removed with their
//! folder when it ends without `done`. A restarted harness adopts the
//! sign-ins still under way from tmux; an account it made before stays
//! `signed_out` until the person removes it or signs it in (D143).
//!
//! A sign-in's link leaves only in the answers to the client that runs it,
//! and what the person types is passed on and forgotten.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::{RwLock, watch};

use super::feed::{Subject, changed};
use super::tmux::{self, CallError, LoginStarted, Snapshot, TmuxAccount, TmuxLogin};
use super::wire::{
    Browser, ChangeKind, InputAs, Problem, RetryHint, Shape, SignIn, SignInCancelRequest,
    SignInCancelResponse, SignInInputRequest, SignInResult, SignInStartRequest, SignInState,
    SignInStatusRequest, SignInSummary,
};
use super::{
    Hub, INPUT_MS, OWNER_MS, START_MS, STATUS_WAIT_MAX_MS, SWITCH_MS, ask, conversations,
    driven_family, invalid_input, now_ms, owner_failed, refused, unknown_account, unreadable,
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
/// How long a cancel waits for the answer to a code being checked: tmux
/// ends that check with the sign-in.
const CODE_ANSWER: Duration = Duration::from_secs(3);

/// One sign-in the facade follows.
struct Tracked {
    /// What `status` answers. No `browser_url`: only `start` gives it.
    shown: SignIn,
    client_ref: Option<String>,
    make_default: bool,
    started: Instant,
    ended: Option<Instant>,
    /// tmux says it is done, and the answer is being completed (the
    /// default account switched, the account read).
    finishing: bool,
    /// Codes passed on from here and not answered yet.
    checking: u32,
    /// The person is cancelling it, or starting another in its place:
    /// whatever ends it now is that.
    cancelling: bool,
    /// Whether its account held a sign-in before this one.
    signed_in_before: bool,
    version: watch::Sender<u64>,
}

impl Tracked {
    fn new(shown: SignIn, signed_in_before: bool) -> Self {
        let (version, _) = watch::channel(shown.version);
        Self {
            shown,
            client_ref: None,
            make_default: false,
            started: Instant::now(),
            ended: None,
            finishing: false,
            checking: 0,
            cancelling: false,
            signed_in_before,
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
    /// checking until `done` can say what came of it.
    fn take_on(&mut self) {
        self.finishing = true;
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

/// The sign-ins and the provisional accounts, in memory.
#[derive(Default)]
pub(super) struct Book {
    sign_ins: BTreeMap<String, Tracked>,
    provisional: BTreeMap<String, Provisional>,
    gates: BTreeMap<Gate, Arc<RwLock<()>>>,
}

/// An account made for a sign-in that isn't done.
#[derive(Default)]
struct Provisional {
    /// Its latest removal: an earlier one stands down.
    removal: u64,
    /// The person cancelled its sign-in: it goes even when Claude Code
    /// still saved that sign-in (tmux lets a check end).
    given_up: bool,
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
    fn lock(deps: &Deps, gate: &Gate) -> Arc<RwLock<()>> {
        let mut book = deps.accounts_facade.book();
        book.gates.entry(gate.clone()).or_default().clone()
    }

    async fn alone(deps: &Deps, gate: Gate) -> Self {
        let guard = Self::lock(deps, &gate).write_owned().await;
        Self {
            hub: deps.accounts_facade.clone(),
            gate,
            guard: Some(Box::new(guard)),
        }
    }

    /// Beside the others that share it.
    async fn shared(deps: &Deps, gate: Gate) -> Self {
        let guard = Self::lock(deps, &gate).read_owned().await;
        Self {
            hub: deps.accounts_facade.clone(),
            gate,
            guard: Some(Box::new(guard)),
        }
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

    /// The sign-ins of `account` under way, being ended by the person or not.
    fn ending(&mut self, account: &str, ending: bool) {
        for tracked in self.sign_ins.values_mut() {
            if tracked.open() && tracked.shown.account == account {
                tracked.cancelling = ending;
            }
        }
    }

    fn live_on(&self, account: &str) -> bool {
        self.sign_ins
            .values()
            .any(|tracked| tracked.live() && tracked.shown.account == account)
    }

    fn live_by_ref(&self, client_ref: &str) -> Option<&Tracked> {
        self.sign_ins
            .values()
            .find(|tracked| tracked.live() && tracked.client_ref.as_deref() == Some(client_ref))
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
    driven_family(&request.harness, "sign in")?;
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
        Some(client_ref) => Some(Held::alone(deps, Gate::ClientRef(client_ref.clone())).await),
        None => None,
    };
    // Its removal, when it is a provisional one, waits for this start.
    let _kept = match &account {
        Some(account) => Some(Held::shared(deps, Gate::Account(account.clone())).await),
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
    if let Some(client_ref) = &client_ref
        && let Some(live) = deps.accounts_facade.book().live_by_ref(client_ref)
    {
        return Ok(live.shown.clone());
    }
    let made = account.is_none();
    let account = match account {
        Some(account) if snapshot.account(&account).is_none() => {
            return Err(unknown_account(&account));
        }
        Some(account) => account,
        None => make_account(deps, request, &snapshot).await?,
    };
    let signed_in_before = snapshot
        .account(&account)
        .is_some_and(|account| account.signed_in);
    let browser = request.browser.unwrap_or_default();
    let payload = json!({ "account": account, "browser": browser });
    // tmux ends the one it replaces first, then answers in seconds.
    deps.accounts_facade.book().ending(&account, true);
    let started = ask(deps, tmux::LOGIN_START_ID, payload, START_MS)
        .await
        .and_then(|value| super::parse::<LoginStarted>(tmux::LOGIN_START_ID, value));
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            deps.accounts_facade.book().ending(&account, false);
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
        for tracked in book.sign_ins.values_mut() {
            if tracked.open()
                && tracked.shown.account == account
                && tracked.shown.login_id != started.login_id
            {
                tracked.set(SignInState::Cancelled, None);
                told.push(tracked.subject());
            }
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
        let tracked = Tracked {
            client_ref,
            make_default: request.make_default.unwrap_or(false),
            ..Tracked::new(shown.clone(), signed_in_before)
        };
        told.push(tracked.subject());
        if let Some(provisional) = book.provisional.get_mut(&account) {
            provisional.given_up = false;
        }
        // tmux's feed may have shown it already (adopted, with no ref).
        book.sign_ins.insert(started.login_id.clone(), tracked);
        shown
    };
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
    let error = match tmux::call(&deps.iii, tmux::ADD_ID, payload, OWNER_MS).await {
        Ok(value) => match value["account"]["id"].as_str() {
            Some(id) => {
                let mut book = deps.accounts_facade.book();
                book.provisional
                    .insert(id.to_string(), Provisional::default());
                return Ok(id.to_string());
            }
            None => unreadable(tmux::ADD_ID),
        },
        Err(error) => {
            let maybe_made = matches!(error, CallError::Timeout | CallError::Bus(_));
            let error = owner_failed(deps, tmux::ADD_ID, error).await;
            if !maybe_made {
                return Err(error);
            }
            error
        }
    };
    // It may have made it all the same: names are unique, so by its name.
    if let Ok(after) = tmux_list(deps).await
        && let Some(made) = after
            .accounts
            .iter()
            .find(|made| made.name == name && fresh.account(&made.id).is_none())
    {
        let mut book = deps.accounts_facade.book();
        book.provisional
            .insert(made.id.clone(), Provisional::default());
        drop(book);
        remove_later(deps, &made.id, Duration::ZERO);
    }
    Err(error)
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
            let _ = tmux::call(&deps.iii, tmux::LOGIN_CANCEL_ID, payload, OWNER_MS).await;
        }
    }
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
    let mut taken_up = Vec::new();
    {
        let mut book = deps.accounts_facade.book();
        book.purge(deps.accounts_facade.timings().ended_kept);
        for login in &snapshot.logins {
            if !book.sign_ins.contains_key(&login.login_id)
                && !tmux::sign_in_state(&login.state).ended()
            {
                let new = book.provisional.contains_key(&login.account);
                book.sign_ins
                    .insert(login.login_id.clone(), adopted(snapshot, login, new));
                if new {
                    taken_up.push(login.login_id.clone());
                }
            }
        }
        for tracked in book.sign_ins.values_mut() {
            if !tracked.open() {
                continue;
            }
            let (state, why) = match snapshot.login(&tracked.shown.login_id) {
                Some(login) => told_by(login),
                // Its code's answer, or its cancel, says how it ended.
                None if tracked.checking > 0 || tracked.cancelling => continue,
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
                SignInState::Done => {
                    tracked.take_on();
                    done.push(tracked.shown.login_id.clone());
                    continue;
                }
                // The code passed on from here is on its way to tmux.
                SignInState::Waiting if tracked.checking > 0 => continue,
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
    // `done` is told once its account is read ([`finish`]).
    let state = if state == SignInState::Done {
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
        problem: why,
        result: None,
    };
    let signed_in = snapshot
        .account(&login.account)
        .is_some_and(|account| account.signed_in);
    let mut tracked = Tracked::new(shown, signed_in);
    tracked.ended = state.ended().then(Instant::now);
    tracked
}

/// See a sign-in to its end when nobody asks about it: one finished in the
/// browser of the engine's computer is completed while tmux still lists it,
/// and the account made for one that isn't goes once its link is over.
fn watch_end(deps: &Deps, login_id: &str) {
    let (expires_at_ms, mut version) = {
        let book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get(login_id) else {
            return;
        };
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
    let tracked = book.sign_ins.get_mut(login_id);
    let Some(tracked) = tracked.filter(|tracked| tracked.open()) else {
        return false;
    };
    tracked.take_on();
    true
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
    // A sign-in on ~/.claude to another account lands on that one (G6).
    let id = landed
        .as_ref()
        .map_or_else(|| account.clone(), |landed| landed.id.clone());
    let created = {
        let mut book = deps.accounts_facade.book();
        book.provisional.remove(&id).is_some()
    };
    if id != account {
        ended_without_account(deps, &account);
    }
    let snapshot = read_landed(deps, deadline).await;
    let mut default = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.global == id);
    if make_default && !default {
        default = switch_by(deps, &id, deadline).await;
    }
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
        tracked.set(SignInState::Done, None);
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

/// Make `account` the default by `deadline`: a switch that waits or takes
/// longer goes on in tmux, and the event tells its end.
async fn switch_by(deps: &Deps, account: &str, deadline: Instant) -> bool {
    let switch = {
        let (deps, account) = (deps.clone(), account.to_string());
        tokio::spawn(async move {
            let payload = json!({ "account": account });
            ask(&deps, tmux::GLOBAL_ID, payload, SWITCH_MS).await
        })
    };
    match tokio::time::timeout_at(deadline.into(), switch).await {
        Ok(Ok(Ok(answer))) => answer["global"].as_str() == Some(account),
        Ok(Ok(Err(error))) => {
            tracing::info!(%account, %error, "signed in, but not the default account");
            false
        }
        _ => false,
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

/// What one try at removing a provisional account came to.
enum Removal {
    /// It is gone, or no longer to be removed.
    Settled,
    /// tmux refused for now, or did not answer.
    Again,
}

/// Remove a provisional account `after` a while, then after each of
/// `removal_retries` while tmux's guards refuse (its Claude Code may still
/// be saving a sign-in). Then it stays, `signed_out`, for the person to
/// remove (D108).
fn remove_later(deps: &Deps, account: &str, after: Duration) {
    let turn = {
        let mut book = deps.accounts_facade.book();
        let Some(provisional) = book.provisional.get_mut(account) else {
            return;
        };
        provisional.removal += 1;
        provisional.removal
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
    let _alone = Held::alone(deps, Gate::Account(account.to_string())).await;
    let stands = |deps: &Deps| {
        let book = deps.accounts_facade.book();
        let latest = book.provisional.get(account);
        latest.is_some_and(|latest| latest.removal == turn) && !book.live_on(account)
    };
    if !stands(deps) {
        return Removal::Settled;
    }
    // Its sign-in may have been taken up elsewhere meanwhile.
    let Ok(snapshot) = look(deps).await else {
        return Removal::Again;
    };
    if !stands(deps) {
        return Removal::Settled;
    }
    let given_up = {
        let book = deps.accounts_facade.book();
        let provisional = book.provisional.get(account);
        provisional.is_some_and(|provisional| provisional.given_up)
    };
    match snapshot.account(account) {
        Some(found) if (!found.signed_in || given_up) && snapshot.global != account => {}
        // Gone, signed in by other means, or the default account.
        _ => {
            deps.accounts_facade.book().provisional.remove(account);
            return Removal::Settled;
        }
    }
    if conversations::running_on(account) > 0 {
        return Removal::Again;
    }
    let payload = json!({ "account": account, "delete_files": true });
    match ask(deps, tmux::REMOVE_ID, payload, SWITCH_MS).await {
        Ok(_) => {
            deps.accounts_facade.book().provisional.remove(account);
            Removal::Settled
        }
        Err(error) => {
            tracing::debug!(%account, %error, "the account of a sign-in that ended is not removed yet");
            Removal::Again
        }
    }
}

// ── status, input, cancel ──

/// Follow tmux now, then make sure `login_id` is known here.
async fn refresh(deps: &Deps, login_id: &str) -> Result<(), HarnessError> {
    let snapshot = look(deps).await?;
    let mut book = deps.accounts_facade.book();
    if !book.sign_ins.contains_key(login_id)
        && let Some(login) = snapshot.login(login_id)
    {
        // One that ended before anybody here followed it.
        let new = book.provisional.contains_key(&login.account);
        book.sign_ins
            .insert(login_id.to_string(), adopted(&snapshot, login, new));
        drop(book);
        follow_tmux(deps, &snapshot, None);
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
    driven_family(&request.harness, "sign in")?;
    let login_id = request.login_id.trim();
    let wait = match request.version {
        Some(_) => request.wait_ms.unwrap_or(0).min(STATUS_WAIT_MAX_MS),
        None => 0,
    };
    let deadline = Instant::now() + Duration::from_millis(wait);
    loop {
        // What is known here may already be newer than what the client has,
        // and a sign-in that ended changes no more.
        if let Some((sign_in, _)) = shown(deps, login_id)
            && (sign_in.state.ended() || request.version.is_some_and(|v| sign_in.version > v))
        {
            return Ok(sign_in);
        }
        let read = refresh(deps, login_id).await;
        let Some((sign_in, mut version)) = shown(deps, login_id) else {
            read?;
            return Err(no_such_sign_in());
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if request.version.is_none_or(|v| sign_in.version > v) || left.is_zero() {
            read?;
            return Ok(sign_in);
        }
        let pause = left.min(deps.accounts_facade.timings().status_poll);
        let _ = tokio::time::timeout(pause, version.changed()).await;
    }
}

pub(super) async fn input(
    deps: &Deps,
    request: SignInInputRequest,
) -> Result<SignIn, HarnessError> {
    driven_family(&request.harness, "sign in")?;
    if !matches!(request.input_as, None | Some(InputAs::Code)) {
        return Err(invalid_input(
            "This sign-in takes the code its page shows (`as: \"code\"`).",
        ));
    }
    if request.value.trim().is_empty() {
        return Err(invalid_input("`value` is the code the sign-in page shows."));
    }
    let login_id = request.login_id.trim();
    if shown(deps, login_id).is_none() {
        refresh(deps, login_id).await?;
    }
    let subject = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if !tracked.live() {
            return answer(&tracked.shown);
        }
        tracked.checking += 1;
        tracked.set(SignInState::Checking, None);
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    let began = Instant::now();
    let payload = json!({ "login_id": login_id, "code": request.value });
    let checked = tmux::call(&deps.iii, tmux::LOGIN_CODE_ID, payload, INPUT_MS).await;
    // What the answer says stands before the code stops counting as one
    // being checked: a cancel waits for that.
    let claimed = checked.is_ok() && claim(deps, login_id);
    if let Err(CallError::Refused(object)) = &checked {
        value_refused(deps, login_id, &refusal_of(object));
    }
    if let Some(tracked) = deps.accounts_facade.book().sign_ins.get_mut(login_id) {
        tracked.checking = tracked.checking.saturating_sub(1);
    }
    match checked {
        Ok(value) => {
            let deadline = (began + Duration::from_millis(INPUT_MS))
                .max(Instant::now() + Duration::from_secs(2));
            if claimed {
                complete(deps, login_id, landed(&value), deadline).await;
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
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        // The cancel under way says how it ends.
        if !tracked.open() || tracked.cancelling {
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
        (SignInState::Cancelled, _) => Err(gone("The sign-in was cancelled.")),
        (SignInState::Failed | SignInState::Expired, Some(why)) => Err(refused_value(why)),
        _ => Ok(sign_in.clone()),
    }
}

/// Stop a sign-in. One that finished all the same is `done`: the account
/// has it. But it isn't made the default any more.
pub(super) async fn cancel(
    deps: &Deps,
    request: SignInCancelRequest,
) -> Result<SignInCancelResponse, HarnessError> {
    driven_family(&request.harness, "sign in")?;
    let login_id = request.login_id.trim();
    let over = |deps: &Deps| {
        let mut book = deps.accounts_facade.book();
        book.purge(deps.accounts_facade.timings().ended_kept);
        let tracked = book.sign_ins.get(login_id)?;
        (!tracked.open()).then(|| tracked.outcome())
    };
    if let Some(over) = over(deps) {
        return Ok(over);
    }
    refresh(deps, login_id).await?;
    let (account, signed_in_before) = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if !tracked.open() {
            return Ok(tracked.outcome());
        }
        tracked.cancelling = true;
        tracked.make_default = false;
        (tracked.shown.account.clone(), tracked.signed_in_before)
    };
    let payload = json!({ "login_id": login_id });
    if let Err(error) = ask(deps, tmux::LOGIN_CANCEL_ID, payload, OWNER_MS).await {
        if let Some(tracked) = deps.accounts_facade.book().sign_ins.get_mut(login_id) {
            tracked.cancelling = false;
        }
        return Err(error);
    }
    code_answered(deps, login_id).await;
    if let Some(over) = over(deps) {
        return Ok(over);
    }
    // tmux says nothing of a sign-in it dropped: the account does.
    let signed_in = !signed_in_before
        && tmux_list(deps).await.is_ok_and(|snapshot| {
            snapshot
                .account(&account)
                .is_some_and(|account| account.signed_in)
        });
    if signed_in && claim(deps, login_id) {
        let deadline = Instant::now() + Duration::from_millis(OWNER_MS);
        complete(deps, login_id, None, deadline).await;
    }
    let subject = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if !tracked.open() {
            return Ok(tracked.outcome());
        }
        tracked.set(SignInState::Cancelled, None);
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    // The person gave it up: nothing to keep the account for.
    if let Some(provisional) = deps.accounts_facade.book().provisional.get_mut(&account) {
        provisional.given_up = true;
    }
    remove_later(deps, &account, Duration::ZERO);
    Ok(SignInCancelResponse {
        state: SignInState::Cancelled,
    })
}

/// Wait for the answer to a code passed on from here, if one is being
/// checked: it says whether tmux took it before the cancel.
async fn code_answered(deps: &Deps, login_id: &str) {
    let deadline = Instant::now() + CODE_ANSWER;
    let checking = || {
        let book = deps.accounts_facade.book();
        let tracked = book.sign_ins.get(login_id);
        tracked.is_some_and(|tracked| tracked.checking > 0)
    };
    while checking() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
