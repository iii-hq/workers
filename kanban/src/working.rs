//! Who works on which ticket, now: the agent sessions whose turn is running,
//! each on the ticket it wrote on last, or on the one the dispatch started it
//! for.
//!
//! Which sessions run is not on the board and is never written: it is kept in
//! memory from `session::on-status-changed` and `harness::on-turn-completed`,
//! and read again at boot and every few minutes, since an event can be missed.
//! Without a session-manager or a harness nobody works, and that is no error.
//! What each works on is worked out from the board at every read ([`who_works`]).
//!
//! On a team board the agents run on the machines of the team. Each says which
//! of its sessions run when it says hello ([`crate::remote`]), at once when
//! that changed, and the machine that holds the board counts them in as long
//! as that one is there ([`crate::team::Team::running`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{BoardContext, EntityRef, find_ticket};
use crate::days::{self, Calendar};
use crate::dispatch::{Ack, harness_status, parse_session_id, runs_card};
use crate::events::{WORKING_EVENT, WorkingEvent, announce_working, anyone_listens};
use crate::for_you::Person;
use crate::functions::Ctx;
use crate::members::ME;
use crate::progress;
use crate::store::{Activity, Board, Plan, Ticket, config_snapshot};

pub const ON_STATUS_FN: &str = "kanban::working::on-status-changed";
pub const ON_TURN_FN: &str = "kanban::working::on-turn-completed";
const STATUS_SOURCE: &str = "session::on-status-changed";
const TURN_SOURCE: &str = "harness::on-turn-completed";

/// How often the running sessions are read again.
const READ_EVERY: Duration = Duration::from_secs(5 * 60);
/// The first wait after a read that failed; it doubles up to [`READ_EVERY`].
const RETRY: Duration = Duration::from_secs(5);
/// Changes closer together than this are told as one.
const SETTLE: Duration = Duration::from_millis(200);
/// How long an ended session is remembered, so that an older event that comes
/// late doesn't bring it back.
const REMEMBER_MS: i64 = 10 * 60 * 1000;

/* ── the sessions that run ────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Running {
    /// When its turn began, epoch ms; `None` for a turn found already running:
    /// nothing says it then.
    pub since: Option<i64>,
    /// The newest thing known of it.
    stamp: i64,
}

/// The sessions whose turn is running. Events come in any order: each has the
/// time it happened at, and an older one never undoes a newer one.
#[derive(Debug, Clone, Default)]
pub struct Sessions {
    running: BTreeMap<String, Running>,
    ended: HashMap<String, i64>,
    /// The ones on another machine of the team, with the member it is of.
    owners: HashMap<String, String>,
}

/// A session that runs, as one machine of a team tells another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunsThere {
    pub session_id: String,
    /// When its turn began, epoch ms.
    #[serde(default)]
    pub since: Option<i64>,
}

impl Sessions {
    /// A turn `began` at `at`, or else was found running then. Returns whether
    /// that changed who runs.
    pub fn began(&mut self, session_id: &str, at: i64, began: bool) -> bool {
        if self.ended.get(session_id).is_some_and(|ended| *ended > at) {
            return false;
        }
        match self.running.get_mut(session_id) {
            Some(known) => {
                if began && at >= known.stamp {
                    known.since = Some(at);
                }
                known.stamp = known.stamp.max(at);
                false
            }
            None => {
                let running = Running {
                    since: began.then_some(at),
                    stamp: at,
                };
                self.running.insert(session_id.to_string(), running);
                true
            }
        }
    }

    pub fn ended(&mut self, session_id: &str, at: i64) -> bool {
        if self
            .running
            .get(session_id)
            .is_some_and(|known| known.stamp > at)
        {
            return false;
        }
        self.ended.retain(|_, ended| at - *ended < REMEMBER_MS);
        // An end that comes late doesn't make the newest one older.
        let ended = self.ended.entry(session_id.to_string()).or_insert(at);
        *ended = at.max(*ended);
        self.running.remove(session_id).is_some()
    }

    /// What was asked for at `asked_at` answered `found`, (session, when it last
    /// changed): what is not in it ended, unless something newer is known.
    pub fn listed(&mut self, found: &[(String, i64)], asked_at: i64) -> bool {
        let mut changed = false;
        for (session_id, updated_at) in found {
            if !self.running.contains_key(session_id) {
                changed |= self.began(session_id, *updated_at, false);
            }
        }
        let named: BTreeSet<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
        let before = self.running.len();
        self.running
            .retain(|id, known| named.contains(id.as_str()) || known.stamp >= asked_at);
        changed || self.running.len() != before
    }

    /// It can't be confirmed that this one runs, as it was `known` when that
    /// was asked: a turn that began since then stays.
    pub fn forget(&mut self, session_id: &str, known: &Running) -> bool {
        self.get(session_id) == Some(known) && self.running.remove(session_id).is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    /// Count in what runs on a machine of `owner`. A session of this one stays
    /// what it is.
    pub fn join(&mut self, owner: &str, found: Vec<RunsThere>) {
        for there in found {
            if self.running.contains_key(&there.session_id) {
                continue;
            }
            self.owners
                .insert(there.session_id.clone(), owner.to_string());
            let running = Running {
                since: there.since,
                stamp: there.since.unwrap_or_default(),
            };
            self.running.insert(there.session_id, running);
        }
    }

    pub fn get(&self, session_id: &str) -> Option<&Running> {
        self.running.get(session_id)
    }
}

/* ── what each works on ───────────────────────────────────────────────── */

