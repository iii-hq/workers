//! `harness::ask` — structured questions the agent puts to the user.
//!
//! The model calls `harness::ask` instead of writing a question in markdown;
//! the console renders the questions as a card of clickable options and the
//! user's pick arrives as their next message. This module owns the request
//! and response shapes, their validation, the results the turn loop records,
//! and the direct-call entry (always an error: an ask only means something
//! inside a turn). No engine, no I/O.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::call::ResultData;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;

/// Fewest questions one `harness::ask` call may carry.
pub const MIN_QUESTIONS: usize = 1;
/// Most questions one `harness::ask` call may carry.
pub const MAX_QUESTIONS: usize = 4;
/// Fewest options a question may offer (the UI adds a free-text "Something else").
pub const MIN_OPTIONS: usize = 2;
/// Most options a question may offer.
pub const MAX_OPTIONS: usize = 4;
/// Most options one question of a harness worker's card may have.
pub const MAX_CARD_OPTIONS: usize = 12;
/// Longest option `label`, in characters (not bytes).
pub const MAX_LABEL_CHARS: usize = 80;
/// Longest option `preview`, in characters (not bytes).
pub const MAX_PREVIEW_CHARS: usize = 4_000;
/// Longest all previews of one card may be together, in characters.
pub const MAX_CARD_PREVIEW_CHARS: usize = 64_000;
/// Milliseconds in one `expires_in_min` minute.
pub const MILLIS_PER_MINUTE: u64 = 60_000;
/// Largest `permission`, `trust`, `terminal` or `held_message` object a
/// worker's card may carry, as compact JSON (permission-requests D10).
pub const MAX_CARD_OBJECT_BYTES: usize = 16 * 1024;

/// The v2 objects of a harness worker's card (permission-requests D9, D10):
/// what a permission request wants to do, a folder-trust request, a dialog
/// the agent waits on in its terminal, or a message another session sent
/// that waits for the person's review. The harness carries them as
/// given, at most one per card and each at most [`MAX_CARD_OBJECT_BYTES`],
/// into the entry `harness::ask::list` and the ask events return; it reads
/// only what the Needs-you index shows (`plain`, `risk.level`, `choices`,
/// `subagent`; `display`, `path`; `sender.name`). Only `harness::ask::open`
/// takes them: a model's `harness::ask` has no such fields, so it cannot
/// pose as one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct CardObjects {
    /// Permission card v2: `{v: 2, kind, kind_label, tool, plain, details,
    /// risk, choices, always, subagent, project, host, request_id,
    /// tool_use_id, asked_ms}`. The question's option labels are its
    /// choices' labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<serde_json::Map<String, Value>>,
    /// Trust card v2: `{v: 2, path, display, first_time, fresh_clone?,
    /// outside_projects, found, risk, choices}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<serde_json::Map<String, Value>>,
    /// Terminal card: `{v: 1, reason, attach, dialog}`, for a dialog the
    /// agent shows in its terminal with no card of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<serde_json::Map<String, Value>>,
    /// Held message card: `{v: 1, sender, body, complete, lines_total,
    /// chars_total, reason, reason_text, expires_ms, choices, asked_ms,
    /// truncated?}`, for a message another session sent that the agent holds
    /// until the person delivers or declines it. The question's option
    /// labels are its choices' labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_message: Option<serde_json::Map<String, Value>>,
    /// Private form card: `{v: 1, form_id, title, for, name, state}`, for a
    /// form the harness's own agent asked a person to fill in. The rest of
    /// it, never a value, is `secrets::form::get`'s; `state` is `waiting`,
    /// then what became of it (`filled`, `refused`, `not_now`, `withdrawn`,
    /// `gone`). Only the harness itself opens one
    /// ([`crate::private_form`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<serde_json::Map<String, Value>>,
}

impl CardObjects {
    pub fn is_empty(&self) -> bool {
        self.named().iter().all(|(_, object)| object.is_none())
    }

    /// The objects by name, in a fixed order.
    fn named(&self) -> [(&'static str, Option<&serde_json::Map<String, Value>>); 5] {
        [
            ("permission", self.permission.as_ref()),
            ("trust", self.trust.as_ref()),
            ("terminal", self.terminal.as_ref()),
            ("held_message", self.held_message.as_ref()),
            ("form", self.form.as_ref()),
        ]
    }

    /// At most one object, each at most [`MAX_CARD_OBJECT_BYTES`] as JSON.
    pub fn validate(&self) -> Result<(), String> {
        let present: Vec<&str> = self
            .named()
            .iter()
            .filter(|(_, object)| object.is_some())
            .map(|(name, _)| *name)
            .collect();
        if present.len() > 1 {
            return Err(format!(
                "a card carries at most one of permission, trust, terminal and held_message (got {})",
                present.join(", ")
            ));
        }
        for (name, object) in self.named() {
            let Some(object) = object else { continue };
            let bytes = serde_json::to_vec(object).map_or(usize::MAX, |json| json.len());
            if bytes > MAX_CARD_OBJECT_BYTES {
                return Err(format!(
                    "{name} must be at most {MAX_CARD_OBJECT_BYTES} bytes as JSON (got {bytes})"
                ));
            }
        }
        Ok(())
    }
}

/// A harness worker's card for `harness::ask::open`: the generic question
/// any client can answer, plus at most one v2 object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardRequest {
    #[serde(flatten)]
    #[schemars(with = "WorkerAskSchema")]
    pub ask: AskRequest,
    #[serde(flatten)]
    pub card: CardObjects,
}

/// The schema of a worker's question: a model's, and `takes_files`, which a
/// model's own ask has no use for ([`AskRequest::takes_files`]).
#[derive(JsonSchema)]
#[allow(dead_code)]
struct WorkerAskSchema {
    #[serde(flatten)]
    ask: AskRequest,
    /// Set it when your agent gets the files of an answer: their blocks come in
    /// `answers[].attachments` of your `harness::answer`. Without it an answer
    /// with files is refused. Defaults to false.
    #[serde(default, skip_serializing_if = "is_false")]
    takes_files: bool,
}

