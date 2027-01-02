//! The durable store.
//!
//! Everything the worker knows lives in one `database` connection. Two
//! disciplines are worth stating once, because every write here follows them:
//!
//! **Transactions are one-shot.** The interactive form
//! (`beginTransaction`/…/`commit`) pins a connection across round-trips, and
//! with four ingest jobs in flight that serializes the whole pipeline behind
//! whichever job is slowest. Each write is instead a single
//! `database::transaction` carrying every statement it needs.
//!
//! **State changes are compare-and-set.** A group's transition is decided
//! from a snapshot read a moment earlier, so the `UPDATE` carries the
//! `updated_ms` it saw and returns the id it changed. No row back means
//! somebody moved the group in between — a person resolving it while an
//! occurrence was landing — so the caller re-reads and decides again. That is
//! how "a record never undoes a human decision" survives concurrency instead
//! of being a comment on a function.

pub mod investigations;
pub mod schema;

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    ErrorSourceV1, GroupCountsV1, GroupState, GroupStatusV1, GroupTriageV1, IgnoreBaselineV1,
    IgnoreRuleV1, SentinelError, ids,
};

/// One statement and its bound parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Value>,
}

impl Statement {
    pub fn new(sql: impl Into<String>, params: Vec<Value>) -> Self {
        Self {
            sql: sql.into(),
            params,
        }
    }
}

/// `?` placeholders numbered `$1`, `$2`, … for Postgres, which takes no
/// other kind. The statements here are written once, in the `?` form SQLite
/// reads; a `?` inside a quoted literal or identifier, or in a `--` comment,
/// is left alone.
pub fn numbered_placeholders(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 16);
    let mut number = 0;
    let mut quote = None;
    let mut comment = false;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, comment, c) {
            (None, false, '?') => {
                number += 1;
                out.push_str(&format!("${number}"));
                continue;
            }
            (None, false, '\'' | '"') => quote = Some(c),
            // A doubled quote is an escape: it closes and reopens.
            (Some(open), _, _) if c == open => quote = None,
            (None, false, '-') if chars.peek() == Some(&'-') => comment = true,
            (_, true, '\n') => comment = false,
            _ => {}
        }
        out.push(c);
    }
    out
}

/// Whether a write failed because a unique constraint refused it: another
/// writer got there first. SQLite says so in words; through the `database`
/// worker Postgres only says "db error" beside its SQLSTATE, 23505.
pub(crate) fn is_conflict(error: &SentinelError) -> bool {
    let message = error.to_string().to_ascii_lowercase();
    message.contains("unique") || message.contains("constraint") || message.contains("23505")
}

/// A row keyed by column name, as `database::query` returns it.
pub type NamedRow = serde_json::Map<String, Value>;

/// One statement's result inside a transaction. Rows are positional here —
/// that is the shape `database::transaction` reports.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepResult {
    pub affected_rows: u64,
    pub rows: Vec<Vec<Value>>,
}

/// The SQL surface the store needs. Implemented over the `database` worker in
/// production and over an in-process SQLite in tests, so the statements
/// themselves are what gets tested.
#[async_trait]
pub trait Db: Send + Sync {
    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError>;
    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError>;
    /// Atomic and ordered; rolls back on the first failure.
    async fn transaction(&self, statements: &[Statement])
    -> Result<Vec<StepResult>, SentinelError>;
    /// Whether it is SQLite, for what only that one takes.
    async fn is_sqlite(&self) -> Result<bool, SentinelError> {
        Ok(false)
    }
}

/// Who moved a group.
///
/// A **role**, not a person. The console hands a worker no user identity, and
/// the engine's `_caller_worker_id` is a uuid — putting that in this column
/// would read as an identity without being one. What a reader actually wants
/// to know is whether a state came from the pipeline, from the agent, or from
/// somebody clicking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A new occurrence moved it: a regression, or an ignore running out.
    Ingest,
    /// An investigation recorded a diagnosis.
    Agent,
    /// A first pass started, or ended and gave the group back.
    Investigation,
    /// A person decided.
    Console,
    /// An agent asked for it, from its own chat, and whether a person approved
    /// that very call. They need not be asked: they may have said so before.
    Asked { session_id: String, by_person: bool },
}

/// Behind the chat of an [`Actor::Asked`] a person approved.
const BY_PERSON: &str = "+person";

impl Actor {
    /// As the history keeps it.
    fn stored(&self) -> String {
        match self {
            Self::Ingest => "ingest".into(),
            Self::Agent => "agent".into(),
            Self::Investigation => "investigation".into(),
            Self::Console => "console".into(),
            Self::Asked {
                session_id,
                by_person,
            } => {
                let approved = if *by_person { BY_PERSON } else { "" };
                format!("{}{session_id}{approved}", crate::asker::AGENT_MARK)
            }
        }
    }

    /// The role of a stored one, and of an agent's decision its chat and
    /// whether a person approved it.
    pub(crate) fn read(stored: &str) -> (&str, Option<(&str, bool)>) {
        match stored.strip_prefix(crate::asker::AGENT_MARK) {
            Some(asked) => {
                let session_id = asked.strip_suffix(BY_PERSON);
                let by_person = session_id.is_some();
                ("agent", Some((session_id.unwrap_or(asked), by_person)))
            }
            None => (stored, None),
        }
    }
}

