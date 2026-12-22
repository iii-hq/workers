//! Investigations: a harness session beside the group's page.
//!
//! An investigation is not a job that returns a result. It is a conversation
//! somebody watches, and the structured part of it — the diagnosis — arrives
//! as a **function call the agent makes**, not as the turn's output. That is
//! the whole design: nothing forces the model into JSON, so the person can
//! interrupt and get prose back, while the record stays typed and versioned.
//!
//! Three rules are enforced here rather than hoped for:
//!
//! - **The row exists before the harness is told anything.** The doorbell can
//!   arrive before a `send` returns, and a diagnosis recorded against an
//!   investigation that is not in the table yet would be refused.
//! - **One running first pass per group.** The partial unique index is the
//!   guard; a second `investigate` gets the existing session back.
//! - **Identity never comes from the payload.** Who is recording is read from
//!   the invocation's baggage, which the agent cannot write.

mod joint;
pub mod message;
pub mod proxies;
pub mod record;
pub mod source;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use crate::asker::{AGENTS_AT_ONCE, AGENTS_PER_HOUR, Agent};
use crate::ingest::CheckoutVersions;
use crate::store::investigations::InvestigationWrite;
use crate::store::{Db, Store, integer, number};
use crate::{
    ConfigCell, DoorbellResponseV1, GroupStateResponseV1, GroupStatusV1, InvestigateRequestV1,
    InvestigateResponseV1, InvestigationCancelRequestV1, InvestigationChangedEventV1,
    InvestigationChangedOpV1, InvestigationGetRequestV1, InvestigationGetResponseV1,
    InvestigationModeV1, InvestigationModelV1, InvestigationModelsResponseV1,
    InvestigationStatusV1, InvestigationSummaryV1, InvestigationsListRequestV1,
    InvestigationsListResponseV1, NamedRow, SentinelError, Statement, TurnCompletedEventV1, ids,
    lifecycle,
};

use message::{MessageContext, PreviousOccurrence};

/// Running investigations reconciled per recovery pass. A ceiling, not a
/// budget: more than this waiting at once means the harness is wedged, and
/// the next pass takes the rest.
const RECONCILE_BATCH: usize = 25;
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 200;
/// How long Stop waits for a pass that is still being opened: the harness has
/// no turn to stop before it answered `send`.
const STARTS_WITHIN: Duration = Duration::from_secs(5);
/// Tries to stop a pass that was cancelled before the harness had it.
const STOP_TRIES: u32 = 3;
const HOUR_MS: i64 = 3_600_000;
/// What a person may add to an investigation, one group or several.
const MAX_HYPOTHESIS_BYTES: usize = 2000;

/// What a turn looked like when the harness was last asked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TurnStatus {
    pub turn_id: Option<String>,
    pub status: String,
    /// The session is observing: an observer will notify it and start
    /// another turn, so the run is not over.
    pub observing: bool,
    pub error: Option<String>,
}

impl TurnStatus {
    /// Whether the harness still owes this turn an answer.
    pub fn in_flight(&self) -> bool {
        self.observing || matches!(self.status.as_str(), "running" | "awaiting_functions")
    }
}

/// What a turn cost, after the fact. Informative only.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TurnMetrics {
    pub turns: Option<u64>,
    pub duration_ms: Option<i64>,
    pub cost_usd: Option<f64>,
}

/// What `harness::send` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendOutcome {
    pub session_id: String,
    pub turn_id: String,
}

/// The harness and session-manager surface an investigation needs. A trait so
/// every path through this module can be tested without a live agent.
#[async_trait]
pub trait Harness: Send + Sync {
    async fn profile(&self, _id: &str) -> Result<Value, SentinelError> {
        Err(SentinelError::dependency(
            "installed profile catalog unavailable",
        ))
    }
    /// What `router::models::list` answers for the models that take tools.
    async fn models(&self) -> Result<Value, SentinelError> {
        Err(SentinelError::dependency("no model catalog"))
    }
    /// Whether the harness can hold a session to its own folder and to the
    /// functions it was opened with, whatever its configuration is and with
    /// or without approval-gate. Without that an investigation gets no code to
    /// read: `coder::*` would reach every folder the machine has open to it.
    async fn holds_to_a_folder(&self) -> bool;
    /// Whether the github worker refuses a repository that names a host.
    /// Without that, the name an agent gives could be a stranger's server.
    async fn checks_repos(&self) -> bool;
    /// Open the filesystem jail on one checkout. Best effort: a refused grant
    /// costs the agent its source, not the investigation.
    async fn grant_filesystem(&self, session_id: &str, root: &str);
    async fn send(&self, request: Value) -> Result<SendOutcome, SentinelError>;
    /// `None` when the harness has never heard of the session.
    async fn status(&self, session_id: &str) -> Result<Option<TurnStatus>, SentinelError>;
    async fn stop(&self, session_id: &str) -> Result<(), SentinelError>;
    async fn metrics(&self, root_session_id: &str) -> TurnMetrics;
    /// The sessions in which approval-gate holds a call for somebody to
    /// answer. Nothing without it.
    async fn waiting_for_somebody(&self) -> HashSet<String> {
        HashSet::new()
    }
    /// Create the session without running anything.
    async fn ensure_session(
        &self,
        session_id: &str,
        title: &str,
        metadata: Value,
    ) -> Result<(), SentinelError>;
    /// Put one `user` entry in the transcript.
    async fn append_message(
        &self,
        session_id: &str,
        entry_id: &str,
        text: &str,
        origin: Value,
    ) -> Result<(), SentinelError>;
}

