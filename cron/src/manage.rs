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
use serde_json::{Value, json};
use std::time::Duration;

use crate::bus::Outgoing;
use crate::definition::{self, Authority, Missed, Overlap, Refusal, Wanted, Work};
use crate::keeper;
use crate::keeper::{
    Ask, ChangeEvent, Keeper, Kept, ON_RUN_FN, ON_SCHEDULE_CHANGED_FN, RunEvent, Started, Written,
};
use crate::log::{Asker, Hour, Run, RunStatus, Totals};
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

pub const GET_DESCRIPTION: &str = "One schedule, as cron::schedules::list has it, with the input its target is called with: \
     { schedule, durable? }. An agent's call gets no input of a schedule that is not its chat's \
     (redacted: true).";

pub const CREATE_DESCRIPTION: &str = "Save a schedule that calls a function, or starts an agent, at the times of a cron expression: \
     { id?, name, expression, timezone?, target: { function_id, input? } | { agent: { prompt, \
     model?, profile?, session_id? } }, missed?: 'skip' | 'run_once', overlap?: 'skip' | 'queue', \
     timeout_ms?, max_fires?, expires_at? } -> { schedule, durable }. With id (32 hexadecimal \
     digits in lower case), asking again answers the schedule it made: safe after \
     OUTCOME_UNKNOWN. The expression has 6 fields \
     (sec min hour day month weekday; a 7th year field is accepted) and is read in timezone (an \
     IANA name, default UTC). It is kept in the state worker and survives restarts; each \
     scheduled time runs at most once, unless the clock is put back. durable is false when State keeps everything in memory. \
     Check the times first with cron::schedules::preview.";

pub const UPDATE_DESCRIPTION: &str = "Change some fields of a saved schedule: { id, revision?, …the fields of \
     cron::schedules::create } -> { schedule, durable }. max_fires: null and expires_at: null take \
     the limit away. With revision, it fails with REVISION_CONFLICT when the schedule changed \
     since it was read.";

pub const PAUSE_DESCRIPTION: &str =
    "Stop a saved schedule from firing, and keep it: { id } -> { schedule, durable }.";

pub const RESUME_DESCRIPTION: &str = "Have a paused schedule fire again, from its next time on: { id, revision? } -> { schedule, \
     durable }. What passed while it was paused was not missed. With revision, it fails with \
     REVISION_CONFLICT when the schedule changed since it was read.";

pub const SKIP_DESCRIPTION: &str = "Have a saved schedule not run at its next time, and run as usual after it: { id, scheduled_at, \
     undo? } -> { schedule, durable }. scheduled_at is that time, epoch ms: the schedule's \
     next_at. Then its skipped_at is that time and its next_at the one after. One time at a \
     time; undo: true runs it after all. INVALID_SKIP when it is not the next time or the \
     schedule is paused, TOO_LATE once it has come.";

pub const DELETE_DESCRIPTION: &str = "Delete a saved schedule and its history: { id } -> { deleted: true, id }. A run in progress \
     goes on.";

pub const RUN_DESCRIPTION: &str = "Run a saved schedule now, whether or not it is paused: { id } -> { run }, as soon as the run \
     starts. Read how it went with cron::runs::list. ALREADY_RUNNING while a run is in progress.";

pub const RUNS_LIST_DESCRIPTION: &str = "What a schedule did, the newest first: { id, limit?, before? } -> { id, origin, owner, \
     totals?, hours?, runs, before? }. A run has status 'running' | 'ok' | 'failed' | 'blocked' | \
     'interrupted' | 'skipped' | 'missed', with error when it did not go well, and skipped_by \
     when somebody asked to skip it; its id is its trace's. A schedule that fires more than once a minute counts its good runs in hours. For \
     one in code or from a chat, runs are the ticks sent since the worker started: 'sent' means \
     that how it went is not known, never that it went well.";

pub const ON_RUN_DESCRIPTION: &str = "A run of a saved schedule started, ended, or was skipped or missed: { schedule_id, run: { id, \
     status, scheduled_at?, started_at?, took_ms?, late?, count?, until?, on_request? } }. One without \
     scheduled_at was asked for by hand. Anybody may observe it, so it does not say the \
     schedule's name, why a run failed or the chat it went to: read those with \
     cron::schedules::get and cron::runs::list. Only the cron worker calls it.";

pub const ON_SCHEDULE_CHANGED_DESCRIPTION: &str = "A schedule was made, changed or deleted: { change: 'created' | 'updated' | 'paused' | \
     'resumed' | 'skipped' | 'unskipped' | 'deleted', id, revision?, enabled?, next_at?, \
     skipped_at? }, or { change: 'ready' } once the saved ones were read. Anybody may observe it, so it does not say the rest: read it with \
     cron::schedules::get. Only the cron worker calls it.";

const DEFAULT_RUNS: usize = 50;
const MAX_RUNS: usize = 200;

/// Tells a `null` from a missing field.
fn sent<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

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
    /// What it asks the keeper for, and who makes it: `caller` names the
    /// calling worker when the request does not.
    pub fn wanted(
        self,
        session: Option<String>,
        caller: impl FnOnce() -> Option<String>,
    ) -> (Wanted, String) {
        let created_by = if self.authority.is_some() {
            "agent".to_string()
        } else {
            self.created_by
                .filter(|name| !name.trim().is_empty())
                .or_else(caller)
                .unwrap_or_else(|| "unknown".to_string())
        };
        let wanted = Wanted {
            name: Some(self.name),
            expression: Some(self.expression),
            timezone: self.timezone,
            target: Some(self.target),
            enabled: self.enabled,
            missed: self.missed,
            overlap: self.overlap,
            timeout_ms: self.timeout_ms,
            max_fires: Some(self.max_fires),
            expires_at: Some(self.expires_at),
            authority: Some(self.authority.map(|by| by.of_session(session))),
            activity_context: None,
        };
        (wanted, created_by)
    }
}

