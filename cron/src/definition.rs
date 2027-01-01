//! A saved schedule: what a person, or an agent, asked for.

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cadence::Cadence;
use crate::on_tick::codes::INVALID_CRON_EXPRESSION;
use crate::schedules::codes::INVALID_TIMEZONE;
use crate::webhook::{Settings, Webhook};
use crate::zone;

/// How long a run may take when nothing says otherwise.
const DEFAULT_TIMEOUT_MS: u64 = 10 * 60 * 1000;
/// An agent's turn takes longer than a function.
const DEFAULT_AGENT_TIMEOUT_MS: u64 = 60 * 60 * 1000;
const MAX_TIMEOUT_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_NAME: usize = 120;
/// State writes every schedule each time one changes.
const MAX_BYTES: usize = 64 * 1024;

/// A schedule cannot change what runs or reset a chat as its target, nor hand
/// itself a signed request.
const NOT_TARGETS: [&str; 6] = [
    crate::webhook::RECEIVE,
    "cron::schedules::create",
    "cron::schedules::update",
    "cron::schedules::resume",
    "cron::schedules::run",
    "harness::schedules::start_fresh",
];

pub mod codes {
    /// The target is one a schedule may not have.
    pub const INVALID_TARGET: &str = "INVALID_TARGET";
    /// Another field is missing, too long or out of range.
    pub const INVALID_SCHEDULE: &str = "INVALID_SCHEDULE";
    /// Its expression has no fire to come.
    pub const NO_FUTURE_FIRE: &str = "NO_FUTURE_FIRE";
    /// An agent's call came from a harness that does not check schedules.
    pub const HARNESS_OUTDATED: &str = "HARNESS_OUTDATED";
}

/// Why a schedule is refused: a code and a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

fn refuse<T>(code: &'static str, message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code,
        message: message.into(),
    })
}

/// Tells a `null` from a missing field.
pub(crate) fn sent<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// What each run does.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Work {
    /// Sends a message to an agent.
    Agent { agent: AgentWork },
    /// Calls a function and waits for its answer.
    Function(FunctionWork),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FunctionWork {
    pub function_id: String,
    /// The engine namespace of the function, when it is not this worker's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// What the function is called with. Default `{}`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub input: Value,
}

impl FunctionWork {
    fn check(&self, path: &str) -> Result<(), Refusal> {
        let function_id = self.function_id.trim();
        if function_id.is_empty() || function_id != self.function_id {
            return refuse(
                codes::INVALID_TARGET,
                format!("{path}.function_id must name the function to call"),
            );
        }
        if let Some(named) = NOT_TARGETS
            .iter()
            .find(|named| is_named(function_id, named))
        {
            return refuse(
                codes::INVALID_TARGET,
                format!("a schedule cannot call {named}: call it yourself"),
            );
        }
        Ok(())
    }
}

/// By its fields, so that what is wrong in one is what the error says.
impl<'de> Deserialize<'de> for Work {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Agent {
            agent: AgentWork,
        }
        let fields = Value::deserialize(deserializer)?;
        let work = if fields.get("agent").is_some() {
            Agent::deserialize(fields).map(|Agent { agent }| Self::Agent { agent })
        } else {
            FunctionWork::deserialize(fields).map(Self::Function)
        };
        work.map_err(|error| serde::de::Error::custom(format!("target: {error}")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentWork {
    pub prompt: String,
    /// The chat that gets the prompt. Without one, the schedule has a chat of
    /// its own, made when the first prompt is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The agent profile of a new chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The model. A new chat needs one, or a profile that names it. One in
    /// another harness starts on that harness's default without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What runs a new chat: an id of `harness::harnesses::list`, such as
    /// `claude-code`. Default `iii`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// Where each run goes, for a schedule that names no chat.
    #[serde(
        default,
        deserialize_with = "provided",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "EachRun")]
    pub each_run: Option<EachRun>,
    /// Whether a run that finds nothing is to be left alone: its agent is told
    /// how to say so, and the run is `quiet`. Not in a chat somebody chose.
    #[serde(
        default,
        deserialize_with = "provided",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "bool")]
    pub quiet: Option<bool>,
    /// Before a scheduled run, ask this function whether to start the agent.
    /// true, { "run": true }, { "decision": "allow" } or { "context": "..." } starts it.
    /// false, { "run": false } or { "decision": "skip" } means nothing to do. Any
    /// other answer, null included, fails the run, as a failed check does.
    /// An update that omits this keeps the existing check. Null removes it.
    #[serde(
        default,
        deserialize_with = "sent",
        skip_serializing_if = "Option::is_none"
    )]
    pub only_if: Option<Option<Box<FunctionWork>>>,
}

/// Where each run of a schedule goes that starts an agent and names no chat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EachRun {
    /// On in the schedule's own chat: its agent knows what it said before.
    #[default]
    SameChat,
    /// In the same chat, with no conversation from the runs before.
    FreshSession,
    /// In a new chat: its agent knows nothing of the runs before.
    NewChat,
}

// An explicit default resets a setting. Null is still invalid.
fn provided<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The harness worker's own loop, which runs a chat that names no other.
const III: &str = "iii";

impl AgentWork {
    pub fn check_function(&self) -> Option<&FunctionWork> {
        self.only_if.as_ref().and_then(Option::as_deref)
    }

    fn omit_default_harness(&mut self) {
        // With a chosen chat any explicit harness must still be refused.
        if self.session_id.is_none() && self.harness.as_deref() == Some(III) {
            self.harness = None;
        }
    }

    /// The harness of its new chat, when that is not iii's own.
    pub fn other_harness(&self) -> Option<&str> {
        self.harness.as_deref().filter(|harness| *harness != III)
    }
}

