//! The private form in a conversation (`secrets::form::ask`): the agent asks
//! a person for a key, a password or an address, the app draws the form, and
//! what is typed goes to the `secrets` worker and to the one worker that
//! needs it. The harness holds the card, never the value:
//!
//! - [`open`] runs in the turn loop, beside `harness::ask`: it says which
//!   conversation asks (an agent cannot), opens the form in `secrets` and an
//!   ask entry that carries the form's id and title. The turn ends on it.
//! - [`settle`] closes the entry once `secrets` says what became of the form,
//!   and tells the agent in a notification: a state, the `secret://NAME`,
//!   which fields are there. It follows `secrets::form::on-changed`, and
//!   [`reconcile`]s at boot, when a worker comes or goes, and each minute.
//! - [`clean`] and its like have `secrets` cut every private value out of
//!   what a worker says, before it is stored or read ([`scrub`]).
//! - [`opened`] keeps which conversation's agent opened another one: they count
//!   as one, and so does all that a schedule or a script opens ([`lists`]).
//! - While `secrets` does not answer, [`away`] says so to who has to know.
//! - [`forget`] tells `secrets` that a conversation was deleted.

mod away;
mod lists;
mod scrub;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

use futures_util::future::BoxFuture;
use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub(crate) use away::SCOPE as AWAY_SCOPE;
pub(crate) use lists::{NOBODY, SCOPE as LISTS_SCOPE};
pub(crate) use scrub::{
    Held, checked_message, clean, clean_call, clean_entry, clean_message, clean_outcome,
    clean_text, clean_value, for_the_log, may_be_kept,
};
pub use scrub::{Known, Reader};

use crate::ask::{AskAbout, AskClass, AskOption, AskQuestion, AskRequest, CardObjects};
use crate::ask_store::{Entry, Outcome};
use crate::call::ResultData;
use crate::clients::engine::FunctionDescriptor;
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::locks::SessionLocks;
use crate::observed::Delivered;
use crate::observers::{Kept, OWNER_UNAVAILABLE, Pending};
use crate::policy::CompiledPolicy;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

pub const ASK_ID: &str = "secrets::form::ask";
pub const READERS_ID: &str = "secrets::form::readers";
const GET_ID: &str = "secrets::form::get";
const LIST_ID: &str = "secrets::form::list";
const NOT_NOW_ID: &str = "secrets::form::not-now";
const FORGET_ID: &str = "secrets::form::forget";
const SCRUB_ID: &str = "secrets::form::scrub";
const ON_CHANGED_FN: &str = "secrets::form::on-changed";
/// How long `secrets`, or the engine, may take to say that it is there.
const THERE_IN_MS: u64 = 2_000;
/// How often this harness looks whether its connection is over, in its own memory.
/// The SDK (iii-sdk 0.27.0) waits two seconds before it connects again, so it sees
/// each time. Nothing says so outside of it: look at `ConnTimings::retry_delay` in
/// its `iii.rs` whenever its version changes.
const CONNECTION_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
/// The observer target of [`ON_CHANGED_FN`].
pub const ON_FORM_ID: &str = "harness::private-form::on-changed";
/// An entry's `deliver_to`: its answer comes back here.
pub const DELIVER_TO: &str = "harness::private-form";
/// The one option of the entry's question, for an app that does not draw
/// the form.
pub const NOT_NOW: &str = "Not now";

/// Workers that are known to give an agent no way to run a command on this
/// computer. A list of the ones that do would always miss one: a sandbox, a
/// terminal's new window, a worker added from a file, a file that something
/// runs later. So any other worker counts as one that may.
const RUN_NOTHING: [&str; 6] = ["harness", "secrets", "session", "router", "context", "web"];

const NO_PERSON: &str = "A private form needs a person to fill it and none is attached to this \
     turn (sub-agent or structured-output turn); report blocked and say what is missing. Never \
     ask for the value in text.";
const ONE_PER_STEP: &str = "only one question or private form per step; put all the fields of one \
     worker in one form, and ask for the rest after this one is answered";
