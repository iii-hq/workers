//! Where a Codex window runs (harness-hub W8): the worker that holds the
//! Codex accounts, provider-openai-codex, names each account's folder
//! (`CODEX_HOME`), and the window starts `codex` there. The default
//! account is a pointer (D125): a window started on it gets its folder at
//! launch and keeps it; plain `codex` typed in a shell keeps `~/.codex`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::IIIClient;
use serde::Deserialize;
use serde_json::{Value, json};

use super::launch::shell_quote;
use super::project::{Ask, AskError, asking};

/// Answers `{account, builtin, codex_home?}` for `{account?}` (internal).
pub const HOME: &str = "provider::openai-codex::accounts::home";
/// The variable Codex reads its folder from.
pub const VAR: &str = "CODEX_HOME";
/// The owner's own description, which every account owner answers: how an
/// owner from before [`HOME`] is told from none.
pub const DESCRIBE: &str = "provider::openai-codex::accounts::describe";
/// The pane option naming the Codex account a window runs on: an account
/// id; `global` only for a window on whatever `CODEX_HOME` tmux's
/// environment names while no worker holds the accounts (D479).
pub const MARK_ACCOUNT: &str = "@iii_codex_account";
/// The id provider-openai-codex gives Codex's own folder (`~/.codex`): the
/// account a window runs on when no worker names another (D479).
pub const BUILTIN: &str = "default";

/// The owner may link what an added account shares the first time (P87).
const WAIT: Duration = Duration::from_secs(5);

/// The owner's answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Home {
    /// The account the window runs on: the default's id for none asked.
    pub account: String,
    /// The built-in account, Codex's own folder.
    #[serde(default)]
    pub builtin: bool,
    /// Its folder, absolute; none: the built-in one with nothing pointing
    /// `CODEX_HOME` elsewhere (`~/.codex`).
    #[serde(default)]
    pub codex_home: Option<String>,
}

/// Why the owner didn't name a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unplaced {
    /// No worker holds the Codex accounts.
    NoOwner,
    /// The one that holds them is from before [`HOME`].
    Older,
    /// It refused: its words, for people.
    Refused(String),
    /// It didn't answer in time, or not in a shape known here.
    Silent,
}

/// Finds the `codex` program a window would run.
type Finder = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// Asks the Codex owner.
#[derive(Clone)]
pub struct Homes {
    ask: Ask,
    /// Asks the owner's [`DESCRIBE`].
    owner: Ask,
    find: Finder,
}

/// No owner to ask.
impl Default for Homes {
    fn default() -> Self {
        Self::with(not_listed())
    }
}

fn not_listed() -> Ask {
    Arc::new(|_, _| Box::pin(async { Err(AskError::NotListed) }))
}

impl Homes {
    /// Asks `ask` for a folder; no owner to describe itself.
    pub fn with(ask: Ask) -> Self {
        Self::owned_by(ask, not_listed())
    }

    /// Asks `ask` for a folder, and `owner` whether an owner is there when
    /// `ask` isn't.
    pub fn owned_by(ask: Ask, owner: Ask) -> Self {
        let find: Finder = Arc::new(|| crate::binary::find_program("codex"));
        Self { ask, owner, find }
    }

    /// Codex at `program`, whatever this computer's PATH holds (tests).
    pub fn running(self, program: PathBuf) -> Self {
        let find: Finder = Arc::new(move || Some(program.clone()));
        Self { find, ..self }
    }

    /// The `codex` a window would run; `None` when Codex isn't installed.
    pub fn codex(&self) -> Option<PathBuf> {
        (self.find)()
    }

    /// The owner on the engine `iii` is connected to.
    pub fn of(iii: IIIClient) -> Self {
        Self::owned_by(asking(iii.clone(), HOME), asking(iii, DESCRIBE))
    }

    /// The folder of `account` (an id), or of the default account.
    pub async fn place(&self, account: Option<&str>) -> Result<Home, Unplaced> {
        let payload = match account {
            Some(account) => json!({ "account": account }),
            None => json!({}),
        };
        match tokio::time::timeout(WAIT, (self.ask)(payload, WAIT)).await {
            Ok(Ok(value)) => serde_json::from_value(value).map_err(|_| Unplaced::Silent),
            Ok(Err(AskError::NotListed)) => Err(self.missing().await),
            Ok(Err(AskError::Failed(error))) => Err(refused(&error)),
            Err(_) => Err(Unplaced::Silent),
        }
    }
}

