//! The sign-in machine (contract §5.1): one task per sign-in, which alone
//! owns the CLI's terminal, reads what it says through the adapter and is
//! the only one to change the state people see.
//!
//! A sign-in has ended for the others only once its CLI is gone and its
//! account is settled (kept, or removed again), so whoever waited for the end
//! may start another, remove the account or stop the worker.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until, timeout};

use crate::accounts::{Accounts, Inner, given, locked};
use crate::harness::{Harness, Held, Identity, Page, Place, Said};
use crate::printed::{Printed, Screen, told};
use crate::registry::{DEFAULT, Hold};
use crate::terminal::Terminal;
use crate::wire::{
    Browser, ChangeKind, InputAs, Problem, Refusal, RetryHint, Shape, SignIn, SignInCancelRequest,
    SignInCancelResponse, SignInInputRequest, SignInResult, SignInStartRequest, SignInState,
    SignInStatusRequest, SignInSummary,
};
use crate::{not_supported, now_ms};

/// The longest `status` waits (contract §1.3).
const STATUS_WAIT: Duration = Duration::from_secs(25);
/// Output is read this long after it came, so a page printed in pieces is
/// read once.
const READ_AFTER: Duration = Duration::from_millis(50);
/// A CLI that printed nothing for this long is waiting: its last line is
/// whole though it has no end.
const QUIET: Duration = Duration::from_millis(700);
/// What may still come from the terminal once the CLI is gone.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// More than any CLI asks before its page: an adapter that always finds a
/// question ends as one with no page.
const PRESSES: usize = 20;
/// More than any code or key, and what a terminal takes in one line.
const VALUE_MAX: usize = 4000;

/// A sign-in, for those who ask about it.
pub(crate) struct Live {
    login_id: String,
    account: String,
    client_ref: Option<String>,
    shown: watch::Sender<SignIn>,
    asks: mpsc::UnboundedSender<Ask>,
    /// The shape to offer instead, when this one is off for the account.
    next: Mutex<Option<Shape>>,
}

enum Ask {
    /// `typed` answers once it reached the CLI, or was not taken because
    /// another value is being checked.
    Input {
        value: String,
        typed: oneshot::Sender<()>,
    },
    Stop {
        /// By another sign-in of the same account, which takes the account
        /// over.
        replaced: bool,
    },
}

/// What a sign-in's task starts with.
struct Task {
    place: Place,
    shape: Shape,
    /// Made for this sign-in: goes when it ends without `done`.
    new: bool,
    make_default: bool,
    /// Who the account was before.
    before: Identity,
    terminal: Terminal,
    output: mpsc::Receiver<Vec<u8>>,
    asks: mpsc::UnboundedReceiver<Ask>,
    _hold: Arc<Hold>,
}

/// How the CLI's part ended.
enum End {
    /// It says it signed in.
    Done,
    Broken(SignInState, Problem),
    Stopped {
        replaced: bool,
    },
}

impl Live {
    fn state(&self) -> SignInState {
        self.shown.borrow().state
    }

    fn stop(&self, replaced: bool) {
        // One that ended has nothing to stop.
        let _ = self.asks.send(Ask::Stop { replaced });
    }

    /// The sign-in once `ready`.
    async fn when(&self, ready: impl FnMut(&SignIn) -> bool) -> SignIn {
        let mut shown = self.shown.subscribe();
        let now = shown.wait_for(ready).await.map(|sign_in| sign_in.clone());
        now.unwrap_or_else(|_| self.shown.borrow().clone())
    }

    async fn ended(&self) -> SignIn {
        self.when(|sign_in| sign_in.state.ended()).await
    }

    /// How the sign-in stands, as the answer of a call that moved it: a
    /// problem is that call's error.
    fn answer(&self, sign_in: SignIn) -> Result<SignIn, Refusal> {
        match (sign_in.state, &sign_in.problem) {
            (SignInState::Cancelled, _) => Err(Refusal::new("gone", "The sign-in was cancelled.")),
            (_, Some(problem)) => Err(Refusal {
                next: *locked(&self.next),
                ..Refusal::of(problem)
            }),
            _ => Ok(sign_in),
        }
    }
}

/// Ends the sign-in for those who wait, should its task ever stop early.
struct Ending<'a>(&'a Live);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.shown.send_if_modified(|sign_in| {
            let early = !sign_in.state.ended();
            if early {
                sign_in.state = SignInState::Failed;
                sign_in.version += 1;
                sign_in.problem = Some(problem("failed", "The sign-in stopped by itself."));
            }
            early
        });
    }
}

