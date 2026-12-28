//! `harness::ask::secret` — the agent asks the person for a password, a key or
//! a token that one command needs.
//!
//! The card says what is needed, why, and for which command. The client gives
//! what the person types to the `secrets` worker and tells the harness only
//! that it is saved; the agent is given a reference, not the value. Nothing here
//! has a place for the value itself. This module owns the request, its
//! checks, the card and what the agent reads: no engine, no I/O.
//! [`crate::ask_store::secret`] opens, settles and closes the card.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::ask::AskStatus;
use crate::call::ResultData;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;

pub mod failed_call;

pub const ID: &str = "harness::ask::secret";
pub const DESC: &str = "Ask the user for a password, a key or a token for one command: they enter it on a card, and \
     you get a `secret://` reference, not the value. Never ask for one in the chat or with \
     `harness::ask`, and never write one into this call. Say in `label` what it is and in `reason` what for. \
     `command` is the one `shell::exec` call it is for, and each of `fields` a variable of that call; do not \
     make the command print it. Your turn ends on the card, or goes on with `keep_working: true`. Not available to \
     sub-agents, side chats, structured-output or automated turns.";

/// Most values one card asks for.
pub const MAX_FIELDS: usize = 8;
/// Longest label, field label or placeholder, in characters.
pub const MAX_LABEL_CHARS: usize = 80;
/// Longest reason, in characters.
pub const MAX_REASON_CHARS: usize = 500;
/// Longest link, in bytes.
pub const MAX_URL_BYTES: usize = 2_048;
/// Largest command, as compact JSON: what `secrets::once::set` keeps of it.
pub const MAX_COMMAND_BYTES: usize = 16 * 1024;
/// How long a card may stay open, in minutes.
pub const MAX_TIMEOUT_MIN: u64 = 60;
const DEFAULT_TIMEOUT_MIN: u64 = 10;

/// What the agent asks for. An argument it does not know is refused, without
/// being repeated.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretRequest {
    /// What you need, such as `npm token`: the card's title, 1-80 characters.
    #[schemars(length(min = 1, max = 80))]
    pub label: String,
    /// What it is for, in a sentence or two the user can decide by.
    #[schemars(length(min = 1, max = 500))]
    pub reason: String,
    /// The page where the user can make or find it (`http` or `https`).
    #[serde(default)]
    pub url: Option<String>,
    /// The one `shell::exec` call the value is for, exactly as you will make
    /// it: no other command, argument or folder gets it.
    pub command: SecretCommand,
    /// 1-8 values entered together, one for each variable the command needs.
    #[schemars(length(min = 1, max = 8))]
    pub fields: Vec<SecretField>,
    /// Minutes until the card closes unanswered, 1-60.
    #[serde(default = "default_timeout")]
    #[schemars(range(min = 1, max = 60))]
    pub timeout_min: u64,
    /// Keep working while the card is open: your turn does not end on it.
    #[serde(default)]
    pub keep_working: bool,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT_MIN
}

/// One value the card asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretField {
    /// The variable of the command the value goes into, such as `NPM_TOKEN`: a
    /// capital or `_`, then capitals, digits or `_`, at most 32 characters.
    pub name: String,
    /// What the user reads above it, 1-80 characters.
    #[schemars(length(min = 1, max = 80))]
    pub label: String,
    /// An example shown while it is empty. Never a real value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Hide what is typed. `false` for a user name or an address.
    #[serde(default = "yes")]
    pub secret: bool,
    /// The user may leave it empty.
    #[serde(default)]
    pub optional: bool,
}

fn yes() -> bool {
    true
}

/// A command as `shell::exec` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretCommand {
    /// The program alone.
    pub command: String,
    /// Every argument on its own; `[]` for none.
    pub args: Vec<String>,
    /// The folder it runs in, as an absolute path.
    pub cwd: String,
}

