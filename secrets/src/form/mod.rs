//! The private form: an agent asks a person for a key, a password or an
//! address, and the value goes to this worker and to the one worker that
//! uses it, never through the conversation.
//!
//! The harness opens a form ([`ids::ASK`]) and shows a card with its id. The
//! app reads what to draw here ([`ids::GET`]), never from the conversation,
//! and sends what the person typed straight back ([`ids::FILL`]). The values
//! are tried with the worker that will read them, sealed in `forms.json`
//! beside the vault ([`book`]), handed to that worker by `secrets::resolve`,
//! and cut out of anything a worker answers later ([`marks`]).
//!
//! A form never changes after it is asked, so what the person saw is what is
//! stored: another worker, name or field takes another form.
pub mod book;
pub mod forms;
pub mod handlers;
pub mod marks;
pub mod readers;

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{SecretsError, codes};
use crate::secret::SecretString;

/// Fully qualified ids.
pub mod ids {
    /// Only the harness: it knows the conversation and shows the card.
    pub const ASK: &str = "secrets::form::ask";
    /// The person, from Settings: a form that belongs to no conversation.
    pub const ADD: &str = "secrets::form::add";
    pub const GET: &str = "secrets::form::get";
    pub const LIST: &str = "secrets::form::list";
    pub const READERS: &str = "secrets::form::readers";
    pub const FILL: &str = "secrets::form::fill";
    pub const NOT_NOW: &str = "secrets::form::not-now";
    pub const REMOVE: &str = "secrets::form::remove";
    /// Only the harness.
    pub const SCRUB: &str = "secrets::form::scrub";
    /// Only the harness.
    pub const FORGET: &str = "secrets::form::forget";
    /// Private and observable: which form changed, never what it holds.
    pub const ON_CHANGED: &str = "secrets::form::on-changed";
    pub const ALL_FUNCTIONS: [&str; 10] = [
        ASK, ADD, GET, LIST, READERS, FILL, NOT_NOW, REMOVE, SCRUB, FORGET,
    ];
}

/// The worker whose conversations a form belongs to.
pub const HARNESS: &str = "harness";

pub const MAX_TITLE: usize = 60;
pub const MAX_WHY: usize = 160;
pub const MAX_LABEL: usize = 40;
pub const MAX_HINT: usize = 80;
pub const MAX_WHERE: usize = 300;
pub const MAX_FIELDS: usize = 6;
pub const MAX_REFUSAL: usize = 120;
/// One field's value. A key file fits; a document does not.
pub const MAX_VALUE_BYTES: usize = 16 * 1024;
/// A key shorter than this could not be told from the text around it, so
/// nothing could keep it out of an answer.
pub const MIN_SECRET_CHARS: usize = 4;

/// How long a value stays.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Keep {
    /// Until the person removes it.
    UntilRemoved,
    /// Until its conversation is deleted.
    Conversation,
    /// Until the worker it is for reads it once.
    Once,
}

pub const ALL_KEEPS: [Keep; 3] = [Keep::UntilRemoved, Keep::Conversation, Keep::Once];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Drawn as dots. The value `secrets::resolve` answers with.
    Secret,
    Text,
    Email,
    Phone,
    /// Several lines.
    Address,
}

/// One field of a form. The words are plain text: no markup, one line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Field {
    /// `^[a-z][a-z0-9_-]{0,31}$`, once per form.
    pub id: String,
    /// Up to 40 characters.
    pub label: String,
    pub kind: FieldKind,
    /// Up to 80 characters, under the field: `Starts with qy_live`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The https page where the person finds the value.
    #[serde(rename = "where", default, skip_serializing_if = "Option::is_none")]
    pub find_at: Option<String>,
    /// What the field starts with, for the person to read and correct: a
    /// server's name the agent already knows. Never for a `secret`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormState {
    /// The person has not answered.
    Waiting,
    /// The values were stored. `kept` tells whether they still are.
    Filled,
    /// The worker did not accept what was typed, and the person left it.
    Refused,
    /// The person put it off without trying a value.
    NotNow,
    /// The same agent asked again, or the conversation went on without it.
    Withdrawn,
}

/// Why a value that was stored is not there any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GoneBy {
    /// `keep: once`, and the worker read it.
    Used,
    /// The person removed it.
    Removed,
    /// Its conversation was deleted.
    Conversation,
    /// A later form stored another value under the same name.
    Replaced,
}