/// One that a new link may solve.
fn problem(code: &str, message: impl Into<String>) -> Problem {
    Problem {
        code: code.into(),
        message: message.into(),
        retry: RetryHint::NewLink,
    }
}

fn refused_value(shape: Shape, message: String) -> Problem {
    Problem {
        code: match shape {
            Shape::ApiKey => "invalid_key",
            _ => "invalid_code",
        }
        .into(),
        message,
        retry: RetryHint::Input,
    }
}

fn gone() -> Refusal {
    Refusal::new("gone", "This sign-in is over: start it again.")
}

impl<H: Harness> Accounts<H> {
    /// Start a sign-in and answer once its page is there (or it is over).
    /// For an account with one under way it replaces that one; a start with
    /// the `client_ref` of one under way answers it.
    pub async fn start(&self, request: SignInStartRequest) -> Result<SignIn, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        let live = {
            let _one = inner.starting.lock().await;
            if *inner.closing.borrow() {
                return Err(Refusal::busy(
                    "The worker is stopping: try again in a moment.",
                ));
            }
            let client_ref = given(&request.client_ref);
            match client_ref.and_then(|wanted| inner.live_with(wanted)) {
                Some(live) => live,
                None => inner.begin(&request).await?,
            }
        };
        let sign_in = live.when(|s| s.state != SignInState::Starting).await;
        live.answer(sign_in)
    }

    /// The sign-in: at once, or with a `version` as soon as there is a newer
    /// one or `wait_ms` ran out. One that ended doesn't change any more.
    pub async fn status(&self, request: SignInStatusRequest) -> Result<SignIn, Refusal> {
        self.0.check(Some(&request.harness))?;
        let live = self.0.known(&request.login_id)?;
        let Some(version) = request.version else {
            return Ok(live.shown.borrow().clone());
        };
        let wait = Duration::from_millis(request.wait_ms.unwrap_or(0)).min(STATUS_WAIT);
        let newer = live.when(|s| s.version > version || s.state.ended());
        let newer = timeout(wait, newer).await;
        Ok(newer.unwrap_or_else(|_| live.shown.borrow().clone()))
    }

    /// Give the CLI the code or the key, and answer once it checked it.
    pub async fn input(&self, request: SignInInputRequest) -> Result<SignIn, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        let live = inner.known(&request.login_id)?;
        let now = live.shown.borrow().clone();
        if now.state.ended() {
            return live.answer(now);
        }
        let (kind, what) = match now.shape {
            Shape::PasteCode => (InputAs::Code, "the code the page shows"),
            Shape::ApiKey => (InputAs::Key, "the key"),
            _ => {
                return Err(not_supported(
                    "This sign-in takes nothing back: type its code on the page.",
                ));
            }
        };
        if request.input_as.is_some_and(|given| given != kind) {
            return Err(Refusal::new(
                "invalid_input",
                format!("This sign-in takes {what}."),
            ));
        }
        let value = request.secret_value.trim();
        if value.is_empty() {
            return Err(Refusal::new("invalid_input", format!("Give {what}.")));
        }
        let value = if value.len() > VALUE_MAX || value.chars().any(char::is_control) {
            Err(format!("That isn't {what}: copy it again."))
        } else {
            inner.harness.input(now.shape, value)
        };
        let value = value.map_err(|why| Refusal::of(&refused_value(now.shape, why)))?;
        if now.state == SignInState::Starting {
            return Err(Refusal::busy("The sign-in is still starting."));
        }
        let (typed, taken) = oneshot::channel();
        let _ = live.asks.send(Ask::Input { value, typed });
        let _ = taken.await;
        let checked = live.when(|s| s.state != SignInState::Checking).await;
        live.answer(checked)
    }

    /// Stop a sign-in and answer how it ended, its CLI gone: `done` when it
    /// finished all the same.
    pub async fn cancel(
        &self,
        request: SignInCancelRequest,
    ) -> Result<SignInCancelResponse, Refusal> {
        self.0.check(Some(&request.harness))?;
        let live = self.0.known(&request.login_id)?;
        live.stop(false);
        let state = live.ended().await.state;
        Ok(SignInCancelResponse { state })
    }

    /// Stop every sign-in, end their CLIs and remove the accounts made for
    /// them; nothing starts after this. To await before the worker stops.
    pub async fn shutdown(&self) {
        self.0.closing.send_replace(true);
        let tasks = {
            // One that is starting has its task after this.
            let _one = self.0.starting.lock().await;
            std::mem::take(&mut *locked(&self.0.tasks))
        };
        for task in tasks {
            let _ = task.await;
        }
    }
}

