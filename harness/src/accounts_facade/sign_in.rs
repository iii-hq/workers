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

use serde_json::json;
use tokio::sync::watch;

use super::feed::{Subject, changed};
use super::tmux::{self, CallError, LoginStarted, Snapshot, TmuxAccount, TmuxLogin};
use super::wire::{
    Browser, ChangeKind, InputAs, Problem, RetryHint, Shape, SignIn, SignInCancelRequest,
    SignInCancelResponse, SignInInputRequest, SignInResult, SignInStartRequest, SignInState,
    SignInStatusRequest, SignInSummary,
};
use super::{
    INPUT_MS, OWNER_MS, START_MS, STATUS_WAIT_MAX_MS, SWITCH_MS, driven_family, invalid_input,
    now_ms, owner_error, refused, unknown_account,
};
use crate::deps::Deps;
use crate::error::HarnessError;

/// The colours an account can have, in the order a new one takes them.
const COLORS: [&str; 5] = ["blue", "green", "violet", "orange", "pink"];
/// A sign-in tmux's list doesn't have yet is no lost one this soon after
/// it started: that list may be older than it.
const SETTLING: Duration = Duration::from_secs(10);
/// How many looks after its link's end a sign-in tmux doesn't end is given
/// up.
const LOST_AFTER: usize = 20;
/// How long the switch of a `make_default` sign-in may hold its answer.
const SWITCH_IN_SIGN_IN: Duration = Duration::from_secs(60);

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
    version: watch::Sender<u64>,
}

impl Tracked {
    fn new(shown: SignIn, client_ref: Option<String>, make_default: bool) -> Self {
        let (version, _) = watch::channel(shown.version);
        Self {
            shown,
            client_ref,
            make_default,
            started: Instant::now(),
            ended: None,
            finishing: false,
            checking: 0,
            version,
        }
    }

