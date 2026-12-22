//! The sign-in machine (contract §5.1): one task per sign-in, which alone
//! owns the CLI's terminal, reads what it says through the adapter and is
//! the only one to change the state people see.
//!
//! A sign-in has ended for the others only once its CLI is gone, its account
//! is settled (kept, removed again, or left for another try) and let go, so
//! whoever waited for the end may start another, remove the account or stop
//! the worker.
//!
//! An account made for a sign-in is removed only on proof that it holds none
//! ([`Held::Nothing`]): "nobody can tell" keeps it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep_until, timeout};

use crate::accounts::{Accounts, Inner, given, locked, still_running};
use crate::harness::{Harness, Held, Identity, Page, Place, Said};
use crate::printed::{Printed, Screen, is_page, told};
use crate::registry::{DEFAULT, Delete, Hold, New};
use crate::terminal::{Command, DidNotStart, Terminal};
use crate::wire::{
    Browser, ChangeKind, InputAs, Problem, Refusal, RetryHint, Shape, SignIn, SignInCancelRequest,
    SignInCancelResponse, SignInInputRequest, SignInResult, SignInStartRequest, SignInState,
    SignInStatusRequest, SignInSummary,
};
use crate::{not_supported, now_ms};

/// The longest `status` waits (contract §1.3).
const STATUS_WAIT: Duration = Duration::from_secs(25);
/// The longest a link that may go on is waited for while the CLI never falls
/// silent.
const ARRIVING: Duration = Duration::from_secs(5);
/// Output is read this long after it came, so a page printed in pieces is
/// read once.
const READ_AFTER: Duration = Duration::from_millis(50);
/// But no sooner than this after the last reading: a CLI that never stops
/// printing is read a few times a second.
const READ_EVERY: Duration = Duration::from_millis(300);
/// A CLI that printed nothing for this long is waiting: its last line is
/// whole though it has no end.
const QUIET: Duration = Duration::from_millis(700);
/// What may still come from the terminal once the CLI is gone.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// How often it is tried to write down a sign-in that is done.
const TRY_EVERY: Duration = Duration::from_millis(200);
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
    /// The account its start named ([`Inner::asked`]); `None` for a new one.
    asked: Option<String>,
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
    /// The account was made for a sign-in that isn't done yet: what tells it
    /// from another with its id. It goes when this ends without one.
    made: Option<String>,
    make_default: bool,
    /// Who the account was before.
    before: Identity,
    terminal: Terminal,
    output: mpsc::Receiver<Vec<u8>>,
    asks: mpsc::UnboundedReceiver<Ask>,
    hold: Hold,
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
            // Its problem, if any, is no reason to try again.
            (SignInState::Done, _) => Ok(sign_in),
            (SignInState::Cancelled, _) => Err(Refusal::new("gone", "The sign-in was cancelled.")),
            (_, Some(problem)) => Err(Refusal {
                next: *locked(&self.next),
                ..Refusal::of(problem)
            }),
            _ => Ok(sign_in),
        }
    }
}

/// A start's shape and account, as another start with its `client_ref` must
/// have them; `asked` as [`Inner::asked`] says it.
fn same_start(live: &Live, asked: Option<&str>, shape: Shape) -> Result<(), Refusal> {
    let account = match asked {
        None => live.asked.is_none(),
        Some(asked) => live.asked.as_deref() == Some(asked) || live.account == asked,
    };
    if account && live.shown.borrow().shape == shape {
        return Ok(());
    }
    Err(Refusal::new(
        "invalid_input",
        "This client_ref is another sign-in's: a new sign-in needs its own.",
    ))
}

/// The person, as far as the CLI tells: with another organization or in
/// another workspace it is another plan and another usage.
pub(crate) fn who(identity: &Identity) -> [Option<&str>; 3] {
    [&identity.email, &identity.organization, &identity.workspace].map(Option::as_deref)
}

/// Whether two accounts seem to have the same sign-in. Two refused ones that
/// name nobody have nothing in common.
fn same_sign_in(one: &Identity, other: &Identity) -> bool {
    let nobody = one.held == Held::Refused && who(one) == [None; 3];
    one.held == other.held && who(one) == who(other) && !nobody
}