impl CardRequest {
    /// [`validate`] on the question, with a worker's card's own limits on a
    /// question's options, then [`CardObjects::validate`]. A worker opens no
    /// private form: one drawn from its words could ask for a key.
    pub fn validate(&self) -> Result<(), String> {
        if self.card.form.is_some() {
            return Err("form is a card of the harness's own; ask with secrets::form::ask".into());
        }
        validate_as(&self.ask, Asker::Worker)?;
        self.card.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AskRequest {
    /// 1-4 questions shown together on one card; the answer arrives as the
    /// user's next message, one line per question.
    #[schemars(length(min = 1, max = 4))]
    pub questions: Vec<AskQuestion>,
    /// What this decision concerns and what it blocks.
    #[serde(default, skip_serializing_if = "AskAbout::is_default")]
    pub about: AskAbout,
    /// Minutes until the expiry action runs. Omitted asks wait forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_min: Option<u64>,
    /// What to do at expiry. Defaults to leaving the question open and
    /// telling the agent that it must not decide for the user.
    #[serde(default, skip_serializing_if = "AskExpiry::is_block")]
    pub on_expiry: AskExpiry,
    /// Keep working while the question is open: your turn does not end on it,
    /// and the answer arrives as a user message, in this turn or as a new one.
    /// Set it only when useful work is left that no answer changes. Defaults
    /// to ending the turn on the question.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_working: bool,
    /// The worker hands files in an answer to its agent. Only a harness
    /// worker's card (`harness::ask::open`) says so; without it an answer
    /// with files is refused, never cut. A model's own ask always takes them.
    #[serde(default, skip_serializing_if = "is_false")]
    #[schemars(skip)]
    pub takes_files: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct AskAbout {
    /// The card this question concerns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    /// Cards whose work waits on this answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<String>,
    /// Classify the decision as `security` for credentials or permissions,
    /// `publish` for a release or deployment, `external_cost` for paid spend,
    /// or `data` for data access, migration, or deletion. Defaults to `scope`
    /// for other questions. As a sub-agent always name it: a question without
    /// one goes to the user, not to the agent that started you.
    #[serde(default)]
    pub class: AskClass,
    /// One paragraph explaining why the answer is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Whether the ask `args`, as the agent wrote them, name a plain class
/// ([`AskClass::is_plain`]). A missing class says nothing about what is at stake,
/// and reconciling the arguments may turn an unknown one into a plain one.
pub(crate) fn names_class(args: &Value) -> bool {
    args.pointer("/about/class")
        .is_some_and(|class| AskClass::deserialize(class).is_ok_and(AskClass::is_plain))
}

impl AskAbout {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskClass {
    Security,
    Publish,
    ExternalCost,
    Data,
    #[default]
    Scope,
    RunHealth,
    Routine,
}

impl AskClass {
    /// Nothing at stake that only the person may decide: no access,
    /// publishing, money or data.
    pub fn is_plain(self) -> bool {
        matches!(self, Self::Scope | Self::Routine | Self::RunHealth)
    }

    pub fn allows_expiry_answer(self) -> bool {
        matches!(self, Self::RunHealth | Self::Routine)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskExpiryBlock {
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AskExpiry {
    Answer { answer: String },
    Block(AskExpiryBlock),
}

impl Default for AskExpiry {
    fn default() -> Self {
        Self::Block(AskExpiryBlock::Block)
    }
}

impl AskExpiry {
    fn is_block(&self) -> bool {
        matches!(self, Self::Block(AskExpiryBlock::Block))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AskQuestion {
    /// Short label such as `Approach`, shown above the question; prefixes
    /// the answer line (`Approach: <label>`). No length limit: the card shows
    /// a long one with an ellipsis and the whole text on hover.
    #[schemars(length(min = 1))]
    pub header: String,
    /// The question, shown as a heading above the options. Lead with one
    /// complete question the user can answer without reading anything else:
    /// name what is decided (`Build the release notes now?`, `Which runner
    /// should builds use?`), never a bare fragment (`Build this?`, `OK?`). Any
    /// context after it is shown smaller and folds when long.
    #[schemars(length(min = 1))]
    pub question: String,
    /// Let the user pick several options (checkboxes) instead of one.
    #[serde(default)]
    pub multi_select: bool,
    /// 2-4 discrete choices; do not add an "Other" or "Something else" option,
    /// the UI adds a free-text one.
    #[schemars(length(min = 2, max = 4))]
    pub options: Vec<AskOption>,
    /// `false` when the question takes only its options: the card shows no
    /// free-text row and an answer with `other` is refused. Only a harness
    /// worker's card (`harness::ask::open`) may say so; it may also give a
    /// question no options, which makes it a free-text question, or up to
    /// [`MAX_CARD_OPTIONS`]. A model's `harness::ask` has no such field.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    #[schemars(skip)]
    pub free_text: bool,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AskOption {
    /// The choice as the user sees and sends it, 1-80 characters, unique
    /// within its question.
    #[schemars(length(min = 1, max = 80))]
    pub label: String,
    /// Optional one-line explanation shown under the label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional markdown, up to 4000 characters, that a client may show under
    /// the option: what choosing it looks like, such as a code snippet or a
    /// text mockup. Not every client shows it: label and description must be
    /// enough to choose by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 4000))]
    pub preview: Option<String>,
    /// Marks the agent's preferred choice. At most one option per question.
    #[serde(default, skip_serializing_if = "is_false")]
    pub recommended: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskStatus {
    /// The card is shown; the answer arrives as the user's next message.
    AwaitingAnswer,
}

/// What an accepted ask records as its result `details`: the card the UI
/// draws and the ids it uses to tell an open question from an answered one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AskResponse {
    pub status: AskStatus,
    /// The function-call id of this ask.
    pub question_id: String,
    pub session_id: String,
    /// The turn that asked; the question remains open if the session moves on.
    pub turn_id: String,
    /// The questions as shown, in request order.
    pub questions: Vec<AskQuestion>,
    #[serde(default, skip_serializing_if = "AskAbout::is_default")]
    pub about: AskAbout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_min: Option<u64>,
    #[serde(default, skip_serializing_if = "AskExpiry::is_block")]
    pub on_expiry: AskExpiry,
    /// The agent goes on while the question is open; absent when its turn
    /// ends on it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_working: bool,
    /// An answer may carry files (`attachments`); absent when it may not.
    #[serde(default, skip_serializing_if = "is_false")]
    pub takes_files: bool,
    /// A harness worker's v2 object (`harness::ask::open`); none on a
    /// model's ask.
    #[serde(flatten)]
    pub card: CardObjects,
}

/// Check a request against the `harness::ask` limits. The error names the
/// violated limit and the offending question index, so the model can fix
/// its arguments and call again.
pub fn validate(req: &AskRequest) -> Result<(), String> {
    validate_as(req, Asker::Model)
}

/// Who opens the card: a worker's may hold what a model's may not.
#[derive(Clone, Copy, PartialEq)]
enum Asker {
    Model,
    Worker,
}

fn validate_as(req: &AskRequest, asker: Asker) -> Result<(), String> {
    let count = req.questions.len();
    if !(MIN_QUESTIONS..=MAX_QUESTIONS).contains(&count) {
        return Err(format!(
            "questions must have {MIN_QUESTIONS}-{MAX_QUESTIONS} entries (got {count})"
        ));
    }
    for (qi, q) in req.questions.iter().enumerate() {
        validate_question(qi, q, asker)?;
    }
    let previews = req.questions.iter().flat_map(|q| &q.options);
    let chars: usize = previews
        .filter_map(|option| option.preview.as_ref())
        .map(|preview| preview.chars().count())
        .sum();
    if chars > MAX_CARD_PREVIEW_CHARS {
        return Err(format!(
            "the previews of one card must be at most {MAX_CARD_PREVIEW_CHARS} characters together (got {chars})"
        ));
    }
    if let Some(ticket) = &req.about.ticket {
        check_text("about.ticket", ticket, None)?;
        check_single_line("about.ticket", ticket)?;
    }
    for (index, block) in req.about.blocks.iter().enumerate() {
        let field = format!("about.blocks[{index}]");
        check_text(&field, block, None)?;
        check_single_line(&field, block)?;
    }
    if let Some(why) = &req.about.why {
        check_text("about.why", why, None)?;
        check_single_line("about.why", why)?;
    }
    if let Some(minutes) = req.expires_in_min {
        if minutes == 0 {
            return Err("expires_in_min must be greater than 0".into());
        }
        minutes
            .checked_mul(MILLIS_PER_MINUTE)
            .and_then(|ms| i64::try_from(ms).ok())
            .and_then(|ms| crate::types::message::AgentMessage::now_ms().checked_add(ms))
            .ok_or_else(|| "expires_in_min is too large to represent as a deadline".to_string())?;
    }
    if let AskExpiry::Answer { answer } = &req.on_expiry {
        let [question] = req.questions.as_slice() else {
            return Err("on_expiry.answer requires exactly one question".into());
        };
        if question.multi_select {
            return Err("on_expiry.answer requires a single-select question".into());
        }
        if !req.about.class.allows_expiry_answer() {
            return Err(
                "on_expiry.answer is only allowed for run_health or routine questions".into(),
            );
        }
        if !question
            .options
            .iter()
            .any(|option| option.label == *answer)
        {
            return Err("on_expiry.answer must match an option label exactly".into());
        }
    }
    Ok(())
}

fn validate_question(qi: usize, q: &AskQuestion, asker: Asker) -> Result<(), String> {
    let at = format!("questions[{qi}]");
    let header = format!("{at}.header");
    check_text(&header, &q.header, None)?;
    check_single_line(&header, &q.header)?;
    check_text(&format!("{at}.question"), &q.question, None)?;
    let count = q.options.len();
    match asker {
        Asker::Model if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&count) => {
            return Err(format!(
                "{at}.options must have {MIN_OPTIONS}-{MAX_OPTIONS} entries (got {count})"
            ));
        }
        Asker::Model if !q.free_text => {
            return Err(format!(
                "{at}.free_text is only for a harness worker's card"
            ));
        }
        Asker::Worker if count == 0 && !q.free_text => {
            return Err(format!("{at} needs options or free text"));
        }
        Asker::Worker if count != 0 && !(MIN_OPTIONS..=MAX_CARD_OPTIONS).contains(&count) => {
            return Err(format!(
                "{at}.options must have {MIN_OPTIONS}-{MAX_CARD_OPTIONS} entries, or none for a free-text question (got {count})"
            ));
        }
        _ => {}
    }
    if q.options.iter().filter(|option| option.recommended).count() > 1 {
        return Err(format!(
            "{at}.options may mark at most one option as recommended"
        ));
    }
    for (oi, opt) in q.options.iter().enumerate() {
        let field = format!("{at}.options[{oi}].label");
        check_text(&field, &opt.label, Some(MAX_LABEL_CHARS))?;
        check_single_line(&field, &opt.label)?;
        if let Some(preview) = &opt.preview {
            check_text(
                &format!("{at}.options[{oi}].preview"),
                preview,
                Some(MAX_PREVIEW_CHARS),
            )?;
        }
        let label = opt.label.trim();
        if let Some(first) = q.options[..oi]
            .iter()
            .position(|earlier| earlier.label.trim() == label)
        {
            return Err(format!(
                "{field} {label:?} duplicates {at}.options[{first}].label; labels must be unique within a question"
            ));
        }
    }
    Ok(())
}

/// Non-empty after trimming and, when `max` is set, at most `max` characters
/// (chars, not bytes: `ç` is one).
/// The card answers one line per question (`Header: Label`), so a header or
/// label with a line break would split one answer across several lines.
fn check_single_line(field: &str, value: &str) -> Result<(), String> {
    if value.contains(['\r', '\n']) {
        return Err(format!("{field} must not contain line breaks"));
    }
    Ok(())
}

fn check_text(field: &str, value: &str, max: Option<usize>) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if let Some(max) = max {
        let chars = value.chars().count();
        if chars > max {
            return Err(format!(
                "{field} must be at most {max} characters (got {chars})"
            ));
        }
    }
    Ok(())
}

/// Refusal for a turn that must deliver structured output: its reply is read
/// by a program, which cannot wait for an answer.
pub const NO_HUMAN_MESSAGE: &str = "harness::ask is not available in a structured-output turn: \
     nobody can answer it before the result is due; report blocked with your question instead";

/// Refusal for a second `harness::ask` in the same step.
pub const ONE_PER_STEP_MESSAGE: &str =
    "only one harness::ask per step; put all your questions (up to 4) in one call";

/// Whether a call to `function_id` in `namespace` is this harness's own
/// `harness::ask`, which the turn loop answers itself and which has no effect
/// outside the harness, not a function of that name somewhere else.
pub(crate) fn is_own_ask(function_id: &str, namespace: Option<&str>) -> bool {
    use crate::clients::engine::resolve_namespace;
    function_id == crate::functions::ASK_ID
        && resolve_namespace(function_id, namespace) == resolve_namespace(function_id, None)
}

/// Decide an in-turn `harness::ask`: the request to show, or the refusal
/// text for [`refused`]. Checked in order: someone to answer, one ask per
/// step, the argument shape, then [`validate`].
pub fn decide(
    has_output_contract: bool,
    already_asked: bool,
    args: &Value,
) -> Result<AskRequest, String> {
    if has_output_contract {
        return Err(NO_HUMAN_MESSAGE.into());
    }
    if already_asked {
        return Err(ONE_PER_STEP_MESSAGE.into());
    }
    let req: AskRequest = serde_json::from_value(args.clone())
        .map_err(|e| format!("invalid harness::ask arguments: {e}"))?;
    validate(&req)?;
    Ok(req)
}

/// The result of an accepted `harness::ask`: the card data for the UI in
/// `details` and, for the model, what happens until the answer arrives.
pub fn awaiting_result(
    session_id: &str,
    turn_id: &str,
    call_id: &str,
    req: &AskRequest,
) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(if req.keep_working {
            KEEP_WORKING_TEXT
        } else {
            AWAITING_TEXT
        })],
        is_error: false,
        details: serde_json::json!(AskResponse {
            status: AskStatus::AwaitingAnswer,
            question_id: call_id.to_owned(),
            session_id: session_id.to_owned(),
            turn_id: turn_id.to_owned(),
            questions: req.questions.clone(),
            about: req.about.clone(),
            expires_in_min: req.expires_in_min,
            on_expiry: req.on_expiry.clone(),
            keep_working: req.keep_working,
            takes_files: true,
            card: CardObjects::default(),
        }),
    }
}

/// How both texts of an accepted ask begin.
const SHOWN: &str = "The questions are now shown to the user as a card of options";

/// `result` for a sub-agent whose parent agent is asked first.
pub fn asked_of_agent(mut result: ResultData) -> ResultData {
    for block in &mut result.content {
        if let ContentBlock::Text { text } = block {
            *text = text.replacen(
                SHOWN,
                "The questions now go to the agent that started you, which answers them or shows them to the user",
                1,
            );
        }
    }
    result
}

/// What the model reads after an ask that ends its turn. It may read it in
/// the same turn too, when a message or a parked call brings it back first.
const AWAITING_TEXT: &str = "The questions are now shown to the user as a card of options. \
     Your turn ends on them. The answer arrives as the user's next message, one `Header: answer` \
     line per question; `(skipped)` there means that question got no answer. If the user \
     dismisses the card, you may get a notice naming its questions instead. \
     Do not repeat the questions in text. If you are called before the answer arrives, the \
     questions are still open: withdraw them with `harness::ask::withdraw` if they no longer \
     need an answer.";

/// What the model reads after an ask with `keep_working`.
const KEEP_WORKING_TEXT: &str = "The questions are now shown to the user as a card of options, \
     and your turn goes on. Work on what does not depend on the answer, and do not guess it. \
     The answer arrives as a user message, during this turn or after it, one `Header: answer` \
     line per question; `(skipped)` there means that question got no answer. If the user \
     dismisses the card, you may get a notice naming its questions instead. \
     Do not repeat the questions in text. When only work that needs the answer is left, end your \
     turn: the answer starts a new one. Withdraw the questions with `harness::ask::withdraw` if \
     they no longer need an answer.";

/// The `is_error` result for an `ask` that cannot be shown (invalid
/// arguments, no human to answer, a second ask in the step).
pub fn refused(reason: &str) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(reason)],
        is_error: true,
        details: Value::Null,
    }
}

/// Why a direct `harness::ask` call fails: only the turn loop can show a card
/// and end the turn on it.
pub const DIRECT_CALL_MESSAGE: &str =
    "harness::ask only works inside an agent turn: call it from a model turn, not directly";

/// The registered handler, reached only by a direct call (outside a turn,
/// or before the turn loop intercepts it).
pub async fn direct_handle(_req: AskRequest) -> Result<AskResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(DIRECT_CALL_MESSAGE.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn option(label: &str) -> AskOption {
        AskOption {
            label: label.into(),
            description: None,
            preview: None,
            recommended: false,
        }
    }

    fn question(header: &str, labels: &[&str]) -> AskQuestion {
        AskQuestion {
            header: header.into(),
            question: "Which one?".into(),
            multi_select: false,
            options: labels.iter().map(|label| option(label)).collect(),
            free_text: true,
        }
    }

    fn valid_question() -> AskQuestion {
        question("Approach", &["Pause", "End"])
    }

    fn request(questions: Vec<AskQuestion>) -> AskRequest {
        AskRequest {
            questions,
            about: AskAbout::default(),
            expires_in_min: None,
            on_expiry: AskExpiry::default(),
            keep_working: false,
            takes_files: false,
        }
    }

    fn contract_example() -> serde_json::Value {
        json!({ "questions": [ {
            "header": "Abordagem",
            "question": "Quando o agente pergunta, o turno pausa ou termina?",
            "multi_select": false,
            "options": [
                { "label": "Pausa o turno", "description": "Como AskUserQuestion" },
                { "label": "Encerra o turno", "description": "Resposta vira a próxima mensagem" }
            ] } ] })
    }

    #[test]
    fn accepts_the_contract_example() {
        let req: AskRequest = serde_json::from_value(contract_example()).unwrap();
        assert_eq!(req.questions.len(), 1);
        assert_eq!(req.questions[0].header, "Abordagem");
        assert_eq!(
            req.questions[0].options[1].description.as_deref(),
            Some("Resposta vira a próxima mensagem")
        );
        assert_eq!(validate(&req), Ok(()));
    }

    #[test]
    fn a_preview_is_bounded_markdown_of_its_option() {
        let with_preview = |preview: &str| {
            let mut req = request(vec![valid_question()]);
            req.questions[0].options[1].preview = Some(preview.into());
            req
        };
        let markdown = "```rust\nfn main() {}\n```\n\n- one\n- two";
        let req = with_preview(markdown);
        assert_eq!(validate(&req), Ok(()));
        assert_eq!(validate_as(&req, Asker::Worker), Ok(()));
        assert_eq!(
            awaiting_result("s", "t", "q", &req).details["questions"][0]["options"],
            json!([{ "label": "Pause" }, { "label": "End", "preview": markdown }])
        );

        // Characters, not bytes.
        assert_eq!(
            validate(&with_preview(&"ç".repeat(MAX_PREVIEW_CHARS))),
            Ok(())
        );
        assert_eq!(
            validate(&with_preview(&"x".repeat(MAX_PREVIEW_CHARS + 1))),
            Err(
                "questions[0].options[1].preview must be at most 4000 characters (got 4001)".into()
            )
        );
        // A worker's card may have 12 options a question, so the sum counts too.
        let mut full = with_preview(&"x".repeat(MAX_PREVIEW_CHARS));
        let option = full.questions[0].options[1].clone();
        full.questions[0].options = (0..MAX_CARD_OPTIONS)
            .map(|n| AskOption {
                label: format!("option {n}"),
                ..option.clone()
            })
            .collect();
        assert_eq!(validate_as(&full, Asker::Worker), Ok(()));
        full.questions.push(full.questions[0].clone());
        assert_eq!(
            validate_as(&full, Asker::Worker),
            Err(
                "the previews of one card must be at most 64000 characters together (got 96000)"
                    .into()
            )
        );
        assert_eq!(
            validate(&with_preview(" \n ")),
            Err("questions[0].options[1].preview must not be empty".into())
        );
    }

    // Prevents: a worker newer than this harness losing its card over an
    // option field this harness does not know.
    #[test]
    fn an_option_field_from_a_newer_worker_is_ignored() {
        let card: CardRequest = serde_json::from_value(json!({ "questions": [{
            "header": "H", "question": "Q?",
            "options": [{ "label": "a", "from_the_future": "x" }, { "label": "b" }]
        }] }))
        .unwrap();
        assert_eq!(card.validate(), Ok(()));
    }

    #[test]
    fn multi_select_defaults_false_and_description_is_optional() {
        let req: AskRequest = serde_json::from_value(json!({ "questions": [ {
            "header": "Canais",
            "question": "Onde avisar?",
            "options": [ { "label": "Console" }, { "label": "Slack" } ]
        } ] }))
        .unwrap();
        assert!(!req.questions[0].multi_select);
        assert_eq!(req.questions[0].options[0].description, None);
        assert!(!req.questions[0].options[0].recommended);
        assert_eq!(req.about, AskAbout::default());
        assert_eq!(req.about.class, AskClass::Scope);
        assert_eq!(req.expires_in_min, None);
        assert_eq!(req.on_expiry, AskExpiry::default());
        let wire = serde_json::to_value(&req).unwrap();
        assert!(
            !wire["questions"][0]["options"][0]
                .as_object()
                .unwrap()
                .contains_key("description")
        );
        for absent in ["about", "expires_in_min", "on_expiry"] {
            assert!(!wire.as_object().unwrap().contains_key(absent), "{wire}");
        }
        assert_eq!(validate(&req), Ok(()));
    }

    #[test]
    fn class_schema_tells_the_model_to_classify_escalated_questions() {
        let schema = serde_json::to_value(schemars::schema_for!(AskRequest)).unwrap();
        let description = schema["definitions"]["AskAbout"]["properties"]["class"]["description"]
            .as_str()
            .unwrap();

        for guidance in [
            "`security` for credentials or permissions",
            "`publish` for a release or deployment",
            "`external_cost` for paid spend",
            "`data` for data access, migration, or deletion",
            "Defaults to `scope`",
        ] {
            assert!(description.contains(guidance), "missing {guidance}");
        }
    }

    #[test]
    fn accepts_recommended_about_and_block_expiry() {
        let req: AskRequest = serde_json::from_value(json!({
            "questions": [{
                "header": "Builds",
                "question": "How should builds run?",
                "options": [
                    { "label": "Isolate", "recommended": true },
                    { "label": "Share" }
                ]
            }],
            "about": {
                "ticket": "KAN-597",
                "blocks": ["KAN-598"],
                "class": "security",
                "why": "The release needs a network boundary."
            },
            "expires_in_min": 30,
            "on_expiry": "block"
        }))
        .unwrap();

        assert_eq!(req.about.class, AskClass::Security);
        assert!(req.questions[0].options[0].recommended);
        assert_eq!(validate(&req), Ok(()));
        assert_eq!(serde_json::to_value(&req.on_expiry).unwrap(), "block");
    }

    #[test]
    fn rejects_two_recommended_options_in_one_question() {
        let req: AskRequest = serde_json::from_value(json!({ "questions": [{
            "header": "Builds",
            "question": "How should builds run?",
            "options": [
                { "label": "Isolate", "recommended": true },
                { "label": "Share", "recommended": true }
            ]
        }] }))
        .unwrap();

        assert_eq!(
            validate(&req),
            Err("questions[0].options may mark at most one option as recommended".into())
        );
    }

    #[test]
    fn about_values_are_non_empty_single_lines() {
        for wire in [
            json!({ "questions": [contract_example()["questions"][0].clone()], "about": { "ticket": " " } }),
            json!({ "questions": [contract_example()["questions"][0].clone()], "about": { "blocks": ["KAN-1\nKAN-2"] } }),
            json!({ "questions": [contract_example()["questions"][0].clone()], "about": { "why": "first\nsecond" } }),
        ] {
            let req: AskRequest = serde_json::from_value(wire).unwrap();
            assert!(validate(&req).is_err());
        }
    }

    #[test]
    fn accepts_a_valid_expiry_default_answer() {
        let req: AskRequest = serde_json::from_value(json!({
            "questions": [{
                "header": "Checks",
                "question": "What should happen if checks time out?",
                "options": [{ "label": "Retry unfinished" }, { "label": "Stop" }]
            }],
            "about": { "class": "run_health" },
            "expires_in_min": 30,
            "on_expiry": { "answer": "Retry unfinished" }
        }))
        .unwrap();

        assert_eq!(validate(&req), Ok(()));
    }

    #[test]
    fn rejects_invalid_expiry_default_answers_at_ask_time() {
        let cases = [
            (
                json!({
                    "questions": [
                        { "header": "One", "question": "One?", "options": [{"label":"Yes"},{"label":"No"}] },
                        { "header": "Two", "question": "Two?", "options": [{"label":"Yes"},{"label":"No"}] }
                    ],
                    "about": { "class": "routine" },
                    "on_expiry": { "answer": "Yes" }
                }),
                "on_expiry.answer requires exactly one question",
            ),
            (
                json!({
                    "questions": [{ "header": "One", "question": "One?", "multi_select": true,
                        "options": [{"label":"Yes"},{"label":"No"}] }],
                    "about": { "class": "routine" },
                    "on_expiry": { "answer": "Yes" }
                }),
                "on_expiry.answer requires a single-select question",
            ),
            (
                json!({
                    "questions": [{ "header": "One", "question": "One?",
                        "options": [{"label":"Yes"},{"label":"No"}] }],
                    "about": { "class": "security" },
                    "on_expiry": { "answer": "Yes" }
                }),
                "on_expiry.answer is only allowed for run_health or routine questions",
            ),
            (
                json!({
                    "questions": [{ "header": "One", "question": "One?",
                        "options": [{"label":"Yes"},{"label":"No"}] }],
                    "about": { "class": "routine" },
                    "on_expiry": { "answer": "yes" }
                }),
                "on_expiry.answer must match an option label exactly",
            ),
        ];

        for (wire, expected) in cases {
            let req: AskRequest = serde_json::from_value(wire).unwrap();
            assert_eq!(validate(&req), Err(expected.into()));
        }
    }

    #[test]
    fn expiry_minutes_must_be_positive_and_fit_milliseconds() {
        let mut req = request(vec![valid_question()]);
        req.expires_in_min = Some(0);
        assert_eq!(
            validate(&req),
            Err("expires_in_min must be greater than 0".into())
        );
        req.expires_in_min = Some(u64::MAX);
        assert_eq!(
            validate(&req),
            Err("expires_in_min is too large to represent as a deadline".into())
        );
    }

    #[test]
    fn accepts_the_boundaries() {
        // 4 questions, 4 options and an 80-char label, all multi-byte:
        // limits count characters, not bytes.
        let mut q = question(&"ç".repeat(16), &["a", "b", "c"]);
        q.options.push(option(&"é".repeat(80)));
        let req = request(vec![q.clone(), q.clone(), q.clone(), q]);
        assert_eq!(validate(&req), Ok(()));
    }

    #[test]
    fn rejects_zero_questions() {
        let err = validate(&request(vec![])).unwrap_err();
        assert!(err.contains("1-4"), "{err}");
        assert!(err.contains("got 0"), "{err}");
    }

    #[test]
    fn rejects_five_questions() {
        let err = validate(&request(vec![valid_question(); 5])).unwrap_err();
        assert!(err.contains("1-4"), "{err}");
        assert!(err.contains("got 5"), "{err}");
    }

    #[test]
    fn rejects_one_option() {
        let req = request(vec![valid_question(), question("Solo", &["only"])]);
        let err = validate(&req).unwrap_err();
        assert!(err.contains("questions[1].options"), "{err}");
        assert!(err.contains("2-4"), "{err}");
        assert!(err.contains("got 1"), "{err}");
    }

    #[test]
    fn rejects_five_options() {
        let req = request(vec![question("Many", &["a", "b", "c", "d", "e"])]);
        let err = validate(&req).unwrap_err();
        assert!(err.contains("questions[0].options"), "{err}");
        assert!(err.contains("2-4"), "{err}");
        assert!(err.contains("got 5"), "{err}");
    }

    #[test]
    fn accepts_a_long_header() {
        // The header has no length limit: the card truncates it with an
        // ellipsis and shows the whole text on hover.
        let req = request(vec![
            valid_question(),
            question(&"ç".repeat(64), &["a", "b"]),
        ]);
        assert_eq!(validate(&req), Ok(()));
    }

    #[test]
    fn rejects_an_empty_header() {
        let err = validate(&request(vec![question("  ", &["a", "b"])])).unwrap_err();
        assert!(err.contains("questions[0].header"), "{err}");
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn rejects_line_breaks_in_header_and_label() {
        for header in ["Plan\nOwner", "Plan\rOwner"] {
            let err = validate(&request(vec![question(header, &["a", "b"])])).unwrap_err();
            assert!(err.contains("questions[0].header"), "{err}");
            assert!(err.contains("line break"), "{err}");
        }
        let err = validate(&request(vec![question("Plan", &["a", "b\nc"])])).unwrap_err();
        assert!(err.contains("questions[0].options[1].label"), "{err}");
        assert!(err.contains("line break"), "{err}");
    }

    #[test]
    fn rejects_empty_question_text() {
        let mut q = valid_question();
        q.question = String::new();
        let err = validate(&request(vec![valid_question(), q])).unwrap_err();
        assert!(err.contains("questions[1].question"), "{err}");
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn rejects_an_empty_label() {
        let err = validate(&request(vec![question("Pick", &["a", ""])])).unwrap_err();
        assert!(err.contains("questions[0].options[1].label"), "{err}");
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn rejects_an_81_char_label() {
        let long = "é".repeat(81);
        let req = request(vec![valid_question(), question("Pick", &["a", &long])]);
        let err = validate(&req).unwrap_err();
        assert!(err.contains("questions[1].options[1].label"), "{err}");
        assert!(err.contains("80"), "{err}");
    }

    #[test]
    fn rejects_duplicate_labels_within_a_question() {
        let req = request(vec![question("Pick", &["Same", "Other", "Same"])]);
        let err = validate(&req).unwrap_err();
        assert!(err.contains("questions[0].options[2].label"), "{err}");
        assert!(err.contains("unique"), "{err}");
    }

    #[test]
    fn allows_the_same_label_in_different_questions() {
        let req = request(vec![
            question("First", &["Yes", "No"]),
            question("Second", &["Yes", "No"]),
        ]);
        assert_eq!(validate(&req), Ok(()));
    }

    fn only_text(result: &ResultData) -> &str {
        assert_eq!(result.content.len(), 1, "{:?}", result.content);
        match &result.content[0] {
            ContentBlock::Text { text } => text,
            other => panic!("expected one text block, got {other:?}"),
        }
    }

    #[test]
    fn awaiting_result_carries_the_card_in_details() {
        // The second question omits multi_select and descriptions: the wire
        // shape fills the default and leaves descriptions out.
        let req: AskRequest = serde_json::from_value(json!({ "questions": [
            {
                "header": "Abordagem",
                "question": "Quando o agente pergunta, o turno pausa ou termina?",
                "multi_select": false,
                "options": [
                    { "label": "Pausa o turno", "description": "Como AskUserQuestion" },
                    { "label": "Encerra o turno", "description": "Resposta vira a próxima mensagem" }
                ]
            },
            {
                "header": "Canais",
                "question": "Onde avisar?",
                "options": [ { "label": "Console" }, { "label": "Slack" } ]
            }
        ] }))
        .unwrap();

        let result = awaiting_result("sess_1", "turn_3", "call_7", &req);

        assert!(!result.is_error);
        assert_eq!(
            result.details,
            json!({
                "status": "awaiting_answer",
                "question_id": "call_7",
                "session_id": "sess_1",
                "turn_id": "turn_3",
                "questions": [
                    {
                        "header": "Abordagem",
                        "question": "Quando o agente pergunta, o turno pausa ou termina?",
                        "multi_select": false,
                        "options": [
                            { "label": "Pausa o turno", "description": "Como AskUserQuestion" },
                            { "label": "Encerra o turno", "description": "Resposta vira a próxima mensagem" }
                        ]
                    },
                    {
                        "header": "Canais",
                        "question": "Onde avisar?",
                        "multi_select": false,
                        "options": [ { "label": "Console" }, { "label": "Slack" } ]
                    }
                ],
                "takes_files": true
            })
        );
    }

    #[test]
    fn awaiting_result_carries_the_open_question_metadata() {
        let req: AskRequest = serde_json::from_value(json!({
            "questions": [{
                "header": "Checks",
                "question": "What should happen?",
                "options": [
                    { "label": "Retry", "recommended": true },
                    { "label": "Stop" }
                ]
            }],
            "about": { "ticket": "KAN-1", "class": "routine", "why": "Keep CI moving." },
            "expires_in_min": 5,
            "on_expiry": { "answer": "Retry" }
        }))
        .unwrap();

        let details = awaiting_result("sess_1", "turn_1", "call_1", &req).details;
        assert_eq!(details["about"]["ticket"], "KAN-1");
        assert_eq!(details["about"]["class"], "routine");
        assert_eq!(details["questions"][0]["options"][0]["recommended"], true);
        assert_eq!(details["expires_in_min"], 5);
        assert_eq!(details["on_expiry"]["answer"], "Retry");
    }

    #[test]
    fn awaiting_result_tells_the_model_the_question_stays_open() {
        let req = request(vec![valid_question()]);
        let result = awaiting_result("sess_1", "turn_3", "call_7", &req);
        let text = only_text(&result).to_lowercase();
        for phrase in [
            "shown to the user",
            "card of options",
            "next message",
            "(skipped)",
            "dismiss",
            "do not repeat the questions",
            "your turn ends on them",
            "withdraw",
        ] {
            assert!(text.contains(phrase), "missing {phrase:?} in {text:?}");
        }
        for untrue in [
            "keep working",
            "your turn goes on",
            "decide that one",
            "judgement",
        ] {
            assert!(!text.contains(untrue), "{untrue:?} in {text:?}");
        }
        assert!(result.details.get("keep_working").is_none());
    }

    // Prevents: an ask that keeps the turn going telling the model its turn
    // ends, and the card not saying that the agent goes on.
    #[test]
    fn a_keep_working_ask_says_so_to_the_model_and_on_the_card() {
        let mut args = contract_example();
        args["keep_working"] = json!(true);
        let req = decide(false, false, &args).unwrap();
        let result = awaiting_result("sess_1", "turn_3", "call_7", &req);
        assert_eq!(result.details["keep_working"], true);
        assert_eq!(result.details["status"], "awaiting_answer");
        let text = only_text(&result).to_lowercase();
        for phrase in [
            "your turn goes on",
            "during this turn or after it",
            "(skipped)",
            "do not repeat the questions",
            "withdraw",
        ] {
            assert!(text.contains(phrase), "missing {phrase:?} in {text:?}");
        }
        assert!(!text.contains("your turn ends on them"), "{text}");
    }

    #[test]
    fn a_sub_agent_reads_that_its_parent_is_asked_first() {
        for keep_working in [false, true] {
            let req = AskRequest {
                keep_working,
                ..request(vec![valid_question()])
            };
            let shown = awaiting_result("sess_1", "turn_3", "call_7", &req);
            assert!(only_text(&shown).starts_with(SHOWN));
            let asked = asked_of_agent(shown.clone());
            assert!(!only_text(&asked).contains(SHOWN), "{asked:?}");
            assert!(only_text(&asked).contains("the agent that started you"));
            assert_eq!(asked.details, shown.details);
        }
    }

    #[test]
    fn refused_is_an_error_carrying_the_reason() {
        let reason = "no human is available to answer; report blocked";
        let result = refused(reason);
        assert!(result.is_error);
        assert_eq!(only_text(&result), reason);
        assert_eq!(result.details, json!(null));
    }

    #[tokio::test]
    async fn a_direct_call_is_refused_outside_an_agent_turn() {
        let err = direct_handle(request(vec![valid_question()]))
            .await
            .unwrap_err();
        assert_eq!(
            err,
            HarnessError::InvalidRequest(
                "harness::ask only works inside an agent turn: call it from a model turn, not directly"
                    .into()
            )
        );
        assert!(
            err.to_string().starts_with("harness/invalid_request: "),
            "{err}"
        );
        assert!(
            err.to_string().contains("only works inside an agent turn"),
            "{err}"
        );
    }

    #[test]
    fn decide_refuses_a_structured_output_turn() {
        assert_eq!(
            decide(true, false, &contract_example()),
            Err(NO_HUMAN_MESSAGE.to_string())
        );
    }

    #[test]
    fn decide_refuses_a_second_ask_in_the_step() {
        assert_eq!(
            decide(false, true, &contract_example()),
            Err(
                "only one harness::ask per step; put all your questions (up to 4) in one call"
                    .to_string()
            )
        );
    }

    #[test]
    fn decide_names_the_serde_error_for_malformed_arguments() {
        let err = decide(false, false, &json!({ "questions": "not a list" })).unwrap_err();
        assert!(err.starts_with("invalid harness::ask arguments: "), "{err}");
        assert!(err.contains("invalid type"), "{err}");
        let err = decide(false, false, &json!({})).unwrap_err();
        assert!(err.contains("missing field `questions`"), "{err}");
    }

    #[test]
    fn decide_returns_the_validation_message_for_broken_limits() {
        assert_eq!(
            decide(false, false, &json!({ "questions": [] })),
            Err("questions must have 1-4 entries (got 0)".to_string())
        );
    }

    #[test]
    fn decide_accepts_a_valid_request_at_the_top_level() {
        let req = decide(false, false, &contract_example()).unwrap();
        assert_eq!(
            req,
            serde_json::from_value::<AskRequest>(contract_example()).unwrap()
        );
    }

    fn card_request(extra: serde_json::Value) -> CardRequest {
        let mut value = json!({"questions":[{"header":"Permission","question":"Run npm test",
            "options":[{"label":"Allow once"},{"label":"Deny"}]}],"about":{"class":"security"}});
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    // Prevents: a worker's v2 card losing its object between harness::ask::open
    // and the entry every client reads (permission-requests D9, P4).
    #[test]
    fn a_card_request_keeps_its_v2_object_as_given() {
        let permission = json!({"v": 2, "kind": "shell", "plain": "Run npm test in acme-web",
            "risk": {"level": "normal", "marks": []}, "future_field": {"kept": true}});
        let req = card_request(json!({ "permission": permission }));
        assert_eq!(req.ask.questions[0].header, "Permission");
        assert_eq!(
            req.card
                .permission
                .as_ref()
                .map(|p| Value::Object(p.clone())),
            Some(permission.clone())
        );
        assert_eq!(req.validate(), Ok(()));
        // And it serializes back flat, next to the question.
        let wire = serde_json::to_value(&req).unwrap();
        assert_eq!(wire["permission"], permission);
        assert!(wire.get("trust").is_none() && wire.get("terminal").is_none());
    }

    // Prevents: a model's harness::ask posing as a permission or trust card: its
    // tool schema has no such fields, and the fields it sends are dropped.
    #[test]
    fn a_models_ask_cannot_carry_a_card_object() {
        let schema = crate::surface::schema_value::<AskRequest>();
        for field in ["permission", "trust", "terminal"] {
            assert!(schema["properties"].get(field).is_none(), "{field}");
        }
        let req = decide(
            false,
            false,
            &json!({"questions": [{"header": "Permission", "question": "Run ls?",
                "options": [{"label": "Allow once"}, {"label": "Deny"}]}],
                "permission": {"v": 2, "plain": "Run ls"}}),
        )
        .unwrap();
        let result = awaiting_result("s", "t", "q", &req);
        assert!(
            result.details.get("permission").is_none(),
            "{}",
            result.details
        );
    }

    fn form_card(question: serde_json::Value) -> Result<(), String> {
        let mut question = question;
        let fields = question.as_object_mut().unwrap();
        fields.insert("header".into(), json!("Replicas"));
        fields.insert("question".into(), json!("How many replicas?"));
        card_request(json!({"questions": [question]})).validate()
    }

    fn labels(count: usize) -> serde_json::Value {
        (0..count)
            .map(|i| json!({"label": format!("Option {i}")}))
            .collect()
    }

    // Prevents: a harness worker's form (a text or number field, a long list,
    // a yes or no) having no card to show, so its agent's question goes unanswered.
    #[test]
    fn a_workers_card_takes_a_text_question_a_long_list_and_a_choice_without_free_text() {
        assert_eq!(form_card(json!({"options": []})), Ok(()));
        assert_eq!(
            form_card(json!({"options": labels(MAX_CARD_OPTIONS)})),
            Ok(())
        );
        assert_eq!(
            form_card(json!({"options": labels(2), "free_text": false})),
            Ok(())
        );
        assert_eq!(
            form_card(json!({"options": labels(MAX_CARD_OPTIONS + 1)})),
            Err("questions[0].options must have 2-12 entries, or none for a free-text question (got 13)".into())
        );
        assert_eq!(
            form_card(json!({"options": labels(1)})),
            Err("questions[0].options must have 2-12 entries, or none for a free-text question (got 1)".into())
        );
        assert_eq!(
            form_card(json!({"options": [], "free_text": false})),
            Err("questions[0] needs options or free text".into())
        );
    }

    // Prevents: the model's own question card changing with the workers': it
    // keeps 2-4 options and its free-text row, and its schema names no new field.
    #[test]
    fn a_models_ask_keeps_its_options_and_its_free_text() {
        let schema = crate::surface::schema_value::<AskRequest>();
        assert!(!schema.to_string().contains("free_text"), "{schema}");
        let ask = |question: serde_json::Value| {
            let mut question = question;
            let fields = question.as_object_mut().unwrap();
            fields.insert("header".into(), json!("Replicas"));
            fields.insert("question".into(), json!("How many replicas?"));
            decide(false, false, &json!({"questions": [question]}))
        };
        assert_eq!(
            ask(json!({"options": []})),
            Err("questions[0].options must have 2-4 entries (got 0)".into())
        );
        assert_eq!(
            ask(json!({"options": labels(5)})),
            Err("questions[0].options must have 2-4 entries (got 5)".into())
        );
        assert_eq!(
            ask(json!({"options": labels(2), "free_text": false})),
            Err("questions[0].free_text is only for a harness worker's card".into())
        );
    }

    // Prevents: every stored and sent card growing a field that says nothing.
    #[test]
    fn free_text_is_written_only_when_off() {
        let on = serde_json::to_value(valid_question()).unwrap();
        assert!(on.get("free_text").is_none(), "{on}");
        let mut off = valid_question();
        off.free_text = false;
        assert_eq!(serde_json::to_value(off).unwrap()["free_text"], false);
    }

    // Prevents: one card carrying two kinds at once, or an object large enough
    // to bloat every ask event and list (permission-requests D10).
    #[test]
    fn a_card_takes_one_object_of_at_most_16_kib() {
        let two = card_request(json!({"permission": {"v": 2}, "terminal": {"v": 1}}));
        assert_eq!(
            two.validate(),
            Err(
                "a card carries at most one of permission, trust, terminal and held_message (got permission, terminal)"
                    .into()
            )
        );
        // 16 KiB exactly passes; one byte more is refused.
        let fill = |len: usize| "x".repeat(len - r#"{"v":2,"d":""}"#.len());
        let at_cap = card_request(json!({"trust": {"v": 2, "d": fill(MAX_CARD_OBJECT_BYTES)}}));
        assert_eq!(at_cap.validate(), Ok(()));
        let over = card_request(json!({"trust": {"v": 2, "d": fill(MAX_CARD_OBJECT_BYTES + 1)}}));
        assert_eq!(
            over.validate(),
            Err(format!(
                "trust must be at most {MAX_CARD_OBJECT_BYTES} bytes as JSON (got {})",
                MAX_CARD_OBJECT_BYTES + 1
            ))
        );
        // A non-object is a type error, before any limit.
        let err = serde_json::from_value::<CardRequest>(json!({"questions": [], "terminal": "x"}))
            .unwrap_err();
        assert!(err.to_string().contains("invalid type"), "{err}");
        // The question's own limits still apply.
        assert_eq!(
            card_request(json!({"questions": []})).validate(),
            Err("questions must have 1-4 entries (got 0)".to_string())
        );
    }
}