/// Whether `harness` can be a harness's id: a worker's name.
fn is_harness_id(harness: &str) -> bool {
    harness.len() <= 64
        && harness.starts_with(|c: char| c.is_ascii_lowercase())
        && harness
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// What to do about fires that passed while nothing could run them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Missed {
    /// Nothing: the history says how many there were.
    #[default]
    Skip,
    /// Run once on return, however many there were.
    RunOnce,
}

/// What to do about a fire while a run is still in progress, or its agent still
/// at it in the schedule's own chat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Overlap {
    /// Nothing: the history says it was skipped.
    #[default]
    Skip,
    /// It waits for its turn.
    Queue,
}

/// Who checks what the schedule may call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "via", rename_all = "snake_case")]
pub enum Authority {
    /// An agent chose the target: the harness checks each fire against
    /// `grant`.
    Harness {
        grant: String,
        /// The agent's chat. From the stamp on its call, whatever the
        /// request says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },
}

impl Authority {
    pub fn grant(&self) -> &str {
        let Self::Harness { grant, .. } = self;
        grant
    }

    pub fn session_id(&self) -> Option<&str> {
        let Self::Harness { session_id, .. } = self;
        session_id.as_deref()
    }

    /// The same one, of the agent in `session`.
    pub fn of_session(self, session: Option<String>) -> Self {
        let Self::Harness { grant, .. } = self;
        Self::Harness {
            grant,
            session_id: session,
        }
    }
}

/// A schedule as it is stored. Unknown fields are a newer worker's: such a
/// record does not run ([`Definition::stored`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub id: String,
    pub name: String,
    pub revision: u64,
    pub expression: String,
    pub timezone: String,
    pub target: Work,
    pub enabled: bool,
    pub missed: Missed,
    pub overlap: Overlap,
    pub timeout_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fires: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<Authority>,
    pub created_by: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Since when its fires count: when it was made, resumed, or last given
    /// other times. Nothing before it was missed.
    pub armed_at: i64,
    /// Since when its owner has it, when another had it before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_since: Option<i64>,
    /// The revision that gave it the expression and the timezone it has.
    #[serde(default)]
    pub times_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
}

/// The fields of a schedule as they are asked for, for a new one or over one
/// that exists.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub webhook: Option<Option<Settings>>,
    pub name: Option<String>,
    pub expression: Option<String>,
    pub timezone: Option<String>,
    pub target: Option<Work>,
    pub enabled: Option<bool>,
    pub missed: Option<Missed>,
    pub overlap: Option<Overlap>,
    pub timeout_ms: Option<u64>,
    /// `Some(None)` takes the limit away.
    pub max_fires: Option<Option<u64>>,
    pub expires_at: Option<Option<i64>>,
    /// `None` says nothing about it, `Some(None)` drops the one it has.
    pub authority: Option<Option<Authority>>,
}

impl Definition {
    /// A new schedule, checked.
    pub fn new(
        id: String,
        wanted: Wanted,
        created_by: String,
        now: DateTime<Utc>,
    ) -> Result<Self, Refusal> {
        let definition = Self::draft(id, wanted, created_by, now)?;
        definition.check_future(0, now)?;
        Ok(definition)
    }

    /// [`Self::new`], also of one whose times have all passed.
    pub fn draft(
        id: String,
        wanted: Wanted,
        created_by: String,
        now: DateTime<Utc>,
    ) -> Result<Self, Refusal> {
        let (Some(name), Some(expression), Some(target)) =
            (wanted.name, wanted.expression, wanted.target)
        else {
            return refuse(
                codes::INVALID_SCHEDULE,
                "a schedule needs a name, an expression or at, and a target",
            );
        };
        let default_timeout = match target {
            Work::Agent { .. } => DEFAULT_AGENT_TIMEOUT_MS,
            Work::Function(_) => DEFAULT_TIMEOUT_MS,
        };
        let now_ms = now.timestamp_millis();
        let mut definition = Self {
            id,
            name,
            revision: 1,
            expression,
            timezone: wanted.timezone.unwrap_or_else(|| "UTC".to_string()),
            target,
            enabled: wanted.enabled.unwrap_or(true),
            missed: wanted.missed.unwrap_or_default(),
            overlap: wanted.overlap.unwrap_or_default(),
            timeout_ms: wanted.timeout_ms.unwrap_or(default_timeout),
            max_fires: wanted.max_fires.flatten(),
            expires_at: wanted.expires_at.flatten(),
            authority: wanted.authority.flatten(),
            created_by,
            created_at: now_ms,
            updated_at: now_ms,
            armed_at: now_ms,
            owned_since: None,
            times_revision: 1,
            webhook: wanted.webhook.flatten().map(Webhook::new),
        };
        definition.tidy();
        definition.check()?;
        Ok(definition)
    }

    /// The agent's chat that chose what it calls, as far as it is known.
    /// `None` for a person's.
    fn owner(&self) -> Option<Option<&str>> {
        self.authority.as_ref().map(Authority::session_id)
    }

    /// Whether `other` was asked for as this one was, whoever checks it: the
    /// same request, made twice.
    pub fn asks_as(&self, other: &Self) -> bool {
        let Self {
            id,
            name,
            revision: _,
            expression,
            timezone,
            target,
            enabled,
            missed,
            overlap,
            timeout_ms,
            max_fires,
            expires_at,
            authority: _,
            created_by: _,
            created_at: _,
            updated_at: _,
            armed_at: _,
            owned_since: _,
            times_revision: _,
            webhook,
        } = self;
        webhook.as_ref().map(|w| &w.settings) == other.webhook.as_ref().map(|w| &w.settings)
            && *id == other.id
            && *name == other.name
            && *expression == other.expression
            && *timezone == other.timezone
            && *target == other.target
            && *enabled == other.enabled
            && *missed == other.missed
            && *overlap == other.overlap
            && *timeout_ms == other.timeout_ms
            && *max_fires == other.max_fires
            && *expires_at == other.expires_at
            && self.owner() == other.owner()
    }