    fn live(&self) -> bool {
        self.ended.is_none()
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
    /// Account id to its latest removal: an earlier one stands down.
    provisional: BTreeMap<String, u64>,
    /// One start at a time per `client_ref`, so the second answers the
    /// first one's sign-in.
    starting: BTreeMap<String, Arc<tokio::sync::Mutex<()>>>,
}

impl Book {
    fn purge(&mut self, kept: Duration) {
        self.sign_ins
            .retain(|_, tracked| tracked.ended.is_none_or(|ended| ended.elapsed() < kept));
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
    let value = tmux::call(&deps.iii, tmux::LIST_ID, json!({}), OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::LIST_ID, error))?;
    super::parse(tmux::LIST_ID, value)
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
    let gate = client_ref.as_ref().map(|client_ref| {
        let mut book = deps.accounts_facade.book();
        book.starting.entry(client_ref.clone()).or_default().clone()
    });
    let started = {
        let _one = match &gate {
            Some(gate) => Some(gate.lock().await),
            None => None,
        };
        start_one(deps, &request, account, client_ref.clone()).await
    };
    if let Some(client_ref) = client_ref {
        let mut book = deps.accounts_facade.book();
        if book
            .starting
            .get(&client_ref)
            .is_some_and(|known| Arc::strong_count(known) <= 2)
        {
            book.starting.remove(&client_ref);
        }
    }
    started
}

async fn start_one(
    deps: &Deps,
    request: &SignInStartRequest,
    account: Option<String>,
    client_ref: Option<String>,
) -> Result<SignIn, HarnessError> {
    let snapshot = tmux_list(deps).await?;
    follow_tmux(deps, &snapshot);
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
    let browser = request.browser.unwrap_or_default();
    let started = tmux::call(
        &deps.iii,
        tmux::LOGIN_START_ID,
        json!({ "account": account, "browser": browser }),
        START_MS,
    )
    .await
    .map_err(|error| owner_error(tmux::LOGIN_START_ID, error))
    .and_then(|value| super::parse::<LoginStarted>(tmux::LOGIN_START_ID, value));
    let started = match started {
        Ok(started) => started,
        Err(error) => {
            if made {
                forsake(deps, &account).await;
            }
            return Err(error);
        }
    };
    let shown = {
        let mut book = deps.accounts_facade.book();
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
        // tmux's feed may have shown it already (adopted, with no ref).
        book.sign_ins.insert(
            started.login_id.clone(),
            Tracked::new(
                shown.clone(),
                client_ref,
                request.make_default.unwrap_or(false),
            ),
        );
        shown
    };
    changed(
        deps,
        tmux::CLAUDE_CODE,
        ChangeKind::SignIn,
        Subject {
            account: Some(account),
            login_id: Some(started.login_id.clone()),
            state: Some(SignInState::Waiting),
        },
    );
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
    let payload = json!({
        "name": named.map(str::to_string).unwrap_or_else(|| next_name(&fresh)),
        "color": color.map(str::to_string).unwrap_or_else(|| next_color(&fresh)),
    });
    let value = tmux::call(&deps.iii, tmux::ADD_ID, payload, OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::ADD_ID, error))?;
    let added: TmuxAccount = super::parse(tmux::ADD_ID, value["account"].clone())?;
    deps.accounts_facade
        .book()
        .provisional
        .insert(added.id.clone(), 0);
    Ok(added.id)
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

/// Bring the sign-ins up to what tmux says of them.
pub(super) fn follow_tmux(deps: &Deps, snapshot: &Snapshot) {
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
                    .insert(login.login_id.clone(), adopted(login, new));
                if new {
                    taken_up.push(login.login_id.clone());
                }
            }
        }
        for tracked in book.sign_ins.values_mut() {
            if !tracked.live() || tracked.finishing {
                continue;
            }
            let (state, why) = match snapshot.login(&tracked.shown.login_id) {
                Some(login) => told_by(login),
                None if tracked.checking > 0 || tracked.started.elapsed() < SETTLING => continue,
                None => (
                    SignInState::Failed,
                    Some(problem("gone", "The sign-in was stopped: start it again.")),
                ),
            };
            match state {
                SignInState::Done => {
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
        tokio::spawn(async move { finish(&deps, &login_id, None, SWITCH_IN_SIGN_IN).await });
    }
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
fn adopted(login: &TmuxLogin, new: bool) -> Tracked {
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
    let mut tracked = Tracked::new(shown, None, false);
    tracked.ended = state.ended().then(Instant::now);
    tracked
}

/// See a sign-in to its end when nobody asks about it: the account made
/// for it must not stay behind once its link is over.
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
        let link = Duration::from_millis(expires_at_ms.saturating_sub(now_ms()));
        let _ = tokio::time::timeout(link, async {
            while !over(&deps, &login_id) && version.changed().await.is_ok() {}
        })
        .await;
        for _ in 0..LOST_AFTER {
            if over(&deps, &login_id) {
                return;
            }
            tokio::time::sleep(deps.accounts_facade.timings().ended_poll).await;
            if let Ok(snapshot) = tmux_list(&deps).await {
                follow_tmux(&deps, &snapshot);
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

/// tmux has the sign-in: read the account, make it the default when asked,
/// then answer `done`. Once per sign-in; `budget` bounds the switch.
async fn finish(deps: &Deps, login_id: &str, landed_on: Option<String>, budget: Duration) {
    let (account, make_default) = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        if !tracked.live() || tracked.finishing {
            return;
        }
        tracked.finishing = true;
        (tracked.shown.account.clone(), tracked.make_default)
    };
    // A sign-in on ~/.claude to another account lands on that one (G6).
    let landed = landed_on.unwrap_or_else(|| account.clone());
    let created = {
        let mut book = deps.accounts_facade.book();
        book.provisional.remove(&landed).is_some()
    };
    if landed != account {
        ended_without_account(deps, &account);
    }
    let snapshot = tmux_list(deps).await.unwrap_or_default();
    let mut default = snapshot.global == landed;
    if make_default && !default {
        default = switch_within(deps, &landed, budget).await;
    }
    let read = snapshot.account(&landed).cloned().unwrap_or_default();
    let subject = {
        let mut book = deps.accounts_facade.book();
        let Some(tracked) = book.sign_ins.get_mut(login_id) else {
            return;
        };
        tracked.shown.result = Some(SignInResult {
            account: landed.clone(),
            created,
            default,
            name: read.name,
            email: read.email,
            organization: read.organization,
            plan: read.plan,
        });
        tracked.set(SignInState::Done, None);
        tracked.subject()
    };
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
}

/// Make `account` the default, for as long as `budget`: a switch that waits
/// or takes longer goes on in tmux, and the event tells its end.
async fn switch_within(deps: &Deps, account: &str, budget: Duration) -> bool {
    let switch = {
        let (deps, account) = (deps.clone(), account.to_string());
        tokio::spawn(async move {
            let payload = json!({ "account": account });
            tmux::call(&deps.iii, tmux::GLOBAL_ID, payload, SWITCH_MS).await
        })
    };
    match tokio::time::timeout(budget, switch).await {
        Ok(Ok(Ok(answer))) => answer["global"].as_str() == Some(account),
        Ok(Ok(Err(error))) => {
            let error = owner_error(tmux::GLOBAL_ID, error);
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
        let Some(turn) = book.provisional.get_mut(account) else {
            return;
        };
        *turn += 1;
        *turn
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
    let stands = |deps: &Deps| {
        let book = deps.accounts_facade.book();
        book.provisional.get(account) == Some(&turn) && !book.live_on(account)
    };
    if !stands(deps) {
        return Removal::Settled;
    }
    let Ok(snapshot) = tmux_list(deps).await else {
        return Removal::Again;
    };
    // Its sign-in may have been taken up elsewhere meanwhile.
    follow_tmux(deps, &snapshot);
    if !stands(deps) {
        return Removal::Settled;
    }
    match snapshot.account(account) {
        Some(found) if !found.signed_in && snapshot.global != account => {}
        // Gone, signed in by other means, or the default account.
        _ => {
            deps.accounts_facade.book().provisional.remove(account);
            return Removal::Settled;
        }
    }
    let payload = json!({ "account": account, "delete_files": true });
    match tmux::call(&deps.iii, tmux::REMOVE_ID, payload, SWITCH_MS).await {
        Ok(_) => {
            deps.accounts_facade.book().provisional.remove(account);
            Removal::Settled
        }
        Err(error) => {
            let error = owner_error(tmux::REMOVE_ID, error);
            tracing::debug!(%account, %error, "the account of a sign-in that ended is not removed yet");
            Removal::Again
        }
    }
}

// ── status, input, cancel ──

/// Follow tmux now, then make sure `login_id` is known here.
async fn refresh(deps: &Deps, login_id: &str) -> Result<(), HarnessError> {
    let snapshot = tmux_list(deps).await?;
    follow_tmux(deps, &snapshot);
    let mut book = deps.accounts_facade.book();
    if !book.sign_ins.contains_key(login_id)
        && let Some(login) = snapshot.login(login_id)
    {
        // One that ended before anybody here followed it.
        let new = book.provisional.contains_key(&login.account);
        book.sign_ins
            .insert(login_id.to_string(), adopted(login, new));
        drop(book);
        follow_tmux(deps, &snapshot);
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
    if let Some(tracked) = deps.accounts_facade.book().sign_ins.get_mut(login_id) {
        tracked.checking = tracked.checking.saturating_sub(1);
    }
    match checked {
        Ok(value) => {
            let landed = value["account"]["id"].as_str().map(str::to_string);
            let budget = Duration::from_millis(INPUT_MS)
                .saturating_sub(began.elapsed())
                .max(Duration::from_secs(2));
            finish(deps, login_id, landed, budget).await;
            // Another call, or tmux's feed, may be finishing it.
            let (sign_in, mut version) = shown(deps, login_id).ok_or_else(no_such_sign_in)?;
            if sign_in.state.ended() {
                return answer(&sign_in);
            }
            let _ = tokio::time::timeout(budget, version.changed()).await;
            shown(deps, login_id)
                .ok_or_else(no_such_sign_in)
                .and_then(|(sign_in, _)| answer(&sign_in))
        }
        Err(CallError::Refused(object)) => {
            let text = |field: &str| object[field].as_str().unwrap_or_default().to_string();
            let why = problem(&text("code"), text("message"));
            value_refused(deps, login_id, &why);
            Err(refused_value(&why))
        }
        Err(error) => {
            // Whatever became of it, tmux says so on the next look.
            let error = owner_error(tmux::LOGIN_CODE_ID, error);
            if let Err(unread) = refresh(deps, login_id).await {
                tracing::debug!(%unread, "the sign-in could not be read after its code");
            }
            Err(error)
        }
    }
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
        if !tracked.live() || tracked.finishing {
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

pub(super) async fn cancel(
    deps: &Deps,
    request: SignInCancelRequest,
) -> Result<SignInCancelResponse, HarnessError> {
    driven_family(&request.harness, "sign in")?;
    let login_id = request.login_id.trim();
    let ended = |deps: &Deps| {
        let (sign_in, _) = shown(deps, login_id)?;
        sign_in.state.ended().then_some(SignInCancelResponse {
            state: sign_in.state,
        })
    };
    if let Some(ended) = ended(deps) {
        return Ok(ended);
    }
    refresh(deps, login_id).await?;
    if let Some(ended) = ended(deps) {
        return Ok(ended);
    }
    if shown(deps, login_id).is_none() {
        return Err(no_such_sign_in());
    }
    let payload = json!({ "login_id": login_id });
    tmux::call(&deps.iii, tmux::LOGIN_CANCEL_ID, payload, OWNER_MS)
        .await
        .map_err(|error| owner_error(tmux::LOGIN_CANCEL_ID, error))?;
    let subject = {
        let mut book = deps.accounts_facade.book();
        let tracked = book
            .sign_ins
            .get_mut(login_id)
            .ok_or_else(no_such_sign_in)?;
        if tracked.finishing || !tracked.live() {
            // It signed in first.
            let state = if tracked.finishing {
                SignInState::Done
            } else {
                tracked.shown.state
            };
            return Ok(SignInCancelResponse { state });
        }
        tracked.set(SignInState::Cancelled, None);
        tracked.subject()
    };
    let account = subject.account.clone().unwrap_or_default();
    changed(deps, tmux::CLAUDE_CODE, ChangeKind::SignIn, subject);
    // The person gave it up: nothing to keep the account for.
    remove_later(deps, &account, Duration::ZERO);
    Ok(SignInCancelResponse {
        state: SignInState::Cancelled,
    })
}