const NO_SECRETS: &str = "Private forms need the `secrets` worker, and this engine has none. Ask \
     the person to add it in Workers. Never ask for the value in the conversation.";
/// What a call that is not a turn of this harness hears.
const NOT_HERE: &str = "A private form can only be asked from a turn of iii's own harness. Tell \
     the person to open Settings, Private, and add it there: then use `secret://NAME`. Never ask \
     for the value in the conversation.";
const WAITING: &str = "The person sees the private form now and your turn ends on it. What they \
     type goes to its worker and stays out of this conversation. A `[notification] private form` \
     message tells you when they answer: `filled` with the `ref` to write wherever that worker \
     takes the value, `refused`, `not_now` or `lapsed`. Nothing comes until then. If they write \
     that they see no form, their iii app is too old to draw it: ask them to update it. Do not ask \
     for the value in text.";

/// What the harness remembers of private forms, in memory only.
#[derive(Default, Clone)]
pub struct Forms {
    /// One settlement of a form at a time.
    settling: SessionLocks,
    inner: Arc<Mutex<Inner>>,
    /// The observer of [`ON_CHANGED_FN`]: by its state the engine says whether
    /// `secrets` is there.
    watches: Arc<OnceLock<Kept>>,
}

#[derive(Default)]
struct Inner {
    /// The rounds of [`run`] began.
    started: bool,
    /// The forms that wait for a person: form id to its conversation.
    waiting: BTreeMap<String, String>,
    /// The conversations a person filled a form in; `None` until it was read.
    filled: Option<BTreeSet<String>>,
    known: Known,
    output_generation: u64,
    saw_secrets: bool,
    watching_since: Option<tokio::time::Instant>,
    /// Until when nobody waits for `secrets`, which did not answer.
    silent_until: Option<std::time::Instant>,
    /// By the conversation a person is in, and who reads there: the answers
    /// that had a key in them.
    shown: BTreeMap<(String, scrub::Counted), scrub::Shown>,
    /// By the conversation a person is in, as far as it was read: whether
    /// lists are held back there, and whose agent opened it.
    lists: BTreeMap<String, lists::Known>,
    away: away::State,
}

impl Forms {
    pub(crate) fn output_generation(&self) -> Option<u64> {
        let active = self.watches.get().is_some_and(Kept::active);
        let never = self.never_here();
        self.with(|inner| {
            let absent = never
                && !inner.saw_secrets
                && inner
                    .watching_since
                    .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(60));
            (absent || (active && matches!(inner.known, Known::None { .. })))
                .then_some(inner.output_generation)
        })
    }

    fn with<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        change(&mut self.inner.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// What the engine last said of the observer that waits for `secrets`.
    /// `None`: it does not wait.
    fn waits(&self) -> Option<Pending> {
        self.watches.get().and_then(Kept::pending)
    }

    /// The engine said that nobody hosts what is observed, and has not said
    /// anything else of it since. It says that on the connection that the workers'
    /// answers come by. The first time it is that `secrets` took the observer in,
    /// for which `secrets` waits before it registers what gives a value out; after
    /// that, already that it registered the event.
    /// That holds for one connection ([`watch_the_connection`]).
    fn never_here(&self) -> bool {
        let waits = self.waits();
        waits.is_some()
            && self
                .with(|inner| matches!(inner.known, Known::Never { said } if Some(said) == waits))
    }

    /// The engine said something of it: whoever believed that it never was there
    /// asks again, and the log has no errors of workers in it until somebody did.
    fn came(&self) {
        self.with(|inner| {
            if matches!(inner.known, Known::Never { .. }) {
                inner.know(Known::Unsure);
            }
        });
    }
}

/// `secrets` answered an error, or did not answer.
#[derive(Debug)]
enum Failed {
    /// No such function on this engine: it said so.
    Absent,
    Refused {
        code: String,
        message: String,
    },
    Unreachable(String),
    /// It did not answer in time.
    Late,
}

