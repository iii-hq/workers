//! Who holds the accounts of each family but `claude-code` (contract §2.8):
//! the workers that answer `<prefix>::accounts::describe`.
//!
//! A worker is found by that function's name and says itself what it holds,
//! so two things are checked before it is asked for anything ([`settle`]): it
//! speaks this contract, and the family is its to have. `claude-code` is
//! tmux's, and [`KNOWN`] families are the workers' they are named after,
//! whoever else claims them. Any other family is the worker's that has its
//! name, else whoever holds it already. Of two that are as good, neither
//! gets it: any order between them would be a guess about whose accounts a
//! person signs in to. What is left out is logged once.
//!
//! A worker that speaks another contract is asked for nothing, but its
//! families stay in the list, with why: those it held, else the one it has
//! the name of while nobody else holds that.
//!
//! Each is asked once per registry snapshot, and again when it says that
//! something changed, refuses because it holds the family no more, or did not
//! answer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Instant;

use serde::Deserialize as _;
use serde_json::{Value, json};

use super::calls::{self, CallError};
use super::wire::{CONTRACT, Can, DescribeResponse, Family, FamilyInfo, Shape};
use super::{OWNER_MS, call_failed, owner_unavailable, parse, refused, tmux, unreadable};
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;

const DESCRIBE_SUFFIX: &str = "::accounts::describe";
/// As the catalogue gives `harness::describe`.
const DESCRIBE_MS: u64 = 3_000;
/// What a worker is given at least to list its accounts.
const LEAST_MS: u64 = 1_000;
/// How many words not taken are remembered as logged: more are the noise of
/// a worker that changes what it says.
const IGNORED_MAX: usize = 200;
/// How much of what a worker said a log line quotes.
const QUOTED: usize = 80;
/// What an owner refuses with once another worker holds the family.
const NOT_OWNER: &str = "not_owner";

/// Families held by one worker only, by family id, name and prefix.
const KNOWN: [(&str, &str, &str); 2] = [
    (tmux::CODEX, "Codex", "provider::openai-codex"),
    ("antigravity", "Antigravity", "provider::antigravity"),
];

/// Why there is no newer word of a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failing {
    /// It didn't say, or nothing that could be read.
    Unheard,
    /// It speaks another contract, this one when it is a number.
    Foreign(Option<u64>),
}

/// A family and the worker that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Owned {
    pub info: FamilyInfo,
    pub prefix: String,
    /// `info` is what the worker said before that, or only the name when it
    /// never said.
    pub failing: Option<Failing>,
    /// Only the worker's name says that it is its.
    pub by_name: bool,
}

impl Owned {
    pub fn function(&self, name: &str) -> String {
        format!("{}::accounts::{name}", self.prefix)
    }

    /// The worker, by the name it is installed as.
    pub fn worker(&self) -> String {
        self.prefix.replace("::", "-")
    }

    fn failed(&self, function_id: &str, error: CallError) -> HarnessError {
        call_failed(&format!("The {} worker", self.worker()), function_id, error)
    }

    /// The family while its worker gives no accounts, and why.
    pub fn frame(&self) -> Family {
        let info = &self.info;
        Family {
            id: info.id.clone(),
            name: info.name.clone(),
            owner: self.worker(),
            state: super::wire::FamilyState::Unavailable,
            detail: None,
            runs: info.runs.clone(),
            multi: info.multi,
            sign_in: Vec::new(),
            can: Can::default(),
            default: None,
            revision: 0,
            accounts: Vec::new(),
            sign_ins: Vec::new(),
            switch: None,
            rules: None,
            suggestion: None,
            runs_as_root: None,
            error: None,
        }
    }
}

/// What a worker said of itself.
#[derive(Debug, Clone, Default)]
struct Said {
    /// The last answer that could be read.
    answer: Option<DescribeResponse>,
    /// Why there is no newer one.
    failing: Option<Failing>,
    /// When it is asked again; `None`: once the registry changes.
    again: Option<Instant>,
}

/// Why a worker's word isn't taken, by prefix.
type Ignored = BTreeSet<(String, String)>;

#[derive(Default)]
struct Seen {
    from: Weak<FunctionsSnapshot>,
    said: BTreeMap<String, Said>,
    /// Grows with every [`doubt`]: what a worker is saying meanwhile may be
    /// older.
    doubts: u64,
    /// `None` until the first look.
    owned: Option<Arc<Vec<Owned>>>,
    /// Logged already.
    ignored: Ignored,
}

