//! `sentinel::diagnosis::record` and `sentinel::diagnosis::note` — the writes
//! an investigation can make.
//!
//! The identity of the caller is taken from the invocation's OTel baggage and
//! from nowhere else. The harness stamps `iii.session.id` on the turn, the
//! engine carries it into the invocation, and the SDK runs the handler inside
//! that context — none of which the agent can influence. A payload field
//! naming the investigation would be a field a model could get wrong or a
//! caller could forge, so the request has no such field and there is no
//! fallback if the baggage is missing.

use serde_json::json;

use super::{Announcement, Investigations, Outcome};
use crate::store::Db;
use crate::{
    DiagnosisNoteRequestV1, DiagnosisNoteResponseV1, DiagnosisRecordRequestV1,
    DiagnosisRecordResponseV1, DiagnosisSourceV1, GroupChangeReasonV1, GroupStateResponseV1,
    InvestigationChangedEventV1, InvestigationChangedOpV1, InvestigationSummaryV1, SentinelError,
    ids,
};

/// Who is calling, as the runtime reported it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
}

/// Notes one investigation takes: enough to follow a pass, and an end to one
/// that narrates.
const MAX_NOTES: u32 = 20;
const NOTE_CHARS: usize = 300;

impl<D: Db> Investigations<D> {
    /// The investigation this call comes from, by its session alone.
    async fn calling(&self, caller: &Caller) -> Result<InvestigationSummaryV1, SentinelError> {
        let session_id = caller
            .session_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                SentinelError::NoInvestigation(
                    "this call carries no session; a diagnosis can only be recorded from inside \
                     an investigation"
                        .into(),
                )
            })?;
        if !ids::is_investigation_session(session_id) {
            return Err(SentinelError::NoInvestigation(format!(
                "session {session_id} is not a sentinel investigation"
            )));
        }
        self.store()
            .investigation_by_session(session_id)
            .await?
            .ok_or_else(|| {
                SentinelError::NoInvestigation(format!(
                    "session {session_id} names no investigation this worker opened"
                ))
            })
    }

    /// One line for whoever is waiting, while the first pass runs. Redacted
    /// as a capture is: the agent reads code, traces and logs, and may quote
    /// them.
    pub async fn note(
        &self,
        caller: Caller,
        request: DiagnosisNoteRequestV1,
    ) -> Result<Outcome<DiagnosisNoteResponseV1>, SentinelError> {
        let investigation = self.calling(&caller).await?;
        if !investigation.status.is_running() {
            return Err(SentinelError::NoInvestigation(
                "notes are taken while the first pass runs, and this one ended".into(),
            ));
        }
        // On one line: it is shown as one.
        let text = request
            .text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() || text.chars().count() > NOTE_CHARS {
            return Err(SentinelError::invalid(format!(
                "a note is one short sentence of at most {NOTE_CHARS} characters"
            )));
        }
        let patterns = self.config.read().await.redaction.patterns.clone();
        let (text, _) = crate::Redactor::new(&patterns)
            .map_err(SentinelError::dependency)?
            .redact(&text);
        let written = self
            .store()
            .add_note(&investigation.id, &text, MAX_NOTES)
            .await?
            .ok_or_else(|| {
                SentinelError::invalid(format!(
                    "this investigation has its {MAX_NOTES} notes; go on without more"
                ))
            })?;
        Ok(Outcome {
            value: DiagnosisNoteResponseV1 {
                left: MAX_NOTES.saturating_sub(written),
            },
            events: vec![Announcement::Investigation(InvestigationChangedEventV1 {
                op: InvestigationChangedOpV1::Noted,
                investigation_id: investigation.id,
                group_id: investigation.group_id,
                session_id: investigation.session_id,
                status: investigation.status,
                error: None,
            })],
        })
    }

    pub async fn record(
        &self,
        caller: Caller,
        request: DiagnosisRecordRequestV1,
    ) -> Result<Outcome<DiagnosisRecordResponseV1>, SentinelError> {
        let investigation = self.calling(&caller).await?;
        let members = self.member_ids(&investigation.id).await?;
        let joint = members.len() > 1;
        if investigation.group_id != request.group_id && !members.contains(&request.group_id) {
            return Err(SentinelError::NotThisGroup(format!(
                "this session investigates {}, not {}",
                investigation.group_id, request.group_id
            )));
        }

        // `first_pass` while the automatic pass runs, on whichever turn its
        // session continued in. Everything after it is the conversation,
        // whoever asked for it.
        let source = if investigation.status.is_running() && caller.turn_id.is_some() {
            DiagnosisSourceV1::FirstPass
        } else {
            DiagnosisSourceV1::Conversation
        };

        let outcome = if joint {
            self.store()
                .record_joint_diagnosis(
                    &investigation.id,
                    &request.group_id,
                    caller.turn_id.as_deref(),
                    source,
                    &request.diagnosis,
                )
                .await?
        } else {
            self.store()
                .record_diagnosis(
                    &investigation.id,
                    &investigation.group_id,
                    caller.turn_id.as_deref(),
                    source,
                    &request.diagnosis,
                )
                .await?
        };

        let mut events = vec![Announcement::Investigation(InvestigationChangedEventV1 {
            op: InvestigationChangedOpV1::Recorded,
            investigation_id: investigation.id.clone(),
            group_id: request.group_id.clone(),
            session_id: investigation.session_id.clone(),
            status: investigation.status,
            error: None,
        })];
        if outcome.group_moved {
            events.push(Announcement::Group(GroupStateResponseV1 {
                group_id: request.group_id.clone(),
                status: outcome.group_status,
                reason: Some(GroupChangeReasonV1::Diagnosed),
            }));
        }

        tracing::info!(
            investigation_id = investigation.id,
            group_id = investigation.group_id,
            version = outcome.version,
            source = source.as_str(),
            status = outcome.group_status.as_str(),
            "a diagnosis was recorded"
        );
        let _ = json!({});

        Ok(Outcome {
            value: DiagnosisRecordResponseV1 {
                diagnosis_id: outcome.diagnosis_id,
                version: outcome.version,
                group_status: outcome.group_status,
            },
            events,
        })
    }
}
