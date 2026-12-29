//! The forms MCP servers wait on: a `tools/call` answered `input_required`
//! asks a person to fill one in before the tool runs. The open ones live in
//! this worker's memory only, since a call's arguments can hold private
//! content: never in a store, a log line, a trace or an event. The log says
//! of an answer which connection it came through or which function gave it, to
//! which call, and what came of it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, ElicitRequestParams, EnumSchema, InputRequest, InputRequests,
    InputRequiredResult, InputResponses, MultiSelectEnumSchema, PrimitiveSchemaDefinition,
    SingleSelectEnumSchema, StringFormat,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::answer_first::{self, Answered, First};
use crate::approvals::Approvals;
use crate::host::{FormChange, FormEvent, Host};
use crate::translate::Keep;

/// How a form ends that nobody answered, as its chats are told.
const EXPIRED: &str =
    "expired without an answer, so the tool did not run. Calling it again asks anew";
pub(crate) const DROPPED: &str = "was dropped without an answer, since the server's entry or sign-in changed or the worker stopped. The tool did not run. Calling it again asks anew";
const LOST: &str = "was answered, but the server's answer never came: the outcome is unknown. Check before calling it again";
const LOST_REFUSAL: &str = "was declined, but the server's answer never came: whether it took that is unknown. Do not call it again unless the person asks, and check first";

/// The most forms of one server that wait at once.
pub const MAX_OPEN: usize = 20;
/// The most forms one tool call may ask for, one after the other.
pub const MAX_ROUNDS: u32 = 5;
/// The most a server's form may weigh as JSON: a larger one is refused, since
/// a form cut short would hide part of what a person agrees to.
pub const MAX_FORM_BYTES: usize = 65_536;

pub(crate) const GONE: &str = "this form is not open any more: it was answered or it expired, the worker restarted, or the server's entry or sign-in changed. This answer did nothing";
const CHANGED: &str = "the server's entry or sign-in changed during the call";
const ANSWERING: &str = "this form is being answered already. This answer did nothing";

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FormsList {
    /// Oldest first.
    pub forms: Vec<OpenForm>,
}

/// A form that waits for a person. Its texts are the server's, untrusted.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OpenForm {
    pub id: String,
    pub server: String,
    pub tool: String,
    /// Unix milliseconds.
    pub asked_at: u64,
    pub expires_at: u64,
    pub parts: Vec<FormPart>,
}

/// One request of the server's; an accepted form answers every part.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FormPart {
    pub key: String,
    pub message: String,
    pub fields: Vec<FormField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    String,
    Number,
    Integer,
    Boolean,
    /// One of `options`.
    Choice,
    /// Any of `options`.
    Choices,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FormOption {
    pub value: String,
    pub label: String,
}

/// A field as the server described it. A default it suggested is left out:
/// a person's answer is never filled in for them.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FormField {
    pub name: String,
    pub label: String,
    pub description: Option<String>,
    pub required: bool,
    pub kind: FieldKind,
    pub options: Vec<FormOption>,
    /// `email`, `uri`, `date` or `date-time`.
    pub format: Option<String>,
    /// The least value, length or number of choices, by kind.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormAction {
    Accept,
    Decline,
    Cancel,
}

impl FormAction {
    /// As it is spelled in a request.
    fn word(self) -> &'static str {
        match self {
            FormAction::Accept => "accept",
            FormAction::Decline => "decline",
            FormAction::Cancel => "cancel",
        }
    }
}

/// What the chats of a call hear when its answer went out and nothing came
/// back: a refusal stays one, whatever the server made of it.
pub(crate) fn lost(action: FormAction) -> &'static str {
    match action {
        FormAction::Accept => LOST,
        FormAction::Decline | FormAction::Cancel => LOST_REFUSAL,
    }
}

/// No `Debug`: the content is a person's.
#[derive(Deserialize, JsonSchema)]
pub struct AnswerRequest {
    pub id: String,
    pub action: FormAction,
    /// With `accept` only: part key to field name to value.
    #[serde(default)]
    pub content: BTreeMap<String, BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormOutcome {
    /// The tool ran; `result` is what it returned.
    Done,
    /// The server refused or reported an error, as it does for a form that
    /// was declined; `message` is its text.
    Failed,
    /// The server asks for one more form, which is open now.
    AskedAgain,
    /// The answer went out and no answer came back. It is not sent again.
    Unknown,
    /// The answer did nothing: `message` says why, and whether the form
    /// stays open.
    NotSent,
}

impl FormOutcome {
    /// As it is spelled in a response.
    fn word(self) -> &'static str {
        match self {
            FormOutcome::Done => "done",
            FormOutcome::Failed => "failed",
            FormOutcome::AskedAgain => "asked_again",
            FormOutcome::Unknown => "unknown",
            FormOutcome::NotSent => "not_sent",
        }
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AnswerResponse {
    pub outcome: FormOutcome,
    pub message: Option<String>,
    pub result: Option<Value>,
}

impl AnswerResponse {
    pub fn not_sent(message: String) -> AnswerResponse {
        AnswerResponse {
            outcome: FormOutcome::NotSent,
            message: Some(message),
            result: None,
        }
    }

    pub(crate) fn failed(message: String) -> AnswerResponse {
        AnswerResponse {
            outcome: FormOutcome::Failed,
            ..AnswerResponse::not_sent(message)
        }
    }
}

/// Whom a call was made as. Its form is answered as them or not at all.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Account {
    /// `Server::identity`: the entry and the credentials it names.
    pub identity: u64,
    /// The stored sign-in, which the vault itself tells from the next one.
    pub generation: Option<String>,
}

/// The chats a call came from. An answer on its way shares them with its
/// form, so one that joins meanwhile hears the end too, whatever drops the
/// form.
#[derive(Clone, Default)]
pub(crate) struct Chats(Arc<Mutex<BTreeSet<String>>>);

impl Chats {
    fn join(&self, more: impl IntoIterator<Item = String>) {
        self.0.lock().unwrap().extend(more);
    }