impl Seen {
    /// The ones not logged yet, which now are.
    fn unlogged(&mut self, ignored: Ignored) -> Ignored {
        let known = &mut self.ignored;
        let room = |known: &Ignored| known.len() < IGNORED_MAX;
        let new = ignored.into_iter();
        new.filter(|word| room(known) && known.insert(word.clone()))
            .collect()
    }
}

/// The start of what a worker said, on one line.
fn quoted(text: &str) -> String {
    let start: String = text.chars().take(QUOTED).collect();
    let cut = start.len() < text.len();
    format!("{}{}", start.escape_debug(), if cut { "…" } else { "" })
}

#[derive(Default)]
pub(super) struct Owners {
    /// Held while the workers are asked: once for everybody who waits.
    asking: tokio::sync::Mutex<()>,
    seen: Mutex<Seen>,
}

impl Owners {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Who held what when it was last looked at, if it was.
    pub fn known(&self) -> Option<Arc<Vec<Owned>>> {
        self.seen().owned.clone()
    }

    /// When a worker that didn't answer is asked again.
    pub fn due(&self) -> Option<Instant> {
        let seen = self.seen();
        seen.said.values().filter_map(|said| said.again).min()
    }

    /// `prefix` may hold something else than it said.
    pub fn doubt(&self, prefix: &str) {
        let mut seen = self.seen();
        seen.doubts += 1;
        if let Some(said) = seen.said.get_mut(prefix) {
            said.again = Some(Instant::now());
        }
    }
}

/// Every prefix with a `describe`, as the registry knows them.
pub(super) fn prefixes(snapshot: &FunctionsSnapshot) -> BTreeSet<String> {
    let public = snapshot.functions.iter().map(|f| &f.function_id);
    public
        .chain(&snapshot.internal_ids)
        .filter_map(|id| id.strip_suffix(DESCRIBE_SUFFIX))
        .filter(|prefix| !prefix.is_empty() && *prefix != "harness")
        .map(str::to_string)
        .collect()
}

/// The families the engine's workers hold now, one entry each: Codex,
/// Antigravity, then the others by id.
pub(super) async fn owned(deps: &Deps) -> Arc<Vec<Owned>> {
    let owners = deps.accounts_facade.owners();
    let _one = owners.asking.lock().await;
    let snapshot = deps.functions().await;
    let (fresh, asked, doubts) = {
        let mut seen = owners.seen();
        // Kept only with the answers: whoever asks may give up before them.
        let from = seen.from.upgrade();
        let fresh = from.is_some_and(|from| Arc::ptr_eq(&from, &snapshot));
        let asked: Vec<String> = if fresh {
            let now = Instant::now();
            let due = |said: &Said| said.again.is_some_and(|again| again <= now);
            let said = seen.said.iter().filter(|(_, said)| due(said));
            said.map(|(prefix, _)| prefix.clone()).collect()
        } else {
            prefixes(&snapshot).into_iter().collect()
        };
        if asked.is_empty() && fresh {
            if seen.said.is_empty() {
                seen.owned = None;
            }
            return seen.owned.get_or_insert_default().clone();
        }
        (fresh, asked, seen.doubts)
    };
    let answers = asked.iter().map(|prefix| describe(deps, prefix));
    let answers = futures_util::future::join_all(answers).await;

    let now = Instant::now();
    let later = now + deps.accounts_facade.timings().describe_again;
    let mut ignored = Ignored::new();
    let mut seen = owners.seen();
    let doubted = seen.doubts != doubts;
    if !fresh {
        seen.said.retain(|prefix, _| asked.contains(prefix));
        seen.from = Arc::downgrade(&snapshot);
    }
    for (prefix, answer) in asked.into_iter().zip(answers) {
        let mut said = seen.said.remove(&prefix).unwrap_or_default();
        let was = said.failing.take();
        said.again = doubted.then_some(now);
        match answer {
            Ok(answer) => said.answer = Some(answer),
            Err(Unsaid::Gone) => {
                said.answer = None;
                said.again = Some(later);
            }
            Err(Unsaid::Foreign(contract)) => {
                said.answer = None;
                said.failing = Some(Failing::Foreign(contract.as_u64()));
                let contract = quoted(&contract.to_string());
                let why = format!("it speaks contract {contract}, not {CONTRACT}");
                ignored.insert((prefix.clone(), why));
            }
            Err(Unsaid::Failing(why)) => {
                if was.is_none() {
                    let why = quoted(&why);
                    tracing::warn!(%prefix, %why, "an accounts owner could not say what it holds");
                }
                // What it said last stands, its contract too.
                said.failing = Some(was.unwrap_or(Failing::Unheard));
                said.again = Some(if doubted { now } else { later });
            }
        }
        seen.said.insert(prefix, said);
    }
    let before = seen.owned.take().unwrap_or_default();
    let (now, unheard) = settle(&seen.said, &before);
    ignored.extend(unheard);
    for (prefix, why) in seen.unlogged(ignored) {
        tracing::warn!(%prefix, %why, "an accounts owner is ignored");
    }
    seen.owned.insert(Arc::new(now)).clone()
}

