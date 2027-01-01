//! Who asks, and what of an answer they may see.
//!
//! The harness marks the calls it makes for an agent with the agent's chat
//! (`__harness_session`). Such a call reads its own chat's schedules whole. Of
//! any other it gets what is named here, and `redacted: true`: when it runs,
//! the function it calls and how it went, and nothing anybody wrote into it or
//! got out of it. Calls without the mark, from an app, the CLI or a worker, the
//! harness's own included, are answered whole.
//!
//! Every answer of this worker goes out through [`serve`], whatever the
//! function does: a change answers with the schedule too.

use std::future::Future;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::keeper::codes::BROKEN_SCHEDULE;
use crate::log::{Asker, Hour, Run};
use crate::manage::{DeleteResponse, RunResponse, RunsResponse, ScheduleResponse};
use crate::schedules::{
    AgentRow, Clash, FiresResponse, ListResponse, Mark, OptionsResponse, Origin, Owner,
    PreviewResponse, RowTarget, SavedRow, ScheduleFires, ScheduleRow, Target, WaitingRow, refused,
};
use crate::titles;

/// What the harness writes in the metadata of a call it makes for an agent's
/// chat. Agents cannot write it.
pub const SESSION_STAMP: &str = "__harness_session";

/// What a broken record is, for who may not read what is in it.
const BROKEN: &str = "what is stored for it is not a schedule this worker can run";

/// Whose call this is, as far as what they may read goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reader {
    /// A person's app, the CLI or a worker.
    Anybody,
    /// An agent, in this chat. `None` when the mark names none: it has no
    /// schedule of its own.
    Agent(Option<String>),
}

impl Reader {
    pub fn of(metadata: Option<&Value>) -> Self {
        match metadata.map_or(&Value::Null, |metadata| &metadata[SESSION_STAMP]) {
            Value::Null => Self::Anybody,
            session => Self::Agent(session.as_str().map(str::to_string)),
        }
    }

    /// Of the call being served.
    fn calling() -> Self {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        Self::of(metadata.as_ref())
    }

    /// Whether the schedule of `owner` is theirs to read.
    fn owns(&self, owner: &Owner) -> bool {
        self.is_of(owner.session_id.as_deref())
    }

    /// Whether what is `session`'s is theirs to read.
    fn is_of(&self, session: Option<&str>) -> bool {
        match self {
            Self::Anybody => true,
            Self::Agent(own) => own.is_some() && own.as_deref() == session,
        }
    }

    /// Who asked, as they may know it: an agent hears names only from its
    /// own chat. Of anybody else, that it was an agent, or nothing.
    fn asker(&self, asker: Asker) -> Asker {
        if self.is_of(asker.session_id.as_deref()) {
            return asker;
        }
        let agent = asker.session_id.is_some();
        Asker {
            name: agent.then(|| "agent".to_string()),
            session_id: None,
        }
    }

    /// From when on the runs of one they own are theirs to read. `None` for
    /// all of them.
    fn reads_since(&self, owner: &Owner) -> Option<i64> {
        match self {
            Self::Anybody => None,
            Self::Agent(_) => owner.since,
        }
    }

    /// The answer as they may see it. A refusal may quote a stored record.
    pub fn tell<Answer: Told>(&self, answer: Result<Answer, Error>) -> Result<Answer, Error> {
        match (self, answer) {
            (Self::Anybody, answer) => answer,
            (_, Ok(answer)) => Ok(answer.told_to(self)),
            (_, Err(Error::Remote { code, .. })) if code == BROKEN_SCHEDULE => {
                let message = format!("this schedule cannot run: {BROKEN}. It can be deleted");
                Err(refused(BROKEN_SCHEDULE, message))
            }
            (_, refusal) => refusal,
        }
    }
}

/// An answer that knows whose schedules it speaks of.
pub trait Told: Sized {
    fn told_to(self, reader: &Reader) -> Self;
}

