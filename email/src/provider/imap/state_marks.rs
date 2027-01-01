//! A [`MarkStore`] on the `state` worker, in a namespace of this worker's
//! own.
//!
//! The worker claims its own namespace with `state::claim-namespace`
//! (`state` 0.21.5 and later have it), as the
//! `cron` worker does: the scope [`STATE_SCOPE`] leaves the public
//! `state::*` functions and `state::on-changed`, and `state` serves it
//! through `email::state::get` and `email::state::compare-and-set`, the only
//! way to write it. A mark's key names the login: it leaves
//! `state::on-changed` and `state::list`. `state` does not restrict
//! `email::state::*` by caller; `iii-permissions.yaml` denies it to agents.
//!
//! Every write is a compare-and-set from what this process last read or
//! wrote: one that finds a higher mark of the same `UIDVALIDITY` (another
//! process got further) keeps that one, here too, so a mark never moves back
//! across processes either. Where `state` keeps no namespace for this worker
//! (an older `state`, or one that refuses the claim for good) the marks stay
//! in this process's memory, said once in the log, and are never written to a
//! public scope. A claim that fails for now is tried again, like one that got
//! no answer.
//!
//! One claim call is in flight at a time, and a listener that asks while one
//! is in flight takes its answer instead of making its own: every listener
//! starts at once, and a hung `state` then costs each attempt one call
//! timeout however many folders are watched.

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

use super::resume::{Mark, MarkStore, Place, Stored, behind, newest};

/// The namespace is named after this worker: `state` gives it to no other.
pub const STATE_PREFIX: &str = "email";
/// The private `state` scope that holds the marks; one key per [`Place`].
pub const STATE_SCOPE: &str = "email_new_mail_marks";
const CLAIM_FN: &str = "state::claim-namespace";
const GET_FN: &str = "email::state::get";
const CAS_FN: &str = "email::state::compare-and-set";
/// What answers whether a `state` without `state::claim-namespace` is there.
const PUBLIC_GET_FN: &str = "state::get";
const STATE_TIMEOUT_MS: u64 = 5_000;
/// A `state` call that fails after this long (it hung until its timeout)
/// pauses saves for [`STATE_COOLDOWN`], so a hung `state` costs a catch-up
/// one timeout instead of one per message. Loads are never paused, so a
/// listener starting up still finds its mark; quick failures (no `state`
/// worker yet) pause nothing: the listener's start retries them.
const SLOW_FAILURE: Duration = Duration::from_secs(1);
const STATE_COOLDOWN: Duration = Duration::from_secs(30);
/// Compare-and-sets one save makes before it leaves the mark in memory, while
/// other writers keep changing it.
const CAS_ATTEMPTS: usize = 3;

/// How [`StateMarks`] reaches `state`: the engine, or a stand-in in tests.
#[async_trait]
pub trait StateBus: Send + Sync {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error>;
}

#[async_trait]
impl StateBus for IIIClient {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.call(CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(STATE_TIMEOUT_MS),
        })
        .await
    }
}

/// Where the claim of the namespace stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Claim {
    /// Not made yet, or the last try got no answer or failed for now.
    Pending,
    Claimed,
    /// `state` answered but keeps no namespace for this worker: it has no
    /// `state::claim-namespace`, or it refused the claim for good. A
    /// listener's start tries again; saves do not.
    NotKept,
}

/// What a call may do with the marks in `state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Kept,
    NotKept,
    Unanswered,
}

