//! What a person, a worker or an agent asks of the saved schedules: the
//! functions that make, change, stop and run one, its runs, and the two
//! events a live screen observes.

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::definition::{self, Authority, Missed, Overlap, Refusal, Wanted, Work, sent};
use crate::keeper;
use crate::keeper::{
    Ask, ChangeEvent, Keeper, Kept, ON_RUN_FN, ON_SCHEDULE_CHANGED_FN, RunEvent, Started, Written,
};
use crate::log::{Asker, Hour, Run, RunStatus, Totals};
use crate::once::once;
use crate::reader::{self, SESSION_STAMP};
use crate::schedules::{self, Origin, Owner, ScheduleRow, Schedules, owner_of, refused};
use crate::titles;
use chrono_tz::Tz;

pub const GET_FN: &str = "cron::schedules::get";
pub const CREATE_FN: &str = "cron::schedules::create";
pub const UPDATE_FN: &str = "cron::schedules::update";
pub const PAUSE_FN: &str = "cron::schedules::pause";
pub const RESUME_FN: &str = "cron::schedules::resume";
pub const SKIP_FN: &str = "cron::schedules::skip";
pub const DELETE_FN: &str = "cron::schedules::delete";
pub const RUN_FN: &str = "cron::schedules::run";
pub const RUNS_LIST_FN: &str = "cron::runs::list";

pub const GET_DESCRIPTION: &str = "One schedule, as cron::schedules::list has it, including the target and only_if inputs: \
     { schedule, durable? }. An agent's call gets no input of a schedule that is not its chat's \
     (redacted: true).";

pub const CREATE_DESCRIPTION: &str = "Save a schedule that calls a function, or starts an agent, once or at the times of a cron expression: \
     { id?, name, expression | at, timezone?, target: { function_id, namespace?, input? } | { agent: { prompt, \
     model?, profile?, harness?, session_id?, each_run?: 'same_chat' | 'fresh_session' | 'new_chat', quiet?, \
     only_if?: { function_id, namespace?, input? } } }, missed?: 'skip' | 'run_once', overlap?: 'skip' | 'queue', \
     timeout_ms?, max_fires?, expires_at? } -> { schedule, durable }. With id (32 hexadecimal \
     digits in lower case), asking again answers the schedule it made: safe after \
     OUTCOME_UNKNOWN. quiet: a run that finds nothing is marked so and keeps its place, read mark and earlier question in the chat list. \
     Only a person can schedule an agent. Before each scheduled prompt, only_if calls a function \
     allowed as a target. It starts the agent with true, { run: true }, { decision: 'allow' } or { context }; false, \
     { run: false } or { decision: 'skip' }, with reason?, means nothing to do (ok, counts toward max_fires). \
     Any other answer, null included, an error or a timeout (half the run, at most 60 s) fails the run before the agent starts. \
     The first 4000 characters of string context follow the prompt as one JSON string of data, \
     labelled with the check function, before any quiet request. Slash commands stay unchanged. \
     A scheduled message waits until its chat is free, including while a question or approval is open. This counts toward timeout_ms. \
     With overlap queue, a newer run replaces one waiting for an answer. \
     fresh_session keeps the schedule's own chat and starts each run without its earlier conversation. \
     Omit session_id. Replies continue the latest run. Use a prompt without a slash command. The harness must support harness::schedules::start_fresh. \
     A schedule cannot call that function as its target. \
     The expression has 6 fields \
     (sec min hour day month weekday; a 7th year field is accepted) and is read in timezone (an \
     IANA name, default UTC). For something that happens once give at instead, such as \
     '2026-12-31T16:00' on the clock of timezone: it then runs late rather than never (missed \
     'run_once', overlap 'queue'). It is kept in the state worker and survives restarts; each \
     scheduled time runs at most once, unless the clock is put back. durable is false when State keeps everything in memory. \
     Check the times of an expression first with cron::schedules::preview, and the one of at in \
     the answer's next_at. webhook, on an agent schedule, lets signed requests start it too. Only the person sets it and changes a schedule that has it, in the iii app or the Console.";

pub const UPDATE_DESCRIPTION: &str = "Change some fields of a saved schedule: { id, revision?, …the fields of \
     cron::schedules::create } -> { schedule, durable }. max_fires: null and expires_at: null take \
     the limit away. An agent update keeps omitted harness, each_run and quiet unless you choose a chat with session_id. \
     Send harness: 'iii' to return to iii's own agent. \
     at with an offset needs timezone, and missed and overlap stay as they are: \
     send 'run_once' and 'queue' with it for a time that must not be lost. An agent target that omits only_if keeps its check. Use only_if: null to \
     remove it. Switching to a function target also drops the check. With revision, \
     it fails with REVISION_CONFLICT when the schedule changed since it was read. A message still waiting for a free chat is not sent. Set target.agent.each_run to fresh_session to start fresh each time in the schedule's own chat. WEBHOOK_PERSON_REQUIRED: only the person changes a schedule with a webhook, in the iii app or the Console.";

pub const PAUSE_DESCRIPTION: &str = "Stop a saved schedule from firing, and keep it: { id } -> { schedule, durable }. A run in \
     progress goes on, but one waiting for its model or a free chat ends.";