/// Registers a function. Its answers are told to whoever calls as they may
/// see them.
pub fn serve<Request, Answer, Work>(
    iii: &IIIClient,
    function_id: &'static str,
    description: &'static str,
    work: impl Fn(Request) -> Work + Send + Sync + 'static,
) -> FunctionRef
where
    Request: DeserializeOwned + JsonSchema + Send + 'static,
    Answer: Told + Serialize + JsonSchema + Send + 'static,
    Work: Future<Output = Result<Answer, Error>> + Send + 'static,
{
    iii.register_function(
        function_id,
        RegisterFunction::new_async(move |request: Request| {
            let reader = Reader::calling();
            let answer = work(request);
            async move { reader.tell(answer.await) }
        })
        .description(description)
        .metadata(titles::metadata(function_id)),
    )
}

// What stays is named, field by field. The patterns have no `..`: a field that
// is added does not compile until somebody decides here who sees it.

fn run_of_others(run: Run) -> Run {
    let Run {
        webhook,
        id,
        status,
        scheduled_at,
        started_at,
        took_ms,
        error: _,
        session_id: _,
        previous_session_id: _,
        quiet,
        nothing_to_do,
        reason: _,
        late,
        count,
        until,
        skipped_by: _,
        waited_for,
    } = run;
    Run {
        webhook,
        id,
        status,
        scheduled_at,
        started_at,
        took_ms,
        error: None,
        session_id: None,
        previous_session_id: None,
        quiet,
        nothing_to_do,
        reason: None,
        late,
        count,
        until,
        skipped_by: None,
        waited_for,
    }
}

fn mark_of_others(mark: Mark) -> Mark {
    let Mark {
        id,
        at,
        status,
        count,
        until,
        skipped_by: _,
        waited_for,
    } = mark;
    Mark {
        id,
        at,
        status,
        count,
        until,
        skipped_by: None,
        waited_for,
    }
}

fn owner_of_others(owner: Owner) -> Owner {
    let Owner {
        kind,
        name: _,
        session_id: _,
        since: _,
    } = owner;
    Owner {
        kind,
        name: None,
        session_id: None,
        since: None,
    }
}

/// A run as the agent whose schedule it is now may see it: whole, unless it
/// was claimed for who had the schedule before; who asked for it not to run
/// named only when it was their chat.
fn run_of_the_owners(run: Run, since: Option<i64>, reader: &Reader) -> Run {
    match since.is_some_and(|since| run.started_at.unwrap_or(run.at()) <= since) {
        true => run_of_others(run),
        false => Run {
            skipped_by: run.skipped_by.map(|by| reader.asker(by)),
            ..run
        },
    }
}

fn target_of_others(target: RowTarget) -> RowTarget {
    match target {
        RowTarget::Function(Target {
            function_id,
            namespace,
            input: _,
        }) => RowTarget::Function(Target {
            function_id,
            namespace,
            input: None,
        }),
        RowTarget::Agent { agent: _ } => RowTarget::Agent {
            agent: AgentRow::default(),
        },
    }
}

/// What a person calls a schedule by is known to an agent they ask to pause
/// it. A chat's is the title of the chat.
fn name_of_others(origin: Origin, name: Option<String>) -> Option<String> {
    name.filter(|_| match origin {
        Origin::Saved | Origin::Code => true,
        Origin::Chat => false,
    })
}

fn saved_of_others(saved: SavedRow) -> SavedRow {
    let SavedRow {
        webhook: _,
        revision,
        missed,
        overlap,
        timeout_ms,
        max_fires: _,
        fired,
        expires_at: _,
        authority: _,
        created_by: _,
        created_at: _,
        updated_at: _,
        last,
        last_failed,
        running,
        running_ids,
        skipped_at,
        skipped_by: _,
        waiting,
    } = saved;
    SavedRow {
        webhook: None,
        revision,
        missed,
        overlap,
        timeout_ms,
        max_fires: None,
        fired,
        expires_at: None,
        authority: None,
        created_by: None,
        created_at: None,
        updated_at: None,
        last: last.map(run_of_others),
        last_failed: last_failed.map(run_of_others),
        running,
        running_ids,
        skipped_at,
        skipped_by: None,
        waiting: waiting.map(waiting_of_others),
    }
}