    /// Armed `now`, when it was after `latest`: the clock that wrote it was
    /// ahead, and its fires are still to come.
    pub fn put_right(&self, now: i64, latest: i64) -> Option<Self> {
        (self.armed_at > latest).then(|| Self {
            armed_at: now,
            ..self.clone()
        })
    }

    /// Whether its limits ended it, once `fired` of its fires ran.
    pub fn is_over(&self, fired: u64, now: i64) -> bool {
        self.max_fires.is_some_and(|max| fired >= max) || self.is_past_its_end(now)
    }

    pub fn is_past_its_end(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|expires| expires <= now)
    }

    /// The schedule of a stored record, checked as a new one is: this worker
    /// may not be who wrote it. The error says why it cannot run.
    pub fn stored(id: &str, record: &Value) -> Result<Self, String> {
        let mut definition = Self::deserialize(record).map_err(|error| error.to_string())?;
        if definition.id != id {
            return Err(format!("it is kept as '{id}' and says '{}'", definition.id));
        }
        definition.check().map_err(|refusal| refusal.message)?;
        // Older records can name iii explicitly. Compare targets as we save them.
        if let Work::Agent { agent } = &mut definition.target {
            agent.omit_default_harness();
        }
        Ok(definition)
    }

    /// The schedule with `wanted` over it and the next revision.
    ///
    /// Its authority follows its target: whoever chooses what it calls is
    /// who its fires answer for. A change to anything else keeps the
    /// authority it has, so an agent that only moves the hour does not free
    /// its schedule from the check, and one that resumes a person's does not
    /// take it.
    ///
    /// Its fires count anew from a change of its times, a resume, and an end
    /// put off after it came: nothing was missed before.
    fn with(&self, wanted: Wanted, fired: u64, now: DateTime<Utc>) -> Self {
        let mut next = Self {
            name: wanted.name.unwrap_or_else(|| self.name.clone()),
            revision: self.revision + 1,
            expression: wanted.expression.unwrap_or_else(|| self.expression.clone()),
            timezone: wanted.timezone.unwrap_or_else(|| self.timezone.clone()),
            target: wanted.target.unwrap_or_else(|| self.target.clone()),
            enabled: wanted.enabled.unwrap_or(self.enabled),
            missed: wanted.missed.unwrap_or(self.missed),
            overlap: wanted.overlap.unwrap_or(self.overlap),
            timeout_ms: wanted.timeout_ms.unwrap_or(self.timeout_ms),
            max_fires: wanted.max_fires.unwrap_or(self.max_fires),
            expires_at: wanted.expires_at.unwrap_or(self.expires_at),
            updated_at: now.timestamp_millis(),
            ..self.clone()
        };
        // Older editors send the whole agent without the newer settings.
        if let (Work::Agent { agent: old }, Work::Agent { agent }) =
            (&self.target, &mut next.target)
        {
            if agent.only_if.is_none() {
                agent.only_if.clone_from(&old.only_if);
            }
            if agent.session_id.is_none() {
                if agent.harness.is_none() {
                    agent.harness.clone_from(&old.harness);
                }
                agent.each_run = agent.each_run.or(old.each_run);
                agent.quiet = agent.quiet.or(old.quiet);
            }
        }
        if let Some(settings) = wanted.webhook {
            next.webhook = settings.map(|mut settings| match &self.webhook {
                Some(old) => {
                    if settings.generation.is_none() {
                        settings.generation = old.settings.generation.clone();
                    }
                    Webhook {
                        settings,
                        endpoint: old.endpoint.clone(),
                    }
                }
                None => Webhook::new(settings),
            });
        }
        next.tidy();
        next.authority = match wanted.authority {
            Some(None) => None,
            _ if next.target == self.target => self.authority.clone(),
            sent => sent.flatten(),
        };
        if next.expression != self.expression || next.timezone != self.timezone {
            next.times_revision = next.revision;
        }
        let at = next.updated_at;
        if self.counts_anew(&next, fired) {
            next.armed_at = at;
        }
        if self.owner() != next.owner() {
            next.owned_since = Some(at);
        }
        next
    }

    /// Whether the fires of `next`, made from this one, count from its change.
    fn counts_anew(&self, next: &Self, fired: u64) -> bool {
        let at = next.updated_at;
        let other_times = next.times_revision != self.times_revision;
        let goes_on = self.is_over(fired, at) && !next.is_over(fired, at);
        other_times || goes_on || (next.enabled && !self.enabled)
    }

    /// The schedule, of which `fired` fires ran, with `wanted` over it,
    /// checked.
    pub fn changed(&self, wanted: Wanted, fired: u64, now: DateTime<Utc>) -> Result<Self, Refusal> {
        let next = self.with(wanted, fired, now);
        next.check()?;
        // One that is over may still be renamed.
        if self.counts_anew(&next, fired) {
            next.check_future(fired, now)?;
        } else if (next.max_fires, next.expires_at) != (self.max_fires, self.expires_at) {
            next.check_limits(fired, now)?;
        }
        Ok(next)
    }

    /// The schedule, paused: also when it has no fire to come.
    pub fn paused(&self, now: DateTime<Utc>) -> Self {
        let off = Wanted {
            enabled: Some(false),
            ..Wanted::default()
        };
        self.with(off, 0, now)
    }

    fn tidy(&mut self) {
        // Keep the stored form and target comparisons free of explicit defaults.
        if let Work::Agent { agent } = &mut self.target {
            agent.omit_default_harness();
            agent.each_run = agent.each_run.filter(|each| *each != EachRun::SameChat);
            agent.quiet = agent.quiet.filter(|quiet| *quiet);
        }
        self.name = self.name.trim().to_string();
        self.expression = self.expression.trim().to_string();
        let function = match &mut self.target {
            Work::Function(target) => Some(target),
            Work::Agent { agent } => {
                // An explicit null has done its job. Do not store it.
                if matches!(agent.only_if, Some(None)) {
                    agent.only_if = None;
                }
                agent.only_if.as_mut().and_then(Option::as_deref_mut)
            }
        };
        if let Some(target) = function {
            if target.input.is_null() {
                target.input = json!({});
            }
            target.namespace = target
                .namespace
                .take()
                .filter(|namespace| !namespace.trim().is_empty());
        }
    }

    /// Refuses one with no fire to come, of which `fired` ran.
    pub fn check_future(&self, fired: u64, now: DateTime<Utc>) -> Result<(), Refusal> {
        let cadence = self.cadence()?;
        if cadence.next(now).is_none() {
            let expression = &self.expression;
            let why = match cadence.next(DateTime::UNIX_EPOCH) {
                Some(_) => format!("every time of cron expression '{expression}' has passed"),
                None => format!("cron expression '{expression}' has no future fire"),
            };
            return refuse(codes::NO_FUTURE_FIRE, why);
        }
        self.check_limits(fired, now)
    }

    /// Refuses limits that end it before the only time it has left: it would be
    /// saved and do nothing at all.
    fn check_limits(&self, fired: u64, now: DateTime<Utc>) -> Result<(), Refusal> {
        let cadence = self.cadence()?;
        let Some(next) = cadence.next(now) else {
            return Ok(());
        };
        if cadence.next(next).is_none() && self.is_over(fired, next.timestamp_millis()) {
            return refuse(
                codes::INVALID_SCHEDULE,
                "its limits end it before the one time it has left: send a later expires_at or \
                 more max_fires with it, or null for none",
            );
        }
        Ok(())
    }

    fn check(&self) -> Result<(), Refusal> {
        if self.name.is_empty() || self.name.chars().count() > MAX_NAME {
            return refuse(
                codes::INVALID_SCHEDULE,
                format!("the name must have 1 to {MAX_NAME} characters"),
            );
        }
        self.cadence()?;
        self.check_target()?;
        if let Some(hook) = &self.webhook {
            hook.check(self)?;
        }
        if self.timeout_ms < 1000 || self.timeout_ms > MAX_TIMEOUT_MS {
            return refuse(
                codes::INVALID_SCHEDULE,
                "timeout_ms must be from 1000 (a second) to 86400000 (a day)",
            );
        }
        if self.max_fires == Some(0) {
            return refuse(codes::INVALID_SCHEDULE, "max_fires must be at least 1");
        }
        let bytes = serde_json::to_vec(self).map_or(usize::MAX, |bytes| bytes.len());
        if bytes > MAX_BYTES {
            return refuse(
                codes::INVALID_SCHEDULE,
                "the schedule is too large: keep its input under 64 KB, and a larger one in \
                 storage or State",
            );
        }
        Ok(())
    }

    fn check_target(&self) -> Result<(), Refusal> {
        match &self.target {
            Work::Function(target) => target.check("target")?,
            Work::Agent { agent } => {
                if self.authority.is_some() {
                    return refuse(
                        codes::INVALID_TARGET,
                        "only a person's schedule starts an agent: an agent's calls a function",
                    );
                }
                if let Some(check) = agent.check_function() {
                    check.check("target.agent.only_if")?;
                }
                if agent.prompt.trim().is_empty() {
                    return refuse(
                        codes::INVALID_TARGET,
                        "target.agent.prompt must say what the agent should do",
                    );
                }
                if let Some(harness) = &agent.harness {
                    if !is_harness_id(harness) {
                        return refuse(
                            codes::INVALID_TARGET,
                            "target.agent.harness must be an id of harness::harnesses::list",
                        );
                    }
                    if agent.session_id.is_some() {
                        return refuse(
                            codes::INVALID_TARGET,
                            "a chat that is there has its harness: leave out target.agent.harness, \
                             or target.agent.session_id for a new chat",
                        );
                    }
                }
                if agent.each_run == Some(EachRun::FreshSession) {
                    if agent.session_id.is_some() {
                        return refuse(
                            codes::INVALID_TARGET,
                            "fresh_session needs the schedule's own chat. Leave out target.agent.session_id or choose same_chat.",
                        );
                    }
                    if agent.prompt.trim_start().starts_with('/') {
                        return refuse(
                            codes::INVALID_TARGET,
                            "fresh_session needs a prompt. Say what the agent should do instead of a slash command.",
                        );
                    }
                }
                if agent.session_id.is_some() && agent.each_run == Some(EachRun::NewChat) {
                    return refuse(
                        codes::INVALID_TARGET,
                        "each run goes to the chat target.agent.session_id names, or to a new one \
                         (target.agent.each_run): leave one of them out",
                    );
                }
                if agent.session_id.is_some() && agent.quiet.unwrap_or_default() {
                    return refuse(
                        codes::INVALID_TARGET,
                        "target.agent.quiet is for a chat of the schedule's own: in one somebody \
                         chose, the last answer may be to another message",
                    );
                }
                if agent.quiet.unwrap_or_default() && agent.prompt.trim_start().starts_with('/') {
                    return refuse(
                        codes::INVALID_TARGET,
                        "target.agent.quiet has the agent told how to say that it found nothing, \
                         and a prompt that starts with / is a command, sent as it is",
                    );
                }
                if agent.other_harness().is_some() && agent.profile.is_some() {
                    return refuse(
                        codes::INVALID_TARGET,
                        "target.agent.profile is for iii's own agent: another harness has no profiles",
                    );
                }
                if agent.session_id.is_none()
                    && agent.model.is_none()
                    && agent.profile.is_none()
                    && agent.other_harness().is_none()
                {
                    return refuse(
                        codes::INVALID_TARGET,
                        "a new chat needs target.agent.model, or a profile that names one",
                    );
                }
            }
        }
        Ok(())
    }

    /// When it fires.
    pub fn cadence(&self) -> Result<Cadence, Refusal> {
        let Some(tz) = zone::parse(&self.timezone) else {
            return refuse(
                INVALID_TIMEZONE,
                format!(
                    "'{}' is not an IANA timezone name, such as America/Sao_Paulo",
                    self.timezone
                ),
            );
        };
        Cadence::parse(&self.expression, tz)
            .or_else(|error| refuse(INVALID_CRON_EXPRESSION, error.to_string()))
    }

    pub fn timezone(&self) -> Tz {
        zone::parse(&self.timezone).unwrap_or(Tz::UTC)
    }
}

