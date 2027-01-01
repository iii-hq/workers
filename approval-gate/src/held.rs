//! What the gate knows of each call it holds, kept in its own memory: the
//! call's arguments as it intercepted them, their digest, the excerpt a person
//! reads, and which worker put the call in the inbox. The pending record in
//! the state worker carries the excerpt too, but anything that can call
//! `state::set` can rewrite that record; this copy is the gate's own. The digest and the whole arguments
//! are never stored or sent anywhere else: a digest of short arguments (a
//! PIN) can be guessed from it.
//!
//! A receipt is issued only from this copy, and only while the stored record
//! still agrees with it ([`HeldCalls::agrees`]): a record of another hold, turn,
//! function or namespace issues none, and a released call whose arguments
//! differ from the copy's finds no receipt for them. The inbox
//! (`approval::list-pending`, `approval::get-pending`) shows the excerpt,
//! `arguments_complete` and `held_by` from this copy and says whether it did
//! (`held_by_gate`). A gate that restarted has no copy: such a call can be
//! denied, or released without a receipt, never released with one.
//!
//! The copies are bounded: one older than [`HELD_MAX_AGE_MS`] is dropped,
//! and past [`HELD_LIMIT`] copies the oldest goes. A call whose copy was
//! dropped is like one held before a restart.
//!
//! Only the first inbox record under a session and call id gets a copy: a
//! receipt belongs to that one hold.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;

use crate::types::{PendingApprovalRecord, PendingKind, now_ms};

/// The worker whose holds get a copy: the harness, whose pre-call hook
/// delivers `approval::gate`. A hold any other caller makes gets none.
pub const HOLDER: &str = "harness";

/// How many held calls the gate keeps a copy of at most.
pub const HELD_LIMIT: usize = 10_000;

/// How many used pairs of session and call id the gate remembers.
pub const SPENT_LIMIT: usize = 100_000;

/// How long the gate keeps a copy: a day after the call was held.
pub const HELD_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000;

/// The gate's own copy of one held call.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub turn_id: String,
    pub function_id: String,
    pub namespace: Option<String>,
    pub implicit_namespace: Option<String>,
    /// The arguments as the gate intercepted them, whole.
    pub arguments: Value,
    /// [`crate::receipts::arguments_digest`] of `arguments`.
    pub arguments_digest: String,
    pub arguments_excerpt: Value,
    pub arguments_complete: Option<bool>,
    pub held_by: Option<String>,
    pub pending_at: i64,
}

impl Held {
    /// The copy of a `function` record the gate is about to write for a call
    /// with these `arguments`.
    pub fn of(record: &PendingApprovalRecord, arguments: &Value) -> Option<Self> {
        if record.kind != PendingKind::Function {
            return None;
        }
        Some(Self {
            turn_id: record.turn_id.clone(),
            function_id: record.function_id.clone(),
            namespace: record.namespace.clone(),
            implicit_namespace: record.implicit_namespace.clone(),
            arguments: arguments.clone(),
            arguments_digest: crate::receipts::arguments_digest(arguments),
            arguments_excerpt: record.arguments_excerpt.clone(),
            arguments_complete: record.arguments_complete,
            held_by: record.held_by.clone(),
            pending_at: record.pending_at,
        })
    }
}

/// The held calls, keyed `<session_id>/<function_call_id>`, shared by every
/// handler of this worker.
#[derive(Debug, Clone, Default)]
pub struct HeldCalls(Arc<Mutex<Inner>>);

#[derive(Debug, Default)]
struct Inner {
    copies: HashMap<String, Held>,
    spent: Spent,
}

impl Inner {
    /// Drop the copies `predicate` selects; their ids get no other. Returns
    /// how many.
    fn drop_where(&mut self, predicate: impl Fn(&str, &Held) -> bool) -> usize {
        let before = self.copies.len();
        let spent = &mut self.spent;
        self.copies.retain(|key, copy| {
            let drop = predicate(key, copy);
            if drop {
                spent.add(key.clone());
            }
            !drop
        });
        before - self.copies.len()
    }
}

/// The ids that get no copy any more, the oldest first.
#[derive(Debug, Default)]
struct Spent {
    ids: HashSet<String>,
    order: VecDeque<String>,
}

impl Spent {
    fn add(&mut self, key: String) {
        if !self.ids.insert(key.clone()) {
            return;
        }
        self.order.push_back(key);
        if self.order.len() > SPENT_LIMIT
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
    }
}

fn key(session_id: &str, function_call_id: &str) -> String {
    format!("{session_id}/{function_call_id}")
}