/// Everything about a form except what was typed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FormView {
    pub form_id: String,
    /// Absent for one the person added in Settings, or whose conversation
    /// was deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub title: String,
    pub why: String,
    /// The one worker that reads the values.
    #[serde(rename = "for")]
    pub reader: String,
    pub name: String,
    /// `secret://NAME`: what a configuration or an argument holds instead.
    #[serde(rename = "ref")]
    pub reference: String,
    pub fields: Vec<Field>,
    /// What the agent suggested, then what the person chose.
    pub keep: Keep,
    /// What the person may choose. One means there is nothing to choose.
    pub keep_options: Vec<Keep>,
    /// Whether the worker tries the values before they are stored.
    pub checks: bool,
    /// Whether the agent that asked can run commands on this computer.
    pub commands: bool,
    pub state: FormState,
    /// Whether the values are stored now.
    pub kept: bool,
    /// Whether the worker accepted the stored values.
    pub checked: bool,
    pub asked_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_at: Option<String>,
    /// When the stored values were last written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filled_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gone_by: Option<GoneBy>,
    /// What the agent is told of it, word for word. Absent while the form
    /// waits, and for one it took back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AskRequest {
    /// The conversation. The harness fills it in; one sent by an agent is
    /// never read.
    #[serde(default)]
    pub session_id: String,
    /// Up to 60 characters: `Connect Quay`.
    pub title: String,
    /// What for, up to 160 characters, to follow "The agent asks for it":
    /// `to take payments`.
    pub why: String,
    /// The one worker that will read the values, by name.
    #[serde(rename = "for")]
    pub reader: String,
    /// The name behind `secret://NAME`.
    pub name: String,
    /// 1 to 6.
    pub fields: Vec<Field>,
    /// A function of the same worker that tries the values first. Omitted:
    /// the one it declares, if it declares one.
    #[serde(default)]
    pub check: Option<String>,
    #[serde(default = "until_removed")]
    pub keep: Keep,
    /// Whether the agent can run commands on this computer.
    #[serde(default)]
    pub commands: bool,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

