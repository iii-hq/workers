//! The read and mutate surface: what the console page calls.
//!
//! Two things here are deliberate. Listing sorts regressions first, because a
//! failure that came back after somebody fixed it is the one piece of news in
//! the list. And every mutation goes through the same compare-and-set the
//! ingest uses, so "only a human resolves" holds even when an occurrence
//! lands in the same instant.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::store::{Actor, Db, Held, Statement, Store, integer, number};
use crate::triage;
use crate::{
    DiagnosesListRequestV1, DiagnosesListResponseV1, DiagnosisBriefV1, DiagnosisV1, ErrorSourceV1,
    EvidenceGetRequestV1, EvidenceGetResponseV1, GroupActionRequestV1, GroupChangeReasonV1,
    GroupGetRequestV1, GroupGetResponseV1, GroupHistoryRequestV1, GroupHistoryResponseV1,
    GroupLinkRequestV1, GroupLinkResponseV1, GroupLinkV1, GroupOptionV1, GroupOptionsResponseV1,
    GroupState, GroupStateResponseV1, GroupStatusV1, GroupSummaryV1, GroupTriageV1,
    GroupsListRequestV1, GroupsListResponseV1, IgnoreBaselineV1, IgnoreRequestV1, IgnoreRuleV1,
    NamedRow, OccurrenceSummaryV1, OccurrencesListRequestV1, OccurrencesListResponseV1,
    RelevanceV1, ResolveRequestV1, SentinelError, Transition, evidence::EvidenceBundleV1, ids,
    lifecycle,
};

const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;
const SPARKLINE_HOURS: i64 = 24;
const HOUR_MS: i64 = 3_600_000;
/// Of a diagnosis' summary, in a list.
const BRIEF_CHARS: usize = 400;
const LINK_TITLE_CHARS: usize = 200;
const LINK_URL_BYTES: usize = 2000;
const DECISION_ATTEMPTS: usize = 5;
/// A group's title for a person: `<n>` and the like, which stand where its
/// errors differ, become an ellipsis, and a type that is only `Error` goes.
fn readable_title(title: &str) -> String {
    let said = title.strip_prefix("Error: ").unwrap_or(title);
    ["<n>", "<id>", "<hex>", "<path>", "<str>"]
        .iter()
        .fold(said.to_string(), |text, mark| text.replace(mark, "…"))
}

/// The columns a person's decision replaces: what an undo puts back.
const RESTORED: [&str; 8] = [
    "status",
    "previous_status",
    "ignore_rule",
    "ignore_baseline",
    "resolved_at_ms",
    "resolved_version",
    "resolve_until_version_change",
    "regressed_at_ms",
];
/// A decision taken again with another scope keeps where the group was before
/// the first one. Its one parameter is the status being written.
const PREVIOUS_STATUS: &str =
    "previous_status = CASE WHEN status = ? THEN previous_status ELSE status END";

/// Whether the trace behind an occurrence is still readable in the engine.
#[async_trait::async_trait]
pub trait TraceAvailability: Send + Sync {
    async fn trace_exists(&self, trace_id: &str) -> bool;
}

/// What a decision writes on a group's row, and the move it is.
struct Decision {
    from: GroupStatusV1,
    to: GroupStatusV1,
    reason: Option<GroupChangeReasonV1>,
    /// The assignments of the UPDATE, without `updated_ms`.
    set: String,
    values: Vec<Value>,
}

fn moved_every_time() -> SentinelError {
    SentinelError::dependency("the group changed under every attempt to apply the decision")
}

/// An address a reader can open: a scheme, a host, and nothing that could
/// hide where it goes.
fn is_web_address(url: &str) -> bool {
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or_default());
    url.len() <= LINK_URL_BYTES
        && !url.contains(|c: char| c.is_whitespace() || c.is_control())
        && host.is_some_and(|host| !host.is_empty() && !host.contains('@'))
}

pub struct Service<D: Db> {
    store: Arc<Store<D>>,
    traces: Arc<dyn TraceAvailability>,
    /// Who the history says decided.
    by: Actor,
}

impl<D: Db> Service<D> {
    pub fn new(store: Arc<Store<D>>, traces: Arc<dyn TraceAvailability>) -> Self {
        Self {
            store,
            traces,
            by: Actor::Console,
        }
    }

    /// The same service, deciding for somebody else than a person.
    pub fn deciding_as(&self, by: Actor) -> Self {
        Self {
            store: self.store.clone(),
            traces: self.traces.clone(),
            by,
        }
    }

    pub(crate) fn store(&self) -> &Store<D> {
        &self.store
    }