impl Homes {
    /// [`HOME`] isn't there: an owner that answers anything for
    /// [`DESCRIBE`] is from before it (D476).
    async fn missing(&self) -> Unplaced {
        match tokio::time::timeout(WAIT, (self.owner)(json!({}), WAIT)).await {
            Ok(Err(AskError::NotListed)) => Unplaced::NoOwner,
            _ => Unplaced::Older,
        }
    }
}

/// The owner's words in its error, one JSON object `{code, message}`;
/// never the error itself, which a transport may have filled.
fn refused(error: &str) -> Unplaced {
    let said = error
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&error[at..]).ok())
        .and_then(|refusal| refusal["message"].as_str().map(str::to_string))
        .filter(|message| !message.is_empty());
    said.map_or(Unplaced::Silent, Unplaced::Refused)
}

/// How a Codex window is started: `CODEX_HOME` goes in its command, never in
/// tmux's environment (D474).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Plain `codex`: what the environment says.
    Plain,
    /// Codex's own folder, whatever the environment says.
    Own,
    /// An account's folder, absolute.
    Dir(String),
}

/// The command a Codex window runs.
pub fn codex_command(target: &Target) -> String {
    match target {
        Target::Plain => "codex".to_string(),
        Target::Own => format!("env -u {VAR} codex"),
        Target::Dir(dir) => format!("env {VAR}={} codex", shell_quote(dir)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn answering(answer: Result<Value, AskError>) -> (Homes, Arc<Mutex<Vec<Value>>>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = asked.clone();
        let homes = Homes::with(Arc::new(move |payload, _| {
            noted.lock().unwrap().push(payload);
            let answer = answer.clone();
            Box::pin(async move { answer })
        }));
        (homes, asked)
    }

    #[test]
    fn the_commands_are_the_ones_the_apps_preview() {
        assert_eq!(codex_command(&Target::Plain), "codex");
        assert_eq!(codex_command(&Target::Own), "env -u CODEX_HOME codex");
        assert_eq!(
            codex_command(&Target::Dir("/home/dev/codex accounts/studio".into())),
            "env CODEX_HOME='/home/dev/codex accounts/studio' codex"
        );
    }

    #[tokio::test]
    async fn the_owner_is_asked_for_the_account_or_the_default() {
        let home = json!({"account": "studio", "builtin": false, "codex_home": "/c/studio"});
        let (homes, asked) = answering(Ok(home));
        let placed = homes.place(Some("studio")).await.unwrap();
        assert_eq!(placed.codex_home.as_deref(), Some("/c/studio"));
        homes.place(None).await.unwrap();
        assert_eq!(
            *asked.lock().unwrap(),
            [json!({"account": "studio"}), json!({})]
        );
    }

    #[tokio::test]
    async fn an_owner_that_can_t_say_says_why_in_its_own_words_only() {
        let (homes, _) = answering(Err(AskError::NotListed));
        assert_eq!(homes.place(None).await, Err(Unplaced::NoOwner));
        let describes: Ask = Arc::new(|_, _| Box::pin(async { Ok(json!({"id": "codex"})) }));
        let older = Homes::owned_by(not_listed(), describes);
        assert_eq!(older.place(Some("studio")).await, Err(Unplaced::Older));
        let error = r#"handler error: {"code":"unknown_account","message":"No Codex account is called that."}"#;
        let (homes, _) = answering(Err(AskError::Failed(error.into())));
        assert_eq!(
            homes.place(Some("client")).await,
            Err(Unplaced::Refused("No Codex account is called that.".into()))
        );
        let (homes, _) = answering(Err(AskError::Failed("timed out at ws://h/?token=x".into())));
        assert_eq!(homes.place(Some("client")).await, Err(Unplaced::Silent));
        let (homes, _) = answering(Ok(json!({"id": "studio"})));
        assert_eq!(homes.place(Some("studio")).await, Err(Unplaced::Silent));
    }
}
