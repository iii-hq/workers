//! Approval receipts: evidence that a connection the configuration's
//! `deciders` name allowed exactly one call. A connection chooses its own
//! name, so a receipt is no proof that a person did.
//!
//! `approval::resolve` issues one when a held `function` call is allowed
//! (and the floor does not refuse it), just before it asks the harness to
//! release the call, and withdraws it once the harness answers: the released
//! function runs during that harness call. The function, if it wants to know
//! that exactly these arguments were allowed, calls
//! `approval::receipt::consume`, which takes the receipt away; a second consume
//! finds nothing. Grants, mode `full`, `allow` rules, a policy `allow` and
//! `approval::let-through` issue none.
//!
//! Receipts live in this worker's memory ([`ReceiptStore`]), never in the
//! state worker: a receipt lives for one harness call inside one `resolve`,
//! and a state scope is writable by anything that can call `state::set`, so a
//! receipt there could be forged. A gate that stops loses its receipts, which
//! refuses the calls in flight, never lets one through.
//!
//! Key: `<session_id>/<function_id>/<arguments_digest>`. `session_id` holds no
//! `/` (`types::validate_id`) and the digest is `sha256:<hex>`, so a key reads
//! one way only.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::types::PendingApprovalRecord;

/// The largest integer every JSON reader holds exactly (2^53).
const EXACT_INTEGER_LIMIT: f64 = 9_007_199_254_740_992.0;

/// One receipt.
#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    pub function_call_id: String,
    /// When the person allowed the call, ms epoch.
    pub decided_at: i64,
    /// The caller that recorded the allow (`caller.worker_name`).
    pub decided_by: String,
    /// Whether an entry of `deciders` other than `*` names that caller. A
    /// receipt without it proves nothing and is never taken.
    pub decider_named: bool,
    /// The namespace the call was held in; absent from an older harness.
    pub namespace: Option<String>,
    /// Where a call without a namespace runs, as the held call said.
    pub implicit_namespace: Option<String>,
    pub session_id: String,
    pub turn_id: String,
    pub function_id: String,
    pub arguments_digest: String,
}

impl Receipt {
    pub fn key(&self) -> String {
        receipt_key(&self.session_id, &self.function_id, &self.arguments_digest)
    }

    /// Whether `asked` names the namespace this receipt's call ran in. An
    /// absent namespace on either side means the implicit one; a receipt from
    /// a harness that named neither matches only a consume that names none.
    fn covers_namespace(&self, asked: Option<&str>) -> bool {
        let in_implicit = self.namespace.is_none() || self.namespace == self.implicit_namespace;
        match asked {
            None => in_implicit,
            Some(ns) => match self.namespace.as_deref() {
                Some(held) => held == ns,
                None => self.implicit_namespace.as_deref() == Some(ns),
            },
        }
    }
}

pub fn receipt_key(session_id: &str, function_id: &str, digest: &str) -> String {
    format!("{session_id}/{function_id}/{digest}")
}

/// The key the engine adds to every object payload it delivers to a
/// function. The gate sees a call's arguments before delivery and the
/// function after, so the digest leaves it out on both sides.
pub const ENGINE_CALLER_KEY: &str = "_caller_worker_id";

/// `sha256:<hex>` of [`canonical_json`] of `arguments`, without a top-level
/// [`ENGINE_CALLER_KEY`].
pub fn arguments_digest(arguments: &Value) -> String {
    let stripped;
    let arguments = match arguments {
        Value::Object(map) if map.contains_key(ENGINE_CALLER_KEY) => {
            let mut map = map.clone();
            map.remove(ENGINE_CALLER_KEY);
            stripped = Value::Object(map);
            &stripped
        }
        other => other,
    };
    let hash = Sha256::digest(canonical_json(arguments).as_bytes());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// The canonical form the digest is taken of: object keys sorted (by their
/// UTF-8 bytes), no whitespace, an integral number within ±2^53 written as an
/// integer (`1.0` as `1`, `-0.0` as `0`), every other number, string and
/// literal as `serde_json` writes it.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.as_bytes().cmp(b.as_bytes()));
            out.push('{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                write_canonical(item, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Number(n) => out.push_str(&canonical_number(n)),
        other => out.push_str(&other.to_string()),
    }
}

fn canonical_number(n: &serde_json::Number) -> String {
    if n.is_i64() || n.is_u64() {
        return n.to_string();
    }
    match n.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() <= EXACT_INTEGER_LIMIT => {
            // Exact: an integral f64 within 2^53 converts without loss, and
            // `-0.0` becomes `0`.
            format!("{}", f as i64)
        }
        _ => n.to_string(),
    }
}

