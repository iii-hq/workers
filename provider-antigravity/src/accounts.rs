//! The account agy is signed in with, for `harness::accounts::*` (harness-hub
//! contract §5, P42): one per computer (D6), signed in and out
//! by agy's own commands, its usage the provider's quota reading. The rest of
//! an accounts owner is `crates/harness-accounts`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use iii_harness_accounts::wire::{
    AccountUsage, ChangeKind, Refusal, Shape, UsageError, UsageErrorCode,
    UsageWindow as AccountWindow, WindowGroup, WindowKind,
};
use iii_harness_accounts::{
    Accounts, Command, Harness, Held, Identity, Page, Place, Printed, Said, Spec,
};
use llm_router::types::events::{ErrorKind, UsageWindow};
use regex::Regex;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::AbortHandle;

use crate::antigravity::{
    QuotaGroup, SIGN_IN_ENV, agy_output, agy_version, setup_error, shell_word, too_old,
};
use crate::provider::{Provider, QuotaReading};
use crate::{PROVIDER_ID, WORKER_ID, host, lock, now_ms};

/// `provider::antigravity::accounts::*` and `on-changed`.
pub const ACCOUNTS_PREFIX: &str = "provider::antigravity";

/// How long a look is believed: only a new one sees a sign-in or a sign-out
/// made at a terminal, and it is cheap.
const LOOKED_FOR: Duration = Duration::from_secs(5);
/// How long one that couldn't tell is: it may have taken all its time.
const UNKNOWN_FOR: Duration = Duration::from_secs(25);
/// `agy login --status` takes 0.2–0.5 s, and 5 s when the keyring hangs.
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a caller waits for it; it goes on for the next one.
const STATUS_WAIT: Duration = Duration::from_secs(4);
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(12);
/// agy leaves the keyring alone for this long after it hung, and says nothing.
const KEYRING_AVOIDED_FOR: Duration = Duration::from_secs(3_600);
/// `agy login` waits this long for a code, then ends (D253).
const EXPIRES: Duration = Duration::from_secs(5 * 60);
const MESSAGE_MAX_CHARS: usize = 300;
/// agy's `state`: 16 random bytes in base64url.
const STATE_CHARS: usize = 22;

static KEYRING_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)keyring.*(failed|timed out)|failed.*keyring").expect("valid regex")
});
/// No keyring at all on this computer: agy keeps its sign-in in a file.
static NO_KEYRING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)was not provided by any \.service files|no D-Bus session bus")
        .expect("valid regex")
});
static NETWORK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bdial (tcp|udp)\b|no such host|network is unreachable|connection (refused|reset)|i/o timeout|TLS handshake|proxyconnect|timed out|deadline exceeded")
        .expect("valid regex")
});
/// Codes and accounts Google said no to; agy ends, so only a new page helps.
static REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)invalid_grant|state mismatch|access_denied|denied in the browser")
        .expect("valid regex")
});
static OLD_AGY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)unknown (command|flag)|flag provided but not defined").expect("valid regex")
});
/// The last thing `agy login` may ask, once the code was good. The whole
/// question: cut after `(1-1`, twelve plans would be one.
static PLAN_MENU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Enter plan number \(1-(\d+), or q to cancel\):").expect("valid regex")
});
/// Choices with numbers, or a line left open for an answer.
static QUESTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\W*1[.)] \S|[:?>)\]] *\z").expect("valid regex"));
/// An API key or ADC has no usage of its own, nor has every plan.
static NO_USAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)usage is not available|no quota summary is available").expect("valid regex")
});

pub struct AgyAccount {
    provider: Arc<Provider>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// Moves when the sign-in may have changed: what was read before is old.
    turn: u64,
    reading: Option<Reading>,
    running: Option<Running>,
    /// Whose the usage is, as the last look that could tell found them.
    who: Option<Who>,
    /// When that look began.
    found_at: i64,
    /// The last usage that could be read, for one that can't.
    usage: Option<AccountUsage>,
    version: Option<Version>,
    /// How much a sign-in had printed when it asked something unknown.
    asked: Option<usize>,
}

/// Whether agy is signed in, and as whom.
type Who = (bool, Option<String>);

/// Whose account a look found: one nobody could check doesn't say, nor does
/// a sign-in Google refuses, which is still the same person's.
fn who(identity: &Identity) -> Option<Who> {
    matches!(identity.held, Held::SignIn | Held::Nothing)
        .then(|| (identity.held == Held::SignIn, identity.email.clone()))
}

/// Who agy is signed in as, and what that was read from.
struct Reading {
    turn: u64,
    bin: String,
    at: i64,
    identity: Identity,
}

struct Running {
    turn: u64,
    bin: String,
    done: Shared<BoxFuture<'static, Identity>>,
    task: AbortHandle,
}