/// One row recording a move, for the same transaction that makes it.
///
/// It belongs *in* that transaction rather than after it: a history that can
/// disagree with the state it describes is worse than no history, and the
/// compare-and-set already tells us whether the move happened.
pub fn transition_statement(
    group_id: &str,
    from: Option<GroupStatusV1>,
    to: GroupStatusV1,
    reason: Option<crate::GroupChangeReasonV1>,
    actor: Actor,
    at_ms: i64,
) -> Statement {
    Statement::new(
        "INSERT INTO sentinel_transitions \
         (id, group_id, from_status, to_status, reason, actor, at_ms) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        vec![
            json!(ids::transition_id()),
            json!(group_id),
            json!(from.map(|status| status.as_str())),
            json!(to.as_str()),
            json!(
                reason
                    .and_then(|reason| serde_json::to_value(reason).ok())
                    .and_then(|value| value.as_str().map(str::to_string))
            ),
            json!(actor.stored()),
            json!(at_ms),
        ],
    )
}

/// What a group looks like to a writer: the identity it is keyed by plus the
/// columns a transition reads.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupRow {
    pub id: String,
    pub updated_ms: i64,
    pub state: GroupState,
}

/// What recording an occurrence did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordOutcome {
    /// A group that did not exist before.
    Created { group_id: String },
    /// An occurrence on a known group, with the status it left it in.
    Counted {
        group_id: String,
        status: GroupStatusV1,
        changed: bool,
    },
    /// The same physical event was already recorded.
    Deduped { group_id: Option<String> },
}

/// A failure ready to be written: identity, attribution and the frozen
/// evidence, all already redacted.
#[derive(Debug, Clone, PartialEq)]
pub struct OccurrenceWrite {
    pub fingerprint: String,
    pub source: ErrorSourceV1,
    pub dedupe_key: String,
    pub at_ms: i64,
    pub namespace: String,
    pub service_name: String,
    pub function_id: Option<String>,
    pub exception_type: Option<String>,
    pub title: String,
    pub message: String,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub worker_version: Option<String>,
    /// No failure of this worker will ever carry another version: see
    /// [`crate::lifecycle::Seen::never_versioned`].
    pub never_versioned: bool,
    pub evidence: Option<String>,
    pub namespace_ambiguous: bool,
    /// Set when this write promotes a log that was already waiting: the row
    /// exists, so the transaction attaches it to the group instead of
    /// inserting a second one.
    pub pending_occurrence_id: Option<String>,
}

/// A group as it was read, held for a transaction that writes more than the
/// group. The other statements ask whether it still is what was read, and the
/// group's own UPDATE goes last: nothing is written when somebody moved it in
/// between, and a retry does not write twice.
///
/// `updated_ms` only grows ([`Held::next_ms`]), so it never comes back to what
/// a slow writer read.
pub(crate) struct Held<'a> {
    pub group_id: &'a str,
    pub updated_ms: i64,
}

impl Held<'_> {
    /// The condition of every statement between the first and the group's own.
    pub const STILL: &'static str =
        "EXISTS (SELECT 1 FROM sentinel_groups WHERE id = ? AND updated_ms = ?)";

    pub fn params(&self) -> [Value; 2] {
        [json!(self.group_id), json!(self.updated_ms)]
    }

    /// Takes the row, so that Postgres lets nobody move it before the
    /// transaction ends. Goes first; [`Held::is_held`] reads its answer.
    pub fn take(&self) -> Statement {
        Statement::new(
            "UPDATE sentinel_groups SET updated_ms = updated_ms WHERE id = ? AND updated_ms = ? \
             RETURNING id",
            self.params().to_vec(),
        )
    }

    pub fn is_held(steps: &[StepResult]) -> bool {
        steps
            .first()
            .is_some_and(|step| step.affected_rows > 0 || !step.rows.is_empty())
    }

    /// When the group changes now: later than what is there, whatever the clock says.
    pub fn next_ms(&self, now_ms: i64) -> i64 {
        now_ms.max(self.updated_ms + 1)
    }

    /// The move in the group's history.
    pub fn transition(
        &self,
        from: GroupStatusV1,
        to: &crate::Transition,
        actor: Actor,
        at_ms: i64,
    ) -> Statement {
        let mut params = vec![
            json!(ids::transition_id()),
            json!(self.group_id),
            json!(from.as_str()),
            json!(to.status.as_str()),
            json!(to.reason),
            json!(actor.stored()),
            json!(at_ms),
        ];
        params.extend(self.params());
        Statement::new(
            format!(
                "INSERT INTO sentinel_transitions \
                 (id, group_id, from_status, to_status, reason, actor, at_ms) \
                 SELECT ?, ?, ?, ?, ?, ?, ? WHERE {}",
                Self::STILL
            ),
            params,
        )
    }
}

/// Typed access to the store. Generic over [`Db`] so the same statements run
/// against the `database` worker and against a test SQLite.
#[derive(Debug, Clone)]
pub struct Store<D: Db> {
    db: D,
    /// Rung when a log parks, so the sweep can sleep until there is one.
    parked: Arc<Notify>,
    /// When the sweep last said that it could not claim a due log.
    unclaimed_said_ms: Arc<AtomicI64>,
    /// One occurrence of a group is written at a time: twenty at once would
    /// each read the group, and nineteen would read it again.
    recording: Arc<[tokio::sync::Mutex<()>; RECORDING_LANES]>,
}

const RECORDING_LANES: usize = 16;