/// A session at work on a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worker {
    pub session_id: String,
    pub ticket_id: String,
    /// Agent profile id; empty when nothing says who it is.
    pub who: String,
    /// The member of the team on whose machine it runs; `None` for this one.
    pub owner: Option<String>,
    /// What it does now, in words: what its plan says, else what it last wrote
    /// on the ticket. `None` before it wrote anything.
    pub doing: Option<String>,
    /// When this turn began, epoch ms, when that is known.
    pub since: Option<i64>,
}

/// Each session's last write of a plan: (session, profile it wrote as, when).
pub(crate) fn plan_writes(
    plan: Option<&Plan>,
) -> impl DoubleEndedIterator<Item = (&str, &str, &str, bool)> {
    // One written by hand, or by none that is remembered, still says whose it is.
    let own = plan
        .filter(|plan| plan.writers.is_empty())
        .and_then(|plan| {
            let session = plan.session_id.as_deref()?;
            Some((session, plan.by.as_str(), &*plan.at, false))
        });
    let writers = plan.into_iter().flat_map(|plan| &plan.writers);
    writers
        .map(|writer| (&*writer.session_id, &*writer.by, &*writer.at, writer.known))
        .chain(own)
}

/// The ticket each running session wrote on last.
fn last_written<'a>(board: &'a Board, sessions: &'a Sessions) -> HashMap<&'a str, &'a Ticket> {
    let writes = board.tickets.values().flat_map(|ticket| {
        let plan = board.plans.get(&ticket.id);
        ticket
            .activity
            .iter()
            .filter(|entry| entry.kind != "ticket.created")
            .filter_map(|entry| Some((entry.session_id.as_deref()?, entry.at.as_str())))
            .chain(plan_writes(plan).map(|(session_id, _, at, _)| (session_id, at)))
            .map(move |(session_id, at)| (session_id, at, ticket))
    });
    let mut last: HashMap<&str, (&str, &Ticket)> = HashMap::new();
    for (session_id, at, ticket) in writes {
        if sessions.running.contains_key(session_id)
            && last.get(session_id).is_none_or(|(known, _)| *known <= at)
        {
            last.insert(session_id, (at, ticket));
        }
    }
    last.into_iter()
        .map(|(session_id, (_, ticket))| (session_id, ticket))
        .collect()
}