/// The receipt an allow of `record` writes, from the gate's own copy
/// of the call (`held`, which the caller has checked `record` agrees with).
pub fn for_allow(
    record: &PendingApprovalRecord,
    held: &crate::held::Held,
    decided_at: i64,
    decided_by: String,
    decider_named: bool,
) -> Receipt {
    Receipt {
        function_call_id: record.function_call_id.clone(),
        decided_at,
        decided_by,
        decider_named,
        namespace: held.namespace.clone(),
        implicit_namespace: held.implicit_namespace.clone(),
        session_id: record.session_id.clone(),
        turn_id: held.turn_id.clone(),
        function_id: held.function_id.clone(),
        arguments_digest: held.arguments_digest.clone(),
    }
}

/// The receipts in flight, shared by every handler of this worker, and the
/// ones taken while their release still runs.
#[derive(Clone, Default)]
pub struct ReceiptStore(Arc<Mutex<Inner>>);

#[derive(Default)]
struct Inner {
    held: HashMap<String, Vec<Receipt>>,
    taken: HashMap<String, Vec<Receipt>>,
}

/// What a consume found.
#[derive(Debug, Clone, PartialEq)]
pub enum Consumed {
    /// The receipt for exactly this call, now taken.
    Taken(Box<Receipt>),
    /// The receipt for these arguments, in this namespace, was taken by an
    /// earlier consume while its release still runs. Once the release ends
    /// the same consume finds `NoAllow`.
    Used,
    /// No receipt for these arguments, but one for this function in this
    /// session with other arguments.
    OtherArguments,
    /// This call was allowed, by a caller only `*` in `deciders` admits.
    DeciderNotNamed,
    /// No receipt for this function in this session.
    NoAllow,
}

impl Consumed {
    pub fn is_taken(&self) -> bool {
        matches!(self, Self::Taken(_))
    }

    /// The receipt, when one was taken.
    #[cfg(test)]
    fn taken(self) -> Option<Receipt> {
        match self {
            Self::Taken(receipt) => Some(*receipt),
            _ => None,
        }
    }
}

impl ReceiptStore {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves only maps of receipts: go on.
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Hold `receipt` until the returned guard is dropped.
    pub fn issue(&self, receipt: Receipt) -> Issued {
        self.lock()
            .held
            .entry(receipt.key())
            .or_default()
            .push(receipt.clone());
        Issued {
            store: self.clone(),
            receipt,
        }
    }

    /// Take a receipt for this exact call, once. The oldest receipt for
    /// these arguments, in this namespace, is taken, so each allow answers
    /// one consume; otherwise what was found instead. One whose decider no
    /// entry names stays where it is.
    pub fn consume(
        &self,
        session_id: &str,
        function_id: &str,
        arguments: &Value,
        namespace: Option<&str>,
    ) -> Consumed {
        let key = receipt_key(session_id, function_id, &arguments_digest(arguments));
        let mut inner = self.lock();
        if let Some(held) = inner.held.get_mut(&key)
            && let Some(at) = held
                .iter()
                .position(|r| r.decider_named && r.covers_namespace(namespace))
        {
            let taken = held.remove(at);
            if held.is_empty() {
                inner.held.remove(&key);
            }
            inner.taken.entry(key).or_default().push(taken.clone());
            return Consumed::Taken(Box::new(taken));
        }
        if inner
            .taken
            .get(&key)
            .is_some_and(|taken| taken.iter().any(|r| r.covers_namespace(namespace)))
        {
            return Consumed::Used;
        }
        // Receipts for these arguments are left: one here whose decider no
        // entry names, or ones in another namespace, which cover no call here.
        if let Some(held) = inner.held.get(&key) {
            return if held.iter().any(|r| r.covers_namespace(namespace)) {
                Consumed::DeciderNotNamed
            } else {
                Consumed::NoAllow
            };
        }
        let prefix = receipt_key(session_id, function_id, "");
        if inner.held.keys().any(|held| held.starts_with(&prefix)) {
            Consumed::OtherArguments
        } else {
            Consumed::NoAllow
        }
    }

    /// Remove every receipt `predicate` selects. Returns how many.
    pub fn purge(&self, predicate: impl Fn(&Receipt) -> bool) -> usize {
        let mut inner = self.lock();
        let mut purged = 0;
        inner.held.retain(|_, held| {
            let before = held.len();
            held.retain(|r| !predicate(r));
            purged += before - held.len();
            !held.is_empty()
        });
        purged
    }