impl HeldCalls {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves only maps of copies: go on.
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keep the copy of the `function` record the gate is about to write for a
    /// call with these `arguments`, unless these ids were used before: a copy
    /// still there, of an earlier hold whose record is gone or of another
    /// delivery running now, goes too. Drops copies past their age and, past
    /// the limit, the oldest.
    pub fn keep(&self, record: &PendingApprovalRecord, arguments: &Value) {
        let Some(held) = Held::of(record, arguments) else {
            return;
        };
        let key = key(&record.session_id, &record.function_call_id);
        let now = now_ms();
        let mut inner = self.lock();
        inner.drop_where(|k, copy| {
            k == key || now.saturating_sub(copy.pending_at) >= HELD_MAX_AGE_MS
        });
        if inner.spent.ids.contains(&key) {
            return;
        }
        while inner.copies.len() >= HELD_LIMIT {
            let Some(oldest) = inner
                .copies
                .iter()
                .min_by_key(|(_, copy)| copy.pending_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            inner.copies.remove(&oldest);
            inner.spent.add(oldest);
        }
        inner.copies.insert(key, held);
    }

    /// The copy, unless it is past its age.
    pub fn get(&self, session_id: &str, function_call_id: &str) -> Option<Held> {
        let now = now_ms();
        self.lock()
            .copies
            .get(&key(session_id, function_call_id))
            .filter(|copy| now.saturating_sub(copy.pending_at) < HELD_MAX_AGE_MS)
            .cloned()
    }

    /// The copy, when `record` (read from the state worker) still agrees with
    /// it: the same hold, turn, function and namespace.
    pub fn agrees(&self, record: &PendingApprovalRecord) -> Option<Held> {
        let held = self.get(&record.session_id, &record.function_call_id)?;
        (record.kind == PendingKind::Function
            && held.pending_at == record.pending_at
            && held.turn_id == record.turn_id
            && held.function_id == record.function_id
            && held.namespace == record.namespace
            && held.implicit_namespace == record.implicit_namespace)
            .then_some(held)
    }

    /// Drop the copy, if there is one. These ids get no other.
    pub fn forget(&self, session_id: &str, function_call_id: &str) {
        let key = key(session_id, function_call_id);
        let mut inner = self.lock();
        inner.copies.remove(&key);
        inner.spent.add(key);
    }

    /// Forget every copy that `predicate` selects, given the copy's session.
    /// Returns how many.
    pub fn purge(&self, predicate: impl Fn(&str, &Held) -> bool) -> usize {
        self.lock().drop_where(|key, copy| {
            let session = key.split('/').next().unwrap_or_default();
            predicate(session, copy)
        })
    }

    /// `record` as the inbox shows it. For a `function` record the gate
    /// still holds (and that agrees with its copy): the excerpt,
    /// `arguments_complete` and `held_by` from the copy, `held_by_gate: true`
    /// and, when `whole`, the arguments whole with credential values hidden.
    /// For any other `function` record, `held_by_gate: false` and no
    /// arguments. A stored `held_by_gate` or `arguments` is never read.
    ///
    /// Ids once shown with anything but their copy get no receipt: the copy
    /// goes.
    pub fn shown(&self, mut record: PendingApprovalRecord, whole: bool) -> PendingApprovalRecord {
        if record.kind != PendingKind::Function {
            self.forget(&record.session_id, &record.function_call_id);
            return record;
        }
        match self.agrees(&record) {
            Some(held) => {
                record.arguments_excerpt = held.arguments_excerpt;
                record.arguments_complete = held.arguments_complete;
                record.held_by = held.held_by;
                record.held_by_gate = Some(true);
                record.arguments = whole.then(|| crate::redact::redact_secrets(&held.arguments));
            }
            None => {
                self.forget(&record.session_id, &record.function_call_id);
                record.held_by_gate = Some(false);
                record.arguments = None;
            }
        }
        record
    }

    pub fn len(&self) -> usize {
        self.lock().copies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn record(call: &str, pending_at: i64) -> PendingApprovalRecord {
        serde_json::from_value(json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "function_call_id": call,
            "function_id": "mail::send",
            "kind": "function",
            "pending_at": pending_at,
        }))
        .unwrap()
    }

    #[test]
    fn a_copy_past_its_age_is_dropped_when_another_is_kept() {
        let held = HeldCalls::default();
        let now = now_ms();
        held.keep(&record("old", now - HELD_MAX_AGE_MS - 1), &json!({}));
        held.keep(&record("new", now), &json!({}));
        assert!(held.get("s_1", "old").is_none());
        assert!(held.get("s_1", "new").is_some());
    }

