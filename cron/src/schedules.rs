//! The read side of the Cron app: what runs, when, and what an expression
//! would do.
//!
//! - [`LIST_FN`] lists the schedules: the observers of `cron::on-tick`, as
//!   the engine reports them, that this worker runs a job for;
//! - [`FIRES_FN`] gives their fires in a window, or a band for one with too
//!   many;
//! - [`PREVIEW_FN`] reads an expression in a timezone before it exists.
//!
//! Each schedule says where it comes from ([`Origin`]). A reader that knows
//! one origin reads the others: they differ in what is known of them, not in
//! shape.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Duration, TimeZone, Utc};
use chrono_tz::Tz;
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallRequest, Doc, Filter, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cadence::{Cadence, Fires};
use crate::describe::{Description, Viewer, describe, describe_for};
use crate::on_tick::{ON_TICK_FN, codes as tick_codes};
use crate::scheduler::Scheduler;
use crate::zone::{self, Clock};

pub const LIST_FN: &str = "cron::schedules::list";
pub const FIRES_FN: &str = "cron::schedules::fires";
pub const PREVIEW_FN: &str = "cron::schedules::preview";

pub const LIST_DESCRIPTION: &str = "Every schedule this worker runs: { store, clock, schedules: \
     [{ id, origin: 'code' | 'chat', name?, owner, target?, expression, timezone, description, \
     per_day, enabled, next_at?, since, ends_at?, fires, failed, dropped, filtered }] }, the next \
     to run first. Times are epoch ms. description is structured ({ kind: 'every' | 'daily' | \
     'weekdays' | 'weekly' | 'once' | 'custom', … }), on the clock of viewer_timezone (an IANA \
     name, default UTC) when that says the same thing.";

pub const FIRES_DESCRIPTION: &str = "When each schedule fires in [from, to) (epoch ms): { clock, \
     schedules: [{ id, fires: [ms] }] }, or { id, band: { every_ms, count, spans: [{ from, to }] } \
     } for one with more than max_per_schedule (default 200). Past fires start where this worker \
     began to run the schedule.";

pub const PREVIEW_DESCRIPTION: &str = "What an expression would do, read in a timezone (default \
     UTC): { clock, fires: [ms], description, per_day, clashes: [{ id, name?, at }] }, the next \
     count fires (default 5) and the schedules that start in the same second as one of them. \
     Creates nothing. INVALID_CRON_EXPRESSION when it does not parse or never fires again.";

/// The harness's delivery hop, the target of every observer an agent makes.
const HARNESS_DELIVER_FN: &str = "harness::observer::deliver";

const OBSERVERS_LIST_FN: &str = "engine::observers::list";
const ENGINE_TIMEOUT_MS: u64 = 10_000;

/// What [`LIST_FN`]'s clock covers, around now.
const CLOCK_BEHIND: Duration = Duration::days(35);
const CLOCK_AHEAD: Duration = Duration::days(400);

const DEFAULT_MAX_PER_SCHEDULE: usize = 200;
const MAX_PER_SCHEDULE: usize = 2000;
const MAX_WINDOW: Duration = Duration::days(400);
const DEFAULT_PREVIEW: usize = 5;
const MAX_PREVIEW: usize = 100;

/// A schedule that fires more often than this on a day it runs is always
/// starting together with something: it takes no part in clashes.
pub const MAX_PER_DAY_TO_CLASH: u64 = 24;

/// How many fires are tried against an observer's filters before giving up on
/// finding one they accept.
const FILTER_SCAN: usize = 2000;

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
    /// The reader's clock, from 35 days ago to 400 days ahead.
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
    /// A worker observes `cron::on-tick` with one of its functions.
    Code,
    /// An agent made it from a chat, through `harness::observe`.
    Chat,
}

/// Who a schedule belongs to: a worker by its name, or a chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Owner {
    pub kind: OwnerKind,
    /// The worker's name, or the chat's title. Absent for a chat until the
    /// harness can say whose observer it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The chat's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnerKind {
    Worker,
    Chat,
}