/// How many times a compare-and-set is retried before giving up. A miss means
/// another writer moved the row; five rounds is far past any real contention
/// on a single group.
pub(crate) const CAS_ATTEMPTS: usize = 5;

/// How long a parked log is left alone once the sweeper has handed it to the
/// queue. Long enough that a row which cannot be promoted costs one job every
/// half minute rather than one every pass of the sweep, short enough that a job
/// lost to a restart is picked up again quickly.
const JOIN_RETRY_MS: i64 = 30_000;

/// The longest the sweep sleeps without reading the store. The notification
/// stops at this process and only follows a commit whose reply arrived, so this
/// is what finds a row another sentinel left behind or a park whose reply was lost.
const JOIN_RESCAN: Duration = Duration::from_secs(30);

impl<D: Db> Store<D> {
    pub fn new(db: D) -> Self {
        Self {
            db,
            parked: Arc::new(Notify::new()),
            unclaimed_said_ms: Arc::default(),
            recording: Arc::new(std::array::from_fn(|_| tokio::sync::Mutex::new(()))),
        }
    }

    pub fn db(&self) -> &D {
        &self.db
    }

    /// Create or upgrade the schema. Safe to run on every boot: each pending
    /// version is one atomic batch ending in its own version bump.
    pub async fn migrate(&self) -> Result<u32, SentinelError> {
        self.db.execute(schema::META_TABLE, vec![]).await?;
        let current = self.schema_version().await?;
        let mut applied = current;
        for (version, statements) in schema::migrations() {
            if version <= current {
                continue;
            }
            let mut batch: Vec<Statement> = statements
                .into_iter()
                .map(|sql| Statement::new(sql, vec![]))
                .collect();
            batch.push(Statement::new(
                "INSERT INTO sentinel_meta (key, value) VALUES (?, ?) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                vec![
                    json!(schema::SCHEMA_VERSION_KEY),
                    json!(version.to_string()),
                ],
            ));
            self.db.transaction(&batch).await?;
            applied = version;
        }
        // The first start writes it, before ingest opens; the later ones leave it.
        self.db
            .execute(
                "INSERT INTO sentinel_meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO NOTHING",
                vec![
                    json!(schema::WHOLE_VALUES_SINCE_KEY),
                    json!(crate::ids::now_ms().to_string()),
                ],
            )
            .await?;
        Ok(applied)
    }

    pub async fn schema_version(&self) -> Result<u32, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT value FROM sentinel_meta WHERE key = ?",
                vec![json!(schema::SCHEMA_VERSION_KEY)],
            )
            .await?;
        Ok(rows
            .first()
            .and_then(|row| row.get("value"))
            .and_then(Value::as_str)
            .and_then(|value| value.parse().ok())
            .unwrap_or(0))
    }

    pub async fn group_by_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<GroupRow>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, updated_ms, status, previous_status, occurrence_count, \
                 resolved_at_ms, resolved_version, resolve_until_version_change, ignore_rule, ignore_baseline, \
                 diagnosis_id FROM sentinel_groups WHERE fingerprint = ?",
                vec![json!(fingerprint)],
            )
            .await?;
        rows.first().map(group_row).transpose()
    }

    pub async fn group_by_id(&self, group_id: &str) -> Result<Option<GroupRow>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, updated_ms, status, previous_status, occurrence_count, \
                 resolved_at_ms, resolved_version, resolve_until_version_change, ignore_rule, ignore_baseline, \
                 diagnosis_id FROM sentinel_groups WHERE id = ?",
                vec![json!(group_id)],
            )
            .await?;
        rows.first().map(group_row).transpose()
    }

    /// Whether this exact physical event was already recorded.
    pub async fn occurrence_group(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<Option<String>>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT group_id FROM sentinel_occurrences WHERE dedupe_key = ?",
                vec![json!(dedupe_key)],
            )
            .await?;
        Ok(rows.first().map(|row| {
            row.get("group_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        }))
    }

    /// Record one occurrence, creating its group when it is the first.
    ///
    /// The state change is decided by [`crate::lifecycle`] from the row read
    /// here and written under compare-and-set in the same transaction, so a
    /// person resolving the group mid-flight wins rather than being silently
    /// reverted. The occurrence, its hour and its session are written with the
    /// group's own update or not at all.
    pub async fn record_occurrence(
        &self,
        write: &OccurrenceWrite,
    ) -> Result<RecordOutcome, SentinelError> {
        let lane = write
            .fingerprint
            .bytes()
            .fold(0usize, |sum, byte| sum.wrapping_mul(31) + byte as usize);
        let _one_at_a_time = self.recording[lane % RECORDING_LANES].lock().await;

        for _ in 0..CAS_ATTEMPTS {
            match (
                self.occurrence_group(&write.dedupe_key).await?,
                &write.pending_occurrence_id,
            ) {
                // A promotion is not a duplicate of itself: the row it
                // attaches was inserted under this very key when the log
                // arrived, and has no group until this gives it one.
                (Some(None), Some(_)) | (None, None) => {}
                (seen, _) => {
                    return Ok(RecordOutcome::Deduped {
                        group_id: seen.flatten(),
                    });
                }
            }
            let Some(existing) = self.group_by_fingerprint(&write.fingerprint).await? else {
                match self.create_group(write).await {
                    Ok(group_id) => return Ok(RecordOutcome::Created { group_id }),
                    // Another writer created the same fingerprint first;
                    // fall through and count against theirs.
                    Err(error) if is_conflict(&error) => continue,
                    Err(error) => return Err(error),
                }
            };

            let transition = crate::lifecycle::on_occurrence(
                &existing.state,
                crate::lifecycle::Seen {
                    at_ms: write.at_ms,
                    worker_version: write.worker_version.as_deref(),
                    never_versioned: write.never_versioned,
                },
            );
            let statements = self.count_statements(write, &existing, &transition);
            let results = self.db.transaction(&statements).await?;
            // The group's own update is the last one.
            let counted = results
                .last()
                .is_some_and(|step| step.affected_rows > 0 || !step.rows.is_empty());
            if !counted {
                // Someone moved the group between the read and the write.
                continue;
            }
            return Ok(RecordOutcome::Counted {
                group_id: existing.id,
                status: transition.status,
                changed: transition.moved(existing.state.status) || transition.reason.is_some(),
            });
        }
        Err(SentinelError::dependency(
            "the group changed under every attempt to record an occurrence",
        ))
    }

    async fn create_group(&self, write: &OccurrenceWrite) -> Result<String, SentinelError> {
        let group_id = ids::group_id();
        let occurrence_id = write
            .pending_occurrence_id
            .clone()
            .unwrap_or_else(ids::occurrence_id);
        let bucket = ids::hour_bucket_ms(write.at_ms);
        let occurrence = occurrence_statement(&occurrence_id, &group_id, write);
        let mut statements = vec![
            Statement::new(
                "INSERT INTO sentinel_groups (id, fingerprint, source, namespace, service_name, \
                 function_id, exception_type, title, message_sample, status, first_seen_ms, \
                 last_seen_ms, occurrence_count, first_version, last_version, updated_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'new', ?, ?, 1, ?, ?, ?)",
                vec![
                    json!(group_id),
                    json!(write.fingerprint),
                    json!(write.source.as_str()),
                    json!(write.namespace),
                    json!(write.service_name),
                    json!(write.function_id),
                    json!(write.exception_type),
                    json!(write.title),
                    json!(write.message),
                    json!(write.at_ms),
                    json!(write.at_ms),
                    json!(write.worker_version),
                    json!(write.worker_version),
                    json!(write.at_ms),
                ],
            ),
            Statement::new(occurrence.0, occurrence.1),
            Statement::new(
                "INSERT INTO sentinel_buckets (group_id, hour_ms, count) VALUES (?, ?, 1)",
                vec![json!(group_id), json!(bucket)],
            ),
        ];
        if let Some(session_id) = &write.session_id {
            statements.push(Statement::new(
                "INSERT INTO sentinel_group_sessions (group_id, session_id, first_ms, last_ms) \
                 VALUES (?, ?, ?, ?)",
                vec![
                    json!(group_id),
                    json!(session_id),
                    json!(write.at_ms),
                    json!(write.at_ms),
                ],
            ));
        }
        statements.extend(self.fold_pending_statement(write));
        // The beginning is a transition too: without it the history starts
        // mid-sentence.
        statements.push(transition_statement(
            &group_id,
            None,
            GroupStatusV1::New,
            None,
            Actor::Ingest,
            write.at_ms,
        ));
        self.db.transaction(&statements).await?;
        Ok(group_id)
    }

    /// One more of a group there is, as [`Held`] has it: every statement asks
    /// for the group as it was read and, after the first two, for the
    /// occurrence they belong to.
    fn count_statements(
        &self,
        write: &OccurrenceWrite,
        existing: &GroupRow,
        transition: &crate::Transition,
    ) -> Vec<Statement> {
        let held = Held {
            group_id: &existing.id,
            updated_ms: existing.updated_ms,
        };
        let occurrence_id = write
            .pending_occurrence_id
            .clone()
            .unwrap_or_else(ids::occurrence_id);
        let is_in = format!(
            "{} AND EXISTS (SELECT 1 FROM sentinel_occurrences WHERE id = ? AND group_id = ?)",
            Held::STILL
        );
        let with_it = |mut params: Vec<Value>| {
            params.extend(held.params());
            params.extend([json!(occurrence_id), json!(existing.id)]);
            params
        };

        let mut statements = vec![held.take()];
        let (mut sql, mut params) = occurrence_statement(&occurrence_id, &existing.id, write);
        if write.pending_occurrence_id.is_some() {
            sql.push_str(&format!(" AND {}", Held::STILL));
        } else {
            sql.push_str(&format!(
                " WHERE {} ON CONFLICT (dedupe_key) DO NOTHING",
                Held::STILL
            ));
        }
        params.extend(held.params());
        statements.push(Statement::new(sql, params));
        statements.push(Statement::new(
            format!(
                "INSERT INTO sentinel_buckets (group_id, hour_ms, count) SELECT ?, ?, 1 \
                 WHERE {is_in} \
                 ON CONFLICT (group_id, hour_ms) DO UPDATE SET count = sentinel_buckets.count + 1"
            ),
            with_it(vec![
                json!(existing.id),
                json!(ids::hour_bucket_ms(write.at_ms)),
            ]),
        ));
        // One row per distinct session, never pruned with the occurrences: it
        // is what keeps "sessions affected" true once the row cap starts
        // cutting.
        if let Some(session_id) = &write.session_id {
            statements.push(Statement::new(
                format!(
                    "INSERT INTO sentinel_group_sessions (group_id, session_id, first_ms, last_ms) \
                     SELECT ?, ?, ?, ? WHERE {is_in} {LATER_SESSION}"
                ),
                with_it(vec![
                    json!(existing.id),
                    json!(session_id),
                    json!(write.at_ms),
                    json!(write.at_ms),
                ]),
            ));
        }
        if let Some(mut fold) = self.fold_pending_statement(write) {
            fold.sql.push_str(&format!(" AND {is_in}"));
            fold.params = with_it(fold.params);
            statements.push(fold);
        }
        if transition.moved(existing.state.status) {
            statements.push(held.transition(
                existing.state.status,
                transition,
                Actor::Ingest,
                write.at_ms,
            ));
        }

        // A late one, read after others that failed after it, says nothing
        // about what runs now.
        let moved = transition.moved(existing.state.status);
        statements.push(Statement::new(
            "UPDATE sentinel_groups SET occurrence_count = occurrence_count + 1, \
             last_seen_ms = CASE WHEN last_seen_ms > ? THEN last_seen_ms ELSE ? END, \
             last_version = CASE WHEN last_seen_ms > ? THEN last_version \
                 WHEN ? = 1 THEN NULL ELSE COALESCE(?, last_version) END, \
             status = ?, previous_status = CASE WHEN ? THEN status ELSE previous_status END, \
             regressed_at_ms = CASE WHEN ? THEN ? ELSE regressed_at_ms END, \
             ignore_rule = CASE WHEN ? THEN NULL ELSE ignore_rule END, \
             ignore_baseline = CASE WHEN ? THEN NULL ELSE ignore_baseline END, \
             archived = 0, updated_ms = ? WHERE id = ? AND updated_ms = ? AND \
             EXISTS (SELECT 1 FROM sentinel_occurrences WHERE id = ? AND group_id = ?) \
             RETURNING id",
            vec![
                json!(write.at_ms),
                json!(write.at_ms),
                json!(write.at_ms),
                json!(i64::from(write.never_versioned)),
                json!(write.worker_version),
                json!(transition.status.as_str()),
                json!(moved),
                json!(transition.status == GroupStatusV1::Regressed),
                json!(write.at_ms),
                json!(transition.clear_ignore),
                json!(transition.clear_ignore),
                json!(held.next_ms(write.at_ms)),
                json!(existing.id),
                json!(existing.updated_ms),
                json!(occurrence_id),
                json!(existing.id),
            ],
        ));
        statements
    }

    /// A span arriving for a trace that has ERROR logs waiting: the logs
    /// belong to this occurrence's evidence, so their placeholder rows go.
    fn fold_pending_statement(&self, write: &OccurrenceWrite) -> Option<Statement> {
        if write.source != ErrorSourceV1::Trace {
            return None;
        }
        let trace_id = write.trace_id.as_ref()?;
        Some(Statement::new(
            "DELETE FROM sentinel_occurrences WHERE pending_join = 1 AND trace_id = ?",
            vec![json!(trace_id)],
        ))
    }

    /// Park an ERROR log until the span that explains it arrives.
    pub async fn insert_pending_log(
        &self,
        pending: &PendingLogWrite,
    ) -> Result<Option<String>, SentinelError> {
        if self.occurrence_group(&pending.dedupe_key).await?.is_some() {
            return Ok(None);
        }
        let occurrence_id = ids::occurrence_id();
        self.db
            .transaction(&[Statement::new(
                "INSERT INTO sentinel_occurrences (id, group_id, dedupe_key, source, at_ms, \
                 trace_id, span_id, session_id, worker_version, message, evidence, \
                 evidence_bytes, pending_join, join_deadline_ms, session_unknown) \
                 VALUES (?, NULL, ?, 'log', ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?) \
                 ON CONFLICT (dedupe_key) DO NOTHING",
                vec![
                    json!(occurrence_id),
                    json!(pending.dedupe_key),
                    json!(pending.at_ms),
                    json!(pending.trace_id),
                    json!(pending.span_id),
                    json!(pending.session_id),
                    json!(pending.worker_version),
                    json!(pending.message),
                    json!(pending.evidence),
                    json!(pending.evidence.as_ref().map(String::len).unwrap_or(0)),
                    json!(pending.join_deadline_ms),
                    json!(i64::from(pending.session_unknown)),
                ],
            )])
            .await?;
        self.parked.notify_one();
        Ok(Some(occurrence_id))
    }

    /// When the soonest parked log's wait runs out, if any log is parked.
    pub async fn next_join_deadline(&self) -> Result<Option<i64>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT MIN(join_deadline_ms) AS deadline FROM sentinel_occurrences \
                 WHERE pending_join = 1",
                vec![],
            )
            .await?;
        Ok(rows.first().and_then(|row| number(row, "deadline")))
    }

    /// Sleep until a parked log's wait has run out, then claim as
    /// [`Self::due_pending_logs`] does. Each read here is traced by the database
    /// worker, so a sweep with nothing to do reads only every `JOIN_RESCAN`.
    pub async fn next_due_pending_logs(
        &self,
        limit: usize,
    ) -> Result<Vec<PendingLog>, SentinelError> {
        loop {
            // The notification keeps a permit, so a log parked after this read
            // still ends the wait below.
            let deadline = self.next_join_deadline().await?;
            let now_ms = ids::now_ms();
            let wait = match deadline {
                None => JOIN_RESCAN,
                Some(deadline) if deadline <= now_ms => {
                    return self.due_pending_logs(now_ms, limit).await;
                }
                Some(deadline) => {
                    JOIN_RESCAN.min(Duration::from_millis((deadline - now_ms) as u64))
                }
            };
            let _ = tokio::time::timeout(wait, self.parked.notified()).await;
        }
    }

    /// Logs whose wait has run out, oldest first. None when not one of them
    /// could be claimed.
    pub async fn due_pending_logs(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> Result<Vec<PendingLog>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, dedupe_key, at_ms, trace_id, span_id, session_id, worker_version, \
                 message, evidence, session_unknown FROM sentinel_occurrences \
                 WHERE pending_join = 1 AND join_deadline_ms <= ? ORDER BY join_deadline_ms LIMIT ?",
                vec![json!(now_ms), json!(limit as i64)],
            )
            .await?;
        let due: Vec<PendingLog> = rows.iter().map(pending_log).collect();
        // Claiming is part of reading. A row the sweeper cannot promote — the
        // span never came, the write failed — stays due, so without this the
        // sweep never sleeps, the same handful of rows is queued over and over
        // and the queue grows faster than it drains. Pushing the wait forward
        // makes a stuck row retry on a backoff instead, and the deadline lives
        // in the store, so a restart does not start the flood again.
        if !due.is_empty() {
            let mut params = vec![json!(now_ms + JOIN_RETRY_MS)];
            params.extend(due.iter().map(|pending| json!(pending.id)));
            let holes = vec!["?"; due.len()].join(", ");
            let claimed = self
                .db
                .execute(
                    &format!(
                        "UPDATE sentinel_occurrences SET join_deadline_ms = ? \
                         WHERE pending_join = 1 AND id IN ({holes})"
                    ),
                    params,
                )
                .await?;
            if claimed < due.len() as u64
                && now_ms - self.unclaimed_said_ms.load(Ordering::Relaxed) >= JOIN_RETRY_MS
            {
                self.unclaimed_said_ms.store(now_ms, Ordering::Relaxed);
                tracing::warn!(
                    due = due.len(),
                    claimed,
                    oldest = %due[0].id,
                    "could not claim every due parked log; if this repeats, check the \
                     database's indexes (`PRAGMA integrity_check` on SQLite)"
                );
            }
            if claimed == 0 {
                return Ok(Vec::new());
            }
            // Which ones were not claimed is unknown, and all are returned: a
            // claimed one left out would wait another backoff, while promoting
            // one that is not there does nothing.
        }
        Ok(due)
    }

    /// How many groups read the same as another one now, which counts their
    /// failures (`rescan`).
    pub async fn same_as_count(&self) -> Result<u64, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT COUNT(*) AS total FROM sentinel_meta WHERE key LIKE ?",
                vec![json!(format!("{}%", crate::rescan::SAME_AS_KEY))],
            )
            .await?;
        let total = rows.first().and_then(|row| integer(row.get("total")?));
        Ok(total.unwrap_or(0) as u64)
    }

    /// How many logs are holding right now — a gauge for `sentinel::status`.
    pub async fn pending_log_count(&self) -> Result<u64, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT COUNT(*) AS total FROM sentinel_occurrences WHERE pending_join = 1",
                vec![],
            )
            .await?;
        Ok(rows
            .first()
            .and_then(|row| row.get("total"))
            .and_then(integer)
            .unwrap_or(0) as u64)
    }

    pub async fn pending_log(
        &self,
        occurrence_id: &str,
    ) -> Result<Option<PendingLog>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, dedupe_key, at_ms, trace_id, span_id, session_id, worker_version, \
                 message, evidence, session_unknown FROM sentinel_occurrences \
                 WHERE id = ? AND pending_join = 1",
                vec![json!(occurrence_id)],
            )
            .await?;
        Ok(rows.first().map(pending_log))
    }

    /// The span-sourced occurrence of a trace, when one is already recorded:
    /// a log arriving after its span folds into this rather than waiting.
    pub async fn trace_occurrence(
        &self,
        trace_id: &str,
    ) -> Result<Option<(String, String, Option<String>)>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, group_id, evidence FROM sentinel_occurrences \
                 WHERE trace_id = ? AND source = 'trace' AND pending_join = 0 \
                 ORDER BY at_ms DESC LIMIT 1",
                vec![json!(trace_id)],
            )
            .await?;
        Ok(rows.first().and_then(|row| {
            Some((
                text(row, "id")?,
                text(row, "group_id")?,
                text(row, "evidence"),
            ))
        }))
    }

    /// The last failure of a trace that still has its evidence: which one, its
    /// span, and what is kept.
    pub async fn trace_evidence(
        &self,
        trace_id: &str,
    ) -> Result<Option<(String, Option<String>, String)>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT id, span_id, evidence FROM sentinel_occurrences \
                 WHERE trace_id = ? AND source = 'trace' AND pending_join = 0 \
                 AND evidence IS NOT NULL ORDER BY at_ms DESC, id DESC LIMIT 1",
                vec![json!(trace_id)],
            )
            .await?;
        Ok(rows.first().and_then(|row| {
            Some((
                text(row, "id")?,
                text(row, "span_id"),
                text(row, "evidence")?,
            ))
        }))
    }

    /// Replace one occurrence's frozen evidence — the settle pass, and a log
    /// folding into the span that explains it. Never where there is none: it
    /// was pruned, or the day had no room for it. False when nothing was
    /// written.
    pub async fn replace_evidence(
        &self,
        occurrence_id: &str,
        evidence: &str,
        settled: bool,
    ) -> Result<bool, SentinelError> {
        let written = self
            .db
            .execute(
                "UPDATE sentinel_occurrences SET evidence = ?, evidence_bytes = ?, \
                 settled = CASE WHEN ? = 1 THEN 1 ELSE settled END \
                 WHERE id = ? AND evidence IS NOT NULL",
                vec![
                    json!(evidence),
                    json!(evidence.len()),
                    json!(i64::from(settled)),
                    json!(occurrence_id),
                ],
            )
            .await?;
        Ok(written > 0)
    }

    /// Groups first seen before `seen_before_ms` that nobody has triaged
    /// yet, oldest first, skipping the first `offset`. Status does not
    /// matter: an ignored group still shows when it comes back, and its kind
    /// is the same either way.
    pub async fn untriaged_groups(
        &self,
        seen_before_ms: i64,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<UntriagedGroup>, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT g.id, g.namespace, g.service_name, g.function_id, g.exception_type, \
                 g.message_sample, g.source, g.occurrence_count, g.first_seen_ms, g.last_seen_ms, \
                 (SELECT COUNT(*) FROM sentinel_group_sessions s WHERE s.group_id = g.id) \
                 AS sessions_affected \
                 FROM sentinel_groups g \
                 WHERE g.triage IS NULL AND g.archived = 0 AND g.first_seen_ms <= ? \
                 ORDER BY g.first_seen_ms, g.id LIMIT ? OFFSET ?",
                vec![
                    json!(seen_before_ms),
                    json!(limit as i64),
                    json!(offset as i64),
                ],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| UntriagedGroup {
                id: text(row, "id").unwrap_or_default(),
                namespace: text(row, "namespace").unwrap_or_default(),
                service_name: text(row, "service_name").unwrap_or_default(),
                function_id: text(row, "function_id"),
                exception_type: text(row, "exception_type"),
                message_sample: text(row, "message_sample").unwrap_or_default(),
                source: text(row, "source").unwrap_or_default(),
                occurrence_count: number(row, "occurrence_count").unwrap_or(0).max(0) as u64,
                sessions_affected: number(row, "sessions_affected").unwrap_or(0).max(0) as u64,
                first_seen_ms: number(row, "first_seen_ms").unwrap_or(0),
                last_seen_ms: number(row, "last_seen_ms").unwrap_or(0),
            })
            .collect())
    }

    /// Record a group's triage once. Not compare-and-set on `updated_ms`:
    /// triage is a hint beside the state, so it neither waits for nor
    /// disturbs a transition landing at the same moment.
    pub async fn set_triage(
        &self,
        group_id: &str,
        triage: &GroupTriageV1,
    ) -> Result<(), SentinelError> {
        self.db
            .execute(
                "UPDATE sentinel_groups SET triage = ? WHERE id = ? AND triage IS NULL",
                vec![
                    json!(serde_json::to_string(triage).unwrap_or_default()),
                    json!(group_id),
                ],
            )
            .await?;
        Ok(())
    }

    /// Group counts for `sentinel::status`, in one pass.
    pub async fn group_counts(&self) -> Result<GroupCountsV1, SentinelError> {
        let rows = self
            .db
            .query(
                "SELECT status, COUNT(*) AS total, MAX(last_seen_ms) AS last FROM sentinel_groups \
                 WHERE archived = 0 GROUP BY status",
                vec![],
            )
            .await?;
        let mut counts = GroupCountsV1::default();
        for row in rows {
            let total = row.get("total").and_then(integer).unwrap_or(0) as u64;
            let last = row.get("last").and_then(integer);
            counts.last_seen_ms = counts.last_seen_ms.max(last);
            match row.get("status").and_then(Value::as_str) {
                Some("regressed") => {
                    counts.regressed += total;
                    counts.open += total;
                }
                Some("ignored") => counts.ignored += total,
                Some("resolved") => counts.resolved += total,
                Some("new" | "investigating" | "diagnosed") => counts.open += total,
                _ => {}
            }
        }
        Ok(counts)
    }
}