/// The workers of the board, one for each running session that is on a ticket,
/// by when they began, the ones found already running first. A session is on the card the dispatch started it for,
/// else on the ticket it wrote on last, a plan being a write and creating a
/// ticket not. Nobody works on a ticket that is done, canceled or deleted.
pub fn who_works(board: &Board, context: &BoardContext, sessions: &Sessions) -> Vec<Worker> {
    if sessions.is_empty() {
        return Vec::new();
    }
    let stages = context.stages();
    let last = last_written(board, sessions);
    let mut workers: Vec<Worker> = sessions
        .running
        .iter()
        .filter_map(|(session_id, running)| {
            let claimed = parse_session_id(session_id).and_then(|(key, seq)| {
                find_ticket(board, &key).filter(|ticket| runs_card(ticket, session_id, seq))
            });
            let ticket = claimed.or_else(|| last.get(session_id.as_str()).copied())?;
            if ticket.deleted_at.is_some() || !stages.of(&ticket.status).is_open() {
                return None;
            }
            let owner = sessions.owners.get(session_id);
            Some(Worker {
                session_id: session_id.clone(),
                ticket_id: ticket.id.clone(),
                who: who(board, ticket, session_id, owner),
                owner: owner.cloned(),
                doing: doing(board, context, ticket, session_id),
                since: running.since,
            })
        })
        .collect();
    workers.sort_by(|a, b| {
        a.since
            .cmp(&b.since)
            .then_with(|| a.session_id.cmp(&b.session_id))
    });
    workers
}

/// The profile it writes as; one that never says so is the ticket's assignee.
fn who(board: &Board, ticket: &Ticket, session_id: &str, owner: Option<&String>) -> String {
    let own = |found: Option<&str>| found == Some(session_id);
    let plan = board.plans.get(&ticket.id);
    ticket
        .activity
        .iter()
        .rev()
        .filter(|entry| own(entry.session_id.as_deref()))
        .map(|entry| entry.actor.as_str())
        .chain(
            plan_writes(plan)
                .filter(|(writer, ..)| *writer == session_id)
                .map(|(_, by, ..)| by),
        )
        .chain(ticket.assignee.as_deref())
        // The name of a person is no profile's.
        .find(|name| !name.is_empty() && *name != ME && owner.is_none_or(|owner| owner != name))
        .unwrap_or_default()
        .to_string()
}

fn doing(
    board: &Board,
    context: &BoardContext,
    ticket: &Ticket,
    session_id: &str,
) -> Option<String> {
    // A plan that another session wrote since says what that one does. A person's edit leaves it the agent's.
    let planned = board
        .plan(&ticket.id)
        .filter(|plan| {
            let last = plan_writes(Some(plan)).next_back();
            last.is_some_and(|(writer, ..)| writer == session_id)
        })
        .and_then(progress::doing);
    if let Some(words) = planned {
        return Some(words.to_string());
    }
    ticket
        .activity
        .iter()
        .rev()
        .find(|entry| entry.session_id.as_deref() == Some(session_id))
        .map(|entry| in_words(ticket, entry, context))
}

/// What a write did, in a few words.
pub fn in_words(ticket: &Ticket, entry: &Activity, context: &BoardContext) -> String {
    if entry.kind == "comment.created" {
        let comment = ticket
            .comments
            .iter()
            .find(|comment| Some(&comment.id) == entry.comment_id.as_ref());
        return match comment {
            Some(comment) if comment.question.is_some() => "Asked a question",
            Some(comment) if comment.answer.is_some() => "Answered a question",
            _ => "Wrote a comment",
        }
        .to_string();
    }
    if entry.kind == "ticket.created" {
        return "Created the ticket".to_string();
    }
    let changes = entry.changes.as_deref().unwrap_or_default();
    if let Some(moved) = changes.iter().find(|change| change.field == "status") {
        let status = moved.to.as_str().unwrap_or_default();
        let label = context
            .columns
            .iter()
            .find(|column| column.id == status)
            .map_or(status, |column| column.label.as_str());
        return format!("Moved it to {label}");
    }
    let Some(change) = changes.first() else {
        return "Changed the ticket".to_string();
    };
    match (change.field.as_str(), change.to.as_str()) {
        ("criterion", Some(text)) => format!("Met: {text}"),
        ("criterion", None) => "Took back a criterion".to_string(),
        ("criterion_dropped", _) => "Changed the criteria".to_string(),
        ("milestone", Some(name)) => format!("Put it in {name}"),
        ("subtask", _) => "Changed its subtasks".to_string(),
        ("due_at", _) => "Changed the due date".to_string(),
        (field, _) => format!("Changed the {}", field.replace('_', " ")),
    }
}