    /// The groups a widget can be about.
    pub async fn options(&self) -> Result<GroupOptionsResponseV1, SentinelError> {
        let mut status = open_states();
        status.push(GroupStatusV1::Ignored);
        let listed = self
            .list(GroupsListRequestV1 {
                status: Some(status),
                limit: Some(MAX_OPTIONS - 1),
                ..GroupsListRequestV1::default()
            })
            .await?;
        let any = GroupOptionV1 {
            value: ANY_GROUP.into(),
            label: "The one that needs you first".into(),
            detail: None,
        };
        let groups = listed.groups.into_iter().map(|group| GroupOptionV1 {
            value: group.id,
            label: readable_title(&group.title),
            detail: Some(group.service_name),
        });
        Ok(GroupOptionsResponseV1 {
            options: std::iter::once(any).chain(groups).collect(),
        })
    }

    pub async fn list(
        &self,
        request: GroupsListRequestV1,
    ) -> Result<GroupsListResponseV1, SentinelError> {
        let statuses = request.status.clone().unwrap_or_else(open_states);
        let limit = request.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let offset = request.offset.unwrap_or(0);

        let mut where_sql = String::from("archived = 0");
        let mut params: Vec<Value> = Vec::new();
        if !statuses.is_empty() {
            let slots = vec!["?"; statuses.len()].join(", ");
            where_sql.push_str(&format!(" AND status IN ({slots})"));
            params.extend(statuses.iter().map(|status| json!(status.as_str())));
        }
        if let Some(service_name) = request.service_name.as_deref().filter(|s| !s.is_empty()) {
            where_sql.push_str(" AND service_name = ?");
            params.push(json!(service_name));
        }
        if let Some(since_ms) = request.since_ms {
            where_sql.push_str(" AND last_seen_ms >= ?");
            params.push(json!(since_ms));
        }
        if let Some(search) = request
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            const COLUMNS: [&str; 4] = ["title", "message_sample", "function_id", "service_name"];
            where_sql.push_str(&format!(" AND ({} LIKE ?)", COLUMNS.join(" LIKE ? OR ")));
            let pattern = json!(format!("%{}%", escape_like(search)));
            params.extend(COLUMNS.map(|_| pattern.clone()));
        }

        // Both sides are counted under the same filters, so the page can say
        // what the other side holds without a second request.
        let relevant = triage::relevant_sql();
        let counts = self
            .store
            .db()
            .query(
                &format!(
                    "SELECT COUNT(*) AS total, \
                     SUM(CASE WHEN {relevant} THEN 1 ELSE 0 END) AS relevant \
                     FROM sentinel_groups WHERE {where_sql}"
                ),
                params.clone(),
            )
            .await?;
        let count = |column: &str| {
            counts
                .first()
                .and_then(|row| row.get(column))
                .and_then(integer)
                .unwrap_or(0)
                .max(0) as u64
        };
        let relevant_total = count("relevant");
        let noise_total = count("total").saturating_sub(relevant_total);
        let total = match request.relevance {
            Some(RelevanceV1::Relevant) => {
                where_sql.push_str(&format!(" AND {relevant}"));
                relevant_total
            }
            Some(RelevanceV1::Noise) => {
                where_sql.push_str(&format!(" AND NOT {relevant}"));
                noise_total
            }
            None => relevant_total + noise_total,
        };
        // Noise reads best by kind: a run of closed tabs, then a run of bad
        // arguments.
        let order = if request.relevance == Some(RelevanceV1::Noise) {
            // The stored triage starts with its kind, so this groups by kind.
            "triage, last_seen_ms DESC"
        } else {
            "(status = 'regressed') DESC, COALESCE(regressed_at_ms, 0) DESC, last_seen_ms DESC"
        };

        let mut page_params = params;
        page_params.push(json!(limit as i64));
        page_params.push(json!(offset as i64));
        let rows = self
            .store
            .db()
            .query(
                &format!(
                    "SELECT * FROM sentinel_groups WHERE {where_sql} \
                     ORDER BY {order} LIMIT ? OFFSET ?"
                ),
                page_params,
            )
            .await?;

