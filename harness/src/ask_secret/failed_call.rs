//! `harness::ask::secret-for` — the person opens the card for a command that
//! failed because a credential isn't set, without the agent asking.
//!
//! The client names the call and nothing else. What the card is for is read from
//! the chat: the agent's call, and what `shell::exec` said it lacks. The result
//! has to fit the call.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use super::{MAX_FIELDS, SecretCommand, SecretField, SecretRequest};
use crate::clients::engine::resolve_namespace;
use crate::clients::session::LoadedEntry;
use crate::policy::{PlannedCall, plan_calls};
use crate::types::message::{AgentMessage, FunctionResultMessage};
use crate::types::turn::ExposeMode;

pub const ID: &str = "harness::ask::secret-for";
pub const DESC: &str = "Open the private card for a command of the chat that failed because a credential isn't \
     set. For the person at the client; the harness reads the command and the variables from the chat.";

const SHELL_EXEC_ID: &str = "shell::exec";
const TIMEOUT_MIN: u64 = 10;

/// Which call the person wants to enter a secret for.
// No `deny_unknown_fields`: the engine injects `_caller_worker_id`. Nothing but
// these two is read.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FailedCallRequest {
    pub session_id: String,
    /// The `shell::exec` call that failed.
    pub function_call_id: String,
}

/// What `shell::exec` says a failed command lacks (`missing_secrets`).
#[derive(Debug, Deserialize)]
struct Missing {
    names: Vec<String>,
    command: String,
    args: Vec<String>,
    cwd: String,
}

const NO_CALL: &str = "This chat has no such call of shell::exec. In a copy of a chat, enter the secret in the first one.";
const SEVERAL: &str =
    "Several commands of this chat have the same id, so it isn't clear which one is meant.";
const NO_SECRET: &str = "This command didn't say that it lacks a password, a key or a token.";
const OTHER_COMMAND: &str =
    "What this result says about its command doesn't fit the call, so no card was opened.";
const NO_NAME: &str = "The variable this result names can't take a secret, so no card was opened.";
const NOT_SHOWN: &str = "No card can be opened for this command: it is too long, or something in it already looks like a key.";
const NOT_ALONE: &str = "This command ran with settings of its own (env, stdin or a sandbox), and a secret can't be \
     entered for one like that.";

/// The turn that made the call `call_id` of the chat `path`, and the card for
/// what its command lacks, or a sentence that says why there is none.
pub fn request_for(path: &[LoadedEntry], call_id: &str) -> Result<(String, SecretRequest), String> {
    // An id is unique in its turn only, and some providers start over.
    let mut found = find(path, call_id);
    let (turn_id, call, result) = found.pop().ok_or(NO_CALL)?;
    if !found.is_empty() {
        return Err(SEVERAL.into());
    }
    if result.is_error
        || result.details["exit_code"]
            .as_i64()
            .is_none_or(|code| code == 0)
    {
        return Err(NO_SECRET.into());
    }
    let missing = &result.details["missing_secrets"];
    let missing: Missing = serde_json::from_value(missing.clone()).map_err(|_| NO_SECRET)?;
    if !is_alone(&call.arguments) {
        return Err(NOT_ALONE.into());
    }
    if !fits(&call.arguments, &missing) {
        return Err(OTHER_COMMAND.into());
    }
    let names = missing.names;
    let distinct: BTreeSet<&String> = names.iter().collect();
    if !(1..=MAX_FIELDS).contains(&names.len())
        || distinct.len() < names.len()
        || !names.iter().all(|name| takes_a_secret(name))
    {
        return Err(NO_NAME.into());
    }
    let (all, are, them) = match names.as_slice() {
        [name] => (name.clone(), "isn't", "it"),
        [names @ .., last] => (format!("{} and {last}", names.join(", ")), "aren't", "them"),
        [] => return Err(NO_NAME.into()),
    };
    let request = SecretRequest {
        label: match names.as_slice() {
            [name] => name.clone(),
            names => format!("{} values", names.len()),
        },
        reason: format!(
            "This command failed, and its output says that {all} {are} set. Any program can print that. Enter \
             {them} only if you know this command: the command gets {them}, once."
        ),
        url: None,
        command: SecretCommand {
            command: missing.command,
            args: missing.args,
            cwd: missing.cwd,
        },
        fields: names
            .into_iter()
            .map(|name| SecretField {
                label: name.clone(),
                name,
                placeholder: None,
                secret: true,
                optional: false,
            })
            .collect(),
        timeout_min: TIMEOUT_MIN,
        // It ends no turn: the agent didn't ask.
        keep_working: true,
    };
    request.validate().map_err(|_| NOT_SHOWN)?;
    Ok((turn_id, request))
}

