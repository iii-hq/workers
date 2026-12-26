//! The account a turn's agent runs on (harness-hub W8). The harness
//! resolves it (the conversation's choice, its project's pin, else the
//! family's default) and hands it over with the turn; the worker that holds
//! the family names the account's folder, and the agent starts with it:
//! Codex's `CODEX_HOME`. An account that can't be placed fails the turn in
//! words and never runs on another one (D308); a turn with no account runs
//! as before.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use iii_helpers::observability::capture_otel_context;
use serde_json::{Value, json};

use crate::builtin::{CODEX_FAMILY, account_home, builtin_account};
use crate::host::Host;
use crate::runtime::TurnAccount;

/// Codex's owner names an account's `CODEX_HOME` (internal, harness-hub W8).
pub const CODEX_HOME_FN: &str = "provider::openai-codex::accounts::home";

/// How long the owner is given to name the folder: it links what an added
/// account shares the first time (P87).
pub const HOME_TIMEOUT_MS: u64 = 5_000;

/// The session metadata key the apps read the account in use from (§2.9,
/// D390), as provider-claude-code writes it for Claude Code.
pub const IN_USE_KEY: &str = "account_in_use";

pub const PATCH_META_FN: &str = "session::patch-meta";

const PATCH_TIMEOUT_MS: u64 = 5_000;

/// The source of an account the harness handed over because the family's
/// owner didn't answer (D479): the built-in one, with `why`.
pub const FALLBACK: &str = "fallback";

/// The failure code of a turn whose account's owner didn't answer: the
/// harness's, so the apps offer to try again.
pub const UNAVAILABLE_CODE: &str = "harness.accounts_unavailable";

/// Where a turn's agent runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placed {
    /// The account, when the turn has one its agent starts on.
    pub account: Option<TurnAccount>,
    /// The variable and the folder the agent starts with; none: what its
    /// entry says (`~/.codex`).
    pub home: Option<(&'static str, String)>,
    /// The account is the family's built-in one, the agent's own sign-in.
    pub builtin: bool,
    /// Why the turn runs on the built-in account and not the one it was
    /// to (D479): the conversation says so.
    pub fell_back: Option<String>,
}

/// Why a turn's account can't be placed: the words the turn fails with,
/// and whether trying again may do (the owner didn't answer).
#[derive(Debug, Clone, PartialEq)]
pub struct Unplaced {
    pub words: String,
    pub retryable: bool,
}

impl Unplaced {
    fn words(words: String) -> Self {
        Self {
            words,
            retryable: false,
        }
    }
}

impl Placed {
    /// The folder the agent keeps its sessions in, when it isn't its own.
    pub fn folder(&self) -> Option<&str> {
        self.home.as_ref().map(|(_, folder)| folder.as_str())
    }

    pub fn account_id(&self) -> Option<&str> {
        self.account.as_ref().map(|account| account.id.as_str())
    }

    /// An account added to the agent's family, not its own sign-in: what
    /// happens on it says nothing of the agent's state (D470).
    pub fn added(&self) -> bool {
        self.account.is_some() && !self.builtin
    }
}

/// The function that names a folder of `family`, when a worker holds it.
fn home_function(family: &str) -> Option<&'static str> {
    (family == CODEX_FAMILY).then_some(CODEX_HOME_FN)
}

/// Places a turn of `agent` (its name) whose row runs on `family`, on the
/// `account` the harness resolved. `Err` is what the turn fails with.
pub async fn place(
    host: &dyn Host,
    family: Option<&str>,
    account: Option<&TurnAccount>,
    agent: &str,
) -> Result<Placed, Unplaced> {
    let (Some(family), Some(account)) = (family, account) else {
        return Ok(Placed::default());
    };
    // An account of another family is nothing this agent can run on.
    let (Some(variable), Some(function)) = (account_home(family), home_function(family)) else {
        return Ok(Placed::default());
    };
    if account.family.as_deref() != Some(family) {
        return Ok(Placed::default());
    }
    let named = account.named();
    // The harness found no owner to ask: the built-in account, said (D479).
    if account.source.as_deref() == Some(FALLBACK) {
        let why = account.why.clone().filter(|why| !why.is_empty());
        let why = why.unwrap_or_else(|| {
            format!("{agent}'s accounts didn't answer; this ran on the built-in sign-in.")
        });
        return Ok(Placed {
            account: Some(account.clone()),
            home: None,
            builtin: true,
            fell_back: Some(why),
        });
    }
    let payload = json!({ "account": account.id });
    let answer = match host.call(function, payload, HOME_TIMEOUT_MS).await {
        Ok(answer) => answer,
        // An older owner names no folder: the default account runs as
        // before, a chosen one never on another (D308, D476).
        Err(error) if absent(&error) && account.source.as_deref() == Some("global") => {
            let why = format!(
                "The worker that holds the {agent} accounts doesn't name their folders (update provider-openai-codex); this ran on the built-in sign-in."
            );
            return Ok(fallen(family, why));
        }
        Err(error) if absent(&error) => {
            return Err(Unplaced::words(format!(
                "The {agent} account {named} can't be used now: the worker that holds the {agent} accounts doesn't name its folder. Update provider-openai-codex, or choose the default account for this conversation."
            )));
        }
        Err(error) => return Err(refused(agent, named, &error)),
    };
    let builtin = answer["builtin"].as_bool().unwrap_or(false);
    let home = match answer["codex_home"].as_str().filter(|h| !h.is_empty()) {
        None if builtin => None,
        None => {
            return Err(Unplaced::words(format!(
                "The {agent} account {named} has no folder: sign in to it again in Agents › Harnesses, or choose another account for this conversation."
            )));
        }
        // Another computer's or container's folder runs nothing here (D477).
        Some(folder) if !Path::new(folder).is_dir() => {
            return Err(Unplaced::words(format!(
                "The {agent} account {named} has no folder on the computer {agent} runs on ({folder}): sign in to it again in Agents › Harnesses, or choose another account for this conversation."
            )));
        }
        Some(folder) => Some((variable, folder.to_string())),
    };
    Ok(Placed {
        account: Some(account.clone()),
        home,
        builtin,
        fell_back: None,
    })
}