/// The card as its entry carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretCard {
    pub label: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub fields: Vec<SecretField>,
    /// The worker that may fetch it, as the engine names its connection: the one
    /// that ran `shell::exec` when the card was opened.
    pub reader: String,
    /// When the card closes unanswered (epoch ms).
    pub expires_at: i64,
    /// The failed call the person opened the card for (`harness::ask::secret-for`).
    /// The agent didn't ask then, and hears of the card only when it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_call: Option<String>,
    /// The reference of each saved field, only until the agent is told.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refs: BTreeMap<String, String>,
    /// In no copy of the entry: only the stored row has it, and
    /// `harness::ask::secret-card` answers it.
    #[serde(skip)]
    pub call: Option<SecretCall>,
}

/// What a card's value is saved under, and for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretCall {
    /// The id the client saves under (`secrets::once::set`), made by the
    /// harness: 32 hex characters.
    pub request_id: String,
    pub command: SecretCommand,
}

/// Which card `harness::ask::secret-card` is asked for.
// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SecretCardRequest {
    pub session_id: String,
    pub question_id: String,
}

/// What the console saves an open card's value with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SecretCardResponse {
    /// The id to save it under (`secrets::once::set`).
    pub request_id: String,
    /// The one command it is for.
    pub command: SecretCommand,
    /// The worker that runs `shell::exec` now, as the engine names its
    /// connection; null when none does, or it takes no `secret_env`.
    pub reader: Option<String>,
    /// When the card closes unanswered (epoch ms).
    pub expires_at: i64,
}

/// What an accepted request records as its result `details`. The card itself is
/// on the ask entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretResponse {
    pub status: AskStatus,
    /// The function-call id of this request.
    pub question_id: String,
    pub session_id: String,
    pub turn_id: String,
    /// The agent goes on while the card is open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_working: bool,
    pub secret: SecretTitle,
}

/// What a chat calls the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretTitle {
    pub label: String,
}

/// How the card was answered. The harness asks the `secrets` worker what is
/// saved, so nothing about the value belongs here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretAnswer {
    /// `true`: it was saved under the card's `request_id`.
    pub saved: bool,
}

/// `T` read from a call's arguments; a refusal says what is wrong but repeats
/// nothing of them, since they may hold what a person typed.
pub(crate) struct Quiet<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Quiet<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        read(Value::deserialize(deserializer)?)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

impl<T: JsonSchema> JsonSchema for Quiet<T> {
    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }
}

fn read<T: DeserializeOwned>(mut arguments: Value) -> Result<T, String> {
    if let Some(arguments) = arguments.as_object_mut() {
        // The engine's stamp on a worker's call, not an argument.
        arguments.remove("_caller_worker_id");
    }
    serde_json::from_value(arguments).map_err(|error| without_input(&error.to_string()))
}

/// A serde error without what it quotes of the input: `invalid type: string
/// "…", expected a sequence` becomes `invalid type, expected a sequence`.
fn without_input(error: &str) -> String {
    // It names the field this harness misses.
    if error.starts_with("missing field") {
        return error.to_owned();
    }
    let Some(quoted) = error.find([':', '`', '"']) else {
        return error.to_owned();
    };
    let kind = error[..quoted].trim_end();
    let expected = error[quoted..].rfind(", expected ");
    let expected = expected.map_or("", |at| &error[quoted + at..]);
    format!("{kind}{expected}")
}

/// Refusal where no person can enter anything.
pub const NO_PERSON_MESSAGE: &str = "harness::ask::secret needs a person to enter the secret, and none is attached \
     here (a sub-agent, a side chat, a structured-output or an automated turn). Do not ask for it in the chat: \
     report blocked and name the secret you need.";

/// Refusal for a second card in the same step.
pub const ONE_PER_STEP_MESSAGE: &str =
    "only one card per step: ask for the secret again in your next step";

/// Refusal while the chat has such a card open.
pub const ONE_OPEN_MESSAGE: &str = "A card for a secret is already open in this chat. Wait until it is closed before \
     you ask for another, or withdraw it with `harness::ask::withdraw`.";

/// Refusal while a card is open that the user opened ([`failed_call`]): it is
/// theirs, and the agent hears of it only when it is saved.
pub const USERS_CARD_MESSAGE: &str = "The user has a card for a secret open that they opened themselves, for a \
     command that failed. Do not wait for it and do not ask in the chat: go on with what does not need the \
     secret, then end your turn. You get a message if they save it.";