impl<H: Harness> Inner<H> {
    fn find(&self, wanted: impl Fn(&Live) -> bool) -> Option<Arc<Live>> {
        let sign_ins = locked(&self.sign_ins);
        // The newest first.
        sign_ins.iter().rev().find(|live| wanted(live)).cloned()
    }

    fn known(&self, login_id: &str) -> Result<Arc<Live>, Refusal> {
        let login_id = login_id.trim();
        self.find(|live| live.login_id == login_id).ok_or_else(gone)
    }

    /// The sign-in under way with this `client_ref`.
    fn live_with(&self, client_ref: &str) -> Option<Arc<Live>> {
        self.find(|live| live.client_ref.as_deref() == Some(client_ref) && !live.state().ended())
    }

    /// The sign-in under way on this account.
    pub fn live_on(&self, account: &str) -> Option<Arc<Live>> {
        self.find(|live| live.account == account && !live.state().ended())
    }

    /// As `list` shows them: no link, no code.
    pub fn summaries(&self) -> Vec<SignInSummary> {
        let sign_ins = locked(&self.sign_ins);
        let summary = |live: &Arc<Live>| {
            let shown = live.shown.borrow();
            SignInSummary {
                login_id: shown.login_id.clone(),
                account: shown.account.clone(),
                shape: shown.shape,
                state: shown.state,
                expires_at_ms: shown.expires_at_ms,
            }
        };
        sign_ins.iter().map(summary).collect()
    }

    /// Under `starting`.
    async fn begin(self: &Arc<Self>, request: &SignInStartRequest) -> Result<Arc<Live>, Refusal> {
        let shapes = self.shapes();
        let shape = request.shape.or(shapes.first().copied());
        // The rest needs more than typing into the CLI's terminal.
        let run = [Shape::PasteCode, Shape::DeviceCode, Shape::ApiKey];
        let shape = shape
            .filter(|shape| shapes.contains(shape) && run.contains(shape))
            .ok_or_else(|| {
                not_supported(&format!("{} can't be signed in this way.", self.spec.name))
            })?;
        if request.browser == Some(Browser::Host) {
            return Err(not_supported(
                "This sign-in opens no browser: open its page yourself.",
            ));
        }
        self.harness
            .installed()
            .map_err(|missing| Refusal::new("not_installed", missing))?;
        self.sweep().await;

        let place = match given(&request.account) {
            None if self.multi() => {
                if given(&request.client_ref).is_none() {
                    return Err(Refusal::new(
                        "invalid_input",
                        "A new account needs a client_ref: a retry must not make another one.",
                    ));
                }
                let (name, color) = (request.name.clone(), request.color.clone());
                let entry = self
                    .registry(move |registry| registry.add(name.as_deref(), color.as_deref(), true))
                    .await?;
                self.tell(ChangeKind::Accounts, Some(&entry.id));
                self.place_of(&entry.id)
            }
            account => {
                let place = self.place(Some(account.unwrap_or(DEFAULT))).await?;
                if let Some(earlier) = self.live_on(&place.account) {
                    earlier.stop(true);
                    earlier.ended().await;
                }
                // The earlier one's cancel may have taken it away.
                self.place(Some(&place.account)).await?
            }
        };
        // Another process's is refused here, and its account left alone.
        let hold = self.hold(&place.account).await?;
        let new = self.registry.is_provisional(&place.account);
        let account = place.account.clone();
        let started = self.open(request, place, shape, new, hold).await;
        if started.is_err() && new {
            self.discard(&account).await;
        }
        started
    }