/// How many ran, not when its agent last answered.
fn hour_of_others(hour: Hour) -> Hour {
    Hour {
        answered_at: None,
        ..hour
    }
}

/// Why nothing runs, and until when: how often it would have run since says
/// more of somebody's use than that.
fn waiting_of_others(waiting: WaitingRow) -> WaitingRow {
    let WaitingRow {
        reason,
        since: _,
        until,
        provider_named: _,
        passed: _,
        run_id: _,
        tries: _,
    } = waiting;
    WaitingRow {
        reason,
        since: None,
        until,
        provider_named: None,
        passed: None,
        run_id: None,
        tries: None,
    }
}

fn row_of_others(row: ScheduleRow) -> ScheduleRow {
    let ScheduleRow {
        id,
        origin,
        name,
        owner,
        target,
        expression,
        timezone,
        description,
        per_day,
        enabled,
        next_at,
        since,
        ends_at,
        fires,
        failed,
        dropped,
        filtered,
        broken,
        redacted: _,
        saved,
    } = row;
    // Of a broken one these are whatever its record says they are.
    let (expression, timezone) = match broken {
        Some(_) => (String::new(), "UTC".to_string()),
        None => (expression, timezone),
    };
    ScheduleRow {
        id,
        origin,
        name: name_of_others(origin, name),
        owner: owner_of_others(owner),
        target: target.map(target_of_others),
        expression,
        timezone,
        description,
        per_day,
        enabled,
        next_at,
        since,
        ends_at,
        fires,
        failed,
        dropped,
        filtered,
        broken: broken.map(|_| BROKEN.to_string()),
        redacted: true,
        saved: saved.map(saved_of_others),
    }
}

impl Told for ScheduleRow {
    fn told_to(mut self, reader: &Reader) -> Self {
        if !reader.owns(&self.owner) {
            return row_of_others(self);
        }
        let since = reader.reads_since(&self.owner);
        if let Some(saved) = &mut self.saved {
            for run in [&mut saved.last, &mut saved.last_failed] {
                let told = run.clone().map(|run| run_of_the_owners(run, since, reader));
                self.redacted |= told != *run;
                *run = told;
            }
            let skipped_by = saved.skipped_by.clone().map(|by| reader.asker(by));
            // Who made it is theirs to know when their chat did: it has had
            // it since it was made.
            let created_by = saved.created_by.clone().filter(|_| since.is_none());
            self.redacted |= skipped_by != saved.skipped_by || created_by != saved.created_by;
            (saved.skipped_by, saved.created_by) = (skipped_by, created_by);
        }
        self
    }
}

impl Told for ScheduleResponse {
    fn told_to(self, reader: &Reader) -> Self {
        let Self { schedule, durable } = self;
        Self {
            schedule: schedule.told_to(reader),
            durable,
        }
    }
}

impl Told for ListResponse {
    fn told_to(self, reader: &Reader) -> Self {
        let Self {
            store,
            durable,
            clock,
            schedules,
        } = self;
        Self {
            store,
            durable,
            clock,
            schedules: schedules
                .into_iter()
                .map(|row| row.told_to(reader))
                .collect(),
        }
    }
}

impl Told for FiresResponse {
    fn told_to(self, reader: &Reader) -> Self {
        let Self { clock, schedules } = self;
        let told = |mut row: ScheduleFires| {
            if let Some(owner) = row.owner.as_ref().filter(|owner| reader.owns(owner)) {
                let since = reader.reads_since(owner);
                for mark in &mut row.runs {
                    let told = match since.is_some_and(|since| mark.at < since) {
                        true => None,
                        false => mark.skipped_by.clone().map(|by| reader.asker(by)),
                    };
                    row.redacted |= told != mark.skipped_by;
                    mark.skipped_by = told;
                }
                return row;
            }
            let ScheduleFires {
                id,
                fires,
                band,
                runs,
                known_from,
                redacted: _,
                owner: _,
            } = row;
            ScheduleFires {
                id,
                fires,
                band,
                runs: runs.into_iter().map(mark_of_others).collect(),
                known_from,
                redacted: true,
                owner: None,
            }
        };
        Self {
            clock,
            schedules: schedules.into_iter().map(told).collect(),
        }
    }
}