        // Two queries for the page, not two per row: a list of fifty cost a
        // hundred round trips through the database worker, which is what
        // made the page time out at ten seconds.
        let ids: Vec<String> = rows.iter().filter_map(|row| text(row, "id")).collect();
        let sessions = self.sessions_by_group(&ids).await?;
        let sparklines = self.sparklines_by_group(&ids).await?;
        let mut links = self.links(&ids).await?;
        let mut diagnoses = if request.with_diagnosis {
            self.diagnoses_in_short(&rows).await?
        } else {
            HashMap::new()
        };
        let groups = rows
            .iter()
            .map(|row| {
                let id = text(row, "id").unwrap_or_default();
                GroupSummaryV1 {
                    diagnosis: diagnoses.remove(&id),
                    link: links.remove(&id),
                    ..summary(
                        row,
                        sessions.get(&id).copied().unwrap_or(0),
                        sparklines.get(&id).cloned().unwrap_or_else(empty_sparkline),
                    )
                }
            })
            .collect();
        Ok(GroupsListResponseV1 {
            groups,
            total,
            relevant_total,
            noise_total,
        })
    }

    pub async fn get(
        &self,
        request: GroupGetRequestV1,
    ) -> Result<GroupGetResponseV1, SentinelError> {
        let row = self.group_row(&request.group_id).await?;
        let group = GroupSummaryV1 {
            link: self
                .links(std::slice::from_ref(&request.group_id))
                .await?
                .remove(&request.group_id),
            ..summary(
                &row,
                self.sessions_affected(&request.group_id).await?,
                self.sparkline(&request.group_id).await?,
            )
        };
        let latest = self.latest_occurrence(&request.group_id).await?;
        let trace_available = match latest.as_ref().and_then(|o| o.trace_id.as_deref()) {
            Some(trace_id) => self.traces.trace_exists(trace_id).await,
            None => false,
        };
        // The diagnosis in force is the newest row, not the id cached on the
        // group: the two agree, and reading the row is what carries the
        // provenance the console shows next to it.
        let diagnosis = self
            .store
            .diagnoses_for_group(&request.group_id, 1)
            .await?
            .into_iter()
            .next();
        let active_investigation = self.store.running_investigation(&request.group_id).await?;
        let latest_investigation = self.store.latest_investigation(&request.group_id).await?;
        Ok(GroupGetResponseV1 {
            group,
            message_sample: text(&row, "message_sample").unwrap_or_default(),
            same_as: crate::rescan::same_as(&self.store, &request.group_id).await?,
            latest_occurrence: latest,
            diagnosis,
            active_investigation,
            latest_investigation,
            trace_available,
        })
    }

    pub async fn occurrences(
        &self,
        request: OccurrencesListRequestV1,
    ) -> Result<OccurrencesListResponseV1, SentinelError> {
        let limit = request.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let offset = request.offset.unwrap_or(0);
        let total = self
            .store
            .db()
            .query(
                "SELECT COUNT(*) AS total FROM sentinel_occurrences WHERE group_id = ?",
                vec![json!(request.group_id)],
            )
            .await?
            .first()
            .and_then(|row| row.get("total"))
            .and_then(integer)
            .unwrap_or(0) as u64;
        let rows = self
            .store
            .db()
            .query(
                "SELECT * FROM sentinel_occurrences WHERE group_id = ? \
                 ORDER BY at_ms DESC LIMIT ? OFFSET ?",
                vec![
                    json!(request.group_id),
                    json!(limit as i64),
                    json!(offset as i64),
                ],
            )
            .await?;
        Ok(OccurrencesListResponseV1 {
            occurrences: rows
                .iter()
                .map(|row| {
                    let mut one = occurrence(row);
                    if let Some(most) = request.message_max_chars {
                        one.message_cut = shorten(&mut one.message, most.max(1) as usize);
                    }
                    one
                })
                .collect(),
            total,
        })
    }

    /// Every move this group has made, newest first.
    ///
    /// The group row carries only the present. This is the record of how it
    /// got there, written in the same transactions that moved it, so the two
    /// cannot disagree.
    pub async fn history(
        &self,
        request: GroupHistoryRequestV1,
    ) -> Result<GroupHistoryResponseV1, SentinelError> {
        let limit = request.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let total = self
            .store
            .db()
            .query(
                "SELECT COUNT(*) AS total FROM sentinel_transitions WHERE group_id = ?",
                vec![json!(request.group_id)],
            )
            .await?
            .first()
            .and_then(|row| row.get("total"))
            .and_then(integer)
            .unwrap_or(0)
            .max(0) as u64;
        let rows = self
            .store
            .db()
            .query(
                // Id breaks the tie: a resolve and the diagnosis that raced
                // it can land in the same millisecond.
                "SELECT * FROM sentinel_transitions WHERE group_id = ? \
                 ORDER BY at_ms DESC, id DESC LIMIT ? OFFSET ?",
                vec![
                    json!(request.group_id),
                    json!(limit as i64),
                    json!(request.offset.unwrap_or(0) as i64),
                ],
            )
            .await?;
        Ok(GroupHistoryResponseV1 {
            transitions: rows.iter().map(transition).collect(),
            total,
        })
    }

    /// Every diagnosis recorded against a group, newest first.
    ///
    /// `groups::get` carries the one in force; this is the history behind it,
    /// which is what makes two readings of the same failure comparable.
    pub async fn diagnoses(
        &self,
        request: DiagnosesListRequestV1,
    ) -> Result<DiagnosesListResponseV1, SentinelError> {
        let limit = request.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT);
        let (diagnoses, total) = self
            .store
            .diagnoses_page(
                &request.group_id,
                request.offset.unwrap_or(0),
                limit as usize,
            )
            .await?;
        Ok(DiagnosesListResponseV1 { diagnoses, total })
    }

    pub async fn evidence(
        &self,
        request: EvidenceGetRequestV1,
    ) -> Result<EvidenceGetResponseV1, SentinelError> {
        let rows = self
            .store
            .db()
            .query(
                "SELECT evidence, message FROM sentinel_occurrences WHERE id = ?",
                vec![json!(request.occurrence_id)],
            )
            .await?;
        let row = rows.first().ok_or_else(|| {
            SentinelError::NotFound(format!("occurrence {}", request.occurrence_id))
        })?;
        let evidence: Option<EvidenceBundleV1> =
            text(row, "evidence").and_then(|json| serde_json::from_str(&json).ok());
        Ok(EvidenceGetResponseV1 {
            pruned: evidence.is_none(),
            evidence,
            message: request
                .with_message
                .then(|| text(row, "message").unwrap_or_default()),
        })
    }

    pub async fn resolve(
        &self,
        request: ResolveRequestV1,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        let until = request.until_version_change;
        if until {
            self.has_a_version(&request.group_id).await?;
        }
        let decide = |state: &GroupState| lifecycle::resolve(state, until);
        self.mutate(&request.group_id, decide, |row, transition, now| {
            let version = text(row, "last_version");
            (
                format!(
                    "status = ?, {PREVIOUS_STATUS}, resolved_at_ms = ?, resolved_version = ?, \
                     resolve_until_version_change = ?, regressed_at_ms = NULL, \
                     ignore_rule = NULL, ignore_baseline = NULL"
                ),
                vec![
                    json!(transition.status.as_str()),
                    json!(transition.status.as_str()),
                    json!(now),
                    json!(version),
                    json!(i64::from(until)),
                ],
            )
        })
        .await
    }

    pub async fn ignore(
        &self,
        request: IgnoreRequestV1,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        if request.rule == IgnoreRuleV1::VersionChange {
            self.has_a_version(&request.group_id).await?;
        }
        let decide = |state: &GroupState| lifecycle::ignore(state, &request.rule);
        self.mutate(&request.group_id, decide, |row, transition, _now| {
            // The baseline is captured now: "50 more occurrences" counts from
            // the moment somebody said it, not from the group's first one.
            let baseline = IgnoreBaselineV1 {
                occurrence_count: number(row, "occurrence_count").unwrap_or_default() as u64,
                worker_version: text(row, "last_version"),
            };
            (
                format!("status = ?, {PREVIOUS_STATUS}, ignore_rule = ?, ignore_baseline = ?"),
                vec![
                    json!(transition.status.as_str()),
                    json!(transition.status.as_str()),
                    json!(serde_json::to_string(&request.rule).unwrap_or_default()),
                    json!(serde_json::to_string(&baseline).unwrap_or_default()),
                ],
            )
        })
        .await
    }

    /// "Until another version runs" needs one to tell from the next. Said
    /// where there is none, the next error would end it without a word.
    async fn has_a_version(&self, group_id: &str) -> Result<(), SentinelError> {
        let group = self.group_row(group_id).await?;
        if text(&group, "last_version").is_some() {
            return Ok(());
        }
        let worker = text(&group, "service_name").unwrap_or_default();
        Err(SentinelError::invalid(format!(
            "`{worker}` says no version of its own and no project with its code is set for it, so \
             nothing would tell when a new version runs. Nothing was changed: decide without \
             waiting for a version, or set its project in Sentinel's settings"
        )))
    }

    pub async fn unignore(
        &self,
        request: GroupActionRequestV1,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        self.reopen_like(&request.group_id, lifecycle::unignore)
            .await
    }

    pub async fn reopen(
        &self,
        request: GroupActionRequestV1,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        self.reopen_like(&request.group_id, lifecycle::reopen).await
    }

    async fn reopen_like(
        &self,
        group_id: &str,
        decide: fn(&crate::GroupState) -> Result<Transition, SentinelError>,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        self.mutate(group_id, decide, |_row, transition, _now| {
            (
                "status = ?, previous_status = status, ignore_rule = NULL, \
                 ignore_baseline = NULL, resolved_at_ms = NULL, resolved_version = NULL, \
                 resolve_until_version_change = 0, regressed_at_ms = NULL"
                    .to_string(),
                vec![json!(transition.status.as_str())],
            )
        })
        .await
    }

    /// Take the last decision back: every column it replaced returns to what
    /// it was, so a group that had come back is one that came back again, and
    /// not a new one. Refused once anything else moved the group or a new
    /// diagnosis landed, since what is saved would no longer be its past.
    pub async fn undo(
        &self,
        request: GroupActionRequestV1,
    ) -> Result<GroupStateResponseV1, SentinelError> {
        let group_id = request.group_id.as_str();
        for _ in 0..DECISION_ATTEMPTS {
            let row = self.group_row(group_id).await?;
            let from = status_of(text(&row, "status").as_deref());
            let Some(saved) = self.undoable(&row, group_id).await? else {
                return Err(SentinelError::invalid(
                    "nothing to undo: something else happened to this group since",
                ));
            };
            let to = status_of(saved.get("status").and_then(Value::as_str));
            let set = RESTORED.map(|column| format!("{column} = ?")).join(", ");
            let values = RESTORED
                .iter()
                .map(|column| saved.get(*column).cloned().unwrap_or(Value::Null))
                .collect();
            let write = Decision {
                from,
                to,
                reason: Some(GroupChangeReasonV1::Undone),
                set,
                values,
            };
            if self.write_decision(&row, group_id, write).await? {
                return Ok(GroupStateResponseV1 {
                    group_id: group_id.to_string(),
                    status: to,
                    reason: Some(GroupChangeReasonV1::Undone),
                });
            }
        }
        Err(moved_every_time())
    }

    /// The columns the last decision replaced, while it is still the last
    /// thing that happened to the group.
    async fn undoable(
        &self,
        group: &NamedRow,
        group_id: &str,
    ) -> Result<Option<serde_json::Map<String, Value>>, SentinelError> {
        let rows = self
            .store
            .db()
            .query(
                // Ids are in the order they were written; `at_ms` is not: an
                // occurrence moves the group at the time it happened.
                "SELECT u.transition_id, u.diagnosis_id, u.restores, \
                 (SELECT t.id FROM sentinel_transitions t WHERE t.group_id = u.group_id \
                  ORDER BY t.id DESC LIMIT 1) AS newest \
                 FROM sentinel_undo u WHERE u.group_id = ?",
                vec![json!(group_id)],
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let untouched = text(row, "transition_id") == text(row, "newest")
            && text(row, "diagnosis_id") == text(group, "diagnosis_id")
            && !flag(group, "archived");
        if !untouched {
            return Ok(None);
        }
        Ok(text(row, "restores").and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// Read, decide, write under compare-and-set, retrying when the row moved.
    async fn mutate<F, S>(
        &self,
        group_id: &str,
        decide: F,
        statement: S,
    ) -> Result<GroupStateResponseV1, SentinelError>
    where
        F: Fn(&crate::GroupState) -> Result<Transition, SentinelError>,
        S: Fn(&NamedRow, &Transition, i64) -> (String, Vec<Value>),
    {
        for _ in 0..DECISION_ATTEMPTS {
            let row = self.group_row(group_id).await?;
            let current = self
                .store
                .group_by_id(group_id)
                .await?
                .ok_or_else(|| SentinelError::NotFound(format!("group {group_id}")))?;
            if number(&row, "updated_ms") != Some(current.updated_ms) {
                continue;
            }
            let transition = decide(&current.state)?;
            if transition.reason.is_none() && transition.status == current.state.status {
                // Nothing to do: the decision was already taken.
                return Ok(GroupStateResponseV1 {
                    group_id: group_id.to_string(),
                    status: current.state.status,
                    reason: None,
                });
            }
            let (set, values) = statement(&row, &transition, ids::now_ms());
            let write = Decision {
                from: current.state.status,
                to: transition.status,
                reason: transition.reason,
                set,
                values,
            };
            if self.write_decision(&row, group_id, write).await? {
                return Ok(GroupStateResponseV1 {
                    group_id: group_id.to_string(),
                    status: transition.status,
                    reason: transition.reason,
                });
            }
        }
        Err(moved_every_time())
    }

    /// One decision, whole or not at all: the group's columns while it is
    /// still as `row` read it, the move in its history, and what an undo
    /// needs. False when the group had moved, and then nothing is written.
    async fn write_decision(
        &self,
        row: &NamedRow,
        group_id: &str,
        decision: Decision,
    ) -> Result<bool, SentinelError> {
        let held = Held {
            group_id,
            updated_ms: number(row, "updated_ms").unwrap_or_default(),
        };
        let now = ids::now_ms();
        let moved = held.transition(
            decision.from,
            &Transition {
                status: decision.to,
                reason: decision.reason,
                clear_ignore: false,
            },
            self.by.clone(),
            now,
        );
        let transition_id = moved.params[0].clone();
        let mut group = decision.values;
        group.push(json!(held.next_ms(now)));
        group.extend(held.params());
        let restores: serde_json::Map<String, Value> = RESTORED
            .iter()
            .map(|column| {
                // A Postgres BIGINT reads as a decimal string, and a version
                // may look like a number: the column says which one it is.
                let value = match *column {
                    "resolved_at_ms" | "resolve_until_version_change" | "regressed_at_ms" => {
                        json!(number(row, column))
                    }
                    _ => row.get(*column).cloned().unwrap_or(Value::Null),
                };
                (column.to_string(), value)
            })
            .collect();
        // An undo leaves nothing to undo: asking twice, as a retry does, must
        // not bring the decision back.
        let remember = if decision.reason == Some(GroupChangeReasonV1::Undone) {
            let mut params = vec![json!(group_id)];
            params.extend(held.params());
            Statement::new(
                format!(
                    "DELETE FROM sentinel_undo WHERE group_id = ? AND {}",
                    Held::STILL
                ),
                params,
            )
        } else {
            let mut params = vec![
                json!(group_id),
                transition_id,
                json!(text(row, "diagnosis_id")),
                json!(serde_json::to_string(&restores).unwrap_or_default()),
            ];
            params.extend(held.params());
            Statement::new(
                format!(
                    "INSERT INTO sentinel_undo (group_id, transition_id, diagnosis_id, restores) \
                     SELECT ?, ?, ?, ? WHERE {} ON CONFLICT (group_id) DO UPDATE SET \
                     transition_id = excluded.transition_id, \
                     diagnosis_id = excluded.diagnosis_id, restores = excluded.restores",
                    Held::STILL
                ),
                params,
            )
        };
        let results = self
            .store
            .db()
            .transaction(&[
                held.take(),
                moved,
                remember,
                Statement::new(
                    format!(
                        "UPDATE sentinel_groups SET {}, updated_ms = ? WHERE id = ? AND \
                         updated_ms = ?",
                        decision.set
                    ),
                    group,
                ),
            ])
            .await?;
        Ok(Held::is_held(&results))
    }

    /// Put a link to its fix on a group, or take it off.
    pub async fn link(
        &self,
        request: GroupLinkRequestV1,
    ) -> Result<GroupLinkResponseV1, SentinelError> {
        self.group_row(&request.group_id).await?;
        let Some(url) = request.url.as_deref().map(str::trim) else {
            self.store
                .db()
                .execute(
                    "DELETE FROM sentinel_links WHERE group_id = ?",
                    vec![json!(request.group_id)],
                )
                .await?;
            return Ok(GroupLinkResponseV1 {
                group_id: request.group_id,
                link: None,
            });
        };
        if !is_web_address(url) {
            return Err(SentinelError::invalid(
                "url must be an http or https address of at most 2000 bytes",
            ));
        }
        let title = request
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(url);
        let link = GroupLinkV1 {
            url: url.to_string(),
            title: cut(title, LINK_TITLE_CHARS),
            at_ms: ids::now_ms(),
        };
        self.store
            .db()
            .execute(
                "INSERT INTO sentinel_links (group_id, url, title, created_ms) \
                 VALUES (?, ?, ?, ?) ON CONFLICT (group_id) DO UPDATE SET \
                 url = excluded.url, title = excluded.title, created_ms = excluded.created_ms",
                vec![
                    json!(request.group_id),
                    json!(link.url),
                    json!(link.title),
                    json!(link.at_ms),
                ],
            )
            .await?;
        Ok(GroupLinkResponseV1 {
            group_id: request.group_id,
            link: Some(link),
        })
    }

    /// The links of a page of groups, in one query.
    async fn links(&self, ids: &[String]) -> Result<HashMap<String, GroupLinkV1>, SentinelError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let slots = vec!["?"; ids.len()].join(", ");
        Ok(self
            .store
            .db()
            .query(
                &format!("SELECT * FROM sentinel_links WHERE group_id IN ({slots})"),
                ids.iter().map(|id| json!(id)).collect(),
            )
            .await?
            .iter()
            .filter_map(|row| {
                Some((
                    text(row, "group_id")?,
                    GroupLinkV1 {
                        url: text(row, "url")?,
                        title: text(row, "title")?,
                        at_ms: number(row, "created_ms").unwrap_or_default(),
                    },
                ))
            })
            .collect())
    }

    async fn group_row(&self, group_id: &str) -> Result<NamedRow, SentinelError> {
        self.store
            .db()
            .query(
                "SELECT * FROM sentinel_groups WHERE id = ?",
                vec![json!(group_id)],
            )
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| SentinelError::NotFound(format!("group {group_id}")))
    }

    /// The diagnosis in force of each group of a page, by group, in one
    /// query. One that no longer parses is left out, as if there were none.
    async fn diagnoses_in_short(
        &self,
        groups: &[NamedRow],
    ) -> Result<HashMap<String, DiagnosisBriefV1>, SentinelError> {
        let ids: Vec<Value> = groups
            .iter()
            .filter_map(|row| text(row, "diagnosis_id"))
            .map(|id| json!(id))
            .collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let slots = vec!["?"; ids.len()].join(", ");
        Ok(self
            .store
            .db()
            .query(
                &format!(
                    "SELECT id, group_id, investigation_id, diagnosis, created_ms \
                     FROM sentinel_diagnoses WHERE id IN ({slots})"
                ),
                ids,
            )
            .await?
            .iter()
            .filter_map(|row| {
                let diagnosis: DiagnosisV1 = serde_json::from_str(&text(row, "diagnosis")?).ok()?;
                Some((
                    text(row, "group_id")?,
                    DiagnosisBriefV1 {
                        id: text(row, "id")?,
                        investigation_id: text(row, "investigation_id")?,
                        created_ms: number(row, "created_ms").unwrap_or_default(),
                        summary: cut(&diagnosis.summary, BRIEF_CHARS),
                        category: diagnosis.category,
                        confidence: diagnosis.confidence,
                        has_fix: diagnosis.proposed_fix.is_some(),
                        related_groups: diagnosis.related_groups,
                    },
                ))
            })
            .collect())
    }

    /// Session counts for a page of groups, in one query.
    async fn sessions_by_group(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, u64>, SentinelError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let slots = vec!["?"; ids.len()].join(", ");
        Ok(self
            .store
            .db()
            .query(
                &format!(
                    "SELECT group_id, COUNT(*) AS total FROM sentinel_group_sessions \
                     WHERE group_id IN ({slots}) GROUP BY group_id"
                ),
                ids.iter().map(|id| json!(id)).collect(),
            )
            .await?
            .iter()
            .filter_map(|row| {
                Some((
                    text(row, "group_id")?,
                    number(row, "total").unwrap_or_default().max(0) as u64,
                ))
            })
            .collect())
    }

    /// The last day of buckets for a page of groups, in one query.
    async fn sparklines_by_group(
        &self,
        ids: &[String],
    ) -> Result<HashMap<String, Vec<u64>>, SentinelError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let from = ids::hour_bucket_ms(ids::now_ms()) - (SPARKLINE_HOURS - 1) * HOUR_MS;
        let slots = vec!["?"; ids.len()].join(", ");
        let mut params: Vec<Value> = ids.iter().map(|id| json!(id)).collect();
        params.push(json!(from));
        let mut bars: HashMap<String, Vec<u64>> = HashMap::new();
        for row in self
            .store
            .db()
            .query(
                &format!(
                    "SELECT group_id, hour_ms, count FROM sentinel_buckets \
                     WHERE group_id IN ({slots}) AND hour_ms >= ?"
                ),
                params,
            )
            .await?
        {
            let (Some(group_id), Some(hour)) = (text(&row, "group_id"), number(&row, "hour_ms"))
            else {
                continue;
            };
            let index = ((hour - from) / HOUR_MS) as usize;
            let entry = bars.entry(group_id).or_insert_with(empty_sparkline);
            if index < entry.len() {
                entry[index] = number(&row, "count").unwrap_or_default().max(0) as u64;
            }
        }
        Ok(bars)
    }

    async fn sessions_affected(&self, group_id: &str) -> Result<u64, SentinelError> {
        Ok(self
            .store
            .db()
            .query(
                "SELECT COUNT(*) AS total FROM sentinel_group_sessions WHERE group_id = ?",
                vec![json!(group_id)],
            )
            .await?
            .first()
            .and_then(|row| row.get("total"))
            .and_then(integer)
            .unwrap_or(0) as u64)
    }

    /// The last day as hourly counts, oldest first — read from the buckets
    /// rather than by scanning occurrences.
    async fn sparkline(&self, group_id: &str) -> Result<Vec<u64>, SentinelError> {
        let now_hour = ids::hour_bucket_ms(ids::now_ms());
        let from = now_hour - (SPARKLINE_HOURS - 1) * HOUR_MS;
        let rows = self
            .store
            .db()
            .query(
                "SELECT hour_ms, count FROM sentinel_buckets WHERE group_id = ? AND hour_ms >= ?",
                vec![json!(group_id), json!(from)],
            )
            .await?;
        let mut bars = vec![0u64; SPARKLINE_HOURS as usize];
        for row in rows {
            let Some(hour) = row.get("hour_ms").and_then(integer) else {
                continue;
            };
            let index = ((hour - from) / HOUR_MS) as usize;
            if index < bars.len() {
                bars[index] = row.get("count").and_then(integer).unwrap_or(0) as u64;
            }
        }
        Ok(bars)
    }

    async fn latest_occurrence(
        &self,
        group_id: &str,
    ) -> Result<Option<OccurrenceSummaryV1>, SentinelError> {
        Ok(self
            .store
            .db()
            .query(
                "SELECT * FROM sentinel_occurrences WHERE group_id = ? ORDER BY at_ms DESC LIMIT 1",
                vec![json!(group_id)],
            )
            .await?
            .first()
            .map(occurrence))
    }
}