/// Refusal where the `secrets` worker cannot take a value for one use.
pub const UNAVAILABLE_MESSAGE: &str = "A secret cannot be asked for here: the secrets worker is not running, or is too \
     old for it. Do not ask for it in the chat: report blocked and name the secret you need.";

/// Refusal where `shell::exec` cannot take a secret.
pub const NO_SHELL_MESSAGE: &str = "A secret cannot be asked for here: no worker runs shell::exec, or it \
     takes no `secret_env`. Do not ask for it in the chat: report blocked and name the secret you need.";

/// Decide an in-turn `harness::ask::secret`: the request, or the refusal text.
/// Checked in order: someone to answer, one card per step, the arguments.
/// What needs the engine is [`crate::ask_store::secret::open`]'s to check.
pub fn decide(
    depth: u32,
    has_output_contract: bool,
    already_asked: bool,
    args: &Value,
) -> Result<SecretRequest, String> {
    if depth > 0 || has_output_contract {
        return Err(NO_PERSON_MESSAGE.into());
    }
    if already_asked {
        return Err(ONE_PER_STEP_MESSAGE.into());
    }
    let req: SecretRequest =
        read(args.clone()).map_err(|error| format!("invalid {ID} arguments: {error}"))?;
    req.validate()?;
    Ok(req)
}

impl SecretRequest {
    /// The limits of a request. The error names the field, never its content.
    pub fn validate(&self) -> Result<(), String> {
        check_line("label", &self.label, MAX_LABEL_CHARS)?;
        check_text("reason", &self.reason, MAX_REASON_CHARS)?;
        if let Some(url) = &self.url {
            check_url(url)?;
        }
        self.command.validate()?;
        if !(1..=MAX_FIELDS).contains(&self.fields.len()) {
            return Err(format!(
                "fields must have 1-{MAX_FIELDS} entries (got {})",
                self.fields.len()
            ));
        }
        let mut names = BTreeSet::new();
        for (at, field) in self.fields.iter().enumerate() {
            field.validate(&format!("fields[{at}]"))?;
            if !names.insert(field.name.as_str()) {
                return Err(format!("fields[{at}].name is already another field's"));
            }
        }
        if !(1..=MAX_TIMEOUT_MIN).contains(&self.timeout_min) {
            return Err(format!("timeout_min must be 1-{MAX_TIMEOUT_MIN}"));
        }
        Ok(())
    }

    /// The card this request opens under `request_id`, for the worker `reader`,
    /// until `expires_at`.
    pub fn into_card(self, request_id: String, reader: String, expires_at: i64) -> SecretCard {
        SecretCard {
            label: self.label,
            reason: self.reason,
            url: self.url,
            fields: self.fields,
            reader,
            expires_at,
            for_call: None,
            refs: BTreeMap::new(),
            call: Some(SecretCall {
                request_id,
                command: self.command,
            }),
        }
    }
}

impl SecretField {
    fn validate(&self, at: &str) -> Result<(), String> {
        // Only the form: `shell::exec` refuses the variables it sets no secret
        // into before it reads one.
        let word = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
        let named = (1..=32).contains(&self.name.len())
            && self.name.bytes().all(word)
            && !self.name.starts_with(|c: char| c.is_ascii_digit());
        if !named || holds_key(&self.name) {
            return Err(format!(
                "{at}.name must be a variable of the command, such as NPM_TOKEN: a capital or `_`, then \
                 capitals, digits or `_`, at most 32 characters"
            ));
        }
        check_line(&format!("{at}.label"), &self.label, MAX_LABEL_CHARS)?;
        match &self.placeholder {
            Some(text) => check_line(&format!("{at}.placeholder"), text, MAX_LABEL_CHARS),
            None => Ok(()),
        }
    }
}