impl From<Failed> for HarnessError {
    fn from(failed: Failed) -> Self {
        HarnessError::Dependency(match failed {
            Failed::Absent => NO_SECRETS.into(),
            Failed::Refused { code, message } => format!("secrets: {code}: {message}"),
            Failed::Unreachable(error) => format!("secrets: {error}"),
            Failed::Late => "secrets: it did not answer in time".into(),
        })
    }
}

async fn call(deps: &Deps, function_id: &str, payload: Value) -> Result<Value, Failed> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    call_within(deps, function_id, payload, timeout_ms).await
}

/// `Failed::Absent` is the engine's own word, asked for that one function. The
/// list this harness keeps of them is read again some time after a change,
/// seconds on an engine with many, and until then it has no `secrets` that came
/// back: what a worker says would go on for a worker that would have cut it.
async fn call_within(
    deps: &Deps,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Failed> {
    let listed = !deps.function_known_absent(function_id).await;
    if !listed {
        if deps.private_forms.never_here() {
            return Err(Failed::Absent);
        }
        is_there(deps, function_id).await?;
    }
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await;
    let gone = || Failed::Unreachable("it was gone when it was asked".into());
    match answer {
        Ok(answer) => Ok(answer),
        Err(Error::Remote { code, .. })
            if code.eq_ignore_ascii_case("not_found") || code == "function_not_found" =>
        {
            // It said that it is there: whatever this is, nobody answered.
            if listed {
                is_there(deps, function_id).await?;
            }
            Err(gone())
        }
        Err(Error::Timeout) => Err(Failed::Late),
        Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("timeout") => {
            Err(Failed::Late)
        }
        Err(Error::Remote { code, message, .. }) => Err(Failed::Refused { code, message }),
        Err(other) => Err(Failed::Unreachable(other.to_string())),
    }
}

/// An error: it is not there, or the engine did not say.
async fn is_there(deps: &Deps, function_id: &str) -> Result<(), Failed> {
    let engine = crate::clients::EngineClient::new(deps.iii.clone(), THERE_IN_MS);
    let namespace = crate::clients::engine::own_namespace();
    let asked = engine.has_function(&namespace, function_id, THERE_IN_MS);
    match crate::trace_tags::run_hidden("private values", asked).await {
        Some(true) => Ok(()),
        Some(false) => Err(Failed::Absent),
        None => Err(Failed::Late),
    }
}

/// Whether the engine says that nobody hosts what the observer waits for. It is
/// asked because its first answer to an observer never says why that waits.
async fn no_host(deps: &Deps) -> bool {
    let Some(id) = deps.private_forms.watches.get().and_then(Kept::id) else {
        return false;
    };
    let asked = deps.iii.call(iii_sdk::protocol::CallRequest {
        function_id: "engine::observers::get".into(),
        payload: json!({ "id": id }),
        action: None,
        timeout_ms: Some(THERE_IN_MS),
    });
    let observer = crate::trace_tags::run_hidden("private values", asked).await;
    observer.is_ok_and(|observer| observer["reason"]["code"] == OWNER_UNAVAILABLE)
}

/// What `secrets::form::get` says that the harness acts on.
#[derive(Debug, Clone, Deserialize)]
struct Form {
    form_id: String,
    #[serde(default)]
    session_id: Option<String>,
    title: String,
    #[serde(rename = "for")]
    reader: String,
    name: String,
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    fields: Vec<FormField>,
    state: String,
    #[serde(default)]
    kept: bool,
    #[serde(default)]
    checked: bool,
    #[serde(default)]
    told: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct FormField {
    id: String,
}

impl Form {
    fn waits(&self) -> bool {
        self.state == "waiting"
    }

    /// What the ask entry carries: which form, never what is in it.
    fn card(&self) -> Map<String, Value> {
        let card = json!({
            "v": 1,
            "form_id": self.form_id,
            "title": self.title,
            "for": self.reader,
            "name": self.name,
            "state": self.state,
        });
        match card {
            Value::Object(card) => card,
            _ => Map::new(),
        }
    }

    /// What the agent is told of a form that is settled.
    fn outcome(&self) -> Value {
        let mut outcome = json!({
            "form_id": self.form_id,
            "state": self.state,
            "told": self.told,
            "for": self.reader,
        });
        if self.state == "filled" {
            outcome["ref"] = json!(self.reference);
            outcome["fields"] = self.fields.iter().map(|field| json!(field.id)).collect();
            outcome["checked"] = json!(self.checked);
        }
        outcome
    }
}

async fn get(deps: &Deps, form_id: &str) -> Result<Option<Form>, Failed> {
    let form = call(deps, GET_ID, json!({ "form_id": form_id })).await?;
    serde_json::from_value(form).map_err(|error| Failed::Unreachable(error.to_string()))
}

/// Whether an agent with this policy may be able to run commands on this
/// computer, by itself or through an agent of another harness, or one of another
/// chat that it writes to. `true` when nobody can tell.
pub(crate) fn runs_commands(functions: &FunctionsSnapshot, policy: &CompiledPolicy) -> bool {
    let may = |function: &FunctionDescriptor| {
        let worker = function.function_id.split("::").next().unwrap_or_default();
        !RUN_NOTHING.contains(&worker)
    };
    let every = &functions.functions;
    let harnesses = (functions.internal_ids.iter())
        .any(|id| id.ends_with(crate::functions::harnesses::TURN_SUFFIX));
    every
        .iter()
        .any(|it| may(it) && policy.offers_in(&it.namespace, &it.function_id))
        || (harnesses && policy.offers(crate::functions::SPAWN_ID))
        // The other chat's agent goes by a policy of its own.
        || ((harnesses || every.iter().any(may)) && policy.offers(crate::tell::TELL_ID))
}

/// Whether this turn may show a form now. Shares the step's one question
/// with `harness::ask`: `ask_seen_step` is set whatever the answer.
pub(crate) fn gate(record: &mut TurnRecord, has_output_contract: bool) -> Result<(), &'static str> {
    let seen = record.ask_seen_step.replace(record.step);
    if record.depth > 0 || has_output_contract {
        Err(NO_PERSON)
    } else if seen == Some(record.step) {
        Err(ONE_PER_STEP)
    } else {
        Ok(())
    }
}

/// Open the form the agent asks for. The result says whether it is shown
/// ([`is_shown`]); a refusal of `secrets` goes back to the model, which can
/// correct its call.
pub(crate) async fn open(
    deps: &Deps,
    record: &TurnRecord,
    args: &Value,
    commands: bool,
) -> Result<ResultData, HarnessError> {
    let mut payload = args.clone();
    let Some(fields) = payload.as_object_mut() else {
        return Ok(crate::ask::refused(
            "secrets::form::ask takes an object: { title, why, for, name, fields? }",
        ));
    };
    fields.remove("_caller_worker_id");
    fields.insert("session_id".into(), json!(record.session_id));
    // Without it, a worker that came meanwhile is only told by its name.
    let created_at = deps.session().await.created_at(&record.session_id).await?;
    fields.insert("session_created_at_ms".into(), json!(created_at));
    fields.insert("commands".into(), json!(commands));
    let form = match call(deps, ASK_ID, payload).await {
        Ok(asked) => get(deps, asked["form_id"].as_str().unwrap_or_default()).await,
        Err(failed) => Err(failed),
    };
    let form = match form {
        Ok(Some(form)) => form,
        Ok(None) => return Err(HarnessError::Dependency("secrets: the form is gone".into())),
        Err(Failed::Absent) => return Ok(crate::ask::refused(NO_SECRETS)),
        Err(Failed::Refused { code, message }) => {
            return Ok(crate::call::invocation_error_result(Some(code), message));
        }
        Err(failed) => return Err(failed.into()),
    };
    crate::ask_store::accept_card(
        deps,
        &record.session_id,
        &record.turn_id,
        &form.form_id,
        &question(&form),
        &CardObjects {
            form: Some(form.card()),
            ..CardObjects::default()
        },
        Some(DELIVER_TO.into()),
    )
    .await?;
    deps.private_forms.with(|inner| {
        inner
            .waiting
            .insert(form.form_id.clone(), record.session_id.clone())
    });
    Ok(ResultData {
        content: vec![ContentBlock::text(WAITING)],
        is_error: false,
        details: json!({
            "status": crate::ask::AskStatus::AwaitingAnswer,
            "question_id": form.form_id,
            "session_id": record.session_id,
            "turn_id": record.turn_id,
            "form": form.card(),
        }),
    })
}

/// Whether [`open`] put the form in front of the person.
pub(crate) fn is_shown(result: &ResultData) -> bool {
    !result.is_error && result.details["status"] == "awaiting_answer"
}

/// The entry as an app that does not draw the form shows it.
fn question(form: &Form) -> AskRequest {
    AskRequest {
        questions: vec![AskQuestion {
            header: "Private".into(),
            question: format!(
                "{}: update this app to fill in the private form?\nIt asks for something that \
                 does not belong in a conversation, so do not write it here.",
                form.title
            ),
            multi_select: false,
            options: vec![AskOption {
                label: NOT_NOW.into(),
                description: Some("The agent goes on without it".into()),
                recommended: false,
            }],
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::Security,
            ..AskAbout::default()
        },
        expires_in_min: None,
        on_expiry: Default::default(),
    }
}

/// A call of `secrets::form::ask` that is no turn's: refused here, because
/// dispatched it would carry this harness's name.
pub(crate) fn not_here() -> ResultData {
    crate::call::invocation_error_result(Some("NOT_HERE".into()), NOT_HERE.into())
}

/// The person's "Not now" from an app that does not draw the form, or a
/// dismissal.
pub(crate) async fn put_off(deps: &Deps, entry: &Entry) -> Result<Entry, HarnessError> {
    // Filled, put off or forgotten meanwhile: what it became is told.
    close(deps, &entry.question_id, false).await?;
    settled(deps, entry).await
}

/// The conversation takes the form back. Its own agent asks for this with
/// the session's lock held, so nothing here may wait for that lock: a form
/// that was answered meanwhile is left to the next [`reconcile`].
pub(crate) async fn take_back(deps: &Deps, entry: &Entry) -> Result<Entry, HarnessError> {
    if !close(deps, &entry.question_id, true).await? {
        deps.kicks.private_forms.notify_one();
        return Err(HarnessError::InvalidRequest(
            "the person answered this form already; what it became is on its way".into(),
        ));
    }
    settled(deps, entry).await
}

/// Whether the form waited until now.
async fn close(deps: &Deps, form_id: &str, withdrawn: bool) -> Result<bool, HarnessError> {
    let payload = json!({ "form_id": form_id, "withdrawn": withdrawn });
    match call(deps, NOT_NOW_ID, payload).await {
        Ok(_) => Ok(true),
        Err(Failed::Refused { code, .. })
            if matches!(code.as_str(), "FORM_CLOSED" | "FORM_NOT_FOUND") =>
        {
            Ok(false)
        }
        Err(failed) => Err(failed.into()),
    }
}

async fn settled(deps: &Deps, entry: &Entry) -> Result<Entry, HarnessError> {
    settle(deps, &entry.session_id, &entry.question_id)
        .await?
        .ok_or_else(|| HarnessError::Dependency("secrets: the form still waits".into()))
}

/// Close the entry of a form that no longer waits, and tell its agent. None
/// while it waits. Running it again changes nothing: the message has the
/// form's own id. Takes the session's lock when there is something to tell.
///
/// Its type is erased: a message can start a turn, and a turn that ends takes
/// cards back, forms among them.
pub(crate) fn settle<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    form_id: &'a str,
) -> BoxFuture<'a, Result<Option<Entry>, HarnessError>> {
    Box::pin(settle_now(deps, session_id, form_id))
}