/// Something the console should hear about. Returned rather than emitted, so
/// the decision logic stays free of the client.
#[derive(Debug, Clone, PartialEq)]
pub enum Announcement {
    Group(GroupStateResponseV1),
    Investigation(InvestigationChangedEventV1),
}

/// A result with the events it produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome<T> {
    pub value: T,
    pub events: Vec<Announcement>,
}

impl<T> Outcome<T> {
    fn quiet(value: T) -> Self {
        Self {
            value,
            events: Vec::new(),
        }
    }
}

pub struct Investigations<D: Db> {
    store: Arc<Store<D>>,
    harness: Arc<dyn Harness>,
    checkouts: Arc<dyn CheckoutVersions>,
    config: ConfigCell,
    /// Held while an agent's investigation is let in and written: two at once
    /// would each count without the other.
    admitting: tokio::sync::Mutex<()>,
}

impl<D: Db> Investigations<D> {
    pub fn new(
        store: Arc<Store<D>>,
        harness: Arc<dyn Harness>,
        checkouts: Arc<dyn CheckoutVersions>,
        config: ConfigCell,
    ) -> Self {
        Self {
            store,
            harness,
            checkouts,
            config,
            admitting: tokio::sync::Mutex::new(()),
        }
    }

    pub(crate) fn store(&self) -> &Arc<Store<D>> {
        &self.store
    }