/// The built-in account of `family`, which the agent's own folder is, for
/// a turn that was to run on another one (D479).
fn fallen(family: &str, why: String) -> Placed {
    let account = builtin_account(family).map(|id| TurnAccount {
        id: id.to_string(),
        source: Some(FALLBACK.to_string()),
        family: Some(family.to_string()),
        name: None,
        why: Some(why.clone()),
    });
    Placed {
        account,
        home: None,
        builtin: true,
        fell_back: Some(why),
    }
}

/// The account `metadata.account_in_use` names for a process placed so: its
/// account; on the agent's own folder, the family's built-in account,
/// never `global` (D479). None when the entry's own `env` points the agent
/// to a folder of its own (`own_folder`): nobody knows that one's account.
pub fn in_use(placed: &Placed, family: &str, own_folder: bool) -> Option<String> {
    match (placed.account_id(), &placed.home) {
        (Some(id), _) => Some(id.to_string()),
        (None, None) if !own_folder => builtin_account(family).map(str::to_string),
        _ => None,
    }
}

/// The function isn't there: an older worker, or none. Only the engine's
/// code: an owner's words may say "not found" of an account.
fn absent(error: &str) -> bool {
    error.contains("function_not_found")
}

/// The owner's own words when its error is its refusal, else ours, which
/// say to try again: never the error itself, which a transport may have
/// filled.
fn refused(agent: &str, named: &str, error: &str) -> Unplaced {
    let said = error
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&error[at..]).ok())
        .and_then(|refusal| refusal["message"].as_str().map(str::to_string))
        .filter(|message| !message.is_empty());
    match said {
        Some(message) => Unplaced::words(format!(
            "The {agent} account {named} can't be used now. {message}"
        )),
        None => Unplaced {
            words: format!("{agent}'s accounts didn't answer in time. Try again."),
            retryable: true,
        },
    }
}

/// A conversation's `account_in_use` writes: the latest asked for, and the
/// lock each takes. A write a later one overtook is dropped, so a delayed
/// one never names the account of a process already replaced.
struct Order {
    latest: AtomicU64,
    writing: tokio::sync::Mutex<()>,
}

/// The [`Order`] of each conversation a worker runs.
#[derive(Default, Clone)]
pub struct InUseOrders {
    all: Arc<Mutex<HashMap<String, Arc<Order>>>>,
    next: Arc<AtomicU64>,
}

impl InUseOrders {
    /// The conversation's order, with this write's place in it.
    fn ordered(&self, session_id: &str) -> (Arc<Order>, u64) {
        let mut all = self.all.lock().unwrap_or_else(|p| p.into_inner());
        let order = all.entry(session_id.to_string()).or_insert_with(|| {
            Arc::new(Order {
                latest: AtomicU64::new(0),
                writing: tokio::sync::Mutex::new(()),
            })
        });
        let place = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        order.latest.store(place, Ordering::SeqCst);
        (order.clone(), place)
    }

    /// Forgets the conversation's order once its latest write is done.
    fn done(&self, session_id: &str, order: &Arc<Order>, place: u64) {
        let mut all = self.all.lock().unwrap_or_else(|p| p.into_inner());
        let latest = order.latest.load(Ordering::SeqCst) == place;
        let known = all
            .get(session_id)
            .is_some_and(|known| Arc::ptr_eq(known, order));
        if latest && known {
            all.remove(session_id);
        }
    }

    #[cfg(test)]
    fn knows(&self, session_id: &str) -> bool {
        let all = self.all.lock().unwrap_or_else(|p| p.into_inner());
        all.contains_key(session_id)
    }
}