async fn settle_now(
    deps: &Deps,
    session_id: &str,
    form_id: &str,
) -> Result<Option<Entry>, HarnessError> {
    let _one = deps.private_forms.settling.guard(form_id).await;
    let Some(entry) = crate::ask_store::find(deps, session_id, form_id).await? else {
        deps.private_forms
            .with(|inner| inner.waiting.remove(form_id));
        return Ok(None);
    };
    let left = !entry.is_open() && entry.state != crate::ask_store::AskState::Answering;
    if left {
        deps.private_forms
            .with(|inner| inner.waiting.remove(form_id));
        if !entry.card.form.as_ref().is_some_and(left_for_later) {
            return Ok(Some(entry));
        }
    }
    let form = get(deps, form_id).await?;
    if form.as_ref().is_some_and(Form::waits) {
        return Ok(None);
    }
    // The agent was told that it was put off. It is told once more only when
    // the person came back to it.
    if left && !form.as_ref().is_some_and(|form| form.state == "filled") {
        return Ok(Some(entry));
    }
    let (state, outcome) = match &form {
        Some(form) if form.session_id.as_deref().is_none_or(|id| id == session_id) => {
            (form.state.clone(), Some(form.outcome()))
        }
        // `secrets` lost it, with its folder: nothing is kept of it.
        _ => (
            "gone".to_owned(),
            Some(json!({
                "form_id": form_id,
                "state": "gone",
                "told": "The form is gone, and nothing was saved. Ask again if you still need it.",
            })),
        ),
    };
    if state == "filled" {
        // Before the agent can use the reference.
        scrub::filled(deps, session_id);
    }
    // One the conversation took back tells nobody.
    let mut delivered = true;
    if state != "withdrawn"
        && let Some(outcome) = &outcome
    {
        let id = format!("e_form_{form_id}{}", if left { "_later" } else { "" });
        delivered = tell(deps, session_id, &id, outcome).await?;
    }
    let closed = crate::ask_store::close_form(deps, &entry, &state, outcome_of(&state), delivered);
    let closed = Box::pin(closed).await?;
    deps.private_forms
        .with(|inner| inner.waiting.remove(form_id));
    Ok(Some(closed))
}