/// The function a schedule runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Target {
    pub function_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScheduleRow {
    /// The observer's id: a new one each time a worker observes again, so it
    /// is not a name to remember a schedule by.
    pub id: String,
    pub origin: Origin,
    /// What to call it: the function of a schedule in code. Absent when
    /// nothing is known that a person would recognise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub owner: Owner,
    /// Absent when a fire goes to a chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    pub expression: String,
    /// The timezone the expression is read in. Observers' are always UTC.
    pub timezone: String,
    pub description: Description,
    /// How many times it fires on a day it fires on.
    pub per_day: u64,
    /// Whether its fires run. `false` while its worker is away.
    pub enabled: bool,
    /// The next fire, epoch ms. Absent when there is none to come, or not
    /// enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<i64>,
    /// When this worker began to run it, epoch ms: nothing fired before.
    pub since: i64,
    /// When it ends by itself, epoch ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<i64>,
    /// Runs started since it was made, as the engine counts them.
    pub fires: u64,
    /// Of those, the ones that did not complete.
    pub failed: u64,
    /// Ticks that started no run.
    pub dropped: u64,
    /// Whether it skips some of the expression's fires. `next_at` and listed
    /// fires leave those out; a band does not.
    pub filtered: bool,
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
    /// The schedules that start in the same second as one of `fires`, the
    /// first time they do. Those that fire more than 24 times a day are left
    /// out, and an expression that does has none.
    pub clashes: Vec<Clash>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clash {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Epoch ms.
    pub at: i64,
}

fn refused(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.into(),
        stacktrace: None,
    }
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
    target: Option<Target>,
    expression: String,
    cadence: Cadence,
    /// The observer's filters, when they leave some ticks out.
    filter: Option<Filter>,
    enabled: bool,
    since: DateTime<Utc>,
    /// Nothing fires from here on.
    ends: Option<DateTime<Utc>>,
    fires: u64,
    failed: u64,
    dropped: u64,
}

impl Planned {
    /// `None` for an observer whose expression this worker does not run.
    fn from_observer(
        observer: ObserverInfo,
        running: &HashMap<String, DateTime<Utc>>,
        now: DateTime<Utc>,
    ) -> Option<Self> {
        let retained_at = *running.get(&observer.id)?;
        let expression = observer.args.get("expression")?.as_str()?.to_string();
        // Observers' expressions are UTC.
        let cadence = Cadence::parse(&expression, Tz::UTC).ok()?;
        let created_at = instant(observer.created_at_ms)?;
        let from_chat = observer.target.function_id == HARNESS_DELIVER_FN;
        let (origin, name, owner, target) = if from_chat {
            let owner = Owner {
                kind: OwnerKind::Chat,
                name: None,
                session_id: None,
            };
            (Origin::Chat, None, owner, None)
        } else {
            let owner = Owner {
                kind: OwnerKind::Worker,
                name: observer.worker.worker_name.or(observer.worker.worker_id),
                session_id: None,
            };
            let name = Some(observer.target.function_id.clone());
            (Origin::Code, name, owner, Some(observer.target))
        };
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
            enabled: observer.state == "active",
            since: created_at.max(retained_at),
            ends: observer
                .expires_in_ms
                .and_then(Duration::try_milliseconds)
                .and_then(|lifetime| created_at.checked_add_signed(lifetime)),
            fires: observer.fires,
            failed: observer.activation_failures.values().sum(),
            dropped: observer.dropped.values().sum(),
        };
        if let Some(max_fires) = observer.max_fires {
            planned.end_after(max_fires.saturating_sub(observer.fires), now);
        }
        Some(planned)
    }

    /// The engine disposes of the observer after `left` more runs.
    fn end_after(&mut self, left: u64, now: DateTime<Utc>) {
        if left > FILTER_SCAN as u64 {
            return;
        }
        let mut last = now;
        for _ in 0..left {
            let Some(fire) = self.next(last) else {
                return;
            };
            last = fire;
        }
        self.ends = Some(last + Duration::seconds(1));
    }

    /// Whether the observer's filters accept the tick of `fire`. Only the
    /// tick is known here: a filter on anything else is taken to accept.
    fn accepts(&self, fire: DateTime<Utc>) -> bool {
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

    fn runs_at(&self, fire: DateTime<Utc>) -> bool {
        self.enabled && self.next(fire - Duration::seconds(1)) == Some(fire)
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
            ends_at: self.ends.map(|ends| ends.timestamp_millis()),
            fires: self.fires,
            failed: self.failed,
            dropped: self.dropped,
            filtered: self.filter.is_some(),
        }
    }

    fn next_run(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.next(now).filter(|_| self.enabled)
    }
}