impl Told for PreviewResponse {
    fn told_to(self, reader: &Reader) -> Self {
        let Self {
            clock,
            fires,
            description,
            per_day,
            clashes,
        } = self;
        let told = |clash: Clash| {
            if reader.owns(&clash.owner) {
                return clash;
            }
            let Clash {
                id,
                origin,
                name,
                owner,
                at,
                redacted: _,
            } = clash;
            Clash {
                id,
                origin,
                name: name_of_others(origin, name),
                owner: owner_of_others(owner),
                at,
                redacted: true,
            }
        };
        Self {
            clock,
            fires,
            description,
            per_day,
            clashes: clashes.into_iter().map(told).collect(),
        }
    }
}

impl Told for RunsResponse {
    fn told_to(mut self, reader: &Reader) -> Self {
        if reader.owns(&self.owner) {
            let since = reader.reads_since(&self.owner);
            for run in &mut self.runs {
                let told = run_of_the_owners(run.clone(), since, reader);
                self.redacted |= told != *run;
                *run = told;
            }
            return self;
        }
        let Self {
            id,
            origin,
            owner,
            totals,
            hours,
            runs,
            before,
            redacted: _,
        } = self;
        Self {
            id,
            origin,
            owner: owner_of_others(owner),
            totals,
            hours: hours.into_iter().map(hour_of_others).collect(),
            runs: runs.into_iter().map(run_of_others).collect(),
            before,
            redacted: true,
        }
    }
}

impl Told for RunResponse {
    fn told_to(self, reader: &Reader) -> Self {
        if reader.is_of(self.session.as_deref()) {
            return self;
        }
        Self {
            run: run_of_others(self.run),
            redacted: true,
            session: None,
        }
    }
}

impl Told for DeleteResponse {
    fn told_to(self, _: &Reader) -> Self {
        self
    }
}

