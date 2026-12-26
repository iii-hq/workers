//! A call a person is asked about says what it does in one line, with names in
//! place of ids, and does that or nothing.
//!
//! A function names its describer in its metadata, as `approval_describe`. An
//! approval gate that reads it calls the describer with the arguments it holds,
//! and shows the line. The worker remembers what the line said. When the call
//! comes, it looks again, and sends nothing when the workspace, the
//! conversation, a person or a message is not what the line showed any more.
//!
//! One line is good for one call. The worker can't know which of several lines for
//! the same call was read, so the call has to agree with all of them. A call
//! without one runs as it always did, unless the worker was started with
//! `--only-described`.

mod calls;
mod content;
pub mod line;
pub mod look;
mod say;
pub mod words;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::{Instant, timeout_at};

pub use calls::Asks;
use line::{Line, started};
use look::{Facts, Names, Wants, look};
use say::Say;

use crate::clients::slack::{self, Credentials, Failed, Route};
use crate::deps::Deps;
use crate::functions::Routed;

/// A gate waits half a second for a line, its own lookups included. One that took
/// longer than this may have come too late, so it counts for nothing.
const WITHIN: Duration = Duration::from_millis(300);
/// How long a line is good for, and how many are.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const LINES: usize = 2_000;

/// The worker whose lines count, unless the start of the process names another one.
pub const GATE: &str = "approval-gate";
/// What the engine adds to a call.
const OF_THE_ENGINE: &str = "_caller_worker_id";
/// As long as a call waits for Slack to take requests again.
const SHORT: Duration = Duration::from_secs(5);

type Key = [u8; 32];

/// What a line said: the names in it, or why the call is refused.
type Said = Result<Facts, String>;

/// One line that was given.
#[derive(Debug, Clone)]
struct Given {
    number: u64,
    at: Instant,
    said: Said,
}

/// The lines that no call has used yet, by the call they are for.
#[derive(Default)]
struct Open {
    last: u64,
    lines: HashMap<Key, Vec<Given>>,
}

/// The line a call uses up.
pub struct Used {
    key: Key,
    line: Given,
}

/// The lines that were given and not used yet, and the names that are known.
#[derive(Default)]
pub struct Lines {
    pub names: Names,
    open: Mutex<Open>,
    only_described: AtomicBool,
    gate: OnceLock<String>,
}

/// The worker that makes the call being served, by the engine's word and not its own.
fn calling_worker() -> Option<String> {
    iii_sdk::current_invocation()?.caller?.worker_name
}

impl Lines {
    /// Only the lines that `worker` asks for count, in place of [`GATE`]'s.
    pub fn described_for(&self, worker: String) {
        let _ = self.gate.set(worker);
    }

    /// Whether a line for the call being served counts. Anybody else reads the same line,
    /// and leaves nothing behind that permits a call or stands in the way of one.
    fn counts(&self) -> bool {
        let gate = self.gate.get().map_or(GATE, String::as_str);
        calling_worker().is_some_and(|worker| worker == gate)
    }

    /// From now on nothing runs without a line of its own.
    pub fn only_described(&self) {
        self.only_described.store(true, Ordering::Relaxed);
    }

    pub fn is_only_described(&self) -> bool {
        self.only_described.load(Ordering::Relaxed)
    }