/// The family `id`, when a worker holds it.
pub(super) async fn find(deps: &Deps, id: &str) -> Option<Owned> {
    let owned = owned(deps).await;
    owned.iter().find(|owned| owned.info.id == id).cloned()
}

/// Why a worker didn't say what it holds.
enum Unsaid {
    /// It left, or never was there.
    Gone,
    /// It speaks another contract.
    Foreign(Value),
    Failing(String),
}

async fn describe(deps: &Deps, prefix: &str) -> Result<DescribeResponse, Unsaid> {
    let function_id = format!("{prefix}{DESCRIBE_SUFFIX}");
    let value = match calls::call(&deps.iii, &function_id, json!({}), DESCRIBE_MS).await {
        Ok(value) => value,
        Err(CallError::Absent) => return Err(Unsaid::Gone),
        Err(CallError::Timeout) => return Err(Unsaid::Failing("no answer in time".into())),
        Err(CallError::Bus(why) | CallError::Sentence(why)) => return Err(Unsaid::Failing(why)),
        Err(CallError::Refused(object)) => {
            let why = object["message"].as_str().unwrap_or("it refused");
            return Err(Unsaid::Failing(why.into()));
        }
    };
    if value["contract"] != CONTRACT {
        return Err(Unsaid::Foreign(value["contract"].clone()));
    }
    // serde's message may quote a value.
    DescribeResponse::deserialize(&value)
        .map_err(|_| Unsaid::Failing(format!("{} is unreadable", misread(&value))))
}