const LATER_SESSION: &str = "ON CONFLICT (group_id, session_id) \
     DO UPDATE SET last_ms = CASE WHEN excluded.last_ms > sentinel_group_sessions.last_ms \
     THEN excluded.last_ms ELSE sentinel_group_sessions.last_ms END";

/// The row of an occurrence, without the end of the statement: an INSERT ...
/// SELECT that takes a WHERE, or the UPDATE of the log that was waiting, which
/// takes an AND.
///
/// Attaching a waiting log and clearing its wait is one statement, so the row
/// can never be visible as settled but groupless.
fn occurrence_statement(
    occurrence_id: &str,
    group_id: &str,
    write: &OccurrenceWrite,
) -> (String, Vec<Value>) {
    let evidence_bytes = write.evidence.as_ref().map(String::len).unwrap_or(0);
    if write.pending_occurrence_id.is_some() {
        return (
            "UPDATE sentinel_occurrences SET group_id = ?, pending_join = 0, \
             join_deadline_ms = NULL, message = ?, evidence = ?, evidence_bytes = ? \
             WHERE id = ? AND pending_join = 1"
                .into(),
            vec![
                json!(group_id),
                json!(write.message),
                json!(write.evidence),
                json!(evidence_bytes),
                json!(occurrence_id),
            ],
        );
    }
    (
        "INSERT INTO sentinel_occurrences (id, group_id, dedupe_key, source, at_ms, trace_id, \
         span_id, session_id, turn_id, worker_version, message, evidence, evidence_bytes, \
         namespace_ambiguous) SELECT ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?"
            .into(),
        vec![
            json!(occurrence_id),
            json!(group_id),
            json!(write.dedupe_key),
            json!(write.source.as_str()),
            json!(write.at_ms),
            json!(write.trace_id),
            json!(write.span_id),
            json!(write.session_id),
            json!(write.turn_id),
            json!(write.worker_version),
            json!(write.message),
            json!(write.evidence),
            json!(evidence_bytes),
            json!(i64::from(write.namespace_ambiguous)),
        ],
    )
}