    fn all(&self) -> BTreeSet<String> {
        self.0.lock().unwrap().clone()
    }
}

impl FromIterator<String> for Chats {
    fn from_iter<T: IntoIterator<Item = String>>(chats: T) -> Chats {
        Chats(Arc::new(Mutex::new(chats.into_iter().collect())))
    }
}

/// A tool call that waits for its form. No `Debug`: it holds the arguments.
#[derive(Clone)]
pub(crate) struct Question {
    pub server: String,
    pub params: CallToolRequestParams,
    pub keep: Keep,
    pub account: Account,
    pub chats: Chats,
    /// How many forms the call asked for, this one included.
    pub round: u32,
    /// When the server asked: the form's time counts from here.
    pub asked_at: u64,
    pub request_state: Option<String>,
    pub parts: Vec<FormPart>,
}

impl Question {
    /// Whether `params` as `account` is this very call.
    fn is(&self, server: &str, params: &CallToolRequestParams, account: &Account) -> bool {
        self.server == server
            && self.account == *account
            && self.params.name == params.name
            && self.params.arguments == params.arguments
    }
}

struct Open {
    question: Question,
    /// An answer is on its way to the server: no other one is taken.
    answering: bool,
    asked_at: u64,
    expires_at: u64,
}

pub(crate) struct Forms {
    host: Arc<dyn Host>,
    expiry: Duration,
    open: Mutex<BTreeMap<String, Open>>,
    /// The functions asked before a person is.
    first: RwLock<Arc<Taken>>,
    approvals: Arc<Approvals>,
}

/// `answer_first` as the configuration has it now.
#[derive(Debug, Default, PartialEq)]
struct Taken {
    stored: Value,
    list: Vec<First>,
    fingerprint: String,
    problem: Option<String>,
}

/// What became of the list that was there before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Before {
    StillThere,
    TakenAway,
    /// None is there at the start. It may have gone while the worker was off.
    NotKnown,
    None,
}

/// `answer_first` and whether a person approved it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct AnswerFirstStatus {
    /// The list as stored; null when there is none.
    pub answer_first: Value,
    /// What `mcp-client::answer-first::approve` takes for exactly this list.
    pub fingerprint: String,
    /// Without it no function of the list is asked.
    pub approved: bool,
    /// Why the list can't be used.
    pub problem: Option<String>,
}

impl Forms {
    pub fn new(host: Arc<dyn Host>, approvals: Arc<Approvals>, expiry: Duration) -> Arc<Forms> {
        Arc::new(Forms {
            host,
            expiry,
            open: Mutex::default(),
            first: RwLock::default(),
            approvals,
        })
    }

    /// Takes `answer_first` as stored. A list with a mistake in it counts as
    /// none, so that every form waits for a person, and so does one no person
    /// approved: whoever may write the configuration must not name the function
    /// that says yes in the person's place.
    pub fn set_first(&self, stored: &Value) -> Before {
        let (list, problem) = match answer_first::parse(stored) {
            Ok(list) => (list, None),
            Err(why) => {
                tracing::error!("`answer_first` is not used, every form waits for a person: {why}");
                (vec![], Some(why))
            }
        };
        let next = Taken {
            fingerprint: answer_first::fingerprint(stored),
            stored: stored.clone(),
            list,
            problem,
        };
        let is_empty = |stored: &Value| stored.as_array().is_none_or(Vec::is_empty);
        let mut first = self.first.write().unwrap();
        let before = match (is_empty(stored), is_empty(&first.stored)) {
            (false, _) => Before::StillThere,
            (true, false) => Before::TakenAway,
            (true, true) if first.fingerprint.is_empty() => Before::NotKnown,
            (true, true) => Before::None,
        };
        let changed = first.fingerprint != next.fingerprint;
        *first = Arc::new(next);
        if changed && !first.list.is_empty() && !self.is_approved(&first) {
            tracing::warn!(
                "`answer_first` is new or changed: every form waits for a person until an operator approves the list with mcp-client::answer-first::approve"
            );
        }
        before
    }

    fn is_approved(&self, first: &Taken) -> bool {
        let fingerprint = &first.fingerprint;
        self.approvals
            .is_approved(answer_first::APPROVAL_KEY, fingerprint)
    }

    pub fn first_status(&self) -> AnswerFirstStatus {
        let first = self.first.read().unwrap().clone();
        AnswerFirstStatus {
            approved: !first.list.is_empty() && self.is_approved(&first),
            answer_first: first.stored.clone(),
            fingerprint: first.fingerprint.clone(),
            problem: first.problem.clone(),
        }
    }

    /// What the functions of `answer_first` say to `question`; `None` leaves
    /// it to the person, as a list does that nobody approved or that changed
    /// meanwhile.
    pub async fn answered_first(&self, question: &Question) -> Option<Answered> {
        let first = self.first.read().unwrap().clone();
        if !self.is_approved(&first) {
            return None;
        }
        let answered = answer_first::ask(&*self.host, &first.list, question).await?;
        let same = *self.first.read().unwrap() == first && self.is_approved(&first);
        same.then_some(answered)
    }

    /// The answer a function gave to a form that is not opened for it.
    pub fn unopened(
        self: &Arc<Self>,
        question: Question,
        answered: &Answered,
    ) -> Result<Answering, String> {
        Ok(Answering {
            forms: self.clone(),
            id: crate::credential_store::random_id()?,
            question,
            out: false,
            outcome: None,
            action: answered.action,
            by: By::function(answered),
            opened: false,
            over: false,
        })
    }

    /// Keeps `question` until it is answered, dropped or expired. A call
    /// that waits already gets no second form.
    pub fn ask(self: &Arc<Self>, question: Question) -> Result<(), String> {
        self.put(question, None)
    }