pub const RESUME_DESCRIPTION: &str = "Have a paused schedule fire again, from its next time on: { id, revision? } -> { schedule, \
     durable }. What passed while it was paused was not missed. With revision, it fails with \
     REVISION_CONFLICT when the schedule changed since it was read.";

pub const SKIP_DESCRIPTION: &str = "Have a saved schedule not run at its next time, and run as usual after it: { id, scheduled_at, \
     undo? } -> { schedule, durable }. scheduled_at is that time, epoch ms: the schedule's \
     next_at. Then its skipped_at is that time and its next_at the one after. One time at a \
     time; undo: true runs it after all. INVALID_SKIP when it is not the next time or the \
     schedule is paused, TOO_LATE once it has come.";

pub const DELETE_DESCRIPTION: &str = "Delete a saved schedule and its history: { id } -> { deleted: true, id }. A run in progress \
     goes on, but one waiting for its model or a free chat ends.";

pub const RUN_DESCRIPTION: &str = "Run a saved schedule now, whether or not it is paused: { id } -> { run }, as soon as the run \
     starts. Skips target.agent.only_if. Read how it went with cron::runs::list. ALREADY_RUNNING while a run is in progress. \
     A schedule that waits for its model starts all the same, and waits no more once that run got \
     through. A run in progress waiting for its model is tried again now, and is the answer. An agent \
     gets ALREADY_RUNNING then too, as does anyone while the run waits for an answer in its chat.";

pub const RUNS_LIST_DESCRIPTION: &str = "What a schedule did, the newest first: { id, limit?, before? } -> { id, origin, owner, \
     totals?, hours?, runs, before? }. A run has status 'running' | 'ok' | 'failed' | 'blocked' | \
     'interrupted' | 'skipped' | 'missed', with error when it did not go well, quiet: true \
     when its agent found nothing to report, nothing_to_do: true when only_if ended an ok run \
     before the agent started, with the check's reason if it gave one, \
     webhook: true for a webhook run, skipped_by when somebody asked to skip it, and \
     waited_for when its model could not work (count fires, until the last one): 'limit' at its \
     usage limit, 'provider_away' when its provider did not answer, 'signed_out' when nobody was \
     signed in there, 'unknown' for what only a newer worker knows; its id is its trace's. A schedule that fires more than once a minute counts its good runs in hours. \
     For those good runs only last on the schedule shows nothing_to_do. For \
     one in code or from a chat, runs are the ticks sent since the worker started (status \
     'sent'): they do not say how it went.";

pub const ON_RUN_DESCRIPTION: &str = "A run of a saved schedule started, ended, or was skipped or missed: { schedule_id, run: { id, \
     status, scheduled_at?, started_at?, took_ms?, quiet?, nothing_to_do?, late?, count?, until?, on_request?, \
     waited_for?, webhook? } }. nothing_to_do means the check found no work and no agent started. Read \
     cron::runs::list for the reason a run failed. One without \
     scheduled_at was asked for by hand or came from a webhook. Anybody may observe it, so it does not say the \
     schedule's name, why a run failed or the chat it went to: read those with \
     cron::schedules::get and cron::runs::list. Only the cron worker calls it.";

pub const ON_SCHEDULE_CHANGED_DESCRIPTION: &str = "A schedule was made, changed or deleted: { change: 'created' | 'updated' | 'paused' | \
     'resumed' | 'skipped' | 'unskipped' | 'waits' | 'deleted', id, revision?, enabled?, next_at?, \
     skipped_at? }, 'waits' when it begins or stops to wait for its model, or waits otherwise, or { change: 'ready' } once the saved ones were read. Anybody may observe it, so it does not say the rest: read it with \
     cron::schedules::get. Only the cron worker calls it.";

/// These change nothing, so it does not matter who calls.
const READS: [&str; 2] = [GET_FN, RUNS_LIST_FN];

const DEFAULT_RUNS: usize = 50;
const MAX_RUNS: usize = 200;

/// Fields a request does not have. A mistyped one is refused rather than
/// ignored: a schedule would be saved with another time than the one asked
/// for. The engine adds fields of its own, whose names start with `_`.
type Unknown = BTreeMap<String, Value>;

/// A request as it was sent, read in the handler: one that does not parse
/// is refused as `INVALID_SCHEDULE` with what is wrong, so a caller never
/// takes it for a change that may have been made. Its schema is `T`'s.
#[derive(Debug, Clone)]
pub struct Sent<T>(Value, std::marker::PhantomData<T>);

impl<'de, T> Deserialize<'de> for Sent<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(|sent| Self(sent, std::marker::PhantomData))
    }
}

impl<T: JsonSchema> JsonSchema for Sent<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }

    fn is_referenceable() -> bool {
        T::is_referenceable()
    }
}

impl<T: serde::de::DeserializeOwned> Sent<T> {
    pub fn read(self) -> Result<T, Error> {
        serde_json::from_value(self.0).map_err(|wrong| {
            refused(
                definition::codes::INVALID_SCHEDULE,
                format!("the request is not one: {wrong}"),
            )
        })
    }
}

/// A `create` request as the handler reads it, with every field checked
/// that is checked before the keeper sees it.
pub fn create_request(sent: Value) -> Result<CreateRequest, Error> {
    let request: CreateRequest = Sent::<CreateRequest>(sent, std::marker::PhantomData).read()?;
    refuse_unknown(&request.unknown)?;
    Ok(request)
}