/// agy updates itself: its version, for as long as its file is the same.
#[derive(Clone)]
struct Version {
    file: PathBuf,
    modified: Option<SystemTime>,
    version: Option<String>,
}

impl AgyAccount {
    pub fn new(provider: Arc<Provider>) -> Self {
        Self {
            provider,
            state: Arc::default(),
        }
    }

    pub fn provider(&self) -> &Arc<Provider> {
        &self.provider
    }

    /// Stops a look in flight, when the worker stops.
    pub fn close(&self) {
        if let Some(running) = &lock(&self.state).running {
            running.task.abort();
        }
    }

    fn bin(&self) -> String {
        self.provider.agent().binary().path
    }

    /// The sign-in may be another one now.
    fn touch(&self) {
        lock(&self.state).turn += 1;
    }

    /// Somebody signed in or out here: what was read of the account is
    /// nobody's.
    fn forget(&self) {
        let mut state = lock(&self.state);
        state.who = None;
        state.usage = None;
        self.provider.forget_quota();
    }

    /// The last look, for as long as it is believed and nothing was done
    /// here since.
    fn fresh(&self, bin: &str) -> Option<Identity> {
        let state = lock(&self.state);
        let reading = state
            .reading
            .as_ref()
            .filter(|reading| reading.bin == bin && reading.turn == state.turn)?;
        let good_for = match reading.identity.held {
            Held::Unknown => UNKNOWN_FOR,
            _ => LOOKED_FOR,
        };
        (now_ms() - reading.at < good_for.as_millis() as i64).then(|| reading.identity.clone())
    }

    /// Who agy is signed in as, read now: the look in flight when it began
    /// after the last change, else a new one.
    fn look(&self, bin: &str) -> Shared<BoxFuture<'static, Identity>> {
        let mut state = lock(&self.state);
        if let Some(running) = &state.running
            && running.bin == bin
            && running.turn == state.turn
            && !running.task.is_finished()
        {
            return running.done.clone();
        }
        let turn = state.turn;
        let (shared, provider, bin) = (self.state.clone(), self.provider.clone(), bin.to_string());
        let task = tokio::spawn({
            let bin = bin.clone();
            async move {
                let at = now_ms();
                let identity = ask(&shared, &provider, &bin).await;
                keep(
                    &shared,
                    &provider,
                    Reading {
                        turn,
                        bin,
                        at,
                        identity: identity.clone(),
                    },
                );
                identity
            }
        });
        let abort = task.abort_handle();
        let done = async move { task.await.unwrap_or_default() }
            .boxed()
            .shared();
        state.running = Some(Running {
            turn,
            bin,
            done: done.clone(),
            task: abort,
        });
        done
    }
}

/// Write a look down, unless a later one was already.
fn keep(state: &Mutex<State>, provider: &Provider, reading: Reading) {
    let mut state = lock(state);
    if state
        .reading
        .as_ref()
        .is_some_and(|last| (last.turn, last.at) > (reading.turn, reading.at))
    {
        return;
    }
    if let Some(who) = who(&reading.identity) {
        state.found_at = reading.at;
        // Also the first one found: whose the quota before was, nobody knows.
        if state.who.as_ref() != Some(&who) {
            state.who = Some(who);
            state.usage = None;
            provider.forget_quota();
        }
    }
    state.reading = Some(reading);
}

async fn ask(state: &Mutex<State>, provider: &Provider, bin: &str) -> Identity {
    if version_of(state, bin)
        .await
        .is_some_and(|version| too_old(&version))
    {
        // It has no way to say: what its last listing or turn proved.
        return match provider.proof(bin) {
            Some(true) => Identity {
                held: Held::SignIn,
                ..Identity::default()
            },
            Some(false) => Identity::signed_out(),
            None => Identity::default(),
        };
    }
    let Ok(output) = agy_output(bin, &["login", "--status"], STATUS_TIMEOUT).await else {
        return Identity::default();
    };
    signed_in_as(
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
        keyring_avoided(provider.agent().data_dir()).await,
    )
}