    /// How many receipts are in flight.
    pub fn len(&self) -> usize {
        self.lock().held.values().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A receipt in flight. Dropping it withdraws the receipt if nobody took it,
/// so a release that ends any way (an answer, an error, the handler dropped)
/// leaves nothing behind; other allows' receipts under the same key stay.
pub struct Issued {
    store: ReceiptStore,
    receipt: Receipt,
}

impl Drop for Issued {
    fn drop(&mut self) {
        let mut inner = self.store.lock();
        let key = self.receipt.key();
        let untaken = inner.held.get_mut(&key).and_then(|held| {
            held.iter()
                .position(|r| r == &self.receipt)
                .map(|at| held.remove(at))
        });
        if inner.held.get(&key).is_some_and(Vec::is_empty) {
            inner.held.remove(&key);
        }
        // Taken during the release: the mark that says so ends with it.
        if untaken.is_none()
            && let Some(taken) = inner.taken.get_mut(&key)
        {
            if let Some(at) = taken.iter().position(|r| r == &self.receipt) {
                taken.remove(at);
            }
            if taken.is_empty() {
                inner.taken.remove(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn integral_floats_and_key_order_do_not_change_the_digest() {
        let a = json!({"b": 1, "a": [1.0, 2]});
        let b = json!({"a": [1, 2], "b": 1.0});
        assert_eq!(canonical_json(&a), r#"{"a":[1,2],"b":1}"#);
        assert_eq!(arguments_digest(&a), arguments_digest(&b));
    }

    #[test]
    fn the_digest_is_sha256_of_the_canonical_form() {
        // sha256 of `{}`.
        assert_eq!(
            arguments_digest(&json!({})),
            "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a"
        );
    }

    #[test]
    fn nested_objects_are_sorted_and_whitespace_is_dropped() {
        let v: Value =
            serde_json::from_str(r#"{ "z": { "y": true, "x": null }, "a": "s p\"ace" }"#).unwrap();
        assert_eq!(
            canonical_json(&v),
            r#"{"a":"s p\"ace","z":{"x":null,"y":true}}"#
        );
    }

    #[test]
    fn numbers_keep_their_value() {
        assert_eq!(canonical_json(&json!(-0.0)), "0");
        assert_eq!(canonical_json(&json!(-3.0)), "-3");
        assert_eq!(canonical_json(&json!(1.5)), "1.5");
        assert_eq!(
            canonical_json(&json!(9_007_199_254_740_992.0)),
            "9007199254740992"
        );
        // Past 2^53 a float stays as serde_json writes it.
        assert_eq!(canonical_json(&json!(1e300)), json!(1e300).to_string());
        assert_eq!(canonical_json(&json!(u64::MAX)), u64::MAX.to_string());
        assert_eq!(canonical_json(&json!(i64::MIN)), i64::MIN.to_string());
    }

    #[test]
    fn one_changed_value_changes_the_digest() {
        assert_ne!(
            arguments_digest(&json!({"to": "a", "amount": 10})),
            arguments_digest(&json!({"to": "a", "amount": 11}))
        );
        assert_ne!(
            arguments_digest(&json!({"to": "a"})),
            arguments_digest(&json!({"to": "a", "cc": null}))
        );
    }

    /// The function receives the engine's caller key on top of the arguments
    /// the gate held; only that top-level key is left out.
    #[test]
    fn the_engine_caller_key_is_left_out_at_the_top_only() {
        let held = json!({"to": "a", "amount": 10});
        let delivered = json!({"to": "a", "amount": 10, "_caller_worker_id": "w"});
        assert_eq!(arguments_digest(&held), arguments_digest(&delivered));
        assert_ne!(
            arguments_digest(&json!({"x": {"_caller_worker_id": "w"}})),
            arguments_digest(&json!({"x": {}}))
        );
    }

    #[test]
    fn keys_sort_by_bytes() {
        assert_eq!(
            canonical_json(&json!({"b": 1, "B": 2, "é": 3, "a": 4})),
            r#"{"B":2,"a":4,"b":1,"é":3}"#
        );
    }

    fn receipt(namespace: Option<&str>, implicit: Option<&str>) -> Receipt {
        Receipt {
            function_call_id: "c_1".into(),
            decided_at: 1,
            decided_by: "iii-cli:call".into(),
            decider_named: true,
            namespace: namespace.map(str::to_string),
            implicit_namespace: implicit.map(str::to_string),
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            function_id: "pay::send".into(),
            arguments_digest: arguments_digest(&json!({})),
        }
    }

    #[test]
    fn a_receipt_covers_only_the_namespace_its_call_ran_in() {
        let own = receipt(Some("default"), Some("default"));
        assert!(own.covers_namespace(None));
        assert!(own.covers_namespace(Some("default")));
        assert!(!own.covers_namespace(Some("laptop")));

        let other = receipt(Some("laptop"), Some("default"));
        assert!(!other.covers_namespace(None));
        assert!(other.covers_namespace(Some("laptop")));
        assert!(!other.covers_namespace(Some("default")));

        let implicit_only = receipt(None, Some("default"));
        assert!(implicit_only.covers_namespace(None));
        assert!(implicit_only.covers_namespace(Some("default")));
        assert!(!implicit_only.covers_namespace(Some("laptop")));

        let unknown = receipt(None, None);
        assert!(unknown.covers_namespace(None));
        assert!(!unknown.covers_namespace(Some("default")));
    }

    #[test]
    fn a_receipt_is_taken_once_and_withdrawn_with_its_guard() {
        let store = ReceiptStore::default();
        let issued = store.issue(receipt(None, None));
        assert!(
            store
                .consume("s_1", "pay::send", &json!({"x": 1}), None)
                .taken()
                .is_none()
        );
        assert_eq!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .map(|r| r.decided_at),
            Some(1)
        );
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .is_none()
        );
        drop(issued);
        assert!(store.is_empty());

        // Two allows of identical arguments: one receipt each, and a guard
        // withdraws its own only.
        let first = store.issue(receipt(None, None));
        let second = store.issue(Receipt {
            function_call_id: "c_2".into(),
            ..receipt(None, None)
        });
        assert_eq!(store.len(), 2);
        drop(first);
        assert_eq!(store.len(), 1, "the other allow's receipt stays");
        assert_eq!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .map(|r| r.function_call_id),
            Some("c_2".to_string())
        );
        drop(second);
        assert!(store.is_empty());

        // Each of two allows answers one consume.
        let _a = store.issue(receipt(None, None));
        let _b = store.issue(Receipt {
            function_call_id: "c_2".into(),
            ..receipt(None, None)
        });
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .is_some()
        );
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .is_some()
        );
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .is_none()
        );
    }

    #[test]
    fn of_racing_consumes_one_takes_the_receipt() {
        for _ in 0..50 {
            let store = ReceiptStore::default();
            let _issued = store.issue(receipt(None, None));
            let start = std::sync::Barrier::new(8);
            let answers: Vec<Consumed> = std::thread::scope(|scope| {
                let racers: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            store.consume("s_1", "pay::send", &json!({}), None)
                        })
                    })
                    .collect();
                racers.into_iter().map(|r| r.join().unwrap()).collect()
            });
            assert_eq!(answers.iter().filter(|a| a.is_taken()).count(), 1);
            let used = answers.iter().filter(|a| **a == Consumed::Used).count();
            assert_eq!(used, 7, "{answers:?}");
        }
    }

    #[test]
    fn a_consume_in_another_namespace_leaves_the_receipt() {
        let store = ReceiptStore::default();
        let _issued = store.issue(receipt(Some("laptop"), Some("default")));
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), None)
                .taken()
                .is_none()
        );
        assert_eq!(store.len(), 1);
        assert!(
            store
                .consume("s_1", "pay::send", &json!({}), Some("laptop"))
                .taken()
                .is_some()
        );
    }

    #[test]
    fn a_receipt_whose_decider_no_entry_names_is_not_taken() {
        let store = ReceiptStore::default();
        let unnamed = store.issue(Receipt {
            decider_named: false,
            ..receipt(None, None)
        });
        let consume = || store.consume("s_1", "pay::send", &json!({}), None);
        assert_eq!(consume(), Consumed::DeciderNotNamed);
        assert_eq!(consume(), Consumed::DeciderNotNamed);
        // Of two allows of the same call, the named decider's counts.
        let _named = store.issue(Receipt {
            function_call_id: "c_2".into(),
            ..receipt(None, None)
        });
        assert_eq!(
            consume().taken().map(|r| r.function_call_id),
            Some("c_2".to_string())
        );
        drop(unnamed);
        assert_eq!(consume(), Consumed::Used);
    }

    #[test]
    fn purge_removes_what_the_predicate_selects() {
        let store = ReceiptStore::default();
        let _a = store.issue(receipt(None, None));
        let _b = store.issue(Receipt {
            function_id: "pay::other".into(),
            turn_id: "t_2".into(),
            ..receipt(None, None)
        });
        assert_eq!(store.purge(|r| r.turn_id == "t_1"), 1);
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn the_key_is_session_function_digest() {
        let r = receipt(None, None);
        assert_eq!(
            r.key(),
            format!("s_1/pay::send/{}", arguments_digest(&json!({})))
        );
    }
}