/// An `update` request as the handler reads it.
pub fn update_request(sent: Value) -> Result<UpdateRequest, Error> {
    let request: UpdateRequest = Sent::<UpdateRequest>(sent, std::marker::PhantomData).read()?;
    refuse_unknown(&request.unknown)?;
    Ok(request)
}

impl CreateRequest {
    /// With the expression of the one time it asks for with `at`.
    fn timed(&mut self) -> Result<(), Error> {
        if let Some(at) = self.at.take() {
            set_once(&at, &mut self.expression, &mut self.timezone)?;
            // Its one fire is all there is: it runs late rather than never,
            // also when a run asked for by hand is still going.
            self.missed = self.missed.or(Some(Missed::RunOnce));
            self.overlap = self.overlap.or(Some(Overlap::Queue));
        }
        Ok(())
    }

    /// What it asks the keeper for, and who makes it: `caller` names the
    /// calling worker when the request does not.
    pub fn wanted(
        mut self,
        session: Option<String>,
        caller: impl FnOnce() -> Option<String>,
    ) -> Result<(Wanted, String), Error> {
        self.timed()?;
        let created_by = if self.authority.is_some() {
            "agent".to_string()
        } else {
            self.created_by
                .filter(|name| !name.trim().is_empty())
                .or_else(caller)
                .unwrap_or_else(|| "unknown".to_string())
        };
        let wanted = Wanted {
            webhook: self.webhook.map(Some),
            name: Some(self.name),
            expression: self.expression,
            timezone: self.timezone,
            target: Some(self.target),
            enabled: self.enabled,
            missed: self.missed,
            overlap: self.overlap,
            timeout_ms: self.timeout_ms,
            max_fires: Some(self.max_fires),
            expires_at: Some(self.expires_at),
            authority: Some(self.authority.map(|by| by.of_session(session))),
        };
        Ok((wanted, created_by))
    }
}

impl UpdateRequest {
    /// As [`CreateRequest::timed`]. What it does about missed fires, and about
    /// one during a run, stays as somebody chose it.
    fn timed(&mut self) -> Result<(), Error> {
        if let Some(at) = self.at.take() {
            let named = self.timezone.is_some();
            set_once(&at, &mut self.expression, &mut self.timezone)?;
            // It would leave its own for UTC, and a time given later without
            // an offset would be read on that clock.
            if !named && self.timezone.is_some() {
                return Err(refused(
                    definition::codes::INVALID_SCHEDULE,
                    "at: say the schedule's timezone too, or leave out the offset: the time is \
                     then one on the clock of the timezone it has",
                ));
            }
        }
        Ok(())
    }

    /// Whether what the schedule calls after it has an authority of its own,
    /// or the one it had.
    fn answers(&self) -> bool {
        match &self.authority {
            None => self.target.is_none(),
            Some(sent) => sent.is_some(),
        }
    }

    /// The change it asks the keeper for.
    pub fn wanted(mut self, session: Option<String>) -> Result<Wanted, Error> {
        self.timed()?;
        Ok(Wanted {
            webhook: self.webhook,
            name: self.name,
            expression: self.expression,
            timezone: self.timezone,
            target: self.target,
            enabled: self.enabled,
            missed: self.missed,
            overlap: self.overlap,
            timeout_ms: self.timeout_ms,
            max_fires: self.max_fires,
            expires_at: self.expires_at,
            authority: self
                .authority
                .map(|sent| sent.map(|by| by.of_session(session))),
        })
    }
}

/// Has a request ask for the one time `at`.
fn set_once(
    at: &str,
    expression: &mut Option<String>,
    timezone: &mut Option<String>,
) -> Result<(), Error> {
    if expression.is_some() {
        return Err(refused(
            definition::codes::INVALID_SCHEDULE,
            "a schedule has an expression or at, not both",
        ));
    }
    let time = once(at, timezone.take())?;
    *expression = Some(time.expression);
    *timezone = time.timezone;
    Ok(())
}

fn refuse_unknown(unknown: &Unknown) -> Result<(), Error> {
    match unknown.keys().find(|name| !name.starts_with('_')) {
        None => Ok(()),
        Some(name) => Err(refused(
            definition::codes::INVALID_SCHEDULE,
            format!("a schedule has no field '{name}'"),
        )),
    }
}