/// A [`MarkStore`] on the `state` worker's private namespace for this worker.
/// It also remembers the last mark it saved per folder, so a listener that
/// reconnects while `state` is down (or behind) resumes from it.
pub struct StateMarks {
    bus: Arc<dyn StateBus>,
    claim: Mutex<Claim>,
    /// Held while a claim call is in flight: every listener starts at once.
    claiming: tokio::sync::Mutex<()>,
    /// How many claim attempts have ended, and what the last one gave. A
    /// caller that waited for `claiming` while an attempt was in flight takes
    /// that attempt's answer instead of making a claim call of its own.
    attempts: Mutex<(u64, Access)>,
    unavailable: AtomicBool,
    said_not_kept: AtomicBool,
    /// When the last slow failure happened.
    hung_at: Mutex<Option<Instant>>,
    /// The highest mark this process saved or read per key.
    saved: Mutex<HashMap<String, Mark>>,
    /// What `state` holds per key as this process last read or wrote it
    /// (`null` for nothing): what the next write expects.
    seen: Mutex<HashMap<String, Value>>,
}

impl StateMarks {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self::on(iii)
    }

    pub fn on(bus: Arc<dyn StateBus>) -> Self {
        Self {
            bus,
            claim: Mutex::new(Claim::Pending),
            claiming: tokio::sync::Mutex::default(),
            attempts: Mutex::new((0, Access::Unanswered)),
            unavailable: AtomicBool::new(false),
            said_not_kept: AtomicBool::new(false),
            hung_at: Mutex::default(),
            saved: Mutex::default(),
            seen: Mutex::default(),
        }
    }

    /// Keeps `mark` in memory unless it is behind the one kept for `key`
    /// (same `UIDVALIDITY`, lower UID); says whether it was kept.
    fn keep(&self, key: &str, mark: Mark) -> bool {
        let Ok(mut saved) = self.saved.lock() else {
            return true;
        };
        let behind = behind(saved.get(key).copied(), mark);
        if !behind {
            saved.insert(key.to_string(), mark);
        }
        !behind
    }

    fn saved(&self, key: &str) -> Option<Mark> {
        self.saved.lock().ok()?.get(key).copied()
    }

    fn see(&self, key: &str, value: Value) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.insert(key.to_string(), value);
        }
    }

    fn seen(&self, key: &str) -> Value {
        let seen = self.seen.lock().ok();
        seen.and_then(|seen| seen.get(key).cloned())
            .unwrap_or(Value::Null)
    }

    fn claim(&self) -> Claim {
        self.claim.lock().map_or(Claim::Pending, |claim| *claim)
    }

    fn set_claim(&self, to: Claim) {
        if let Ok(mut claim) = self.claim.lock() {
            *claim = to;
        }
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let started = Instant::now();
        let result = self.bus.ask(function_id, payload).await;
        if result.is_err()
            && started.elapsed() >= SLOW_FAILURE
            && let Ok(mut at) = self.hung_at.lock()
        {
            *at = Some(Instant::now());
        }
        result
    }

    fn cooling_down(&self) -> bool {
        let hung_at = self.hung_at.lock().ok().and_then(|at| *at);
        cooling_down(hung_at, Instant::now())
    }

    fn reachable(&self) {
        if self.unavailable.swap(false, Ordering::Relaxed) {
            tracing::info!(
                "state is reachable again; email::on-new-mail resumes from stored marks"
            );
        }
    }

    fn unavailable(&self, function_id: &str, error: &Error) {
        // Logged once per outage: every listener shares this store.
        if !self.unavailable.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                function_id,
                %error,
                "state is unavailable; new-mail marks are kept in memory only, and a listener \
                 with no mark in memory starts from UIDNEXT - 1"
            );
        } else {
            tracing::debug!(function_id, %error, "state call failed");
        }
    }

    fn not_kept(&self, why: &str) -> Access {
        self.set_claim(Claim::NotKept);
        if !self.said_not_kept.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "{why}; new-mail marks are kept in memory only, never in public state, and a \
                 listener with no mark in memory starts from UIDNEXT - 1"
            );
        }
        Access::NotKept
    }

    /// An accessor `state` no longer serves (it restarted without the
    /// claim): claim again on the next call.
    fn lost(&self, error: &Error) {
        if absent(error) {
            self.set_claim(Claim::Pending);
        }
    }

    /// The claim attempts that have ended, and what the last one gave.
    fn last_attempt(&self) -> (u64, Access) {
        self.attempts
            .lock()
            .map_or((0, Access::Unanswered), |attempts| *attempts)
    }

    /// Claims the namespace unless it is claimed: on every load that finds it
    /// not claimed (a listener's start), and on saves while `state` has not
    /// answered. One attempt at a time: a caller that asks while one is in
    /// flight waits for it and takes its answer.
    async fn access(&self, at_start: bool) -> Access {
        // Read before anything else: an attempt that ends from here on
        // answers for this caller too.
        let (asked_after, _) = self.last_attempt();
        let settled = |claim| match claim {
            Claim::Claimed => Some(Access::Kept),
            Claim::NotKept if !at_start => Some(Access::NotKept),
            _ => None,
        };
        if let Some(access) = settled(self.claim()) {
            return access;
        }
        let _in_flight = self.claiming.lock().await;
        let (ended, answer) = self.last_attempt();
        if ended != asked_after {
            return answer;
        }
        let answer = self.try_claim().await;
        if let Ok(mut attempts) = self.attempts.lock() {
            *attempts = (ended.wrapping_add(1), answer);
        }
        answer
    }

    /// One claim attempt: `state::claim-namespace`, and when it is not there,
    /// whether a `state` answers at all, and then the claim once more.
    async fn try_claim(&self) -> Access {
        let request = json!({ "functions_prefix": STATE_PREFIX, "scopes": [STATE_SCOPE] });
        let mut claimed = self.call(CLAIM_FN, request.clone()).await;
        if claimed.as_ref().is_err_and(absent) {
            // An older `state`, one still registering its functions, or none.
            let probe = json!({ "scope": STATE_SCOPE, "key": "probe" });
            if let Err(error) = self.call(PUBLIC_GET_FN, probe).await
                && !answered(&error)
            {
                self.unavailable(PUBLIC_GET_FN, &error);
                return Access::Unanswered;
            }
            // `state` registers the claim before `state::get`, so one that was
            // still starting has it by now: only an older one lacks it here.
            claimed = self.call(CLAIM_FN, request).await;
        }
        match claimed {
            Ok(_) => {
                self.reachable();
                self.set_claim(Claim::Claimed);
                self.said_not_kept.store(false, Ordering::Relaxed);
                tracing::info!(
                    scope = STATE_SCOPE,
                    "new-mail marks are kept in state, in this worker's private namespace"
                );
                Access::Kept
            }
            Err(error) if absent(&error) => {
                self.reachable();
                self.not_kept("state has no state::claim-namespace (0.21.5 and later have it)")
            }
            Err(error) if refused(&error) => {
                self.reachable();
                self.not_kept(&format!("state refused this worker's namespace: {error}"))
            }
            // No answer, or a failure that may pass (`CLAIM_PERSIST_ERROR`,
            // `CALLER_LOOKUP_ERROR`, `UNKNOWN_CALLER`, anything else): tried
            // again, as a call that got no answer is.
            Err(error) => {
                self.unavailable(CLAIM_FN, &error);
                Access::Unanswered
            }
        }
    }
}