/// A card that is closed and whose form the person can still fill.
fn left_for_later(card: &Map<String, Value>) -> bool {
    matches!(
        card.get("state").and_then(Value::as_str),
        Some("not_now" | "refused")
    )
}

fn outcome_of(state: &str) -> Outcome {
    match state {
        "filled" => Outcome::Answered,
        "refused" | "not_now" => Outcome::Dismissed,
        _ => Outcome::Withdrawn,
    }
}

/// The notification that wakes the agent. `false`: the conversation is gone.
async fn tell(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    outcome: &Value,
) -> Result<bool, HarnessError> {
    let session = deps.session().await;
    if !session.exists(session_id).await? {
        return Ok(false);
    }
    let message = AgentMessage::user_text(format!("[notification] private form: {outcome}"));
    let origin = json!({
        "notification": true,
        "private_form": { "form_id": outcome["form_id"], "state": outcome["state"] },
    });
    let sent = Box::pin(crate::functions::send::inject(
        deps,
        session_id,
        message,
        Some(entry_id),
        Some(&origin),
    ))
    .await;
    match sent {
        Ok(_) => Ok(true),
        // A conversation nobody can write in any more.
        Err(HarnessError::InvalidRequest(_)) => Ok(false),
        Err(_) if !session.exists(session_id).await? => Ok(false),
        Err(error) => Err(error),
    }
}