/// What triage reads about a group.
#[derive(Debug, Clone, PartialEq)]
pub struct UntriagedGroup {
    pub id: String,
    pub namespace: String,
    pub service_name: String,
    pub function_id: Option<String>,
    pub exception_type: Option<String>,
    pub message_sample: String,
    pub source: String,
    pub occurrence_count: u64,
    pub sessions_affected: u64,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
}

/// An ERROR log waiting for the span of its own trace.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingLogWrite {
    pub dedupe_key: String,
    pub at_ms: i64,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub session_id: Option<String>,
    pub worker_version: Option<String>,
    pub message: String,
    pub evidence: Option<String>,
    pub join_deadline_ms: i64,
    /// The trace could not be resolved, so the session — and the exclusion
    /// checks that depend on it — are unknown. Bounded and visible, never
    /// silent.
    pub session_unknown: bool,
}

/// A parked log, read back when its wait ends.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingLog {
    pub id: String,
    pub dedupe_key: String,
    pub at_ms: i64,
    pub trace_id: Option<String>,
    pub span_id: Option<String>,
    pub session_id: Option<String>,
    pub worker_version: Option<String>,
    pub message: String,
    pub evidence: Option<String>,
    pub session_unknown: bool,
}

fn pending_log(row: &NamedRow) -> PendingLog {
    PendingLog {
        id: text(row, "id").unwrap_or_default(),
        dedupe_key: text(row, "dedupe_key").unwrap_or_default(),
        at_ms: number(row, "at_ms").unwrap_or_default(),
        trace_id: text(row, "trace_id"),
        span_id: text(row, "span_id"),
        session_id: text(row, "session_id"),
        worker_version: text(row, "worker_version"),
        message: text(row, "message").unwrap_or_default(),
        evidence: text(row, "evidence"),
        session_unknown: flag(row, "session_unknown"),
    }
}