    /// Keeps `question`, in the place of the form `answered` when the server
    /// asks on: in one step, so that the same call made meanwhile joins one
    /// or the other and never puts a form of its own in between.
    fn put(self: &Arc<Self>, question: Question, answered: Option<&str>) -> Result<(), String> {
        self.expire();
        let id = crate::credential_store::random_id()?;
        let asked_at = question.asked_at;
        let expires_at = asked_at + self.expiry.as_millis() as u64;
        let opened = event(&id, &question, FormChange::Opened);
        let settled = answered.map(|old| event(old, &question, FormChange::Settled));
        {
            let mut open = self.open.lock().unwrap();
            if let Some(old) = answered {
                open.remove(old).ok_or(CHANGED)?;
            }
            let (server, account) = (&question.server, &question.account);
            let same = open
                .values_mut()
                .find(|o| o.question.is(server, &question.params, account));
            if let Some(same) = same {
                same.question.chats.join(question.chats.all());
                return Ok(());
            }
            let waiting = open.values().filter(|o| o.question.server == *server);
            if waiting.count() >= MAX_OPEN {
                return Err(format!(
                    "{MAX_OPEN} forms of `{server}` already wait on the MCP client page"
                ));
            }
            let entry = Open {
                question,
                answering: false,
                asked_at,
                expires_at,
            };
            open.insert(id.clone(), entry);
        }
        for event in settled.into_iter().chain([opened]) {
            self.host.emit_form(event);
        }
        // The arguments leave memory whether or not anyone looks. The timer
        // and the clock may disagree, after a sleep of the machine or a clock
        // that was set: it goes on until the form is gone.
        let forms: Weak<Forms> = Arc::downgrade(self);
        let mut left = Duration::from_millis(expires_at.saturating_sub(crate::server::now_ms()));
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(left).await;
                let next = forms.upgrade().and_then(|forms| forms.left(&id));
                let Some(next) = next else { return };
                left = next.max(Duration::from_millis(100));
            }
        });
        Ok(())
    }

    /// How long the form `id` still has by the clock; `None` once it is gone.
    fn left(&self, id: &str) -> Option<Duration> {
        self.expire();
        let open = self.open.lock().unwrap();
        let expires_at = open.get(id)?.expires_at;
        let left = expires_at.saturating_sub(crate::server::now_ms());
        Some(Duration::from_millis(left))
    }

    /// Whether this very call has a form open already, and if so whether an
    /// answer to it is on its way; `chat` then hears how it ends too.
    pub fn waits(
        &self,
        server: &str,
        params: &CallToolRequestParams,
        account: &Account,
        chat: Option<&String>,
    ) -> Option<bool> {
        self.expire();
        let mut open = self.open.lock().unwrap();
        let same = open
            .values_mut()
            .find(|o| o.question.is(server, params, account))?;
        same.question.chats.join(chat.cloned());
        Some(same.answering)
    }

    pub fn list(&self) -> FormsList {
        self.expire();
        let open = self.open.lock().unwrap();
        let mut forms: Vec<OpenForm> = open
            .iter()
            .map(|(id, o)| OpenForm {
                id: id.clone(),
                server: o.question.server.clone(),
                tool: o.question.params.name.to_string(),
                asked_at: o.asked_at,
                expires_at: o.expires_at,
                parts: o.question.parts.clone(),
            })
            .collect();
        forms.sort_by_key(|f| f.asked_at);
        FormsList { forms }
    }

    pub fn server_of(&self, id: &str) -> Result<String, String> {
        self.expire();
        let open = self.open.lock().unwrap();
        let found = open.get(id).map(|o| o.question.server.clone());
        found.ok_or_else(|| GONE.into())
    }

    /// Takes the question `request` is for: until the `Answering` ends, no
    /// other answer is taken. One that does not fit the form changes nothing.
    pub fn begin(
        self: &Arc<Self>,
        request: &AnswerRequest,
    ) -> Result<(Answering, InputResponses), String> {
        self.expire();
        let mut open = self.open.lock().unwrap();
        let asked = open.get_mut(&request.id).ok_or(GONE)?;
        if asked.answering {
            return Err(ANSWERING.into());
        }
        let responses = responses(&asked.question.parts, request)?;
        asked.answering = true;
        let answering = Answering {
            forms: self.clone(),
            id: request.id.clone(),
            question: asked.question.clone(),
            out: false,
            outcome: None,
            action: request.action,
            by: By::Connection(crate::managed::caller()),
            opened: true,
            over: false,
        };
        Ok((answering, responses))
    }

    /// Drops what `server` was asked as the accounts `pick` picks.
    pub fn drop_of(&self, server: &str, pick: impl Fn(&Account) -> bool) {
        self.remove(DROPPED, |o| {
            o.question.server == server && pick(&o.question.account)
        });
    }

    fn expire(&self) {
        let now = crate::server::now_ms();
        self.remove(EXPIRED, |o| o.expires_at <= now && !o.answering);
    }

    /// Ends the forms `pick` picks, and tells their chats why. One that is
    /// being answered has its end told by the answer.
    fn remove(&self, why: &str, pick: impl Fn(&Open) -> bool) {
        let mut gone = Vec::new();
        self.open.lock().unwrap().retain(|id, o| {
            let drop = pick(o);
            if drop {
                gone.push((id.clone(), o.question.clone(), o.answering));
            }
            !drop
        });
        for (id, question, answering) in gone {
            let settled = event(&id, &question, FormChange::Settled);
            self.host.emit_form(settled);
            if !answering {
                self.tell(&question, why);
            }
        }
    }

    /// Tells the chats a call came from how its form ended. Only in this
    /// worker's own words: the harness stores what a worker sends like a
    /// message the person wrote, so nothing the server said goes in it.
    pub fn tell(&self, question: &Question, ended: &str) {
        let id = crate::reconcile::function_id(&question.server, &question.params.name);
        for chat in question.chats.all() {
            let text = format!("[notification] mcp-client: the form of `{id}` {ended}.");
            self.host.tell_chat(&chat, text);
        }
    }
}