impl SecretCommand {
    fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("command.command must not be empty".into());
        }
        if !std::path::Path::new(&self.cwd).is_absolute() {
            return Err("command.cwd must be an absolute path".into());
        }
        let bytes = serde_json::to_vec(self).map_or(usize::MAX, |json| json.len());
        if bytes > MAX_COMMAND_BYTES {
            return Err(format!(
                "command must be at most {MAX_COMMAND_BYTES} bytes as JSON (got {bytes})"
            ));
        }
        // Only a known kind of key: a commit or a digest is as long as one.
        let mut texts = std::iter::once(&self.command).chain(&self.args);
        if texts.any(|text| words(text).any(is_known_key)) {
            return Err(key_message("command"));
        }
        Ok(())
    }
}

fn check_line(field: &str, value: &str, max: usize) -> Result<(), String> {
    if value.contains(['\r', '\n']) {
        return Err(format!("{field} must not contain line breaks"));
    }
    check_text(field, value, max)
}

fn check_text(field: &str, value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    let chars = value.chars().count();
    if chars > max {
        return Err(format!(
            "{field} must be at most {max} characters (got {chars})"
        ));
    }
    if holds_key(value) {
        return Err(key_message(field));
    }
    Ok(())
}

fn key_message(field: &str) -> String {
    format!("{field} looks like it holds a key: say what is needed, and never write a secret here")
}

/// `http` or `https` with a host and no user or password in it.
fn check_url(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let host = rest.and_then(|rest| rest.split(['/', '?', '#']).next());
    let plain = !url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\');
    if !plain
        || url.len() > MAX_URL_BYTES
        || host.is_none_or(|host| host.is_empty() || host.starts_with(':') || host.contains('@'))
    {
        return Err(format!(
            "url must be an http or https link of at most {MAX_URL_BYTES} bytes, with no user or password in it"
        ));
    }
    if holds_key(url) {
        return Err(key_message("url"));
    }
    Ok(())
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+')))
}

/// Whether some word of `text` reads like a credential: a known kind of key,
/// or a long run of letters and digits. After `credential_like` in
/// `iii-cloud/src/console.rs`, for words in a sentence or a link.
fn holds_key(text: &str) -> bool {
    text.contains("-----BEGIN") || words(text).any(|word| is_known_key(word) || is_token(word))
}

fn is_known_key(word: &str) -> bool {
    word.len() >= 16
        && [
            "sk-",
            "sk_live_",
            "rk_live_",
            "ghp_",
            "gho_",
            "ghs_",
            "github_pat_",
            "glpat-",
            "npm_",
            "xoxb-",
            "xoxp-",
            "AKIA",
            "eyJ",
        ]
        .iter()
        .any(|prefix| word.starts_with(prefix))
}