/// Cuts `text` after `most` characters; whether there was more.
fn shorten(text: &mut String, most: usize) -> bool {
    match text.char_indices().nth(most) {
        Some((at, _)) => {
            text.truncate(at);
            true
        }
        None => false,
    }
}

fn occurrence(row: &NamedRow) -> OccurrenceSummaryV1 {
    OccurrenceSummaryV1 {
        id: text(row, "id").unwrap_or_default(),
        at_ms: number(row, "at_ms").unwrap_or_default(),
        source: source_of(text(row, "source").as_deref()),
        trace_id: text(row, "trace_id"),
        span_id: text(row, "span_id"),
        session_id: text(row, "session_id"),
        turn_id: text(row, "turn_id"),
        worker_version: text(row, "worker_version"),
        message: text(row, "message").unwrap_or_default(),
        message_cut: false,
        has_evidence: text(row, "evidence").is_some(),
        settled: flag(row, "settled"),
        namespace_ambiguous: flag(row, "namespace_ambiguous"),
    }
}

/// What stands for whichever group needs a person first.
const ANY_GROUP: &str = "any";
/// The iii app shows at most this many choices.
const MAX_OPTIONS: u32 = 64;

fn open_states() -> Vec<GroupStatusV1> {
    vec![
        GroupStatusV1::New,
        GroupStatusV1::Investigating,
        GroupStatusV1::Diagnosed,
        GroupStatusV1::Regressed,
    ]
}