    /// Lets an agent open one more, or says why not. A person has no limit:
    /// they watch what they start, and an agent may be talked into starting
    /// one for each error there is.
    async fn admit(
        &self,
        asker: Option<&Agent>,
    ) -> Result<Option<tokio::sync::MutexGuard<'_, ()>>, SentinelError> {
        if asker.is_none() {
            return Ok(None);
        }
        let admitting = self.admitting.lock().await;
        let (running, lately) = self
            .store
            .agents_investigations(ids::now_ms() - HOUR_MS)
            .await?;
        if running >= AGENTS_AT_ONCE {
            return Err(SentinelError::TooMany(format!(
                "{running} investigations opened by agents are running, and {AGENTS_AT_ONCE} is \
                 the most at once. Wait for one to end, or ask the person to open this one in \
                 Sentinel"
            )));
        }
        if lately >= AGENTS_PER_HOUR {
            return Err(SentinelError::TooMany(format!(
                "agents opened {lately} investigations in the last hour, and {AGENTS_PER_HOUR} is \
                 the most. Try later, or ask the person to open this one in Sentinel"
            )));
        }
        Ok(Some(admitting))
    }

    /// [`Self::investigate_for`] a person.
    pub async fn investigate(
        &self,
        request: InvestigateRequestV1,
    ) -> Result<Outcome<InvestigateResponseV1>, SentinelError> {
        self.investigate_for(request, None).await
    }

    /// Open an investigation, or hand back the one already running. `asker` is
    /// the agent that asks, `None` for a person.
    pub async fn investigate_for(
        &self,
        request: InvestigateRequestV1,
        asker: Option<Agent>,
    ) -> Result<Outcome<InvestigateResponseV1>, SentinelError> {
        let config = self.config.read().await.clone();
        let hypothesis = request
            .hypothesis
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        if hypothesis.is_some_and(|text| text.len() > MAX_HYPOTHESIS_BYTES) {
            return Err(SentinelError::invalid("hypothesis <= 2000 UTF-8 bytes"));
        }
        let group = self.group_row(&request.group_id).await?;

        let mode = request.mode.unwrap_or_default();
        // One running first pass per group, and one seated chat session:
        // clicking twice reopens what is there rather than starting a second
        // conversation about the same failure.
        if let Some(existing) = self.open_investigation(&request.group_id, mode).await? {
            return Ok(Outcome::quiet(InvestigateResponseV1 {
                investigation_id: existing.id,
                session_id: existing.session_id,
                first_pass_turn_id: existing.first_pass_turn_id,
                existing: true,
            }));
        }

        let occurrence = self
            .occurrence_with_evidence(&request.group_id, request.occurrence_id.as_deref())
            .await?;
        let model = request
            .model
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                Some(config.investigation.model.clone()).filter(|value| !value.trim().is_empty())
            })
            .ok_or_else(|| {
                SentinelError::NoModel(
                    "no model in the request and none configured under investigation.model".into(),
                )
            })?;
        let provider = request
            .provider
            .clone()
            .or_else(|| config.investigation.provider.clone())
            // A blank provider is not a provider. It reaches the turn as an
            // empty string otherwise, and the router has to guess.
            .filter(|value| !value.trim().is_empty());

        let investigation_id = ids::investigation_id();
        let session_id = ids::investigation_session_id(&investigation_id);
        let service_name = text(&group, "service_name").unwrap_or_default();
        let repository = config.repository_for_worker(&service_name).cloned();
        // A conversation runs under the policy of the person who has it.
        let held = mode == InvestigationModeV1::Assisted && self.harness.holds_to_a_folder().await;
        let reads_code = repository.is_some() && (held || mode == InvestigationModeV1::Chat);
        // The checkout it read: the page says "evidence only" without one.
        let checkout_ref = match reads_code {
            true => self.checkouts.version_for(&service_name).await,
            false => None,
        };
        let worker_version = text(&occurrence, "worker_version");

        let write = InvestigationWrite {
            id: investigation_id.clone(),
            group_id: request.group_id.clone(),
            occurrence_id: text(&occurrence, "id").unwrap_or_default(),
            session_id: session_id.clone(),
            mode,
            model: model.clone(),
            provider: provider.clone(),
            repository_id: repository.as_ref().map(|repo| repo.id.clone()),
            checkout_ref: checkout_ref.clone(),
            reads_code,
            investigated_version: worker_version.clone(),
            status: match mode {
                InvestigationModeV1::Assisted => InvestigationStatusV1::Running,
                InvestigationModeV1::Chat => InvestigationStatusV1::Open,
            },
            requested_by: match &asker {
                Some(agent) => Some(agent.mark()),
                None => request._caller_worker_id.clone(),
            },
            created_ms: ids::now_ms(),
        };
        // The row goes in before the harness hears anything: a doorbell or a
        // `record` can beat the send's own answer back to us.
        let admitted = self.admit(asker.as_ref()).await?;
        let is_new = self.store.insert_investigation(&write).await?;
        drop(admitted);
        if !is_new {
            let existing = self
                .open_investigation(&request.group_id, mode)
                .await?
                .ok_or_else(|| {
                    SentinelError::dependency("an investigation was refused with none running")
                })?;
            return Ok(Outcome::quiet(InvestigateResponseV1 {
                investigation_id: existing.id,
                session_id: existing.session_id,
                first_pass_turn_id: existing.first_pass_turn_id,
                existing: true,
            }));
        }

        let root = repository
            .as_ref()
            .filter(|_| reads_code)
            .map(|repo| repo.path.as_str());
        let context = self
            .message_context(
                &group,
                &occurrence,
                repository.clone(),
                checkout_ref.clone(),
                hypothesis.map(str::to_string),
                reads_code,
            )
            .await?;
        let title = format!("Sentinel: {}", message::inline(&context.title));
        let metadata = json!({
            "sentinel": true,
            "sentinel_group_id": request.group_id,
            "sentinel_investigation_id": investigation_id,
        });

        let mut events = vec![Announcement::Investigation(InvestigationChangedEventV1 {
            op: InvestigationChangedOpV1::Created,
            investigation_id: investigation_id.clone(),
            group_id: request.group_id.clone(),
            session_id: session_id.clone(),
            status: write.status,
            error: None,
        })];

        let first_pass_turn_id = match mode {
            InvestigationModeV1::Chat => {
                let text =
                    message::chat_evidence(&context, config.evidence.message_max_bytes as usize);
                let seated = async {
                    self.harness
                        .ensure_session(&session_id, &title, metadata)
                        .await?;
                    self.harness
                        .append_message(
                            &session_id,
                            &format!("{investigation_id}:evidence"),
                            &text,
                            json!({
                                "sentinel_evidence": true,
                                "sentinel_group_id": request.group_id,
                                "sentinel_investigation_id": investigation_id,
                            }),
                        )
                        .await
                }
                .await;
                if let Err(error) = seated {
                    // An empty session is worse than none: it would sit in the
                    // sidebar offering a conversation about evidence it never
                    // received.
                    self.fail(&investigation_id, &error.to_string()).await?;
                    return Err(SentinelError::HarnessUnavailable(error.to_string()));
                }
                None
            }
            InvestigationModeV1::Assisted => {
                if let Some(root) = root {
                    self.harness.grant_filesystem(&session_id, root).await;
                }
                let body =
                    message::first_pass(&context, config.evidence.message_max_bytes as usize);
                let payload = send_request(
                    &session_id,
                    &body,
                    &model,
                    provider.as_deref(),
                    &format!("{investigation_id}:analysis"),
                    &title,
                    metadata,
                    Reach {
                        held,
                        checkout: root,
                        checks_repos: self.harness.checks_repos().await,
                    },
                );
                match self.harness.send(payload).await {
                    Ok(outcome) => {
                        self.store
                            .update_investigation(
                                &investigation_id,
                                "first_pass_turn_id = ?",
                                vec![json!(outcome.turn_id)],
                            )
                            .await?;
                        if let Some(moved) = self.mark_investigating(&request.group_id).await? {
                            events.push(Announcement::Group(moved));
                        }
                        // Marked first: a stop that comes from here on finds a
                        // turn to stop and a group to give back.
                        if self.ended_meanwhile(&investigation_id, &session_id).await?
                            && let Some(moved) =
                                self.release_group(&request.group_id, false).await?
                        {
                            events.push(Announcement::Group(moved));
                        }
                        Some(outcome.turn_id)
                    }
                    Err(error) => {
                        let detail = error.to_string();
                        // An answer that did not come in time may still start
                        // the turn: nobody would be watching it.
                        let _ = tokio::time::timeout(
                            Duration::from_secs(3),
                            self.harness.stop(&session_id),
                        )
                        .await;
                        self.fail(&investigation_id, &detail).await?;
                        return Err(SentinelError::HarnessUnavailable(detail));
                    }
                }
            }
        };

        Ok(Outcome {
            value: InvestigateResponseV1 {
                investigation_id,
                session_id,
                first_pass_turn_id,
                existing: false,
            },
            events,
        })
    }

    /// The investigation this mode would reopen: the running first pass, or
    /// the chat session already seated with this group's evidence.
    async fn open_investigation(
        &self,
        group_id: &str,
        mode: InvestigationModeV1,
    ) -> Result<Option<InvestigationSummaryV1>, SentinelError> {
        if let Some(running) = self.store.running_investigation(group_id).await? {
            return Ok(Some(running));
        }
        if mode != InvestigationModeV1::Chat {
            return Ok(None);
        }
        Ok(self
            .store
            .latest_investigation(group_id)
            .await?
            .filter(|investigation| {
                investigation.mode == InvestigationModeV1::Chat
                    && investigation.status == InvestigationStatusV1::Open
            }))
    }

    /// Whether the pass was cancelled while the harness was being asked to
    /// start it. The stop that came then had no turn to stop, so it is done here.
    async fn ended_meanwhile(
        &self,
        investigation_id: &str,
        session_id: &str,
    ) -> Result<bool, SentinelError> {
        let ended = self
            .store
            .investigation_by_id(investigation_id)
            .await?
            .is_some_and(|investigation| !investigation.status.is_running());
        if !ended {
            return Ok(false);
        }
        for tried in 1..=STOP_TRIES {
            let Err(error) = self.harness.stop(session_id).await else {
                return Ok(true);
            };
            tracing::warn!(investigation_id, tried, %error, "could not stop a cancelled investigation");
            if tried < STOP_TRIES {
                tokio::time::sleep(Duration::from_secs(1)).await;
            } else {
                self.fail(
                    investigation_id,
                    &format!("cancelled, and it may still be running: {error}"),
                )
                .await?;
            }
        }
        Ok(true)
    }

    /// Close a record that never started, naming why.
    async fn fail(&self, investigation_id: &str, detail: &str) -> Result<(), SentinelError> {
        self.store
            .db()
            .execute(
                "UPDATE sentinel_investigation_members SET active = 0 WHERE investigation_id = ?",
                vec![json!(investigation_id)],
            )
            .await?;
        self.store
            .update_investigation(
                investigation_id,
                "status = ?, error = ?, finished_ms = ?",
                vec![
                    json!(InvestigationStatusV1::Failed.as_str()),
                    json!(detail),
                    json!(ids::now_ms()),
                ],
            )
            .await
    }

    pub async fn get(
        &self,
        request: InvestigationGetRequestV1,
    ) -> Result<InvestigationGetResponseV1, SentinelError> {
        let mut investigation = self
            .store
            .investigation_by_id(&request.investigation_id)
            .await?
            .ok_or_else(|| {
                SentinelError::NotFound(format!("investigation {}", request.investigation_id))
            })?;
        self.mark_waiting(std::slice::from_mut(&mut investigation))
            .await;
        let diagnoses = self
            .store
            .diagnoses_for_investigation(&request.investigation_id)
            .await?;
        let notes = self.store.notes(&request.investigation_id).await?;
        Ok(InvestigationGetResponseV1 {
            investigation,
            diagnoses,
            notes,
        })
    }

    pub async fn list(
        &self,
        request: InvestigationsListRequestV1,
    ) -> Result<InvestigationsListResponseV1, SentinelError> {
        let (mut investigations, total) = self
            .store
            .list_investigations(
                request.group_id.as_deref(),
                &request.status.unwrap_or_default(),
                request.offset.unwrap_or(0),
                request.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT),
            )
            .await?;
        self.mark_waiting(&mut investigations).await;
        Ok(InvestigationsListResponseV1 {
            investigations,
            total,
        })
    }

    /// Says which of the running ones stand still until somebody answers.
    async fn mark_waiting(&self, investigations: &mut [InvestigationSummaryV1]) {
        if !investigations.iter().any(|one| one.status.is_running()) {
            return;
        }
        let waiting = self.harness.waiting_for_somebody().await;
        for one in investigations {
            one.awaits_person = one.status.is_running() && waiting.contains(&one.session_id);
        }
    }

    /// The models a person can start one with when none is configured: the
    /// router's that take tools, the one the latest investigation ran on first.
    pub async fn models(&self) -> Result<InvestigationModelsResponseV1, SentinelError> {
        let mut models = offered_models(&self.harness.models().await?);
        let (latest, _) = self.store.list_investigations(None, &[], 0, 1).await?;
        if let Some(latest) = latest.first() {
            // A stable sort: the rest stays by name.
            models.sort_by_key(|offer| {
                offer.model != latest.model
                    || latest
                        .provider
                        .as_ref()
                        .is_some_and(|provider| *provider != offer.provider)
            });
        }
        Ok(InvestigationModelsResponseV1 { models })
    }

    /// Stop the first pass. The group goes back where it came from unless
    /// something was recorded — a cancelled pass leaves no mark.
    pub async fn cancel(
        &self,
        request: InvestigationCancelRequestV1,
    ) -> Result<Outcome<InvestigationSummaryV1>, SentinelError> {
        let investigation = self
            .store
            .investigation_by_id(&request.investigation_id)
            .await?
            .ok_or_else(|| {
                SentinelError::NotFound(format!("investigation {}", request.investigation_id))
            })?;
        let investigation = self.once_started(investigation).await?;
        if !investigation.status.is_running() {
            return Ok(Outcome::quiet(investigation));
        }
        // The session's current turn, not the first one: a reseeded turn is
        // still the pass, and a stop naming a finished turn stops nothing.
        if let Err(error) = self.harness.stop(&investigation.session_id).await {
            // Unless it is over anyway, it runs on: the record stays running,
            // with its group held, so that asking again stops it.
            let is_over = match self.harness.status(&investigation.session_id).await {
                Ok(turn) => !turn.is_some_and(|turn| turn.in_flight()),
                Err(_) => false,
            };
            if !is_over {
                return Err(SentinelError::HarnessUnavailable(format!(
                    "the agent could not be stopped and may still be running: {error}"
                )));
            }
        }
        let events = self
            .close(&investigation, InvestigationStatusV1::Cancelled, None)
            .await?;
        let updated = self
            .store
            .investigation_by_id(&request.investigation_id)
            .await?
            .unwrap_or(investigation);
        Ok(Outcome {
            value: updated,
            events,
        })
    }

    /// The pass once the harness has its turn, or as it is after a short wait.
    async fn once_started(
        &self,
        investigation: InvestigationSummaryV1,
    ) -> Result<InvestigationSummaryV1, SentinelError> {
        let mut now = investigation;
        let until = tokio::time::Instant::now() + STARTS_WITHIN;
        while now.first_pass_turn_id.is_none()
            && now.status.is_running()
            && tokio::time::Instant::now() < until
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
            match self.store.investigation_by_id(&now.id).await? {
                Some(read) => now = read,
                None => break,
            }
        }
        Ok(now)
    }

    /// The doorbell. It says only "look again"; everything decided below is
    /// read from `harness::status`.
    pub async fn on_turn_completed(
        &self,
        event: TurnCompletedEventV1,
    ) -> Result<Outcome<DoorbellResponseV1>, SentinelError> {
        if !ids::is_investigation_session(&event.session_id) {
            return Ok(Outcome::quiet(DoorbellResponseV1 { handled: false }));
        }
        let Some(investigation) = self
            .store
            .investigation_by_session(&event.session_id)
            .await?
        else {
            return Ok(Outcome::quiet(DoorbellResponseV1 { handled: false }));
        };
        if !investigation.status.is_running() {
            return Ok(Outcome::quiet(DoorbellResponseV1 { handled: false }));
        }
        let events = self.finish_first_pass(&investigation).await?;
        Ok(Outcome {
            value: DoorbellResponseV1 { handled: true },
            events,
        })
    }

    /// Catch the investigations whose doorbell never rang.
    pub async fn reconcile(&self) -> Vec<Announcement> {
        let running = match self.store.running_investigations(RECONCILE_BATCH).await {
            Ok(running) => running,
            Err(error) => {
                tracing::warn!(%error, "could not read the running investigations");
                return Vec::new();
            }
        };
        let mut events = self.give_back_the_left().await;
        for investigation in running {
            match self.finish_first_pass(&investigation).await {
                Ok(mut produced) => events.append(&mut produced),
                Err(error) => tracing::warn!(
                    investigation_id = investigation.id,
                    %error,
                    "could not reconcile an investigation"
                ),
            }
        }
        events
    }

    /// Gives back the groups that say somebody looks at them when nobody does:
    /// such a group can be neither closed nor investigated.
    async fn give_back_the_left(&self) -> Vec<Announcement> {
        let left = match self.store.groups_left_investigating(RECONCILE_BATCH).await {
            Ok(left) => left,
            Err(error) => {
                tracing::warn!(%error, "could not look for groups left investigating");
                return Vec::new();
            }
        };
        let mut events = Vec::new();
        for group_id in left {
            match self.release_group(&group_id, false).await {
                Ok(moved) => events.extend(moved.map(Announcement::Group)),
                Err(error) => tracing::warn!(group_id, %error, "could not give a group back"),
            }
        }
        events
    }

    /// Decide what a running first pass has become, and act on it once.
    async fn finish_first_pass(
        &self,
        investigation: &InvestigationSummaryV1,
    ) -> Result<Vec<Announcement>, SentinelError> {
        if investigation.first_pass_turn_id.is_none()
            && ids::now_ms() - investigation.created_ms < 30_000
        {
            return Ok(Vec::new());
        }
        let Some(status) = self.harness.status(&investigation.session_id).await? else {
            // The harness has never heard of the session: the send failed in
            // a way that left no turn. Nothing to wait for.
            return self
                .close(
                    investigation,
                    InvestigationStatusV1::Failed,
                    Some("the harness has no record of this session".into()),
                )
                .await;
        };
        if status.in_flight() {
            return Ok(Vec::new());
        }

        let recorded = self.store.diagnosis_count(&investigation.id).await? > 0;
        let members = self.member_ids(&investigation.id).await?;
        if status.status == "completed" && members.len() > 1 {
            let diagnoses = self
                .store
                .diagnoses_for_investigation(&investigation.id)
                .await?;
            let missing: Vec<_> = members
                .iter()
                .filter(|id| !diagnoses.iter().any(|d| &d.group_id == *id))
                .cloned()
                .collect();
            return if missing.is_empty() {
                self.close(investigation, InvestigationStatusV1::Completed, None)
                    .await
            } else {
                self.close(
                    investigation,
                    InvestigationStatusV1::Failed,
                    Some(format!("partial_diagnosis: missing {}", missing.join(", "))),
                )
                .await
            };
        }
        match status.status.as_str() {
            "completed"
                if !recorded && !investigation_was_nudged(&self.store, investigation).await? =>
            {
                // It finished without recording anything. One nudge, ever.
                self.nudge(investigation).await
            }
            "completed" => {
                self.close(investigation, InvestigationStatusV1::Completed, None)
                    .await
            }
            "cancelled" => {
                self.close(
                    investigation,
                    InvestigationStatusV1::Cancelled,
                    status.error,
                )
                .await
            }
            "failed" => {
                self.close(investigation, InvestigationStatusV1::Failed, status.error)
                    .await
            }
            other => {
                tracing::warn!(
                    investigation_id = investigation.id,
                    status = other,
                    "harness::status reported a state this worker does not know"
                );
                Ok(Vec::new())
            }
        }
    }

    /// Ask once for the diagnosis the pass never wrote. The investigation
    /// stays running, now waiting on the nudge's own turn.
    async fn nudge(
        &self,
        investigation: &InvestigationSummaryV1,
    ) -> Result<Vec<Announcement>, SentinelError> {
        let config = self.config.read().await.clone();
        let held = self.harness.holds_to_a_folder().await;
        let root = config
            .repository_for_worker_id(investigation.repository_id.as_deref())
            .map(|repository| repository.path.as_str());
        let payload = send_request(
            &investigation.session_id,
            &format!(
                "You finished without recording anything. Record what you have now with \
                 `sentinel::diagnosis::record` for group `{}` — if the evidence did not settle \
                 it, use `confidence: \"low\"` and list what was missing in `missing_evidence`.",
                investigation.group_id
            ),
            &investigation.model,
            investigation.provider.as_deref(),
            &format!("{}:nudge", investigation.id),
            "Sentinel",
            json!({ "sentinel": true, "sentinel_investigation_id": investigation.id }),
            Reach {
                held,
                checkout: root,
                checks_repos: self.harness.checks_repos().await,
            },
        );
        match self.harness.send(payload).await {
            Ok(outcome) => {
                self.store
                    .update_investigation(
                        &investigation.id,
                        "nudged = 1, first_pass_turn_id = ?",
                        vec![json!(outcome.turn_id)],
                    )
                    .await?;
                Ok(Vec::new())
            }
            Err(error) => {
                // The nudge is a courtesy; failing it must not leave the
                // investigation running forever.
                tracing::warn!(investigation_id = investigation.id, %error, "the nudge failed");
                self.store
                    .update_investigation(&investigation.id, "nudged = 1", vec![])
                    .await?;
                self.close(investigation, InvestigationStatusV1::Completed, None)
                    .await
            }
        }
    }

    /// Write the final state, roll the group back if nothing was recorded,
    /// and collect the observed cost.
    async fn close(
        &self,
        investigation: &InvestigationSummaryV1,
        status: InvestigationStatusV1,
        error: Option<String>,
    ) -> Result<Vec<Announcement>, SentinelError> {
        let metrics = self.harness.metrics(&investigation.session_id).await;
        let members = self.member_ids(&investigation.id).await?;
        // A doorbell, the sweep and a cancel can race to close the same pass:
        // only the one that moves it out of running writes and announces.
        // One transaction, so a close that fails stays running with its groups
        // held, for the next doorbell, sweep or cancel to retry.
        let steps = self
            .store
            .db()
            .transaction(&[
                Statement::new(
                    "UPDATE sentinel_investigations SET status = ?, error = ?, finished_ms = ?, \
                     turns = ?, duration_ms = ?, cost_usd = ? WHERE id = ? AND status = ? \
                     RETURNING id",
                    vec![
                        json!(status.as_str()),
                        json!(error),
                        json!(ids::now_ms()),
                        json!(metrics.turns),
                        json!(metrics.duration_ms),
                        json!(metrics.cost_usd),
                        json!(investigation.id),
                        json!(InvestigationStatusV1::Running.as_str()),
                    ],
                ),
                Statement::new(
                    "UPDATE sentinel_investigation_members SET active = 0 \
                     WHERE investigation_id = ?",
                    vec![json!(investigation.id)],
                ),
            ])
            .await?;
        if !steps
            .first()
            .is_some_and(|step| step.affected_rows > 0 || !step.rows.is_empty())
        {
            return Ok(Vec::new());
        }

        if members.len() > 1 {
            return Ok(members
                .into_iter()
                .map(|group_id| {
                    Announcement::Investigation(InvestigationChangedEventV1 {
                        op: InvestigationChangedOpV1::Finished,
                        investigation_id: investigation.id.clone(),
                        group_id,
                        session_id: investigation.session_id.clone(),
                        status,
                        error: error.clone(),
                    })
                })
                .collect());
        }
        let recorded = self.store.diagnosis_count(&investigation.id).await? > 0;
        let mut events = Vec::new();
        if let Some(moved) = self
            .release_group(&investigation.group_id, recorded)
            .await?
        {
            events.push(Announcement::Group(moved));
        }
        events.push(Announcement::Investigation(InvestigationChangedEventV1 {
            op: InvestigationChangedOpV1::Finished,
            investigation_id: investigation.id.clone(),
            group_id: investigation.group_id.clone(),
            session_id: investigation.session_id.clone(),
            status,
            error: None,
        }));
        Ok(events)
    }

    /// Move the group to `investigating`, under compare-and-set. A group that
    /// cannot make that move — somebody resolved it a moment ago — keeps its
    /// state: the investigation still runs, it just does not relabel a
    /// decision somebody made.
    async fn mark_investigating(
        &self,
        group_id: &str,
    ) -> Result<Option<GroupStateResponseV1>, SentinelError> {
        for _ in 0..crate::store::CAS_ATTEMPTS {
            let Some(group) = self.store.group_by_id(group_id).await? else {
                return Ok(None);
            };
            let transition = match lifecycle::on_investigate(&group.state) {
                Ok(transition) => transition,
                Err(_) => return Ok(None),
            };
            if !transition.moved(group.state.status) {
                return Ok(None);
            }
            if self
                .apply_status(
                    group_id,
                    group.updated_ms,
                    group.state.status,
                    &transition,
                    true,
                )
                .await?
            {
                return Ok(Some(GroupStateResponseV1 {
                    group_id: group_id.to_string(),
                    status: transition.status,
                    reason: transition.reason,
                }));
            }
        }
        Ok(None)
    }

    /// The first pass ended: put the group back where it was, unless a
    /// diagnosis landed or somebody moved it meanwhile.
    async fn release_group(
        &self,
        group_id: &str,
        recorded: bool,
    ) -> Result<Option<GroupStateResponseV1>, SentinelError> {
        for _ in 0..crate::store::CAS_ATTEMPTS {
            let Some(group) = self.store.group_by_id(group_id).await? else {
                return Ok(None);
            };
            let transition = lifecycle::on_first_pass_end(&group.state, recorded);
            if !transition.moved(group.state.status) {
                return Ok(None);
            }
            if self
                .apply_status(
                    group_id,
                    group.updated_ms,
                    group.state.status,
                    &transition,
                    false,
                )
                .await?
            {
                return Ok(Some(GroupStateResponseV1 {
                    group_id: group_id.to_string(),
                    status: transition.status,
                    reason: transition.reason,
                }));
            }
        }
        Ok(None)
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_status(
        &self,
        group_id: &str,
        seen_updated_ms: i64,
        from: GroupStatusV1,
        transition: &crate::Transition,
        remember_previous: bool,
    ) -> Result<bool, SentinelError> {
        let set_sql = if remember_previous {
            "status = ?, previous_status = status, updated_ms = ?"
        } else {
            "status = ?, updated_ms = ?"
        };
        let now = ids::now_ms();
        let held = crate::store::Held {
            group_id,
            updated_ms: seen_updated_ms,
        };
        let mut moved = vec![json!(transition.status.as_str()), json!(held.next_ms(now))];
        moved.extend(held.params());
        let results = self
            .store
            .db()
            .transaction(&[
                held.take(),
                held.transition(from, transition, crate::store::Actor::Investigation, now),
                Statement::new(
                    format!("UPDATE sentinel_groups SET {set_sql} WHERE id = ? AND updated_ms = ?"),
                    moved,
                ),
            ])
            .await?;
        Ok(crate::store::Held::is_held(&results))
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

    /// The occurrence to investigate: the one asked for, or the most recent
    /// that still has its evidence. Without evidence there is nothing to
    /// investigate from, so this refuses rather than opening an empty session.
    async fn occurrence_with_evidence(
        &self,
        group_id: &str,
        occurrence_id: Option<&str>,
    ) -> Result<NamedRow, SentinelError> {
        let row = match occurrence_id {
            Some(id) => self
                .store
                .db()
                .query(
                    "SELECT * FROM sentinel_occurrences WHERE id = ? AND group_id = ?",
                    vec![json!(id), json!(group_id)],
                )
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| {
                    SentinelError::NotFound(format!("occurrence {id} in group {group_id}"))
                })?,
            None => self
                .store
                .db()
                .query(
                    "SELECT * FROM sentinel_occurrences WHERE group_id = ? AND evidence IS NOT NULL \
                     ORDER BY at_ms DESC LIMIT 1",
                    vec![json!(group_id)],
                )
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| {
                    SentinelError::NoEvidence(format!(
                        "no occurrence of {group_id} still has its evidence"
                    ))
                })?,
        };
        if text(&row, "evidence").is_none() {
            return Err(SentinelError::NoEvidence(format!(
                "the evidence of occurrence {} was pruned",
                text(&row, "id").unwrap_or_default()
            )));
        }
        Ok(row)
    }

    async fn message_context(
        &self,
        group: &NamedRow,
        occurrence: &NamedRow,
        repository: Option<crate::RepositoryConfigV1>,
        checkout_ref: Option<String>,
        hypothesis: Option<String>,
        reads_code: bool,
    ) -> Result<MessageContext, SentinelError> {
        let group_id = text(group, "id").unwrap_or_default();
        let occurrence_id = text(occurrence, "id").unwrap_or_default();
        let sessions_affected = self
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
            .unwrap_or(0)
            .max(0) as u64;
        let previous = self
            .store
            .db()
            .query(
                "SELECT at_ms, worker_version, message FROM sentinel_occurrences \
                 WHERE group_id = ? AND id != ? ORDER BY at_ms DESC LIMIT 3",
                vec![json!(group_id), json!(occurrence_id)],
            )
            .await?
            .iter()
            .map(|row| PreviousOccurrence {
                at_ms: number(row, "at_ms").unwrap_or_default(),
                worker_version: text(row, "worker_version"),
                message: text(row, "message").unwrap_or_default(),
            })
            .collect();

        Ok(MessageContext {
            group_id,
            title: text(group, "title").unwrap_or_default(),
            fingerprint: text(group, "fingerprint").unwrap_or_default(),
            service_name: text(group, "service_name").unwrap_or_default(),
            function_id: text(group, "function_id"),
            status: crate::service::status_of(text(group, "status").as_deref()),
            occurrence_count: number(group, "occurrence_count").unwrap_or_default().max(0) as u64,
            sessions_affected,
            first_seen_ms: number(group, "first_seen_ms").unwrap_or_default(),
            last_seen_ms: number(group, "last_seen_ms").unwrap_or_default(),
            message_sample: text(group, "message_sample").unwrap_or_default(),
            occurrence_at_ms: number(occurrence, "at_ms").unwrap_or_default(),
            worker_version: text(occurrence, "worker_version"),
            occurrence_id,
            checkout_ref,
            repository,
            reads_code,
            evidence: text(occurrence, "evidence")
                .and_then(|json| serde_json::from_str(&json).ok()),
            previous,
            hypothesis,
        })
    }
}