/// Says which account the conversation's agent runs on (D469, D479), once a
/// process started on it: `metadata.account_in_use` (§2.9), or no key when
/// nobody can say (never a guess). Writes land in the order they were
/// asked for, and one a later one overtook is dropped. A failed write stays
/// `due` for the next turn on the same process; a session-manager without
/// `session::patch-meta` is let be.
pub fn write_in_use(
    host: Arc<dyn Host>,
    orders: &InUseOrders,
    session_id: &str,
    account: Option<&str>,
    due: Arc<AtomicBool>,
) {
    if !due.load(Ordering::SeqCst) {
        return;
    }
    let (order, place) = orders.ordered(session_id);
    let orders = orders.clone();
    let payload = match account {
        Some(account) => json!({
            "session_id": session_id,
            "set": { IN_USE_KEY: account },
            "touch": false,
        }),
        None => json!({ "session_id": session_id, "unset": [IN_USE_KEY], "touch": false }),
    };
    let session_id = session_id.to_string();
    let written = async move {
        let writing = order.writing.lock().await;
        if order.latest.load(Ordering::SeqCst) != place {
            return;
        }
        match host.call(PATCH_META_FN, payload, PATCH_TIMEOUT_MS).await {
            Ok(_) => due.store(false, Ordering::SeqCst),
            Err(error) if absent(&error) => {
                tracing::debug!(%session_id, "no session::patch-meta: the account in use is not written");
                due.store(false, Ordering::SeqCst);
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not write the account in use; tried again at the next turn");
            }
        }
        drop(writing);
        orders.done(&session_id, &order, place);
    };
    tokio::spawn(capture_otel_context().attach(written));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FunctionDef, Handler, Registration};

    /// A session-manager whose first `session::patch-meta` answers late.
    struct Late {
        written: Mutex<Vec<Value>>,
        first: AtomicBool,
    }

    #[async_trait::async_trait]
    impl Host for Late {
        fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
            unreachable!("nothing registers")
        }
        async fn call(&self, _: &str, payload: Value, _: u64) -> Result<Value, String> {
            if self.first.swap(false, Ordering::SeqCst) {
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            }
            self.written
                .lock()
                .unwrap()
                .push(payload["set"][IN_USE_KEY].clone());
            Ok(json!({}))
        }
    }

    // Prevents: a delayed write of a replaced process's account landing over
    // the one the conversation runs on now (CodeRabbit on #2495).
    #[tokio::test]
    async fn a_later_account_in_use_is_never_overwritten_by_an_earlier_one() {
        let late = Arc::new(Late {
            written: Mutex::new(Vec::new()),
            first: AtomicBool::new(true),
        });
        let host: Arc<dyn Host> = late.clone();
        let (studio, default) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(true)),
        );
        let orders = InUseOrders::default();
        write_in_use(host.clone(), &orders, "s1", Some("studio"), studio.clone());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        write_in_use(
            host.clone(),
            &orders,
            "s1",
            Some("default"),
            default.clone(),
        );
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let written = late.written.lock().unwrap().clone();
        assert_eq!(written.last(), Some(&json!("default")), "{written:?}");
        assert!(!default.load(Ordering::SeqCst));
        assert!(!orders.knows("s1"), "forgotten");
    }

    #[test]
    fn the_owner_s_words_are_kept_and_nothing_else_of_its_error() {
        let error = r#"remote error (invocation_failed): handler error: {"code":"failed","message":"The Codex account \"studio\" has no folder any more: sign in to it again, or remove it."}"#;
        assert_eq!(
            refused("Codex", "Studio", error),
            Unplaced::words("The Codex account Studio can't be used now. The Codex account \"studio\" has no folder any more: sign in to it again, or remove it.".into())
        );
        let error = "timed out after 5000 ms at ws://127.0.0.1:1/?token=abc";
        let silent = refused("Codex", "Studio", error);
        assert_eq!(
            silent,
            Unplaced {
                words: "Codex's accounts didn't answer in time. Try again.".into(),
                retryable: true,
            }
        );
    }

    #[test]
    fn the_account_in_use_is_the_one_the_agent_runs_on_never_global() {
        let on = |id: &str, home: Option<&str>| Placed {
            account: Some(TurnAccount {
                id: id.into(),
                source: Some("global".into()),
                family: Some("codex".into()),
                name: None,
                why: None,
            }),
            home: home.map(|h| ("CODEX_HOME", h.to_string())),
            builtin: home.is_none(),
            fell_back: None,
        };
        assert_eq!(
            in_use(&on("studio", Some("/c/studio")), "codex", false).as_deref(),
            Some("studio")
        );
        // On the agent's own folder with no account: the built-in one.
        assert_eq!(
            in_use(&Placed::default(), "codex", false).as_deref(),
            Some("default")
        );
        // Unless the entry's own env names a folder: nobody knows its account.
        assert_eq!(in_use(&Placed::default(), "codex", true), None);
        let fallen = fallen("codex", "why".into());
        assert_eq!(in_use(&fallen, "codex", false).as_deref(), Some("default"));
        assert_eq!(fallen.fell_back.as_deref(), Some("why"));
    }
}