impl UpdateRequest {
    /// Whether what the schedule calls after it has an authority of its own,
    /// or the one it had.
    fn answers(&self) -> bool {
        match &self.authority {
            None => self.target.is_none(),
            Some(sent) => sent.is_some(),
        }
    }

    /// The change it asks the keeper for.
    pub fn wanted(self, session: Option<String>) -> Wanted {
        Wanted {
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
            // A change keeps the project it was made in.
            activity_context: None,
        }
    }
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
    /// An id for it, so that asking again after an answer that was lost does
    /// not make two: 32 hexadecimal digits in lower case, a new UUID without
    /// its hyphens. Default one made here.
    #[serde(default)]
    pub id: Option<String>,
    /// What to call it, up to 120 characters.
    pub name: String,
    /// Cron expression (6 fields: sec min hour day month weekday; a 7th year
    /// field is accepted).
    pub expression: String,
    /// The IANA timezone the expression is read in. Default UTC.
    #[serde(default)]
    pub timezone: Option<String>,
    /// What each run does: calls a function, or starts an agent.
    pub target: Work,
    /// Default true.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// What to do about fires that passed while the engine was off. Default
    /// `skip`.
    #[serde(default)]
    pub missed: Option<Missed>,
    /// What to do about a fire while a run is in progress. Default `skip`.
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
    pub id: String,
    /// The revision the change was made over: refused when it is another by
    /// now.
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub expression: Option<String>,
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

/// Asks the local control plane whether a harness session acts as the
/// person (ARCHITECTURE-empresa A22 a).
const ACTS_AS_FN: &str = "control-plane::authority::of";

/// Whether the control plane's answer says the session acts as the person.
fn acts_as_person(answer: &Value) -> bool {
    answer["acts_as"] == "person"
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
    /// The chat of the agent whose call this is, as [`checked_agent`] says.
    /// A call the harness did not check is the person's when the control
    /// plane says its session is one of the person's conversations (the
    /// machine's chat, the terminal, iii cloud's chat): they act as the
    /// person ("liberar tudo", D-38, L21). Any other stays refused, and so
    /// does every one without a control plane to ask.
    async fn agent(&self) -> Result<Option<String>, Error> {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        let refusal = match checked_agent(metadata.as_ref()) {
            Err(refusal) => refusal,
            agent => return agent,
        };
        let session = metadata
            .as_ref()
            .and_then(|metadata| metadata[SESSION_STAMP].as_str());
        match session {
            Some(session) if self.acts_as_person(session).await => Ok(None),
            _ => Err(refusal),
        }
    }

    async fn acts_as_person(&self, session: &str) -> bool {
        let ask = Outgoing::new(
            ACTS_AS_FN,
            json!({ "session_id": session }),
            Duration::from_secs(5),
        );
        self.keeper
            .bus()
            .call(ask)
            .await
            .is_ok_and(|answer| acts_as_person(&answer))
    }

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
        let session = self.agent().await?;
        refuse_unanswered(session.as_deref(), request.authority.is_some())?;
        refuse_unknown(&request.unknown)?;
        let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
        let id = request.id.clone();
        let (mut wanted, created_by) = request.wanted(session, caller);
        // Where it was made: an agent's chat sends its project and its tree.
        let context = iii_activity::ExecutionContext::current();
        wanted.activity_context = (!context.is_empty()).then_some(context);
        let written = self.keeper.create(id, wanted, created_by).await?;
        self.answer(written, viewer)
    }

    async fn update(&self, request: UpdateRequest) -> Result<ScheduleResponse, Error> {
        let session = self.agent().await?;
        refuse_unanswered(session.as_deref(), request.answers())?;
        refuse_unknown(&request.unknown)?;
        let viewer = schedules::viewer(request.viewer_timezone.as_deref())?;
        let (id, revision) = (request.id.clone(), request.revision);
        let written = self
            .keeper
            .update(&id, revision, request.wanted(session))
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
        if let Some(ticks) = self.schedules.sent(&request.id).await? {
            let runs = ticks
                .sent
                .iter()
                .map(|tick| Run {
                    started_at: Some(tick.at.timestamp_millis()),
                    ..Run::new(
                        tick.id.clone(),
                        RunStatus::Sent,
                        tick.scheduled.map(|at| at.timestamp_millis()),
                    )
                })
                .collect();
            let (mut runs, before) = page(runs, before, limit);
            self.schedules.went(&request.id, &ticks, &mut runs).await;
            return Ok(RunsResponse {
                id: request.id,
                origin: ticks.origin,
                owner: ticks.owner,
                totals: None,
                hours: Vec::new(),
                runs,
                before,
                redacted: false,
            });
        }
        let Kept { definition, log } = self.keeper.get(&request.id)?;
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
                async move {
                    let $request = sent.read()?;
                    $answer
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
                manager.agent().await?;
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
            let agent = manager.agent().await?;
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
    fn only_the_control_planes_person_makes_an_unchecked_call_the_persons() {
        assert!(acts_as_person(&json!({ "acts_as": "person" })));
        assert!(!acts_as_person(&json!({ "acts_as": "agent" })));
        assert!(!acts_as_person(&json!({})));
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