/// Names, expressions and timezones.
impl Told for OptionsResponse {
    fn told_to(self, _: &Reader) -> Self {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;
    use crate::definition::{EachRun, Missed, Overlap};
    use crate::describe::Description;
    use crate::log::{Reason, RunStatus};
    use crate::schedules::{AuthorityRow, OwnerKind};

    const SECRET: &str = "secret";

    /// Every field has something in it, `secret` wherever somebody's text goes.
    fn run() -> Run {
        Run {
            webhook: true,
            id: "r-1".into(),
            status: RunStatus::Failed,
            scheduled_at: Some(1),
            started_at: Some(2),
            took_ms: Some(3),
            error: Some(SECRET.into()),
            session_id: Some(SECRET.into()),
            previous_session_id: Some(SECRET.into()),
            quiet: true,
            nothing_to_do: true,
            reason: Some(SECRET.into()),
            late: true,
            count: Some(4),
            until: Some(5),
            skipped_by: Some(asker()),
            waited_for: Some(Reason::Limit),
        }
    }

    /// The chat's own agent: an owner reads it whole.
    fn asker() -> Asker {
        Asker {
            name: Some(SECRET.into()),
            session_id: Some("s-1".into()),
        }
    }

    fn owner(session: &str) -> Owner {
        Owner {
            kind: OwnerKind::Agent,
            name: Some(SECRET.into()),
            session_id: Some(session.into()),
            since: None,
        }
    }

    fn function() -> RowTarget {
        RowTarget::Function(Target {
            function_id: "acme::pay".into(),
            namespace: Some("shop".into()),
            input: Some(json!({ "account": SECRET })),
        })
    }

    fn row(session: &str) -> ScheduleRow {
        ScheduleRow {
            id: "s-1".into(),
            origin: Origin::Saved,
            name: Some("Nightly report".into()),
            owner: owner(session),
            target: Some(function()),
            expression: "0 0 9 * * *".into(),
            timezone: "America/Sao_Paulo".into(),
            description: Description::Custom,
            per_day: 1,
            enabled: true,
            next_at: Some(6),
            since: 7,
            ends_at: Some(8),
            fires: 9,
            failed: 10,
            dropped: 11,
            filtered: true,
            broken: Some(format!("unknown field `{SECRET}`")),
            redacted: true,
            saved: Some(SavedRow {
                webhook: Some(crate::webhook::Webhook {
                    endpoint: SECRET.into(),
                    settings: Default::default(),
                }),
                revision: 12,
                missed: Missed::RunOnce,
                overlap: Overlap::Queue,
                timeout_ms: 13,
                max_fires: Some(14),
                fired: 20,
                expires_at: Some(15),
                authority: Some(AuthorityRow { via: SECRET.into() }),
                created_by: Some(SECRET.into()),
                created_at: Some(16),
                updated_at: Some(17),
                last: Some(run()),
                last_failed: Some(run()),
                running: 18,
                running_ids: vec!["r1".into()],
                skipped_at: Some(19),
                skipped_by: Some(asker()),
                waiting: Some(waiting()),
            }),
        }
    }

    fn waiting() -> WaitingRow {
        WaitingRow {
            reason: Reason::Limit,
            since: Some(20),
            until: Some(21),
            provider_named: Some(true),
            passed: Some(22),
            run_id: Some("r-2".into()),
            tries: Some(23),
        }
    }

    fn other() -> Reader {
        Reader::Agent(Some("s-other".into()))
    }

    fn fields(value: &impl Serialize) -> BTreeSet<String> {
        let value = serde_json::to_value(value).unwrap();
        value.as_object().unwrap().keys().cloned().collect()
    }

    fn declared<T: JsonSchema>() -> BTreeSet<String> {
        let schema = schemars::schema_for!(T).schema;
        let object = schema.object.expect("an object");
        object.properties.keys().cloned().collect()
    }

    fn named(names: &str) -> BTreeSet<String> {
        names.split_whitespace().map(str::to_string).collect()
    }

    /// `stays` and `hidden` name every field `whole` can have, and `told` has
    /// the first only.
    fn classified<T: Serialize + JsonSchema>(whole: &T, told: &T, stays: &str, hidden: &str) {
        let what = std::any::type_name::<T>();
        let (stays, hidden) = (named(stays), named(hidden));
        assert_eq!(
            fields(whole),
            declared::<T>(),
            "{what}: the test fills every field"
        );
        assert_eq!(
            &stays | &hidden,
            declared::<T>(),
            "{what}: a field nobody classified"
        );
        assert_eq!(fields(told), stays, "{what}");
    }

    #[test]
    fn what_an_agent_reads_of_another_chat_is_named_field_by_field() {
        let told = row("s-1").told_to(&other());
        classified(
            &row("s-1"),
            &told,
            "id origin name owner target expression timezone description per_day enabled next_at \
             since ends_at fires failed dropped filtered broken redacted revision missed overlap \
             timeout_ms fired last last_failed running running_ids skipped_at waiting",
            "webhook max_fires expires_at authority created_by created_at updated_at skipped_by",
        );
        classified(
            &run(),
            &run_of_others(run()),
            "webhook id status scheduled_at started_at took_ms quiet nothing_to_do late count until waited_for",
            "error session_id previous_session_id reason skipped_by",
        );
        classified(
            &waiting(),
            &waiting_of_others(waiting()),
            "reason until",
            "since provider_named passed run_id tries",
        );
        let mark = Mark {
            id: "r-1".into(),
            at: 1,
            status: RunStatus::Skipped,
            count: Some(2),
            until: Some(3),
            skipped_by: Some(asker()),
            waited_for: Some(Reason::Limit),
        };
        classified(
            &mark,
            &mark_of_others(mark.clone()),
            "id at status count until waited_for",
            "skipped_by",
        );
        classified(
            &owner("s-1"),
            &owner_of_others(owner("s-1")),
            "kind",
            "name session_id",
        );
        let target = serde_json::to_value(target_of_others(function())).unwrap();
        let callee = json!({ "function_id": "acme::pay", "namespace": "shop" });
        assert_eq!(target, callee);
        let agent = RowTarget::Agent {
            agent: AgentRow {
                prompt: Some(SECRET.into()),
                session_id: Some(SECRET.into()),
                chat: Some(SECRET.into()),
                profile: Some(SECRET.into()),
                model: Some(SECRET.into()),
                harness: Some(SECRET.into()),
                each_run: Some(EachRun::NewChat),
                quiet: true,
                only_if: Some(Target {
                    function_id: SECRET.into(),
                    namespace: None,
                    input: Some(json!(SECRET)),
                }),
            },
        };
        let agent = serde_json::to_value(target_of_others(agent)).unwrap();
        assert_eq!(agent, json!({ "agent": {} }));
        assert!(!json!(told).to_string().contains(SECRET), "{told:?}");
    }

    #[test]
    fn its_own_chat_s_and_a_call_nobody_marked_are_whole() {
        let whole = json!(row("s-1"));
        for reader in [Reader::Anybody, Reader::Agent(Some("s-1".into()))] {
            assert_eq!(json!(row("s-1").told_to(&reader)), whole, "{reader:?}");
        }
        let mut persons = row("s-1");
        persons.owner.session_id = None;
        // A mark that names no chat owns nothing, a person's included.
        for reader in [other(), Reader::Agent(None)] {
            let told = json!(persons.clone().told_to(&reader));
            assert_eq!(told["redacted"], json!(true), "{reader:?}");
            assert!(!told.to_string().contains(SECRET), "{reader:?}");
        }
    }

    #[test]
    fn the_mark_says_who_reads() {
        let of = |metadata: Value| Reader::of(Some(&metadata));
        assert_eq!(Reader::of(None), Reader::Anybody);
        assert_eq!(of(json!({ "trace": 1 })), Reader::Anybody);
        assert_eq!(of(json!({ SESSION_STAMP: null })), Reader::Anybody);
        let chat = Reader::Agent(Some("s-1".into()));
        assert_eq!(of(json!({ SESSION_STAMP: "s-1" })), chat);
        assert_eq!(of(json!({ SESSION_STAMP: 1 })), Reader::Agent(None));
    }

    #[test]
    fn a_chats_title_is_not_a_name_for_others() {
        let named = |origin: Origin| {
            let mut row = row("s-1");
            row.origin = origin;
            row.told_to(&other()).name
        };
        assert_eq!(named(Origin::Saved).as_deref(), Some("Nightly report"));
        assert_eq!(named(Origin::Code).as_deref(), Some("Nightly report"));
        assert_eq!(named(Origin::Chat), None);
    }

    #[test]
    fn a_broken_one_is_only_said_to_be_broken() {
        let told = row("s-1").told_to(&other());
        assert_eq!(told.broken.as_deref(), Some(BROKEN));
        assert_eq!(
            (told.expression.as_str(), told.timezone.as_str()),
            ("", "UTC")
        );
        let refusal = || -> Result<ScheduleRow, Error> {
            Err(refused(BROKEN_SCHEDULE, format!("cannot run: {SECRET}")))
        };
        let said = |reader: Reader| reader.tell(refusal()).unwrap_err().to_string();
        assert!(said(Reader::Anybody).contains(SECRET));
        assert!(!said(other()).contains(SECRET));
        assert!(said(other()).contains(BROKEN_SCHEDULE));
    }

    /// A run made before the schedule was theirs is told as of another's.
    #[test]
    fn of_its_runs_an_owner_reads_whole_those_since_it_has_it() {
        let mut row = row("s-1");
        row.owner.since = Some(4);
        // One that started in the very moment was claimed before the change.
        let started = |at: i64| Run {
            started_at: Some(at),
            ..run()
        };
        let (before, after) = (started(4), started(5));
        row.saved.as_mut().unwrap().last = Some(after.clone());
        row.saved.as_mut().unwrap().last_failed = Some(before.clone());
        let own = Reader::Agent(Some("s-1".into()));
        let told = row.clone().told_to(&own).saved.unwrap();
        assert_eq!(told.last, Some(after.clone()));
        assert_eq!(told.last_failed, Some(run_of_others(before.clone())));
        // A person reads every one.
        let whole = row.told_to(&Reader::Anybody).saved.unwrap();
        assert_eq!(whole.last_failed, Some(before.clone()));
        let history = RunsResponse {
            id: "s-1".into(),
            origin: Origin::Saved,
            owner: Owner {
                since: Some(4),
                ..owner("s-1")
            },
            totals: None,
            hours: Vec::new(),
            runs: vec![after.clone(), before.clone()],
            before: None,
            redacted: false,
        };
        let told = history.told_to(&own);
        assert_eq!(told.runs, [after, run_of_others(before)]);
        assert!(told.redacted);
    }

    fn named_asker(name: &str, session: Option<&str>) -> Asker {
        Asker {
            name: Some(name.into()),
            session_id: session.map(str::to_string),
        }
    }

    #[test]
    fn who_made_it_is_told_to_an_agent_only_when_its_chat_did() {
        let own = Reader::Agent(Some("s-1".into()));
        let mut made_here = row("s-1");
        made_here.saved.as_mut().unwrap().created_by = Some("agent".into());
        let told = made_here.clone().told_to(&own);
        assert_eq!(told.saved.unwrap().created_by.as_deref(), Some("agent"));
        // A person made it, on a machine with a name; the chat took it over.
        let mut taken = made_here;
        taken.owner.since = Some(4);
        taken.saved.as_mut().unwrap().created_by = Some("laptop".into());
        let told = taken.clone().told_to(&own);
        assert_eq!(told.saved.unwrap().created_by, None);
        assert!(told.redacted);
        let whole = taken.clone().told_to(&Reader::Anybody);
        assert_eq!(whole.saved.unwrap().created_by.as_deref(), Some("laptop"));
        // The same in a list, and in the answer to a change.
        let list = ListResponse {
            store: crate::schedules::Store::Ready,
            durable: Some(true),
            clock: crate::zone::Clock {
                timezone: "UTC".into(),
                now: 0,
                offsets: Vec::new(),
            },
            schedules: vec![taken.clone()],
        };
        let told = json!(list.told_to(&own));
        assert!(!told.to_string().contains("laptop"), "{told}");
        let answer = ScheduleResponse {
            schedule: taken,
            durable: Some(true),
        };
        let told = json!(answer.told_to(&own));
        assert!(!told.to_string().contains("laptop"), "{told}");
    }

    #[test]
    fn who_asked_to_skip_is_told_to_an_agent_only_when_its_chat_did() {
        let own = Reader::Agent(Some("s-1".into()));
        let asked = |by: Asker| Run {
            status: RunStatus::Skipped,
            skipped_by: Some(by),
            ..run()
        };
        let here = named_asker("agent", Some("s-1"));
        let person = named_asker("laptop", None);
        let elsewhere = named_asker("agent", Some("s-2"));
        let history = RunsResponse {
            id: "s-1".into(),
            origin: Origin::Saved,
            owner: owner("s-1"),
            totals: None,
            hours: Vec::new(),
            runs: vec![
                asked(here.clone()),
                asked(person.clone()),
                asked(elsewhere.clone()),
            ],
            before: None,
            redacted: false,
        };
        let told = history.clone().told_to(&own);
        let by: Vec<_> = told.runs.iter().map(|run| run.skipped_by.clone()).collect();
        assert_eq!(
            by,
            [
                Some(here.clone()),
                Some(Asker {
                    name: None,
                    session_id: None
                }),
                Some(named_asker("agent", None)),
            ]
        );
        assert!(told.redacted);
        // A person reads who it was.
        let whole = history.told_to(&Reader::Anybody);
        assert_eq!(whole.runs[1].skipped_by, Some(person.clone()));
        // The time to come somebody asked to skip, on the schedule itself.
        let mut skipping = row("s-1");
        skipping.saved.as_mut().unwrap().skipped_by = Some(person);
        let told = skipping.told_to(&own);
        assert_eq!(
            told.saved.unwrap().skipped_by,
            Some(Asker {
                name: None,
                session_id: None
            })
        );
    }
}