/// A long word with a long part of letters and digits: not a slug, whose parts
/// are words, nor a UUID.
fn is_token(word: &str) -> bool {
    word.len() >= 32
        && word.split(['-', '_']).any(|part| {
            part.len() >= 20
                && part.bytes().any(|b| b.is_ascii_digit())
                && part.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

/// What the model reads once the card is shown.
const AWAITING_TEXT: &str = "The card is now shown to the user, who enters the secret there. You get a message \
     with a reference to use, not the value; when the card closes without one, you may get one that says so. Any other message does not close \
     it; stopping you does. Do not ask for the secret in the chat.";
const TURN_ENDS_TEXT: &str = " Your turn ends on the card.";
const TURN_GOES_ON_TEXT: &str =
    " Your turn goes on: work on what does not need the secret, then end it.";

/// What the entry of an answered card says, in place of the references.
pub(crate) const SAVED_TEXT: &str = "The user saved the secret.";
/// What the agent reads when the user declined.
pub(crate) const DECLINED_TEXT: &str = "The user declined to enter the secret. Do not ask for it in the chat. Go on \
     without it, or say what is blocked.";
/// What it reads when nobody answered in time.
pub(crate) const TIMED_OUT_TEXT: &str = "The secret was not entered in time, and the card is closed. Do not ask for it \
     in the chat. If you still need it, you may ask once more with `harness::ask::secret`.";
/// What the entry of a card says that closed without telling the agent.
pub(crate) const CLOSED_TEXT: &str =
    "The card was closed and no secret was saved. Do not ask for it in the chat.";

impl SecretCard {
    /// What the agent reads when it is saved: the same for every value.
    pub(crate) fn saved_text(&self) -> String {
        let one = self.fields.len() == 1;
        let it = if one { "it" } else { "them" };
        let call = self.call.as_ref().map(|call| call.command.call(&self.refs));
        let saved = match &self.for_call {
            None => format!("The user saved {it}."),
            Some(_) => {
                let names: Vec<&str> = self.refs.keys().map(String::as_str).collect();
                format!(
                    "The output of a command of yours said that {} {} set. The user has now entered \
                     {it} on a private card.",
                    names.join(", "),
                    if one { "isn't" } else { "aren't" }
                )
            }
        };
        let text = format!(
            "{saved} Make exactly this call: `shell::exec {}`. You get a \
             reference, not the value; do not make the command print it. It works once, and not \
             with another command, argument, folder or variable, nor with `env` or `stdin`.",
            call.unwrap_or_default()
        );
        let empty: Vec<String> = self
            .fields
            .iter()
            .filter(|field| !self.refs.contains_key(&field.name))
            .map(|field| format!("`{}`", field.name))
            .collect();
        if empty.is_empty() {
            return text;
        }
        format!("{text} Left empty: {}.", empty.join(", "))
    }
}

impl SecretCommand {
    /// The `shell::exec` request that gets the values `refs` stand for.
    fn call(&self, refs: &BTreeMap<String, String>) -> Value {
        serde_json::json!({
            "command": self.command,
            "args": self.args,
            "cwd": self.cwd,
            "secret_env": refs,
        })
    }
}

/// The start of a reference to a value for one use.
pub(crate) const ONCE_PREFIX: &str = "secret://once.";

/// The result of an accepted request.
pub fn awaiting_result(details: &SecretResponse) -> ResultData {
    let then = if details.keep_working {
        TURN_GOES_ON_TEXT
    } else {
        TURN_ENDS_TEXT
    };
    ResultData {
        content: vec![ContentBlock::text(format!("{AWAITING_TEXT}{then}"))],
        is_error: false,
        details: serde_json::json!(details),
    }
}

/// The registered handler, reached only by a direct call.
pub async fn direct_handle(_req: SecretRequest) -> Result<SecretResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(format!(
        "{ID} only works inside an agent turn: call it from a model turn, not directly"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asked(extra: Value) -> Result<SecretRequest, String> {
        let mut args = publish(&["NPM_TOKEN"]);
        for (field, value) in extra.as_object().unwrap() {
            args[field] = value.clone();
        }
        decide(0, false, false, &args)
    }

    /// `npm publish` with `fields`, by variable name.
    fn publish(names: &[&str]) -> Value {
        let fields: Vec<Value> = names
            .iter()
            .map(|name| json!({"name": name, "label": "npm token"}))
            .collect();
        json!({"label": "npm token", "reason": "To publish the package.", "fields": fields,
            "command": {"command": "npm", "args": ["publish"], "cwd": "/w"}})
    }

    #[test]
    fn a_plain_request_is_open_for_ten_minutes_and_hides_what_is_typed() {
        let req = asked(json!({})).unwrap();
        assert_eq!(req.timeout_min, 10);
        assert!(!req.keep_working);
        let card = req.into_card("0".repeat(32), "ide".into(), 1);
        let call = json!(card.call);
        assert_eq!(call["request_id"], "0".repeat(32));
        assert_eq!(call["command"], publish(&[])["command"]);
        let card = json!(card);
        assert_eq!(card["reader"], "ide");
        for kept in ["call", "request_id", "command"] {
            assert_eq!(card.get(kept), None, "{kept}");
        }
        assert_eq!(card["fields"][0]["secret"], true);
        assert_eq!(card["fields"][0]["optional"], false);
    }

    // Prevents: a call that carries the secret itself, or whose refusal
    // repeats it.
    #[test]
    fn a_value_has_no_place_in_the_call_and_is_not_repeated() {
        const MARKER: &str = "Zebra-marker-word";
        for extra in [
            json!({"value": MARKER}),
            json!({MARKER: "x"}),
            json!({"secret": {"value": MARKER}}),
            json!({"timeout_min": MARKER}),
            json!({"fields": MARKER}),
            json!({"fields": [{"name": "a", "label": "A", "value": MARKER}]}),
            json!({"fields": [{"name": MARKER, "label": "A"}]}),
            json!({"command": {"command": "npm", "args": [], "cwd": "/w", "env": {"T": MARKER}}}),
            json!({"command": {"command": "npm", "args": [], "cwd": MARKER}}),
            json!({"command": {"command": "npm", "args": MARKER, "cwd": "/w"}}),
            json!({"reader": MARKER}),
            json!({"suggest_name": MARKER}),
            json!({"url": format!("ftp://{MARKER}")}),
            json!({"label": format!("{MARKER}\n")}),
            json!({"keep_working": format!("a, expected {MARKER}")}),
        ] {
            let error = asked(extra.clone()).expect_err(&extra.to_string());
            assert!(!error.contains("marker"), "{extra}: {error}");
        }
    }

    #[test]
    fn a_refusal_still_says_what_is_expected() {
        let error = asked(json!({"timeout_min": "ten"})).unwrap_err();
        assert!(
            error.ends_with("arguments: invalid type, expected u64"),
            "{error}"
        );
        let error = asked(json!({"value": "x"})).unwrap_err();
        assert!(
            error.contains("unknown field, expected one of `label`"),
            "{error}"
        );
        let error = decide(0, false, false, &json!({"label": "x"})).unwrap_err();
        assert!(error.contains("missing field `reason`"), "{error}");
    }

    // Prevents: a key that gets into the chat as the title or the reason of
    // the card that asks for it. All made up.
    #[test]
    fn a_text_that_holds_a_key_is_refused() {
        let long = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6";
        for key in [
            format!("ghp_{long}"),
            format!("sk-{long}"),
            format!("npm_{long}"),
            long.to_owned(),
        ] {
            for extra in [
                json!({"label": key}),
                json!({"reason": format!("Is it still '{key}'?")}),
                json!({"url": format!("https://example.com/new?token={key}")}),
                json!({"fields": [{"name": "A", "label": key}]}),
                json!({"fields": [{"name": "A", "label": "A", "placeholder": key}]}),
            ] {
                let error = asked(extra.clone()).expect_err(&extra.to_string());
                assert!(!error.contains(&key), "{error}");
            }
        }
        let with_key =
            json!({"command": "npm", "args": [format!("--token=ghp_{long}")], "cwd": "/w"});
        let error = asked(json!({ "command": with_key })).unwrap_err();
        assert!(error.contains("looks like it holds a key"), "{error}");
        // Prose, links and digests that only look long.
        for extra in [
            json!({"reason": "It starts with ghp_ or sk-ant-, made for release-2026-12-24-candidate-two."}),
            json!({"url": "https://example.com/how-to-create-a-personal-access-token-2026?tab=classic"}),
            json!({"reason": "For run 123e4567-e89b-12d3-a456-426614174000."}),
            json!({"command": {"command": "git", "cwd": "/w",
                "args": ["push", "9fceb02d0ae598e95dc970b74767f19372d61af8"]}}),
        ] {
            assert!(asked(extra.clone()).is_ok(), "{extra}");
        }
    }

    #[test]
    fn a_link_is_http_with_a_host_and_no_password() {
        for url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://",
            "https://:80/x",
            "https://user:pass@example.com",
            "https://example.com/a b",
            "https:\\\\example.com",
        ] {
            assert!(asked(json!({ "url": url })).is_err(), "{url}");
        }
        assert!(asked(json!({"url": "http://localhost:3000/keys#new"})).is_ok());
    }

    #[test]
    fn the_limits_of_a_request() {
        let field = |name: &str| json!({"name": name, "label": "A"});
        for extra in [
            json!({"label": " "}),
            json!({"label": "x".repeat(81)}),
            json!({"reason": "x ".repeat(251)}),
            json!({"timeout_min": 0}),
            json!({"timeout_min": 61}),
            json!({"fields": []}),
            json!({"fields": [field("A"), field("A")]}),
            json!({"fields": (0..9).map(|n| field(&format!("F{n}"))).collect::<Vec<_>>()}),
        ] {
            assert!(asked(extra.clone()).is_err(), "{extra}");
        }
        let eight: Vec<Value> = (0..8).map(|n| field(&format!("F{n}"))).collect();
        assert!(asked(json!({"fields": eight, "timeout_min": 60})).is_ok());
    }

    /// A secret is entered for one command.
    #[test]
    fn a_request_is_for_one_whole_call_and_its_variables() {
        assert!(asked(publish(&["NPM_TOKEN", "_OTP_2"])).is_ok());
        let command = |command: &str, args: Value, cwd: &str| {
            let call = json!({"command": command, "args": args, "cwd": cwd});
            json!({ "command": call })
        };
        let without = |path: &str, field: &str| {
            let mut args = publish(&["NPM_TOKEN"]);
            let parent = args.pointer_mut(path).unwrap();
            parent.as_object_mut().unwrap().remove(field);
            decide(0, false, false, &args).unwrap_err()
        };
        for (path, field) in [
            ("", "command"),
            ("", "fields"),
            ("/command", "args"),
            ("/command", "cwd"),
        ] {
            let error = without(path, field);
            assert!(
                error.contains(&format!("missing field `{field}`")),
                "{error}"
            );
        }
        for (extra, why) in [
            (command("npm", json!([]), "relative"), "absolute path"),
            (command(" ", json!([]), "/w"), "must not be empty"),
            (command("npm", json!(["x ".repeat(9_000)]), "/w"), "at most"),
            (json!({"reader": "github"}), "unknown field"),
            (json!({"suggest_name": "NPM_TOKEN"}), "unknown field"),
            (publish(&["npm_token"]), "a variable of the command"),
            (publish(&["2_TOKEN"]), "a variable of the command"),
            (publish(&["NPM_TOKEN", "OTP-2"]), "fields[1].name"),
        ] {
            let error = asked(extra).expect_err(why);
            assert!(error.contains(why), "{why}: {error}");
        }
    }

    #[test]
    fn a_turn_without_a_person_and_a_second_card_are_refused_first() {
        let refused = |depth, contract, asked| decide(depth, contract, asked, &json!({}));
        assert_eq!(refused(1, false, false), Err(NO_PERSON_MESSAGE.into()));
        assert_eq!(refused(0, true, false), Err(NO_PERSON_MESSAGE.into()));
        assert_eq!(refused(0, false, true), Err(ONE_PER_STEP_MESSAGE.into()));
    }

    #[test]
    fn what_the_agent_reads_when_it_is_saved() {
        let saved = |extra: Value, refs: &[(&str, &str)]| {
            let mut card = asked(extra)
                .unwrap()
                .into_card("0".repeat(32), "ide".into(), 1);
            let refs = refs.iter();
            card.refs = refs.map(|(f, r)| (f.to_string(), r.to_string())).collect();
            card.saved_text()
        };
        let two = json!({"fields": [
            {"name": "NPM_USER", "label": "User", "secret": false},
            {"name": "NPM_OTP", "label": "Code", "optional": true}]});
        let text = saved(two, &[("NPM_USER", "secret://once.a")]);
        assert!(text.starts_with("The user saved them. "), "{text}");
        assert!(text.ends_with(" Left empty: `NPM_OTP`."), "{text}");
        // The whole call, since any other does not get it.
        let text = saved(
            publish(&["NPM_TOKEN"]),
            &[("NPM_TOKEN", "secret://once.ab")],
        );
        let (_, call) = text.split_once("`shell::exec ").expect(&text);
        let (call, rest) = call
            .split_once("`. You get a reference, not the value;")
            .expect(call);
        assert_eq!(
            serde_json::from_str::<Value>(call).unwrap(),
            json!({"command": "npm", "args": ["publish"], "cwd": "/w",
                "secret_env": {"NPM_TOKEN": "secret://once.ab"}})
        );
        assert!(rest.contains("works once"), "{rest}");
        // However it ends, the agent is told not to ask in the chat.
        for text in [DECLINED_TEXT, TIMED_OUT_TEXT, CLOSED_TEXT, AWAITING_TEXT] {
            assert!(text.contains("in the chat"), "{text}");
        }
    }
}
