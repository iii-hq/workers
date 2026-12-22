//! The account a conversation's Claude Code runs on (harness-hub D390,
//! D391): `metadata.account_in_use` of its Chat session, and the words the
//! Chat reads while a move to another account waits and once it is done.
//!
//! A conversation's chosen account (its pin, its project's, else the
//! default) and the one its Claude Code runs on differ until Claude Code
//! starts again: a move waits for what holds it (D392: its answer, its
//! sub-agents, a permission or a dialog). The apps drew only the chosen
//! one, so this worker writes the one in use on the conversation's session:
//! an account id, or `"global"` when Claude Code runs on the default
//! account's own place (`~/.claude`), which a client reads as the default
//! account of the moment (a switch changes that without a restart).
//!
//! - **When.** Each time Claude Code starts, moves or starts again for the
//!   conversation (`Worker::ensure_claude_for`), and for a conversation
//!   whose Claude Code is seen running with nothing written yet (an older
//!   conversation, D401): at the worker's start, and when a turn finds it
//!   running. Never cleared by a stop: Claude Code that stopped last ran
//!   there. Only conversations, never their sub-agents.
//! - **How.** `session::patch-meta { set: { account_in_use }, touch: false }`
//!   (D399): the key alone, so no other writer's key is lost, and
//!   `updated_at` stays, so the conversation lists keep their order (the
//!   write still emits `session::on-meta-updated`, which the apps follow).
//!   session-manager writes nothing when the value is the same.
//! - **A lost write is made again** (D400): the value and whether
//!   session-manager confirmed it are saved with the conversation
//!   (`sessions.json`), and a write that failed is tried again later and
//!   later (up to every [`RETRY_MAX_MS`]), also after the worker restarts.
//!   An older session-manager without `session::patch-meta` changes nothing
//!   else: the conversation goes on, the write is tried again now and then,
//!   and the log says why once.
//! - **A `harness.config_dir` of its own** (P150): its conversations run
//!   in a folder that may hold any sign-in. What is written is the account
//!   tmux says owns that folder, else nothing (the key is removed when an
//!   earlier value is there): never a guess. tmux that cannot say keeps the
//!   last value, and is asked again a few times while Claude Code stays in
//!   that folder.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::accounts::GLOBAL;
use crate::cli::background::Kind;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// The session metadata key (contract §2.9, D390).
pub const KEY: &str = "account_in_use";

/// The function that writes it.
pub const PATCH_META_FN: &str = "session::patch-meta";

/// The longest pause between two tries of a write that keeps failing.
pub const RETRY_MAX_MS: u64 = if cfg!(test) { 400 } else { 10 * 60 * 1000 };

/// The first pause after a failed write; each next one is twice as long.
const RETRY_FIRST_MS: u64 = if cfg!(test) { 50 } else { 2_000 };

/// tmux that could not name a folder's account is asked again this often,
/// this many times, while Claude Code stays in the folder.
const NAME_AGAIN_MS: u64 = if cfg!(test) { 50 } else { 5_000 };
const NAME_TRIES: u32 = 5;

/// The account a conversation's Claude Code runs on, and whether its Chat
/// session says so yet.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InUse {
    /// An account id, `"global"` (the default account's own place), or none
    /// (never ran, or a `harness.config_dir` no account owns).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The conversation's metadata may not say `account` yet: a write is
    /// due.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub due: bool,
    /// A write is on its way (one at a time, so they land in order).
    #[serde(skip)]
    writing: bool,
    /// Writes in a row that failed.
    #[serde(skip)]
    failures: u32,
    /// When the next try is due (ms).
    #[serde(skip)]
    next_ms: u64,
    /// How many times Claude Code started for the conversation in this
    /// run: a lookup of the account that began before a later start names
    /// an older place, and is dropped.
    #[serde(skip)]
    pub launch: u64,
    /// How many lookups of the account were done with their answer (kept
    /// or dropped): what a test waits for.
    #[cfg(test)]
    #[serde(skip)]
    pub settled: u32,
}

impl InUse {
    pub fn is_empty(&self) -> bool {
        self.account.is_none() && !self.due
    }

    /// Records that Claude Code runs on `account` now. True when a write is
    /// due (a new value, or `again`: written once more to be sure).
    pub fn set(&mut self, account: Option<String>, again: bool) -> bool {
        // Nothing was ever written, and there is nothing to write.
        if account.is_none() && self.account.is_none() && !self.due {
            return false;
        }
        if self.account != account || again {
            self.due = true;
            self.failures = 0;
            self.next_ms = 0;
        }
        self.account = account;
        self.due
    }

