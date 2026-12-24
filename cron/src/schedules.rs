//! The read side of the Cron app: what runs, when, and what an expression
//! would do.
//!
//! - [`LIST_FN`] lists the schedules: the saved ones
//!   ([`crate::keeper`]), and the observers of `cron::on-tick`, as the engine
//!   reports them, that this worker runs a job for;
//! - [`FIRES_FN`] gives their fires in a window, or a band for one with too
//!   many;
//! - [`PREVIEW_FN`] reads an expression in a timezone before it exists;
//! - [`OPTIONS_FN`] names the saved ones, for a Home widget's form.
//!
//! Each schedule says where it comes from ([`Origin`]). A reader that knows
//! one origin reads the others: they differ in what is known of them, not in
//! shape.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Duration, TimeZone, Utc};
use chrono_tz::Tz;
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallRequest, Doc, Filter, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agents::{self, AGENTS_DESCRIPTION, AGENTS_FN, AgentsRequest, AgentsResponse};
use crate::bus::{Bus, EngineBus, Outgoing};
use crate::cadence::{Cadence, Fires, widest_gap};
use crate::definition::{Authority, Definition, Missed, Overlap, Work, codes::NO_FUTURE_FIRE};
use crate::describe::{Description, Viewer, describe, describe_for};
use crate::fire::{FUNCTION_INFO_FN, chat_of};
use crate::keeper::{Broken, Keeper, Kept};
use crate::log::{Asker, Run, RunStatus};
use crate::on_tick::{ON_TICK_FN, codes as tick_codes};
use crate::past::past;
use crate::reader::serve;
use crate::scheduler::{Scheduler, Sent};
use crate::went::{self, Calls};
use crate::zone::{self, Clock};

pub const LIST_FN: &str = "cron::schedules::list";
pub const FIRES_FN: &str = "cron::schedules::fires";
pub const PREVIEW_FN: &str = "cron::schedules::preview";
pub const OPTIONS_FN: &str = "cron::schedules::options";

pub const LIST_DESCRIPTION: &str = "Every schedule this worker runs: { store, durable?, clock, \
     schedules: [{ id, origin: 'saved' | 'code' | 'chat', name?, owner, target?, expression, \
     timezone, description, per_day, enabled, next_at?, since, ends_at?, fires, failed, dropped, \
     filtered, broken?, internal? }] }, the next to run first. internal marks a schedule in code \
     whose function is its worker's own housekeeping. A saved one (cron::schedules::create) also has last?, \
     skipped_at? (the next time, when somebody asked to skip it; next_at is the one after) and \
     skipped_by? ({ name, session_id? }), \
     last_failed?, fired, running, running_ids?, missed, overlap, timeout_ms, max_fires?, expires_at?, authority?, revision, \
     created_by, created_at and updated_at. store is 'ready', 'starting' or 'none' (no state \
     worker, nothing can be saved). Times are epoch ms. description is structured ({ kind: 'every' | 'daily' | \
     'weekdays' | 'weekly' | 'once' | 'custom', … }), on the clock of viewer_timezone (an IANA \
     name, default UTC) when that says the same thing. An agent's call gets less of a schedule \
     that is not its chat's, with redacted: true.";

pub const FIRES_DESCRIPTION: &str = "When each schedule fires in [from, to) (epoch ms): { clock, \
     schedules: [{ id, fires: [ms], runs? }] }, or { id, band: { every_ms, count, spans: [{ from, \
     to }] }, runs? } for one with more than max_per_schedule (default 200). Past fires start \
     where this worker began to run the schedule. runs: what happened to a saved one in the \
     window and did not simply go well, [{ id, at, status, count?, until?, skipped_by? }]. A time \
     somebody asked to skip is not one of fires. known_from: what a saved one did before it is \
     not known any more.";

pub const PREVIEW_DESCRIPTION: &str = "What an expression would do, read in a timezone (default \
     UTC): { clock, fires: [ms], description, per_day, clashes: [{ id, origin, name?, owner, at \
     }] }, the next count fires (default 5) and the schedules that start in the same second as \
     it in the next 400 days. Creates nothing. INVALID_CRON_EXPRESSION when it does not parse, \
     NO_FUTURE_FIRE when it never fires again.";

pub const OPTIONS_DESCRIPTION: &str = "The saved schedules a widget of the iii app can show, by name: \
     { options: [{ value, label, detail? }] }, value 'any' first, for whichever runs. The app \
     asks when a person sets the widget up.";
/// What a widget shows when no schedule was picked for it.
const ANY_SCHEDULE: &str = "any";
/// As many as a form takes (the app's `maxWidgetParamOptions`).
const MAX_OPTIONS: usize = 64;

/// The harness's delivery hop, the target of every observer an agent makes.
pub(crate) const HARNESS_DELIVER_FN: &str = "harness::observer::deliver";

const OBSERVERS_LIST_FN: &str = "engine::observers::list";
const ENGINE_TIMEOUT_MS: u64 = 10_000;
/// Whose each chat's schedule is, as the harness knows it.
const HARNESS_LIST_FN: &str = "harness::observers::list";
/// Without its answer a chat's schedule shows without a name.
const HARNESS_TIMEOUT_MS: u64 = 1_500;

/// What [`LIST_FN`]'s clock covers, around now.
const CLOCK_BEHIND: Duration = Duration::days(35);
const CLOCK_AHEAD: Duration = Duration::days(400);
/// How far, at either side, a listed time may stretch it.
const CLOCK_FARTHEST: Duration = Duration::days(100 * 366);

const DEFAULT_MAX_PER_SCHEDULE: usize = 200;
const MAX_PER_SCHEDULE: usize = 2000;
const MAX_WINDOW: Duration = Duration::days(400);
const DEFAULT_PREVIEW: usize = 5;
const MAX_PREVIEW: usize = 100;

/// A schedule that fires this many times on a day it runs, every hour, or more
/// is always starting together with something: it takes no part in clashes. The
/// app draws the line at the same place (native-ui/src/model/words.ts).
pub const PER_DAY_TOO_OFTEN_TO_CLASH: u64 = 24;

/// How many fires are tried against an observer's filters before giving up on
/// finding one they accept.
const FILTER_SCAN: usize = 2000;

/// How far ahead two schedules are looked at for a time they share.
const CLASH_AHEAD: Duration = Duration::days(400);

pub mod codes {
    /// The timezone is not an IANA name.
    pub const INVALID_TIMEZONE: &str = "INVALID_TIMEZONE";
    /// `from` is not before `to`, or the window is too long or out of range.
    pub const INVALID_WINDOW: &str = "INVALID_WINDOW";
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// The IANA timezone the reader lives in (`America/Sao_Paulo`): what
    /// `clock` describes, and the clock descriptions are written on when that
    /// changes nothing of what they say. Default UTC.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    pub store: Store,
    /// Whether saved schedules outlive the state worker, as its last write
    /// said: `false` when it keeps everything in memory. Absent before the
    /// first write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable: Option<bool>,
    /// The reader's clock, from 35 days ago to 400 days ahead, and over every
    /// time in `schedules`.
    pub clock: Clock,
    /// The next to run first, then the ones with nothing to come.
    pub schedules: Vec<ScheduleRow>,
}

/// Whether schedules can be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Store {
    /// The state worker is not on this engine, so none can be saved: every
    /// schedule belongs to the worker or the chat that made it.
    None,
    /// The state worker has not answered yet, or stopped answering.
    Starting,
    Ready,
}

/// Where a schedule comes from, which is also who makes it exist again after
/// a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Made with `cron::schedules::create`: this worker keeps it, runs it and
    /// knows how each run went.
    Saved,
    /// A worker observes `cron::on-tick` with one of its functions.
    Code,
    /// An agent made it from a chat, through `harness::observe`.
    Chat,
}

/// Who a schedule belongs to: a worker by its name, a chat, a person, or an
/// agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Owner {
    pub kind: OwnerKind,
    /// The worker's name, or the chat's title. Absent for a chat until the
    /// harness can say whose observer it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The session of the chat, or of the chat whose agent it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Since when, epoch ms, if another had it before: its runs until then
    /// were theirs. For who may read what.
    #[serde(skip)]
    pub(crate) since: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    Worker,
    Chat,
    Person,
    /// An agent chose what it calls: the harness checks each run.
    Agent,
}

/// What a schedule runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum RowTarget {
    /// Sends a message to an agent.
    Agent { agent: AgentRow },
    /// Calls a function.
    Function(Target),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    pub function_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// What it is called with. Only in `cron::schedules::get`'s answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentRow {
    /// Only in `cron::schedules::get`'s answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The chat chosen for it. Absent when it makes one of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The chat that gets the message, chosen or its own, which exists from
    /// its first run on. Not to be sent back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The folder it works in: a change of the target sends it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// Who checks a saved schedule's runs. The grant itself is never answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthorityRow {
    /// `harness`.
    pub via: String,
}

/// What only a saved schedule has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SavedRow {
    /// Goes up by one at each change. Send it back to
    /// `cron::schedules::update` to change only what was read.
    pub revision: u64,
    pub missed: Missed,
    pub overlap: Overlap,
    pub timeout_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fires: Option<u64>,
    /// Of its scheduled times, how many ran: what `max_fires` counts. A run
    /// asked for by hand is none.
    pub fired: u64,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<AuthorityRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    /// Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    /// The latest run that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Run>,
    /// The latest that went wrong (`failed`, `blocked` or `interrupted`),
    /// however many went well since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failed: Option<Run>,
    /// Runs in progress.
    pub running: u64,
    /// Their ids: whoever hears of a run by its event knows whether it is one
    /// of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running_ids: Vec<String>,
    /// The next time, when somebody asked to skip it
    /// (`cron::schedules::skip`). `next_at` is after it. Epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_at: Option<i64>,
    /// Who asked to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_by: Option<Asker>,
}