/// The calls `call_id` of `shell::exec` that turns of iii's own loop made, each
/// with its turn and the result the harness wrote for it.
fn find<'a>(
    path: &'a [LoadedEntry],
    call_id: &str,
) -> Vec<(String, PlannedCall, &'a FunctionResultMessage)> {
    let usual = resolve_namespace(SHELL_EXEC_ID, None);
    let calls = path.iter().enumerate().filter_map(|(at, entry)| {
        let Some(AgentMessage::Assistant(message)) = &entry.message else {
            return None;
        };
        let turn_id = crate::ids::turn_of_assistant_entry(&entry.entry_id)?;
        let call = plan_calls(message, ExposeMode::Native)
            .into_iter()
            .find(|call| call.id == call_id)?;
        if call.function_id != SHELL_EXEC_ID
            || resolve_namespace(SHELL_EXEC_ID, call.namespace.as_deref()) != usual
        {
            return None;
        }
        let result_id = crate::ids::function_result_entry_id(turn_id, call_id);
        let result = path[at..]
            .iter()
            .find(|entry| entry.entry_id == result_id)?;
        let Some(AgentMessage::FunctionResult(result)) = &result.message else {
            return None;
        };
        (result.function_call_id == call_id && result.function_id == SHELL_EXEC_ID)
            .then(|| (turn_id.to_owned(), call, result))
    });
    calls.collect()
}

/// Whether a card's command can stand for the call: the value goes to the
/// command, its arguments, its folder and the variable, and nothing beside them.
fn is_alone(arguments: &Value) -> bool {
    let empty = |field: &str| match &arguments[field] {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        _ => false,
    };
    let host = match &arguments["target"] {
        Value::Null => true,
        target => target["kind"] == "host",
    };
    host && empty("env") && empty("secret_env") && arguments["stdin"].is_null()
}

/// Whether `missing` is about the command of the call. A command given as one
/// line was split by `shell::exec`, which says into what.
fn fits(arguments: &Value, missing: &Missing) -> bool {
    let command = &arguments["command"];
    let same = match &arguments["args"] {
        Value::Null => command.is_string(),
        args => *command == missing.command && *args == serde_json::json!(missing.args),
    };
    let folder = match arguments["cwd"].as_str() {
        Some(cwd) if std::path::Path::new(cwd).is_absolute() => cwd == missing.cwd,
        _ => true,
    };
    same && folder
}