/// What `agy login --status` says (1.6.1). It looks in the keyring, then in
/// its file, and asks Google whether the sign-in still works. A keyring it
/// couldn't open may hold one: that is not "signed out".
fn signed_in_as(ok: bool, stdout: &str, stderr: &str, keyring_avoided: bool) -> Identity {
    let signed_in = || Identity {
        held: Held::SignIn,
        ..Identity::default()
    };
    if ok {
        let said = stdout
            .lines()
            .find_map(|line| line.trim().strip_prefix("Signed in"))
            .unwrap_or_default();
        // "as ana@studio.example (Google OAuth).", "via Gemini API key (GEMINI_API_KEY)."
        let what = |rest: &str| {
            let name = rest.split(" (").next().unwrap_or_default();
            name.trim_end_matches('.').trim().to_string()
        };
        return Identity {
            email: said
                .strip_prefix(" as ")
                .map(what)
                .filter(|email| email.contains('@')),
            plan: said
                .strip_prefix(" via ")
                .map(what)
                .filter(|how| !how.is_empty()),
            ..signed_in()
        };
    }
    if stderr.contains("expired or revoked") {
        return Identity {
            held: Held::Refused,
            ..Identity::default()
        };
    }
    // A computer without a keyring says so on every look; one that is locked
    // or hangs may have the sign-in.
    let unread = keyring_avoided
        || stderr
            .lines()
            .any(|line| KEYRING_FAILED.is_match(line) && !NO_KEYRING.is_match(line));
    let nothing = stderr.contains("not signed in") || stderr.contains("are not configured");
    match nothing && !unread {
        true => Identity::signed_out(),
        // "could not verify saved credentials": there is one, but no network.
        false => Identity::default(),
    }
}

/// agy found the keyring hanging within the last hour and doesn't look there.
async fn keyring_avoided(data_dir: &Path) -> bool {
    let marker = data_dir
        .join("cache")
        .join("antigravity-keyring-unavailable");
    let modified = tokio::fs::metadata(marker)
        .await
        .and_then(|file| file.modified());
    modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age < KEYRING_AVOIDED_FOR))
}

async fn version_of(state: &Mutex<State>, bin: &str) -> Option<String> {
    let file = find(bin).ok()?;
    let modified = std::fs::metadata(&file)
        .and_then(|file| file.modified())
        .ok();
    let known = lock(state).version.clone();
    if let Some(known) = known
        && known.file == file
        && known.modified == modified
    {
        return known.version;
    }
    let (version, _) = agy_version(bin).await;
    if version.is_some() {
        lock(state).version = Some(Version {
            file,
            modified,
            version: version.clone(),
        });
    }
    version
}

fn update_first(version: &str, bin: &str, host: &str) -> String {
    format!(
        "The Antigravity CLI on {host} ({version}) can't be signed in from here: run `{} update` in a terminal there, then try again.",
        shell_word(bin)
    )
}

/// The file agy runs from, or why it can't: a bare name is looked for on PATH.
fn find(bin: &str) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let usable = |file: &Path| {
        let meta = std::fs::metadata(file)?;
        match meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            true => Ok(file.to_path_buf()),
            false => Err(std::io::Error::from_raw_os_error(libc::EACCES)),
        }
    };
    if bin.contains('/') {
        return usable(Path::new(bin));
    }
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .find_map(|folder| usable(&folder.join(bin)).ok())
        .ok_or_else(|| std::io::ErrorKind::NotFound.into())
}

/// What `agy login --no-browser` said (1.6.1): the page, a menu of plans once
/// the code was good, and how it ended.
fn said(printed: &Printed, bin: &str, host: &str) -> Said {
    let answer = printed.answer();
    if let Some(exit) = printed.exit() {
        if exit.success() {
            return Said::Nothing;
        }
        let Some(error) = answer
            .lines()
            .rev()
            .find_map(|line| line.trim().strip_prefix("Error:"))
        else {
            // It says why on that line; one that died has only its question.
            return Said::Failed(format!(
                "agy stopped before it answered on {host}: get a new link and try again."
            ));
        };
        return failed(error.trim(), bin, host);
    }
    if let Some(menu) = PLAN_MENU.captures(answer) {
        return match &menu[1] {
            "1" => Said::Press("1\r".into()),
            plans => Said::Failed(format!(
                "This account has {plans} Antigravity plans, and only a terminal can choose one: run `{} login` on {host}.",
                shell_word(bin)
            )),
        };
    }
    match printed.link(is_google) {
        Some(url) => Said::Page(Page {
            url: Some(url),
            ..Page::default()
        }),
        None => Said::Nothing,
    }
}

/// Whether agy asks something after the code went in.
fn asks(printed: &Printed) -> bool {
    let answer = printed.answer();
    printed.exit().is_none() && answer.len() < printed.text().len() && QUESTION.is_match(answer)
}

/// Google's sign-in, or its page for a company's accounts, whole: with what it
/// can't do without, to the end of `state`, agy's last parameter (1.6.1). One
/// cut by a CLI that wraps its own text is none, so it waits for the rest.
fn is_google(link: &str) -> bool {
    let (page, query) = link.split_once('?').unwrap_or((link, ""));
    let length = |name: &str| {
        query
            .split('&')
            .filter_map(|part| part.split_once('='))
            .find(|(key, _)| *key == name)
            .map_or(0, |(_, value)| value.len())
    };
    ["https://accounts.google.com/", "https://auth.cloud.google/"]
        .iter()
        .any(|google| page.starts_with(google))
        && ["client_id", "redirect_uri", "response_type"]
            .iter()
            .all(|name| length(name) > 0)
        && length("state") >= STATE_CHARS
}

