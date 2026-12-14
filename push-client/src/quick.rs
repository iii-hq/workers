//! The `quick` calls a notification may carry (permission-requests §8.2,
//! D34): a device runs them from the lock screen ("Allow once", "Deny"), so
//! `push-client::send` takes only the two calls the apps run, in the shapes
//! the harness writes. Anything else is `INVALID`; the apps check again.
//!
//! - `harness::ask::answer`: `{session_id, question_id, answers: [{header,
//!   choice}], dismissed: false}`, the same card in both calls.
//! - `approval::resolve`: `{session_id, function_call_id, decision,
//!   namespace?}`, `decision` `allow` in `allow` and `deny` in `deny`, the
//!   same held call in both.
//!
//! Neither carries `by`: the app adds who answered.

use serde_json::{Map, Value};

pub const ANSWER_FN: &str = "harness::ask::answer";
pub const RESOLVE_FN: &str = "approval::resolve";
const MAX_ID_BYTES: usize = 256;
const MAX_TEXT_BYTES: usize = 512;
const MAX_ANSWERS: usize = 8;

fn object<'a>(
    value: &'a Value,
    what: &str,
    keys: &[&str],
) -> Result<&'a Map<String, Value>, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what} must be an object"))?;
    if let Some(extra) = map.keys().find(|k| !keys.contains(&k.as_str())) {
        return Err(format!("{what} takes no `{extra}`"));
    }
    Ok(map)
}

fn text<'a>(map: &'a Map<String, Value>, field: &str, max: usize) -> Result<&'a str, String> {
    let value = map
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("quick: `{field}` must be a string"))?;
    if value.is_empty() || value.len() > max || value.chars().any(char::is_control) {
        return Err(format!(
            "quick: `{field}` must be 1-{max} bytes, no control characters"
        ));
    }
    Ok(value)
}

/// `{function_id, payload}`.
fn call<'a>(value: &'a Value, which: &str) -> Result<(&'a str, &'a Map<String, Value>), String> {
    let map = object(
        value,
        &format!("quick.{which}"),
        &["function_id", "payload"],
    )?;
    let function_id = map
        .get("function_id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("quick.{which}.function_id must be a string"))?;
    let payload = map
        .get("payload")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("quick.{which}.payload must be an object"))?;
    Ok((function_id, payload))
}

/// One `harness::ask::answer` payload; its card (`session_id`,
/// `question_id`).
fn answer(payload: &Map<String, Value>) -> Result<(String, String), String> {
    let value = Value::Object(payload.clone());
    let map = object(
        &value,
        "quick: harness::ask::answer's payload",
        &["session_id", "question_id", "answers", "dismissed"],
    )?;
    let session_id = text(map, "session_id", MAX_ID_BYTES)?.to_string();
    let question_id = text(map, "question_id", MAX_ID_BYTES)?.to_string();
    if map.get("dismissed") != Some(&Value::Bool(false)) {
        return Err("quick: harness::ask::answer's `dismissed` must be false".into());
    }
    let answers = map
        .get("answers")
        .and_then(Value::as_array)
        .filter(|a| (1..=MAX_ANSWERS).contains(&a.len()))
        .ok_or_else(|| format!("quick: `answers` must hold 1-{MAX_ANSWERS} answers"))?;
    for answer in answers {
        let answer = object(answer, "quick: an answer", &["header", "choice"])?;
        text(answer, "header", MAX_TEXT_BYTES)?;
        text(answer, "choice", MAX_TEXT_BYTES)?;
    }
    Ok((session_id, question_id))
}

/// One `approval::resolve` payload with its expected `decision`; its held
/// call (`session_id`, `function_call_id`, `namespace`).
fn resolve(
    payload: &Map<String, Value>,
    decision: &str,
) -> Result<(String, String, Option<String>), String> {
    let value = Value::Object(payload.clone());
    let map = object(
        &value,
        "quick: approval::resolve's payload",
        &["session_id", "function_call_id", "decision", "namespace"],
    )?;
    let session_id = text(map, "session_id", MAX_ID_BYTES)?.to_string();
    let function_call_id = text(map, "function_call_id", MAX_ID_BYTES)?.to_string();
    if map.get("decision").and_then(Value::as_str) != Some(decision) {
        return Err(format!(
            "quick.{decision}: approval::resolve's `decision` must be `{decision}`"
        ));
    }
    let namespace = match map.get("namespace") {
        None => None,
        Some(_) => Some(text(map, "namespace", MAX_ID_BYTES)?.to_string()),
    };
    Ok((session_id, function_call_id, namespace))
}