    async fn open(
        self: &Arc<Self>,
        request: &SignInStartRequest,
        place: Place,
        shape: Shape,
        new: bool,
        hold: Arc<Hold>,
    ) -> Result<Arc<Live>, Refusal> {
        let before = self.harness.identity(&place).await;
        let command = self.harness.command(&place, shape)?;
        let opened = tokio::task::spawn_blocking(move || Terminal::open(command)).await;
        let Ok(Ok((terminal, output))) = opened else {
            return Err(Refusal::new(
                "failed",
                format!("{}'s sign-in could not start.", self.spec.name),
            ));
        };
        let sign_in = SignIn {
            login_id: uuid::Uuid::new_v4().to_string(),
            harness: self.spec.id.into(),
            account: place.account.clone(),
            new,
            shape,
            state: SignInState::Starting,
            version: 1,
            expires_at_ms: now_ms() + self.spec.expires.as_millis() as u64,
            url: None,
            user_code: None,
            interval_s: None,
            browser: None,
            browser_url: None,
            email: before.email.clone(),
            choices: None,
            terminal: None,
            problem: None,
            result: None,
        };
        let (asks, asked) = mpsc::unbounded_channel();
        let live = Arc::new(Live {
            login_id: sign_in.login_id.clone(),
            account: place.account.clone(),
            client_ref: given(&request.client_ref).map(str::to_string),
            shown: watch::Sender::new(sign_in),
            asks,
            next: Mutex::default(),
        });
        locked(&self.sign_ins).push(live.clone());
        self.tell_sign_in(&live.account, &live.login_id, SignInState::Starting);
        let task = Task {
            place,
            shape,
            new,
            make_default: request.make_default.unwrap_or(false) && self.multi(),
            before,
            terminal,
            output,
            asks: asked,
            _hold: hold,
        };
        let task = tokio::spawn(self.clone().run(live.clone(), task));
        let mut tasks = locked(&self.tasks);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task);
        Ok(live)
    }

    /// A sign-in's whole life, and the moment it is remembered after.
    async fn run(self: Arc<Self>, live: Arc<Live>, mut task: Task) {
        let ending = Ending(&live);
        let mut screen = Screen::default();
        let mut secrets = Vec::new();
        let end = self
            .drive(&live, &mut task, &mut screen, &mut secrets)
            .await;
        let Task {
            place,
            shape,
            new,
            make_default,
            before,
            terminal,
            output,
            asks,
            _hold,
        } = task;
        let stopped = matches!(end, End::Stopped { .. });
        let replaced = matches!(end, End::Stopped { replaced: true });
        // The CLI goes, and its last words may still say how it ended.
        let printed = last_words(terminal, output, screen, self.clocks.stop).await;
        let end = self.ended(shape, end, &printed, &secrets, &live);
        let identity = self.harness.identity(&place).await;
        let signed_in = identity.held == Held::SignIn;
        let (state, problem) = match end {
            End::Done if signed_in => (SignInState::Done, None),
            // Whatever it said last: the account has a sign-in it had not.
            _ if signed_in && before.held != Held::SignIn => (SignInState::Done, None),
            End::Done => (
                SignInState::Failed,
                Some(problem(
                    "failed",
                    format!(
                        "{} said it signed in, but this account has no sign-in.",
                        self.spec.name
                    ),
                )),
            ),
            End::Broken(state, problem) => (state, Some(problem)),
            End::Stopped { .. } => (SignInState::Cancelled, None),
        };
        let mut result = None;
        if state == SignInState::Done {
            // A person who cancelled it asked for no default any more.
            let make_default = make_default && !stopped;
            result = Some(self.settle(&place, new, make_default, identity).await);
        }
        // An account nobody saw a page for goes at once, and one whose person
        // gave up; else it stays a moment for another try.
        let seen = live.state() != SignInState::Starting;
        let discard = new && result.is_none() && !replaced;
        if discard && (stopped || !seen) {
            self.discard(&place.account).await;
        }
        tracing::info!(
            family = self.spec.id,
            login_id = live.login_id,
            account = place.account,
            ?shape,
            ?state,
            code = problem.as_ref().map(|problem| problem.code.as_str()),
            "a sign-in ended"
        );
        self.show(&live, |sign_in| {
            sign_in.state = state;
            sign_in.problem = problem;
            sign_in.result = result;
        });
        // What was asked meanwhile is answered by the end.
        drop(asks);
        drop(ending);
        if state == SignInState::Done {
            self.forget_usage(&place.account);
            self.tell(ChangeKind::Accounts, Some(&place.account));
        }
        if seen || state != SignInState::Failed {
            let _ = timeout(self.clocks.linger, self.closed()).await;
        }
        if discard && !stopped && seen {
            let _one = self.starting.lock().await;
            let newest = self.find(|other| other.account == live.account);
            if newest.is_some_and(|newest| Arc::ptr_eq(&newest, &live)) {
                self.discard(&place.account).await;
            }
        }
        locked(&self.sign_ins).retain(|other| !Arc::ptr_eq(other, &live));
    }

    /// Follow the CLI until it says how it ends, somebody stops it, a time
    /// runs out or it leaves.
    async fn drive(
        &self,
        live: &Live,
        task: &mut Task,
        screen: &mut Screen,
        secrets: &mut Vec<String>,
    ) -> End {
        let name = self.spec.name;
        // When the state's time is over.
        let mut deadline = Instant::now() + self.clocks.page;
        let mut expires = Instant::now() + self.spec.expires;
        // When to read what it printed, and whether it is quiet by then.
        let mut read_at: Option<(Instant, bool)> = None;
        let mut printed_at = Instant::now();
        let mut presses = 0;
        loop {
            tokio::select! {
                biased;
                () = self.closed() => return End::Stopped { replaced: false },
                Some(ask) = task.asks.recv() => match ask {
                    Ask::Stop { replaced } => return End::Stopped { replaced },
                    Ask::Input { value, typed } => {
                        if live.state() == SignInState::Waiting {
                            screen.typed();
                            task.terminal.press(&format!("{value}\r"));
                            secrets.push(value);
                            deadline = Instant::now() + self.clocks.check;
                            self.show(live, |sign_in| {
                                sign_in.state = SignInState::Checking;
                                sign_in.problem = None;
                            });
                        }
                        let _ = typed.send(());
                    }
                },
                _ = sleep_until(deadline) => {
                    return match live.state() {
                        SignInState::Starting => {
                            let said = screen.printed(None, true);
                            let said = said.last_line().map(|line| told(line, secrets));
                            let seconds = self.clocks.page.as_secs();
                            End::Broken(SignInState::Failed, problem("failed", match said {
                                Some(said) => format!("{name} showed no page to sign in on: {said}"),
                                None => format!(
                                    "{name} showed no page to sign in on for {seconds} seconds."
                                ),
                            }))
                        }
                        SignInState::Checking => End::Broken(SignInState::Failed, problem(
                            "failed",
                            format!("{name} took too long to check it: get a new link."),
                        )),
                        _ => expired(),
                    };
                }
                _ = sleep_until(read_at.map_or(deadline, |(at, _)| at)), if read_at.is_some() => {
                    let quiet = read_at.is_some_and(|(_, quiet)| quiet);
                    read_at = (!quiet).then_some((printed_at + QUIET, true));
                    let printed = screen.printed(None, quiet);
                    match self.harness.read(task.shape, &printed) {
                        Said::Page(page) => {
                            let left = page.expires_in.unwrap_or(self.spec.expires);
                            if self.turn_to(live, page, left, secrets) {
                                expires = Instant::now() + left;
                                deadline = expires;
                            }
                        }
                        Said::TryAgain(why) if live.state() == SignInState::Checking => {
                            deadline = expires;
                            let why = refused_value(task.shape, told(&why, secrets));
                            self.show(live, |sign_in| {
                                sign_in.state = SignInState::Waiting;
                                sign_in.problem = Some(why);
                            });
                        }
                        Said::Press(keys) if presses < PRESSES => {
                            presses += 1;
                            screen.typed();
                            task.terminal.press(&keys);
                        }
                        Said::Nothing | Said::Press(_) | Said::TryAgain(_) => {}
                        Said::Done => {
                            // It may still be writing its files.
                            let _ = timeout(self.clocks.stop, task.terminal.wait()).await;
                            return End::Done;
                        }
                        said => return ending(said, secrets, live),
                    }
                }
                _ = task.terminal.wait() => return End::Done,
                Some(bytes) = task.output.recv() => {
                    screen.push(&bytes);
                    printed_at = Instant::now();
                    if !matches!(read_at, Some((_, false))) {
                        read_at = Some((printed_at + READ_AFTER, false));
                    }
                }
            }
        }
    }

    /// Show the page, or another than the one shown. Whether it did.
    fn turn_to(&self, live: &Live, page: Page, left: Duration, secrets: &mut Vec<String>) -> bool {
        let same = {
            let shown = live.shown.borrow();
            shown.state != SignInState::Starting
                && shown.url == page.url
                && shown.user_code == page.user_code
        };
        if same {
            return false;
        }
        secrets.extend(page.url.clone().into_iter().chain(page.user_code.clone()));
        self.show(live, |sign_in| {
            sign_in.state = SignInState::Waiting;
            sign_in.expires_at_ms = now_ms() + left.as_millis() as u64;
            sign_in.url = page.url;
            sign_in.user_code = page.user_code;
            sign_in.interval_s = page.interval_s;
            sign_in.problem = None;
        });
        true
    }

    /// The end, now that the CLI is gone and `printed` is all it said.
    fn ended(
        &self,
        shape: Shape,
        end: End,
        printed: &Printed,
        secrets: &[String],
        live: &Live,
    ) -> End {
        let said = self.harness.read(shape, printed);
        match end {
            // It left by itself: `drive` says no more than that.
            End::Done => match said {
                Said::Nothing | Said::Press(_) | Said::Page(_)
                    if printed.exit().is_some_and(|exit| exit.success()) =>
                {
                    End::Done
                }
                Said::Nothing | Said::Press(_) | Said::Page(_) => {
                    let name = self.spec.name;
                    let last = printed.last_line().map(|line| told(line, secrets));
                    End::Broken(
                        SignInState::Failed,
                        problem(
                            "failed",
                            match last {
                                Some(last) => format!("{name}'s sign-in ended: {last}"),
                                None => format!("{name}'s sign-in ended by itself."),
                            },
                        ),
                    )
                }
                said => ending(said, secrets, live),
            },
            _ if said == Said::Done => End::Done,
            end => end,
        }
    }

    /// The account has its sign-in: keep it, and make it the default when
    /// asked.
    async fn settle(
        &self,
        place: &Place,
        new: bool,
        make_default: bool,
        identity: Identity,
    ) -> SignInResult {
        let id = place.account.clone();
        let kept = self.registry(move |registry| registry.keep(&id)).await;
        let defaulted = match make_default {
            true => self.make_default(&place.account).await.map(|_| ()),
            false => Ok(()),
        };
        for failed in [kept.map(|_| ()), defaulted] {
            if let Err(error) = failed {
                tracing::warn!(
                    family = self.spec.id,
                    account = place.account,
                    error = error.message,
                    "a new sign-in could not be written down"
                );
            }
        }
        let book = self.registry(|registry| registry.read()).await.ok();
        let entry = book.as_ref().and_then(|book| book.get(&place.account));
        SignInResult {
            account: place.account.clone(),
            created: new,
            default: book
                .as_ref()
                .is_some_and(|book| book.default == place.account),
            name: entry.map_or_else(|| self.spec.name.into(), |entry| entry.name.clone()),
            email: identity.email,
            organization: identity.organization,
            plan: identity.plan,
        }
    }

    /// Remove an account made for a sign-in that is over.
    async fn discard(&self, account: &str) {
        let id = account.to_string();
        match self.registry(move |registry| registry.discard(&id)).await {
            Ok(()) => {
                self.forget_usage(account);
                self.tell(ChangeKind::Accounts, Some(account));
            }
            Err(error) => tracing::warn!(
                family = self.spec.id,
                account,
                error = error.message,
                "the account of a sign-in that is over is still there"
            ),
        }
    }

    fn show(&self, live: &Live, change: impl FnOnce(&mut SignIn)) {
        live.shown.send_modify(|sign_in| {
            change(sign_in);
            sign_in.version += 1;
        });
        self.tell_sign_in(&live.account, &live.login_id, live.state());
    }
}