fn failed(error: &str, bin: &str, host: &str) -> Said {
    if error.contains("login timed out") {
        return Said::Expired;
    }
    if REFUSED.is_match(error) {
        return Said::Refused(
            "Google didn't accept that code. Get a new link and try again.".into(),
        );
    }
    if NETWORK.is_match(error) {
        return Said::Failed(unreachable(host));
    }
    if error.contains("no plan found") {
        return Said::Failed(format!(
            "Google has no Antigravity plan for this account. Run `{}` in a terminal on {host} for the other ways to pay.",
            shell_word(bin)
        ));
    }
    if OLD_AGY.is_match(error) {
        return Said::Failed(update_first("too old", bin, host));
    }
    // Its own last line.
    Said::Nothing
}

fn unreachable(host: &str) -> String {
    format!("{host} can't reach Google: check its connection, then try again.")
}

/// The contract's usage of a quota reading (§6.2): each bucket is a window of
/// its group of models. `None` when agy has no usage to tell.
fn usage_of(reading: QuotaReading, last: Option<AccountUsage>, host: &str) -> Option<AccountUsage> {
    let as_of_ms = u64::try_from(reading.read_at_ms).unwrap_or_default();
    let Some(error) = reading.error else {
        return Some(AccountUsage {
            as_of_ms,
            windows: windows(&reading.groups),
            plan: None,
            extra: None,
            credits: None,
            error: None,
        });
    };
    if NO_USAGE.is_match(&error) {
        return None;
    }
    let (code, message) = match reading.error_kind {
        Some(ErrorKind::AuthExpired) => (
            UsageErrorCode::NotSignedIn,
            format!("agy isn't signed in on {host}."),
        ),
        Some(ErrorKind::RateLimited) => (
            UsageErrorCode::RateLimited,
            "Google asked for fewer questions: the usage is read again later.".into(),
        ),
        _ if NETWORK.is_match(&error) => (UsageErrorCode::Network, unreachable(host)),
        _ => (UsageErrorCode::Unreadable, clipped(&error)),
    };
    Some(AccountUsage {
        error: Some(UsageError { code, message }),
        ..last.unwrap_or(AccountUsage {
            as_of_ms,
            windows: Vec::new(),
            plan: None,
            extra: None,
            credits: None,
            error: None,
        })
    })
}

fn windows(groups: &[QuotaGroup]) -> Vec<AccountWindow> {
    let window = |group: &QuotaGroup, bucket: &crate::antigravity::QuotaBucket| {
        // `gemini-5h`, `3p-weekly`: the id says the group.
        let id = bucket.id.rsplit_once('-').map_or(&*bucket.id, |(id, _)| id);
        let name = match group.name.is_empty() {
            true => id,
            false => &group.name,
        };
        AccountWindow {
            kind: match bucket.window {
                UsageWindow::FiveHour => WindowKind::FiveHour,
                _ => WindowKind::Week,
            },
            model: None,
            group: Some(WindowGroup {
                id: id.into(),
                name: name.into(),
            }),
            // Two decimals: 1 − 0.9 is 0.09999999999999998.
            used_percent: ((1.0 - bucket.remaining_fraction) * 10_000.0).round() / 100.0,
            resets_at_ms: bucket.resets_at_ms,
            reset_since_read: None,
        }
    };
    groups
        .iter()
        .flat_map(|group| {
            group
                .buckets
                .iter()
                .map(move |bucket| window(group, bucket))
        })
        .collect()
}