    fn open(&self) -> MutexGuard<'_, Open> {
        self.open
            .lock()
            .unwrap_or_else(|broken| broken.into_inner())
    }

    fn give(&self, key: Key, said: Said) {
        let mut open = self.open();
        open.lines.retain(|_, lines| {
            lines.retain(|line| line.at.elapsed() < DAY);
            !lines.is_empty()
        });
        if open.lines.values().map(Vec::len).sum::<usize>() >= LINES {
            let oldest = open.lines.iter().min_by_key(|(_, lines)| lines[0].number);
            if let Some(oldest) = oldest.map(|(key, _)| *key) {
                open.lines.remove(&oldest);
            }
        }
        open.last += 1;
        let line = Given {
            number: open.last,
            at: Instant::now(),
            said,
        };
        open.lines.entry(key).or_default().push(line);
    }

    /// Take a line for exactly this call, and see the others that are open for it.
    /// When one of them is a refusal, it may be the one that was read: then it is
    /// the refusal, and all of them are used up.
    fn take(&self, key: Key) -> Option<(Used, Vec<Given>)> {
        let mut open = self.open();
        let mut lines = open.lines.remove(&key)?;
        lines.retain(|line| line.at.elapsed() < DAY);
        if let Some(refusal) = lines.iter().position(|line| line.said.is_err()) {
            let line = lines.swap_remove(refusal);
            return Some((Used { key, line }, Vec::new()));
        }
        if lines.is_empty() {
            return None;
        }
        let line = lines.remove(0);
        let others = lines.clone();
        if !lines.is_empty() {
            open.lines.insert(key, lines);
        }
        Some((Used { key, line }, others))
    }

    /// The call didn't happen, and what was read is as true as before.
    fn give_back(&self, used: Used) {
        let mut open = self.open();
        let lines = open.lines.entry(used.key).or_default();
        lines.push(used.line);
        lines.sort_by_key(|line| line.number);
    }

    fn forget(&self, key: Key, gone: &[Given]) {
        let mut open = self.open();
        if let Some(lines) = open.lines.get_mut(&key) {
            lines.retain(|line| gone.iter().all(|gone| gone.number != line.number));
            if lines.is_empty() {
                open.lines.remove(&key);
            }
        }
    }
}

/// A request as a function takes it: what it asks for, and how that is sent.
pub trait Request: DeserializeOwned + JsonSchema + Send + Sync + 'static {
    type Params: Asks;
    fn params(&self) -> &Self::Params;
    fn route(&self) -> Route;
}

impl<T: Asks> Request for Routed<T> {
    type Params = T;
    fn params(&self) -> &T {
        &self.params
    }
    fn route(&self) -> Route {
        Routed::route(self)
    }
}

/// A call as it came. A field that the function doesn't take is left out of the
/// request in silence, so what was read is held against what was given.
pub struct Call<R> {
    pub req: R,
    given: Value,
}

impl<'de, R: DeserializeOwned> Deserialize<'de> for Call<R> {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut given = Value::deserialize(from)?;
        if let Some(fields) = given.as_object_mut() {
            fields.remove(OF_THE_ENGINE);
        }
        let req = serde_json::from_value(given.clone()).map_err(serde::de::Error::custom)?;
        Ok(Self { req, given })
    }
}

/// The schema is the one of the request.
impl<R: JsonSchema> JsonSchema for Call<R> {
    fn is_referenceable() -> bool {
        R::is_referenceable()
    }
    fn schema_name() -> String {
        R::schema_name()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        R::json_schema(generator)
    }
}

impl<R: Request> Call<R> {
    /// The first field that the function doesn't take.
    fn unknown(&self) -> Option<&str> {
        let schema = crate::functions::schema_value::<R>();
        let also = R::Params::ALSO;
        let known = |name: &str| !schema["properties"][name].is_null() || also.contains(&name);
        let mut fields = self.given.as_object()?.keys();
        fields.find(|name| !known(name)).map(String::as_str)
    }

    /// Which call it is: the function and everything it was given.
    fn key(&self, id: &str) -> Key {
        let mut call = String::new();
        sorted(&json!([id, self.given]), &mut call);
        Sha256::digest(call).into()
    }
}

