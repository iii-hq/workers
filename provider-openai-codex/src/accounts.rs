//! Codex's accounts (harness-hub contract §7.2): this worker owns them for
//! every harness that runs on Codex. An account is a folder used as
//! `CODEX_HOME`, in which the Codex CLI signs in and renews by itself; the
//! built-in one, `default`, is the CLI's own `~/.codex`. The default account
//! is a pointer (D125): no file moves. Nothing here writes an `auth.json`.
//!
//! [`CodexAuth`] says which credential a call to OpenAI takes: the account's,
//! or the provider's own session (`session.rs`), as before there were any
//! accounts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_harness_accounts::wire::{AccountUsage, PinKind, Refusal, Shape};
use iii_harness_accounts::{
    Accounts, Command, DEFAULT, GLOBAL, Harness, Held, Identity, Page, Place, Printed, Said, Spec,
    data_root,
};
use serde_json::Value;

use crate::auth;
use crate::credential_store::SessionRecord;
use crate::session::{AuthManager, CredentialSource, ResolvedCredential, SessionError, account_id};

mod file;
mod usage;

use file::AuthFile;

/// `provider::openai-codex::accounts::*`.
pub const PREFIX: &str = "provider::openai-codex";

/// The page OpenAI has for typing a device's code in.
const DEVICE_PAGE: &str = "https://auth.openai.com/codex/device";
/// How long the vault may take to say who the provider's session is.
const SESSION_WAIT: Duration = Duration::from_secs(2);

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
    last_session: Mutex<Identity>,
    calls: Arc<Calls>,
}

/// The calls to OpenAI under way on each account, and the token it refused.
#[derive(Default)]
struct Calls {
    running: Mutex<HashMap<String, usize>>,
    refused: Mutex<HashMap<String, String>>,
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
        Self {
            home_is_set: std::env::var_os("CODEX_HOME")
                .is_some_and(|set| home.as_deref() == Some(Path::new(&set))),
            home,
            root: root(),
            program: None,
            session,
            last_session: Mutex::new(Identity::signed_out()),
            calls: Arc::default(),
        }
    }

    /// `CODEX_BIN`, the one on the `PATH`, or where its installers put it: a
    /// service's `PATH` is often shorter than a shell's.
    fn program(&self) -> Option<PathBuf> {
        if let Some(program) = &self.program {
            return Some(program.clone());
        }
        if let Some(program) = std::env::var_os("CODEX_BIN").filter(|path| !path.is_empty()) {
            return Some(program.into()).filter(|path: &PathBuf| path.is_file());
        }
        let name = format!("codex{}", std::env::consts::EXE_SUFFIX);
        let path = std::env::var_os("PATH").unwrap_or_default();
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
        std::env::split_paths(&path)
            .chain(usual.into_iter().flatten())
            .filter(|folder| folder.is_absolute())
            .map(|folder| folder.join(&name))
            .find(|program| program.is_file())
    }

    /// Whether OpenAI refused the token the account still has.
    fn refused(&self, account: &str, token: &str) -> bool {
        let refused = locked(&self.calls.refused);
        refused.get(account).is_some_and(|refused| refused == token)
            || (account == DEFAULT && self.session.refused(token))
    }

    /// The provider's own session, which the built-in account has on an
    /// engine whose CLI isn't signed in. While it can't be read, who it was
    /// last, else nobody: no turn runs then, and the CLI, whose sign-in this
    /// account's is, has none to lose.
    async fn session_identity(&self) -> Identity {
        let stored = tokio::time::timeout(SESSION_WAIT, self.session.stored()).await;
        let mut last = locked(&self.last_session);
        if let Ok(Ok(record)) = stored {
            *last = person_of(record);
        }
        last.clone()
    }
}