/// The moment an answer is about: the time, whose days it is told in, who
/// works then, and whom it is for.
#[derive(Debug, Clone)]
pub struct Moment {
    pub calendar: Calendar,
    pub workers: Vec<Worker>,
    pub person: Person,
}

impl Moment {
    /// Who works on a ticket; of several, the one that began last.
    pub fn on(&self, ticket_id: &str) -> Option<&Worker> {
        let mut workers = self.workers.iter();
        workers.rfind(|worker| worker.ticket_id == ticket_id)
    }
}

/// Who works on a ticket, on its row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AtWork {
    pub session_id: String,
    /// Agent profile id; empty when nothing says who it is.
    pub who: String,
    /// On a team board, the member on whose machine it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// What it does now, in a few words.
    pub doing: Option<String>,
    /// When its turn began, epoch ms; null for a turn already running when the worker started.
    pub since: Option<i64>,
}

impl From<&Worker> for AtWork {
    fn from(worker: &Worker) -> Self {
        Self {
            session_id: worker.session_id.clone(),
            who: worker.who.clone(),
            owner: worker.owner.clone(),
            doing: worker.doing.clone(),
            since: worker.since,
        }
    }
}

/* ── keeping it ───────────────────────────────────────────────────────── */

/// The running sessions, and who was last said to work on what.
#[derive(Default)]
pub struct Watch {
    ctx: OnceLock<Weak<Ctx>>,
    sessions: Mutex<Sessions>,
    /// Session → (ticket, project), as `working.updated` last told.
    told: Mutex<BTreeMap<String, (String, Option<String>)>>,
    telling: AtomicBool,
    /// What runs here changed since the machine with the team board was told.
    unsaid: AtomicBool,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|p| p.into_inner())
}

impl Watch {
    /// Change the sessions as an event would; who works is told if it changed.
    pub fn change(&self, change: impl FnOnce(&mut Sessions) -> bool) {
        if change(&mut lock(&self.sessions)) {
            self.unsaid.store(true, Ordering::SeqCst);
            self.tell();
        }
    }

    /// The sessions that run on this machine, for the one with the team board.
    pub fn running_here(&self) -> Vec<RunsThere> {
        let sessions = lock(&self.sessions);
        let rows = sessions.running.iter().map(|(id, running)| RunsThere {
            session_id: id.clone(),
            since: running.since,
        });
        rows.collect()
    }

    /// The sessions that run, here and on the connected machines of the team.
    fn everywhere(&self) -> Sessions {
        let mut sessions = lock(&self.sessions).clone();
        if let Some(ctx) = self.ctx.get().and_then(Weak::upgrade) {
            for (owner, found) in ctx.team.running(&ctx.members.roster()) {
                sessions.join(&owner, found);
            }
        }
        sessions
    }

    pub fn workers(&self, board: &Board, context: &BoardContext) -> Vec<Worker> {
        who_works(board, context, &self.everywhere())
    }

    /// Now, in a zone (UTC when it is `None`).
    pub fn moment(
        &self,
        board: &Board,
        context: &BoardContext,
        zone: Option<&str>,
        person: Person,
    ) -> Result<Moment, String> {
        Ok(Moment {
            calendar: Calendar::new(chrono::Utc::now(), days::zone(zone)?),
            workers: self.workers(board, context),
            person,
        })
    }

    /// After a write of the board or a word of a machine of the team, which may
    /// change who is on what.
    pub fn poke(&self) {
        if !lock(&self.told).is_empty() || !self.everywhere().is_empty() {
            self.tell();
        }
    }