/// The first field of a `describe` that can't be read.
fn misread(answer: &Value) -> String {
    type Reads = fn(&Value) -> bool;
    fn is<T: serde::de::DeserializeOwned>(value: &Value) -> bool {
        T::deserialize(value).is_ok()
    }
    let of_family: [(&str, Reads); 6] = [
        ("id", is::<String>),
        ("name", is::<String>),
        ("multi", is::<bool>),
        ("sign_in", is::<Vec<Shape>>),
        ("can", is::<Can>),
        ("runs", is::<Vec<String>>),
    ];
    let of_answer: [(&str, Reads); 4] = [
        ("families", Value::is_array),
        ("owner", is::<bool>),
        ("can_own", is::<bool>),
        ("via", is::<Option<String>>),
    ];
    let first = |fields: &[(&'static str, Reads)], value: &Value| {
        let mut fields = fields.iter();
        fields
            .find(|(field, reads)| !reads(&value[*field]))
            .map(|(field, _)| *field)
    };
    if let Some(field) = first(&of_answer, answer) {
        return field.into();
    }
    let families = answer["families"].as_array().into_iter().flatten();
    let mut families = families.enumerate();
    families
        .find_map(|(n, family)| Some(format!("families[{n}].{}", first(&of_family, family)?)))
        .unwrap_or_else(|| "its answer".into())
}

/// The families a worker is listed for though its word can't be read.
fn unread(prefix: &str, failing: Failing, before: &[Owned]) -> Vec<Owned> {
    let held = before
        .iter()
        .filter(|of| of.prefix == prefix && !of.by_name);
    let held: Vec<Owned> = held
        .map(|of| Owned {
            failing: Some(failing),
            ..of.clone()
        })
        .collect();
    if !held.is_empty() {
        return held;
    }
    let named_only = |id: &str, name: &str, by_name| Owned {
        info: FamilyInfo {
            id: id.into(),
            name: name.into(),
            multi: false,
            sign_in: Vec::new(),
            can: Can::default(),
            runs: Vec::new(),
        },
        prefix: prefix.into(),
        failing: Some(failing),
        by_name,
    };
    if let Some((id, name, _)) = KNOWN.iter().find(|known| known.2 == prefix) {
        return vec![named_only(id, name, false)];
    }
    let id = prefix.rsplit("::").next().unwrap_or_default();
    match failing {
        // With no contract's number it is likely no owner at all, but a worker
        // with accounts of another kind.
        Failing::Foreign(Some(_)) if named(id) && !is_known(id) && id != tmux::CLAUDE_CODE => {
            vec![named_only(id, id, true)]
        }
        _ => Vec::new(),
    }
}

/// Who holds each family, from what the workers said, and whose word isn't
/// taken. `before` is who held them until now.
fn settle(said: &BTreeMap<String, Said>, before: &[Owned]) -> (Vec<Owned>, Ignored) {
    let mut ignored = Ignored::new();
    let mut claims: BTreeMap<String, Vec<Owned>> = BTreeMap::new();
    for (prefix, said) in said {
        let Some(answer) = &said.answer else {
            for of in said.failing.iter().flat_map(|f| unread(prefix, *f, before)) {
                claims.entry(of.info.id.clone()).or_default().push(of);
            }
            continue;
        };
        for info in answer.families.iter().filter(|_| answer.owner) {
            let id = info.id.as_str();
            let known = KNOWN.iter().find(|known| known.0 == id);
            let theirs = if id == tmux::CLAUDE_CODE {
                Some("the tmux worker")
            } else {
                known.map(|known| known.2).filter(|known| known != prefix)
            };
            if let Some(theirs) = theirs {
                ignored.insert((
                    prefix.clone(),
                    format!("it claims {id}, which is {theirs}'s"),
                ));
            } else if !named(id) {
                let why = format!("\"{}\" is no family's name", quoted(id));
                ignored.insert((prefix.clone(), why));
            } else {
                claims.entry(id.into()).or_default().push(Owned {
                    info: info.clone(),
                    prefix: prefix.clone(),
                    failing: said.failing,
                    by_name: false,
                });
            }
        }
    }
    let mut owned = Vec::new();
    for (id, claims) in claims {
        let namesake = |of: &Owned| of.prefix.rsplit("::").next() == Some(id.as_str());
        let holder = |of: &Owned| {
            let mut before = before.iter();
            before.any(|before| before.info.id == id && before.prefix == of.prefix)
        };
        let rank = |of: &Owned| (of.by_name, !namesake(of), !holder(of));
        let Some(first) = claims.iter().map(rank).min() else {
            continue;
        };
        let best: BTreeMap<&str, &Owned> = claims
            .iter()
            .filter(|of| rank(of) == first)
            .map(|of| (of.prefix.as_str(), of))
            .collect();
        let holders: Vec<&str> = best.keys().copied().collect();
        // One by its name only claims nothing, and is logged for its contract.
        for of in claims.iter().filter(|of| !of.by_name) {
            let prefix = of.prefix.as_str();
            let why = if let [holder] = holders[..] {
                if holder == prefix {
                    continue;
                }
                format!("it claims {id}, which is {holder}'s")
            } else {
                // Only one of them is right, and nothing says which.
                format!("it claims {id}, as others do: {}", holders.join(", "))
            };
            ignored.insert((of.prefix.clone(), why));
        }
        if let [_] = holders[..] {
            owned.extend(best.into_values().cloned());
        }
    }
    let place = |of: &Owned| KNOWN.iter().position(|known| known.0 == of.info.id);
    owned.sort_by_key(|of| place(of).unwrap_or(KNOWN.len()));
    (owned, ignored)
}

/// Whether `id` can be a family's: it is a key in projects and sessions.
pub(super) fn named(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c);
    (1..=64).contains(&id.len()) && id.chars().all(plain)
}

/// Whether `id` is a family's that a worker holds, on this engine or on
/// another, without asking anybody.
pub(super) fn is_known(id: &str) -> bool {
    KNOWN.iter().any(|known| known.0 == id)
}