/// Settle every form that waits, read the conversations that have a filled
/// one, and tell `secrets` of conversations deleted while it was away.
pub async fn reconcile(deps: &Deps) {
    scrub::probe(deps).await;
    if deps.private_forms.with(|inner| inner.filled.is_none())
        && let Err(error) = read_entries(deps).await
    {
        tracing::warn!(%error, "private forms: the open ones could not be read; trying again later");
        return;
    }
    let waiting = deps.private_forms.with(|inner| inner.waiting.clone());
    for (form_id, session_id) in waiting {
        if let Err(error) = settle(deps, &session_id, &form_id).await {
            tracing::debug!(%form_id, %error, "private forms: not settled yet");
        }
    }
    sweep(deps).await;
}

/// The forms the ask entries tell of.
async fn read_entries(deps: &Deps) -> Result<(), HarnessError> {
    let entries = crate::ask_store::all(deps).await?;
    let mut waiting = BTreeMap::new();
    let mut filled = BTreeSet::new();
    for entry in entries {
        let Some(form) = &entry.card.form else {
            continue;
        };
        if form.get("state").and_then(Value::as_str) == Some("filled") {
            filled.insert(entry.session_id);
        } else if entry.is_open() || entry.state == crate::ask_store::AskState::Answering {
            waiting.insert(entry.question_id, entry.session_id);
        }
    }
    deps.private_forms.with(|inner| {
        inner.waiting.extend(waiting);
        inner.filled.get_or_insert_default().extend(filled);
    });
    Ok(())
}