/// Who gave an answer.
enum By {
    /// The connection it came through, as the engine names it: no person.
    Connection(Option<String>),
    /// A function named in `answer_first`, and the reason it gave.
    Function(String, Option<String>),
}

impl By {
    fn function(answered: &Answered) -> By {
        By::Function(answered.function.clone(), answered.reason.clone())
    }
}

/// An answer on its way. Dropped before it ended, as when its task is
/// cancelled or panics, it opens the form again; with a request out, the
/// form ends as unknown instead: the server may have read the answer.
pub(crate) struct Answering {
    forms: Arc<Forms>,
    id: String,
    pub question: Question,
    /// Whether the server may have read the answer.
    pub out: bool,
    /// What whoever answered is told came of it.
    pub outcome: Option<FormOutcome>,
    pub action: FormAction,
    by: By,
    /// Whether a person had this call's form. If not, nothing is open to be
    /// answered again, and the call itself says how it ended.
    opened: bool,
    over: bool,
}

impl Answering {
    /// Writes down that the answer goes out now. What came of it follows when
    /// the `Answering` ends, however it ends.
    pub fn log_sending(&self) {
        self.log("sending");
    }

    /// One line for whoever asks later how a call was agreed to. The server
    /// and the tool are said by name, and nothing of the arguments, the form
    /// or the values given.
    fn log(&self, outcome: &str) {
        let (by, function) = match &self.by {
            By::Connection(name) => (Some(name.as_deref().unwrap_or("unknown")), None),
            By::Function(id, _) => (None, Some(id.as_str())),
        };
        tracing::info!(
            form = self.id.as_str(),
            server = self.question.server.as_str(),
            tool = &*self.question.params.name,
            sign_in = self.question.account.generation.as_deref(),
            by,
            function,
            action = self.action.word(),
            outcome,
            "a form was answered"
        );
    }

    pub fn by_function(&self) -> bool {
        matches!(self.by, By::Function(..))
    }

    /// A function's refusal, in words for whoever waits for the call.
    pub fn refusal(&self) -> Option<String> {
        let By::Function(id, reason) = &self.by else {
            return None;
        };
        let reason = reason.as_deref().map(|r| format!(" ({r})"));
        (self.action != FormAction::Accept).then(|| {
            format!(
                "`{id}` declined the form of this call, so no person was asked about it{}. Do not call it again unless the person asks",
                reason.unwrap_or_default()
            )
        })
    }

    /// Tells the chats of a form that was open how it ended.
    pub fn tell(&self, ended: &str) {
        if self.opened {
            self.forms.tell(&self.question, ended);
        }
    }

    /// The server asks on, and a function answers `next` in the person's
    /// place: no form opens for it. An error when the form this began with
    /// was dropped meanwhile.
    pub fn go_on(&mut self, next: Question, answered: &Answered) -> Result<(), String> {
        if self.opened && !self.forms.open.lock().unwrap().contains_key(&self.id) {
            return Err(CHANGED.into());
        }
        self.log(FormOutcome::AskedAgain.word());
        self.question = next;
        self.action = answered.action;
        self.by = By::function(answered);
        self.out = false;
        Ok(())
    }

    /// The form is done with: its answer reached the server, or never will.
    pub fn settle(&mut self) {
        self.over = true;
        let gone = self.forms.open.lock().unwrap().remove(&self.id);
        if gone.is_some() {
            let settled = event(&self.id, &self.question, FormChange::Settled);
            self.forms.host.emit_form(settled);
        }
    }

    /// The server asks on: `next`, the same call's next question, takes this
    /// form's place. An error when the form was dropped meanwhile.
    pub fn advance(&mut self, next: Question) -> Result<(), String> {
        let answered = self.opened.then_some(self.id.as_str());
        self.forms.put(next, answered)?;
        self.over = true;
        Ok(())
    }

    /// Opens the form for another answer, since the server read none; false
    /// when it was dropped meanwhile, which its chats are then told.
    pub fn release(&mut self) -> bool {
        self.over = true;
        let held = {
            let mut open = self.forms.open.lock().unwrap();
            let held = open.get_mut(&self.id);
            held.map(|asked| asked.answering = false).is_some()
        };
        if !held {
            self.tell(DROPPED);
        }
        held
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        if !self.over {
            if self.out {
                self.settle();
                self.tell(lost(self.action));
            } else {
                self.release();
            }
        }
        let left = match self.out {
            true => FormOutcome::Unknown,
            false => FormOutcome::NotSent,
        };
        self.log(self.outcome.unwrap_or(left).word());
    }
}

fn event(id: &str, question: &Question, change: FormChange) -> FormEvent {
    FormEvent {
        id: id.into(),
        server: question.server.clone(),
        tool: question.params.name.to_string(),
        change,
    }
}

/// The chat a call was made for, as the harness says: on the call itself, or
/// in the baggage of a turn. Read it in the handler's own task.
pub(crate) fn calling_session() -> Option<String> {
    use opentelemetry::baggage::BaggageExt;
    let stamped = iii_sdk::current_invocation().and_then(|call| {
        Some(
            call.metadata?
                .get("__harness_session")?
                .as_str()?
                .to_string(),
        )
    });
    let turn = || {
        let context = opentelemetry::Context::current();
        Some(context.baggage().get("iii.session.id")?.to_string())
    };
    stamped.or_else(turn).filter(|id| !id.trim().is_empty())
}