    /// Say who works when that changed, once for the changes of a moment.
    fn tell(&self) {
        let Some(ctx) = self.ctx.get().and_then(Weak::upgrade) else {
            return;
        };
        let heard = anyone_listens(&ctx) || ctx.remote.link().is_some();
        if !heard || self.telling.swap(true, Ordering::SeqCst) {
            return;
        }
        tokio::spawn(async move {
            tokio::time::sleep(SETTLE).await;
            ctx.working.telling.store(false, Ordering::SeqCst);
            if ctx.working.unsaid.swap(false, Ordering::SeqCst)
                && let Some(link) = ctx.remote.link()
            {
                link.greet();
            }
            let Ok(board) = ctx.store.read().await else {
                return;
            };
            let context = BoardContext::from(&config_snapshot(&ctx.config));
            let now = assignments(&board, &ctx.working.workers(&board, &context));
            let before = std::mem::replace(&mut *lock(&ctx.working.told), now.clone());
            if let Some(event) = working_event(&board, &before, &now) {
                announce_working(&ctx, &event).await;
            }
        });
    }
}

type Assignments = BTreeMap<String, (String, Option<String>)>;

fn assignments(board: &Board, workers: &[Worker]) -> Assignments {
    workers
        .iter()
        .map(|worker| {
            let project = board
                .tickets
                .get(&worker.ticket_id)
                .and_then(|ticket| ticket.project_id.clone());
            (
                worker.session_id.clone(),
                (worker.ticket_id.clone(), project),
            )
        })
        .collect()
}

/// `working.updated` with the projects of the sessions that began, ended or
/// went to another ticket; `None` when none did.
pub fn working_event(
    board: &Board,
    before: &Assignments,
    now: &Assignments,
) -> Option<WorkingEvent> {
    if before == now {
        return None;
    }
    let differ = |from: &Assignments, to: &Assignments| -> Vec<String> {
        from.iter()
            .filter(|(session, at)| to.get(*session) != Some(at))
            .filter_map(|(_, (_, project))| project.clone())
            .collect()
    };
    let ids: BTreeSet<String> = differ(before, now)
        .into_iter()
        .chain(differ(now, before))
        .collect();
    let projects = ids
        .iter()
        .filter_map(|id| board.projects.get(id))
        .map(|project| EntityRef {
            id: project.id.clone(),
            name: project.name.clone(),
        })
        .collect();
    Some(WorkingEvent {
        event: WORKING_EVENT.to_string(),
        project_ids: ids.into_iter().collect(),
        at: crate::board::now(),
        projects,
    })
}

/// The fields of `session::on-status-changed` read here.
#[derive(Debug, Deserialize, JsonSchema)]
struct StatusChanged {
    session_id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    previous_status: String,
    #[serde(default)]
    timestamp: i64,
}

/// The fields of `harness::on-turn-completed` read here.
#[derive(Debug, Deserialize, JsonSchema)]
struct TurnEnded {
    session_id: String,
    #[serde(default)]
    timestamp: i64,
}

/// What an observer delivers (`capture: input`): the event as `input`.
#[derive(Debug, Deserialize, JsonSchema)]
struct Delivery<T> {
    input: T,
}

/// A time an event says, or now when it says none.
fn stamp(timestamp: i64) -> i64 {
    match timestamp {
        1.. => timestamp,
        _ => chrono::Utc::now().timestamp_millis(),
    }
}