fn until_removed() -> Keep {
    Keep::UntilRemoved
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AskResponse {
    pub form_id: String,
    pub state: FormState,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddRequest {
    /// One of `secrets::form::readers`.
    #[serde(rename = "for")]
    pub reader: String,
    pub name: String,
    /// Omitted: the fields its worker wants, or one `secret` field, `key`.
    #[serde(default)]
    pub fields: Option<Vec<Field>>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FormRequest {
    pub form_id: String,
    /// Proves the call acts for the person (`secrets::form::remove`).
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NotNowRequest {
    pub form_id: String,
    /// The harness's: the conversation takes the form back, so nobody put
    /// it off. Read only without a manager token.
    #[serde(default)]
    pub withdrawn: bool,
    /// Proves the call acts for the person.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Every form this worker remembers, not only the stored values.
    #[serde(default)]
    pub all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    /// The newest first.
    pub forms: Vec<FormView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FillRequest {
    /// One that waits, or one whose values are stored: then they are
    /// replaced.
    pub form_id: String,
    /// Every field of the form, by its id.
    #[serde(skip_serializing)]
    pub values: BTreeMap<String, SecretString>,
    /// Omitted: what the form says.
    #[serde(default)]
    pub keep: Option<Keep>,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or
    /// the content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FillResponse {
    /// `filled`, or `waiting` when `refused` says why nothing was stored.
    pub state: FormState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
}

/// Why nothing was stored. The person can type again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Refusal {
    /// The field it is about, when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// Up to 120 characters, without any value of the form.
    pub message: String,
    /// Whether the worker said it, or the form could not be read as typed.
    pub by_reader: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RemoveResponse {
    pub removed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScrubRequest {
    /// What a worker answered, whole.
    pub value: serde_json::Value,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScrubResponse {
    /// The same, with `[private]` where a private value was.
    pub value: serde_json::Value,
    /// How many places were cut.
    pub cut: usize,
    /// Whether this worker knows any private value: while it does not,
    /// nothing has to be asked again until `secrets::form::on-changed`.
    pub any: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ForgetRequest {
    /// Conversations that were deleted.
    pub session_ids: Vec<String>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ForgetResponse {
    /// How many values were erased.
    pub erased: usize,
}

/// A `secrets::form::on-changed` event: a reason to read the form again
/// (`secrets::form::get`). Two changes of one form may arrive in any order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FormChanged {
    pub form_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub name: String,
    pub state: FormState,
    pub kept: bool,
}

/// Codes only the forms answer with.
pub mod form_codes {
    /// `secrets::form::ask` from anything but iii's own harness.
    pub const NOT_HERE: &str = "NOT_HERE";
    pub const FORM_NOT_FOUND: &str = "FORM_NOT_FOUND";
    /// The form was answered, put off or taken back.
    pub const FORM_CLOSED: &str = "FORM_CLOSED";
    /// Another answer to the same form is being checked.
    pub const FORM_BUSY: &str = "FORM_BUSY";
    /// Something else is stored under the name.
    pub const NAME_TAKEN: &str = "NAME_TAKEN";
    /// The worker does not declare that it reads private values.
    pub const READER_NOT_READY: &str = "READER_NOT_READY";
    /// The worker could not try the values.
    pub const CHECK_FAILED: &str = "CHECK_FAILED";
}

/// What an agent that is not iii's own is told: where the person can put it.
pub const NOT_HERE_WORDS: &str = "a private form opens only in a conversation of iii's own agent. Ask the person to put the value in the iii app, under Settings, Private, and never in this conversation. They pick the worker that will read it and a name there; then write secret://NAME where that worker takes the value";

fn invalid(message: impl Into<String>) -> SecretsError {
    SecretsError::new(codes::INVALID_REQUEST, message)
}

/// One line of plain text, as the person will read it. Characters that
/// draw nothing or turn the text around are refused, so that a title cannot
/// be made to read as something else.
fn plain(what: &str, text: &str, most: usize) -> Result<String, SecretsError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(invalid(format!("`{what}` must not be empty")));
    }
    if text.chars().count() > most {
        return Err(invalid(format!("`{what}` takes up to {most} characters")));
    }
    if text.chars().any(unseen) {
        return Err(invalid(format!(
            "`{what}` must be one line of plain text, without invisible characters"
        )));
    }
    Ok(text.to_owned())
}

fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// The fields as they will be drawn, or why they cannot be.
pub fn validate_fields(fields: Vec<Field>) -> Result<Vec<Field>, SecretsError> {
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(invalid(format!("a form has 1 to {MAX_FIELDS} fields")));
    }
    let mut out: Vec<Field> = Vec::with_capacity(fields.len());
    for field in fields {
        if !valid_field_id(&field.id) {
            return Err(invalid("a field's `id` must match ^[a-z][a-z0-9_-]{0,31}$"));
        }
        if out.iter().any(|other| other.id == field.id) {
            return Err(invalid(format!("two fields have the id `{}`", field.id)));
        }
        let hint = field
            .hint
            .filter(|hint| !hint.trim().is_empty())
            .map(|hint| plain("hint", &hint, MAX_HINT))
            .transpose()?;
        let find_at = field.find_at.map(|url| valid_page(&url)).transpose()?;
        let suggested = field
            .suggested
            .filter(|text| !text.trim().is_empty())
            .map(|text| {
                if field.kind == FieldKind::Secret {
                    return Err(invalid(
                        "a `secret` field takes no `suggested`: only the person knows it",
                    ));
                }
                plain("suggested", &text, MAX_WHY)
            })
            .transpose()?;
        out.push(Field {
            label: plain("label", &field.label, MAX_LABEL)?,
            id: field.id,
            kind: field.kind,
            hint,
            find_at,
            suggested,
        });
    }
    Ok(out)
}

fn valid_field_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() <= 32
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// A page a person can be sent to: https, a host, no user in the address.
fn valid_page(url: &str) -> Result<String, SecretsError> {
    let refused = || {
        invalid(format!(
            "`where` must be an https address of up to {MAX_WHERE} characters"
        ))
    };
    let url = url.trim();
    let rest = url.strip_prefix("https://").ok_or_else(refused)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let shown = url.chars().all(|c| c.is_ascii_graphic());
    if host.is_empty() || host.contains(['@', '\\']) || !shown || url.len() > MAX_WHERE {
        return Err(refused());
    }
    Ok(url.to_owned())
}

/// What the person typed for `field`, without the spaces around it, or what
/// to say under the field. The message never quotes the value.
pub fn read_value(field: &Field, typed: &SecretString) -> Result<SecretString, String> {
    let text = typed.expose().trim();
    let lines = matches!(field.kind, FieldKind::Address | FieldKind::Secret);
    if text.is_empty() {
        return Err("This is empty.".into());
    }
    if text.len() > MAX_VALUE_BYTES {
        return Err("This is too long.".into());
    }
    if text
        .chars()
        .any(|c| c.is_control() && !(lines && matches!(c, '\n' | '\r' | '\t')))
    {
        return Err("This holds characters that cannot be typed.".into());
    }
    match field.kind {
        FieldKind::Secret if text.chars().count() < MIN_SECRET_CHARS => {
            Err("Too short for a key.".into())
        }
        FieldKind::Email if !looks_like_email(text) => {
            Err("This does not look like an email address.".into())
        }
        FieldKind::Phone if text.chars().filter(char::is_ascii_digit).count() < 5 => {
            Err("This does not look like a phone number.".into())
        }
        _ => Ok(SecretString::from(text)),
    }
}

fn looks_like_email(text: &str) -> bool {
    text.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty()
            && !host.starts_with('.')
            && !host.contains('@')
            && host.contains('.')
            && !host.ends_with('.')
    }) && !text.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(id: &str, kind: FieldKind) -> Field {
        Field {
            id: id.into(),
            label: "Secret key".into(),
            kind,
            hint: None,
            find_at: None,
            suggested: None,
        }
    }

    #[test]
    fn the_words_of_a_form_are_one_line_of_plain_text() {
        assert_eq!(
            plain("title", " Connect Quay ", 60).unwrap(),
            "Connect Quay"
        );
        for bad in [
            "",
            "  ",
            "two\nlines",
            "turned \u{202e}around",
            "hid\u{200b}den",
        ] {
            assert!(plain("title", bad, 60).is_err(), "{bad:?}");
        }
        assert!(plain("title", &"é".repeat(60), 60).is_ok());
        assert!(plain("title", &"é".repeat(61), 60).is_err());
    }

    #[test]
    fn fields_are_checked_before_anybody_sees_them() {
        let ok = |fields: Vec<Field>| validate_fields(fields).is_ok();
        assert!(ok(vec![field("key", FieldKind::Secret)]));
        assert!(!ok(vec![]));
        assert!(!ok((0..7)
            .map(|n| field(&format!("k{n}"), FieldKind::Text))
            .collect()));
        assert!(!ok(vec![
            field("key", FieldKind::Secret),
            field("key", FieldKind::Text)
        ]));
        for id in ["", "Key", "1key", "a b", &"k".repeat(33)] {
            assert!(!ok(vec![field(id, FieldKind::Text)]), "{id}");
        }
        for (page, fine) in [
            ("https://quay.example/keys?tab=live", true),
            ("http://quay.example/keys", false),
            ("https://quay.example@evil.example/", false),
            ("https://", false),
            ("javascript:alert(1)", false),
            ("https://quay.example/\u{202e}x", false),
        ] {
            let with = Field {
                find_at: Some(page.into()),
                ..field("key", FieldKind::Secret)
            };
            assert_eq!(ok(vec![with]), fine, "{page}");
        }
        let suggested = |kind| Field {
            suggested: Some("db.acme.example".into()),
            ..field("server", kind)
        };
        assert!(ok(vec![suggested(FieldKind::Text)]));
        assert!(!ok(vec![suggested(FieldKind::Secret)]));
    }

    #[test]
    fn a_value_is_read_as_its_kind_says_and_never_quoted() {
        let read = |kind, text: &str| {
            read_value(&field("x", kind), &SecretString::from(text)).map(|v| v.expose().to_owned())
        };
        assert_eq!(
            read(FieldKind::Secret, " qy_live_abc\n").as_deref(),
            Ok("qy_live_abc")
        );
        assert_eq!(
            read(FieldKind::Secret, "abc"),
            Err("Too short for a key.".into())
        );
        assert_eq!(read(FieldKind::Text, "Leo").as_deref(), Ok("Leo"));
        assert!(read(FieldKind::Text, "two\nlines").is_err());
        assert!(read(FieldKind::Address, "12 Harbour Street\nLisbon").is_ok());
        assert!(read(FieldKind::Email, "leo@acme.example").is_ok());
        for bad in [
            "leo",
            "leo@",
            "@acme.example",
            "leo@acme",
            "l eo@acme.example",
        ] {
            let said = read(FieldKind::Email, bad).unwrap_err();
            assert!(!said.contains(bad), "{said}");
        }
        assert!(read(FieldKind::Phone, "+351 912 345 678").is_ok());
        assert!(read(FieldKind::Phone, "call me").is_err());
    }
}