/// Ask the worker that holds a family. One that left, or holds it no more,
/// did nothing: it is asked once more when it is back. Another worker that
/// holds the family by then is asked only what [`any_holder_can`] answer.
pub(super) async fn ask(
    deps: &Deps,
    owned: &Owned,
    function: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    let since = Instant::now();
    let mut owned = owned.clone();
    for last in [false, true] {
        if let Some(Failing::Foreign(_)) = owned.failing {
            return Err(another_version(&owned));
        }
        let function_id = owned.function(function);
        let left = if last {
            left(timeout_ms, since)
        } else {
            timeout_ms
        };
        let error = match calls::call(&deps.iii, &function_id, payload.clone(), left).await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let moved = matches!(&error, CallError::Refused(object) if object["code"] == NOT_OWNER);
        if !moved && error != CallError::Absent {
            return Err(owned.failed(&function_id, error));
        }
        deps.accounts_facade.owners().doubt(&owned.prefix);
        let Some(now) = find(deps, &owned.info.id).await else {
            break;
        };
        if now.prefix != owned.prefix && !any_holder_can(function, &payload) {
            return Err(owner_unavailable(
                "The worker that keeps these accounts changed: read the list again.",
            ));
        }
        let back = now.prefix == owned.prefix;
        if last && back && !moved && now.failing.is_none() {
            return Err(not_supported_by(&owned, &function_id));
        }
        if last || (back && now.failing == Some(Failing::Unheard)) {
            break;
        }
        owned = now;
    }
    Err(owner_unavailable(format!(
        "No worker holds {}'s accounts right now: try again.",
        owned.info.name
    )))
}

/// Whether a request is for whoever holds the family. An account and a
/// sign-in are of the worker they came from: another one may have others by
/// the same ids, and would remove, or be given the code of, the wrong one.
fn any_holder_can(function: &str, payload: &Value) -> bool {
    match function {
        "list" => true,
        // Of no account named, or a new one.
        "usage::read" | "sign_in::start" => payload["account"].is_null(),
        _ => false,
    }
}

fn another_version(owned: &Owned) -> HarnessError {
    refused(
        "not_supported",
        format!(
            "The {} worker speaks another version of the accounts than this harness: update them.",
            owned.worker()
        ),
    )
}

fn not_supported_by(owned: &Owned, function_id: &str) -> HarnessError {
    refused(
        "not_supported",
        format!(
            "The {} worker on this engine has no {function_id}: update it.",
            owned.worker()
        ),
    )
}

/// The family as its worker lists it, asked for at `since`: finding out who
/// holds it counts against the time the worker has, as a client's own wait
/// goes on meanwhile (§1.3).
pub(super) async fn read(
    deps: &Deps,
    owned: &Owned,
    since: Instant,
) -> Result<Family, HarnessError> {
    let id = &owned.info.id;
    let left = left(OWNER_MS, since);
    let value = ask(deps, owned, "list", json!({ "harness": id }), left).await?;
    let function_id = owned.function("list");
    if value["contract"] != CONTRACT {
        // What its fields mean there is anybody's guess.
        return Err(another_version(owned));
    }
    let list: iii_harness_accounts::wire::ListResponse = parse(&function_id, value)?;
    let mut families = list.harnesses.into_iter();
    let family = families
        .find(|family| family.id == *id)
        .ok_or_else(|| unreadable(&function_id))?;
    deps.accounts_facade.remember(&family);
    Ok(family)
}

/// What is left of `timeout_ms` for a worker asked at `since`.
pub(super) fn left(timeout_ms: u64, since: Instant) -> u64 {
    let spent = since.elapsed().as_millis() as u64;
    timeout_ms.saturating_sub(spent).max(LEAST_MS)
}

/// A request passed on as it came, and its answer in the wire's types.
pub(super) async fn pass<T: serde::de::DeserializeOwned>(
    deps: &Deps,
    owned: &Owned,
    function: &str,
    request: &impl serde::Serialize,
    timeout_ms: u64,
) -> Result<T, HarnessError> {
    let mut payload = serde_json::to_value(request).unwrap_or(Value::Null);
    payload["harness"] = json!(owned.info.id);
    let value = ask(deps, owned, function, payload, timeout_ms).await?;
    parse(&owned.function(function), value)
}

#[cfg(test)]
#[path = "owners_tests.rs"]
mod tests;