/// Follow the sessions: the observers stay pending while no session-manager and
/// no harness are there.
pub fn register(ctx: &Arc<Ctx>) {
    let _ = ctx.working.ctx.set(Arc::downgrade(ctx));
    let here = ctx.clone();
    ctx.iii.register_function(
        ON_STATUS_FN,
        RegisterFunction::new_async(move |delivery: Delivery<StatusChanged>| {
            let ctx = here.clone();
            async move {
                let event = delivery.input;
                let at = stamp(event.timestamp);
                ctx.working.change(|sessions| match event.status.as_str() {
                    "working" => {
                        sessions.began(&event.session_id, at, event.previous_status != "working")
                    }
                    _ => sessions.ended(&event.session_id, at),
                });
                Ok::<Ack, Error>(Ack { ok: true })
            }
        })
        .description("Internal: an agent session began or ended its work.")
        .metadata(json!({ "internal": true })),
    );
    // A session at work changes its reason at every step: only the start and the end matter.
    ctx.iii.observe(
        Source::function(STATUS_SOURCE)
            .filters(json!({ "$or": [
                { "input.status": { "$ne": "working" } },
                { "input.previous_status": { "$ne": "working" } },
            ] }))
            .capture([Capture::Input]),
        ON_STATUS_FN,
    );
    let here = ctx.clone();
    ctx.iii.register_function(
        ON_TURN_FN,
        RegisterFunction::new_async(move |delivery: Delivery<TurnEnded>| {
            let ctx = here.clone();
            async move {
                let event = delivery.input;
                let at = stamp(event.timestamp);
                ctx.working
                    .change(|sessions| sessions.ended(&event.session_id, at));
                Ok::<Ack, Error>(Ack { ok: true })
            }
        })
        .description("Internal: the last turn of an agent session ended.")
        .metadata(json!({ "internal": true })),
    );
    ctx.iii.observe(
        Source::function(TURN_SOURCE)
            .filters(json!({ "input.terminal": { "$eq": true } }))
            .capture([Capture::Input]),
        ON_TURN_FN,
    );
}

/// The sessions that run, as `session::list` tells them.
async fn running_sessions(ctx: &Ctx) -> Result<Vec<(String, i64)>, Error> {
    let mut found = Vec::new();
    let mut cursor = Value::Null;
    // A page repeated for ever must not hold it: no board has 10,000 agents at once.
    for _ in 0..20 {
        let mut payload = json!({ "status": "working", "limit": 500 });
        if !cursor.is_null() {
            payload["cursor"] = cursor.clone();
        }
        let page = ctx
            .iii
            .call(CallRequest {
                function_id: "session::list".into(),
                payload,
                action: None,
                timeout_ms: Some(10_000),
            })
            .await?;
        for session in page["sessions"].as_array().into_iter().flatten() {
            if let Some(id) = session["session_id"].as_str() {
                found.push((id.to_string(), session["updated_at"].as_i64().unwrap_or(0)));
            }
        }
        cursor = page["next_cursor"].clone();
        if cursor.as_str().is_none_or(str::is_empty) {
            break;
        }
    }
    Ok(found)
}

/// Whether a `harness::status` answer says a turn is running. A session the
/// harness doesn't know runs elsewhere: then what the session says of itself
/// holds.
fn is_running(status: &Value) -> bool {
    status.is_null()
        || matches!(
            status["status"].as_str(),
            Some("running" | "awaiting_functions")
        )
}

/// Read the running sessions again. The ones that would be shown on a ticket
/// are asked of the harness too: a session whose worker died is "working" in
/// its record until someone puts it right.
async fn read_again(ctx: &Ctx) -> Result<(), Error> {
    let asked_at = chrono::Utc::now().timestamp_millis();
    let found = running_sessions(ctx).await?;
    ctx.working
        .change(|sessions| sessions.listed(&found, asked_at));
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let context = BoardContext::from(&config_snapshot(&ctx.config));
    let shown: Vec<String> = match ctx.remote.link() {
        // Any of them can be on a ticket there.
        Some(_) => lock(&ctx.working.sessions)
            .running
            .keys()
            .cloned()
            .collect(),
        None => {
            let workers = ctx.working.workers(&board, &context);
            workers
                .into_iter()
                .map(|worker| worker.session_id)
                .collect()
        }
    };
    for session_id in shown {
        let Some(known) = lock(&ctx.working.sessions).get(&session_id).copied() else {
            continue;
        };
        let runs = match harness_status(ctx, &session_id).await {
            Ok(status) => is_running(&status),
            Err(_) => false,
        };
        if !runs {
            ctx.working
                .change(|sessions| sessions.forget(&session_id, &known));
        }
    }
    Ok(())
}