/// Whether the single nudge has already been spent.
async fn investigation_was_nudged<D: Db>(
    store: &Store<D>,
    investigation: &InvestigationSummaryV1,
) -> Result<bool, SentinelError> {
    Ok(store
        .db()
        .query(
            "SELECT nudged FROM sentinel_investigations WHERE id = ?",
            vec![json!(investigation.id)],
        )
        .await?
        .first()
        .and_then(|row| row.get("nudged"))
        .map(|value| value.as_i64().unwrap_or(0) != 0 || value.as_bool().unwrap_or(false))
        .unwrap_or(false))
}

/// What the turn may reach, as the workers it goes through answered.
#[derive(Clone, Copy, Default)]
struct Reach<'a> {
    /// The harness holds the session to its folder and to its functions.
    held: bool,
    /// The checkout of the worker that failed.
    checkout: Option<&'a str>,
    /// The github worker refuses a repository that names a host.
    checks_repos: bool,
}

/// The `harness::send` payload for one turn.
///
/// There is deliberately no `options.output`: a structured-output turn makes
/// *every* assistant message JSON, so the person watching would get JSON back
/// when they typed. The structure lives in the function the agent calls.
///
/// `checkout` is the one folder the agent may read. The session is `held` to
/// it, and to these functions, by `fs_scope.boundary`: on its own, `root` is
/// only where relative paths start, and a message typed in the session would
/// bring back every function. That holds with no checkout too. Without either
/// there are no `coder::*` functions at all.
///
/// `held_to_reads` is how the ADE knows to say, beside the composer, that the
/// chat only reads. It names the session: a fork copies the metadata, and is
/// a new chat that nothing holds.
#[allow(clippy::too_many_arguments)]
fn send_request(
    session_id: &str,
    message: &str,
    model: &str,
    provider: Option<&str>,
    idempotency_key: &str,
    title: &str,
    mut metadata: Value,
    reach: Reach<'_>,
) -> Value {
    let held = reach.held;
    let checkout = reach.checkout.filter(|_| held);
    let mut options = json!({});
    if held {
        metadata["held_to_reads"] = json!(session_id);
        options["fs_scope"] = json!({ "boundary": "workspace" });
    }
    if let Some(root) = checkout {
        options["fs_scope"]["root"] = json!(root);
    }
    json!({
        "session_id": session_id,
        "message": message,
        "model": model,
        "provider": provider,
        "idempotency_key": idempotency_key,
        "session": {
            "title": title,
            "kind": "automation",
            "metadata": metadata,
        },
        "options": {
            "system_prompt": message::SYSTEM_PROMPT,
            "system_prompt_strategy": "override",
            "functions": {
                "allow": crate::functions::investigation_allow(checkout.is_some(), reach.checks_repos),
                "deny": crate::functions::INVESTIGATION_DENY,
                "expose": "agent_call",
            },
            "metadata": options,
        },
    })
}