/// Whether the account seems to have a sign-in.
fn has_one(identity: &Identity) -> bool {
    matches!(identity.held, Held::SignIn | Held::Refused)
}

/// Whether the account got a sign-in it did not have. One that can't be told
/// before or after is no proof.
fn gained(before: &Identity, now: &Identity) -> bool {
    now.held == Held::SignIn
        && match before.held {
            Held::Unknown => false,
            Held::Nothing | Held::Refused => true,
            Held::SignIn => who(before) != who(now),
        }
}

/// Whether nothing was ever written in the account's folder.
fn untouched(place: &Place) -> bool {
    let folder = place.folder.as_deref().filter(|_| !place.builtin);
    folder.is_some_and(|folder| {
        std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none())
    })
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

fn did_not_start(name: &str) -> Refusal {
    Refusal::new("failed", format!("{name}'s sign-in could not start."))
}

fn gone() -> Refusal {
    Refusal::new("gone", "This sign-in is over: start it again.")
}

impl<H: Harness> Accounts<H> {
    /// Start a sign-in and answer once its page is there (or it is over).
    /// For an account with one under way it replaces that one; a start with
    /// the `client_ref` of one that is listed, also one that ended a moment
    /// ago, answers it.
    pub async fn start(&self, request: SignInStartRequest) -> Result<SignIn, Refusal> {
        let inner = self.0.clone();
        inner.check(Some(&request.harness))?;
        let shape = inner.shape(&request)?;
        // On a task of its own: whoever asked may leave while the CLI starts,
        // and the shutdown waits for it to be a sign-in all the same.
        let name = inner.spec.name;
        let live = tokio::spawn(async move { inner.started(&request, shape).await });
        let live = live.await.unwrap_or_else(|_| Err(did_not_start(name)))?;
        let sign_in = live.when(|s| s.state != SignInState::Starting).await;
        live.answer(sign_in)
    }

    /// The sign-in: at once, or with a `version` as soon as there is a newer
    /// one or `wait_ms` ran out. One that ended doesn't change any more.
    pub async fn status(&self, request: SignInStatusRequest) -> Result<SignIn, Refusal> {
        self.0.check(Some(&request.harness))?;
        let live = self.0.listed(&request.login_id)?;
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
        let live = inner.listed(&request.login_id)?;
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
        let typed = if value.len() > VALUE_MAX || value.chars().any(char::is_control) {
            Err(format!("That isn't {what}: copy it again."))
        } else {
            inner.harness.input(now.shape, value)
        };
        let value = typed.map_err(|why| {
            let why = told(&why, &[value.to_string()]);
            Refusal::of(&refused_value(now.shape, why))
        })?;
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
        let live = self.0.listed(&request.login_id)?;
        live.stop(false);
        let state = live.ended().await.state;
        Ok(SignInCancelResponse { state })
    }

    /// Stop every sign-in, end their CLIs and remove the accounts made for
    /// them, and wait a while for what is done to other accounts; nothing
    /// starts after this. To await before the worker stops.
    pub async fn shutdown(&self) {
        self.0.closing.send_replace(true);
        // One that is starting has its task after this.
        drop(self.0.starts.write().await);
        let tasks = std::mem::take(&mut *locked(&self.0.tasks));
        for task in tasks {
            let _ = task.await;
        }
        let acts = std::mem::take(&mut *locked(&self.0.acts));
        let acts = async {
            for act in acts {
                let _ = act.await;
            }
        };
        let _ = timeout(self.0.clocks.act, acts).await;
    }
}

impl<H: Harness> Inner<H> {
    fn find(&self, wanted: impl Fn(&Live) -> bool) -> Option<Arc<Live>> {
        let sign_ins = locked(&self.sign_ins);
        // The newest first.
        sign_ins.iter().rev().find(|live| wanted(live)).cloned()
    }