/// Conversations that were deleted and that `secrets` still keeps something
/// for: it was away, or this harness stopped before it could say.
async fn sweep(deps: &Deps) {
    if deps.private_forms.with(|inner| inner.known.none()) {
        return;
    }
    let Ok(listed) = call(deps, LIST_ID, json!({ "all": true })).await else {
        return;
    };
    let sessions: BTreeSet<String> = listed["forms"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|form| serde_json::from_value::<Form>(form.clone()).ok())
        .filter(|form| form.kept || form.waits())
        .filter_map(|form| form.session_id)
        .collect();
    let session = deps.session().await;
    for session_id in sessions {
        if matches!(session.exists(&session_id).await, Ok(false)) {
            forget(deps, &session_id).await;
        }
    }
}

/// A conversation was deleted: what was to stay as long as it did is erased.
/// One that cannot be said now is said by a later [`sweep`].
pub(crate) async fn forget(deps: &Deps, session_id: &str) {
    match call(deps, FORGET_ID, json!({ "session_ids": [session_id] })).await {
        Ok(_) | Err(Failed::Absent) => {}
        Err(failed) => {
            let error = HarnessError::from(failed);
            tracing::warn!(%session_id, %error, "a deleted conversation's private values are not erased yet");
        }
    }
    deps.private_forms.with(|inner| {
        inner.waiting.retain(|_, session| session != session_id);
        if let Some(filled) = &mut inner.filled {
            filled.remove(session_id);
        }
    });
    match lists::forget(deps, session_id).await {
        Ok(over) => deps.private_forms.with(|inner| {
            for id in over {
                inner.forget_shown(&id);
            }
        }),
        Err(error) => {
            tracing::warn!(%session_id, %error, "that lists were held back in a deleted conversation is still kept");
        }
    }
}

/// The agent of `by` opened `session_id`, or [`NOBODY`] that can be named,
/// before its first turn runs.
pub(crate) fn opened<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    by: &'a str,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(lists::opened(deps, session_id, by))
}

/// Reconcile once now, then on every engine worker change and at least once
/// a minute.
async fn run(deps: Arc<Deps>) {
    deps.private_forms.with(|inner| inner.started = true);
    loop {
        reconcile(&deps).await;
        crate::needs_you::approvals::next_round(&deps.kicks.private_forms).await;
    }
}