/// The form of an `input_required` answer, or why no person can be asked.
/// `scrub` runs on the texts shown.
pub(crate) fn parts_of(
    asked: &InputRequiredResult,
    scrub: impl Fn(&str) -> String,
) -> Result<Vec<FormPart>, String> {
    let requests = asked.input_requests.as_ref().filter(|r| !r.is_empty());
    // A round of state alone asks no one anything: the server wants the same
    // call repeated later, which this client leaves to the caller.
    let requests: &InputRequests =
        requests.ok_or("the server asked for the call to be repeated later")?;
    if serde_json::to_vec(requests).map_or(true, |b| b.len() > MAX_FORM_BYTES) {
        return Err("the server's form is too large to show".into());
    }
    let part = |(key, request): (&String, &InputRequest)| match request {
        InputRequest::Elicitation(e) => match &e.params {
            ElicitRequestParams::FormElicitationParams {
                message,
                requested_schema: schema,
                ..
            } => {
                let required = schema.required.as_deref().unwrap_or_default();
                if let Some(name) = required
                    .iter()
                    .find(|n| !schema.properties.contains_key(*n))
                {
                    return Err(format!("the server's form requires `{name}` but lacks it"));
                }
                // The order the server wrote them in.
                let names = match &schema.property_order {
                    Some(order) => order.iter().collect(),
                    None => schema.properties.keys().collect::<Vec<_>>(),
                };
                let fields = names.into_iter().filter_map(|name| {
                    let field = field(name, schema.properties.get(name)?);
                    Some(field.map(|f| FormField {
                        required: required.contains(name),
                        label: scrub(&f.label),
                        description: f.description.as_deref().map(&scrub),
                        ..f
                    }))
                });
                Ok(FormPart {
                    key: key.clone(),
                    message: scrub(message),
                    fields: fields.collect::<Result<_, _>>()?,
                })
            }
            _ => Err(
                "the server asked for a web page to be opened, which this client does not support"
                    .into(),
            ),
        },
        _ => Err(
            "the server asked for something other than a form, which this client does not support"
                .into(),
        ),
    };
    requests.iter().map(part).collect()
}

fn field(name: &str, schema: &PrimitiveSchemaDefinition) -> Result<FormField, String> {
    let unknown =
        || format!("the server's form has a field `{name}` of a kind this client does not support");
    let raw = serde_json::to_value(schema).map_err(|_| unknown())?;
    let text = |key: &str| raw[key].as_str().map(String::from);
    let plain = |values: &[String]| -> Vec<FormOption> {
        let option = |v: &String| FormOption {
            value: v.clone(),
            label: v.clone(),
        };
        values.iter().map(option).collect()
    };
    let titled = |values: &[rmcp::model::ConstTitle]| -> Vec<FormOption> {
        let option = |v: &rmcp::model::ConstTitle| FormOption {
            value: v.const_.clone(),
            label: v.title.clone(),
        };
        values.iter().map(option).collect()
    };
    let (kind, options) = match schema {
        PrimitiveSchemaDefinition::String(_) => (FieldKind::String, vec![]),
        PrimitiveSchemaDefinition::Number(_) => (FieldKind::Number, vec![]),
        PrimitiveSchemaDefinition::Integer(_) => (FieldKind::Integer, vec![]),
        PrimitiveSchemaDefinition::Boolean(_) => (FieldKind::Boolean, vec![]),
        PrimitiveSchemaDefinition::Enum(EnumSchema::Single(single)) => {
            let options = match single {
                SingleSelectEnumSchema::Untitled(s) => plain(&s.enum_),
                SingleSelectEnumSchema::Titled(s) => titled(&s.one_of),
                _ => return Err(unknown()),
            };
            (FieldKind::Choice, options)
        }
        PrimitiveSchemaDefinition::Enum(EnumSchema::Multi(multi)) => {
            let options = match multi {
                MultiSelectEnumSchema::Untitled(s) => plain(&s.items.enum_),
                MultiSelectEnumSchema::Titled(s) => titled(&s.items.any_of),
                _ => return Err(unknown()),
            };
            (FieldKind::Choices, options)
        }
        PrimitiveSchemaDefinition::Enum(EnumSchema::Legacy(legacy)) => {
            let mut options = plain(&legacy.enum_);
            let names = legacy.enum_names.as_deref().unwrap_or_default();
            // Names that do not pair up would label a choice as another one.
            if names.len() == options.len() {
                for (option, name) in options.iter_mut().zip(names) {
                    option.label.clone_from(name);
                }
            }
            (FieldKind::Choice, options)
        }
        _ => return Err(unknown()),
    };
    if matches!(kind, FieldKind::Choice | FieldKind::Choices) && options.is_empty() {
        return Err(format!(
            "the server's form offers nothing to choose for `{name}`"
        ));
    }
    let bound = |keys: [&str; 3]| keys.iter().find_map(|k| raw[*k].as_f64());
    Ok(FormField {
        name: name.into(),
        label: text("title").unwrap_or_else(|| name.into()),
        description: text("description"),
        required: false,
        kind,
        options,
        format: text("format"),
        min: bound(["minimum", "minLength", "minItems"]),
        max: bound(["maximum", "maxLength", "maxItems"]),
    })
}

/// What the server gets for `answer`: one response per part.
pub(crate) fn responses(
    parts: &[FormPart],
    answer: &AnswerRequest,
) -> Result<InputResponses, String> {
    let action = match answer.action {
        FormAction::Accept => "accept",
        FormAction::Decline => "decline",
        FormAction::Cancel => "cancel",
    };
    if answer.action != FormAction::Accept {
        let refused = |p: &FormPart| (p.key.clone(), json!({ "action": action }));
        return Ok(parts.iter().map(refused).collect());
    }
    if let Some(key) = answer
        .content
        .keys()
        .find(|key| parts.iter().all(|p| p.key != **key))
    {
        return Err(format!("invalid_argument: the form has no part `{key}`"));
    }
    let none = BTreeMap::new();
    parts
        .iter()
        .map(|part| {
            let given = answer.content.get(&part.key).unwrap_or(&none);
            let content = checked(part, given)?;
            let response = json!({ "action": action, "content": content });
            Ok((part.key.clone(), response))
        })
        .collect()
}

/// `given` when it fits the fields. An error names the field, never its value.
fn checked(part: &FormPart, given: &BTreeMap<String, Value>) -> Result<Map<String, Value>, String> {
    if let Some(name) = given
        .keys()
        .find(|name| part.fields.iter().all(|f| f.name != **name))
    {
        return Err(format!("invalid_argument: the form has no field `{name}`"));
    }
    let mut content = Map::new();
    for field in &part.fields {
        match given.get(&field.name) {
            Some(value) => {
                fits(field, value)
                    .map_err(|why| format!("invalid_argument: `{}` {why}", field.name))?;
                content.insert(field.name.clone(), value.clone());
            }
            None if field.required => {
                return Err(format!("invalid_argument: `{}` is required", field.name));
            }
            None => {}
        }
    }
    Ok(content)
}