    fn listed(&self, login_id: &str) -> Result<Arc<Live>, Refusal> {
        let login_id = login_id.trim();
        self.find(|live| live.login_id == login_id).ok_or_else(gone)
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

    pub fn going(&self) -> Result<(), Refusal> {
        match *self.closing.borrow() {
            true => Err(Refusal::busy(
                "The worker is stopping: try again in a moment.",
            )),
            false => Ok(()),
        }
    }

    /// The way to sign in a start asks for, the first one by default.
    fn shape(&self, request: &SignInStartRequest) -> Result<Shape, Refusal> {
        let shapes = self.shapes();
        // The rest needs more than typing into the CLI's terminal.
        let run = [Shape::PasteCode, Shape::DeviceCode, Shape::ApiKey];
        let shape = request.shape.or(shapes.first().copied());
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
        Ok(shape)
    }

    /// The sign-in a start asks for: the one its `client_ref` has, or a new one.
    async fn started(
        self: &Arc<Self>,
        request: &SignInStartRequest,
        shape: Shape,
    ) -> Result<Arc<Live>, Refusal> {
        let _start = self.starts.read().await;
        self.going()?;
        let client_ref = given(&request.client_ref);
        // A retry waits here for what the first try makes.
        let _one = match client_ref {
            Some(client_ref) => Some(self.alone(&format!("client_ref {client_ref}")).await?),
            None => None,
        };
        let earlier = client_ref
            .and_then(|wanted| self.find(|live| live.client_ref.as_deref() == Some(wanted)));
        match earlier {
            Some(live) => {
                same_start(&live, self.asked(request), shape)?;
                Ok(live)
            }
            None => self.begin(request, shape).await,
        }
    }

    /// The account a start names: where there is only one, that one also when
    /// it names none.
    fn asked<'a>(&self, request: &'a SignInStartRequest) -> Option<&'a str> {
        given(&request.account).or((!self.multi()).then_some(DEFAULT))
    }

    async fn begin(
        self: &Arc<Self>,
        request: &SignInStartRequest,
        shape: Shape,
    ) -> Result<Arc<Live>, Refusal> {
        self.installed()
            .await
            .map_err(|missing| Refusal::new("not_installed", missing))?;
        let asked = match self.asked(request) {
            Some(account) => Some(self.named(Some(account)).await?),
            None => None,
        };
        // What an earlier try of this start left goes on: no second account.
        let again = match (&asked, given(&request.client_ref)) {
            (None, Some(client_ref)) => {
                let client_ref = client_ref.to_string();
                self.registry(move |registry| registry.made_for(&client_ref))
                    .await?
            }
            _ => None,
        };
        self.sweep().await;
        self.going()?;
        let again = match again {
            Some(id) => self.named(Some(&id)).await.ok(),
            None => None,
        };
        let tried = again.is_some();
        let Some((place, since)) = asked.or(again) else {
            return self.begin_new(request, shape).await;
        };
        let id = place.account.clone();
        let _one = self.alone(&id).await?;
        if let Some(earlier) = self.live_on(&id) {
            earlier.stop(true);
            earlier.ended().await;
        }
        // Another process's is refused here, and its account left alone.
        let hold = self.hold(&id).await?;
        if hold.may_run() {
            return Err(still_running());
        }
        // It may have been taken away until it was held.
        self.still(&id, since).await?;
        let made = {
            let id = id.clone();
            self.registry(move |registry| registry.token(&id)).await?
        };
        let before = self.cli_identity(&place).await;
        if has_one(&before) && !place.builtin {
            // Whose it is: another's when its folder is empty, and when it was
            // made for a sign-in and is the same person as the built-in one.
            let anothers = untouched(&place)
                || (tried || made.is_some()) && {
                    let first = self.cli_identity(&self.place_of(DEFAULT)).await;
                    if first.held == Held::Unknown {
                        let name = self.spec.name;
                        return Err(Refusal::busy(format!(
                            "Nobody could tell just now whose this account's sign-in is: \
                             {name}'s own can't be read. Try again."
                        )));
                    }
                    same_sign_in(&first, &before)
                };
            if anothers {
                return Err(self.one_sign_in());
            }
        }
        self.open(request, place, shape, made, before, hold).await
    }

    /// Before a CLI signs one account out by signing in another: its owner
    /// should have said [`one_store`](crate::Spec::one_store).
    fn one_sign_in(&self) -> Refusal {
        not_supported(&format!(
            "{} keeps one sign-in for the whole computer: signing in another account would take \
             the place of the first one's.",
            self.spec.name
        ))
    }

    async fn begin_new(
        self: &Arc<Self>,
        request: &SignInStartRequest,
        shape: Shape,
    ) -> Result<Arc<Live>, Refusal> {
        if given(&request.client_ref).is_none() {
            return Err(Refusal::new(
                "invalid_input",
                "A new account needs a client_ref: a retry must not make another one.",
            ));
        }
        let (name, color) = (request.name.clone(), request.color.clone());
        let client_ref = given(&request.client_ref).map(str::to_string);
        let New { entry, token, hold } = self
            .registry(move |registry| {
                registry.make(name.as_deref(), color.as_deref(), client_ref.as_deref())
            })
            .await?;
        let _one = self.alone(&entry.id).await?;
        self.tell(ChangeKind::Accounts, Some(&entry.id));
        let place = self.place_of(&entry.id);
        let before = self.cli_identity(&place).await;
        if has_one(&before) {
            // No CLI ran on it: only what the adapter prepared can be there,
            // and the sign-in it seems to have is another's.
            let delete = Delete::Everything;
            self.discard(&hold, &entry.id, &token, delete).await;
            return Err(self.one_sign_in());
        }
        let made = Some(token.clone());
        let started = self
            .open(request, place.clone(), shape, made, before, hold)
            .await;
        if started.is_err()
            && let Ok(hold) = self.hold(&entry.id).await
        {
            // Its CLI may have run, and signed in, by the time that failed.
            let delete = match self.cli_identity(&place).await.held {
                Held::Nothing => Delete::Everything,
                Held::Unknown => Delete::IfEmpty,
                Held::SignIn | Held::Refused => {
                    // Else the next look keeps it.
                    let _ = self.keep(&entry.id, Some(token)).await;
                    return started;
                }
            };
            self.discard(&hold, &entry.id, &token, delete).await;
        }
        started
    }

    /// Start the CLI on an account that is held, and the task that follows it.
    async fn open(
        self: &Arc<Self>,
        request: &SignInStartRequest,
        place: Place,
        shape: Shape,
        made: Option<String>,
        before: Identity,
        mut hold: Hold,
    ) -> Result<Arc<Live>, Refusal> {
        // Whom the person sees on the account, who may not be the CLI's.
        let email = match place.builtin {
            true => self.identity(&place).await.email,
            false => before.email.clone(),
        };
        let command = self.command(&place, shape, email.clone()).await?;
        self.going()?;
        let (name, expires) = (self.spec.name, self.spec.expires);
        let opened = tokio::task::spawn_blocking(move || {
            let open = || Terminal::open(command).map_err(|DidNotStart| did_not_start(name));
            let opened = hold.start(expires, open, |(terminal, _)| terminal.group())?;
            Ok((opened, hold))
        })
        .await;
        let ((terminal, output), hold) =
            opened.unwrap_or_else(|_| Err(did_not_start(self.spec.name)))?;
        let sign_in = SignIn {
            login_id: uuid::Uuid::new_v4().to_string(),
            harness: self.spec.id.into(),
            account: place.account.clone(),
            new: made.is_some(),
            shape,
            state: SignInState::Starting,
            version: 1,
            expires_at_ms: now_ms() + self.spec.expires.as_millis() as u64,
            url: None,
            user_code: None,
            interval_s: None,
            browser: None,
            browser_url: None,
            email,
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
            asked: self.asked(request).map(str::to_string),
            shown: watch::Sender::new(sign_in),
            asks,
            next: Mutex::default(),
        });
        locked(&self.sign_ins).push(live.clone());
        self.tell_sign_in(&live.account, &live.login_id, SignInState::Starting);
        let task = Task {
            place,
            shape,
            made,
            make_default: request.make_default.unwrap_or(false) && self.multi(),
            before,
            terminal,
            output,
            asks: asked,
            hold,
        };
        let task = tokio::spawn(self.clone().run(live.clone(), task));
        let mut tasks = locked(&self.tasks);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task);
        Ok(live)
    }

    /// The command that signs `place` in.
    async fn command(
        self: &Arc<Self>,
        place: &Place,
        shape: Shape,
        email: Option<String>,
    ) -> Result<Command, Refusal> {
        let place = place.clone();
        let command = self
            .ask(self.clocks.answer, move |inner| async move {
                let command = move || inner.harness.command(&place, shape, email.as_deref());
                tokio::task::spawn_blocking(command).await
            })
            .await;
        command.and_then(Result::ok).unwrap_or_else(|| {
            let name = self.spec.name;
            Err(Refusal::busy(format!(
                "{name}'s sign-in took too long to start."
            )))
        })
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
            made,
            make_default,
            before,
            terminal,
            output,
            asks,
            mut hold,
        } = task;
        let stopped = matches!(end, End::Stopped { .. });
        let replaced = matches!(end, End::Stopped { replaced: true });
        // The CLI goes, and its last words may still say how it ended.
        let printed = last_words(terminal, output, screen, self.clocks.stop).await;
        let hold = tokio::task::spawn_blocking(move || {
            hold.over();
            hold
        })
        .await
        .ok();
        let end = self.ended(shape, end, &printed, &secrets, &live);
        let identity = self.cli_identity(&place).await;
        let held = identity.held;
        let gained = gained(&before, &identity);
        let (state, problem) = match end {
            // Whatever it said last: the account has a sign-in it had not.
            _ if gained => (SignInState::Done, None),
            End::Done if stopped && held != Held::SignIn => (SignInState::Cancelled, None),
            End::Done => self.done(held),
            End::Broken(state, problem) => (state, Some(problem)),
            End::Stopped { .. } => (SignInState::Cancelled, None),
        };
        // An account nobody saw a page for goes at once, and one whose person
        // gave up; else it stays a moment for another try.
        let seen = live.state() != SignInState::Starting;
        let mut result = None;
        let mut left = None;
        if state == SignInState::Done {
            self.signed_in(&place).await;
            // A person who cancelled it asked for no default any more, and
            // nobody can tell that one that can't be read works.
            let make_default = make_default && !stopped && held == Held::SignIn;
            let created = made.is_some();
            if let Err(token) = self.keep(&place.account, made).await {
                left = Some(token);
            }
            result = Some(self.settle(&place, created, make_default, identity).await);
        } else if let Some(token) = made {
            if replaced || (seen && !stopped) {
                self.wait_for_another(&place.account, &token).await;
                left = (!replaced).then_some(token);
            } else if let Some(hold) = hold.as_ref().filter(|_| held == Held::Nothing) {
                self.discard(hold, &place.account, &token, Delete::Everything)
                    .await;
            }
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
        if state == SignInState::Done {
            self.forget(&place.account);
        }
        // Whoever waited for the end may have the account.
        drop(hold);
        // One that failed before its page is told to its start only: the same
        // client may go on at once, with its account if that had to stay.
        let told = seen || state != SignInState::Failed;
        if !told {
            self.unlist(&live);
        }
        self.show(&live, |sign_in| {
            sign_in.state = state;
            sign_in.problem = problem;
            sign_in.result = result;
        });
        // What was asked meanwhile is answered by the end.
        drop(asks);
        drop(ending);
        if state == SignInState::Done {
            self.tell(ChangeKind::Accounts, Some(&place.account));
        }
        if told {
            let _ = timeout(self.clocks.linger, self.closed()).await;
        }
        if let Some(token) = left {
            // Nobody tries again on a worker that stops.
            let until = match *self.closing.borrow() {
                true => u64::MAX,
                false => now_ms(),
            };
            self.settle_left(&place.account, &token, until).await;
        }
        self.unlist(&live);
    }

    async fn signed_in(self: &Arc<Self>, place: &Place) {
        let place = place.clone();
        self.ask(self.clocks.answer, |inner| async move {
            inner.harness.signed_in(&place).await
        })
        .await;
    }

    fn unlist(&self, live: &Arc<Live>) {
        locked(&self.sign_ins).retain(|other| !Arc::ptr_eq(other, live));
    }

    /// The CLI says it signed in: what the account holds says whether it did.
    fn done(&self, held: Held) -> (SignInState, Option<Problem>) {
        let name = self.spec.name;
        let nothing = |why: String| (SignInState::Failed, Some(problem("failed", why)));
        match held {
            Held::SignIn => (SignInState::Done, None),
            // Not a failure: a second try would only sign in over it.
            Held::Unknown => {
                let why = format!(
                    "{name} says it signed in, but its sign-in can't be read on this computer."
                );
                let problem = Problem {
                    retry: RetryHint::None,
                    ..problem("unreadable", why)
                };
                (SignInState::Done, Some(problem))
            }
            Held::Nothing => nothing(format!(
                "{name} said it signed in, but this account has no sign-in."
            )),
            Held::Refused => nothing(format!(
                "{name} said it signed in, but this account's sign-in is still refused."
            )),
        }
    }

    /// Leave an account made for a sign-in alone for a moment.
    async fn wait_for_another(&self, id: &str, token: &str) {
        let (account, token) = (id.to_string(), token.to_string());
        let until = now_ms() + self.clocks.linger.as_millis() as u64;
        let waits = self
            .registry(move |registry| registry.wait(&account, &token, until))
            .await;
        if let Err(error) = waits {
            tracing::warn!(
                family = self.spec.id,
                account = id,
                error = error.message,
                "an unfinished sign-in could not be written down"
            );
        }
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
        let mut may_read = printed_at;
        let mut presses = 0;
        // Where a link that may go on begins, and since when.
        let mut arriving: Option<(usize, Instant)> = None;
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
                    may_read = Instant::now() + READ_EVERY;
                    let mut printed = screen.printed(None, quiet);
                    arriving = printed.arriving().map(|link| match arriving {
                        Some((same, since)) if same == link => (link, since),
                        _ => (link, Instant::now()),
                    });
                    if arriving.is_some_and(|(_, since)| since.elapsed() >= ARRIVING) {
                        printed = screen.printed(None, true);
                    }
                    match self.harness.read(task.shape, &printed) {
                        Said::Page(page) if !page.url.as_deref().is_none_or(is_page) => {
                            return End::Broken(SignInState::Failed, problem(
                                "failed",
                                format!("{name} gave an address that isn't a web page's."),
                            ));
                        }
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
                        read_at = Some(((printed_at + READ_AFTER).max(may_read), false));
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

    /// The account has its sign-in: it stays. One that can't be written down
    /// as such is told by its mark, and remembered: it stays whatever it holds
    /// when it is looked at again ([`Inner::settle_left`]).
    async fn keep(&self, id: &str, made: Option<String>) -> Result<(), String> {
        let kept = self.insist(|| {
            let id = id.to_string();
            self.registry(move |registry| registry.keep(&id))
        });
        if let Err(error) = kept.await {
            self.not_written(id, &error);
            if let Some(token) = made {
                locked(&self.keeps).insert(id.into(), token.clone());
                return Err(token);
            }
        }
        Ok(())
    }

    /// Try to write something down for a moment: another process may have the
    /// accounts, or the disk be full.
    async fn insist<T, F>(&self, write: impl Fn() -> F) -> Result<T, Refusal>
    where
        F: Future<Output = Result<T, Refusal>>,
    {
        let until = Instant::now() + self.clocks.answer;
        loop {
            match write().await {
                Err(_) if Instant::now() < until => tokio::time::sleep(TRY_EVERY).await,
                written => return written,
            }
        }
    }

    pub fn not_written(&self, id: &str, error: &Refusal) {
        tracing::warn!(
            family = self.spec.id,
            account = id,
            error = error.message,
            "a new sign-in could not be written down"
        );
    }

    /// What a sign-in that is done tells, once its account is the default when
    /// that was asked: `default` is how it is, also when that failed.
    async fn settle(
        &self,
        place: &Place,
        created: bool,
        make_default: bool,
        identity: Identity,
    ) -> SignInResult {
        if make_default && let Err(error) = self.insist(|| self.make_default(&place.account)).await
        {
            self.not_written(&place.account, &error);
        }
        let book = self.registry(|registry| registry.read()).await.ok();
        let entry = book.as_ref().and_then(|book| book.get(&place.account));
        SignInResult {
            account: place.account.clone(),
            created,
            default: book
                .as_ref()
                .is_some_and(|book| book.default() == place.account),
            name: entry.map_or_else(|| self.spec.name.into(), |entry| entry.name.clone()),
            email: identity.email,
            organization: identity.organization,
            plan: identity.plan,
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