/// Before the first turn can run: observe `secrets::form::on-changed` with
/// [`ON_FORM_ID`], and ask whether `secrets` is there, so that no
/// conversation has to. An engine that takes longer than [`THERE_IN_MS`] to
/// say holds nothing up: until it does each message asks for itself.
///
/// The event is a nudge: what became of the form is read from `secrets`.
pub async fn at_start(deps: &Arc<Deps>) {
    deps.private_forms
        .with(|inner| inner.watching_since = Some(tokio::time::Instant::now()));
    let target = deps.clone();
    deps.iii.register_function(
        ON_FORM_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target.clone();
            async move {
                scrub::changed(
                    &deps,
                    delivered
                        .output
                        .as_ref()
                        .is_some_and(|event| event["kept"] == true),
                );
                if let Some(event) = &delivered.output
                    && let (Some(form_id), Some(session_id)) =
                        (event["form_id"].as_str(), event["session_id"].as_str())
                    && event["state"] != "waiting"
                    // Else the first round settles it, once turns can begin.
                    && deps.private_forms.with(|inner| inner.started)
                    && let Err(error) = settle(&deps, session_id, form_id).await
                {
                    tracing::warn!(%form_id, %error, "a private form is not settled yet");
                    deps.kicks.private_forms.notify_one();
                }
                Ok::<_, Error>(json!({ "ok": true }))
            }
        })
        .description(
            "Internal: close the card of a private form that was filled, refused or put off, and \
             tell its agent (the observer target of secrets::form::on-changed).",
        )
        .metadata(json!({ "internal": true })),
    );
    let iii = deps.iii.clone();
    // Without the observer, which would hold itself.
    let forms = Forms {
        watches: Arc::default(),
        ..deps.private_forms.clone()
    };
    let rounds = deps.kicks.private_forms.clone();
    let observer = crate::observers::keep(move || {
        let handle = iii.observe(
            Source::function(ON_CHANGED_FN).capture([Capture::Output]),
            ON_FORM_ID,
        );
        let (forms, rounds) = (forms.clone(), rounds.clone());
        // The listener lives as long as the observer.
        let _ = handle.on_state_change(move |state, reason| {
            forms.with(|inner| {
                if *state == iii_sdk::ObserverState::Active {
                    inner.saw_secrets = true;
                } else {
                    inner.output_generation += 1;
                }
            });
            if reason.is_none_or(|reason| reason.code != OWNER_UNAVAILABLE) {
                forms.came();
                rounds.notify_one();
            }
        });
        handle
    });
    _ = deps.private_forms.watches.set(observer);
    tokio::spawn(watch_the_connection(deps.clone()));
    let limit = std::time::Duration::from_millis(THERE_IN_MS);
    if tokio::time::timeout(limit, scrub::probe(deps))
        .await
        .is_err()
    {
        tracing::warn!("nobody said yet whether `secrets` is there: each message asks");
    }
}

/// That nothing is stored was said by the engine behind a connection. Once that is
/// over, the next one may have another engine behind it, and its first answer a
/// private value in it: nothing is believed until that one was asked.
async fn watch_the_connection(deps: Arc<Deps>) {
    loop {
        tokio::time::sleep(CONNECTION_EVERY).await;
        if deps.iii.engine_supports_observe().is_none() {
            deps.private_forms.with(|inner| {
                if !matches!(inner.known, Known::Some) {
                    inner.know(Known::Unsure);
                }
            });
        }
    }
}

/// Settle what waits, and ask on a clock for what was missed.
pub fn register(deps: &Arc<Deps>) {
    tokio::spawn(run(deps.clone()));
    tokio::spawn(away::watch(deps.clone()));
}

/// Ask only whether a value exists. The form observer invalidates this answer
/// on a change, including a loss of the connection.
pub(crate) async fn command_output(deps: &Deps) -> Option<u64> {
    let forms = &deps.private_forms;
    if forms.never_here() {
        return forms.output_generation();
    }
    if !forms.watches.get().is_some_and(Kept::active) {
        return None;
    }
    let before = forms.with(|inner| inner.output_generation);
    let asked = call_within(deps, SCRUB_ID, json!({"value":null}), THERE_IN_MS);
    let answer = crate::trace_tags::run_hidden("private values", asked).await;
    forms.with(|inner| {
        if before != inner.output_generation {
            return None;
        }
        if !answer.is_ok_and(|a| a["any"] == false) {
            inner.output_generation += 1;
            return None;
        }
        Some(before)
    })?;
    forms.output_generation().filter(|now| *now == before)
}

#[cfg(test)]
pub(crate) mod tests;