pub fn spawn_reads(ctx: Arc<Ctx>) {
    tokio::spawn(async move {
        let mut wait = RETRY;
        loop {
            match read_again(&ctx).await {
                Ok(()) => wait = READ_EVERY,
                Err(error) => {
                    // Not there: nobody works. One failure may be a restart; a second one is not.
                    tracing::debug!(%error, "the running sessions cannot be read; nobody is shown at work");
                    if wait > RETRY {
                        ctx.working
                            .change(|sessions| sessions.listed(&[], i64::MAX));
                    }
                    wait = if wait >= READ_EVERY {
                        RETRY
                    } else {
                        (wait * 2).min(READ_EVERY)
                    };
                }
            }
            tokio::time::sleep(wait).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_event_never_undoes_a_newer_one() {
        let mut sessions = Sessions::default();
        assert!(sessions.began("s", 100, true));
        assert!(!sessions.began("s", 110, false), "it runs already");
        assert_eq!(sessions.get("s").unwrap().since, Some(100));
        assert!(!sessions.ended("s", 90), "the end of the turn before");
        assert!(sessions.ended("s", 200));
        assert!(
            !sessions.began("s", 150, true),
            "the start came after its end"
        );
        assert!(sessions.is_empty());
        // The next turn, and one that began while the end of the last was on its way.
        assert!(sessions.began("s", 300, true));
        assert!(!sessions.began("s", 400, true));
        assert_eq!(sessions.get("s").unwrap().since, Some(400));
        assert!(!sessions.ended("s", 350));
        assert!(!sessions.is_empty());
    }

    #[test]
    fn a_late_end_and_a_late_answer_leave_the_newer_turn_alone() {
        let mut sessions = Sessions::default();
        sessions.ended("s", 200);
        sessions.ended("s", 100);
        assert!(!sessions.began("s", 150, true), "it ended after that");

        // The harness was asked about the turn before this one.
        sessions.began("s", 300, true);
        let known = *sessions.get("s").unwrap();
        sessions.began("s", 400, true);
        assert!(!sessions.forget("s", &known));
        let known = *sessions.get("s").unwrap();
        assert!(sessions.forget("s", &known) && sessions.is_empty());
        assert!(!sessions.forget("s", &known));
    }

    #[test]
    fn a_list_puts_right_what_was_missed() {
        let found = |ids: &[(&str, i64)]| -> Vec<(String, i64)> {
            ids.iter().map(|(id, at)| (id.to_string(), *at)).collect()
        };
        let mut sessions = Sessions::default();
        sessions.began("gone", 100, true);
        sessions.began("new", 1_001, true);
        sessions.began("known", 100, true);
        sessions.ended("over", 900);
        assert!(sessions.listed(
            &found(&[("known", 700), ("missed", 800), ("over", 850)]),
            1_000
        ));
        let ids: Vec<&str> = sessions.running.keys().map(String::as_str).collect();
        assert_eq!(
            ids,
            ["known", "missed", "new"],
            "one that began since is kept"
        );
        assert_eq!(sessions.get("known").unwrap().since, Some(100));
        assert_eq!(
            sessions.get("missed").unwrap().since,
            None,
            "when it last changed is not when its turn began"
        );
        assert!(!sessions.listed(
            &found(&[("known", 700), ("missed", 800), ("new", 1_001)]),
            2_000
        ));
        assert!(sessions.listed(&[], i64::MAX));
        assert!(sessions.is_empty());
    }

    #[test]
    fn what_runs_elsewhere_is_counted_in_and_never_takes_the_place_of_what_runs_here() {
        let there = |id: &str| RunsThere {
            session_id: id.into(),
            since: Some(500),
        };
        let mut sessions = Sessions::default();
        sessions.began("here", 100, true);
        sessions.join("ana", vec![there("here"), there("hers")]);
        assert_eq!(sessions.get("here").unwrap().since, Some(100));
        assert_eq!(sessions.get("hers").unwrap().since, Some(500));
        assert_eq!(sessions.owners.get("here"), None);
        assert_eq!(sessions.owners["hers"], "ana");
    }

    #[test]
    fn the_harness_has_the_last_word_when_it_knows_the_session() {
        assert!(is_running(&Value::Null));
        assert!(is_running(&json!({ "status": "running" })));
        assert!(is_running(&json!({ "status": "awaiting_functions" })));
        assert!(!is_running(
            &json!({ "status": "completed", "observing": true })
        ));
        assert!(!is_running(&json!({ "status": "failed" })));
    }
}