fn fits(field: &FormField, value: &Value) -> Result<(), String> {
    let offered = |v: &Value| {
        v.as_str()
            .is_some_and(|v| field.options.iter().any(|o| o.value == v))
    };
    let (size, unit) = match field.kind {
        FieldKind::Boolean => {
            return value
                .is_boolean()
                .then_some(())
                .ok_or_else(|| "must be true or false".into());
        }
        FieldKind::Choice => {
            return offered(value)
                .then_some(())
                .ok_or_else(|| "must be one of the choices offered".into());
        }
        FieldKind::Integer => {
            let n = value.as_i64().ok_or("must be a whole number")?;
            (n as f64, "")
        }
        FieldKind::Number => (value.as_f64().ok_or("must be a number")?, ""),
        FieldKind::String => {
            let text = value.as_str().ok_or("must be text")?;
            if let Some(format) = &field.format
                && !has_format(text, format)
            {
                return Err(format!("must be a valid {format}"));
            }
            (text.chars().count() as f64, " characters")
        }
        FieldKind::Choices => {
            let chosen = value.as_array().ok_or("must be a list of choices")?;
            let distinct: BTreeSet<&str> = chosen.iter().filter_map(Value::as_str).collect();
            if !chosen.iter().all(offered) || distinct.len() != chosen.len() {
                return Err("must be some of the choices offered, each once".into());
            }
            (chosen.len() as f64, " choices")
        }
    };
    match (field.min, field.max) {
        (Some(min), _) if size < min => Err(format!("must be at least {min}{unit}")),
        (_, Some(max)) if size > max => Err(format!("must be at most {max}{unit}")),
        _ => Ok(()),
    }
}

/// Whether `text` reads as the protocol's string `format`.
fn has_format(text: &str, format: &str) -> bool {
    let known: Option<StringFormat> = serde_json::from_value(json!(format)).ok();
    match known {
        Some(StringFormat::Email) => {
            !text.contains(char::is_whitespace)
                && text
                    .rsplit_once('@')
                    .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty())
        }
        Some(StringFormat::Uri) => url::Url::parse(text).is_ok(),
        Some(StringFormat::Date) => is_date(text),
        Some(StringFormat::DateTime) => text
            .split_once(['T', 't'])
            .is_some_and(|(date, time)| is_date(date) && is_time(time)),
        _ => true,
    }
}

/// The numbers of `text` when it is digits of these widths between `sep`s.
fn digits<const N: usize>(text: &str, sep: char, widths: [usize; N]) -> Option<[u32; N]> {
    let mut out = [0; N];
    let mut pieces = text.split(sep);
    for (slot, width) in out.iter_mut().zip(widths) {
        let piece = pieces.next()?;
        if piece.len() != width || !piece.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = piece.parse().ok()?;
    }
    pieces.next().is_none().then_some(out)
}

fn is_date(text: &str) -> bool {
    let Some([year, month, day]) = digits(text, '-', [4, 2, 2]) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=days).contains(&day)
}