/// Of a request that changes nothing of what is called: an `authority` that
/// comes along counts for nothing.
fn refuse_unknown_but_authority(mut unknown: Unknown) -> Result<(), Error> {
    unknown.remove("authority");
    refuse_unknown(&unknown)
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CreateRequest {
    pub webhook: Option<crate::webhook::Settings>,
    /// An id for it, so that asking again after an answer that was lost does
    /// not make two: 32 hexadecimal digits in lower case, a new UUID without
    /// its hyphens. Default one made here.
    #[serde(default)]
    pub id: Option<String>,
    /// What to call it, up to 120 characters.
    pub name: String,
    /// Cron expression (6 fields: sec min hour day month weekday; a 7th year
    /// field is accepted). Required without `at`.
    #[serde(default)]
    pub expression: Option<String>,
    /// Instead of `expression`: the one time it runs, on the clock of
    /// `timezone` (`2026-12-31T16:00`) or with its offset
    /// (`2026-12-31T16:00:00-03:00`; in UTC without a `timezone`). To the
    /// second: fractions are dropped. It runs late rather than never: `missed`
    /// is `run_once` and `overlap` is `queue` then, unless they are given.
    #[serde(default)]
    pub at: Option<String>,
    /// The IANA timezone the expression is read in. Default UTC.
    #[serde(default)]
    pub timezone: Option<String>,
    /// What each run does: calls a function, or starts an agent.
    pub target: Work,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// What to do about fires that passed while the engine was off. Default
    /// `skip`, `run_once` with `at`.
    #[serde(default)]
    pub missed: Option<Missed>,
    /// What to do about a fire while a run is in progress, or its agent still at
    /// it in the schedule's own chat. Default `skip`, `queue` with `at`.
    #[serde(default)]
    pub overlap: Option<Overlap>,
    /// How long a run may take. Default 10 minutes, an hour for an agent; at
    /// most a day.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// It ends after this many scheduled runs.
    #[serde(default)]
    pub max_fires: Option<u64>,
    /// It ends at this time, epoch ms.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Who makes it, for a person to read. Default the calling worker's name.
    #[serde(default)]
    pub created_by: Option<String>,
    /// Written by the harness for a schedule an agent makes.
    #[serde(default)]
    pub authority: Option<Authority>,
    /// The timezone of the reader, for the `description` in the answer.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateRequest {
    #[serde(default, deserialize_with = "sent")]
    pub webhook: Option<Option<crate::webhook::Settings>>,
    pub id: String,
    /// The revision the change was made over: refused when it is another by
    /// now.
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub expression: Option<String>,
    /// Instead of `expression`: the one time it runs, as for `create`, on the
    /// clock of the timezone it has or is given. One with an offset needs
    /// `timezone`. `missed` and `overlap` stay as they are.
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub target: Option<Work>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub missed: Option<Missed>,
    #[serde(default)]
    pub overlap: Option<Overlap>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// `null` takes the limit away.
    #[serde(default, deserialize_with = "sent")]
    pub max_fires: Option<Option<u64>>,
    /// `null` takes the limit away.
    #[serde(default, deserialize_with = "sent")]
    pub expires_at: Option<Option<i64>>,
    /// Counts only with another `target`, whose fires it answers for.
    /// `null` drops the one the schedule has: a person takes over a schedule
    /// an agent made.
    #[serde(default, deserialize_with = "sent")]
    pub authority: Option<Option<Authority>>,
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

/// It has no `authority`, and neither has a resume: they change nothing of
/// what is called, so one that comes along counts for nothing.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct IdRequest {
    /// The schedule's id.
    pub id: String,
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RunRequest {
    /// The schedule's id.
    pub id: String,
    /// Written by the harness for an agent's call: this run answers to it,
    /// and the schedule stays as it is.
    #[serde(default)]
    pub authority: Option<Authority>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SkipRequest {
    /// The schedule's id.
    pub id: String,
    /// The time not to run at, epoch ms: the schedule's `next_at`.
    pub scheduled_at: i64,
    /// Runs it after all.
    #[serde(default)]
    pub undo: bool,
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResumeRequest {
    /// The schedule's id.
    pub id: String,
    /// The revision it was read at: refused when it is another by now.
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub viewer_timezone: Option<String>,
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleResponse {
    pub schedule: ScheduleRow,
    /// Whether saved schedules outlive the state worker. `false` when it
    /// keeps everything in memory. Absent before the first write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteResponse {
    pub deleted: bool,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RunResponse {
    pub run: Run,
    /// As in `cron::schedules::list`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
    /// The chat whose the schedule was when the run was claimed, for who may
    /// read what.
    #[serde(skip)]
    pub(crate) session: Option<String>,
}

impl From<Started> for RunResponse {
    fn from(Started { run, definition }: Started) -> Self {
        let authority = definition.authority.as_ref();
        let session = authority.and_then(|by| by.session_id().map(str::to_string));
        Self {
            run,
            redacted: false,
            session,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RunsRequest {
    /// The schedule's id.
    pub id: String,
    /// How many runs. Default 50, at most 200.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Runs older than this one, by its id: the `before` of the last answer.
    #[serde(default)]
    pub before: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RunsResponse {
    pub id: String,
    pub origin: Origin,
    /// Whose the schedule is, and so each of its runs.
    pub owner: Owner,
    /// Since the schedule was saved. Only for a saved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub totals: Option<Totals>,
    /// For a saved schedule that fires more than once a minute: its runs by
    /// the hour, the newest first, for a week.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hours: Vec<Hour>,
    /// The newest first; the ones in progress before all.
    pub runs: Vec<Run>,
    /// Where the next page starts. Absent on the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// As in `cron::schedules::list`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        refused(refusal.code, refusal.message)
    }
}

/// The name of the worker whose call this is.
fn caller() -> Option<String> {
    let name = iii_sdk::current_invocation()?.caller?.worker_name?;
    Some(without_pid(&name).to_string())
}

/// `laptop` of `laptop:5310`: a client that gives no name (the CLI is one)
/// connects as its machine and its process, and the process is soon gone.
fn without_pid(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((host, pid)) if !host.is_empty() && pid.parse::<u32>().is_ok() => host,
        _ => name,
    }
}

/// What the harness writes in the metadata of an agent's call whose schedule it
/// checked. Agents cannot write it.
const CHECKED_STAMP: &str = "__harness_schedule_checked";

// Whether the call being served comes from the person's apps ([`crate::person`]).
tokio::task_local! { pub(crate) static FROM_THE_PERSON: bool; }

/// The chat of the agent whose call this is. `None` for anybody else: the
/// apps, the CLI, another worker.
///
/// An agent's schedule runs only what the harness checked, so its call counts
/// only with the harness's word that it did.
fn checked_agent(metadata: Option<&Value>) -> Result<Option<String>, Error> {
    let stamp = |name: &str| metadata.map_or(&Value::Null, |metadata| &metadata[name]);
    let session = stamp(SESSION_STAMP);
    if session.is_null() {
        return Ok(None);
    }
    match session.as_str() {
        Some(session) if stamp(CHECKED_STAMP) == &Value::Bool(true) => {
            Ok(Some(session.to_string()))
        }
        _ => Err(unchecked()),
    }
}

fn unchecked() -> Error {
    refused(
        definition::codes::HARNESS_OUTDATED,
        "the harness worker on this engine does not check what an agent's schedules call, so \
         an agent cannot make, change or run one: update the harness worker. Nothing was \
         changed",
    )
}

/// A call of an agent's that chooses what runs says what it runs under
/// (`answers`): the harness writes that on each one it checks.
fn refuse_unanswered(agent: Option<&str>, answers: bool) -> Result<(), Error> {
    match agent {
        Some(_) if !answers => Err(unchecked()),
        _ => Ok(()),
    }
}

fn calling_agent() -> Result<Option<String>, Error> {
    let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
    checked_agent(metadata.as_ref())
}

/// Whose call this is, for a person to read: an agent of a chat, or the
/// worker that calls.
fn asker(session: Option<&Value>) -> Asker {
    let session_id = session.and_then(Value::as_str).map(str::to_string);
    let name = match session_id {
        Some(_) => Some("agent".to_string()),
        None => caller(),
    };
    Asker {
        name: Some(name.unwrap_or_else(|| "unknown".to_string())),
        session_id,
    }
}

/// Runs `runs[start..]`, at most `limit`, and where the next page starts.
fn page(runs: Vec<Run>, before: Option<&str>, limit: usize) -> (Vec<Run>, Option<String>) {
    let start = match before {
        // A run that is no longer kept has nothing older than it either.
        Some(id) => runs
            .iter()
            .position(|run| run.id == id)
            .map_or(runs.len(), |at| at + 1),
        None => 0,
    };
    let more = runs.len() > start + limit;
    let page: Vec<Run> = runs.into_iter().skip(start).take(limit).collect();
    let next = page.last().filter(|_| more).map(|run| run.id.clone());
    (page, next)
}

struct Manager {
    keeper: Arc<Keeper>,
    schedules: Arc<Schedules>,
}

impl Manager {
    /// What was written, as `viewer` reads it. After a write nothing is
    /// refused: a row that cannot be made, which a checked definition never
    /// gives, is `OUTCOME_UNKNOWN`.
    fn answer(&self, written: Written, viewer: Tz) -> Result<ScheduleResponse, Error> {
        let schedule = self
            .schedules
            .saved_row_in(&written.kept, viewer)
            .map_err(|_| {
                refused(
                    keeper::codes::OUTCOME_UNKNOWN,
                    "the change was made, but its schedule cannot be read back: read it with \
                     cron::schedules::get before asking for it again",
                )
            })?;
        Ok(ScheduleResponse {
            schedule,
            durable: Some(written.durable),
        })
    }

    async fn create(&self, request: CreateRequest) -> Result<ScheduleResponse, Error> {
        let session = calling_agent()?;
        refuse_unanswered(session.as_deref(), request.authority.is_some())?;
        refuse_unknown(&request.unknown)?;
        let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
        let id = request.id.clone();
        let (wanted, created_by) = request.wanted(session, caller)?;
        let written = self.keeper.create(id, wanted, created_by).await?;
        self.answer(written, viewer)
    }

    async fn update(&self, request: UpdateRequest) -> Result<ScheduleResponse, Error> {
        let session = calling_agent()?;
        refuse_unanswered(session.as_deref(), request.answers())?;
        refuse_unknown(&request.unknown)?;
        let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
        let (id, revision) = (request.id.clone(), request.revision);
        let written = self
            .keeper
            .update(&id, revision, request.wanted(session)?)
            .await?;
        self.answer(written, viewer)
    }

    /// Like a pause it changes nothing of what is called, so an agent's call
    /// needs no check of the harness.
    async fn skip(&self, request: SkipRequest) -> Result<ScheduleResponse, Error> {
        refuse_unknown_but_authority(request.unknown)?;
        let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        let ask = Ask {
            at: request.scheduled_at,
            undo: request.undo,
            by: asker(metadata.as_ref().map(|metadata| &metadata[SESSION_STAMP])),
        };
        let written = self.keeper.skip(&request.id, &ask).await?;
        self.answer(written, viewer)
    }

    async fn runs(&self, request: RunsRequest) -> Result<RunsResponse, Error> {
        let limit = request.limit.unwrap_or(DEFAULT_RUNS).clamp(1, MAX_RUNS);
        let before = request.before.as_deref();
        if let Some(sent) = self.schedules.sent(&request.id).await? {
            let (origin, owner, sent) = sent;
            let ticks = sent
                .into_iter()
                .map(|tick| Run {
                    started_at: Some(tick.at.timestamp_millis()),
                    ..Run::new(
                        tick.scheduled.timestamp_millis().to_string(),
                        RunStatus::Sent,
                        Some(tick.scheduled.timestamp_millis()),
                    )
                })
                .collect();
            let (runs, before) = page(ticks, before, limit);
            return Ok(RunsResponse {
                id: request.id,
                origin,
                owner,
                totals: None,
                hours: Vec::new(),
                runs,
                before,
                redacted: false,
            });
        }
        let Kept {
            definition, log, ..
        } = self.keeper.get(&request.id)?;
        let runs = log.active.iter().rev().chain(&log.runs).cloned().collect();
        let (runs, next) = page(runs, before, limit);
        Ok(RunsResponse {
            id: request.id,
            origin: Origin::Saved,
            owner: owner_of(definition.authority.as_ref(), definition.owned_since),
            totals: Some(log.totals.clone()),
            hours: if before.is_none() {
                log.hours.clone()
            } else {
                Vec::new()
            },
            runs,
            before: next,
            redacted: false,
        })
    }
}

/// Registers the functions and the two events.
pub fn register(
    iii: &Arc<IIIClient>,
    keeper: Arc<Keeper>,
    schedules: Arc<Schedules>,
) -> Vec<FunctionRef> {
    let manager = Arc::new(Manager { keeper, schedules });
    macro_rules! serve {
        ($id:expr, $description:expr, |$manager:ident, $request:ident: $kind:ty| $answer:expr) => {{
            let manager = manager.clone();
            reader::serve(iii, $id, $description, move |sent: Sent<$kind>| {
                let $manager = manager.clone();
                let keeper = manager.keeper.clone();
                async move {
                    let person = sent.0["authority"].is_null()
                        && !READS.contains(&$id)
                        && keeper.is_called_by_the_person().await;
                    FROM_THE_PERSON
                        .scope(person, async move {
                            crate::webhook::guard(sent.0.get("webhook").is_some(), false)?;
                            let $request = sent.read()?;
                            $answer
                        })
                        .await
                }
            })
        }};
    }
    vec![
        serve!(GET_FN, GET_DESCRIPTION, |manager, request: IdRequest| {
            let schedule = manager
                .schedules
                .get(&request.id, request.viewer_timezone.as_deref())
                .await?;
            Ok::<_, Error>(ScheduleResponse {
                schedule,
                durable: manager.keeper.durable(),
            })
        }),
        serve!(
            CREATE_FN,
            CREATE_DESCRIPTION,
            |manager, request: CreateRequest| manager.create(request).await
        ),
        serve!(
            UPDATE_FN,
            UPDATE_DESCRIPTION,
            |manager, request: UpdateRequest| manager.update(request).await
        ),
        serve!(
            PAUSE_FN,
            PAUSE_DESCRIPTION,
            |manager, request: IdRequest| {
                refuse_unknown_but_authority(request.unknown)?;
                let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
                let written = manager.keeper.pause(&request.id).await?;
                manager.answer(written, viewer)
            }
        ),
        serve!(
            RESUME_FN,
            RESUME_DESCRIPTION,
            |manager, request: ResumeRequest| {
                calling_agent()?;
                refuse_unknown_but_authority(request.unknown)?;
                let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
                let written = manager.keeper.resume(&request.id, request.revision).await?;
                manager.answer(written, viewer)
            }
        ),
        serve!(
            SKIP_FN,
            SKIP_DESCRIPTION,
            |manager, request: SkipRequest| manager.skip(request).await
        ),
        serve!(
            DELETE_FN,
            DELETE_DESCRIPTION,
            |manager, request: IdRequest| {
                refuse_unknown_but_authority(request.unknown)?;
                manager.keeper.delete(&request.id).await?;
                Ok::<_, Error>(DeleteResponse {
                    deleted: true,
                    id: request.id,
                })
            }
        ),
        serve!(RUN_FN, RUN_DESCRIPTION, |manager, request: RunRequest| {
            let agent = calling_agent()?;
            refuse_unanswered(agent.as_deref(), request.authority.is_some())?;
            refuse_unknown(&request.unknown)?;
            let started = manager
                .keeper
                .run_now(&request.id, request.authority)
                .await?;
            Ok::<_, Error>(RunResponse::from(started))
        }),
        serve!(
            RUNS_LIST_FN,
            RUNS_LIST_DESCRIPTION,
            |manager, request: RunsRequest| manager.runs(request).await
        ),
        event::<RunEvent>(iii, ON_RUN_FN, ON_RUN_DESCRIPTION),
        event::<ChangeEvent>(iii, ON_SCHEDULE_CHANGED_FN, ON_SCHEDULE_CHANGED_DESCRIPTION),
    ]
}

/// One of this worker's events: a private function whose handler returns
/// what it is called with, which is what its observers observe.
fn event<Event>(iii: &IIIClient, id: &'static str, description: &'static str) -> FunctionRef
where
    Event: for<'de> Deserialize<'de> + Serialize + JsonSchema + Send + 'static,
{
    iii.register_function(
        id,
        RegisterFunction::new(|event: Event| Ok::<_, Error>(event))
            .description(description)
            .metadata(titles::metadata(id))
            .private(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_null_is_not_a_missing_field() {
        let update = |more: Value| {
            let mut request = json!({ "id": "s1" });
            for (key, value) in more.as_object().unwrap() {
                request[key] = value.clone();
            }
            serde_json::from_value::<UpdateRequest>(request).unwrap()
        };
        let silent = update(json!({}));
        assert_eq!((silent.max_fires, silent.expires_at), (None, None));
        assert_eq!(silent.authority, None);
        let null = update(json!({ "max_fires": null, "expires_at": null, "authority": null }));
        assert_eq!((null.max_fires, null.expires_at), (Some(None), Some(None)));
        assert_eq!(null.authority, Some(None));
        let given = update(json!({
            "max_fires": 5, "authority": { "via": "harness", "grant": "g" },
        }));
        assert_eq!(given.max_fires, Some(Some(5)));
        let grant = Authority::Harness {
            grant: "g".to_string(),
            session_id: None,
        };
        assert_eq!(given.authority, Some(Some(grant)));
    }

    #[test]
    fn one_time_is_an_expression_that_is_not_missed() {
        let create = |more: Value| {
            let mut request = json!({ "name": "Call", "target": { "function_id": "acme::call" } });
            let fields = request.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            create_request(request)?
                .wanted(None, || None)
                .map(|(wanted, _)| wanted)
        };
        let at = "2026-12-31T16:00";
        let once = create(json!({ "at": at, "timezone": "America/Sao_Paulo" })).unwrap();
        assert_eq!(once.expression.as_deref(), Some("0 0 16 31 12 * 2026"));
        assert_eq!(once.timezone.as_deref(), Some("America/Sao_Paulo"));
        let kept = (Some(Missed::RunOnce), Some(Overlap::Queue));
        assert_eq!((once.missed, once.overlap), kept);
        let skips = json!({ "at": at, "missed": "skip", "overlap": "skip" });
        let skips = create(skips).unwrap();
        let chosen = (Some(Missed::Skip), Some(Overlap::Skip));
        assert_eq!((skips.missed, skips.overlap), chosen);
        // One that repeats is as it was.
        let daily = create(json!({ "expression": "0 0 9 * * *" })).unwrap();
        let none = (None, None, None);
        assert_eq!((daily.missed, daily.overlap, daily.timezone), none);
        let both = create(json!({ "at": at, "expression": "0 0 9 * * *" })).unwrap_err();
        assert!(both.to_string().contains("not both"), "{both}");
        // Neither, or a time that has passed, is refused with the schedule.
        let now = chrono::Utc::now();
        for (times, code) in [
            (json!({}), "INVALID_SCHEDULE"),
            (json!({ "at": "2020-12-31T16:00" }), "NO_FUTURE_FIRE"),
            (json!({ "at": at, "timezone": "Mars" }), "INVALID_TIMEZONE"),
        ] {
            let wanted = create(times).unwrap();
            let refused = definition::Definition::new("s1".into(), wanted, "Acme".into(), now);
            assert_eq!(refused.unwrap_err().code, code);
        }
    }

    #[test]
    fn a_schedule_moved_to_one_time_keeps_its_timezone() {
        let update = |more: Value| {
            let mut request = json!({ "id": "s1" });
            let fields = request.as_object_mut().unwrap();
            fields.extend(more.as_object().unwrap().clone());
            update_request(request)?.wanted(None)
        };
        let moved = update(json!({ "at": "2026-12-31T16:00" })).unwrap();
        assert_eq!(moved.expression.as_deref(), Some("0 0 16 31 12 * 2026"));
        let none = (None, None, None);
        assert_eq!((moved.timezone, moved.missed, moved.overlap), none);
        // One with an offset would move the schedule to UTC unasked.
        let instant = "2026-12-31T16:00:00-03:00";
        let unasked = update(json!({ "at": instant })).unwrap_err();
        assert!(unasked.to_string().contains("timezone"), "{unasked}");
        let named = update(json!({ "at": instant, "timezone": "Europe/Berlin" })).unwrap();
        assert_eq!(named.expression.as_deref(), Some("0 0 20 31 12 * 2026"));
        assert_eq!(named.timezone.as_deref(), Some("Europe/Berlin"));
        assert!(update(json!({ "at": "soon", "expression": "0 0 9 * * *" })).is_err());
        assert!(update(json!({ "at": "soon" })).is_err());
        let renamed = update(json!({ "name": "Call" })).unwrap();
        assert_eq!((renamed.expression, renamed.timezone), (None, None));
    }

    #[test]
    fn an_agents_call_counts_only_when_the_harness_checked_it() {
        let of = |metadata: Value| checked_agent(Some(&metadata));
        assert_eq!(checked_agent(None).unwrap(), None);
        for anybody in [json!({}), json!({ "trace": 1 }), json!(null), json!("x")] {
            assert_eq!(of(anybody).unwrap(), None);
        }
        let checked = json!({ "__harness_session": "s-1", "__harness_schedule_checked": true });
        assert_eq!(of(checked).unwrap().as_deref(), Some("s-1"));
        for unchecked in [json!(null), json!(false), json!("true"), json!(1)] {
            let metadata =
                json!({ "__harness_session": "s-1", "__harness_schedule_checked": unchecked });
            let refused = of(metadata).unwrap_err().to_string();
            assert!(refused.contains("update the harness worker"), "{refused}");
        }
        assert!(of(json!({ "__harness_session": "s-1" })).is_err());
        let nameless = json!({ "__harness_session": 1, "__harness_schedule_checked": true });
        assert!(of(nameless).is_err());
    }

    #[test]
    fn an_agents_choice_of_what_runs_carries_its_authority() {
        let update = |more: Value| {
            let mut request = json!({ "id": "s1" });
            request
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            serde_json::from_value::<UpdateRequest>(request)
                .unwrap()
                .answers()
        };
        let target = json!({ "function_id": "acme::sync" });
        let grant = json!({ "via": "harness", "grant": "g" });
        assert!(update(json!({ "name": "Sync" })));
        assert!(update(json!({ "target": target, "authority": grant })));
        assert!(!update(json!({ "target": target })));
        assert!(!update(json!({ "target": target, "authority": null })));
        assert!(!update(json!({ "authority": null })));
        assert!(refuse_unanswered(Some("s-1"), true).is_ok());
        assert!(refuse_unanswered(Some("s-1"), false).is_err());
        assert!(refuse_unanswered(None, false).is_ok(), "a person's");
    }

    #[test]
    fn a_mistyped_field_is_refused_and_the_engines_own_is_not() {
        let request = |field: &str| {
            let mut request = json!({
                "name": "Sync",
                "expression": "0 0 9 * * *",
                "target": { "function_id": "acme::sync" },
            });
            request[field] = json!("x");
            refuse_unknown(
                &serde_json::from_value::<CreateRequest>(request)
                    .unwrap()
                    .unknown,
            )
        };
        assert!(request("_caller_worker_id").is_ok());
        assert!(request("created_by").is_ok());
        let refused = request("time_zone").unwrap_err().to_string();
        assert!(refused.contains("time_zone"), "{refused}");
        // `undo` mistyped would skip the run it was to bring back.
        let mistyped = json!({ "id": "s1", "scheduled_at": 5, "un_do": true });
        let skip: SkipRequest = serde_json::from_value(mistyped).unwrap();
        let refused = refuse_unknown_but_authority(skip.unknown).unwrap_err();
        assert!(refused.to_string().contains("un_do"), "{refused}");
        // It answers for nothing here, and is no mistake.
        let sent = json!({ "id": "s1", "authority": null, "_caller_worker_id": "w" });
        let id: IdRequest = serde_json::from_value(sent.clone()).unwrap();
        assert!(refuse_unknown_but_authority(id.unknown).is_ok());
        let resume: ResumeRequest = serde_json::from_value(sent).unwrap();
        assert!(refuse_unknown_but_authority(resume.unknown).is_ok());
    }

    /// Whoever has the schedule by the time the answer is read.
    #[test]
    fn a_run_answers_to_the_chat_it_was_claimed_for() {
        let wanted = Wanted {
            name: Some("Sync".to_string()),
            expression: Some("0 0 9 * * *".to_string()),
            target: serde_json::from_value(json!({ "function_id": "acme::sync" })).unwrap(),
            authority: Some(Some(Authority::Harness {
                grant: "g".to_string(),
                session_id: Some("s-1".to_string()),
            })),
            ..Wanted::default()
        };
        let now = chrono::Utc::now();
        let id = "s1".to_string();
        let definition = definition::Definition::new(id, wanted, "agent".into(), now).unwrap();
        let answer = RunResponse::from(Started {
            run: Run::new("r1".to_string(), RunStatus::Running, None),
            definition: Arc::new(definition),
        });
        assert_eq!(answer.session.as_deref(), Some("s-1"));
    }

    #[test]
    fn a_client_without_a_name_is_its_machine() {
        let names = ["laptop:5310", "acme-app", "acme:app", ":5310"];
        assert_eq!(
            names.map(without_pid),
            ["laptop", "acme-app", "acme:app", ":5310"]
        );
    }

    #[test]
    fn a_page_starts_after_the_last_one() {
        let runs = |ids: std::ops::Range<u32>| -> Vec<Run> {
            ids.map(|id| Run::new(id.to_string(), RunStatus::Ok, Some(0)))
                .collect()
        };
        let ids = |(page, next): (Vec<Run>, Option<String>)| {
            let ids: Vec<_> = page.into_iter().map(|run| run.id).collect();
            (ids.join(" "), next)
        };
        let first = ids(page(runs(0..5), None, 2));
        assert_eq!(first, ("0 1".to_string(), Some("1".to_string())));
        // A run came in between.
        let second = ids(page(runs(0..5), Some("1"), 3));
        assert_eq!(second, ("2 3 4".to_string(), None));
        assert_eq!(
            ids(page(runs(0..5), Some("gone"), 3)),
            (String::new(), None)
        );
    }
}