/// The rows of a `router::models::list` answer that can be addressed, by name.
fn offered_models(listing: &Value) -> Vec<InvestigationModelV1> {
    let word = |row: &Value, key: &str| {
        let word = row[key].as_str()?.trim();
        (!word.is_empty()).then(|| word.to_string())
    };
    let rows = listing["models"].as_array().into_iter().flatten();
    let mut models: Vec<_> = rows
        .filter_map(|row| {
            let model = word(row, "id")?;
            Some(InvestigationModelV1 {
                provider: word(row, "provider")?,
                name: word(row, "display_name").unwrap_or_else(|| model.clone()),
                model,
            })
        })
        .collect();
    models.sort_by(|a, b| (&a.name, &a.provider).cmp(&(&b.name, &b.provider)));
    models
}

fn text(row: &NamedRow, column: &str) -> Option<String> {
    row.get(column)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_is_never_asked_for_structured_output() {
        let payload = send_request(
            "sentinel-inv-x",
            "body",
            "anthropic::claude-sonnet-5",
            Some("anthropic"),
            "inv:analysis",
            "Sentinel: boom",
            json!({}),
            Reach {
                held: true,
                checkout: Some("/repo"),
                checks_repos: false,
            },
        );
        assert!(
            payload["options"].get("output").is_none(),
            "a structured-output turn would make every reply JSON, including to the person \
             watching: {payload}"
        );
        assert_eq!(payload["session"]["kind"], "automation");
        assert_eq!(
            payload["options"]["metadata"]["fs_scope"],
            json!({ "root": "/repo", "boundary": "workspace" }),
            "the root alone is where relative paths start, not a limit"
        );
        assert!(allowed(&payload).contains(&"coder::read-file"));
        assert_eq!(payload["options"]["functions"]["expose"], "agent_call");
    }

    #[test]
    fn a_turn_without_a_checkout_or_a_hold_reads_no_code() {
        let turn = |held, checkout, checks_repos| {
            send_request(
                "sentinel-inv-x",
                "body",
                "m",
                None,
                "inv:analysis",
                "Sentinel",
                json!({}),
                Reach {
                    held,
                    checkout,
                    checks_repos,
                },
            )
        };
        for (payload, scope) in [
            (
                turn(true, None, false),
                json!({ "fs_scope": { "boundary": "workspace" } }),
            ),
            (turn(false, Some("/repo"), true), json!({})),
            (turn(false, None, false), json!({})),
        ] {
            assert_eq!(payload["options"]["metadata"], scope);
            assert!(
                allowed(&payload)
                    .iter()
                    .all(|id| !id.starts_with("coder::"))
            );
        }
    }

    fn allowed(payload: &Value) -> Vec<&str> {
        payload["options"]["functions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect()
    }

    #[test]
    fn a_turn_in_flight_is_not_finished() {
        for status in ["running", "awaiting_functions"] {
            assert!(
                TurnStatus {
                    status: status.into(),
                    ..TurnStatus::default()
                }
                .in_flight()
            );
        }
        assert!(
            TurnStatus {
                status: "completed".into(),
                observing: true,
                ..TurnStatus::default()
            }
            .in_flight()
        );
        assert!(
            !TurnStatus {
                status: "completed".into(),
                ..TurnStatus::default()
            }
            .in_flight()
        );
    }
}