/// agy's words on one line, as much as a card shows.
fn clipped(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MESSAGE_MAX_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

impl Harness for AgyAccount {
    fn spec(&self) -> Spec {
        Spec {
            id: PROVIDER_ID,
            name: "Antigravity",
            worker: WORKER_ID,
            // acp-client's `agy acp` uses the same sign-in.
            runs: &["antigravity", "acp-antigravity"],
            shapes: &[Shape::PasteCode],
            pin: &[],
            one_store: true,
            usage_every: Some(Duration::from_secs(300)),
            expires: EXPIRES,
            sign_out: true,
            credential: false,
        }
    }

    /// One account: agy has one sign-in per user of the computer (D6).
    fn root(&self) -> Option<PathBuf> {
        None
    }

    fn builtin_folder(&self) -> Option<PathBuf> {
        Some(self.provider.agent().data_dir().to_path_buf())
    }

    fn installed(&self) -> Result<(), String> {
        let bin = self.bin();
        find(&bin)
            .map(drop)
            .map_err(|error| setup_error(&error, &bin, &host()))
    }

    async fn identity(&self, _place: &Place) -> Identity {
        let bin = self.bin();
        if let Some(identity) = self.fresh(&bin) {
            return identity;
        }
        tokio::time::timeout(STATUS_WAIT, self.look(&bin))
            .await
            .unwrap_or_default()
    }

    /// The quota of whom the account says it is: only one that was read before
    /// a look that found them. What is read while somebody else signs in at a
    /// terminal, or while nobody can say who it is, is nobody's.
    async fn usage(&self, place: &Place) -> Option<AccountUsage> {
        // Once more for whoever is first found while it was read.
        for _ in 0..2 {
            self.identity(place).await;
            let (told, found_at) = {
                let state = lock(&self.state);
                (state.who.clone(), state.found_at)
            };
            let reading = self.provider.quota().await;
            if reading
                .as_ref()
                .is_some_and(|reading| reading.read_at_ms > found_at)
            {
                // Not a look that began before it either.
                self.touch();
                self.identity(place).await;
            }
            let mut state = lock(&self.state);
            if state.who != told {
                match told {
                    Some(_) => return None,
                    None => continue,
                }
            }
            let reading = reading?;
            let theirs = told.is_some() && reading.read_at_ms <= state.found_at;
            if reading.error.is_none() && !theirs {
                return state.usage.clone();
            }
            let usage = usage_of(reading, state.usage.clone(), &host())?;
            if usage.error.is_none() {
                state.usage = Some(usage.clone());
            }
            return Some(usage);
        }
        None
    }

    /// The documented command, which prints the page wherever it runs (D250):
    /// without `--no-browser` it opens one on this computer when it can, and
    /// `agy acp --login` also refuses while a sign-in is active.
    fn command(
        &self,
        _place: &Place,
        _shape: Shape,
        _email: Option<&str>,
    ) -> Result<Command, Refusal> {
        let bin = self.bin();
        let file = find(&bin)
            .map_err(|error| Refusal::new("failed", setup_error(&error, &bin, &host())))?;
        // The crate asks on a thread that may block.
        let version = Handle::current().block_on(version_of(&self.state, &bin));
        if let Some(version) = version.filter(|version| too_old(version)) {
            return Err(Refusal::new(
                "failed",
                update_first(&version, &bin, &host()),
            ));
        }
        self.touch();
        lock(&self.state).asked = None;
        // The keyring and the sign-in mode a turn's agy sees, or it would
        // look elsewhere for this sign-in.
        let command = Command::new(file).args(["login", "--no-browser"]).keyring();
        Ok(SIGN_IN_ENV
            .iter()
            .filter_map(|name| Some((*name, std::env::var_os(name)?)))
            .fold(command, |command, (name, value)| command.env(name, value)))
    }

    fn read(&self, _shape: Shape, printed: &Printed) -> Said {
        self.touch();
        if printed.exit().is_some_and(|exit| exit.success()) {
            self.forget();
        }
        let (bin, host) = (self.bin(), host());
        let said = said(printed, &bin, &host);
        if !matches!(said, Said::Nothing | Said::Page(_)) {
            return said;
        }
        // The crate reads the screen again once nothing more comes: a
        // question that is still the last thing there waits for an answer.
        let asked = asks(printed).then(|| printed.text().len());
        let before = std::mem::replace(&mut lock(&self.state).asked, asked);
        match asked.is_some() && asked == before {
            true => Said::Failed(format!(
                "agy asked something only a terminal can answer: run `{} login` on {host}.",
                shell_word(&bin)
            )),
            false => said,
        }
    }

    fn input(&self, _shape: Shape, value: &str) -> Result<String, String> {
        self.touch();
        code(value)
    }

    async fn sign_out(&self, place: &Place) -> Result<(), Refusal> {
        let bin = self.bin();
        if let Some(version) = version_of(&self.state, &bin).await
            && too_old(&version)
        {
            return Err(Refusal::new(
                "failed",
                update_first(&version, &bin, &host()),
            ));
        }
        let output = agy_output(&bin, &["logout"], LOGOUT_TIMEOUT).await;
        self.touch();
        // Never its word for it: without a keyring agy removes its file, then
        // fails; past one it couldn't open, it says it did; and one stopped at
        // its limit may have.
        let held = self.identity(place).await.held;
        if held == Held::Nothing {
            self.forget();
            return Ok(());
        }
        let host = host();
        let why = match output {
            Err(error) => error.message,
            Ok(output) if output.status.success() && held == Held::Unknown => format!(
                "agy says it signed out, but its sign-in can't be read on {host} to make sure."
            ),
            Ok(output) if output.status.success() => {
                format!("agy says it signed out, but it is still signed in on {host}.")
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let error = stderr
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("Error:"))
                    .unwrap_or(&stderr);
                clipped(&format!("agy didn't sign out: {}", error.trim()))
            }
        };
        Err(Refusal::new("failed", why))
    }
}