    /// The value a write starts with, if one is due now and none is on its
    /// way.
    fn begin(&mut self, now: u64) -> Option<Option<String>> {
        if !self.due || self.writing || now < self.next_ms {
            return None;
        }
        self.writing = true;
        Some(self.account.clone())
    }

    /// The write of `wrote` ended (`ok`). True when another one is due at
    /// once: the value changed meanwhile.
    fn end(&mut self, wrote: &Option<String>, ok: bool, now: u64) -> bool {
        self.writing = false;
        if !ok {
            self.failures = self.failures.saturating_add(1);
            self.next_ms = now + retry_delay(self.failures);
            return false;
        }
        self.failures = 0;
        if &self.account == wrote {
            self.due = false;
            return false;
        }
        true
    }

    /// The conversation is gone from session-manager: nothing to write.
    fn drop_due(&mut self) {
        self.due = false;
        self.writing = false;
    }

    /// Whether a write is due now and none is on its way.
    pub fn ready(&self, now: u64) -> bool {
        self.due && !self.writing && now >= self.next_ms
    }
}

/// The pause after the `failures`th failed write in a row.
pub fn retry_delay(failures: u32) -> u64 {
    let shift = failures.saturating_sub(1).min(20);
    RETRY_FIRST_MS.saturating_mul(1 << shift).min(RETRY_MAX_MS)
}

/// The `session::patch-meta` request that says `account`.
/// How long the name of an account is waited for, for a notice's words.
const LABEL_WAIT: std::time::Duration = std::time::Duration::from_millis(1_000);

pub fn patch(session_id: &str, account: Option<&str>) -> Value {
    match account {
        Some(account) => json!({
            "session_id": session_id,
            "set": { KEY: account },
            "touch": false,
        }),
        None => json!({
            "session_id": session_id,
            "unset": [KEY],
            "touch": false,
        }),
    }
}

/// What holds a move to another account (D392), for its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// Sub-agents still run: how many.
    SubAgents(usize),
    /// Claude Code waits on the person: a permission or a dialog.
    Asking,
    /// Its answer is under way.
    Answer,
    /// Claude Code's service could not say what it does.
    Unknown,
}

/// What ended with a move: its answer, sub-agents, and the background
/// commands and monitors (kind, label).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    pub answer: bool,
    pub sub_agents: usize,
    pub commands: Vec<(Kind, String)>,
}

/// Where Claude Code was when a lookup of its account began: its start
/// ([`InUse::launch`]) and its folder.
struct Seen {
    launch: u64,
    dir: Option<std::path::PathBuf>,
}

impl Seen {
    /// Claude Code has not started again, nor moved, since.
    fn holds(&self, s: &crate::cli::sess::Sess) -> bool {
        s.in_use.launch == self.launch && s.config_dir == self.dir
    }
}

impl Ended {
    pub fn is_empty(&self) -> bool {
        !self.answer && self.sub_agents == 0 && self.commands.is_empty()
    }
}

/// "1 sub-agent", "2 sub-agents".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// `items` joined as a person reads a list: "a", "a and b", "a, b and c".
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How many labels a list names before "and N more".
const LABELS_NAMED: usize = 3;

/// "1 background command (Wait for the review)".
fn commands_of(kind: Kind, commands: &[(Kind, String)]) -> Option<String> {
    let labels: Vec<&String> = commands
        .iter()
        .filter(|(k, _)| *k == kind)
        .map(|(_, l)| l)
        .collect();
    if labels.is_empty() {
        return None;
    }
    let (one, many) = match kind {
        Kind::Shell => ("background command", "background commands"),
        Kind::Monitor => ("monitor", "monitors"),
    };
    let mut named: Vec<String> = labels
        .iter()
        .take(LABELS_NAMED)
        .map(|l| l.to_string())
        .collect();
    if labels.len() > LABELS_NAMED {
        named.push(format!("{} more", labels.len() - LABELS_NAMED));
    }
    Some(format!(
        "{} ({})",
        count(labels.len(), one, many),
        listed(&named)
    ))
}

/// The notice of a move to the account `to` that waits (D391): "Still on
/// Black Trench: it moves to Acmed when 1 sub-agent finishes." `from`: the
/// account in use, when it is known.
pub fn move_held(from: Option<&str>, to: &str, holds: Holds) -> String {
    let when = match holds {
        Holds::SubAgents(n) => format!(
            "{} {}",
            count(n, "sub-agent", "sub-agents"),
            if n == 1 { "finishes" } else { "finish" }
        ),
        Holds::Asking => "you answer what Claude Code asks".to_string(),
        Holds::Answer => "its answer ends".to_string(),
        Holds::Unknown => "Claude Code is idle".to_string(),
    };
    match from {
        Some(from) => format!("Still on {from}: it moves to {to} when {when}."),
        None => format!("This conversation moves to {to} when {when}."),
    }
}

