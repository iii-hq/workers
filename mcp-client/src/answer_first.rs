//! `answer_first`: the functions that see a server's form before a person
//! does, and may decline it. None can accept one: that is for a person. The
//! list is a setting of this worker's own, and no other worker can put itself
//! on it.

use std::time::Duration;

use futures::future::join_all;
use rmcp::model::InputResponses;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::timeout;

use crate::forms::{AnswerRequest, FormAction, FormPart, Question, responses};
use crate::host::Host;

pub const KEY: &str = "answer_first";
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;
/// Well below the 120 s a call to the server has.
pub const MAX_TIMEOUT_MS: u64 = 30_000;
/// The host ends a call at its limit; this much later it is given up here.
const GRACE: Duration = Duration::from_millis(250);
/// The most of a function's `reason` that is passed on.
const REASON_CHARS: usize = 500;

/// One entry of the list. A misspelled field is an error: `server` read as no
/// `servers` at all would send the function every server's forms.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct First {
    pub function_id: String,
    /// Server names, `*` standing for any text; absent: every server.
    pub servers: Option<Vec<String>>,
    /// Tool names as the server calls them, `*` as above; absent: every tool.
    pub tools: Option<Vec<String>>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

/// The setting's schema in the configuration entry.
pub fn schema() -> Value {
    json!({
        "type": "array",
        "description": "Functions that see an MCP server's form before a person does. Each is called with { server, tool, parts } (parts as mcp-client::forms::list shows them) and answers { action: \"ask\" | \"decline\", reason? }. One decline is enough and no form opens; otherwise the person gets the form. A function can't accept one. No answer, an error or a late answer means ask. Empty or absent: every form waits for a person.",
        "items": {
            "type": "object",
            "required": ["function_id"],
            "additionalProperties": false,
            "properties": {
                "function_id": {
                    "type": "string",
                    "minLength": 1,
                    "description": "The function to call, in this worker's own namespace. Not an mcp::* or mcp-client::* function."
                },
                "servers": {
                    "type": "array",
                    "minItems": 1,
                    "items": { "type": "string", "pattern": "^[a-z0-9*-]+$" },
                    "description": "Only the forms of these servers, by name; * stands for any text. Absent: every server in mcpServers."
                },
                "tools": {
                    "type": "array",
                    "minItems": 1,
                    "items": { "type": "string", "minLength": 1 },
                    "description": "Only the forms of these tools, by the name the server gives them; * stands for any text. Absent: every tool."
                },
                "timeout_ms": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_TIMEOUT_MS,
                    "default": DEFAULT_TIMEOUT_MS,
                    "description": "How long the function has. All are called at the same time, so the longest one is the most a form is held up."
                }
            }
        }
    })
}

/// Under which the approved list stands among the approved servers. No server's
/// name starts with a dash, and a managed one is kept with a single dash.
pub(crate) const APPROVAL_KEY: &str = "--answer-first";

/// What a person approves: exactly this list, as it is stored.
pub fn fingerprint(stored: &Value) -> String {
    // Keys are sorted at every level: serde_json's map is a BTreeMap here.
    format!("{:x}", Sha256::digest(stored.to_string().as_bytes()))
}

/// The list as stored. One wrong entry refuses it whole: a person approves the
/// list as it stands, not what is left of it.
pub fn parse(value: &Value) -> Result<Vec<First>, String> {
    if value.is_null() {
        return Ok(vec![]);
    }
    let list = Vec::<First>::deserialize(value).map_err(|e| e.to_string())?;
    for (at, first) in list.iter().enumerate() {
        first.check().map_err(|why| format!("entry {at}: {why}"))?;
    }
    Ok(list)
}

impl First {
    fn check(&self) -> Result<(), String> {
        let id = self.function_id.as_str();
        if id.is_empty() || id.contains(char::is_whitespace) {
            return Err("`function_id` must be the id of a function".into());
        }
        // An MCP server's tool would answer for the person, and could ask for
        // a form of its own.
        if id.starts_with("mcp::") || id.starts_with("mcp-client::") {
            return Err(format!("`function_id` must not be `{id}`"));
        }
        let globs = self.servers.as_deref();
        if globs.is_some_and(<[String]>::is_empty) {
            return Err("`servers` is empty: leave it out for every server".into());
        }
        let fits_no_name = |glob: &&String| {
            let known = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-*".contains(&b);
            glob.is_empty() || !glob.bytes().all(known)
        };
        if let Some(glob) = globs.unwrap_or_default().iter().find(fits_no_name) {
            return Err(format!("`servers`: `{glob}` fits no server name"));
        }
        let tools = self.tools.as_deref();
        if tools.is_some_and(|tools| tools.is_empty() || tools.iter().any(String::is_empty)) {
            return Err("`tools` names no tool: leave it out for every tool".into());
        }
        if !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(format!("`timeout_ms` must be from 1 to {MAX_TIMEOUT_MS}"));
        }
        Ok(())
    }

    fn sees(&self, server: &str, tool: &str) -> bool {
        let fits = |globs: &Option<Vec<String>>, name: &str| {
            let globs = globs.as_ref();
            globs.is_none_or(|globs| globs.iter().any(|glob| matches(glob, name)))
        };
        fits(&self.servers, server) && fits(&self.tools, tool)
    }
}