/// `state` answered that the function is not there.
fn absent(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "function_not_found")
}

/// What `state::claim-namespace` answers for a claim that can never succeed
/// (`state/src/functions.rs`): a prefix that is not the caller's own worker
/// name or not a valid one, a scope it does not allow, or one another
/// namespace owns.
const REFUSALS: [&str; 5] = [
    "FORBIDDEN",
    "INVALID_PREFIX",
    "INVALID_SCOPE",
    "RESERVED_SCOPE",
    "SCOPE_CONFLICT",
];

/// `state` refused the claim for good. A refusal of `state`'s handler
/// reaches the caller as `invocation_failed` with the message
/// `handler error: <CODE>: …`; a refusal of the engine's own carries the
/// code itself.
fn refused(error: &Error) -> bool {
    let Error::Remote { code, message, .. } = error else {
        return false;
    };
    let names_a_refusal = |text: &str| {
        let text = text.strip_prefix("handler error: ").unwrap_or(text);
        let named = text.split(':').next().unwrap_or_default().trim();
        REFUSALS.contains(&named)
    };
    names_a_refusal(code.as_str()) || names_a_refusal(message.as_str())
}

/// `state` was there and answered, refusing: not a timeout, a lost
/// connection or a function that is not there.
fn answered(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. }
        if code != "function_not_found" && !code.to_ascii_lowercase().contains("timeout"))
}