/// The notice of a move that waited and no longer does: the conversation's
/// account is the one in use again.
pub fn move_dropped(on: &str) -> String {
    format!("Stays on {on}.")
}

/// The notice of a done move (D391): "Now on Acmed. Ended with the move: 1
/// background command (Wait for the review)."
pub fn moved(to: &str, ended: &Ended) -> String {
    let mut line = format!("Now on {to}.");
    if let Some(what) = ended_words(ended) {
        line.push_str(&format!(" Ended with the move: {what}."));
    }
    line
}

/// What ended, in the person's words, if anything did.
pub fn ended_words(ended: &Ended) -> Option<String> {
    let mut parts = Vec::new();
    if ended.answer {
        parts.push("its answer".to_string());
    }
    if ended.sub_agents > 0 {
        parts.push(count(ended.sub_agents, "sub-agent", "sub-agents"));
    }
    parts.extend(commands_of(Kind::Shell, &ended.commands));
    parts.extend(commands_of(Kind::Monitor, &ended.commands));
    (!parts.is_empty()).then(|| listed(&parts))
}

impl Worker {
    /// The account Claude Code runs on in the folder `dir` (`None`: the
    /// worker's own): `account` when the launch resolved one for that
    /// folder; `"global"` for the slot; else the account tmux says owns the
    /// folder (P150), if any.
    pub(crate) async fn in_use_at(
        &self,
        dir: Option<&Path>,
        account: Option<&str>,
    ) -> Option<String> {
        self.in_use_known(dir, account).await.ok().flatten()
    }

    /// [`Self::in_use_at`], `Err` when tmux could not say.
    async fn in_use_known(
        &self,
        dir: Option<&Path>,
        account: Option<&str>,
    ) -> Result<Option<String>, String> {
        match (dir, account) {
            (Some(_), Some(account)) => Ok(Some(account.to_string())),
            (None, _) if self.own_folder_is_slot() => Ok(Some(GLOBAL.to_string())),
            (None, _) => self.folder_account_known(&self.config.config_dir).await,
            (Some(dir), None) if crate::cli::folder::is_slot(dir) => Ok(Some(GLOBAL.to_string())),
            (Some(dir), None) => self.folder_account_known(dir).await,
        }
    }

    /// Claude Code (re)started for the conversation `id` in the folder
    /// `dir`, on `account` when the launch resolved it: the conversation's
    /// metadata says so (D390), written now and again until
    /// session-manager takes it.
    pub(crate) async fn now_runs_on(
        self: &Arc<Self>,
        id: &str,
        dir: Option<&Path>,
        account: Option<&str>,
    ) {
        // This start, where it runs now: a lookup that ends after a later
        // start, or a move, names an older place.
        let Some(at) = self.with(id, |s| {
            s.in_use.launch += 1;
            Seen {
                launch: s.in_use.launch,
                dir: s.config_dir.clone(),
            }
        }) else {
            return;
        };
        match self.in_use_known(dir, account).await {
            Ok(in_use) => self.runs_on_if(id, in_use, &at),
            // tmux that cannot say never unsets what was known: the last
            // value stays, and tmux is asked again while Claude Code stays
            // there.
            Err(error) => {
                tracing::info!(session = %id, %error, "tmux could not name the account of the folder Claude Code runs in: the account in use stays as it was, and is asked again");
                self.name_again(id, dir.map(Path::to_path_buf), at);
            }
        }
    }