/// `LIKE` treats these as wildcards; a search for `100%` should find `100%`.
fn escape_like(value: &str) -> String {
    value.replace(['%', '_'], "")
}

pub fn status_of(value: Option<&str>) -> GroupStatusV1 {
    match value {
        Some("investigating") => GroupStatusV1::Investigating,
        Some("diagnosed") => GroupStatusV1::Diagnosed,
        Some("resolved") => GroupStatusV1::Resolved,
        Some("regressed") => GroupStatusV1::Regressed,
        Some("ignored") => GroupStatusV1::Ignored,
        _ => GroupStatusV1::New,
    }
}

fn source_of(value: Option<&str>) -> ErrorSourceV1 {
    match value {
        Some("log") => ErrorSourceV1::Log,
        Some("harness-turn") => ErrorSourceV1::HarnessTurn,
        Some("report") => ErrorSourceV1::Report,
        _ => ErrorSourceV1::Trace,
    }
}

fn empty_sparkline() -> Vec<u64> {
    vec![0; SPARKLINE_HOURS as usize]
}

fn summary(row: &NamedRow, sessions_affected: u64, sparkline: Vec<u64>) -> GroupSummaryV1 {
    let status = status_of(text(row, "status").as_deref());
    let occurrence_count = number(row, "occurrence_count").unwrap_or_default().max(0) as u64;
    let first_seen_ms = number(row, "first_seen_ms").unwrap_or_default();
    let last_seen_ms = number(row, "last_seen_ms").unwrap_or_default();
    let triage: Option<GroupTriageV1> =
        text(row, "triage").and_then(|json| serde_json::from_str(&json).ok());
    GroupSummaryV1 {
        id: text(row, "id").unwrap_or_default(),
        sessions_affected,
        sparkline,
        fingerprint: text(row, "fingerprint").unwrap_or_default(),
        source: source_of(text(row, "source").as_deref()),
        namespace: text(row, "namespace").unwrap_or_default(),
        service_name: text(row, "service_name").unwrap_or_default(),
        function_id: text(row, "function_id"),
        exception_type: text(row, "exception_type"),
        title: text(row, "title").unwrap_or_default(),
        status,
        occurrence_count,
        first_seen_ms,
        last_seen_ms,
        first_version: text(row, "first_version"),
        last_version: text(row, "last_version"),
        has_diagnosis: text(row, "diagnosis_id").is_some(),
        ignore_rule: text(row, "ignore_rule")
            .and_then(|json| serde_json::from_str::<IgnoreRuleV1>(&json).ok()),
        ignore_baseline: text(row, "ignore_baseline")
            .and_then(|json| serde_json::from_str::<IgnoreBaselineV1>(&json).ok()),
        regressed_at_ms: number(row, "regressed_at_ms"),
        resolved_at_ms: number(row, "resolved_at_ms"),
        resolved_version: text(row, "resolved_version"),
        resolve_until_version_change: number(row, "resolve_until_version_change")
            .is_some_and(|flag| flag != 0),
        triage: triage.clone(),
        relevant: triage::is_relevant(
            status,
            triage.as_ref().map(|triage| triage.kind),
            occurrence_count,
            first_seen_ms,
            last_seen_ms,
        ),
        link: None,
        diagnosis: None,
    }
}