/// The observers of an `engine::observers::list` answer this worker runs,
/// the next to fire first. An entry it cannot read is left out, alone.
fn plan(
    listing: &Value,
    running: &HashMap<String, DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Vec<Planned> {
    let mut planned: Vec<Planned> = listing
        .get("observers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| serde_json::from_value::<ObserverInfo>(row.clone()).ok())
        .filter(|observer| observer.function_id == ON_TICK_FN)
        .filter_map(|observer| Planned::from_observer(observer, running, now))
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

/// What the three functions read: the engine's observers and the jobs this
/// worker runs.
pub struct Schedules {
    iii: Arc<IIIClient>,
    scheduler: Arc<Scheduler>,
}

impl Schedules {
    pub fn new(iii: Arc<IIIClient>, scheduler: Arc<Scheduler>) -> Self {
        Self { iii, scheduler }
    }

    async fn planned(&self, now: DateTime<Utc>) -> Result<Vec<Planned>, Error> {
        let listing = self
            .iii
            .call(CallRequest {
                timeout_ms: Some(ENGINE_TIMEOUT_MS),
                ..CallRequest::new(OBSERVERS_LIST_FN, json!({ "function_id": ON_TICK_FN }))
            })
            .await?;
        Ok(plan(&listing, &self.scheduler.running().await, now))
    }

    pub async fn list(&self, request: ListRequest) -> Result<ListResponse, Error> {
        let viewer = timezone(request.viewer_timezone.as_deref(), Tz::UTC)?;
        let now = Utc::now();
        let planned = self.planned(now).await?;
        Ok(list_at(&planned, viewer, now))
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

    pub async fn preview(&self, request: PreviewRequest) -> Result<PreviewResponse, Error> {
        let now = Utc::now();
        let previewed = Previewed::of(&request, now)?;
        let planned = if previewed.cadence.per_day() > MAX_PER_DAY_TO_CLASH {
            Vec::new()
        } else {
            self.planned(now).await?
        };
        Ok(previewed.against(&planned, request.except.as_deref(), now))
    }
}

fn list_at(planned: &[Planned], viewer: Tz, now: DateTime<Utc>) -> ListResponse {
    let reader = Viewer::new(viewer, now);
    ListResponse {
        store: Store::None,
        clock: Clock::over(viewer, now, now - CLOCK_BEHIND, now + CLOCK_AHEAD),
        schedules: planned
            .iter()
            .map(|schedule| schedule.row(&reader, now))
            .collect(),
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
    let (fires, band) = match schedule.fires_in(from, to, now, max) {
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
            return Err(invalid(format!(
                "cron expression '{}' has no future fire",
                request.expression
            )));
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
            .filter(|_| self.cadence.per_day() <= MAX_PER_DAY_TO_CLASH)
            .filter(|other| other.cadence.per_day() <= MAX_PER_DAY_TO_CLASH)
            .filter(|other| Some(other.id.as_str()) != except)
            .filter_map(|other| {
                let at = self.fires.iter().find(|fire| other.runs_at(**fire))?;
                Some(Clash {
                    id: other.id.clone(),
                    name: other.name.clone(),
                    at: at.timestamp_millis(),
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

/// Registers the three functions.
pub fn register(iii: &Arc<IIIClient>, scheduler: Arc<Scheduler>) -> Vec<FunctionRef> {
    let schedules = Arc::new(Schedules::new(iii.clone(), scheduler));
    let (list, fires, preview) = (schedules.clone(), schedules.clone(), schedules);
    vec![
        iii.register_function(
            LIST_FN,
            RegisterFunction::new_async(move |request: ListRequest| {
                let schedules = list.clone();
                async move { schedules.list(request).await }
            })
            .description(LIST_DESCRIPTION),
        ),
        iii.register_function(
            FIRES_FN,
            RegisterFunction::new_async(move |request: FiresRequest| {
                let schedules = fires.clone();
                async move { schedules.fires(request).await }
            })
            .description(FIRES_DESCRIPTION),
        ),
        iii.register_function(
            PREVIEW_FN,
            RegisterFunction::new_async(move |request: PreviewRequest| {
                let schedules = preview.clone();
                async move { schedules.preview(request).await }
            })
            .description(PREVIEW_DESCRIPTION),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cadence::tests::utc;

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
        plan(&json!({ "observers": observers }), &running, now())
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
        assert!(plan(&listing, &HashMap::new(), now()).is_empty());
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
        let dense = preview(json!({ "expression": "0 * * * * *" }), &others).unwrap();
        assert_eq!(dense.clashes, []);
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
        for expression in ["", "0 9 * * *", "not cron", "0 0 0 1 1 * 2025"] {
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