/// The same text for the same value, in whatever order its fields came.
fn sorted(value: &Value, out: &mut String) {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(name, _)| *name);
            out.push('{');
            for (name, value) in fields {
                out.push_str(&format!("{}:", json!(name)));
                sorted(value, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                sorted(item, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// A held call, as an approval gate hands it over.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Held {
    pub arguments: Value,
    /// How long the caller goes on waiting, for one that has less than 300 ms left:
    /// a line that takes longer doesn't count as shown.
    #[serde(default)]
    pub within_ms: Option<u64>,
}

/// What a person reads before they decide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Description {
    /// What the call does, in one line of at most 256 characters.
    pub summary: String,
    /// The workspace it acts in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// The line for a call of `id`, remembered for when the call comes.
pub async fn describe<R: Request>(deps: &Deps, id: &'static str, held: Held) -> Description {
    let began = Instant::now();
    let within = held.within_ms.map_or(WITHIN, Duration::from_millis);
    let within = within.min(WITHIN);
    let refused = |why: &str| Description {
        summary: format!("Slack: {id}. {why} It is refused, whatever you answer."),
        account: None,
    };
    let Ok(call) = serde_json::from_value::<Call<R>>(held.arguments) else {
        return refused("The call can't be read.");
    };
    let key = call.key(id);
    let counts = deps.said.counts();
    let give = |said: Said| {
        if counts {
            deps.said.give(key, said);
        }
    };
    let params = call.req.params();
    let why = match call.unknown() {
        Some(field) => Some(format!(
            "This function doesn't know the field {}: leave it out.",
            started(field, 40).0
        )),
        None => params.refused().map(str::to_string),
    };
    if let Some(why) = why {
        let refused = refused(&why);
        give(Err(why));
        return refused;
    }
    let route = call.req.route();
    // The rest is for what comes after Slack's answers.
    let until = began + within * 5 / 6;
    let creds = timeout_at(until, slack::credentials(deps, id, &route)).await;
    let creds = creds.ok().and_then(Result::ok).map(Arc::new);
    let facts = match &creds {
        Some(creds) => seen(deps, creds, params, until).await,
        None => Facts::default(),
    };
    let line = |brief: bool| {
        let say = Say {
            facts: &facts,
            route: &route,
            brief,
            lacks: facts.lacks(&params.wants()),
        };
        Line::default().own("Slack: ").and(params.line(id, &say))
    };
    let Some(summary) = [false, true]
        .into_iter()
        .find_map(|brief| line(brief).fit())
    else {
        let why = format!(
            "Its line is {} characters too long for a person to read. {}",
            line(true).over(),
            R::Params::SHORTER
        );
        let refused = refused(&why);
        give(Err(why));
        return refused;
    };
    let account = facts.team.as_ref().map(|team| team.name.clone());
    if began.elapsed() <= within {
        give(Ok(facts.folded()));
    }
    Description { summary, account }
}

/// What Slack says by then, and what was known before of the rest. The look goes
/// on after that, so that the next line has the names.
async fn seen<T: Asks>(deps: &Deps, creds: &Arc<Credentials>, call: &T, until: Instant) -> Facts {
    let wants = call.wants();
    let facts = Arc::new(Mutex::new(deps.said.names.known(creds, &wants)));
    let task = tokio::spawn({
        let (deps, creds, facts) = (deps.clone(), creds.clone(), facts.clone());
        async move { look(&deps, &creds, &wants, &facts).await }
    });
    let _ = timeout_at(until, task).await;
    let facts = facts.lock().unwrap_or_else(|broken| broken.into_inner());
    facts.clone()
}

/// Nothing happened, and why.
fn unsent(code: &str, why: &str) -> Error {
    Error::Handler(format!("slack {code}: nothing was sent. {why}"))
}

/// Slack takes no more requests for so long.
pub fn limited(wait: Duration) -> Error {
    let why = format!(
        "Slack takes no more requests for {} seconds. Wait that long, then make the same call again.",
        wait.as_secs().max(1)
    );
    unsent("limited", &why)
}

/// What Slack says now. When it takes no more requests, once more after a short
/// wait; an error is how long a longer one is.
async fn look_now(deps: &Deps, creds: &Credentials, wants: &Wants) -> Result<Facts, Duration> {
    let mut again = true;
    loop {
        let now = Mutex::new(Facts::default());
        match look(deps, creds, wants, &now).await {
            None => {
                return Ok(now
                    .into_inner()
                    .unwrap_or_else(|broken| broken.into_inner()));
            }
            Some(wait) if again && wait <= SHORT => tokio::time::sleep(wait).await,
            Some(wait) => return Err(wait),
        }
        again = false;
    }
}

/// Look again, right before `id` does what its line said, and use the line up. An
/// error when the call may not run; then nothing was sent.
pub async fn again<R: Request>(
    deps: &Deps,
    creds: &Credentials,
    id: &str,
    call: &Call<R>,
) -> Result<Option<Used>, Error> {
    let lines = &deps.said;
    let Some((used, others)) = lines.take(call.key(id)) else {
        return match lines.is_only_described() {
            true => Err(unsent(
                "not_described",
                "This worker runs only what was described to a person first, once for each time, and since it started. Call it again, so that they are asked.",
            )),
            false => Ok(None),
        };
    };
    let shown = match &used.line.said {
        Ok(shown) => shown,
        Err(why) => return Err(unsent("refused", why)),
    };
    let now = match look_now(deps, creds, &call.req.params().wants()).await {
        Ok(now) => now.folded(),
        Err(wait) => {
            lines.give_back(used);
            return Err(limited(wait));
        }
    };
    // Any of them may be the one that was read.
    let others_shown = others.iter().filter_map(|line| line.said.as_ref().ok());
    let mut all = std::iter::once(shown).chain(others_shown);
    match all.find_map(|shown| now.differs(shown)) {
        None => Ok(Some(used)),
        Some(why) => {
            lines.forget(used.key, &others);
            Err(unsent(
                "changed",
                &format!(
                    "It is not as the person read it: {why}. Look at it again, and make the call anew when it is still right: they are asked again."
                ),
            ))
        }
    }
}

/// What came of a call that used up a line. One that Slack didn't take keeps it.
pub fn came_of<T>(deps: &Deps, used: Option<Used>, sent: Result<T, Failed>) -> Result<T, Error> {
    sent.map_err(|failed| match failed {
        Failed::Limited { wait, .. } => {
            if let Some(used) = used {
                deps.said.give_back(used);
            }
            limited(wait)
        }
        failed => failed.into(),
    })
}

/// Do what the line said, or nothing.
pub async fn send<T: Asks>(
    deps: &Deps,
    id: &'static str,
    method: &str,
    call: Call<Routed<T>>,
) -> Result<Value, Error> {
    // One token for the look and the call, also when the configuration changes.
    let creds = slack::credentials(deps, method, &call.req.route()).await?;
    let used = again(deps, &creds, id, &call).await?;
    let params = serde_json::to_value(&call.req.params)
        .map_err(|error| Error::Handler(format!("serialize {method}: {error}")))?;
    came_of(
        deps,
        used,
        slack::send_with(deps, &creds, method, params).await,
    )
}

/// The function `id` for a method of Slack that a person may be asked about, and
/// its describer.
pub fn register<T: Asks>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &'static str,
    method: &'static str,
    description: &str,
) {
    let sends = deps.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |call: Call<Routed<T>>| {
            let deps = sends.clone();
            async move {
                let answer = send(&deps, id, method, call).await?;
                Ok::<_, Error>(crate::response::SlackResponse::from_value(answer))
            }
        })
        .description(description)
        .metadata(metadata(id)),
    );
    register_describer::<Routed<T>>(iii, deps, id);
}

/// The metadata by which a gate finds the describer of `id`.
pub fn metadata(id: &str) -> Value {
    json!({ "approval_describe": describer(id) })
}

fn describer(id: &str) -> String {
    format!("{id}::describe")
}

pub fn register_describer<R: Request>(iii: &Arc<IIIClient>, deps: &Arc<Deps>, id: &'static str) {
    let deps = deps.clone();
    iii.register_function(
        describer(id),
        RegisterFunction::new_async(move |held: Held| {
            let deps = deps.clone();
            async move { Ok::<_, Error>(describe::<R>(&deps, id, held).await) }
        })
        .description(format!(
            "Describes a call of {id} in one line, for the person who approves it. Changes nothing in Slack."
        ))
        .metadata(json!({ "internal": true, "read_only": true })),
    );
}