    /// A receipt needs a stored record that still names the held call.
    #[test]
    fn a_record_agrees_only_with_the_same_call() {
        let held = HeldCalls::default();
        let kept = record("c_1", now_ms());
        held.keep(&kept, &json!({}));
        assert!(held.agrees(&kept).is_some());
        let changed: [fn(&mut PendingApprovalRecord); 7] = [
            |r| r.pending_at += 1,
            |r| r.function_call_id = "c_2".into(),
            |r| r.turn_id = "t_2".into(),
            |r| r.function_id = "notes::add".into(),
            |r| r.namespace = Some("laptop".into()),
            |r| r.implicit_namespace = Some("laptop".into()),
            |r| r.kind = PendingKind::FilesystemAccess,
        ];
        for (n, change) in changed.into_iter().enumerate() {
            let mut other = kept.clone();
            change(&mut other);
            assert!(held.agrees(&other).is_none(), "change {n}");
        }
    }

    /// However the first copy went, or if it is still there: a second hold
    /// under the same ids gets none.
    #[test]
    fn the_same_ids_get_a_copy_once() {
        let now = now_ms();
        let gone: [fn(&HeldCalls); 3] = [
            |_| {},
            |held| held.forget("s_1", "c_1"),
            |held| assert_eq!(held.purge(|session, _| session == "s_1"), 1),
        ];
        for (n, gone) in gone.into_iter().enumerate() {
            let held = HeldCalls::default();
            held.keep(&record("c_1", now), &json!({ "to": "a" }));
            gone(&held);
            let second = record("c_1", now + 1);
            for _ in 0..2 {
                held.keep(&second, &json!({ "to": "b" }));
                assert!(held.get("s_1", "c_1").is_none(), "case {n}");
                assert!(held.agrees(&second).is_none(), "case {n}");
            }
            held.keep(&record("c_2", now), &json!({}));
            assert!(held.get("s_1", "c_2").is_some(), "case {n}");
            // Ids used without a copy get none later either.
            held.forget("s_1", "c_3");
            held.keep(&record("c_3", now), &json!({}));
            assert!(held.get("s_1", "c_3").is_none(), "case {n}");
        }
    }

    /// What a person was shown is what a receipt covers: once the inbox showed
    /// another record under these ids, the held call itself gets none.
    #[test]
    fn ids_shown_with_another_record_get_no_receipt() {
        let kept = record("c_1", now_ms());
        let changed: [fn(&mut PendingApprovalRecord); 2] = [
            |r| r.function_id = "notes::add".into(),
            |r| r.kind = PendingKind::FilesystemAccess,
        ];
        for (n, change) in changed.into_iter().enumerate() {
            let held = HeldCalls::default();
            held.keep(&kept, &json!({}));
            assert_eq!(held.shown(kept.clone(), false).held_by_gate, Some(true));
            assert!(held.agrees(&kept).is_some(), "case {n}");
            let mut other = kept.clone();
            change(&mut other);
            held.shown(other, false);
            assert!(held.agrees(&kept).is_none(), "case {n}");
            held.keep(&kept, &json!({}));
            assert!(held.agrees(&kept).is_none(), "case {n}");
        }
    }

    #[test]
    fn past_the_limit_the_oldest_copy_goes() {
        let held = HeldCalls::default();
        let now = now_ms();
        let limit = i64::try_from(HELD_LIMIT).unwrap();
        for n in 0..limit {
            // Each held a millisecond after the one before, all within age.
            held.keep(&record(&format!("c_{n}"), now - limit + n), &json!({}));
        }
        assert_eq!(held.len(), HELD_LIMIT);
        held.keep(&record("c_new", now), &json!({}));
        assert_eq!(held.len(), HELD_LIMIT);
        assert!(held.get("s_1", "c_new").is_some());
        // The oldest copy is the one that went.
        assert!(held.get("s_1", "c_0").is_none());
        held.keep(&record("c_0", now), &json!({}));
        assert!(held.get("s_1", "c_0").is_none());
    }

    #[test]
    fn the_inbox_shows_the_whole_arguments_only_from_the_copy_and_only_when_asked() {
        let held = HeldCalls::default();
        let mut stored = record("c_1", now_ms());
        stored.held_by = Some("harness".into());
        let arguments = json!({ "to": "a", "body": "x".repeat(300), "api_key": "sk_live_marker" });
        held.keep(&stored, &arguments);

        let mut forged = stored.clone();
        forged.held_by = Some("someone-else".into());
        let shown = held.shown(forged.clone(), false);
        assert_eq!(shown.held_by.as_deref(), Some("harness"));
        assert!(shown.arguments.is_none());

        let whole = held.shown(forged, true).arguments.unwrap();
        assert_eq!(whole["body"], json!("x".repeat(300)));
        assert_eq!(whole["api_key"], json!("<redacted>"));

        let mut other = stored;
        other.function_call_id = "c_2".into();
        let unheld = held.shown(other, true);
        assert_eq!(unheld.held_by_gate, Some(false));
        assert!(unheld.arguments.is_none());
    }
}