fn group_row(row: &NamedRow) -> Result<GroupRow, SentinelError> {
    let id = text(row, "id").ok_or_else(|| malformed("id"))?;
    let status = text(row, "status")
        .and_then(|value| status_from_str(&value))
        .ok_or_else(|| malformed("status"))?;
    Ok(GroupRow {
        id,
        updated_ms: number(row, "updated_ms").unwrap_or_default(),
        state: GroupState {
            status,
            occurrence_count: number(row, "occurrence_count").unwrap_or_default() as u64,
            previous_status: text(row, "previous_status").and_then(|v| status_from_str(&v)),
            resolved_at_ms: number(row, "resolved_at_ms"),
            resolved_version: text(row, "resolved_version"),
            resolve_until_version_change: flag(row, "resolve_until_version_change"),
            ignore_rule: text(row, "ignore_rule")
                .and_then(|value| serde_json::from_str::<IgnoreRuleV1>(&value).ok()),
            ignore_baseline: text(row, "ignore_baseline")
                .and_then(|value| serde_json::from_str::<IgnoreBaselineV1>(&value).ok()),
            has_diagnosis: text(row, "diagnosis_id").is_some(),
        },
    })
}

fn status_from_str(value: &str) -> Option<GroupStatusV1> {
    match value {
        "new" => Some(GroupStatusV1::New),
        "investigating" => Some(GroupStatusV1::Investigating),
        "diagnosed" => Some(GroupStatusV1::Diagnosed),
        "resolved" => Some(GroupStatusV1::Resolved),
        "regressed" => Some(GroupStatusV1::Regressed),
        "ignored" => Some(GroupStatusV1::Ignored),
        _ => None,
    }
}