fn person_of(record: Option<SessionRecord>) -> Identity {
    let needs_login = record.as_ref().is_some_and(|record| record.needs_login);
    let Some(credential) = record.and_then(|record| record.credential) else {
        return Identity::signed_out();
    };
    let claims = credential.id_token.as_deref().and_then(auth::claims);
    let (email, plan) = auth::person(&claims.unwrap_or_default());
    Identity {
        held: match needs_login {
            true => Held::Refused,
            false => Held::SignIn,
        },
        email,
        plan,
        token_expired: credential.expires_at <= crate::now_ms() / 1000,
        ..Identity::default()
    }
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
        // A user with no home folder: the provider's own session is all.
        let Some(home) = &place.folder else {
            return self.session_identity().await;
        };
        match file::read(home).await {
            AuthFile::Nothing if place.builtin => self.session_identity().await,
            AuthFile::Nothing => Identity::signed_out(),
            AuthFile::Unreadable => Identity::default(),
            AuthFile::ApiKey => Identity {
                held: Held::SignIn,
                ..Identity::default()
            },
            AuthFile::ChatGpt(chatgpt) => {
                let refused = chatgpt
                    .token()
                    .is_some_and(|token| self.refused(&place.account, &token));
                Identity {
                    held: if refused { Held::Refused } else { Held::SignIn },
                    token_expired: chatgpt.expired(),
                    email: chatgpt.email,
                    plan: chatgpt.plan,
                    ..Identity::default()
                }
            }
        }
    }

    async fn usage(&self, place: &Place) -> Option<AccountUsage> {
        let home = place.folder.clone()?;
        let read = move || usage::read(&home, crate::now_ms() as u64);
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
        let Some(home) = place.folder.clone() else {
            return Err(Refusal::new(
                "failed",
                "Codex has nowhere to keep a sign-in: this worker's user has no home folder.",
            ));
        };
        let program = self.program().unwrap_or_else(|| "codex".into());
        let command = Command::new(program).args(["login", "--device-auth"]);
        if !place.builtin {
            // In the file, where this worker and the account's removal find it.
            return Ok(command
                .args(["-c", "cli_auth_credentials_store=\"file\""])
                .env("CODEX_HOME", home));
        }
        let command = match file::keeps_files(&home) {
            true => command,
            false => command.keyring(),
        };
        Ok(match self.home_is_set {
            true => command.env("CODEX_HOME", home),
            false => command,
        })
    }

    fn read(&self, _shape: Shape, printed: &Printed) -> Said {
        said(printed)
    }

    async fn in_use(&self, place: &Place) -> Option<String> {
        if locked(&self.calls.running).contains_key(&place.account) {
            return Some("A Codex turn is running on this account: wait for it to finish.".into());
        }
        let home = place.folder.clone()?;
        let running = tokio::task::spawn_blocking(move || processes_on(&home)).await;
        match running {
            Ok(0) => None,
            Ok(_) => Some("Codex is running on this account: close it first.".into()),
            Err(_) => Some("Nobody could tell whether Codex runs on this account.".into()),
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
    if has("device auth failed") || has("device code exchange failed") {
        return Said::Refused("OpenAI refused this sign-in: get a new code.".into());
    }
    if has("Error logging in with device code") {
        return Said::Failed(
            "Codex couldn't get a code from OpenAI: check this computer's connection, then try \
             again."
                .into(),
        );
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

/// How many processes of this user have `home` as their `CODEX_HOME`.
/// Blocking.
fn processes_on(home: &Path) -> usize {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let home = real(home);
    let what = ProcessRefreshKind::nothing()
        .with_environ(UpdateKind::Always)
        .without_tasks();
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let on_it = |process: &&sysinfo::Process| {
        process.environ().iter().any(|variable| {
            let set = variable
                .to_str()
                .and_then(|set| set.strip_prefix("CODEX_HOME="));
            set.is_some_and(|set| real(Path::new(set)) == home)
        })
    };
    system.processes().values().filter(on_it).count()
}

// ── the credential of a call ──

/// The account a stream asks for: `provider_options.account`, the one the
/// harness froze for the turn.
pub(crate) fn requested_account(options: Option<&Value>) -> Option<&str> {
    let account = options?.get("account")?.as_str()?.trim();
    (!account.is_empty()).then_some(account)
}

/// Where the provider's calls to OpenAI get their credential.
#[derive(Clone)]
pub struct CodexAuth {
    session: Arc<AuthManager>,
    /// `None`: the provider's own session alone.
    accounts: Option<Accounts<Codex>>,
}

impl From<Arc<AuthManager>> for CodexAuth {
    fn from(session: Arc<AuthManager>) -> Self {
        Self {
            session,
            accounts: None,
        }
    }
}

impl CodexAuth {
    pub fn new(session: Arc<AuthManager>, accounts: Accounts<Codex>) -> Self {
        Self {
            session,
            accounts: Some(accounts),
        }
    }

    pub fn session(&self) -> &Arc<AuthManager> {
        &self.session
    }

    pub fn accounts(&self) -> Option<&Accounts<Codex>> {
        self.accounts.as_ref()
    }

    /// The credential of one call, which stays on its account though the
    /// default moves meanwhile. Without an account it is the default one's;
    /// while that is the built-in one nobody asked for, the provider's own
    /// session as ever.
    pub async fn on(&self, account: Option<&str>) -> Result<CallAuth, SessionError> {
        let session = self.session.clone();
        let Some(accounts) = &self.accounts else {
            return Ok(session.into());
        };
        let asked = account.filter(|id| *id != GLOBAL);
        let place = accounts.place(asked).await.map_err(|refusal| {
            if refusal.code == "unknown_account" {
                let id = asked.unwrap_or_default();
                return account_error(
                    "unknown_account",
                    format!(
                        "There is no Codex account \"{id}\". Choose another account, then try \
                         again."
                    ),
                );
            }
            tracing::warn!(error = refusal.message, "the Codex accounts can't be read");
            account_error(
                "accounts_unavailable",
                "The Codex accounts could not be read. Try again.".into(),
            )
        })?;
        let home = place.folder.filter(|_| !place.builtin || asked.is_some());
        let account = home.map(|home| {
            let calls = accounts.harness().calls.clone();
            Arc::new(OnAccount::new(place.account, home, place.builtin, calls))
        });
        Ok(CallAuth { session, account })
    }
}

/// [`CodexAuth::on`]'s answer. While one is alive its account is in use.
#[derive(Clone)]
pub struct CallAuth {
    session: Arc<AuthManager>,
    account: Option<Arc<OnAccount>>,
}

impl From<Arc<AuthManager>> for CallAuth {
    fn from(session: Arc<AuthManager>) -> Self {
        Self {
            session,
            account: None,
        }
    }
}

struct OnAccount {
    id: String,
    home: PathBuf,
    builtin: bool,
    calls: Arc<Calls>,
}

impl OnAccount {
    fn new(id: String, home: PathBuf, builtin: bool, calls: Arc<Calls>) -> Self {
        *locked(&calls.running).entry(id.clone()).or_default() += 1;
        Self {
            id,
            home,
            builtin,
            calls,
        }
    }
}

impl Drop for OnAccount {
    fn drop(&mut self) {
        let mut running = locked(&self.calls.running);
        if let Some(count) = running.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.id);
            }
        }
    }
}

