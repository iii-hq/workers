//! Codex's accounts (harness-hub contract §7.2): this worker owns them for
//! every harness that runs on Codex. An account is a folder used as
//! `CODEX_HOME`, in which the Codex CLI signs in and renews by itself; the
//! built-in one, `default`, is the CLI's own `~/.codex`. The default account
//! is a pointer (D125): no file moves. Nothing here writes an `auth.json`.
//!
//! [`CodexAuth`] says which credential a call to OpenAI takes: its account's.
//! The built-in account is also who signed in to this provider, whose session
//! is its own (`session.rs`): `person.rs` says which of the two it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_harness_accounts::wire::{AccountUsage, PinKind, Refusal, Shape};
use iii_harness_accounts::{
    Command, Harness, Held, Identity, Page, Place, Printed, Said, Spec, data_root,
};

use crate::auth;
use crate::session::AuthManager;

mod call;
mod file;
pub mod home;
mod notes;
mod person;
mod renew;
mod usage;

pub(crate) use call::requested_account;
pub use call::{CallAuth, CodexAuth};
use file::AuthFile;
use notes::Notes;
use person::Who;
pub use renew::LAST_ON_STOP;
use usage::Rollouts;

/// `provider::openai-codex::accounts::*`.
pub const PREFIX: &str = "provider::openai-codex";

/// The page OpenAI has for typing a device's code in.
const DEVICE_PAGE: &str = "https://auth.openai.com/codex/device";

/// Codex as the owner of its accounts.
pub struct Codex {
    /// The CLI's own folder, and whether it is told where that is.
    home: Option<PathBuf>,
    home_is_set: bool,
    /// Where added accounts live.
    root: Option<PathBuf>,
    /// The CLI, instead of the one on this computer (tests).
    program: Option<PathBuf>,
    session: Arc<AuthManager>,
    notes: Notes,
    calls: Calls,
    rollouts: Arc<Mutex<HashMap<String, Rollouts>>>,
    /// When a turn last tried to have an account's sign-in renewed behind it.
    tried: Mutex<HashMap<String, Instant>>,
    /// How long its CLI has to renew a sign-in, and to go once the worker stops.
    renew_within: Duration,
    on_stop: Duration,
    /// What a process of the CLI is called, at least at its beginning.
    named: &'static str,
}

/// The calls to OpenAI under way on each account, and the token it refused.
#[derive(Default)]
struct Calls {
    running: Mutex<HashMap<String, usize>>,
    refused: Mutex<HashMap<String, String>>,
}

impl Calls {
    fn refused(&self, account: &str, token: &str) -> bool {
        let refused = locked(&self.refused);
        refused.get(account).is_some_and(|refused| refused == token)
    }
}