/// Whether `name` fits `glob`, in which `*` stands for any text.
fn matches(glob: &str, name: &str) -> bool {
    match glob.split_once('*') {
        None => glob == name,
        Some((start, rest)) => name.strip_prefix(start).is_some_and(|left| {
            let mut ends = (0..=left.len()).filter(|at| left.is_char_boundary(*at));
            ends.any(|at| matches(rest, &left[at..]))
        }),
    }
}

/// What a function is sent: the form as `forms::list` shows it.
#[derive(Serialize)]
struct FirstRequest<'a> {
    server: &'a str,
    tool: &'a str,
    parts: &'a [FormPart],
}

/// A form that a function declined.
pub(crate) struct Declined {
    pub function: String,
    pub reason: Option<String>,
    pub responses: InputResponses,
}

enum Said {
    Ask,
    Decline(Option<String>),
}

/// Asks the functions of `list` that see `question`, all at once.
/// `None`: the person is asked.
pub(crate) async fn ask(host: &dyn Host, list: &[First], question: &Question) -> Option<Declined> {
    let (server, tool) = (&question.server, &question.params.name);
    let asked: Vec<&First> = list.iter().filter(|f| f.sees(server, tool)).collect();
    if asked.is_empty() {
        return None;
    }
    let form = FirstRequest {
        server,
        tool,
        parts: &question.parts,
    };
    let request = json!(form);
    let calls = asked.iter().map(|first| hear(host, first, request.clone()));
    let said = join_all(calls).await;
    let (first, reason) = asked.into_iter().zip(said).find_map(|(first, said)| {
        let Said::Decline(reason) = said else {
            return None;
        };
        Some((first, reason))
    })?;
    let decline = AnswerRequest {
        id: String::new(),
        action: FormAction::Decline,
        content: Default::default(),
    };
    Some(Declined {
        function: first.function_id.clone(),
        reason,
        responses: responses(&question.parts, &decline).ok()?,
    })
}

async fn hear(host: &dyn Host, first: &First, request: Value) -> Said {
    let limit = Duration::from_millis(first.timeout_ms);
    let call = host.ask_function(&first.function_id, request, limit);
    let said = match timeout(limit + GRACE, call).await {
        Ok(reply) => reply.and_then(|reply| read(&reply)),
        Err(_) => Err("it did not answer in time"),
    };
    said.unwrap_or_else(|why| {
        tracing::warn!(
            function = first.function_id.as_str(),
            why,
            "a function named in answer_first gave no answer that counts, so the person is asked"
        );
        Said::Ask
    })
}

/// What `reply` says, or why it says nothing that counts: never with a value
/// or a word of the form, since that is logged.
fn read(reply: &Value) -> Result<Said, &'static str> {
    match reply["action"].as_str() {
        _ if reply.is_null() => Ok(Said::Ask),
        Some("ask") => Ok(Said::Ask),
        // A `reason` that is no text is dropped: the decline still stands.
        Some("decline") => {
            let reason = reply["reason"].as_str().map(str::trim);
            let reason = reason.filter(|reason| !reason.is_empty());
            Ok(Said::Decline(
                reason.map(|r| r.chars().take(REASON_CHARS).collect()),
            ))
        }
        Some("accept") => Err("it accepted, which only a person does"),
        _ => Err("its answer has no `action` this worker knows"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_entry_refuses_the_whole_list() {
        assert_eq!(parse(&Value::Null), Ok(vec![]));
        assert_eq!(parse(&json!([])), Ok(vec![]));
        let good = json!({"function_id": "policy::mail", "servers": ["g*", "linear"], "tools": ["send_*"]});
        let list = parse(&json!([good])).unwrap();
        assert_eq!(list[0].timeout_ms, DEFAULT_TIMEOUT_MS);
        for bad in [
            json!("policy::mail"),
            json!({}),
            json!({"function_id": ""}),
            json!({"function_id": " policy::mail"}),
            json!({"function_id": "mcp::srv::echo"}),
            json!({"function_id": "mcp-client::forms::answer"}),
            json!({"function_id": "policy::mail", "server": "linear"}),
            json!({"function_id": "policy::mail", "servers": []}),
            json!({"function_id": "policy::mail", "servers": ["Linear"]}),
            json!({"function_id": "policy::mail", "servers": [""]}),
            json!({"function_id": "policy::mail", "may_answer": true}),
            json!({"function_id": "policy::mail", "tools": []}),
            json!({"function_id": "policy::mail", "tools": [""]}),
            json!({"function_id": "policy::mail", "timeout_ms": 0}),
            json!({"function_id": "policy::mail", "timeout_ms": MAX_TIMEOUT_MS + 1}),
        ] {
            assert!(parse(&json!([good, bad])).is_err(), "{bad}");
        }
        assert!(parse(&json!({"function_id": "policy::mail"})).is_err());
    }

    #[test]
    fn a_star_stands_for_any_text() {
        for (glob, name) in [
            ("*", "linear"),
            ("linear", "linear"),
            ("lin*", "lin"),
            ("lin*", "linear"),
            ("*ear", "linear"),
            ("l*n*r", "linear"),
        ] {
            assert!(matches(glob, name), "{glob} {name}");
        }
        for (glob, name) in [
            ("linear", "linear-app"),
            ("lin", "linear"),
            ("*app", "linear"),
            ("l*x*r", "linear"),
        ] {
            assert!(!matches(glob, name), "{glob} {name}");
        }
    }
}