impl CallAuth {
    /// The credential now. `rejected`: the token OpenAI just refused; what is
    /// answered then is another one.
    pub async fn resolve(
        &self,
        rejected: Option<&str>,
    ) -> Result<Option<ResolvedCredential>, SessionError> {
        let Some(account) = &self.account else {
            return self.session.resolve(rejected).await;
        };
        let read = file::read(&account.home).await;
        let person = match &read {
            AuthFile::ChatGpt(chatgpt) => account_id(&chatgpt.credential),
            _ => None,
        };
        let nobody = matches!(read, AuthFile::Nothing);
        let why = match account.credential(read, rejected) {
            Ok(value) => {
                return Ok(Some(ResolvedCredential {
                    value,
                    source: CredentialSource::Local,
                }));
            }
            Err(why) => why,
        };
        // The built-in account is also who signed in to this provider, when
        // that is the same person or the CLI has nobody.
        if account.builtin && (nobody || person.is_some()) {
            match self.session.resolve(rejected).await {
                Ok(Some(own)) if nobody || account_id(&own.value) == person => {
                    return Ok(Some(own));
                }
                Err(error) if nobody => return Err(error),
                _ => {}
            }
        }
        Err(why)
    }

    /// Whether `fresh`, the answer after a refusal, is worth another call:
    /// the session's vault and CLI credentials are never renewed.
    pub fn renewed(&self, fresh: &ResolvedCredential) -> bool {
        self.account.is_some() || fresh.source == CredentialSource::Managed
    }
}

impl OnAccount {
    fn credential(&self, read: AuthFile, rejected: Option<&str>) -> Result<Value, SessionError> {
        let id = &self.id;
        let chatgpt = match read {
            AuthFile::ChatGpt(chatgpt) => chatgpt,
            AuthFile::Nothing => {
                return Err(account_error(
                    "not_signed_in",
                    format!(
                        "The Codex account \"{id}\" is not signed in. Sign it in, then try again."
                    ),
                ));
            }
            AuthFile::ApiKey => {
                return Err(account_error(
                    "not_signed_in",
                    format!(
                        "The Codex account \"{id}\" uses an API key, and this model needs a \
                         ChatGPT sign-in. Sign it in, then try again."
                    ),
                ));
            }
            AuthFile::Unreadable => {
                return Err(account_error(
                    "accounts_unavailable",
                    format!(
                        "The sign-in of the Codex account \"{id}\" could not be read. Try again."
                    ),
                ));
            }
        };
        let token = chatgpt.token();
        let refused = {
            let mut refused = locked(&self.calls.refused);
            if token.is_some() && rejected == token.as_deref() {
                refused.insert(id.clone(), token.clone().unwrap_or_default());
            }
            token.is_some() && refused.get(id) == token.as_ref()
        };
        if refused {
            return Err(account_error(
                "auth_expired",
                format!(
                    "OpenAI refused the sign-in of the Codex account \"{id}\". Sign it in again, \
                     then try again."
                ),
            ));
        }
        if chatgpt.expired() {
            return Err(account_error(
                "auth_expired",
                format!(
                    "The sign-in of the Codex account \"{id}\" has expired. Codex renews it when \
                     it runs on this account; or sign it in again, then try again."
                ),
            ));
        }
        Ok(chatgpt.credential)
    }
}

fn account_error(code: &str, message: String) -> SessionError {
    SessionError {
        code: code.into(),
        message,
    }
}

// The stand-in CLI is a shell script.
#[cfg(all(test, unix))]
mod tests;