/// Whether `state` saves are paused: within [`STATE_COOLDOWN`] of a slow
/// failure.
fn cooling_down(hung_at: Option<Instant>, now: Instant) -> bool {
    hung_at.is_some_and(|at| now.saturating_duration_since(at) < STATE_COOLDOWN)
}

#[async_trait]
impl MarkStore for StateMarks {
    async fn load(&self, place: &Place, uid_validity: u32) -> Stored {
        let key = place.state_key();
        let stored = match self.access(true).await {
            // Kept in memory only: what this process saved, else nothing.
            Access::NotKept => Stored::Nothing,
            Access::Unanswered => Stored::Unreadable,
            Access::Kept => {
                let request = json!({ "scope": STATE_SCOPE, "key": key });
                match self.call(GET_FN, request).await {
                    Ok(value) => {
                        self.reachable();
                        self.see(&key, value.clone());
                        read(place, value)
                    }
                    Err(error) => {
                        self.lost(&error);
                        self.unavailable(GET_FN, &error);
                        Stored::Unreadable
                    }
                }
            }
        };
        let stored = newest(stored, self.saved(&key), uid_validity);
        // What another process stored counts as saved here too: a listener
        // that starts below it (it read the folder first) does not move it
        // back.
        if let Stored::Mark(mark) = stored
            && mark.uid_validity == uid_validity
        {
            self.keep(&key, mark);
        }
        stored
    }

    async fn save(&self, place: &Place, mark: Mark) {
        let key = place.state_key();
        // Two listeners of one folder overlap while a reload replaces them:
        // the older one must not move the mark back, here or in `state`.
        if !self.keep(&key, mark) {
            return;
        }
        // Only saves pause: a listener starting up keeps asking for its mark,
        // so one slow call does not make it start over and overwrite it.
        if self.cooling_down() {
            tracing::debug!("state hung recently; save skipped");
            return;
        }
        if self.access(false).await != Access::Kept {
            return;
        }
        let value = json!(mark);
        for _ in 0..CAS_ATTEMPTS {
            let mut request = json!({ "scope": STATE_SCOPE, "key": key, "value": value });
            let expected = self.seen(&key);
            // A listener of this process may have written a higher mark since
            // `keep`: the compare would match it, and move the mark back.
            if let Ok(theirs) = serde_json::from_value::<Mark>(expected.clone())
                && behind(Some(theirs), mark)
            {
                self.keep(&key, theirs);
                return;
            }
            // Left out, it expects nothing stored.
            if !expected.is_null() {
                request["expected"] = expected;
            }
            let answer = match self.call(CAS_FN, request).await {
                Ok(answer) => answer,
                Err(error) => {
                    self.lost(&error);
                    self.unavailable(CAS_FN, &error);
                    return;
                }
            };
            self.reachable();
            if answer["swapped"] == Value::Bool(true) {
                self.see(&key, value);
                return;
            }
            let current = answer.get("current").cloned().unwrap_or(Value::Null);
            self.see(&key, current.clone());
            if current == value {
                return;
            }
            if let Ok(theirs) = serde_json::from_value::<Mark>(current)
                && behind(Some(theirs), mark)
            {
                // Another process got further: its mark stands, here too.
                self.keep(&key, theirs);
                return;
            }
        }
        tracing::debug!(
            account = %place.account,
            folder = %place.folder,
            "new-mail mark kept in memory: other writers kept changing it"
        );
    }

    async fn remember(&self, place: &Place, mark: Mark) {
        self.keep(&place.state_key(), mark);
    }
}