/// Check `payload.quick`, when present.
pub fn check(payload: &Map<String, Value>) -> Result<(), String> {
    let Some(quick) = payload.get("quick") else {
        return Ok(());
    };
    let quick = object(quick, "quick", &["allow", "deny"])?;
    let (Some(allow), Some(deny)) = (quick.get("allow"), quick.get("deny")) else {
        return Err("quick needs both `allow` and `deny`".into());
    };
    let (allow_fn, allow_payload) = call(allow, "allow")?;
    let (deny_fn, deny_payload) = call(deny, "deny")?;
    if allow_fn != deny_fn {
        return Err("quick: `allow` and `deny` must call the same function".into());
    }
    let same = match allow_fn {
        ANSWER_FN => answer(allow_payload)? == answer(deny_payload)?,
        RESOLVE_FN => resolve(allow_payload, "allow")? == resolve(deny_payload, "deny")?,
        _ => {
            return Err(format!(
                "quick may call only {ANSWER_FN} or {RESOLVE_FN}, not `{allow_fn}`"
            ));
        }
    };
    if !same {
        return Err("quick: `allow` and `deny` must answer the same request".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn with(quick: Value) -> Map<String, Value> {
        json!({ "item": {}, "quick": quick })
            .as_object()
            .cloned()
            .unwrap()
    }

    fn ask(choice: &str) -> Value {
        json!({"function_id": ANSWER_FN, "payload": {"session_id": "ses_child", "question_id": "cc_p_7",
            "answers": [{"header": "Permission", "choice": choice}], "dismissed": false}})
    }

    fn approval(decision: &str) -> Value {
        json!({"function_id": RESOLVE_FN, "payload": {"session_id": "ses_root", "function_call_id": "fc_1",
            "decision": decision, "namespace": "default"}})
    }

    // Prevents: a notification action that runs something other than the
    // two answers the apps allow, or a shape they would mis-run (review
    // item 7).
    #[test]
    fn only_the_two_answer_calls_in_their_shapes_pass() {
        assert!(check(&Map::new()).is_ok());
        assert!(
            check(&with(
                json!({"allow": ask("Allow once"), "deny": ask("Deny")})
            ))
            .is_ok()
        );
        assert!(
            check(&with(
                json!({"allow": approval("allow"), "deny": approval("deny")})
            ))
            .is_ok()
        );

        let mut by = ask("Allow once");
        by["payload"]["by"] = json!({"user": "x"});
        let mut dismissed = ask("Deny");
        dismissed["payload"]["dismissed"] = json!(true);
        let mut other_card = ask("Deny");
        other_card["payload"]["question_id"] = json!("cc_p_8");
        let mut no_ns = approval("deny");
        no_ns["payload"]["namespace"] = json!("");
        for (bad, why) in [
            (
                json!({"allow": {"function_id": "shell::exec", "payload": {}}, "deny": ask("Deny")}),
                "another function",
            ),
            (
                json!({"allow": {"function_id": "shell::exec", "payload": {}}, "deny": {"function_id": "shell::exec", "payload": {}}}),
                "not allowed",
            ),
            (json!({"allow": ask("Allow once")}), "one call"),
            (json!({"allow": by, "deny": ask("Deny")}), "by"),
            (
                json!({"allow": ask("Allow once"), "deny": dismissed}),
                "dismissed",
            ),
            (
                json!({"allow": ask("Allow once"), "deny": other_card}),
                "two cards",
            ),
            (
                json!({"allow": approval("deny"), "deny": approval("deny")}),
                "decision",
            ),
            (
                json!({"allow": approval("allow"), "deny": no_ns}),
                "empty namespace",
            ),
            (
                json!({"allow": ask("Allow once"), "deny": ask("Deny"), "x": 1}),
                "extra key",
            ),
            (json!("allow"), "not an object"),
            (json!(null), "null"),
        ] {
            assert!(check(&with(bad)).is_err(), "{why}");
        }
    }
}