fn expired() -> End {
    End::Broken(
        SignInState::Expired,
        problem("expired", "The sign-in page ran out: get a new link."),
    )
}

/// The end the CLI tells; `Nothing`, `Press` and `Page` tell none.
fn ending(said: Said, secrets: &[String], live: &Live) -> End {
    let broken = |code: &str, message: &str| {
        End::Broken(SignInState::Failed, problem(code, told(message, secrets)))
    };
    match said {
        Said::Done | Said::Nothing | Said::Press(_) | Said::Page(_) => End::Done,
        Said::Expired => expired(),
        Said::Refused(why) | Said::TryAgain(why) => broken("rejected", &why),
        Said::Failed(why) => broken("failed", &why),
        Said::ShapeOff { message, next } => {
            *locked(&live.next) = next;
            End::Broken(
                SignInState::Failed,
                Problem {
                    retry: RetryHint::None,
                    ..problem("shape_unavailable", told(&message, secrets))
                },
            )
        }
    }
}

/// End the CLI with its whole group, and read what it still says meanwhile.
async fn last_words(
    terminal: Terminal,
    mut output: mpsc::Receiver<Vec<u8>>,
    mut screen: Screen,
    grace: Duration,
) -> Printed {
    let mut stop = std::pin::pin!(terminal.stop(grace));
    let exit = loop {
        tokio::select! {
            exit = &mut stop => break exit,
            Some(bytes) = output.recv() => screen.push(&bytes),
        }
    };
    let rest = async {
        while let Some(bytes) = output.recv().await {
            screen.push(&bytes);
        }
    };
    let _ = timeout(LAST_WORDS, rest).await;
    screen.printed(Some(exit), true)
}