/// A stored value as a mark: anything else counts as nothing stored, and is
/// overwritten on the next save.
fn read(place: &Place, value: Value) -> Stored {
    if value.is_null() {
        return Stored::Nothing;
    }
    match serde_json::from_value(value) {
        Ok(mark) => Stored::Mark(mark),
        Err(e) => {
            tracing::warn!(
                account = %place.account,
                folder = %place.folder,
                error = %e,
                "stored new-mail mark is not a mark; ignoring it"
            );
            Stored::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALIDITY: u32 = 7;

    fn mark(uid: u32) -> Mark {
        Mark {
            uid_validity: VALIDITY,
            uid,
        }
    }

    fn inbox() -> Place {
        Place {
            account: "support".into(),
            host: "imap.example.com".into(),
            port: 993,
            login: "help".into(),
            folder: "INBOX".into(),
        }
    }

    fn not_found() -> Error {
        Error::Remote {
            code: "function_not_found".into(),
            message: "not found".into(),
            stacktrace: None,
        }
    }

    /// A failure of `state`'s handler as the caller receives it: the SDK
    /// sends `Error::Handler` as `invocation_failed` with its text.
    fn handler_error(text: &str) -> Error {
        Error::Remote {
            code: "invocation_failed".into(),
            message: format!("handler error: {text}"),
            stacktrace: None,
        }
    }

    /// `state`'s private namespace as `state/src/functions.rs` serves it,
    /// in this process: a claim, then `get` and `compare-and-set` on the
    /// claimed scope. While `hang` is set every call waits two seconds and
    /// times out. The claim fails with `claim_errors` in turn before it
    /// succeeds.
    #[derive(Default)]
    struct Bus {
        hang: AtomicBool,
        /// Whether the public `state::get` answers.
        public_get: AtomicBool,
        claim_errors: Mutex<Vec<Error>>,
        /// Whether the claim lets other tasks run before it answers.
        claim_yields: AtomicBool,
        calls: Mutex<Vec<String>>,
        values: Mutex<HashMap<String, Value>>,
    }

    impl Bus {
        fn calls(&self, function_id: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.iter().filter(|id| *id == function_id).count()
        }

        fn stored(&self) -> Option<Value> {
            self.values
                .lock()
                .unwrap()
                .get(&inbox().state_key())
                .cloned()
        }
    }

    #[async_trait]
    impl StateBus for Bus {
        async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
            self.calls.lock().unwrap().push(function_id.to_string());
            if self.hang.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_secs(2)).await;
                return Err(Error::Timeout);
            }
            if function_id == CLAIM_FN && self.claim_yields.load(Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
            let key = payload["key"].as_str().unwrap_or_default().to_string();
            let mut values = self.values.lock().unwrap();
            match function_id {
                CLAIM_FN => {
                    let mut errors = self.claim_errors.lock().unwrap();
                    if errors.is_empty() {
                        Ok(json!({ "claimed": true }))
                    } else {
                        Err(errors.remove(0))
                    }
                }
                PUBLIC_GET_FN if self.public_get.load(Ordering::SeqCst) => Ok(Value::Null),
                GET_FN => Ok(values.get(&key).cloned().unwrap_or(Value::Null)),
                CAS_FN => {
                    let current = values.get(&key).cloned().unwrap_or(Value::Null);
                    if payload.get("expected").cloned().unwrap_or(Value::Null) == current {
                        values.insert(key, payload["value"].clone());
                        Ok(json!({ "swapped": true, "durable": false }))
                    } else {
                        Ok(json!({ "swapped": false, "current": current, "durable": false }))
                    }
                }
                _ => Err(not_found()),
            }
        }
    }

    #[test]
    fn a_hung_state_pauses_calls_for_the_cooldown() {
        let at = Instant::now();
        assert!(!cooling_down(None, at));
        assert!(cooling_down(Some(at), at + Duration::from_secs(29)));
        assert!(!cooling_down(Some(at), at + STATE_COOLDOWN));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_failure_pauses_saves_but_not_loads_until_the_cooldown_ends() {
        let bus = Arc::new(Bus::default());
        let marks = StateMarks::on(bus.clone());
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Nothing);

        // `state` hangs: the save waits out its timeout.
        bus.hang.store(true, Ordering::SeqCst);
        marks.save(&inbox(), mark(42)).await;
        assert_eq!(bus.calls(CAS_FN), 1);
        bus.hang.store(false, Ordering::SeqCst);

        // `state` answers again, but saves stay paused for the cooldown.
        marks.save(&inbox(), mark(43)).await;
        assert_eq!(bus.calls(CAS_FN), 1, "the save is skipped");
        assert_eq!(bus.stored(), None);
        // Loads still go through, and the mark in memory covers for `state`.
        let gets = bus.calls(GET_FN);
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Mark(mark(43)));
        assert_eq!(bus.calls(GET_FN), gets + 1, "the load asked state");

        tokio::time::advance(Duration::from_secs(29)).await;
        marks.save(&inbox(), mark(44)).await;
        assert_eq!(bus.calls(CAS_FN), 1, "still within the cooldown");

        tokio::time::advance(Duration::from_secs(1)).await;
        marks.save(&inbox(), mark(45)).await;
        assert_eq!(bus.calls(CAS_FN), 2, "saves resume after the cooldown");
        assert_eq!(bus.stored(), Some(json!(mark(45))));
    }

    #[tokio::test(start_paused = true)]
    async fn without_state_marks_stay_in_memory_and_nothing_pauses() {
        let marks = StateMarks::on(Arc::new(Gone));
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Unreadable);
        marks.save(&inbox(), mark(42)).await;
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Mark(mark(42)));
        assert!(!marks.cooling_down(), "a quick failure pauses nothing");
    }

    #[tokio::test]
    async fn a_lost_compare_keeps_the_higher_mark() {
        let bus = Arc::new(Bus::default());
        let marks = StateMarks::on(bus.clone());
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Nothing);
        marks.save(&inbox(), mark(42)).await;
        // Another process got further meanwhile.
        bus.values
            .lock()
            .unwrap()
            .insert(inbox().state_key(), json!(mark(45)));
        marks.save(&inbox(), mark(43)).await;
        assert_eq!(
            bus.stored(),
            Some(json!(mark(45))),
            "state does not move back"
        );
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Mark(mark(45)));
        // A lower one written elsewhere is replaced by the next save.
        bus.values
            .lock()
            .unwrap()
            .insert(inbox().state_key(), json!(mark(40)));
        marks.save(&inbox(), mark(46)).await;
        assert_eq!(bus.stored(), Some(json!(mark(46))));
    }

    #[tokio::test]
    async fn a_save_overtaken_by_a_higher_one_does_not_move_the_mark_back() {
        let bus = Arc::new(Bus::default());
        bus.claim_yields.store(true, Ordering::SeqCst);
        let marks = StateMarks::on(bus.clone());
        let inbox = inbox();
        // Two listeners of one folder. The second is kept in memory with 42
        // and waits for the first one's claim; until it goes on, the first
        // has saved 43.
        futures_util::future::join(
            async {
                marks.save(&inbox, mark(41)).await;
                marks.save(&inbox, mark(43)).await;
            },
            marks.save(&inbox, mark(42)),
        )
        .await;
        assert_eq!(bus.calls(CLAIM_FN), 1, "the second waited for it");
        assert_eq!(bus.stored(), Some(json!(mark(43))));
        assert_eq!(marks.load(&inbox, VALIDITY).await, Stored::Mark(mark(43)));
    }

    #[tokio::test]
    async fn a_renumbered_folder_resumes_from_the_mark_another_process_stored() {
        let bus = Arc::new(Bus::default());
        let marks = StateMarks::on(bus.clone());
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Nothing);
        marks.save(&inbox(), mark(40)).await;
        // The folder is renumbered, and another process gets to 51 first.
        let renumbered = |uid| Mark {
            uid_validity: VALIDITY + 1,
            uid,
        };
        bus.values
            .lock()
            .unwrap()
            .insert(inbox().state_key(), json!(renumbered(51)));
        assert_eq!(
            marks.load(&inbox(), VALIDITY + 1).await,
            Stored::Mark(renumbered(51)),
            "not the mark in memory, which means nothing now"
        );
        marks.save(&inbox(), renumbered(50)).await;
        assert_eq!(bus.stored(), Some(json!(renumbered(51))), "not moved back");
    }

    #[tokio::test]
    async fn a_mark_read_from_state_is_not_moved_back() {
        // Another process stored 45 after this listener read the folder,
        // which then ended at 42: it announces 43 and 44 itself.
        let bus = Arc::new(Bus::default());
        bus.values
            .lock()
            .unwrap()
            .insert(inbox().state_key(), json!(mark(45)));
        let marks = StateMarks::on(bus.clone());
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Mark(mark(45)));
        for uid in [43, 44] {
            marks.save(&inbox(), mark(uid)).await;
            assert_eq!(bus.stored(), Some(json!(mark(45))), "{uid} is behind it");
        }
        marks.save(&inbox(), mark(46)).await;
        assert_eq!(bus.stored(), Some(json!(mark(46))));
    }

    fn folders() -> Vec<Place> {
        ["INBOX", "Archive", "Sent", "Drafts"]
            .into_iter()
            .map(|folder| Place {
                folder: folder.into(),
                ..inbox()
            })
            .collect()
    }

    /// Loads every folder at once, as listeners starting together do: what
    /// each load answered, and how long it took.
    async fn load_all(marks: &StateMarks, folders: &[Place]) -> Vec<(Stored, Duration)> {
        let started = Instant::now();
        futures_util::future::join_all(folders.iter().map(|place| async move {
            let stored = marks.load(place, VALIDITY).await;
            (stored, started.elapsed())
        }))
        .await
    }

    #[tokio::test(start_paused = true)]
    async fn listeners_starting_together_share_one_claim_call_per_attempt() {
        let bus = Arc::new(Bus::default());
        let marks = StateMarks::on(bus.clone());
        let folders = folders();

        // `state` hangs: every load waits for the one claim call in flight.
        bus.hang.store(true, Ordering::SeqCst);
        let first = load_all(&marks, &folders).await;
        assert_eq!(bus.calls(CLAIM_FN), 1, "one claim call for every folder");
        for (stored, took) in &first {
            assert_eq!(*stored, Stored::Unreadable);
            assert!(
                *took < Duration::from_secs(3),
                "one call timeout, not one per folder: {took:?}"
            );
        }

        // The attempt got no answer: the next loads try again, once for all.
        let second = load_all(&marks, &folders).await;
        assert_eq!(bus.calls(CLAIM_FN), 2);
        assert!(
            second
                .iter()
                .all(|(stored, _)| *stored == Stored::Unreadable)
        );

        // `state` answers: one claim, then each folder's own read.
        bus.hang.store(false, Ordering::SeqCst);
        let third = load_all(&marks, &folders).await;
        assert_eq!(bus.calls(CLAIM_FN), 3);
        assert_eq!(bus.calls(GET_FN), folders.len());
        assert!(third.iter().all(|(stored, _)| *stored == Stored::Nothing));
    }

    #[test]
    fn only_a_claim_that_can_never_succeed_is_refused() {
        for code in REFUSALS {
            assert!(refused(&handler_error(&format!("{code}: no"))), "{code}");
        }
        let from_the_engine = Error::Remote {
            code: "FORBIDDEN".into(),
            message: "not allowed".into(),
            stacktrace: None,
        };
        assert!(refused(&from_the_engine));
        for for_now in [
            "CLAIM_PERSIST_ERROR: the claim could not be written",
            "CALLER_LOOKUP_ERROR: remote error (FORBIDDEN): not allowed",
            "UNKNOWN_CALLER: worker id `w-1` is not registered",
        ] {
            assert!(!refused(&handler_error(for_now)), "{for_now}");
        }
        assert!(!refused(&Error::Timeout));
        assert!(!refused(&not_found()));
    }

    #[tokio::test]
    async fn a_state_that_refuses_the_claim_keeps_the_marks_in_memory() {
        let bus = Arc::new(Bus::default());
        let conflict = "SCOPE_CONFLICT: scope `email_new_mail_marks` is owned by `other`";
        *bus.claim_errors.lock().unwrap() = vec![handler_error(conflict), handler_error(conflict)];
        let marks = StateMarks::on(bus.clone());
        assert_eq!(
            marks.load(&inbox(), VALIDITY).await,
            Stored::Nothing,
            "refused for good: nothing to resume from, not unreadable"
        );
        marks.save(&inbox(), mark(42)).await;
        assert_eq!(bus.calls(CLAIM_FN), 1, "a save does not claim again");
        assert_eq!(bus.calls(CAS_FN), 0, "nothing written");
        assert_eq!(
            marks.load(&inbox(), VALIDITY).await,
            Stored::Mark(mark(42)),
            "kept in memory"
        );
        assert_eq!(bus.calls(CLAIM_FN), 2, "a listener's start tries again");
        assert_eq!(bus.calls(GET_FN), 0);
        assert_eq!(bus.stored(), None);
    }

    #[tokio::test]
    async fn a_claim_that_fails_for_now_is_tried_again() {
        let bus = Arc::new(Bus::default());
        *bus.claim_errors.lock().unwrap() = vec![handler_error(
            "CLAIM_PERSIST_ERROR: the claim could not be written",
        )];
        let marks = StateMarks::on(bus.clone());
        assert_eq!(
            marks.load(&inbox(), VALIDITY).await,
            Stored::Unreadable,
            "as a call that got no answer"
        );
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Nothing);
        assert_eq!(bus.calls(CLAIM_FN), 2);
        marks.save(&inbox(), mark(42)).await;
        assert_eq!(bus.stored(), Some(json!(mark(42))), "kept in state");
    }

    #[tokio::test]
    async fn a_state_still_registering_its_functions_is_not_taken_for_an_old_one() {
        // The claim is not there yet, and `state::get` is by the time it is
        // asked.
        let bus = Arc::new(Bus::default());
        bus.public_get.store(true, Ordering::SeqCst);
        *bus.claim_errors.lock().unwrap() = vec![not_found()];
        let marks = StateMarks::on(bus.clone());
        bus.values
            .lock()
            .unwrap()
            .insert(inbox().state_key(), json!(mark(42)));
        assert_eq!(
            marks.load(&inbox(), VALIDITY).await,
            Stored::Mark(mark(42)),
            "the stored mark is read"
        );
        assert_eq!(bus.calls(CLAIM_FN), 2);
        marks.save(&inbox(), mark(43)).await;
        assert_eq!(bus.stored(), Some(json!(mark(43))), "kept in state");
    }

    #[tokio::test]
    async fn a_state_without_the_claim_keeps_the_marks_in_memory() {
        let bus = Arc::new(Bus::default());
        bus.public_get.store(true, Ordering::SeqCst);
        *bus.claim_errors.lock().unwrap() = vec![not_found(), not_found()];
        let marks = StateMarks::on(bus.clone());
        assert_eq!(marks.load(&inbox(), VALIDITY).await, Stored::Nothing);
        marks.save(&inbox(), mark(42)).await;
        assert_eq!(bus.calls(CLAIM_FN), 2, "a save does not claim again");
        assert_eq!(bus.stored(), None);
    }

    /// No `state` at all: every function is not found.
    struct Gone;

    #[async_trait]
    impl StateBus for Gone {
        async fn ask(&self, _function_id: &str, _payload: Value) -> Result<Value, Error> {
            Err(not_found())
        }
    }
}