/// Where added accounts live.
pub(crate) fn root() -> Option<PathBuf> {
    data_root("codex-accounts", "III_CODEX_ACCOUNTS_DIR")
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Codex {
    /// The one of this computer and user.
    pub fn new(session: Arc<AuthManager>) -> Self {
        let home = auth::codex_home();
        // Compared whole: a relative one is made whole in `home`.
        let is_set = std::env::var_os("CODEX_HOME")
            .is_some_and(|set| home == Some(auth::absolute(PathBuf::from(set))));
        Self::on_computer(home, is_set, root(), None, session)
    }

    fn on_computer(
        home: Option<PathBuf>,
        home_is_set: bool,
        root: Option<PathBuf>,
        program: Option<PathBuf>,
        session: Arc<AuthManager>,
    ) -> Self {
        Self {
            home,
            home_is_set,
            notes: Notes::new(root.clone()),
            root,
            program,
            session,
            calls: Calls::default(),
            rollouts: Arc::default(),
            tried: Mutex::default(),
            renew_within: renew::WITHIN,
            on_stop: renew::LAST_ON_STOP,
            named: "codex",
        }
    }

    /// Who `account` is by its file.
    fn holds(&self, account: &str, read: AuthFile) -> Identity {
        match read {
            AuthFile::Nothing => Identity::signed_out(),
            AuthFile::Unreadable | AuthFile::Keyring => Identity::default(),
            // It does for a terminal, and no chat runs on it (D309).
            AuthFile::ApiKey => Identity {
                held: Held::Refused,
                ..Identity::default()
            },
            AuthFile::ChatGpt(chatgpt) => {
                let refused = chatgpt
                    .token()
                    .is_some_and(|token| self.calls.refused(account, &token));
                Identity {
                    held: if refused { Held::Refused } else { Held::SignIn },
                    token_expired: chatgpt.expired(),
                    email: chatgpt.person.email,
                    workspace: chatgpt.person.account,
                    plan: chatgpt.person.plan,
                    ..Identity::default()
                }
            }
        }
    }

    /// `CODEX_BIN`, the one on the `PATH`, or where its installers put it: a
    /// service's `PATH` is often shorter than a shell's.
    fn program(&self) -> Option<PathBuf> {
        if let Some(program) = &self.program {
            return Some(program.clone());
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let usual = [
            home.as_ref().map(|home| home.join(".local/bin")),
            self.home
                .as_ref()
                .map(|home| home.join("packages/standalone/current/bin")),
            Some("/opt/homebrew/bin".into()),
            Some("/usr/local/bin".into()),
            Some("/home/linuxbrew/.linuxbrew/bin".into()),
        ];
        let path = std::env::var_os("PATH").unwrap_or_default();
        let folders = std::env::split_paths(&path).chain(usual.into_iter().flatten());
        program_in(std::env::var_os("CODEX_BIN").map(PathBuf::from), folders)
    }

    /// The CLI on an account, without what a terminal would tell it.
    fn cli(&self, place: &Place, args: &[&str]) -> Option<Command> {
        let (program, home) = (self.program()?, place.folder.as_ref()?);
        let command = Command::new(program).args(args.iter().copied());
        if !place.builtin {
            // In the file, where this worker and the account's removal find it.
            return Some(
                command
                    .args(["-c", "cli_auth_credentials_store=\"file\""])
                    .env("CODEX_HOME", home),
            );
        }
        let command = match file::keeps_files(home) {
            true => command,
            false => command.keyring(),
        };
        Some(match self.home_is_set {
            true => command.env("CODEX_HOME", home),
            false => command,
        })
    }

    /// Who is in an account's file, and since when for sure.
    async fn since(&self, place: &Place) -> Option<u64> {
        let chatgpt = match (place.builtin, &place.folder) {
            (true, _) => self.who_in_file().await?,
            (false, home) => match file::read(home.as_ref()?).await {
                AuthFile::ChatGpt(chatgpt) => chatgpt,
                _ => return None,
            },
        };
        let since = self
            .notes
            .since(&place.account, &chatgpt.person, chatgpt.written_ms);
        Some(since.await)
    }
}

/// `set`, when it is there, else the first `codex` in `folders`.
fn program_in(set: Option<PathBuf>, folders: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let name = format!("codex{}", std::env::consts::EXE_SUFFIX);
    let found = folders.into_iter().filter(|folder| folder.is_absolute());
    set.into_iter()
        .chain(found.map(|folder| folder.join(&name)))
        .find(|program| program.is_file())
}

impl Harness for Codex {
    fn spec(&self) -> Spec {
        Spec {
            id: "codex",
            name: "Codex",
            worker: "provider-openai-codex",
            runs: &["openai-codex", "acp-codex"],
            shapes: &[Shape::DeviceCode],
            pin: &[PinKind::Conversation, PinKind::Project],
            // Its keyring entries are one per `CODEX_HOME`.
            one_store: false,
            usage_every: Some(Duration::from_secs(30)),
            expires: Duration::from_secs(15 * 60),
            sign_out: false,
            credential: false,
        }
    }

    fn root(&self) -> Option<PathBuf> {
        self.root.clone()
    }

    fn builtin_folder(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn installed(&self) -> Result<(), String> {
        match self.program() {
            Some(_) => Ok(()),
            None => Err(
                "Codex isn't installed on this computer: install its CLI, then sign in here."
                    .into(),
            ),
        }
    }

    async fn identity(&self, place: &Place) -> Identity {
        if !place.builtin {
            return self.cli_identity(place).await;
        }
        match self.who_soon().await {
            Some(Who::Cli(read)) => self.holds(&place.account, read),
            Some(Who::Provider(stored)) => self.providers_identity(&stored),
            None => Identity::default(),
        }
    }

    async fn cli_identity(&self, place: &Place) -> Identity {
        match &place.folder {
            Some(home) => self.holds(&place.account, file::read(home).await),
            None => Identity::signed_out(),
        }
    }

    async fn signed_in(&self, place: &Place) {
        if place.builtin {
            self.notes.just_signed_in().await;
        }
        let Some(home) = &place.folder else {
            return;
        };
        if let AuthFile::ChatGpt(chatgpt) = file::read(home).await {
            let account = &place.account;
            self.notes.just_became(account, &chatgpt.person).await;
        }
    }

    async fn usage(&self, place: &Place) -> Option<AccountUsage> {
        let since = self.since(place).await?;
        let (home, account) = (place.folder.clone()?, place.account.clone());
        let rollouts = self.rollouts.clone();
        let read = move || {
            let mut rollouts = locked(&rollouts);
            let rollouts = rollouts.entry(account).or_default();
            rollouts.read(&home, since, crate::now_ms() as u64)
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    }

    fn command(
        &self,
        place: &Place,
        _shape: Shape,
        _email: Option<&str>,
    ) -> Result<Command, Refusal> {
        let not_installed = |why| Refusal::new("not_installed", why);
        self.installed().map_err(not_installed)?;
        self.cli(place, &["login", "--device-auth"]).ok_or_else(|| {
            Refusal::new(
                "failed",
                "Codex has nowhere to keep a sign-in: this worker's user has no home folder.",
            )
        })
    }

    fn read(&self, _shape: Shape, printed: &Printed) -> Said {
        said(printed)
    }

    async fn in_use(&self, place: &Place) -> Option<String> {
        let on_a_turn = || locked(&self.calls.running).contains_key(&place.account);
        let turn = "A Codex turn is running on this account: wait for it to finish.";
        if on_a_turn() {
            return Some(turn.into());
        }
        let (home, named) = (place.folder.clone()?, self.named);
        let runs = tokio::task::spawn_blocking(move || runs_on(&home, named, false)).await;
        match runs.unwrap_or(Runs::Unknown) {
            // One may have begun while the processes were looked at.
            Runs::Nothing => on_a_turn().then(|| turn.into()),
            Runs::Something => Some("Codex is running on this account: close it first.".into()),
            Runs::Unknown => Some(
                "iii can't tell whether Codex runs on this account: close every Codex, then try \
                 again."
                    .into(),
            ),
        }
    }
}

/// What `codex login --device-auth` says (Codex 0.159).
fn said(printed: &Printed) -> Said {
    let text = printed.text();
    let has = |words: &str| text.contains(words);
    if has("Successfully logged in") {
        return Said::Done;
    }
    if has("device code login is not enabled") {
        return Said::ShapeOff {
            message: "Signing in with a code is turned off: turn on device code sign-in in \
                      ChatGPT's security settings (in a workspace its admin does), then try again."
                .into(),
            next: None,
        };
    }
    if has("device auth timed out") {
        return Said::Expired;
    }
    if has("error sending request") {
        return Said::Failed(
            "Codex couldn't reach OpenAI: check this computer's connection, then try again.".into(),
        );
    }
    if has("device auth failed") || has("device code exchange failed") {
        return Said::Refused("OpenAI refused this sign-in: get a new code.".into());
    }
    if let Some((_, words)) = text.split_once("Error logging in with device code:") {
        return Said::Failed(format!(
            "Codex couldn't sign in, and iii couldn't tell why. It said: {}",
            words.trim().lines().next().unwrap_or_default()
        ));
    }
    if has("unexpected argument") {
        return Said::Failed(
            "The Codex on this computer can't sign in with a code: update it, then try again."
                .into(),
        );
    }
    let page = printed.link(|link| link.split(['?', '#']).next() == Some(DEVICE_PAGE));
    match (page, printed.user_code()) {
        (Some(url), Some(user_code)) => Said::Page(Page {
            url: Some(url),
            user_code: Some(user_code),
            ..Page::default()
        }),
        _ => Said::Nothing,
    }
}

/// What runs on an account's folder.
#[derive(Debug, PartialEq)]
enum Runs {
    Nothing,
    Something,
    /// Nobody could tell, so it is treated as if something did.
    Unknown,
}

/// What runs on `home` as its `CODEX_HOME`; `only_codex`: Codex itself
/// (`named` so), which also has a folder when nothing sets it. A Codex that
/// doesn't show which folder it has may have this one. Blocking.
fn runs_on(home: &Path, named: &str, only_codex: bool) -> Runs {
    for _ in 0..3 {
        match look_for(home, named, only_codex) {
            // What begins or ends right now shows nothing for a moment.
            Runs::Unknown => std::thread::sleep(Duration::from_millis(50)),
            runs => return runs,
        }
    }
    Runs::Unknown
}

fn look_for(home: &Path, named: &str, only_codex: bool) -> Runs {
    use sysinfo::UpdateKind::Always;
    use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, Uid};
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let home = real(home);
    let what = ProcessRefreshKind::nothing()
        .with_environ(Always)
        .with_user(Always)
        .without_tasks();
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    // Who doesn't even see itself sees nobody.
    let Some(me) = system.process(Pid::from_u32(std::process::id())) else {
        return Runs::Unknown;
    };
    let root = "0".parse::<Uid>().ok();
    let mut runs = Runs::Nothing;
    for process in system.processes().values() {
        let codex = process.name().to_string_lossy().starts_with(named);
        let ended = matches!(
            process.status(),
            ProcessStatus::Zombie | ProcessStatus::Dead
        );
        if ended || (only_codex && !codex) {
            continue;
        }
        let set = |name: &str| {
            let mut environment = process.environ().iter();
            environment
                .find_map(|variable| variable.to_str()?.strip_prefix(name))
                .filter(|value| !value.is_empty())
        };
        let usual = || {
            let user = set("HOME=").or_else(|| set("USERPROFILE="));
            user.map(|user| Path::new(user).join(".codex"))
        };
        let folder = match set("CODEX_HOME=") {
            Some(folder) => Some(PathBuf::from(folder)),
            None if codex => usual(),
            None => None,
        };
        match folder.filter(|folder| folder.is_absolute()) {
            Some(folder) if real(&folder) == home => return Runs::Something,
            Some(_) => {}
            // Another user's can't be on it: the folder is this user's alone.
            None => {
                let theirs = process.user_id();
                if codex && (theirs.is_none() || theirs == me.user_id() || theirs == root.as_ref())
                {
                    runs = Runs::Unknown;
                }
            }
        }
    }
    runs
}

// The stand-in CLI is a shell script.
#[cfg(all(test, unix))]
mod tests;