/// Whether `name` reads like a credential that `secret_env` of `shell::exec`
/// takes. Of the names it refuses only `GIT_CONFIG…` can end like one.
fn takes_a_secret(name: &str) -> bool {
    const ENDS: [&str; 7] = [
        "_TOKEN",
        "_KEY",
        "_SECRET",
        "_PASSWORD",
        "_PASSWD",
        "_PASSPHRASE",
        "_PAT",
    ];
    let form = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    name.len() <= 32
        && name.bytes().all(form)
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && ENDS
            .iter()
            .any(|end| name.len() > end.len() && name.ends_with(end))
        && !["GIT_CONFIG", "LD_", "DYLD_"]
            .iter()
            .any(|start| name.starts_with(start))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// Turn `t` ran `arguments` as call `c1`, and its result says `details`.
    pub(crate) fn ran(function: &str, arguments: Value, details: Value) -> Vec<Value> {
        vec![
            json!({"entry_id": "e_t_3_assistant", "message": {"role": "assistant", "timestamp": 1,
                "content": [{"type": "function_call", "id": "c1", "function_id": function, "arguments": arguments}],
                "provider": "p", "model": "m", "stop_reason": "function_call"}}),
            json!({"entry_id": "e_t_c1", "message": {"role": "function_result", "function_call_id": "c1",
                "function_id": "shell::exec", "content": [], "details": details, "is_error": false, "timestamp": 2}}),
        ]
    }

    pub(crate) fn lacks(names: &[&str]) -> Value {
        json!({"exit_code": 2, "stdout": "made-up output", "stderr": "", "missing_secrets":
            {"names": names, "command": "sh", "args": ["publish.sh"], "cwd": "/w"}})
    }

    pub(crate) fn publish() -> Value {
        json!({"command": "sh", "args": ["publish.sh"], "cwd": "/w"})
    }

    fn read(path: &[Value]) -> Result<(String, SecretRequest), String> {
        let path: Vec<LoadedEntry> = path
            .iter()
            .map(|entry| serde_json::from_value(entry.clone()).unwrap())
            .collect();
        request_for(&path, "c1")
    }

    #[test]
    fn a_card_is_for_the_command_that_ran() {
        let (turn, card) = read(&ran("shell::exec", publish(), lacks(&["SHOP_TOKEN"]))).unwrap();
        assert_eq!(turn, "t");
        assert_eq!(card.label, "SHOP_TOKEN");
        assert_eq!(json!(card.command), publish());
        assert!(
            card.reason
                .contains("its output says that SHOP_TOKEN isn't set. Any program can print that.")
        );
        assert!(!card.reason.contains("made-up") && !card.reason.contains("You opened"));
        assert!(card.keep_working);
        // Through the wrapper, without a folder, and as one line.
        for call in [
            json!({"command": "sh", "args": ["publish.sh"]}),
            json!({"command": "sh publish.sh", "cwd": "/w"}),
        ] {
            let wrapped =
                json!({"function": "shell::exec", "description": "Publish", "payload": call});
            let (_, card) =
                read(&ran("agent_call", wrapped, lacks(&["A_TOKEN", "B_KEY"]))).unwrap();
            assert_eq!(json!(card.command), publish());
            assert_eq!(card.label, "2 values");
            assert_eq!(card.fields.len(), 2);
        }
    }

    // Prevents: a card for a command the agent didn't run, out of a result that
    // belongs to another call.
    #[test]
    fn a_result_that_does_not_fit_the_call_opens_nothing() {
        let say = lacks(&["SHOP_TOKEN"]);
        for call in [
            json!({"command": "sh", "args": ["other.sh"], "cwd": "/w"}),
            json!({"command": "bash", "args": ["publish.sh"], "cwd": "/w"}),
            json!({"command": "sh", "args": ["publish.sh"], "cwd": "/elsewhere"}),
        ] {
            assert_eq!(
                read(&ran("shell::exec", call, say.clone())).unwrap_err(),
                OTHER_COMMAND
            );
        }
        for extra in [
            json!({"env": {"A": "b"}}),
            json!({"stdin": "x"}),
            json!({"secret_env": {"A_TOKEN": "secret://once.0"}}),
            json!({"target": {"kind": "sandbox", "sandbox_id": "s"}}),
        ] {
            let mut call = publish();
            call.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            assert_eq!(
                read(&ran("shell::exec", call, say.clone())).unwrap_err(),
                NOT_ALONE
            );
        }
        // The call of another function, or in another namespace.
        assert_eq!(
            read(&ran("made-up::exec", publish(), say.clone())).unwrap_err(),
            NO_CALL
        );
        let far = json!({"function": "shell::exec", "namespace": "far", "payload": publish()});
        assert_eq!(
            read(&ran("agent_call", far, say.clone())).unwrap_err(),
            NO_CALL
        );
        // Not the entry the harness writes for that call, or no turn's call.
        for (at, id) in [(1, "e_other_c1"), (0, "e_t_assistant"), (0, "made-up")] {
            let mut path = ran("shell::exec", publish(), say.clone());
            path[at]["entry_id"] = json!(id);
            assert_eq!(read(&path).unwrap_err(), NO_CALL, "{id}");
        }
        let mut path = ran("shell::exec", publish(), say);
        path[1]["message"]["function_id"] = json!("made-up::exec");
        assert_eq!(read(&path).unwrap_err(), NO_CALL);
    }

    // Prevents: the button of an older command opening the card of a newer one.
    #[test]
    fn an_id_that_two_turns_used_opens_nothing() {
        let mut path = ran("shell::exec", publish(), lacks(&["SHOP_TOKEN"]));
        let later = ran("shell::exec", publish(), lacks(&["OTHER_TOKEN"]));
        path.extend(later.into_iter().map(|mut entry| {
            let id = entry["entry_id"].as_str().unwrap().replace("e_t_", "e_u_");
            entry["entry_id"] = json!(id);
            entry
        }));
        assert_eq!(read(&path).unwrap_err(), SEVERAL);
    }

    #[test]
    fn only_a_failure_for_want_of_a_secret_counts() {
        for details in [
            json!({"exit_code": 2}),
            json!({"exit_code": 0, "missing_secrets": lacks(&["SHOP_TOKEN"])["missing_secrets"]}),
            json!({"missing_secrets": lacks(&["SHOP_TOKEN"])["missing_secrets"]}),
            json!({"exit_code": 2, "missing_secrets": {"names": ["SHOP_TOKEN"]}}),
        ] {
            assert_eq!(
                read(&ran("shell::exec", publish(), details)).unwrap_err(),
                NO_SECRET
            );
        }
    }

    // Prevents: a variable that changes what a program loads or runs, asked for
    // as if it were a password.
    #[test]
    fn a_name_that_takes_no_secret_opens_nothing() {
        for name in [
            "PATH",
            "LD_PRELOAD",
            "LD_KEY",
            "GIT_CONFIG_KEY",
            "HTTPS_PROXY",
            "_TOKEN",
            "TOKEN",
        ] {
            assert_eq!(
                read(&ran("shell::exec", publish(), lacks(&[name]))).unwrap_err(),
                NO_NAME,
                "{name}"
            );
        }
        assert_eq!(
            read(&ran("shell::exec", publish(), lacks(&[]))).unwrap_err(),
            NO_NAME
        );
        assert_eq!(
            read(&ran("shell::exec", publish(), lacks(&["A_KEY"; 9]))).unwrap_err(),
            NO_NAME
        );
        assert_eq!(
            read(&ran("shell::exec", publish(), lacks(&["A_KEY", "A_KEY"]))).unwrap_err(),
            NO_NAME
        );
        for name in ["shop_TOKEN", "1_TOKEN", "A TOKEN_KEY"] {
            assert_eq!(
                read(&ran("shell::exec", publish(), lacks(&[name]))).unwrap_err(),
                NO_NAME,
                "{name}"
            );
        }
    }

    // Prevents: what an agent is told about its own request, read by a person.
    #[test]
    fn a_command_that_cannot_be_shown_says_so_to_the_person() {
        let key = format!("ghp_{}", "aB3xYQ".repeat(6));
        let call = json!({"command": "sh", "args": ["publish.sh", key], "cwd": "/w"});
        let mut said = lacks(&["SHOP_TOKEN"]);
        said["missing_secrets"]["args"] = call["args"].clone();
        assert_eq!(
            read(&ran("shell::exec", call, said)).unwrap_err(),
            NOT_SHOWN
        );
    }
}