fn text(row: &NamedRow, column: &str) -> Option<String> {
    row.get(column)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

/// An integer cell. The `database` worker hands a Postgres `BIGINT` over as
/// a decimal string, so a JavaScript reader cannot round it; SQLite's comes
/// as a number.
pub fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

pub(crate) fn number(row: &NamedRow, column: &str) -> Option<i64> {
    row.get(column).and_then(integer)
}

/// SQLite has no boolean: an integer column reads back as 0 or 1, and a
/// driver that does map it to JSON `true` is handled too.
fn flag(row: &NamedRow, column: &str) -> bool {
    match row.get(column) {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn malformed(column: &str) -> SentinelError {
    SentinelError::dependency(format!("group row is missing `{column}`"))
}

#[cfg(test)]
mod tests {
    use super::numbered_placeholders;

    #[test]
    fn placeholders_are_numbered_outside_quotes_and_comments() {
        assert_eq!(
            numbered_placeholders(
                "SELECT '?', \"a?\" FROM t -- why?\nWHERE a = ? AND b = 'it''s?' AND c IN (?, ?)"
            ),
            "SELECT '?', \"a?\" FROM t -- why?\nWHERE a = $1 AND b = 'it''s?' AND c IN ($2, $3)"
        );
        assert_eq!(numbered_placeholders("SELECT 1"), "SELECT 1");
    }
}