/// `text` in at most `chars` characters, the last one an ellipsis when it was
/// cut.
fn cut(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let kept: String = text.chars().take(chars - 1).collect();
    format!("{}…", kept.trim_end())
}

fn transition(row: &NamedRow) -> crate::GroupTransitionV1 {
    let stored = text(row, "actor").unwrap_or_else(|| "unknown".into());
    let (actor, asked) = Actor::read(&stored);
    crate::GroupTransitionV1 {
        id: text(row, "id").unwrap_or_default(),
        from_status: text(row, "from_status")
            .as_deref()
            .map(|value| status_of(Some(value))),
        to_status: status_of(text(row, "to_status").as_deref()),
        reason: text(row, "reason").and_then(|value| serde_json::from_value(json!(value)).ok()),
        actor: actor.to_string(),
        asked_in: asked
            .map(|(session_id, _)| session_id.to_string())
            .filter(|session_id| !session_id.is_empty()),
        approved_by_person: asked.is_some_and(|(_, by_person)| by_person),
        at_ms: number(row, "at_ms").unwrap_or_default(),
    }
}

fn text(row: &NamedRow, column: &str) -> Option<String> {
    row.get(column)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

fn flag(row: &NamedRow, column: &str) -> bool {
    match row.get(column) {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

/// Reasons a mutation reports, for the event the console listens to.
pub fn reason_of(response: &GroupStateResponseV1) -> Option<GroupChangeReasonV1> {
    response.reason
}