/// Whether `function_id` is `named`, or it under a machine's prefix
/// (`laptop::cron::schedules::run`).
fn is_named(function_id: &str, named: &str) -> bool {
    function_id
        .strip_suffix(named)
        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with("::"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cadence::tests::utc;

    fn now() -> DateTime<Utc> {
        utc(2026, 12, 20, 14, 26, 48)
    }

    fn function(input: Value) -> Work {
        Work::Function(FunctionWork {
            function_id: "acme::sync".to_string(),
            namespace: None,
            input,
        })
    }

    fn wanted() -> Wanted {
        Wanted {
            name: Some("  Sync the orders ".to_string()),
            expression: Some(" 0 0 9 * * Mon-Fri ".to_string()),
            target: Some(function(Value::Null)),
            ..Wanted::default()
        }
    }

    fn made(wanted: Wanted) -> Result<Definition, Refusal> {
        Definition::new("s1".to_string(), wanted, "Acme".to_string(), now())
    }

    fn code(refused: Result<Definition, Refusal>) -> &'static str {
        refused.expect_err("a refusal").code
    }

    #[test]
    fn older_editors_keep_harness_each_run_and_quiet_until_explicitly_reset() {
        let target = |agent: Value| json!({"agent": agent});
        let edit = |agent| {
            crate::manage::update_request(json!({"id": "s1", "target": target(agent)}))
                .unwrap()
                .wanted(None)
                .unwrap()
        };
        let new = |agent| {
            made(Wanted {
                target: edit(agent).target,
                ..wanted()
            })
            .unwrap()
        };
        let plain = json!({"prompt": "Look", "model": "m"});
        let defaults = new(plain.clone());
        assert_eq!(json!(defaults.target), target(plain.clone()));
        let saved = new(json!({
            "prompt": "Before", "harness": "claude-code", "each_run": "new_chat", "quiet": true
        }));
        let profile = json!({"prompt": "Look", "profile": "ops"});
        assert_eq!(
            code(saved.changed(edit(profile), 0, now())),
            codes::INVALID_TARGET
        );
        // The model is passed on as given, even one from iii's list.
        let model = json!({"prompt": "Look", "model": "acme::small"});
        let next = saved.changed(edit(model), 0, now()).unwrap();
        assert_eq!(json!(next.target)["agent"]["model"], "acme::small");
        assert_eq!(json!(next.target)["agent"]["harness"], "claude-code");
        let reset = json!({"prompt": "Look", "model": "m", "harness": "iii"});
        let next = saved.changed(edit(reset.clone()), 0, now()).unwrap();
        assert_eq!(
            json!(next.target),
            target(json!({
                "prompt": "Look", "model": "m", "each_run": "new_chat", "quiet": true
            }))
        );
        let mut old = json!(defaults);
        old["target"] = target(reset);
        let read = Definition::stored("s1", &old).unwrap();
        assert_eq!(read.target, defaults.target);
        assert!(read.asks_as(&defaults));
        for (reset_chat, reset_quiet) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut agent = plain.clone();
            let mut expected = plain.clone();
            expected["harness"] = json!("claude-code");
            if reset_chat {
                agent["each_run"] = json!("same_chat");
            } else {
                expected["each_run"] = json!("new_chat");
            }
            if reset_quiet {
                agent["quiet"] = json!(false);
            } else {
                expected["quiet"] = json!(true);
            }
            let next = saved.changed(edit(agent), 0, now()).unwrap();
            assert_eq!(json!(next.target), target(expected));
            assert_eq!(
                Definition::stored("s1", &json!(next)).unwrap().target,
                next.target
            );
        }
        let chosen = json!({"prompt": "Look", "session_id": "chat"});
        let next = saved.changed(edit(chosen.clone()), 0, now()).unwrap();
        assert_eq!(json!(next.target), target(chosen));
        let function = saved.changed(wanted(), 0, now()).unwrap();
        assert_eq!(
            function.changed(edit(plain), 0, now()).unwrap().target,
            defaults.target
        );
        for field in ["each_run", "quiet"] {
            assert!(
                serde_json::from_value::<Work>(target(json!({"prompt": "Look", (field): null})))
                    .is_err()
            );
        }
    }

    #[test]
    fn a_new_one_is_tidied_and_given_its_defaults() {
        let definition = made(wanted()).unwrap();
        assert_eq!(
            serde_json::to_value(&definition).unwrap(),
            json!({
                "id": "s1",
                "name": "Sync the orders",
                "revision": 1,
                "expression": "0 0 9 * * Mon-Fri",
                "timezone": "UTC",
                "target": { "function_id": "acme::sync", "input": {} },
                "enabled": true,
                "missed": "skip",
                "overlap": "skip",
                "timeout_ms": 600_000,
                "created_by": "Acme",
                "created_at": now().timestamp_millis(),
                "updated_at": now().timestamp_millis(),
                "armed_at": now().timestamp_millis(),
                "times_revision": 1,
            })
        );
        let read: Definition =
            serde_json::from_value(serde_json::to_value(&definition).unwrap()).unwrap();
        assert_eq!(read, definition);
    }

    #[test]
    fn a_target_says_what_is_wrong_with_it() {
        let work = |target: Value| serde_json::from_value::<Work>(target);
        let agent = work(json!({ "agent": { "prompt": "Look at the failed runs" } })).unwrap();
        assert!(matches!(agent, Work::Agent { .. }));
        for (target, why) in [
            (json!({ "agent": { "promt": "x" } }), "promt"),
            (json!({ "agent": { "prompt": "x" }, "input": {} }), "input"),
            (json!({ "input": {} }), "function_id"),
            (json!({ "function_id": "a", "payload": {} }), "payload"),
            (json!("acme::sync"), "target"),
        ] {
            let error = work(target).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn what_cannot_run_is_refused() {
        let with = |change: fn(&mut Wanted)| {
            let mut wanted = wanted();
            change(&mut wanted);
            made(wanted)
        };
        type Change = fn(&mut Wanted);
        let refusals: [(Change, &str); 12] = [
            (|w| w.name = Some("  ".into()), "INVALID_SCHEDULE"),
            (|w| w.name = Some("x".repeat(121)), "INVALID_SCHEDULE"),
            (|w| w.name = None, "INVALID_SCHEDULE"),
            (
                |w| w.expression = Some("0 9 * * *".into()),
                "INVALID_CRON_EXPRESSION",
            ),
            (
                |w| w.expression = Some("0 0 0 1 1 * 2025".into()),
                "NO_FUTURE_FIRE",
            ),
            (
                |w| w.timezone = Some("Mars/Olympus".into()),
                "INVALID_TIMEZONE",
            ),
            (|w| w.timeout_ms = Some(999), "INVALID_SCHEDULE"),
            (|w| w.timeout_ms = Some(86_400_001), "INVALID_SCHEDULE"),
            (|w| w.max_fires = Some(Some(0)), "INVALID_SCHEDULE"),
            (
                |w| w.target = Some(function(json!("x".repeat(70_000)))),
                "INVALID_SCHEDULE",
            ),
            (
                |w| {
                    w.target = Some(Work::Function(FunctionWork {
                        function_id: " acme::sync".into(),
                        namespace: None,
                        input: Value::Null,
                    }));
                },
                "INVALID_TARGET",
            ),
            (
                |w| {
                    w.target = Some(Work::Agent {
                        agent: AgentWork {
                            prompt: "Look at the failed runs".into(),
                            session_id: None,
                            profile: None,
                            model: None,
                            harness: None,
                            each_run: None,
                            quiet: None,
                            only_if: None,
                        },
                    });
                },
                "INVALID_TARGET",
            ),
        ];
        for (at, (change, expected)) in refusals.into_iter().enumerate() {
            assert_eq!(code(with(change)), expected, "refusal {at}");
        }
    }

    #[test]
    fn a_schedule_cannot_make_change_or_run_another() {
        let calling = |function_id: String| {
            made(Wanted {
                target: Some(Work::Function(FunctionWork {
                    function_id,
                    namespace: Some("elsewhere".to_string()),
                    input: Value::Null,
                })),
                ..wanted()
            })
        };
        for id in [
            "cron::schedules::create",
            "cron::schedules::update",
            "cron::schedules::resume",
            "cron::schedules::run",
            "harness::schedules::start_fresh",
        ] {
            assert_eq!(code(calling(id.into())), "INVALID_TARGET");
            assert_eq!(code(calling(format!("laptop::{id}"))), "INVALID_TARGET");
            assert!(
                calling(format!("my{id}")).is_ok(),
                "another function's name"
            );
        }
        assert!(calling("cron::schedules::pause".to_string()).is_ok());
    }

    #[test]
    fn only_if_is_a_function_target_of_a_persons_agent_schedule() {
        let with = |id: &str, authority| {
            let agent = json!({
                "prompt": "Look", "model": "m", "only_if": { "function_id": id, "namespace": " " }
            });
            made(Wanted {
                target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
                authority: Some(authority),
                ..wanted()
            })
        };
        let saved = with("acme::pending", None).unwrap();
        assert_eq!(
            json!(saved.target)["agent"]["only_if"],
            json!({ "function_id": "acme::pending", "input": {} })
        );
        for id in [
            "",
            " acme::pending",
            "cron::schedules::create",
            "other::cron::schedules::run",
            "other::harness::schedules::start_fresh",
        ] {
            assert_eq!(code(with(id, None)), "INVALID_TARGET");
        }
        let grant = Authority::Harness {
            grant: "g".into(),
            session_id: None,
        };
        assert_eq!(
            code(with("acme::pending", Some(grant.clone()))),
            "INVALID_TARGET"
        );
        let change = Wanted {
            target: Some(with("acme::other", None).unwrap().target),
            authority: Some(Some(grant)),
            ..Wanted::default()
        };
        assert_eq!(code(saved.changed(change, 0, now())), "INVALID_TARGET");
        for invalid in [
            json!({ "function_id": "acme::sync", "only_if": { "function_id": "acme::pending" } }),
            json!({ "agent": { "prompt": "Look", "only_if": { "command": "look" } } }),
        ] {
            assert!(serde_json::from_value::<Work>(invalid).is_err());
        }
    }

    #[test]
    fn older_editors_keep_fresh_sessions_until_reset_or_a_chat_is_chosen() {
        let edit = |agent: Value| Wanted {
            target: Some(serde_json::from_value(json!({"agent": agent})).unwrap()),
            ..wanted()
        };
        let fresh = made(edit(
            json!({"prompt": "Before", "model": "m", "each_run": "fresh_session"}),
        ))
        .unwrap();
        let changed =
            |agent| json!(fresh.changed(edit(agent), 0, now()).unwrap().target)["agent"].clone();
        let plain = json!({"prompt": "After", "model": "m"});
        assert_eq!(changed(plain.clone())["each_run"], "fresh_session");
        assert_eq!(
            changed(json!({"prompt": "After", "model": "m", "each_run": "same_chat"})),
            plain
        );
        let chosen = json!({"prompt": "After", "session_id": "main"});
        assert_eq!(changed(chosen.clone()), chosen);
    }

    #[test]
    fn older_editors_keep_only_if_until_it_is_explicitly_removed() {
        let check = json!({ "function_id": "acme::pending", "namespace": "shop", "input": { "id": 9007199254740993_u64 } });
        let target = json!({ "agent": { "prompt": "Look", "model": "m", "only_if": check } });
        let saved = made(Wanted {
            target: Some(serde_json::from_value(target).unwrap()),
            ..wanted()
        })
        .unwrap();
        let rename = crate::manage::update_request(json!({ "id": "s1", "name": "New" })).unwrap();
        let renamed = saved
            .changed(rename.wanted(None).unwrap(), 0, now())
            .unwrap();
        assert_eq!(json!(renamed.target)["agent"]["only_if"], check);
        let update = |from: &Definition, target: Value| {
            let request =
                crate::manage::update_request(json!({ "id": "s1", "target": target })).unwrap();
            from.changed(request.wanted(None).unwrap(), 0, now())
                .unwrap()
        };
        // The old page chose a chat. The old app sent a new prompt and model.
        for agent in [
            json!({ "prompt": "Again", "session_id": "main" }),
            json!({ "prompt": "Again", "model": "other", "each_run": "new_chat", "quiet": true }),
        ] {
            let edited = update(&saved, json!({ "agent": agent }));
            let mut expected = agent;
            expected["only_if"] = check.clone();
            assert_eq!(json!(edited.target)["agent"], expected);
        }
        let plain = json!({ "agent": { "prompt": "Look", "model": "m" } });
        let mut remove = plain.clone();
        remove["agent"]["only_if"] = Value::Null;
        assert_eq!(json!(update(&saved, remove).target), plain);
        let function = update(&saved, json!({ "function_id": "acme::sync" }));
        assert_eq!(json!(update(&function, plain.clone()).target), plain);
        let replace = json!({ "agent": { "prompt": "Look", "model": "m",
            "only_if": { "function_id": "acme::other", "input": {} } } });
        assert_eq!(json!(update(&saved, replace.clone()).target), replace);
    }

    #[test]
    fn a_new_chat_can_run_in_another_harness() {
        let target = |agent: Value| {
            serde_json::from_value(json!({ "agent": agent }))
                .map(|target| {
                    code(made(Wanted {
                        target: Some(target),
                        ..wanted()
                    }))
                })
                .unwrap()
        };
        let made_with = |agent: Value| {
            made(Wanted {
                target: Some(serde_json::from_value(json!({ "agent": agent })).unwrap()),
                ..wanted()
            })
            .is_ok()
        };
        // Its default model, or one of its own.
        assert!(made_with(
            json!({ "prompt": "Look", "harness": "claude-code" })
        ));
        assert!(made_with(
            json!({ "prompt": "Look", "harness": "acp-codex", "model": "m" })
        ));
        // iii's own agent still needs a model.
        assert!(made_with(
            json!({ "prompt": "Look", "harness": "iii", "profile": "ops" })
        ));
        for refused in [
            json!({ "prompt": "Look", "harness": "iii" }),
            json!({ "prompt": "Look", "harness": "" }),
            json!({ "prompt": "Look", "harness": "Claude Code" }),
            json!({ "prompt": "Look", "harness": "claude-code", "profile": "ops" }),
            json!({ "prompt": "Look", "harness": "claude-code", "session_id": "chat-7" }),
            json!({ "prompt": "Look", "harness": "iii", "session_id": "chat-7" }),
            json!({ "prompt": "Look", "each_run": "new_chat", "session_id": "chat-7" }),
            json!({ "prompt": "Look", "each_run": "fresh_session", "session_id": "chat-7" }),
            json!({ "prompt": " /Clear ", "each_run": "fresh_session", "model": "m" }),
            json!({ "prompt": "/run this", "each_run": "fresh_session", "model": "m" }),
            json!({ "prompt": "Look", "quiet": true, "session_id": "chat-7" }),
            json!({ "prompt": " /compact", "quiet": true, "model": "m" }),
        ] {
            assert_eq!(target(refused.clone()), "INVALID_TARGET", "{refused}");
        }
    }

    #[test]
    fn only_a_persons_schedule_starts_an_agent() {
        let by = |authority: Option<Authority>| {
            made(Wanted {
                target: Some(Work::Agent {
                    agent: AgentWork {
                        prompt: "Look at the failed runs".to_string(),
                        session_id: None,
                        profile: None,
                        model: Some("acme/small".to_string()),
                        harness: None,
                        each_run: None,
                        quiet: None,
                        only_if: None,
                    },
                }),
                authority: Some(authority),
                ..wanted()
            })
        };
        assert_eq!(by(None).unwrap().timeout_ms, 3_600_000);
        let grant = Authority::Harness {
            grant: "g".to_string(),
            session_id: None,
        };
        assert_eq!(code(by(Some(grant))), "INVALID_TARGET");
    }

    #[test]
    fn its_fires_count_from_when_it_was_made_resumed_or_given_other_times() {
        let definition = made(wanted()).unwrap();
        let later = now() + chrono::TimeDelta::days(1);
        let armed = |change: Wanted| {
            let next = definition.changed(change, 0, later).unwrap();
            assert_eq!(
                (next.revision, next.updated_at),
                (2, later.timestamp_millis())
            );
            next.armed_at == later.timestamp_millis()
        };
        assert!(!armed(Wanted {
            name: Some("Orders".to_string()),
            expression: Some("0 0 9 * * Mon-Fri".to_string()),
            enabled: Some(true),
            ..Wanted::default()
        }));
        assert!(armed(Wanted {
            expression: Some("0 0 10 * * Mon-Fri".to_string()),
            ..Wanted::default()
        }));
        assert!(armed(Wanted {
            timezone: Some("America/Sao_Paulo".to_string()),
            ..Wanted::default()
        }));
        let paused = definition.paused(later);
        assert!(!paused.enabled && paused.armed_at == definition.armed_at);
        let moved = Wanted {
            expression: Some("0 0 10 * * Mon-Fri".to_string()),
            ..Wanted::default()
        };
        let moved = paused.changed(moved, 0, later).unwrap();
        assert_eq!((paused.times_revision, moved.times_revision), (1, 3));
        let on = Wanted {
            enabled: Some(true),
            ..Wanted::default()
        };
        let resumed = paused.changed(on, 0, later).unwrap();
        assert!(resumed.enabled && resumed.armed_at == later.timestamp_millis());
    }

    #[test]
    fn one_that_is_over_can_be_renamed_and_paused_but_not_resumed() {
        let once = made(Wanted {
            expression: Some("0 0 16 24 12 * 2026".to_string()),
            ..wanted()
        })
        .unwrap();
        let after = utc(2027, 1, 5, 0, 0, 0);
        let rename = Wanted {
            name: Some("Was once".to_string()),
            ..Wanted::default()
        };
        assert_eq!(once.changed(rename, 1, after).unwrap().name, "Was once");
        let paused = once.paused(after);
        let on = Wanted {
            enabled: Some(true),
            ..Wanted::default()
        };
        assert_eq!(code(paused.changed(on, 1, after)), "NO_FUTURE_FIRE");
    }

    /// Prevents: a schedule for one time that is saved and never runs.
    #[test]
    fn one_time_its_limits_leave_out_is_refused() {
        let at = |day: u32| Some(format!("0 0 9 {day} 1 * 2099"));
        let time = |day: u32| utc(2099, 1, day, 9, 0, 0).timestamp_millis();
        let ends = |expires_at: i64| {
            made(Wanted {
                expression: at(5),
                expires_at: Some(Some(expires_at)),
                ..wanted()
            })
        };
        assert_eq!(code(ends(time(4))), "INVALID_SCHEDULE");
        assert_eq!(code(ends(time(5))), "INVALID_SCHEDULE", "not in it");
        let waits = ends(time(5) + 1).unwrap();
        let ended = |expires_at: i64| Wanted {
            expires_at: Some(Some(expires_at)),
            ..Wanted::default()
        };
        let sooner = waits.changed(ended(time(4)), 0, now());
        assert_eq!(code(sooner), "INVALID_SCHEDULE");
        assert!(waits.changed(ended(time(6)), 0, now()).is_ok());
        // One that ran, and one that repeats, may still be ended.
        let after = utc(2099, 1, 5, 10, 0, 0);
        assert!(waits.changed(ended(time(4)), 1, after).is_ok());
        let repeats = made(wanted()).unwrap();
        assert!(repeats.changed(ended(1), 0, now()).is_ok());

        let only = made(Wanted {
            expression: at(5),
            max_fires: Some(Some(1)),
            ..wanted()
        })
        .unwrap();
        let moved = |max_fires| Wanted {
            expression: at(6),
            max_fires,
            ..Wanted::default()
        };
        assert!(only.changed(moved(None), 0, now()).is_ok());
        let ran = only.changed(moved(None), 1, now());
        assert_eq!(code(ran), "INVALID_SCHEDULE");
        for more in [Some(2), None] {
            assert!(only.changed(moved(Some(more)), 1, now()).is_ok());
        }
    }

    #[test]
    fn a_limit_goes_only_when_it_is_taken_away() {
        let limited = made(Wanted {
            max_fires: Some(Some(5)),
            expires_at: Some(Some(now().timestamp_millis() + 1)),
            ..wanted()
        })
        .unwrap();
        let same = limited.changed(Wanted::default(), 0, now()).unwrap();
        assert_eq!(
            (same.max_fires, same.expires_at),
            (Some(5), limited.expires_at)
        );
        let free = Wanted {
            max_fires: Some(None),
            expires_at: Some(None),
            ..Wanted::default()
        };
        let free = limited.changed(free, 0, now()).unwrap();
        assert_eq!((free.max_fires, free.expires_at), (None, None));
    }

    /// Its owner changes with a change of target only, and when it does the
    /// schedule says since when.
    #[test]
    fn a_new_owner_is_one_from_now_on() {
        let persons = made(wanted()).unwrap();
        let as_agent = |name: &str, session: &str| Wanted {
            target: Some(Work::Function(FunctionWork {
                function_id: "acme::other".into(),
                namespace: None,
                input: json!({ "for": name }),
            })),
            authority: Some(Some(Authority::Harness {
                grant: name.into(),
                session_id: Some(session.into()),
            })),
            ..Wanted::default()
        };
        let at = |minutes: i64| now() + chrono::Duration::minutes(minutes);
        let renamed = Wanted {
            name: Some("Renamed".into()),
            ..Wanted::default()
        };
        assert_eq!(
            persons.changed(renamed, 0, at(1)).unwrap().owned_since,
            None
        );
        let taken = persons.changed(as_agent("g-1", "s-1"), 0, at(2)).unwrap();
        assert_eq!(taken.owned_since, Some(at(2).timestamp_millis()));
        // The same chat with another grant is the same owner.
        let again = taken.changed(as_agent("g-2", "s-1"), 0, at(3)).unwrap();
        assert_eq!(again.owned_since, taken.owned_since);
        let other = again.changed(as_agent("g-3", "s-2"), 0, at(4)).unwrap();
        assert_eq!(other.owned_since, Some(at(4).timestamp_millis()));
        let back = Wanted {
            authority: Some(None),
            ..Wanted::default()
        };
        let back = other.changed(back, 0, at(5)).unwrap();
        assert_eq!(back.owned_since, Some(at(5).timestamp_millis()));
    }
}