    /// Asks tmux again for the account of the folder Claude Code started in
    /// for the conversation `id` (`at`), a few times; stops once Claude Code
    /// started again or is elsewhere.
    fn name_again(self: &Arc<Self>, id: &str, dir: Option<std::path::PathBuf>, at: Seen) {
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            for _ in 0..NAME_TRIES {
                tokio::time::sleep(std::time::Duration::from_millis(NAME_AGAIN_MS)).await;
                if me.with(&id, |s| at.holds(s)) != Some(true) {
                    return;
                }
                if let Ok(in_use) = me.in_use_known(dir.as_deref(), None).await {
                    me.runs_on_if(&id, in_use, &at);
                    return;
                }
            }
        });
    }

    /// [`Self::runs_on`], only while Claude Code is where `at` saw it: no
    /// later start and the same folder, checked as it is recorded.
    fn runs_on_if(self: &Arc<Self>, id: &str, account: Option<String>, at: &Seen) {
        let due = self
            .with(id, |s| {
                #[cfg(test)]
                {
                    s.in_use.settled += 1;
                }
                if !at.holds(s) {
                    tracing::debug!(session = %id, "an account lookup from an earlier start of Claude Code is dropped");
                    return false;
                }
                s.parent.is_none() && s.in_use.set(account.clone(), true)
            })
            .unwrap_or(false);
        if due {
            tracing::info!(session = %id, account = account.as_deref().unwrap_or("-"), "the conversation's Claude Code runs on this account");
            self.save_state();
            self.write_in_use(id);
        }
    }

    /// Records `account` as the account in use of the conversation `id`
    /// and writes it when that is due (`again`: once more, even when it is
    /// the value known). The worker commits through [`Self::runs_on_if`].
    #[cfg(test)]
    pub(crate) fn runs_on(self: &Arc<Self>, id: &str, account: Option<String>, again: bool) {
        let due = self
            .with(id, |s| {
                s.parent.is_none() && s.in_use.set(account.clone(), again)
            })
            .unwrap_or(false);
        if due {
            tracing::info!(session = %id, account = account.as_deref().unwrap_or("-"), "the conversation's Claude Code runs on this account");
            self.save_state();
            self.write_in_use(id);
        }
    }

    /// For a conversation whose Claude Code is seen running (D401): what
    /// it runs on, written when nothing was yet; written again when it
    /// was, in case its metadata lost it.
    pub(crate) async fn seen_running(self: &Arc<Self>, id: &str) {
        let Some((known, at)) = self
            .with(id, |s| {
                (s.parent.is_none()).then(|| {
                    (
                        s.in_use.account.clone(),
                        Seen {
                            launch: s.in_use.launch,
                            dir: s.config_dir.clone(),
                        },
                    )
                })
            })
            .flatten()
        else {
            return;
        };
        let account = match known {
            Some(known) => Some(known),
            None => self.in_use_at(at.dir.as_deref(), None).await,
        };
        if account.is_some() {
            self.runs_on_if(id, account, &at);
        }
    }

    /// Writes the account in use of `id` (one write at a time; the next
    /// try is due later when it fails).
    pub(crate) fn write_in_use(self: &Arc<Self>, id: &str) {
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            loop {
                let Some(account) = me.with(&id, |s| s.in_use.begin(now_ms())).flatten() else {
                    return;
                };
                let answer = me
                    .call(PATCH_META_FN, patch(&id, account.as_deref()), 10_000)
                    .await;
                let gone = answer
                    .as_ref()
                    .err()
                    .is_some_and(|e| format!("{e:#}").contains("session/not_found"));
                let again = me
                    .with(&id, |s| {
                        if gone {
                            s.in_use.drop_due();
                            return false;
                        }
                        let again = s.in_use.end(&account, answer.is_ok(), now_ms());
                        if answer.is_err() && s.in_use.failures == 1 {
                            tracing::warn!(session = %id, error = %answer.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default(), "the account in use could not be written to the conversation; trying again later");
                        }
                        again
                    })
                    .unwrap_or(false);
                if answer.is_ok() || gone {
                    me.save_state();
                }
                if !again {
                    return;
                }
            }
        });
    }

    /// The writes due again (`spawn_loops`, every second).
    pub(crate) fn in_use_tick(self: &Arc<Self>) {
        let due: Vec<String> = {
            let now = now_ms();
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && s.in_use.ready(now))
                .map(|s| s.session_id.clone())
                .collect()
        };
        for id in due {
            self.write_in_use(&id);
        }
    }

    /// At the worker's start: the account in use of every conversation
    /// whose Claude Code still runs (D401), and the writes left due.
    pub(crate) async fn in_use_after_boot(self: &Arc<Self>) {
        let ids: Vec<(String, String)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none())
                .filter_map(|s| s.bg.clone().map(|b| (s.session_id.clone(), b)))
                .collect()
        };
        for (id, bg) in ids {
            let config = self.claude_config(&id);
            if matches!(crate::cli::bg::find(&config, &bg).await, Ok(Some(_))) {
                self.seen_running(&id).await;
            }
        }
        self.in_use_tick();
    }

    /// A restart the turn wants waits for Claude Code (`ensure_claude_for`,
    /// `Start::Keep`): said once in the Chat until it happens. A move to
    /// another account (`moving`, to the folder `wanted`, on `account`)
    /// says where it goes and what holds it (D391), again when it is to
    /// go elsewhere since; any other restart keeps [`RESTART_HELD`]'s words.
    pub(crate) async fn tell_held(
        self: &Arc<Self>,
        id: &str,
        moving: bool,
        wanted: Option<&Path>,
        account: Option<&str>,
        holds: Holds,
    ) {
        if moving {
            let to = self.in_use_at(wanted, account).await;
            let key = to.clone().unwrap_or_default();
            if self.with(id, |s| s.move_held_told.as_deref() == Some(key.as_str())) == Some(true) {
                return;
            }
            let (known, folder) = self
                .with(id, |s| (s.in_use.account.clone(), s.config_dir.clone()))
                .unwrap_or_default();
            let from = match known {
                Some(known) => Some(known),
                None => self.in_use_at(folder.as_deref(), None).await,
            };
            let from_label = match &from {
                Some(from) => self.account_label(from).await,
                None => None,
            };
            let to_label = match &to {
                Some(to) => self.account_label(to).await,
                None => None,
            };
            // The same account in another place (it became the default):
            // nothing to say of accounts.
            if let Some(to_label) = to_label.filter(|t| from_label.as_ref() != Some(t)) {
                self.with(id, |s| {
                    s.move_held_told = Some(key);
                    s.restart_held_told = true;
                });
                self.notice(id, &move_held(from_label.as_deref(), &to_label, holds))
                    .await;
                return;
            }
        }
        if self.with(id, |s| !std::mem::replace(&mut s.restart_held_told, true)) == Some(true) {
            self.notice(id, crate::cli::turns::RESTART_HELD).await;
        }
    }

    /// A move the Chat was told waits is off: the conversation's account is
    /// the one in use again. Said once.
    pub(crate) async fn tell_move_dropped(self: &Arc<Self>, id: &str) {
        let Some(Some(_)) = self.with(id, |s| s.move_held_told.take()) else {
            return;
        };
        let on = self.with(id, |s| s.in_use.account.clone()).flatten();
        let label = match &on {
            Some(on) => self.account_label(on).await,
            None => None,
        };
        if let Some(label) = label {
            self.notice(id, &move_dropped(&label)).await;
        }
    }

    /// The account a done move went to, for its notice: the account in use
    /// now, when people call it otherwise than `was` (the account in use
    /// before the move). None for the same account in another place.
    pub(crate) async fn moved_label(&self, id: &str, was: Option<&str>) -> Option<String> {
        let now = self.with(id, |s| s.in_use.account.clone()).flatten()?;
        let to = self.account_label(&now).await?;
        let from = match was {
            Some(was) => self.account_label(was).await,
            None => None,
        };
        (from.as_deref() != Some(to.as_str())).then_some(to)
    }

    /// What people call the account in use `account` (an id, or `"global"`:
    /// the default account), asked of tmux now; none when it cannot say in
    /// time.
    pub(crate) async fn account_label(&self, account: &str) -> Option<String> {
        let asked = (account != GLOBAL).then_some(account);
        // Words only: a slow tmux never holds the message they go with.
        let place = tokio::time::timeout(LABEL_WAIT, self.accounts.sign_in(asked))
            .await
            .ok()?
            .ok()?;
        Some(place.label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_move_says_what_holds_it() {
        assert_eq!(
            move_held(Some("Black Trench"), "Acmed", Holds::SubAgents(1)),
            "Still on Black Trench: it moves to Acmed when 1 sub-agent finishes."
        );
        assert_eq!(
            move_held(Some("Studio"), "Personal", Holds::SubAgents(2)),
            "Still on Studio: it moves to Personal when 2 sub-agents finish."
        );
        assert_eq!(
            move_held(Some("Studio"), "Personal", Holds::Asking),
            "Still on Studio: it moves to Personal when you answer what Claude Code asks."
        );
        assert_eq!(
            move_held(Some("Studio"), "Personal", Holds::Answer),
            "Still on Studio: it moves to Personal when its answer ends."
        );
        assert_eq!(
            move_held(None, "Personal", Holds::Unknown),
            "This conversation moves to Personal when Claude Code is idle."
        );
    }

    #[test]
    fn a_done_move_names_what_ended_with_it() {
        let ended = Ended {
            commands: vec![(Kind::Shell, "Wait for the review".into())],
            ..Ended::default()
        };
        assert_eq!(
            moved("Acmed", &ended),
            "Now on Acmed. Ended with the move: 1 background command (Wait for the review)."
        );
        assert_eq!(moved("Acmed", &Ended::default()), "Now on Acmed.");
        let ended = Ended {
            answer: true,
            sub_agents: 2,
            commands: vec![
                (Kind::Shell, "Build".into()),
                (Kind::Monitor, "Watch CI".into()),
                (Kind::Shell, "Serve".into()),
            ],
        };
        assert_eq!(
            moved("Personal", &ended),
            "Now on Personal. Ended with the move: its answer, 2 sub-agents, 2 background commands (Build and Serve) and 1 monitor (Watch CI)."
        );
        let many: Vec<(Kind, String)> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|l| (Kind::Shell, l.to_string()))
            .collect();
        assert_eq!(
            ended_words(&Ended {
                commands: many,
                ..Ended::default()
            })
            .unwrap(),
            "5 background commands (a, b, c and 2 more)"
        );
    }

    // Prevents: a write that keeps failing (an older session-manager, one
    // that is away) tried in a tight loop, or never again.
    #[test]
    fn a_failed_write_is_tried_again_later_and_later() {
        let mut in_use = InUse::default();
        assert!(in_use.set(Some("work".into()), false));
        let wrote = in_use.begin(0).unwrap();
        assert_eq!(wrote.as_deref(), Some("work"));
        // One write at a time.
        assert_eq!(in_use.begin(0), None);
        assert!(!in_use.end(&wrote, false, 1_000));
        assert!(in_use.due);
        assert_eq!(in_use.begin(1_000), None, "not before the pause");
        assert!(in_use.ready(1_000 + retry_delay(1)));
        let wrote = in_use.begin(1_000 + retry_delay(1)).unwrap();
        assert!(!in_use.end(&wrote, true, 2_000));
        assert!(!in_use.due, "written");
        assert!(retry_delay(2) > retry_delay(1));
        assert_eq!(retry_delay(40), RETRY_MAX_MS);
    }

    // Prevents: a move made while a write was on its way left unwritten (the
    // write ends with the old value and marks it done).
    #[test]
    fn a_value_that_changed_during_a_write_is_written_next() {
        let mut in_use = InUse::default();
        in_use.set(Some("work".into()), false);
        let wrote = in_use.begin(0).unwrap();
        in_use.set(Some(GLOBAL.into()), false);
        assert!(in_use.end(&wrote, true, 1), "the new value is due at once");
        assert_eq!(in_use.begin(1).unwrap().as_deref(), Some(GLOBAL));
    }

    #[test]
    fn nothing_is_written_for_a_conversation_that_never_said_an_account() {
        let mut in_use = InUse::default();
        assert!(!in_use.set(None, true));
        assert!(in_use.is_empty());
        // Once one was said, none removes it.
        in_use.set(Some("work".into()), false);
        let wrote = in_use.begin(0).unwrap();
        in_use.end(&wrote, true, 1);
        assert!(in_use.set(None, false));
        assert_eq!(
            patch("s1", None),
            json!({ "session_id": "s1", "unset": [KEY], "touch": false })
        );
    }

    // Prevents: the header naming a folder Claude Code already left (the
    // person's report): a lookup of the account that began before a later
    // start of Claude Code (tmux slow to answer) wrote its older folder's
    // account over the later start's. Here, as Claude Code is seen running.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_begun_when_seen_running_never_overwrites_a_later_start() {
        a_lookup_from_an_earlier_start(Lookup::SeenRunning, Then::StartsElsewhere).await;
    }

    // Prevents: the same, for the lookup a start of Claude Code makes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_begun_at_a_start_never_overwrites_a_later_start() {
        a_lookup_from_an_earlier_start(Lookup::Start, Then::StartsElsewhere).await;
    }

    // Prevents: the same, for tmux asked again after it did not answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_asked_again_never_overwrites_a_later_start() {
        a_lookup_from_an_earlier_start(Lookup::AskedAgain, Then::StartsElsewhere).await;
    }

    // Prevents: a lookup begun before a move of the conversation's folder,
    // which ends before Claude Code started there (no later start yet),
    // naming the folder it left.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_begun_before_a_move_never_names_the_folder_left() {
        a_lookup_from_an_earlier_start(Lookup::SeenRunning, Then::Moves).await;
    }

    // Prevents: a lookup begun at a start, which ends after Claude Code
    // started again in the same folder on an account it named, taking that
    // account off (tmux did not name the folder's account yet then).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_begun_at_a_start_never_overwrites_a_later_start_there() {
        a_lookup_from_an_earlier_start(Lookup::Start, Then::StartsAgainThere).await;
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Lookup {
        SeenRunning,
        Start,
        AskedAgain,
    }

    /// What happens while tmux holds the lookup.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Then {
        /// Claude Code starts again in Personal's folder.
        StartsElsewhere,
        /// The conversation's folder moves to Personal's; nothing started.
        Moves,
        /// Claude Code starts again in the same folder, on Studio.
        StartsAgainThere,
    }

    /// A lookup that tmux holds (`path`) of the folder Claude Code runs in
    /// (Studio's; one tmux names no account for with
    /// [`Then::StartsAgainThere`]); `then` happens; then tmux answers the
    /// old lookup, which changes nothing.
    async fn a_lookup_from_an_earlier_start(path: Lookup, then: Then) {
        use crate::accounts::testing::{FakeEngine, tmux_error};
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let root = tempfile::tempdir().unwrap();
        let accounts = root.path().join("accounts");
        let up = Arc::new(AtomicBool::new(path != Lookup::AskedAgain));
        let (answers, listed) = (up.clone(), accounts.clone());
        let engine = FakeEngine::new(move |_, _| {
            if !answers.load(SeqCst) {
                return Err(tmux_error("failed"));
            }
            Ok(json!({ "global": "acme", "accounts": [
                { "id": "studio", "name": "Studio", "dir": listed.join("studio"), "signed_in": true },
                { "id": "personal", "name": "Personal", "dir": listed.join("personal"), "signed_in": true },
            ] }))
        });
        let config = crate::cli::worker::tests_support::worker(root.path())
            .config
            .clone();
        let w = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(crate::accounts::TmuxAccounts::new(engine.clone())),
        );
        let (personal, team) = (accounts.join("personal"), accounts.join("team"));
        let studio = if then == Then::StartsAgainThere {
            team
        } else {
            accounts.join("studio")
        };
        let mut s = crate::cli::sess::Sess::new("c1", "/w");
        s.config_dir = Some(studio.clone());
        w.world().sessions.insert("c1".into(), s);
        let in_use = |w: &Worker| w.with("c1", |s| s.in_use.account.clone()).flatten();
        let settled = |w: &Worker| w.with("c1", |s| s.in_use.settled).unwrap();
        let asked = |engine: &FakeEngine| engine.calls.lock().unwrap().len();
        async fn until(what: &str, done: impl Fn() -> bool) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !done() {
                assert!(std::time::Instant::now() < deadline, "timed out: {what}");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
        // tmux holds the lookup of Studio's folder.
        let (open, gate) = tokio::sync::oneshot::channel::<()>();
        let a = w.clone();
        if path == Lookup::AskedAgain {
            // tmux away as it starts: asked again, a moment later.
            w.now_runs_on("c1", Some(&studio), None).await;
            up.store(true, SeqCst);
        }
        let before = asked(&engine);
        engine.pause_next(async move {
            let _ = gate.await;
        });
        let slow = match path {
            Lookup::SeenRunning => tokio::spawn(async move { a.seen_running("c1").await }),
            Lookup::Start => {
                let at = studio.clone();
                tokio::spawn(async move { a.now_runs_on("c1", Some(&at), None).await })
            }
            Lookup::AskedAgain => tokio::spawn(async {}),
        };
        until("the lookup is under way", || asked(&engine) > before).await;
        let expected = match then {
            Then::StartsElsewhere => {
                w.with("c1", |s| s.config_dir = Some(personal.clone()));
                w.now_runs_on("c1", Some(&personal), Some("personal")).await;
                Some("personal")
            }
            Then::Moves => {
                w.with("c1", |s| s.config_dir = Some(personal.clone()));
                None
            }
            Then::StartsAgainThere => {
                w.now_runs_on("c1", Some(&studio), Some("studio")).await;
                Some("studio")
            }
        };
        assert_eq!(in_use(&w).as_deref(), expected, "{path:?} {then:?}");
        let tried = settled(&w);
        let _ = open.send(());
        slow.await.unwrap();
        // The old lookup has its answer, and is done with it.
        until("the old lookup settles", || settled(&w) > tried).await;
        assert_eq!(in_use(&w).as_deref(), expected, "{path:?} {then:?}");
    }

    // Prevents: tmux that does not answer once (busy, restarting) taking the
    // account off a conversation's header although Claude Code still runs
    // on it: the last value stays, and tmux is asked again while Claude
    // Code stays in that folder.
    #[tokio::test]
    async fn tmux_that_cannot_name_a_folders_account_keeps_the_last_one() {
        use crate::accounts::TmuxAccounts;
        use crate::accounts::testing::{FakeEngine, tmux_error};
        let root = tempfile::tempdir().unwrap();
        let accounts = root.path().join("accounts");
        let up = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let answers = up.clone();
        let listed = accounts.clone();
        let engine = FakeEngine::new(move |_, _| {
            if !answers.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(tmux_error("failed"));
            }
            Ok(json!({ "global": "acme", "accounts": [
                { "id": "studio", "name": "Studio", "dir": listed.join("studio"), "signed_in": true },
                { "id": "personal", "name": "Personal", "dir": listed.join("personal"), "signed_in": true },
            ] }))
        });
        let config = crate::cli::worker::tests_support::worker(root.path())
            .config
            .clone();
        let w = Worker::with_accounts(
            iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(engine)),
        );
        let (studio, personal) = (accounts.join("studio"), accounts.join("personal"));
        let mut s = crate::cli::sess::Sess::new("c1", "/w");
        s.config_dir = Some(studio.clone());
        w.world().sessions.insert("c1".into(), s);
        let in_use = |w: &Worker| w.with("c1", |s| s.in_use.account.clone()).flatten();
        w.now_runs_on("c1", Some(&studio), None).await;
        assert_eq!(in_use(&w).as_deref(), Some("studio"));
        // tmux away as Claude Code starts in Personal's folder: kept.
        up.store(false, std::sync::atomic::Ordering::SeqCst);
        w.with("c1", |s| s.config_dir = Some(personal.clone()));
        w.now_runs_on("c1", Some(&personal), None).await;
        assert_eq!(in_use(&w).as_deref(), Some("studio"), "never unset");
        // tmux back: asked again, it names Personal.
        up.store(true, std::sync::atomic::Ordering::SeqCst);
        let until = now_ms() + 2_000;
        while in_use(&w).as_deref() != Some("personal") && now_ms() < until {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(in_use(&w).as_deref(), Some("personal"));
    }

    // Prevents: an older session-manager (no `session::patch-meta`) or one
    // that is away breaking a turn, or the write given up for good: it is
    // tried again, later and later, and written once session-manager takes
    // it; a conversation session-manager no longer has is dropped.
    #[tokio::test]
    async fn an_older_session_manager_has_the_write_tried_again_later() {
        use crate::cli::worker::tests_support::{calls, record_calls, reply, worker};
        let root = tempfile::tempdir().unwrap();
        let w = worker(root.path());
        record_calls(&w);
        w.world()
            .sessions
            .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
        let answer = Arc::new(std::sync::Mutex::new(
            json!({ "__error": "function_not_found: Function session::patch-meta not found" }),
        ));
        let answered = answer.clone();
        reply(&w, PATCH_META_FN, move |_| answered.lock().unwrap().clone());
        let writes = |w: &Worker| {
            calls(w)
                .into_iter()
                .filter(|(f, _)| f == PATCH_META_FN)
                .count()
        };
        w.runs_on("c1", Some("work".into()), true);
        let until = now_ms() + 2_000;
        while writes(&w) == 0 && now_ms() < until {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(writes(&w), 1);
        assert_eq!(w.with("c1", |s| s.in_use.due), Some(true));
        // The tick tries again once the pause is over, and again.
        let until = now_ms() + 3_000;
        while writes(&w) < 3 && now_ms() < until {
            w.in_use_tick();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(writes(&w) >= 3, "{}", writes(&w));
        // session-manager takes it: done, nothing more is sent.
        *answer.lock().unwrap() = json!({ "updated": true });
        let until = now_ms() + 3_000;
        while w.with("c1", |s| s.in_use.due) == Some(true) && now_ms() < until {
            w.in_use_tick();
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert_eq!(w.with("c1", |s| s.in_use.due), Some(false));
        let sent = writes(&w);
        w.in_use_tick();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(writes(&w), sent);
        // A conversation session-manager does not have: not tried again.
        *answer.lock().unwrap() = json!({ "__error": "session/not_found" });
        w.runs_on("c1", Some(GLOBAL.into()), true);
        let until = now_ms() + 2_000;
        while writes(&w) == sent && now_ms() < until {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(w.with("c1", |s| s.in_use.due), Some(false));
        // A sub-agent's session never says an account.
        let mut child = crate::cli::sess::Sess::new("c1_a1", "/w");
        child.parent = Some("c1".into());
        w.world().sessions.insert("c1_a1".into(), child);
        let before = writes(&w);
        w.runs_on("c1_a1", Some("work".into()), true);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(writes(&w), before);
    }
}