/// The code Google's last page shows, or that page's whole address, which agy
/// takes too. What can't be either never reaches agy: it ends on a wrong one,
/// and the link is lost.
fn code(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() || value.contains(char::is_whitespace) {
        return Err(
            "That isn't the code: copy it from Google's page, with the Copy button.".into(),
        );
    }
    let link = value.contains("://");
    let has_code = value.split(['?', '&', '#']).skip(1).any(|part| {
        part.strip_prefix("code=")
            .is_some_and(|code| !code.is_empty())
    });
    if link && !has_code {
        return Err(
            "That address has no code: finish signing in on Google's page, then copy the code it shows."
                .into(),
        );
    }
    Ok(value.to_string())
}

/// After a sign-in or a sign-out agy lists other models, or none: list them
/// again, as Check again does, so turns and `status` follow.
pub fn follow(accounts: &Accounts<AgyAccount>) {
    let mut changes = accounts.changes();
    let provider = accounts.harness().provider.clone();
    tokio::spawn(async move {
        loop {
            match changes.recv().await {
                Ok(event) if event.change == ChangeKind::Accounts => provider.redeclare(),
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => provider.redeclare(),
                Err(RecvError::Closed) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::antigravity::parse_usage;

    const PAGE: &str = "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=demo.apps.googleusercontent.com&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=openid&state=ZGVtby1zdGF0ZS0xNi1ieQ";

    /// `agy login --no-browser` up to its question, as its terminal shows it.
    fn asked() -> Printed {
        Printed::of(&format!(
            "Open this URL in a browser to sign in with Google:\r\n\r\n  {PAGE}\r\n\r\nPaste the authorization code (or full callback URL) and press Enter:\r\n"
        ))
    }

    fn read(printed: &Printed) -> Said {
        said(printed, "/opt/agy", "studio-mac")
    }

    /// `Said` has no `Debug`: it may hold the link.
    fn message(said: Said) -> String {
        match said {
            Said::Refused(message) => format!("refused: {message}"),
            Said::Failed(message) => format!("failed: {message}"),
            Said::Expired => "expired".into(),
            Said::Nothing => "nothing".into(),
            Said::Press(keys) => format!("press {keys:?}"),
            Said::Page(_) => "page".into(),
            _ => "else".into(),
        }
    }

    #[test]
    fn the_page_is_googles_and_whole() {
        let Said::Page(page) = read(&asked()) else {
            panic!("no page");
        };
        assert!(page.url.as_deref() == Some(PAGE));
        let other = Printed::of("Read https://antigravity.google/docs first\r\n");
        assert_eq!(message(read(&other)), "nothing");
        assert!(is_google(&PAGE.replace(
            "accounts.google.com/o/oauth2/auth",
            "auth.cloud.google/authorize"
        )));
        assert!(!is_google(
            &PAGE.replace("accounts.google.com", "accounts.google.example")
        ));
    }

    #[test]
    fn a_page_cut_anywhere_is_never_shown() {
        // At each parameter, and at every character between.
        for cut in 0..PAGE.len() {
            assert!(!is_google(&PAGE[..cut]), "{}", &PAGE[..cut]);
        }
        for name in ["client_id", "redirect_uri", "response_type", "state"] {
            assert!(
                !is_google(&PAGE.replace(&format!("{name}="), "other=")),
                "{name}"
            );
        }
        // As a CLI that wraps its own text prints it: joined whole, or waited for.
        let mut joined = 0;
        for cut in "https://accounts.google.com/".len()..PAGE.len() {
            let (line, rest) = PAGE.split_at(cut);
            let wrapped = Printed::of(&format!(
                "Open this URL in a browser:\r\n\r\n  {line}\r\n{rest}\r\n\r\nPaste the authorization code:\r\n"
            ));
            match read(&wrapped) {
                Said::Page(page) => {
                    assert!(page.url.as_deref() == Some(PAGE), "cut at {line}");
                    joined += 1;
                }
                said => assert_eq!(message(said), "nothing"),
            }
        }
        assert!(joined > 0);
    }

    #[test]
    fn one_plan_is_chosen_and_several_are_a_persons_to_choose() {
        let menu = |plans: &str, count: usize| {
            asked().then(&format!(
                "Select a plan for ana@studio.example:\r\n{plans}Enter plan number (1-{count}, or q to cancel): "
            ))
        };
        let one = menu("  1. g1-pro-tier\r\n", 1);
        assert_eq!(message(read(&one)), r#"press "1\r""#);
        let two = menu("  1. g1-pro-tier\r\n  2. standard-tier\r\n", 2);
        assert_eq!(
            message(read(&two)),
            "failed: This account has 2 Antigravity plans, and only a terminal can choose one: run `/opt/agy login` on studio-mac."
        );
        // Twelve plans, half of the question still to come.
        let cut = asked().then("  1. g1-pro-tier\r\nEnter plan number (1-1");
        assert_eq!(message(read(&cut)), "page");
    }

    #[test]
    fn how_agy_ended_says_what_to_do() {
        let ended =
            |error: &str| message(read(&asked().then(&format!("Error: {error}\r\n")).ended(1)));
        assert_eq!(
            ended(r#"token exchange failed: oauth2: "invalid_grant" "Bad Request""#),
            "refused: Google didn't accept that code. Get a new link and try again."
        );
        assert!(ended("oauth callback state mismatch").starts_with("refused:"));
        assert!(ended("sign-in was denied in the browser (access_denied)").starts_with("refused:"));
        assert_eq!(
            ended("login timed out after 5m0s waiting for authorization code"),
            "expired"
        );
        assert_eq!(
            ended(
                r#"token exchange failed: Post "https://oauth2.googleapis.com/token": dial tcp: lookup oauth2.googleapis.com: no such host"#
            ),
            "failed: studio-mac can't reach Google: check its connection, then try again."
        );
        assert!(
            ended("no plan found for this account; launch 'agy' for other billing options")
                .contains("no Antigravity plan")
        );
        assert!(ended("flag provided but not defined: -no-browser").contains("`/opt/agy update`"));
        // The crate shows the last line of anything else.
        assert_eq!(ended("something new"), "nothing");
        assert!(message(read(&asked().ended(137))).starts_with("failed: agy stopped"));
        let signed_in = asked()
            .then("Signed in as ana@studio.example (g1-pro-tier).\r\n")
            .ended(0);
        assert_eq!(message(read(&signed_in)), "nothing");
    }

    #[test]
    fn a_log_line_of_agy_is_not_how_it_ended() {
        let printed = asked()
            .then("E1221 14:16:57.428853       1 unified_oauth.go:276] unifiedOAuth: token exchange failed due to network error: invalid_grant\r\nError: something new\r\n")
            .ended(1);
        assert_eq!(message(read(&printed)), "nothing");
    }

    #[test]
    fn what_cannot_be_the_code_never_reaches_agy() {
        assert_eq!(code(" 4/0Ademo-ok ").unwrap(), "4/0Ademo-ok");
        let callback =
            "https://antigravity.google/oauth-callback?state=ZGVtbw&code=4/0Ademo-ok&scope=openid";
        assert_eq!(code(callback).unwrap(), callback);
        for wrong in [
            "",
            "4/0A demo",
            PAGE,
            "https://antigravity.google/oauth-callback?code=",
        ] {
            assert!(code(wrong).is_err());
        }
    }

    #[test]
    fn the_status_says_who_is_signed_in() {
        let ok = |stdout: &str| signed_in_as(true, stdout, "", false);
        let google = ok("Signed in as ana@studio.example (Google OAuth).\n");
        assert_eq!(google.held, Held::SignIn);
        assert_eq!(google.email.as_deref(), Some("ana@studio.example"));
        assert_eq!(google.plan, None);
        let plain = ok("Signed in as ana@studio.example.\n");
        assert_eq!(plain.email.as_deref(), Some("ana@studio.example"));
        let key = ok("Signed in via Gemini API key (GEMINI_API_KEY).\n");
        assert_eq!(key.held, Held::SignIn);
        assert_eq!(
            (key.email, key.plan.as_deref()),
            (None, Some("Gemini API key"))
        );
        assert_eq!(ok("Signed in.\n").held, Held::SignIn);
    }

    #[test]
    fn a_sign_in_nobody_could_look_at_is_not_none() {
        let none = "Error: not signed in; run 'agy login' to sign in\n";
        let held = |stderr: &str| signed_in_as(false, "", stderr, false).held;
        assert_eq!(held(none), Held::Nothing);
        assert_eq!(
            held(
                "Error: not signed in (saved credentials are expired or revoked); run 'agy login' to sign in\n"
            ),
            Held::Refused
        );
        assert_eq!(
            held(
                "Error: could not verify saved credentials: Post \"https://oauth2.googleapis.com/token\": dial tcp: network is unreachable\n"
            ),
            Held::Unknown
        );
        let log = |what: &str| {
            format!("W1221 14:11:33.755197       1 composite_token_storage.go:905] {what}\n{none}")
        };
        for unread in [
            "Failed to load stored token from keyring, falling back to file: failed to unlock correct collection '/org/freedesktop/secrets/collection/login'",
            "Keyring LoadStoredToken timed out after 5s, falling back to file storage",
        ] {
            assert_eq!(held(&log(unread)), Held::Unknown, "{unread}");
        }
        // A server without a keyring: agy keeps the file, and it looked there.
        assert_eq!(
            held(&log(
                "Failed to load stored token from keyring, falling back to file: The name org.freedesktop.secrets was not provided by any .service files"
            )),
            Held::Nothing
        );
        // Within an hour of a keyring that hung, agy says nothing of it.
        assert_eq!(signed_in_as(false, "", none, true).held, Held::Unknown);
        assert_eq!(held("panic: something else\n"), Held::Unknown);
    }

    fn reading(groups: Vec<QuotaGroup>, error: Option<(&str, ErrorKind)>) -> QuotaReading {
        QuotaReading {
            read_at_ms: 1_790_000_000_000,
            bin: "/opt/agy".into(),
            groups,
            error: error.map(|(error, _)| error.into()),
            error_kind: error.map(|(_, kind)| kind),
        }
    }

    #[test]
    fn a_real_agy_usage_answer_in_the_contracts_shape() {
        let groups = parse_usage(include_str!("../tests/fixtures/agy-usage.json")).unwrap();
        let usage = usage_of(reading(groups, None), None, "studio-mac").unwrap();
        assert_eq!(
            serde_json::to_value(&usage).unwrap(),
            serde_json::json!({
                "as_of_ms": 1_790_000_000_000_u64,
                "windows": [
                    {"kind": "week", "group": {"id": "gemini", "name": "Gemini Models"}, "used_percent": 0.45, "resets_at_ms": 1_796_820_053_000_u64},
                    {"kind": "five_hour", "group": {"id": "gemini", "name": "Gemini Models"}, "used_percent": 0.0, "resets_at_ms": 1_796_251_253_000_u64},
                    {"kind": "week", "group": {"id": "3p", "name": "Claude and GPT models"}, "used_percent": 1.76, "resets_at_ms": 1_796_405_545_000_u64},
                    {"kind": "five_hour", "group": {"id": "3p", "name": "Claude and GPT models"}, "used_percent": 0.0, "resets_at_ms": null},
                ],
            })
        );
    }

    #[test]
    fn a_failed_reading_keeps_the_last_windows_and_says_why() {
        let groups = parse_usage(include_str!("../tests/fixtures/agy-usage.json")).unwrap();
        let last = usage_of(reading(groups, None), None, "studio-mac");
        let failed = |error: &str, kind: ErrorKind, last: Option<AccountUsage>| {
            usage_of(reading(Vec::new(), Some((error, kind))), last, "studio-mac")
        };
        let offline = "agy usage --json exited with 1: Error: retrieving quota summary: dial tcp: network is unreachable";
        let usage = failed(offline, ErrorKind::Permanent, last).unwrap();
        assert_eq!(usage.windows.len(), 4);
        let error = usage.error.unwrap();
        assert_eq!(error.code, UsageErrorCode::Network);
        assert_eq!(
            error.message,
            "studio-mac can't reach Google: check its connection, then try again."
        );

        let code = |error: &str, kind| {
            let usage = failed(error, kind, None).unwrap();
            assert!(usage.windows.is_empty());
            usage.error.unwrap().code
        };
        assert_eq!(
            code("agy usage --json timed out after 15s", ErrorKind::Transient),
            UsageErrorCode::Network
        );
        assert_eq!(
            code("not signed in", ErrorKind::AuthExpired),
            UsageErrorCode::NotSignedIn
        );
        assert_eq!(
            code("RESOURCE_EXHAUSTED", ErrorKind::RateLimited),
            UsageErrorCode::RateLimited
        );
        assert_eq!(
            code("gave no quota: {}", ErrorKind::Permanent),
            UsageErrorCode::Unreadable
        );
        let key = "error: usage is not available with a Gemini API key";
        assert!(failed(key, ErrorKind::Permanent, None).is_none());
    }

    #[test]
    fn a_missing_agy_is_not_found_and_a_file_that_does_not_run_says_so() {
        let kind = |bin: &str| find(bin).unwrap_err().kind();
        assert_eq!(kind("/nowhere/agy"), std::io::ErrorKind::NotFound);
        assert_eq!(kind("no-such-agy-on-path"), std::io::ErrorKind::NotFound);
        assert_eq!(kind("/etc/passwd"), std::io::ErrorKind::PermissionDenied);
        assert!(find("sh").unwrap().is_absolute());
    }
}