/// RFC 3339's time with its offset, such as `10:00:00.5+02:00` or `10:00:00Z`.
fn is_time(text: &str) -> bool {
    let (clock, zoned) = match text.strip_suffix(['Z', 'z']) {
        Some(clock) => (clock, true),
        None => match text.rfind(['+', '-']) {
            Some(at) => (
                &text[..at],
                digits(&text[at + 1..], ':', [2, 2]).is_some_and(|[h, m]| h < 24 && m < 60),
            ),
            None => return false,
        },
    };
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    zoned
        && !fraction.is_empty()
        && fraction.bytes().all(|b| b.is_ascii_digit())
        && digits(clock, ':', [2, 2, 2]).is_some_and(|[h, m, s]| h < 24 && m < 60 && s <= 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(requests: Value) -> InputRequiredResult {
        let result = json!({"resultType": "input_required", "inputRequests": requests});
        serde_json::from_value(result).unwrap()
    }

    fn form(properties: Value, required: Value) -> Result<Vec<FormPart>, String> {
        let schema = json!({"type": "object", "properties": properties, "required": required});
        let params = json!({"mode": "form", "message": "m", "requestedSchema": schema});
        let requests = json!({"p": {"method": "elicitation/create", "params": params}});
        parts_of(&asked(requests), str::to_string)
    }

    fn accept(parts: &[FormPart], content: Value) -> Result<Value, String> {
        let request = json!({"id": "x", "action": "accept", "content": {"p": content}});
        let answer: AnswerRequest = serde_json::from_value(request).unwrap();
        responses(parts, &answer).map(|r| r["p"]["content"].clone())
    }

    #[test]
    fn every_kind_of_the_form_schema_is_read_with_its_labels_and_bounds() {
        let parts = form(
            json!({
                "z": {"type": "string", "title": "Zed", "description": "d", "minLength": 2, "maxLength": 3},
                "names": {"type": "string", "enum": ["A", "B"], "enumNames": ["Allow", "Block"]},
                "bare": {"type": "string", "enum": ["A"]},
                "titled": {"type": "string", "oneOf": [{"const": "a", "title": "First"}]},
                "many": {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}, "minItems": 1, "maxItems": 2},
                "many_titled": {"type": "array", "items": {"anyOf": [{"const": "a", "title": "First"}]}},
                "n": {"type": "number", "minimum": 0.5, "maximum": 2},
                "i": {"type": "integer", "minimum": 1},
                "b": {"type": "boolean", "default": true},
                "uneven": {"type": "string", "enum": ["A", "B"], "enumNames": ["Only one"]}
            }),
            json!(["z"]),
        )
        .unwrap();
        let fields = &parts[0].fields;
        let kinds: Vec<(&str, FieldKind)> =
            fields.iter().map(|f| (f.name.as_str(), f.kind)).collect();
        assert_eq!(
            kinds.iter().map(|(n, _)| *n).collect::<BTreeSet<_>>().len(),
            10
        );
        let get = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(get("z").label, "Zed");
        assert_eq!((get("z").min, get("z").max), (Some(2.0), Some(3.0)));
        assert!(get("z").required && !get("n").required);
        let label = |name: &str, i: usize| get(name).options[i].label.as_str();
        assert_eq!((label("names", 0), label("names", 1)), ("Allow", "Block"));
        assert_eq!(label("bare", 0), "A");
        assert_eq!(label("titled", 0), "First");
        assert_eq!(get("many").kind, FieldKind::Choices);
        assert_eq!((get("many").min, get("many").max), (Some(1.0), Some(2.0)));
        assert_eq!(label("many_titled", 0), "First");
        assert_eq!(get("i").kind, FieldKind::Integer);
        assert_eq!(get("b").kind, FieldKind::Boolean);
        assert_eq!(
            label("uneven", 0),
            "A",
            "names that do not pair up label nothing"
        );
        // The server's `default` never reaches the page.
        assert!(!json!(parts).to_string().contains("default"));
    }

    #[test]
    fn what_is_not_a_form_is_refused_by_name() {
        let url = json!({"p": {"method": "elicitation/create", "params": {
            "mode": "url", "message": "m", "url": "https://x.example"}}});
        let roots = json!({"p": {"method": "roots/list"}});
        let refused = |requests| parts_of(&asked(requests), str::to_string).unwrap_err();
        assert!(refused(url).contains("web page"));
        assert!(refused(roots).contains("other than a form"));
        let state_only = InputRequiredResult::from_request_state("s");
        let repeated = parts_of(&state_only, str::to_string).unwrap_err();
        assert!(repeated.contains("repeated later"), "{repeated}");
        let lacking = form(json!({"a": {"type": "string"}}), json!(["b"])).unwrap_err();
        assert!(lacking.contains("requires `b`"), "{lacking}");
        let nothing = form(json!({"a": {"type": "string", "enum": []}}), json!([])).unwrap_err();
        assert!(nothing.contains("nothing to choose"), "{nothing}");
        let huge = json!({"a": {"type": "string", "title": "x".repeat(MAX_FORM_BYTES)}});
        assert!(form(huge, json!([])).unwrap_err().contains("too large"));
    }

    #[test]
    fn values_are_checked_and_an_error_never_repeats_one() {
        let parts = form(
            json!({
                "s": {"type": "string", "minLength": 2, "maxLength": 3},
                "e": {"type": "string", "enum": ["A", "B"]},
                "m": {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}, "minItems": 1},
                "n": {"type": "number", "maximum": 2},
                "i": {"type": "integer"},
                "b": {"type": "boolean"}
            }),
            json!(["e"]),
        )
        .unwrap();
        let good = json!({"s": "éé", "e": "B", "m": ["b", "a"], "n": 1.5, "i": 3, "b": false});
        assert_eq!(accept(&parts, good.clone()), Ok(good));
        assert_eq!(accept(&parts, json!({"e": "A"})), Ok(json!({"e": "A"})));
        for (bad, says) in [
            (json!({}), "`e` is required"),
            (json!({"e": "secret-c"}), "`e` must be one of"),
            (
                json!({"e": "A", "s": "x"}),
                "`s` must be at least 2 characters",
            ),
            (
                json!({"e": "A", "s": "secret"}),
                "`s` must be at most 3 characters",
            ),
            (json!({"e": "A", "s": 5}), "`s` must be text"),
            (json!({"e": "A", "m": []}), "`m` must be at least 1 choices"),
            (json!({"e": "A", "m": ["a", "a"]}), "`m` must be some of"),
            (json!({"e": "A", "m": ["secret"]}), "`m` must be some of"),
            (json!({"e": "A", "n": 3}), "`n` must be at most 2"),
            (json!({"e": "A", "i": 1.5}), "`i` must be a whole number"),
            (json!({"e": "A", "b": "true"}), "`b` must be true or false"),
            (json!({"e": "A", "x": 1}), "no field `x`"),
        ] {
            let error = accept(&parts, bad.clone()).unwrap_err();
            assert!(error.contains(says), "{bad}: {error}");
            assert!(!error.contains("secret"), "{error}");
        }
    }

    #[test]
    fn string_formats_are_checked() {
        for (format, good, bad) in [
            ("email", vec!["a@b.example"], vec!["a", "@b", "a@", "a b@c"]),
            ("uri", vec!["https://x.example/y"], vec!["x.example"]),
            (
                "date",
                vec!["2028-02-29", "2026-12-31"],
                vec![
                    "2026-02-29",
                    "2026-13-01",
                    "2026-1-01",
                    "2026-04-31",
                    "26-01-01",
                ],
            ),
            (
                "date-time",
                vec!["2026-10-20T10:00:00Z", "2026-10-20T10:00:00.25-07:00"],
                vec![
                    "2026-10-20",
                    "2026-10-20T10:00:00",
                    "2026-10-20T25:00:00Z",
                    "2026-10-20T10:00:00+7",
                ],
            ),
        ] {
            for text in good {
                assert!(has_format(text, format), "{format}: {text}");
            }
            for text in bad {
                assert!(!has_format(text, format), "{format}: {text}");
            }
        }
    }

    #[test]
    fn a_decline_carries_no_content() {
        let parts = form(json!({"s": {"type": "string"}}), json!(["s"])).unwrap();
        for (action, sent) in [("decline", "decline"), ("cancel", "cancel")] {
            let answer = serde_json::from_value(json!({"id": "x", "action": action})).unwrap();
            let responses = responses(&parts, &answer).unwrap();
            assert_eq!(json!(responses), json!({"p": {"action": sent}}));
        }
    }

    fn question(text: &str) -> Question {
        let arguments = serde_json::from_value(json!({ "text": text })).unwrap();
        Question {
            server: "srv".into(),
            params: CallToolRequestParams::new("send").with_arguments(arguments),
            keep: Keep::default(),
            account: Account {
                identity: 1,
                generation: None,
            },
            chats: Chats::from_iter(["s".to_string()]),
            round: 1,
            asked_at: crate::server::now_ms(),
            request_state: None,
            parts: vec![],
        }
    }

    fn accept_all(id: &str) -> AnswerRequest {
        serde_json::from_value(json!({"id": id, "action": "accept"})).unwrap()
    }

    #[tokio::test]
    async fn an_answer_that_dies_opens_the_form_again_unless_it_was_out() {
        let host = Arc::new(crate::host::MemoryHost::default());
        let forms = Forms::new(host.clone(), Arc::default(), Duration::from_secs(60));
        forms.ask(question("a")).unwrap();
        let id = forms.list().forms[0].id.clone();
        for out in [false, true] {
            let (mut answering, _) = forms.begin(&accept_all(&id)).unwrap();
            assert!(forms.begin(&accept_all(&id)).is_err());
            answering.out = out;
            let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let _held = answering;
                panic!("the answer's task dies");
            }));
            assert!(died.is_err());
            assert_eq!(forms.list().forms.is_empty(), out);
        }
        let told = host.told.lock().unwrap().clone();
        assert_eq!(told.len(), 1);
        assert!(told[0].contains("the outcome is unknown"), "{told:?}");
    }

    /// `question` with the state the server sent along with it.
    fn stated(state: &str, round: u32) -> Question {
        Question {
            round,
            request_state: Some(state.into()),
            ..question("a")
        }
    }

    #[tokio::test]
    async fn a_next_form_takes_the_place_of_its_own_call_alone() {
        let host = Arc::new(crate::host::MemoryHost::default());
        let forms = Forms::new(host.clone(), Arc::default(), Duration::from_secs(60));
        forms.ask(stated("first", 1)).unwrap();
        let id = forms.list().forms[0].id.clone();
        let (mut answering, _) = forms.begin(&accept_all(&id)).unwrap();
        // The same call from another chat is asked the moment the first form
        // is over.
        let other = Question {
            chats: Chats::from_iter(["t".to_string()]),
            ..stated("other", 1)
        };
        let again = forms.clone();
        let ask = move || again.ask(other).unwrap();
        *host.on_settled.lock().unwrap() = Some(Box::new(ask));
        answering.advance(stated("second", 2)).unwrap();
        drop(answering);
        let open = forms.list().forms;
        assert_eq!(open.len(), 1);
        assert_ne!(open[0].id, id);
        let (next, _) = forms.begin(&accept_all(&open[0].id)).unwrap();
        assert_eq!(next.question.request_state.as_deref(), Some("second"));
        assert_eq!(next.question.round, 2);
        assert_eq!(next.question.chats.all().len(), 2);
        assert!(host.told.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_form_dropped_while_its_answer_is_out_has_no_next_one_and_all_its_chats_hear() {
        let host = Arc::new(crate::host::MemoryHost::default());
        let forms = Forms::new(host.clone(), Arc::default(), Duration::from_secs(60));
        let asked = question("a");
        forms.ask(asked.clone()).unwrap();
        let id = forms.list().forms[0].id.clone();
        let (mut answering, _) = forms.begin(&accept_all(&id)).unwrap();
        let late = "t".to_string();
        let waits = forms.waits("srv", &asked.params, &asked.account, Some(&late));
        assert_eq!(waits, Some(true));
        forms.drop_of("srv", |_| true);
        assert!(host.told.lock().unwrap().is_empty(), "the answer tells");
        assert_eq!(answering.advance(stated("second", 2)), Err(CHANGED.into()));
        assert!(forms.list().forms.is_empty());
        answering.settle();
        forms.tell(&answering.question, "ended");
        assert_eq!(host.told.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn expiry_goes_by_the_clock_and_not_by_a_timer_that_slept() {
        let host = Arc::new(crate::host::MemoryHost::default());
        let forms = Forms::new(host.clone(), Arc::default(), Duration::from_secs(3600));
        for n in 0..MAX_OPEN {
            forms.ask(question(&n.to_string())).unwrap();
        }
        assert!(forms.ask(question("one more")).is_err());
        let id = forms.list().forms[0].id.clone();
        for open in forms.open.lock().unwrap().values_mut() {
            open.expires_at = crate::server::now_ms() - 1;
        }
        assert_eq!(forms.begin(&accept_all(&id)).err().as_deref(), Some(GONE));
        assert!(forms.list().forms.is_empty());
        forms.ask(question("one more")).unwrap();
        let told = host.told.lock().unwrap();
        assert_eq!(told.len(), MAX_OPEN);
        assert!(told[0].contains("expired without an answer"));
    }

    #[tokio::test]
    async fn a_form_goes_when_the_clock_was_set_back_and_nobody_looks() {
        let host = Arc::new(crate::host::MemoryHost::default());
        let forms = Forms::new(host.clone(), Arc::default(), Duration::from_millis(50));
        forms.ask(question("a")).unwrap();
        // As if the clock had gone back by 2 s.
        for open in forms.open.lock().unwrap().values_mut() {
            open.expires_at += 2_000;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(!forms.open.lock().unwrap().is_empty());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !forms.open.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "still kept");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(host.told.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_list_of_choices_that_are_no_text_is_refused_whole() {
        let items = json!({"type": "array", "items": {"enum": [1, 2]}});
        let schema = json!({"type": "object", "properties": {"n": items}});
        let params = json!({"message": "m", "requestedSchema": schema});
        let requests = json!({"p": {"method": "elicitation/create", "params": params}});
        let result = json!({"resultType": "input_required", "inputRequests": requests});
        assert!(serde_json::from_value::<InputRequiredResult>(result).is_err());
    }
}