impl SavedRow {
    fn of(kept: &Kept, now: DateTime<Utc>) -> Self {
        let Kept { definition, log } = kept;
        let (skipped_at, skipped_by) = kept.skip(now).map(|skip| (skip.at, skip.by)).unzip();
        Self {
            revision: definition.revision,
            missed: definition.missed,
            overlap: definition.overlap,
            timeout_ms: definition.timeout_ms,
            max_fires: definition.max_fires,
            fired: log.fired,
            expires_at: definition.expires_at,
            authority: definition.authority.as_ref().map(|_| AuthorityRow {
                via: "harness".to_string(),
            }),
            created_by: Some(definition.created_by.clone()),
            created_at: Some(definition.created_at),
            updated_at: Some(definition.updated_at),
            last: log.latest.clone(),
            last_failed: log.latest_wrong.clone(),
            running: log.active.len() as u64,
            running_ids: log.active.iter().map(|run| run.id.clone()).collect(),
            skipped_at,
            skipped_by,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleRow {
    /// A saved schedule's own. For the others the observer's: a new one each
    /// time a worker observes again, so not a name to remember one by.
    pub id: String,
    pub origin: Origin,
    /// What to call it: the name a saved one was given, the function of one in
    /// code, what an agent called its own or else the chat's title. Absent when
    /// nothing is known that a person would recognise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub owner: Owner,
    /// Absent when a fire goes to the chat that made it, and for a broken one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<RowTarget>,
    pub expression: String,
    /// The timezone the expression is read in. Observers' are always UTC.
    pub timezone: String,
    pub description: Description,
    /// How many times it fires on a day it fires on.
    pub per_day: u64,
    /// Whether its fires run. `false` while it is paused, or its worker is
    /// away.
    pub enabled: bool,
    /// The next fire that will run, epoch ms. Absent when there is none to
    /// come, it is not enabled, or it is a saved one and `store` is `none`:
    /// without State it does not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<i64>,
    /// When this worker began to run it, or it was saved, epoch ms: nothing
    /// fired before.
    pub since: i64,
    /// When it ends by itself, epoch ms, whatever `max_fires` is left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<i64>,
    /// Runs started since it was made: a saved one's as this worker counts
    /// them, the others' as the engine does.
    pub fires: u64,
    /// Of those, the ones that did not complete.
    pub failed: u64,
    /// Fires that started no run: skipped or missed, for a saved one.
    pub dropped: u64,
    /// Whether its filters skip some of the expression's fires. `next_at` and
    /// listed fires leave those out; a band does not.
    pub filtered: bool,
    /// Why a saved one cannot run: what is stored for it is not a schedule
    /// this worker can read. It can only be deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broken: Option<String>,
    /// An agent reads it from another chat than its owner's: what it runs is
    /// called with, who made it and why a run failed are left out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
    /// A worker's own housekeeping: one in code whose function it marks
    /// `internal`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    #[serde(flatten)]
    pub saved: Option<SavedRow>,
}

impl ScheduleRow {
    /// Every time in it, epoch ms. Its runs are between the first and now.
    fn times(&self) -> impl Iterator<Item = i64> + use<> {
        let skipped_at = self.saved.as_ref().and_then(|saved| saved.skipped_at);
        [Some(self.since), self.next_at, self.ends_at, skipped_at]
            .into_iter()
            .flatten()
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FiresRequest {
    /// Start of the window, epoch ms.
    pub from: i64,
    /// End of the window, epoch ms, not in it. At most 400 days after `from`.
    pub to: i64,
    /// A schedule with more fires than this comes back as a band. Default
    /// 200, at most 2000.
    #[serde(default)]
    pub max_per_schedule: Option<usize>,
    /// Only these schedules. Default all.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    /// The IANA timezone `clock` describes. Default UTC.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FiresResponse {
    /// The reader's clock over the window.
    pub clock: Clock,
    /// In the order of `cron::schedules::list`.
    pub schedules: Vec<ScheduleFires>,
}

/// One schedule's fires: `fires` or `band`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleFires {
    pub id: String,
    /// Each fire, epoch ms, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fires: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<BandRow>,
    /// Of a saved schedule, what happened in the window and did not simply go
    /// well, in order: anything but `ok`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Mark>,
    /// Of a saved schedule, what it did before this, epoch ms, is not known
    /// any more: its history is not that long. Absent when the whole window
    /// is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_from: Option<i64>,
    /// As in `cron::schedules::list`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
    /// For who may read what.
    #[serde(skip)]
    pub(crate) owner: Option<Owner>,
}

/// A run worth a mark of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mark {
    /// The run's.
    pub id: String,
    /// Its scheduled time, or when it started if it was asked for by hand.
    /// Epoch ms.
    pub at: i64,
    pub status: RunStatus,
    /// How many fires it stands for, when more than one was missed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// The last of them, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    /// Who asked to skip it. Absent for one skipped because the run before it
    /// was still in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_by: Option<Asker>,
}

/// More fires than asked for, as the stretches they fill.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BandRow {
    /// The time between two fires, on average inside the spans: exact for a
    /// description of kind `every`.
    pub every_ms: i64,
    /// How many fires the window holds.
    pub count: u64,
    /// The first and the last fire of each stretch. A gap narrower than the
    /// window divided by `max_per_schedule` does not break one.
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Span {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PreviewRequest {
    /// Cron expression (6 fields: sec min hour day month weekday; a 7th year
    /// field is accepted).
    pub expression: String,
    /// The IANA timezone the expression is read in. Default UTC.
    #[serde(default)]
    pub timezone: Option<String>,
    /// How many fires to compute. Default 5, at most 100.
    #[serde(default)]
    pub count: Option<usize>,
    /// A schedule to leave out of `clashes`: the one being looked at.
    #[serde(default)]
    pub except: Option<String>,
    /// The IANA timezone `clock` describes. Default `timezone`.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreviewResponse {
    /// The reader's clock from now to the last fire.
    pub clock: Clock,
    /// The next fires, epoch ms. Fewer than asked for when it ends.
    pub fires: Vec<i64>,
    /// On the clock of `timezone`.
    pub description: Description,
    /// How many times it fires on a day it fires on.
    pub per_day: u64,
    /// The schedules that start in the same second as it at some time in the
    /// next 400 days, with the first one. Those that fire 24 times a day or
    /// more are left out, and an expression that does has none.
    pub clashes: Vec<Clash>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clash {
    pub id: String,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub owner: Owner,
    /// Epoch ms.
    pub at: i64,
    /// As in `cron::schedules::list`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct OptionsRequest {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OptionsResponse {
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Choice {
    /// A saved schedule's id, or `any`.
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `any`, then the schedules by name.
fn choices(mut saved: Vec<Kept>) -> OptionsResponse {
    saved.sort_by_cached_key(|Kept { definition, .. }| {
        (definition.name.to_lowercase(), definition.id.clone())
    });
    let any = Choice {
        value: ANY_SCHEDULE.to_string(),
        label: "Any schedule".to_string(),
        detail: None,
    };
    let each = saved.into_iter().map(|Kept { definition, .. }| Choice {
        detail: Some(format!("{} {}", definition.expression, definition.timezone)),
        value: definition.id.clone(),
        label: definition.name.clone(),
    });
    OptionsResponse {
        options: std::iter::once(any).chain(each).take(MAX_OPTIONS).collect(),
    }
}

pub(crate) fn refused(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

/// The clock a caller reads times on: `INVALID_TIMEZONE` when it names none,
/// asked before anything is changed.
pub fn viewer(name: Option<&str>) -> Result<Tz, Error> {
    timezone(name, Tz::UTC)
}

fn timezone(name: Option<&str>, default: Tz) -> Result<Tz, Error> {
    let Some(name) = name else {
        return Ok(default);
    };
    zone::parse(name).ok_or_else(|| {
        refused(
            codes::INVALID_TIMEZONE,
            format!("'{name}' is not an IANA timezone name, such as America/Sao_Paulo"),
        )
    })
}

fn instant(ms: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(ms).single()
}

/// An observer of `cron::on-tick` as `engine::observers::list` reports it.
#[derive(Debug, Clone, Deserialize)]
struct ObserverInfo {
    id: String,
    function_id: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    filters: Value,
    target: Target,
    #[serde(default)]
    worker: ObservingWorker,
    state: String,
    #[serde(default)]
    fires: u64,
    #[serde(default)]
    dropped: BTreeMap<String, u64>,
    #[serde(default)]
    activation_failures: BTreeMap<String, u64>,
    #[serde(default)]
    max_fires: Option<u64>,
    #[serde(default)]
    expires_in_ms: Option<i64>,
    #[serde(default)]
    created_at_ms: i64,
}

/// The chat an observer belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chat {
    pub(crate) session_id: String,
    /// What the harness calls the observer.
    pub(crate) observer_id: Option<String>,
    title: Option<String>,
    /// What the agent called this observer.
    label: Option<String>,
    /// The function each fire calls. `None` when it wakes the chat.
    calls: Option<String>,
    /// It ends after a number of runs.
    pub(crate) limited: bool,
}

impl Chat {
    /// The name of its schedule, in the list and in the activity.
    pub(crate) fn schedule_name(&self) -> Option<&str> {
        self.label.as_deref().or(self.title.as_deref())
    }
}

/// Each chat's observers of `cron::on-tick`, by the engine's id for them,
/// from `harness::observers::list`.
pub(crate) fn chats(listing: &Value) -> HashMap<String, Chat> {
    let text = |row: &Value, key: &str| {
        row[key]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
    };
    listing["observers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let chat = Chat {
                session_id: text(row, "session_id")?,
                observer_id: text(row, "observer_id"),
                title: text(row, "title"),
                label: text(row, "label"),
                calls: text(row, "target"),
                limited: row["once"] == true || row["max_fires"].is_u64(),
            };
            Some((text(row, "engine_observer_id")?, chat))
        })
        .collect()
}

/// Whose each chat's schedule is, by the engine's id of its observer. `None` with a harness that
/// does not say, or takes too long.
pub(crate) async fn whose(iii: &IIIClient) -> Option<HashMap<String, Chat>> {
    let asked = iii
        .call(CallRequest {
            timeout_ms: Some(HARNESS_TIMEOUT_MS),
            ..CallRequest::new(HARNESS_LIST_FN, json!({ "function_id": ON_TICK_FN }))
        })
        .await;
    match asked {
        Ok(listing) => Some(chats(&listing)),
        Err(error) => {
            tracing::debug!(%error, "the harness did not say whose its schedules are");
            None
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct ObservingWorker {
    #[serde(default)]
    worker_name: Option<String>,
    #[serde(default)]
    worker_id: Option<String>,
}

/// A schedule with what its fires are computed from.
struct Planned {
    id: String,
    origin: Origin,
    name: Option<String>,
    owner: Owner,
    target: Option<RowTarget>,
    expression: String,
    cadence: Cadence,
    /// The observer's filters, when they leave some ticks out.
    filter: Option<Filter>,
    /// The fire to come that somebody asked to skip.
    skipped: Option<DateTime<Utc>>,
    enabled: bool,
    /// There is no State to write its fires in, so none runs.
    stopped: bool,
    since: DateTime<Utc>,
    /// When it ends by itself.
    expires: Option<DateTime<Utc>>,
    /// Nothing fires from here on: it expired, or used up its fires.
    ends: Option<DateTime<Utc>>,
    fires: u64,
    failed: u64,
    dropped: u64,
    /// The whole of a saved one.
    kept: Option<Kept>,
}

/// Whose a saved schedule is: the agent's that chose what it calls, or a
/// person's.
pub(crate) fn owner_of(authority: Option<&Authority>, since: Option<i64>) -> Owner {
    Owner {
        kind: match authority {
            Some(_) => OwnerKind::Agent,
            None => OwnerKind::Person,
        },
        name: None,
        session_id: authority.and_then(|by| by.session_id().map(str::to_string)),
        since,
    }
}

impl Planned {
    /// A saved schedule. `None` when it cannot be read.
    fn saved(kept: Kept, now: DateTime<Utc>) -> Option<Self> {
        let Kept { definition, log } = &kept;
        let cadence = definition.cadence().ok()?;
        let totals = &log.totals;
        let failed = totals.failed + totals.blocked + totals.interrupted;
        let left = definition
            .max_fires
            .map(|max| max.saturating_sub(log.fired));
        let expires = definition.expires_at.and_then(instant);
        let mut planned = Self {
            id: definition.id.clone(),
            origin: Origin::Saved,
            name: Some(definition.name.clone()),
            owner: owner_of(definition.authority.as_ref(), definition.owned_since),
            target: Some(target_row(definition, false)),
            expression: definition.expression.clone(),
            cadence,
            filter: None,
            skipped: kept.skipped_at(now).and_then(instant),
            enabled: definition.enabled,
            stopped: false,
            since: instant(definition.created_at)?,
            expires,
            ends: expires,
            fires: totals.ok + failed + log.active.len() as u64,
            failed,
            dropped: totals.skipped + totals.missed,
            kept: Some(kept),
        };
        if let Some(left) = left {
            planned.end_after(left, now);
        }
        Some(planned)
    }

    /// `None` for an observer whose expression this worker does not run.
    fn from_observer(
        observer: ObserverInfo,
        running: &HashMap<String, DateTime<Utc>>,
        chats: &HashMap<String, Chat>,
        now: DateTime<Utc>,
    ) -> Option<Self> {
        let retained_at = *running.get(&observer.id)?;
        let expression = observer.args.get("expression")?.as_str()?.to_string();
        // Observers' expressions are UTC.
        let cadence = Cadence::parse(&expression, Tz::UTC).ok()?;
        let created_at = instant(observer.created_at_ms)?;
        let from_chat = observer.target.function_id == HARNESS_DELIVER_FN;
        let (origin, name, owner, target) = if from_chat {
            let chat = chats.get(&observer.id);
            let name = chat.and_then(Chat::schedule_name).map(str::to_string);
            let owner = Owner {
                kind: OwnerKind::Chat,
                name: chat.and_then(|chat| chat.title.clone()),
                session_id: chat.map(|chat| chat.session_id.clone()),
                since: None,
            };
            let target = chat.and_then(|chat| chat.calls.clone()).map(|calls| {
                RowTarget::Function(Target {
                    function_id: calls,
                    namespace: None,
                    input: None,
                })
            });
            (Origin::Chat, name, owner, target)
        } else {
            let owner = Owner {
                kind: OwnerKind::Worker,
                name: observer.worker.worker_name.or(observer.worker.worker_id),
                session_id: None,
                since: None,
            };
            let name = Some(observer.target.function_id.clone());
            let target = Some(RowTarget::Function(observer.target));
            (Origin::Code, name, owner, target)
        };
        let expires = observer
            .expires_in_ms
            .and_then(Duration::try_milliseconds)
            .and_then(|lifetime| created_at.checked_add_signed(lifetime));
        let mut planned = Self {
            id: observer.id,
            origin,
            name,
            owner,
            target,
            expression,
            cadence,
            filter: Filter::from_normalized(&observer.filters)
                .ok()
                .filter(|filter| !filter.is_match_all()),
            skipped: None,
            enabled: observer.state == "active",
            stopped: false,
            since: created_at.max(retained_at),
            expires,
            ends: expires,
            fires: observer.fires,
            failed: observer.activation_failures.values().sum(),
            dropped: observer.dropped.values().sum(),
            kept: None,
        };
        if let Some(max_fires) = observer.max_fires {
            planned.end_after(max_fires.saturating_sub(observer.fires), now);
        }
        Some(planned)
    }

    /// It ends after `left` more runs. With filters the last of them is found
    /// among the next [`FILTER_SCAN`], and is not known further away.
    fn end_after(&mut self, left: u64, now: DateTime<Utc>) {
        let from = self.dealt_with(now);
        let last = if left == 0 {
            // None runs any more, however soon the next one would be.
            self.ends = Some(from);
            return;
        } else if self.filter.is_none() {
            let last = self.cadence.nth(left, from);
            let skips = |at: DateTime<Utc>| {
                self.skipped
                    .is_some_and(|skipped| from < skipped && skipped <= at)
            };
            match last {
                Some(at) if skips(at) => self.cadence.next(at),
                last => last,
            }
        } else if left <= FILTER_SCAN as u64 {
            (0..left).try_fold(from, |at, _| self.next(at))
        } else {
            None
        };
        if let Some(last) = last {
            let end = last + Duration::seconds(1);
            self.ends = Some(self.ends.map_or(end, |ends| ends.min(end)));
        }
    }

    /// Whether `fire` runs: nobody asked to skip it, and the observer's
    /// filters accept its tick. Only the tick is known here: a filter on
    /// anything else is taken to accept.
    fn accepts(&self, fire: DateTime<Utc>) -> bool {
        if self.skipped == Some(fire) {
            return false;
        }
        let Some(filter) = &self.filter else {
            return true;
        };
        let roots = filter.roots();
        if roots.caller || roots.metadata || roots.error {
            return true;
        }
        let at = fire.to_rfc3339();
        let tick = json!({
            "expression": self.expression,
            "scheduled_time": at,
            "actual_time": at,
        });
        filter.matches(&Doc {
            input: Some(&tick),
            output: Some(&tick),
            ..Doc::default()
        })
    }

    /// No fire at or before it runs any more.
    fn dealt_with(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        self.kept.as_ref().map_or(now, |kept| kept.dealt_with(now))
    }

    /// The first fire after `after` that runs.
    fn next(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let mut at = after;
        for _ in 0..FILTER_SCAN {
            let fire = self.cadence.next(at)?;
            if self.ends.is_some_and(|ends| fire >= ends) {
                return None;
            }
            if self.accepts(fire) {
                return Some(fire);
            }
            at = fire;
        }
        None
    }

    /// Whether its fires run.
    fn runs(&self) -> bool {
        self.enabled && !self.stopped
    }

    /// The first time after now that it and `cadence` both fire at.
    fn meets(&self, cadence: &Cadence, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let last = now + CLASH_AHEAD;
        let mut mine = self.next_run(now)?;
        while mine <= last {
            // From one of mine to the first of its own that is not before it,
            // and back: what either does in between does not matter.
            let theirs = cadence.next(mine - Duration::seconds(1))?;
            if theirs == mine {
                return Some(mine);
            }
            mine = self.next(theirs - Duration::seconds(1))?;
        }
        None
    }

    /// Its fires in `[from, to)`, none of them before this worker ran it and
    /// none to come while it is not enabled.
    fn fires_in(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
        max: usize,
    ) -> Fires {
        let from = from.max(self.since);
        let mut to = self.ends.map_or(to, |ends| to.min(ends));
        if !self.enabled {
            to = to.min(now);
        }
        if to <= from {
            return Fires::Each(Vec::new());
        }
        if self.filter.is_none() {
            return self.cadence.fires(from, to, max);
        }
        match self.cadence.fires(from, to, FILTER_SCAN.max(max)) {
            Fires::Each(mut each) => {
                each.retain(|fire| self.accepts(*fire));
                if each.len() <= max {
                    Fires::Each(each)
                } else {
                    self.cadence.fires(from, to, max)
                }
            }
            Fires::Band(_) => self.cadence.fires(from, to, max),
        }
    }

    /// A saved schedule's: behind now the runs it made, as far as its history
    /// reaches, and ahead of now the ones its expression names.
    fn saved_fires(
        &self,
        kept: &Kept,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        now: DateTime<Utc>,
        max: usize,
    ) -> (Fires, Option<DateTime<Utc>>) {
        let armed = instant(kept.definition.armed_at).unwrap_or(self.since);
        let just = Duration::milliseconds(1);
        let mut past = past(
            &self.cadence,
            armed,
            &kept.log,
            (from, to.min(now + just)),
            max,
        );
        let ahead = from.max(self.dealt_with(now) + just);
        let end = self.ends.map_or(to, |ends| to.min(ends));
        if self.runs() && ahead < end {
            let mut fires = self.cadence.fires(ahead, end, max);
            if let Fires::Each(each) = &mut fires {
                each.retain(|fire| self.accepts(*fire));
            }
            past.parts.push(fires);
        }
        let fires = Fires::join(past.parts, widest_gap(from, to, max), max);
        (fires, past.known_from)
    }

    /// The runs of a saved schedule in `[from, to)` that did not simply go
    /// well.
    fn marks(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Mark> {
        let Some(Kept { log, .. }) = &self.kept else {
            return Vec::new();
        };
        let (from, to) = (from.timestamp_millis(), to.timestamp_millis());
        let mut marks: Vec<Mark> = log
            .active
            .iter()
            .chain(&log.runs)
            .filter(|run| run.status != RunStatus::Ok)
            .filter(|run| run.at() < to && run.until.unwrap_or(run.at()) >= from)
            .map(|run| Mark {
                id: run.id.clone(),
                at: run.at(),
                status: run.status,
                count: run.count,
                until: run.until,
                skipped_by: run.skipped_by.clone(),
            })
            .collect();
        marks.sort_by_key(|mark| mark.at);
        marks
    }

    fn row(&self, viewer: &Viewer, now: DateTime<Utc>) -> ScheduleRow {
        ScheduleRow {
            id: self.id.clone(),
            origin: self.origin,
            name: self.name.clone(),
            owner: self.owner.clone(),
            target: self.target.clone(),
            expression: self.expression.clone(),
            timezone: self.cadence.timezone().name().to_string(),
            description: describe_for(&self.cadence, viewer),
            per_day: self.cadence.per_day(),
            enabled: self.enabled,
            next_at: self.next_run(now).map(|next| next.timestamp_millis()),
            since: self.since.timestamp_millis(),
            ends_at: self.expires.map(|expires| expires.timestamp_millis()),
            fires: self.fires,
            failed: self.failed,
            dropped: self.dropped,
            filtered: self.filter.is_some(),
            broken: None,
            redacted: false,
            internal: false,
            saved: self.kept.as_ref().map(|kept| SavedRow::of(kept, now)),
        }
    }

    fn next_run(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.next(self.dealt_with(now)).filter(|_| self.runs())
    }
}

/// A saved one that cannot run, by what can be read of it.
fn broken_row(broken: &Broken) -> ScheduleRow {
    let text = |field: &str| broken.record[field].as_str().map(str::to_string);
    ScheduleRow {
        id: broken.id.clone(),
        origin: Origin::Saved,
        name: text("name"),
        owner: owner_of(broken.authority().as_ref(), None),
        target: None,
        expression: text("expression").unwrap_or_default(),
        timezone: text("timezone").unwrap_or_else(|| "UTC".to_string()),
        description: Description::Custom,
        per_day: 0,
        enabled: false,
        next_at: None,
        since: broken.record["created_at"].as_i64().unwrap_or_default(),
        ends_at: None,
        fires: 0,
        failed: 0,
        dropped: 0,
        filtered: false,
        broken: Some(broken.why.clone()),
        redacted: false,
        internal: false,
        saved: None,
    }
}

/// What a saved schedule runs; what it is called with only when `whole`.
fn target_row(definition: &Definition, whole: bool) -> RowTarget {
    match &definition.target {
        Work::Function(target) => RowTarget::Function(Target {
            function_id: target.function_id.clone(),
            namespace: target.namespace.clone(),
            input: whole.then(|| target.input.clone()),
        }),
        Work::Agent { agent } => RowTarget::Agent {
            agent: AgentRow {
                prompt: whole.then(|| agent.prompt.clone()),
                session_id: agent.session_id.clone(),
                chat: chat_of(definition),
                profile: agent.profile.clone(),
                model: agent.model.clone(),
                folder: whole.then(|| agent.folder.clone()).flatten(),
            },
        },
    }
}

/// The saved schedules, and the observers of an `engine::observers::list`
/// answer this worker runs, the next to fire first. An entry it cannot read
/// is left out, alone.
fn plan(
    (saved, store): (Vec<Kept>, Store),
    listing: &Value,
    running: &HashMap<String, DateTime<Utc>>,
    chats: &HashMap<String, Chat>,
    now: DateTime<Utc>,
) -> Vec<Planned> {
    let mut planned: Vec<Planned> = listing
        .get("observers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| serde_json::from_value::<ObserverInfo>(row.clone()).ok())
        .filter(|observer| observer.function_id == ON_TICK_FN)
        .filter_map(|observer| Planned::from_observer(observer, running, chats, now))
        .chain(
            saved
                .into_iter()
                .filter_map(|kept| Planned::saved(kept, now))
                .map(|schedule| Planned {
                    stopped: store == Store::None,
                    ..schedule
                }),
        )
        .collect();
    planned.sort_by_cached_key(|schedule| {
        let next = schedule.next_run(now);
        (
            next.is_none(),
            next,
            schedule.name.clone(),
            schedule.expression.clone(),
            schedule.id.clone(),
        )
    });
    planned
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The ticks sent to one observer of `cron::on-tick`.
pub struct TicksOf {
    pub origin: Origin,
    pub owner: Owner,
    /// The function each fire calls. `None` when it wakes a chat.
    calls: Option<String>,
    /// Another observer of the same ticks calls the same function.
    twin: bool,
    pub sent: Vec<Sent>,
}

/// What the functions read: the saved schedules, the engine's observers and
/// the jobs this worker runs for them.
pub struct Schedules {
    internal: Internal,
    iii: Arc<IIIClient>,
    scheduler: Arc<Scheduler>,
    keeper: Arc<Keeper>,
}

impl Schedules {
    pub fn new(iii: Arc<IIIClient>, scheduler: Arc<Scheduler>, keeper: Arc<Keeper>) -> Self {
        Self {
            internal: Internal::default(),
            iii,
            scheduler,
            keeper,
        }
    }

    async fn planned(&self, now: DateTime<Utc>) -> Result<Vec<Planned>, Error> {
        let listing = self
            .iii
            .call(CallRequest {
                timeout_ms: Some(ENGINE_TIMEOUT_MS),
                ..CallRequest::new(OBSERVERS_LIST_FN, json!({ "function_id": ON_TICK_FN }))
            })
            .await?;
        let running = self.scheduler.running().await;
        let from_chats = listing["observers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["target"]["function_id"] == json!(HARNESS_DELIVER_FN));
        let chats = if from_chats {
            whose(&self.iii).await.unwrap_or_default()
        } else {
            HashMap::new()
        };
        let (saved, store) = (self.keeper.all(), self.keeper.store());
        Ok(plan((saved, store), &listing, &running, &chats, now))
    }

    /// The answer about one saved schedule, with what it is called with.
    pub fn saved_row(&self, kept: &Kept, viewer: Option<&str>) -> Result<ScheduleRow, Error> {
        self.saved_row_in(kept, timezone(viewer, Tz::UTC)?)
    }

    pub fn saved_row_in(&self, kept: &Kept, viewer: Tz) -> Result<ScheduleRow, Error> {
        let now = Utc::now();
        let stopped = self.keeper.store() == Store::None;
        let mut row = Planned::saved(kept.clone(), now)
            .map(|schedule| {
                Planned {
                    stopped,
                    ..schedule
                }
                .row(&Viewer::new(viewer, now), now)
            })
            .ok_or_else(|| {
                refused(
                    tick_codes::INVALID_CRON_EXPRESSION,
                    "the saved schedule cannot be read",
                )
            })?;
        row.target = Some(target_row(&kept.definition, true));
        Ok(row)
    }

    /// One schedule of any origin.
    pub async fn get(&self, id: &str, viewer: Option<&str>) -> Result<ScheduleRow, Error> {
        let tz = timezone(viewer, Tz::UTC)?;
        let missing = match self.keeper.get(id) {
            Ok(kept) => return self.saved_row(&kept, viewer),
            Err(refusal) => refusal,
        };
        if let Some(broken) = self.keeper.broken().iter().find(|broken| broken.id == id) {
            return Ok(broken_row(broken));
        }
        let now = Utc::now();
        let mut row = self
            .planned(now)
            .await?
            .iter()
            .find(|schedule| schedule.id == id)
            .map(|schedule| schedule.row(&Viewer::new(tz, now), now))
            .ok_or_else(|| Error::from(missing))?;
        self.mark_internal(std::slice::from_mut(&mut row)).await;
        Ok(row)
    }

    async fn mark_internal(&self, rows: &mut [ScheduleRow]) {
        let bus = EngineBus::new(self.iii.clone());
        self.internal.mark(&bus, rows).await;
    }

    /// The ticks sent to the observer `id`, the newest first, and where it
    /// comes from, whose it is and what it calls. `None` when it is none of
    /// this worker's.
    pub async fn sent(&self, id: &str) -> Result<Option<TicksOf>, Error> {
        let Some(sent) = self.scheduler.sent(id).await else {
            return Ok(None);
        };
        let planned = self.planned(Utc::now()).await?;
        let called = |schedule: &Planned| match (&schedule.origin, &schedule.target) {
            (Origin::Code, Some(RowTarget::Function(target))) => Some(target.function_id.clone()),
            (Origin::Chat, _) => Some(HARNESS_DELIVER_FN.to_string()),
            _ => None,
        };
        Ok(planned
            .iter()
            .find(|schedule| schedule.id == id)
            .map(|schedule| TicksOf {
                twin: planned.iter().any(|other| {
                    other.id != id
                        && other.expression == schedule.expression
                        && called(other) == called(schedule)
                }),
                origin: schedule.origin,
                owner: schedule.owner.clone(),
                calls: match &schedule.target {
                    Some(RowTarget::Function(target)) => Some(target.function_id.clone()),
                    _ => None,
                },
                sent,
            }))
    }

    /// Says of each of `runs`, some of the `ticks` sent to the observer `id`,
    /// how it went.
    pub async fn went(&self, id: &str, ticks: &TicksOf, runs: &mut [Run]) {
        let calls = match (&ticks.origin, &ticks.calls) {
            (Origin::Chat, Some(function_id)) => Calls::ForChat(function_id),
            (_, Some(function_id)) => Calls::Function(function_id),
            (_, None) => Calls::WakesChat(ticks.owner.session_id.as_deref()),
        };
        let bus = EngineBus::new(self.iii.clone());
        went::tell(&bus, id, &calls, ticks.twin, runs).await;
    }

    pub async fn list(&self, request: ListRequest) -> Result<ListResponse, Error> {
        let viewer = timezone(request.viewer_timezone.as_deref(), Tz::UTC)?;
        let now = Utc::now();
        let planned = self.planned(now).await?;
        let mut answer = ListResponse {
            store: self.keeper.store(),
            durable: self.keeper.durable(),
            ..list_at(&planned, viewer, now)
        };
        self.mark_internal(&mut answer.schedules).await;
        let mut broken: Vec<_> = self.keeper.broken().iter().map(broken_row).collect();
        broken.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        answer.schedules.extend(broken);
        Ok(answer)
    }

    pub async fn fires(&self, request: FiresRequest) -> Result<FiresResponse, Error> {
        let viewer = timezone(request.viewer_timezone.as_deref(), Tz::UTC)?;
        let (from, to) = window(request.from, request.to)?;
        let now = Utc::now();
        let planned = self.planned(now).await?;
        let max = request
            .max_per_schedule
            .unwrap_or(DEFAULT_MAX_PER_SCHEDULE)
            .clamp(1, MAX_PER_SCHEDULE);
        Ok(FiresResponse {
            clock: Clock::over(viewer, now, from, to),
            schedules: planned
                .iter()
                .filter(|schedule| {
                    request
                        .ids
                        .as_ref()
                        .is_none_or(|ids| ids.contains(&schedule.id))
                })
                .map(|schedule| fires_row(schedule, from, to, now, max))
                .collect(),
        })
    }

    pub fn options(&self) -> OptionsResponse {
        choices(self.keeper.all())
    }

    pub async fn agents(&self) -> AgentsResponse {
        let saved: Vec<_> = self
            .keeper
            .all()
            .into_iter()
            .map(|kept| kept.definition)
            .collect();
        agents::ask(&self.iii, &saved).await
    }

    pub async fn preview(&self, request: PreviewRequest) -> Result<PreviewResponse, Error> {
        let now = Utc::now();
        let previewed = Previewed::of(&request, now)?;
        let planned = if previewed.cadence.per_day() >= PER_DAY_TOO_OFTEN_TO_CLASH {
            Vec::new()
        } else {
            self.planned(now).await?
        };
        Ok(previewed.against(&planned, request.except.as_deref(), now))
    }
}

/// Whether each function a schedule in code calls is marked `internal`, as the
/// engine said the first time it was asked.
#[derive(Default)]
struct Internal(Mutex<HashMap<(String, Option<String>), bool>>);

impl Internal {
    /// A function the engine does not answer for is not internal: in doubt the
    /// schedule shows, and it is asked about again.
    async fn mark(&self, bus: &dyn Bus, rows: &mut [ScheduleRow]) {
        for row in rows.iter_mut().filter(|row| row.origin == Origin::Code) {
            let Some(RowTarget::Function(target)) = &row.target else {
                continue;
            };
            let key = (target.function_id.clone(), target.namespace.clone());
            let known = lock(&self.0).get(&key).copied();
            if let Some(internal) = known {
                row.internal = internal;
                continue;
            }
            let mut request = json!({ "function_id": key.0 });
            if let Some(namespace) = &key.1 {
                request["namespace"] = json!(namespace);
            }
            let patience = std::time::Duration::from_millis(ENGINE_TIMEOUT_MS);
            let call = Outgoing::new(FUNCTION_INFO_FN, request, patience);
            if let Ok(info) = bus.call(call).await {
                row.internal = info["metadata"]["internal"] == json!(true);
                lock(&self.0).insert(key, row.internal);
            }
        }
    }
}

fn list_at(planned: &[Planned], viewer: Tz, now: DateTime<Utc>) -> ListResponse {
    let reader = Viewer::new(viewer, now);
    let schedules: Vec<_> = planned
        .iter()
        .map(|schedule| schedule.row(&reader, now))
        .collect();
    let listed = || schedules.iter().flat_map(ScheduleRow::times);
    let first = listed().min().and_then(instant).unwrap_or(now);
    let last = listed().max().and_then(instant).unwrap_or(now);
    let first = first.clamp(now - CLOCK_FARTHEST, now - CLOCK_BEHIND);
    let last = last.clamp(now + CLOCK_AHEAD, now + CLOCK_FARTHEST);
    ListResponse {
        store: Store::None,
        durable: None,
        clock: Clock::over(viewer, now, first, last),
        schedules,
    }
}

fn window(from: i64, to: i64) -> Result<(DateTime<Utc>, DateTime<Utc>), Error> {
    let invalid = |message: &str| refused(codes::INVALID_WINDOW, message);
    let (Some(start), Some(end)) = (instant(from), instant(to)) else {
        return Err(invalid("from and to are epoch milliseconds"));
    };
    if end <= start {
        return Err(invalid("from must be before to"));
    }
    if end - start > MAX_WINDOW {
        return Err(invalid("the window is at most 400 days long"));
    }
    if start < DateTime::UNIX_EPOCH {
        return Err(invalid("the window starts in 1970 at the earliest"));
    }
    Ok((start, end))
}

fn fires_row(
    schedule: &Planned,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    now: DateTime<Utc>,
    max: usize,
) -> ScheduleFires {
    let (fires, known_from) = match &schedule.kept {
        Some(kept) => schedule.saved_fires(kept, from, to, now, max),
        None => (schedule.fires_in(from, to, now, max), None),
    };
    let (fires, band) = match fires {
        Fires::Each(each) => (
            Some(each.iter().map(DateTime::timestamp_millis).collect()),
            None,
        ),
        Fires::Band(band) => (
            None,
            Some(BandRow {
                every_ms: band.every().num_milliseconds(),
                count: band.count,
                spans: band
                    .spans
                    .iter()
                    .map(|(first, last)| Span {
                        from: first.timestamp_millis(),
                        to: last.timestamp_millis(),
                    })
                    .collect(),
            }),
        ),
    };
    ScheduleFires {
        id: schedule.id.clone(),
        fires,
        band,
        runs: schedule.marks(from, to),
        known_from: known_from.map(|known| known.timestamp_millis()),
        redacted: false,
        owner: Some(schedule.owner.clone()),
    }
}

/// An expression being looked at, with its next fires.
struct Previewed {
    cadence: Cadence,
    viewer: Tz,
    fires: Vec<DateTime<Utc>>,
}

impl Previewed {
    fn of(request: &PreviewRequest, now: DateTime<Utc>) -> Result<Self, Error> {
        let tz = timezone(request.timezone.as_deref(), Tz::UTC)?;
        let viewer = timezone(request.viewer_timezone.as_deref(), tz)?;
        let invalid = |message: String| refused(tick_codes::INVALID_CRON_EXPRESSION, message);
        let cadence =
            Cadence::parse(&request.expression, tz).map_err(|error| invalid(error.to_string()))?;
        let count = request
            .count
            .unwrap_or(DEFAULT_PREVIEW)
            .clamp(1, MAX_PREVIEW);
        let fires: Vec<_> = std::iter::successors(cadence.next(now), |fire| cadence.next(*fire))
            .take(count)
            .collect();
        if fires.is_empty() {
            let why = format!(
                "cron expression '{}' has no future fire",
                request.expression
            );
            return Err(refused(NO_FUTURE_FIRE, why));
        }
        Ok(Self {
            cadence,
            viewer,
            fires,
        })
    }

    fn against(
        &self,
        planned: &[Planned],
        except: Option<&str>,
        now: DateTime<Utc>,
    ) -> PreviewResponse {
        let mut clashes: Vec<Clash> = planned
            .iter()
            .filter(|_| self.cadence.per_day() < PER_DAY_TOO_OFTEN_TO_CLASH)
            .filter(|other| other.cadence.per_day() < PER_DAY_TOO_OFTEN_TO_CLASH)
            .filter(|other| Some(other.id.as_str()) != except)
            .filter_map(|other| {
                let at = other.meets(&self.cadence, now)?;
                Some(Clash {
                    id: other.id.clone(),
                    origin: other.origin,
                    name: other.name.clone(),
                    owner: other.owner.clone(),
                    at: at.timestamp_millis(),
                    redacted: false,
                })
            })
            .collect();
        clashes.sort_by(|a, b| (a.at, &a.name, &a.id).cmp(&(b.at, &b.name, &b.id)));
        let last = self.fires.last().copied().unwrap_or(now);
        PreviewResponse {
            clock: Clock::over(self.viewer, now, now, last),
            fires: self.fires.iter().map(DateTime::timestamp_millis).collect(),
            description: describe(&self.cadence, now),
            per_day: self.cadence.per_day(),
            clashes,
        }
    }
}

/// Registers [`LIST_FN`], [`FIRES_FN`], [`PREVIEW_FN`], [`OPTIONS_FN`] and
/// [`AGENTS_FN`].
pub fn register(iii: &Arc<IIIClient>, schedules: Arc<Schedules>) -> Vec<FunctionRef> {
    let (list, fires, preview) = (schedules.clone(), schedules.clone(), schedules.clone());
    let (options, agents) = (schedules.clone(), schedules);
    vec![
        serve(
            iii,
            AGENTS_FN,
            AGENTS_DESCRIPTION,
            move |_: AgentsRequest| {
                let schedules = agents.clone();
                async move { Ok(schedules.agents().await) }
            },
        ),
        serve(iii, LIST_FN, LIST_DESCRIPTION, move |request| {
            let schedules = list.clone();
            async move { schedules.list(request).await }
        }),
        serve(iii, FIRES_FN, FIRES_DESCRIPTION, move |request| {
            let schedules = fires.clone();
            async move { schedules.fires(request).await }
        }),
        serve(iii, PREVIEW_FN, PREVIEW_DESCRIPTION, move |request| {
            let schedules = preview.clone();
            async move { schedules.preview(request).await }
        }),
        serve(
            iii,
            OPTIONS_FN,
            OPTIONS_DESCRIPTION,
            move |_: OptionsRequest| std::future::ready(Ok(options.options())),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cadence::tests::utc;

    mod edges;

    const ENGINE_START: DateTime<Utc> = DateTime::UNIX_EPOCH;

    fn now() -> DateTime<Utc> {
        utc(2026, 12, 20, 14, 26, 48)
    }

    fn ms(at: DateTime<Utc>) -> i64 {
        at.timestamp_millis()
    }

    /// A row of `engine::observers::list`, made two days ago, with `more`
    /// over it.
    fn observer(target: &str, expression: &str, more: Value) -> Value {
        let mut row = json!({
            "id": format!("observer-{target}"),
            "function_id": "cron::on-tick",
            "namespace": "default",
            "args": { "expression": expression },
            "filters": {},
            "target": { "function_id": target, "namespace": "default" },
            "capture": ["output"],
            "fires_on": ["success"],
            "worker": { "worker_id": "w-1", "worker_name": "acme-jobs" },
            "state": "active",
            "fires": 0,
            "dropped": {},
            "activation_failures": {},
            "max_in_flight": 10,
            "created_at_ms": ms(now() - Duration::days(2)),
        });
        for (key, value) in more.as_object().unwrap() {
            row[key] = value.clone();
        }
        row
    }

    fn planned(observers: &[Value]) -> Vec<Planned> {
        let running = observers
            .iter()
            .filter_map(|row| Some((row["id"].as_str()?.to_string(), ENGINE_START)))
            .collect();
        plan(
            (Vec::new(), Store::Ready),
            &json!({ "observers": observers }),
            &running,
            &HashMap::new(),
            now(),
        )
    }

    fn rows(observers: &[Value]) -> Vec<ScheduleRow> {
        list_at(&planned(observers), Tz::America__Sao_Paulo, now()).schedules
    }

    fn fires(observers: &[Value], from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<ScheduleFires> {
        planned(observers)
            .iter()
            .map(|schedule| fires_row(schedule, from, to, now(), 200))
            .collect()
    }

    /// Says of each function what it was told, and nothing of one it was not.
    struct Functions(Vec<(&'static str, Value)>, Mutex<Vec<String>>);

    impl Bus for Functions {
        fn call(&self, call: Outgoing) -> crate::bus::Answer<'_, Result<Value, Error>> {
            let asked = call.payload["function_id"].as_str().unwrap_or_default();
            lock(&self.1).push(asked.to_string());
            let answer = self.0.iter().find(|(id, _)| *id == asked);
            let answer = answer.map(|(_, info)| info.clone()).ok_or(Error::Timeout);
            Box::pin(std::future::ready(answer))
        }

        fn emit(&self, _: &'static str, _: Value) {}

        fn connected(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn a_workers_housekeeping_is_marked_internal() {
        let bus = Functions(
            vec![
                (
                    "harness::sweep-pending",
                    json!({ "metadata": { "internal": true } }),
                ),
                ("reports::daily", json!({})),
            ],
            Mutex::default(),
        );
        let cache = Internal::default();
        let observers = [
            observer("harness::sweep-pending", "0 * * * * *", json!({})),
            observer("reports::daily", "0 0 9 * * *", json!({})),
            observer("gone::silent", "0 0 10 * * *", json!({})),
        ];
        for _ in 0..2 {
            let mut rows = rows(&observers);
            cache.mark(&bus, &mut rows).await;
            let internal: Vec<_> = rows.iter().filter(|row| row.internal).collect();
            assert_eq!(internal.len(), 1);
            assert_eq!(internal[0].name.as_deref(), Some("harness::sweep-pending"));
            let sent = serde_json::to_value(internal[0]).unwrap();
            assert_eq!(sent["internal"], true);
        }
        // Asked once each, and again only about the one that did not answer.
        let asked = lock(&bus.1);
        assert_eq!(asked.len(), 4);
        assert_eq!(asked.iter().filter(|id| *id == "gone::silent").count(), 2);
    }

    fn preview(request: Value, observers: &[Value]) -> Result<PreviewResponse, Error> {
        let request: PreviewRequest = serde_json::from_value(request).unwrap();
        let previewed = Previewed::of(&request, now())?;
        Ok(previewed.against(&planned(observers), request.except.as_deref(), now()))
    }

    fn code<T>(result: Result<T, Error>) -> String {
        match result.err() {
            Some(Error::Remote { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_schedule_in_code_names_its_worker_and_its_function() {
        let row = observer(
            "reports::daily",
            "0 0 12 * * Mon-Fri",
            json!({
                "fires": 7,
                "dropped": { "EXPIRED": 1, "OVERLOADED": 2 },
                "activation_failures": { "TIMEOUT": 1, "TARGET_ERROR": 3 },
            }),
        );
        assert_eq!(
            serde_json::to_value(&rows(&[row])[0]).unwrap(),
            json!({
                "id": "observer-reports::daily",
                "origin": "code",
                "name": "reports::daily",
                "owner": { "kind": "worker", "name": "acme-jobs" },
                "target": { "function_id": "reports::daily", "namespace": "default" },
                "expression": "0 0 12 * * Mon-Fri",
                "timezone": "UTC",
                "description": {
                    "kind": "weekdays",
                    "times": ["09:00"],
                    "timezone": "America/Sao_Paulo",
                },
                "per_day": 1,
                "enabled": true,
                "next_at": ms(utc(2026, 12, 21, 12, 0, 0)),
                "since": ms(now() - Duration::days(2)),
                "fires": 7,
                "failed": 4,
                "dropped": 3,
                "filtered": false,
            })
        );
    }

    #[test]
    fn a_schedule_from_a_chat_says_only_what_is_known() {
        let row = observer(
            "harness::observer::deliver",
            "0 0 12 * * *",
            json!({ "worker": { "worker_id": "w-2", "worker_name": "harness" } }),
        );
        let row = serde_json::to_value(&rows(&[row])[0]).unwrap();
        assert_eq!(row["origin"], "chat");
        assert_eq!(row["owner"], json!({ "kind": "chat" }));
        assert!(row.get("name").is_none());
        assert!(row.get("target").is_none());
    }

    #[test]
    fn a_schedule_from_a_chat_has_the_name_its_agent_gave_it() {
        let told = chats(&json!({ "observers": [
            {
                "observer_id": "b1", "engine_observer_id": "observer-harness::observer::deliver",
                "session_id": "s1", "title": "Orders are late", "label": "Look at the queue",
            },
            { "observer_id": "b2", "session_id": "s2" },
            "odd",
        ] }));
        let row = observer("harness::observer::deliver", "0 0 12 * * *", json!({}));
        let of = |chats: &HashMap<String, Chat>| {
            let running = HashMap::from([(row["id"].as_str().unwrap().to_string(), ENGINE_START)]);
            let listing = json!({ "observers": [row] });
            let planned = plan((Vec::new(), Store::Ready), &listing, &running, chats, now());
            let row = &list_at(&planned, Tz::UTC, now()).schedules[0];
            (row.name.clone(), serde_json::to_value(&row.owner).unwrap())
        };
        assert_eq!(
            of(&told),
            (
                Some("Look at the queue".to_string()),
                json!({ "kind": "chat", "name": "Orders are late", "session_id": "s1" })
            )
        );
        assert_eq!(of(&HashMap::new()), (None, json!({ "kind": "chat" })));
    }

    fn definition(expression: &str, more: Value) -> Definition {
        let made = ms(now() - Duration::days(30));
        let mut fields = json!({
            "id": "s1",
            "name": "Sync the orders",
            "revision": 4,
            "expression": expression,
            "timezone": "America/Sao_Paulo",
            "target": { "function_id": "acme::sync", "input": { "secret": "x" } },
            "enabled": true,
            "missed": "skip",
            "overlap": "queue",
            "timeout_ms": 600_000,
            "created_by": "acme-app",
            "created_at": made,
            "updated_at": made,
            "armed_at": made,
        });
        for (key, value) in more.as_object().unwrap() {
            fields[key] = value.clone();
        }
        serde_json::from_value(fields).unwrap()
    }

    fn saved(definition: Definition, log: Value) -> Planned {
        let mut fields = json!({ "id": "s1" });
        for (key, value) in log.as_object().unwrap() {
            fields[key] = value.clone();
        }
        let kept = Kept {
            definition: Arc::new(definition),
            log: Arc::new(serde_json::from_value(fields).unwrap()),
        };
        Planned::saved(kept, now()).unwrap()
    }

    #[test]
    fn a_saved_schedule_says_how_it_goes_and_never_its_grant() {
        let definition = definition(
            "0 0 9 * * *",
            json!({ "authority": { "via": "harness", "grant": "g-secret" }, "max_fires": 40 }),
        );
        let nine = |day| ms(utc(2026, 12, day, 12, 0, 0));
        let failed = json!({
            "id": "r2", "status": "failed", "scheduled_at": nine(19), "started_at": nine(19) + 12,
            "took_ms": 900, "error": "disk is full",
        });
        let running = json!({ "id": "r3", "status": "running", "scheduled_at": nine(20) });
        let planned = saved(
            definition.clone(),
            json!({
                "last_scheduled_at": nine(20),
                "fired": 30,
                "totals": { "ok": 26, "failed": 1, "blocked": 1, "interrupted": 1, "missed": 2 },
                "active": [running],
                "runs": [failed],
                "latest": failed,
            }),
        );
        let row = planned.row(&Viewer::new(Tz::America__Sao_Paulo, now()), now());
        let row = serde_json::to_value(&row).unwrap();
        assert_eq!(
            row,
            json!({
                "id": "s1",
                "origin": "saved",
                "name": "Sync the orders",
                "owner": { "kind": "agent" },
                "target": { "function_id": "acme::sync" },
                "expression": "0 0 9 * * *",
                "timezone": "America/Sao_Paulo",
                "description": {
                    "kind": "daily", "times": ["09:00"], "timezone": "America/Sao_Paulo",
                },
                "per_day": 1,
                "enabled": true,
                "next_at": nine(21),
                "since": definition.created_at,
                "fires": 30,
                "failed": 3,
                "dropped": 2,
                "filtered": false,
                "revision": 4,
                "missed": "skip",
                "overlap": "queue",
                "timeout_ms": 600_000,
                "max_fires": 40,
                "fired": 30,
                "authority": { "via": "harness" },
                "created_by": "acme-app",
                "created_at": definition.created_at,
                "updated_at": definition.updated_at,
                "last": failed,
                "running": 1,
                "running_ids": ["r3"],
            })
        );
        // Read back by whoever calls it, as any other row.
        let read: ScheduleRow = serde_json::from_value(row.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), row);
        let whole = serde_json::to_value(target_row(&definition, true)).unwrap();
        assert_eq!(whole["input"], json!({ "secret": "x" }));
    }

    #[test]
    fn a_saved_schedule_has_behind_it_the_runs_it_made() {
        let at = |day, hour| ms(utc(2026, 12, day, hour, 0, 0));
        let planned = saved(
            definition("0 0 */6 * * *", json!({ "timezone": "UTC" })),
            json!({
                "runs": [
                    { "id": "r5", "status": "ok", "started_at": at(20, 13) },
                    { "id": "r4", "status": "blocked", "scheduled_at": at(20, 12) },
                    { "id": "r3", "status": "missed", "scheduled_at": at(19, 18),
                      "count": 3, "until": at(20, 6) },
                    { "id": "r2", "status": "skipped", "scheduled_at": at(19, 12) },
                    { "id": "r1", "status": "ok", "scheduled_at": at(19, 6) },
                ],
            }),
        );
        let (from, to) = (utc(2026, 12, 19, 0, 0, 0), utc(2026, 12, 21, 12, 0, 0));
        let row = fires_row(&planned, from, to, now(), 200);
        // What was missed or skipped did not run; by hand, it ran when asked.
        assert_eq!(
            row.fires.unwrap(),
            [
                at(19, 6),
                at(20, 12),
                at(20, 13),
                at(20, 18),
                at(21, 0),
                at(21, 6)
            ]
        );
        assert_eq!(
            serde_json::to_value(&row.runs).unwrap(),
            json!([
                { "id": "r2", "at": at(19, 12), "status": "skipped" },
                { "id": "r3", "at": at(19, 18), "status": "missed", "count": 3, "until": at(20, 6) },
                { "id": "r4", "at": at(20, 12), "status": "blocked" },
            ])
        );
        // Paused, it has only those.
        let paused = saved(
            definition(
                "0 0 */6 * * *",
                json!({ "timezone": "UTC", "enabled": false }),
            ),
            json!({ "runs": [{ "id": "r1", "status": "ok", "scheduled_at": at(19, 6) }] }),
        );
        assert_eq!(
            fires_row(&paused, from, to, now(), 200).fires.unwrap(),
            [at(19, 6)]
        );
        assert_eq!(paused.next_run(now()), None);
    }

    #[test]
    fn a_time_somebody_asked_to_skip_is_said_apart_from_the_ones_that_run() {
        let at = |day, hour| ms(utc(2026, 12, day, hour, 0, 0));
        let skip = |at: i64, times_revision: u64| {
            json!({ "skip": {
                "at": at, "id": "r9", "times_revision": times_revision, "by": { "name": "laptop" },
            } })
        };
        let four_a_day = json!({ "timezone": "UTC", "times_revision": 3 });
        let of = |log: Value, more: &Value| saved(definition("0 0 */6 * * *", more.clone()), log);
        let planned = of(skip(at(20, 18), 3), &four_a_day);
        let row = planned.row(&Viewer::new(Tz::UTC, now()), now());
        assert_eq!(row.next_at, Some(at(21, 0)), "the next that runs");
        let row = serde_json::to_value(row).unwrap();
        assert_eq!(row["skipped_at"], at(20, 18));
        assert_eq!(row["skipped_by"], json!({ "name": "laptop" }));
        assert_eq!(row["filtered"], false);
        let (from, to) = (utc(2026, 12, 20, 14, 0, 0), utc(2026, 12, 21, 12, 0, 0));
        let fires = |planned: &Planned| fires_row(planned, from, to, now(), 200).fires.unwrap();
        assert_eq!(fires(&planned), [at(21, 0), at(21, 6)]);
        // Nothing starts together with what does not start.
        let request = json!({ "expression": "0 0 18 * * *", "count": 1 });
        let previewed = Previewed::of(&serde_json::from_value(request).unwrap(), now()).unwrap();
        let clashes = |planned: Planned| previewed.against(&[planned], None, now()).clashes[0].at;
        assert_eq!(clashes(of(json!({}), &four_a_day)), at(20, 18));
        assert_eq!(clashes(planned), at(21, 18));
        // It ends after as many runs, one later.
        let mut limited = four_a_day.clone();
        limited["max_fires"] = json!(1);
        assert_eq!(fires(&of(skip(at(20, 18), 3), &limited)), [at(21, 0)]);

        // One that is past, of other times, or of a paused schedule, is none.
        let mut paused = four_a_day.clone();
        paused["enabled"] = json!(false);
        for (log, more) in [
            (skip(at(20, 12), 3), &four_a_day),
            (skip(at(20, 18), 2), &four_a_day),
            (skip(at(20, 18), 3), &paused),
        ] {
            let row = of(log, more).row(&Viewer::new(Tz::UTC, now()), now());
            assert_eq!(row.saved.unwrap().skipped_at, None);
        }
        let marks = of(
            json!({ "runs": [
                { "id": "r9", "status": "skipped", "scheduled_at": at(20, 12),
                  "skipped_by": { "name": "laptop" } },
            ] }),
            &four_a_day,
        )
        .marks(utc(2026, 12, 20, 0, 0, 0), to);
        assert_eq!(
            serde_json::to_value(marks).unwrap(),
            json!([
                { "id": "r9", "at": at(20, 12), "status": "skipped",
                  "skipped_by": { "name": "laptop" } },
            ])
        );
    }

    #[test]
    fn a_dense_saved_schedule_is_a_band_through_now() {
        let planned = saved(
            definition(
                "*/10 * * * * *",
                json!({ "armed_at": ms(now() - Duration::hours(2)) }),
            ),
            json!({
                "last_scheduled_at": ms(now()) - 8000,
                "runs": [{ "id": "r1", "status": "failed", "scheduled_at": ms(now()) - 8000 }],
            }),
        );
        let day = (now() - Duration::hours(12), now() + Duration::hours(12));
        let row = fires_row(&planned, day.0, day.1, now(), 200);
        let band = row.band.expect("a band");
        assert_eq!(band.every_ms, 10_000);
        assert_eq!(band.count, 14 * 360);
        assert_eq!(band.spans.len(), 1);
        assert_eq!(row.runs.len(), 1);
    }

    #[test]
    fn the_next_to_run_comes_first_and_an_unreadable_row_is_left_out_alone() {
        let listed = rows(&[
            observer("later", "0 0 18 * * *", json!({})),
            observer("over", "0 0 0 1 1 * 2025", json!({})),
            observer("away", "0 0 15 * * *", json!({ "state": "suspended" })),
            observer("sooner", "0 0 15 * * *", json!({})),
            json!({ "id": "odd", "function_id": "cron::on-tick", "target": "?" }),
            observer("broken", "not cron", json!({})),
            observer(
                "elsewhere",
                "0 0 15 * * *",
                json!({ "function_id": "other::cron" }),
            ),
        ]);
        let names: Vec<_> = listed
            .iter()
            .map(|row| (row.name.as_deref().unwrap(), row.enabled, row.next_at))
            .collect();
        assert_eq!(
            names,
            [
                ("sooner", true, Some(ms(utc(2026, 12, 20, 15, 0, 0)))),
                ("later", true, Some(ms(utc(2026, 12, 20, 18, 0, 0)))),
                ("away", false, None),
                ("over", true, None),
            ]
        );
    }

    #[test]
    fn an_observer_this_worker_runs_no_job_for_is_not_a_schedule() {
        let listing = json!({ "observers": [observer("pending", "0 0 18 * * *", json!({}))] });
        assert!(
            plan(
                (Vec::new(), Store::Ready),
                &listing,
                &HashMap::new(),
                &HashMap::new(),
                now()
            )
            .is_empty()
        );
    }

    #[test]
    fn its_filters_and_its_limits_decide_the_next_run() {
        let filtered = observer(
            "filtered",
            "0 0 12 * * *",
            json!({ "filters": {
                "input.scheduled_time": { "$gte": "2026-12-28T00:00:00+00:00" }
            } }),
        );
        let last_two = observer(
            "last-two",
            "0 0 12 * * *",
            json!({ "max_fires": 5, "fires": 3 }),
        );
        let expired = observer(
            "expires",
            "0 0 12 * * *",
            json!({ "expires_in_ms": Duration::days(3).num_milliseconds() }),
        );
        let week = (utc(2026, 12, 21, 0, 0, 0), utc(2026, 12, 30, 0, 0, 0));
        let noon = |day| ms(utc(2026, 12, day, 12, 0, 0));
        let of = |row: &Value| {
            let listed = &rows(std::slice::from_ref(row))[0];
            let fires = fires(std::slice::from_ref(row), week.0, week.1);
            (
                listed.next_at,
                listed.filtered,
                fires[0].fires.clone().unwrap(),
            )
        };
        assert_eq!(
            of(&filtered),
            (Some(noon(28)), true, vec![noon(28), noon(29)])
        );
        assert_eq!(
            of(&last_two),
            (Some(noon(21)), false, vec![noon(21), noon(22)])
        );
        assert_eq!(of(&expired), (Some(noon(21)), false, vec![noon(21)]));
    }

    #[test]
    fn a_window_has_no_fire_from_before_the_schedule() {
        let row = observer("daily", "0 0 12 * * *", json!({}));
        let week = fires(
            &[row],
            utc(2026, 12, 14, 0, 0, 0),
            utc(2026, 12, 22, 0, 0, 0),
        );
        // Made on the 18th at 14:26.
        assert_eq!(
            week[0].fires.as_deref().unwrap(),
            [
                ms(utc(2026, 12, 19, 12, 0, 0)),
                ms(utc(2026, 12, 20, 12, 0, 0)),
                ms(utc(2026, 12, 21, 12, 0, 0)),
            ]
        );
    }

    #[test]
    fn a_schedule_whose_worker_is_away_has_no_fires_to_come() {
        let row = observer("daily", "0 0 12 * * *", json!({ "state": "suspended" }));
        let week = fires(
            &[row],
            utc(2026, 12, 20, 0, 0, 0),
            utc(2026, 12, 25, 0, 0, 0),
        );
        assert_eq!(
            week[0].fires.as_deref().unwrap(),
            [ms(utc(2026, 12, 20, 12, 0, 0))]
        );
    }

    #[test]
    fn a_dense_schedule_is_a_band() {
        let row = observer("poll", "*/10 * * * * *", json!({}));
        let day = fires(
            &[row],
            utc(2026, 12, 21, 0, 0, 0),
            utc(2026, 12, 22, 0, 0, 0),
        );
        assert_eq!(
            serde_json::to_value(&day[0]).unwrap(),
            json!({
                "id": "observer-poll",
                "band": {
                    "every_ms": 10_000,
                    "count": 8640,
                    "spans": [{
                        "from": ms(utc(2026, 12, 21, 0, 0, 0)),
                        "to": ms(utc(2026, 12, 21, 23, 59, 50)),
                    }],
                },
            })
        );
    }

    #[test]
    fn a_preview_says_when_it_runs_and_with_what() {
        let others = [
            observer("backup::snapshot", "0 0 */6 * * *", json!({})),
            observer("jobs::noon", "0 0 12 * * *", json!({})),
            observer("poll", "*/10 * * * * *", json!({})),
            observer("hourly", "0 0 * * * *", json!({})),
            observer("away", "0 0 12 * * *", json!({ "state": "suspended" })),
        ];
        let previewed = preview(
            json!({
                "expression": "0 0 9 * * Mon-Fri",
                "timezone": "America/Sao_Paulo",
                "count": 3,
            }),
            &others,
        )
        .unwrap();
        let nine = |day| ms(utc(2026, 12, day, 12, 0, 0));
        assert_eq!(previewed.fires, [nine(21), nine(22), nine(23)]);
        assert_eq!(previewed.clock.timezone, "America/Sao_Paulo");
        assert_eq!(previewed.per_day, 1);
        let first = &previewed.clashes[0];
        assert_eq!(
            (first.origin, first.owner.kind, first.owner.name.as_deref()),
            (Origin::Code, OwnerKind::Worker, Some("acme-jobs"))
        );
        let clashes: Vec<_> = previewed
            .clashes
            .iter()
            .map(|clash| (clash.name.as_deref().unwrap(), clash.at))
            .collect();
        assert_eq!(
            clashes,
            [("backup::snapshot", nine(21)), ("jobs::noon", nine(21))]
        );
        // The one being looked at does not clash with itself.
        let edited = preview(
            json!({ "expression": "0 0 12 * * *", "except": "observer-jobs::noon" }),
            &others,
        )
        .unwrap();
        assert_eq!(edited.clashes.len(), 1);
        // What runs all the time starts with everything.
        for expression in ["0 * * * * *", "0 0 * * * *"] {
            let often = preview(json!({ "expression": expression }), &others).unwrap();
            assert_eq!(often.clashes, [], "{expression}");
        }
    }

    #[test]
    fn a_schedule_says_the_chat_of_the_agent_that_chose_its_target() {
        let by = |authority: Value| {
            let definition = definition("0 0 9 * * *", json!({ "authority": authority }));
            saved(definition, json!({})).owner
        };
        let agent = json!({ "via": "harness", "grant": "g", "session_id": "s-7" });
        assert_eq!(
            json!(by(agent)),
            json!({ "kind": "agent", "session_id": "s-7" })
        );
        assert_eq!(json!(by(Value::Null)), json!({ "kind": "person" }));
    }

    #[test]
    fn a_broken_one_says_what_can_be_read_of_it() {
        let row = |record: Value| {
            json!(broken_row(&Broken {
                id: "s1".to_string(),
                record,
                why: "unknown field `colour`".to_string(),
            }))
        };
        assert_eq!(
            row(json!({
                "id": "s1", "name": "Sync", "expression": "0 0 9 * * *", "colour": "red",
                "timezone": "America/Sao_Paulo", "created_at": 5, "enabled": true,
                "target": { "function_id": "acme::sync", "input": { "secret": "x" } },
                "authority": { "via": "harness", "grant": "g-secret", "session_id": "s-7" },
            })),
            json!({
                "id": "s1", "origin": "saved", "name": "Sync",
                "owner": { "kind": "agent", "session_id": "s-7" },
                "expression": "0 0 9 * * *", "timezone": "America/Sao_Paulo",
                "description": { "kind": "custom" }, "per_day": 0, "enabled": false, "since": 5,
                "fires": 0, "failed": 0, "dropped": 0, "filtered": false,
                "broken": "unknown field `colour`",
            })
        );
        let bare = row(json!({ "id": "s1", "name": 5 }));
        assert_eq!(
            (&bare["expression"], &bare["timezone"]),
            (&json!(""), &json!("UTC"))
        );
    }

    #[test]
    fn a_widget_chooses_among_the_saved_ones_by_name() {
        let kept = |id: usize, name: &str| {
            let more = json!({ "timezone": "America/Sao_Paulo" });
            let mut definition = definition("0 0 9 * * *", more);
            definition.id = format!("s{id}");
            definition.name = name.to_string();
            let log = json!({ "id": definition.id });
            Kept {
                definition: Arc::new(definition),
                log: Arc::new(serde_json::from_value(log).unwrap()),
            }
        };
        let offered = choices(vec![kept(1, "sync orders"), kept(2, "Back up")]);
        assert_eq!(
            json!(offered.options),
            json!([
                { "value": "any", "label": "Any schedule" },
                { "value": "s2", "label": "Back up", "detail": "0 0 9 * * * America/Sao_Paulo" },
                { "value": "s1", "label": "sync orders", "detail": "0 0 9 * * * America/Sao_Paulo" },
            ])
        );
        let many = choices((0..100).map(|id| kept(id, "Sync")).collect());
        assert_eq!(many.options.len(), MAX_OPTIONS);
    }

    #[test]
    fn a_preview_ends_when_the_schedule_does() {
        let once = preview(
            json!({ "expression": "0 0 16 24 12 * 2026", "timezone": "America/Sao_Paulo" }),
            &[],
        )
        .unwrap();
        let at = ms(utc(2026, 12, 24, 19, 0, 0));
        assert_eq!(once.fires, [at]);
        assert_eq!(once.description, Description::Once { at });
    }

    #[test]
    fn a_refusal_has_a_code() {
        for expression in ["", "0 9 * * *", "not cron"] {
            let refused = preview(json!({ "expression": expression }), &[]);
            assert_eq!(code(refused), "INVALID_CRON_EXPRESSION", "{expression}");
        }
        let nowhere = json!({ "expression": "0 0 9 * * *", "timezone": "Mars/Olympus" });
        assert_eq!(code(preview(nowhere, &[])), "INVALID_TIMEZONE");
        for (from, to) in [
            (5, 5),
            (5, 4),
            (0, i64::MAX),
            (0, 401 * 86_400_000),
            (-5, 5),
        ] {
            assert_eq!(code(window(from, to)), "INVALID_WINDOW", "{from}..{to}");
        }
    }

    #[test]
    fn the_listed_clock_covers_a_month_back_and_a_year_ahead() {
        let clock = list_at(&[], Tz::America__New_York, now()).clock;
        assert_eq!(clock.now, ms(now()));
        assert_eq!(clock.timezone, "America/New_York");
        let hours: Vec<_> = clock.offsets.iter().map(|o| o.seconds / 3600).collect();
        assert_eq!(hours, [-5, -4, -5]);
        assert!(clock.offsets[0].from <= ms(now() - CLOCK_BEHIND));
    }
}
