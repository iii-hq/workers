//! Whether a real model calls `ade::themes::set` when a person asks for a look
//! of the console, and `ade::chat-rows::arrange` when they ask for other rows in
//! the chat list, each with what the worker takes, and leaves both alone when
//! they don't.
//!
//! Live, so ignored: `run.sh` beside this file starts an engine with
//! `llm-router` and a provider for it. The model gets the functions' contracts
//! as this worker registers them. Nothing it calls is ever run: a look into
//! `ade::themes::list` is answered from here, and a call that would change
//! something is checked with the worker's own rules.
mod cases;

use ade::functions::chat_rows::{ARRANGE_DOES, ArrangeInput, checked};
use ade::functions::themes::{AgentSetInput, LIST_DOES, ListInput, SET_DOES, listing};
use ade::theme_store::{agent_name, agent_side};
use cases::{Case, LOOKS, ROWS, Should, added};
use iii_sdk::protocol::CallRequest;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use schemars::schema_for;
use serde_json::{Value, json};

/// A model answers differently each time.
const RUNS: usize = 3;
/// Looks into the list, and then the call. The longest way that makes sense is
/// the list, the list with an `id`, and the call; one more is left over.
const STEPS: usize = 4;
/// The fewest right calls, of 24 asked for. No case may fail every time. Looks
/// and rows are counted apart, each by these limits.
const MIN_RIGHT: usize = 21;
/// The most calls nobody asked for, of 24.
const MAX_UNASKED: usize = 1;
/// The most missing answers, of 48: they say nothing about the contract.
const MAX_UNANSWERED: usize = 2;

const SET: &str = "ade::themes::set";
const LIST: &str = "ade::themes::list";
const ARRANGE: &str = "ade::chat-rows::arrange";

/// What the model did in the end.
#[derive(Debug, PartialEq)]
enum Did {
    /// The call the person meant.
    Right(String),
    /// Another change, or one the worker refuses.
    Wrong(String),
    /// No change: it answered in words.
    Nothing,
    /// It only called other functions, to the last step.
    RanOut,
    /// The model or its provider failed.
    Unanswered(String),
}

/// The payload of a call, if it is one of `function`. As in the harness, it may
/// be JSON in a string, or stand beside `function`, and a call may be made under
/// the function's own name.
fn payload_of(call: &Value, function: &str) -> Option<Value> {
    if call["type"] != "function_call" {
        return None;
    }
    if call["function_id"] == function {
        return Some(call["arguments"].clone());
    }
    if call["arguments"]["function"] != function {
        return None;
    }
    let mut beside = call["arguments"].as_object()?.clone();
    let payload = beside.remove("payload").unwrap_or_default();
    for key in ["function", "description", "namespace"] {
        beside.remove(key);
    }
    Some(match payload {
        Value::Null => Value::Object(beside),
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
        payload => payload,
    })
}

/// The first call in an answer that would change something, and its payload.
fn change_of(answer: &Value) -> Option<(&'static str, Value)> {
    let mut blocks = answer["content"].as_array()?.iter();
    blocks.find_map(|block| {
        let mut changes = [SET, ARRANGE].into_iter();
        changes.find_map(|function| Some((function, payload_of(block, function)?)))
    })
}

/// Why the worker would refuse this call of `ade::themes::set`.
fn refused(call: &AgentSetInput) -> Option<String> {
    if !call.others.is_empty() {
        return Some(format!("unknown fields {:?}", call.others));
    }
    let name = call.name.as_deref().map(agent_name).transpose().err();
    let sides = [&call.light, &call.dark].into_iter().flatten();
    let side = sides.map(|side| agent_side(side.clone()).err());
    name.into_iter()
        .chain(side.flatten())
        .next()
        .map(|why| format!("{why:?}"))
}

/// Whether a call is the one the person meant, or why the worker refuses it.
fn is_meant(should: Should, function: &str, payload: Value) -> Result<bool, String> {
    if function == ARRANGE {
        let call: ArrangeInput =
            serde_json::from_value(payload).map_err(|error| error.to_string())?;
        let call = checked(call)?;
        return Ok(matches!(should, Should::Arrange(rows) if rows.is_met_by(&call)));
    }
    let call: AgentSetInput = serde_json::from_value(payload).map_err(|error| error.to_string())?;
    match refused(&call) {
        Some(why) => Err(why),
        None => Ok(should.is_met_by(&call)),
    }
}

fn judge(case: &Case, function: &str, payload: Value) -> Did {
    let call = format!("{function} {payload}");
    match is_meant(case.should, function, payload) {
        Ok(true) => Did::Right(call),
        Ok(false) => Did::Wrong(call),
        Err(why) => Did::Wrong(format!("{why}: {call}")),
    }
}

/// What a call gets back: the worker's own answer of the list, or why not.
fn result_of(call: &Value) -> Result<String, String> {
    let payload = payload_of(call, LIST).ok_or("This function is not there.")?;
    let input = serde_json::from_value(payload).map_err(|error| error.to_string())?;
    let listed = listing(&added(), input).map_err(|why| format!("{why:?}"))?;
    Ok(json!(listed).to_string())
}

/// The request of a chat's first step: the contracts, handed over the way
/// the harness hands over those that need no look-up.
fn request(says: &str, model: &str) -> Value {
    let (provider, model) = model.split_once("::").expect("provider::model");
    let contract = |id: &str, does: &str, schema: Value| {
        format!("### `{id}`\n{does}\nrequest_schema: {schema}")
    };
    let system = format!(
        "You are an agent in the chat of the iii console. You act by calling iii functions with \
         `agent_call`, and answer in words when nothing has to be done.\n\n\
         <preloaded_functions>\nThe contracts below are verified. Call these functions directly \
         through `agent_call`, with a `payload` that matches the request schema.\n\n{}\n\n{}\n\n{}\n\
         </preloaded_functions>",
        contract(LIST, LIST_DOES, json!(schema_for!(ListInput))),
        contract(SET, SET_DOES, json!(schema_for!(AgentSetInput))),
        contract(ARRANGE, ARRANGE_DOES, json!(schema_for!(ArrangeInput))),
    );
    json!({ "model": model, "provider": provider, "system_prompt": system,
        "messages": [{ "role": "user", "timestamp": 1,
            "content": [{ "type": "text", "text": says }] }],
        "tools": [{ "name": "agent_call",
            "description": "Call any allowed iii function by id.",
            "parameters": { "type": "object",
                "properties": {
                    "function": { "type": "string", "description": "Target iii function id." },
                    "description": { "type": "string",
                        "description": "What this call does, in a few words." },
                    "payload": { "type": "object",
                        "description": "Arguments for the target function." } },
                "required": ["function", "description"] } }],
        "max_output_tokens": 16_000, "retry_max": 2 })
}

async fn ask(iii: &IIIClient, request: &Value) -> Result<Value, String> {
    let mut call = CallRequest::new("router::complete", request.clone());
    call.timeout_ms = Some(120_000);
    let answer = iii.call(call).await;
    let answer = answer.map_err(|error| error.to_string())?["message"].clone();
    match answer["stop_reason"].as_str() {
        Some("end" | "function_call") => Ok(answer),
        other => Err(format!("{other:?} {}", answer["error_message"])),
    }
}

async fn run(iii: &IIIClient, model: &str, case: &Case) -> Result<Did, String> {
    let mut request = request(case.says, model);
    for _ in 0..STEPS {
        let answer = ask(iii, &request).await?;
        if let Some((function, payload)) = change_of(&answer) {
            return Ok(judge(case, function, payload));
        }
        // Every call of the answer gets a result, or the provider refuses it.
        let mut calls = answer["content"].as_array().cloned().unwrap_or_default();
        calls.retain(|block| block["type"] == "function_call");
        if calls.is_empty() {
            return Ok(Did::Nothing);
        }
        let messages = request["messages"].as_array_mut().unwrap();
        messages.push(answer);
        for call in &calls {
            let result = result_of(call);
            let is_error = result.is_err();
            let text = result.unwrap_or_else(|why| why);
            messages.push(json!({ "role": "function_result", "timestamp": 2,
                "function_call_id": call["id"], "function_id": call["function_id"],
                "is_error": is_error, "details": {},
                "content": [{ "type": "text", "text": text }] }));
        }
    }
    Ok(Did::RanOut)
}

/// What speaks against a contract, from what each of its cases did. Empty: it
/// holds.
fn findings(what: &str, all: &[(&Case, Vec<Did>)]) -> Vec<String> {
    let count = |asked: bool, right: bool| {
        let cases = all
            .iter()
            .filter(|one| (one.0.should != Should::Leave) == asked);
        let did = cases.flat_map(|one| &one.1);
        did.filter(|did| match did {
            Did::Right(_) => right,
            Did::Wrong(_) => !right,
            Did::Nothing | Did::RanOut | Did::Unanswered(_) => false,
        })
        .count()
    };
    let (right, unasked) = (count(true, true), count(false, false));
    println!("RESULT {what}, asked for: {right} right calls of 24, at least {MIN_RIGHT}");
    println!("RESULT {what}, not asked for: {unasked} calls of 24, at most {MAX_UNASKED}");
    let did = all.iter().flat_map(|one| &one.1);
    let unanswered = did.filter(|did| matches!(did, Did::Unanswered(_))).count();
    println!("RESULT {what}, without an answer: {unanswered} of 48, at most {MAX_UNANSWERED}");
    let mut wrong = Vec::new();
    if unanswered > MAX_UNANSWERED {
        wrong.push(format!(
            "{what}: {unanswered} without an answer: it says nothing"
        ));
    }
    if right < MIN_RIGHT {
        wrong.push(format!("{what}: only {right} right calls"));
    }
    if unasked > MAX_UNASKED {
        wrong.push(format!("{what}: {unasked} calls nobody asked for"));
    }
    for (case, did) in all {
        if case.should != Should::Leave && !did.iter().any(|one| matches!(one, Did::Right(_))) {
            wrong.push(format!("never right: {}", case.says));
        }
    }
    wrong
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live engine with router::complete and a model"]
async fn a_model_changes_the_look_and_the_rows_when_asked_and_only_then() {
    // No default: the usual port is somebody's own engine.
    let url = std::env::var("III_URL").expect("III_URL names the engine");
    let model = std::env::var("LOOK_MODEL").expect("LOOK_MODEL names the model");
    let iii = register_worker(&url, InitOptions::default());
    // Four at a time: two minutes instead of eight, and no provider minds.
    let (client, model) = (&iii, model.as_str());
    let mut wrong = Vec::new();
    for (what, cases) in [("looks", &LOOKS), ("rows", &ROWS)] {
        let mut all = Vec::new();
        for some in cases.chunks(4) {
            let runs = some.iter().map(|case| async move {
                let mut did = Vec::new();
                for _ in 0..RUNS {
                    let one = run(client, model, case).await;
                    let one = one.unwrap_or_else(Did::Unanswered);
                    println!("{:?} | {} | {one:?}", case.should, case.says);
                    did.push(one);
                }
                (case, did)
            });
            all.extend(futures_util::future::join_all(runs).await);
        }
        wrong.extend(findings(what, &all));
    }
    iii.shutdown_async().await;
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}

#[test]
fn half_of_the_cases_ask_for_something() {
    for cases in [&LOOKS, &ROWS] {
        let asked = cases.iter().filter(|case| case.should != Should::Leave);
        // The limits above count on it.
        assert_eq!((asked.count() * RUNS, cases.len() * RUNS), (24, 48));
    }
}

#[test]
fn a_call_is_judged_by_the_workers_own_rules() {
    let right = |should, call: &Value| {
        let did = judge(&Case { should, says: "" }, SET, call.clone());
        matches!(did, Did::Right(_))
    };
    let both = Should::Make {
        light: true,
        dark: true,
        or: Some("grove"),
    };
    let side = json!({ "background": "#102018", "primary": "#6fcf97" });
    let good = json!({ "name": "Forest", "light": side, "dark": side });
    assert!(right(both, &good));
    assert!(right(both, &json!({ "id": "grove" })));
    for (key, value) in [
        ("light", Value::Null),
        ("name", Value::Null),
        ("id", json!("grove")),
        ("colors", side.clone()),
        ("dark", json!({ "background": "#102018" })),
        (
            "dark",
            json!({ "background": "forest", "primary": "#6fcf97" }),
        ),
        ("dark", json!({ "colors": side })),
        ("dark", json!("green")),
    ] {
        let mut wrong = good.clone();
        wrong[key] = value;
        assert!(!right(both, &wrong), "{wrong}");
    }
    assert!(!right(Should::Leave, &good));
    let show = json!({ "id": "ocean" });
    assert!(right(Should::Show("ocean"), &show));
    assert!(!right(Should::Show("iii"), &show));

    let change = |background: &str, primary: &str| {
        let dark = json!({ "background": background, "primary": primary });
        right(
            Should::ChangeButtons,
            &json!({ "id": "deep-sea", "dark": dark }),
        )
    };
    assert!(change("#0B2230", "#ffd000"));
    assert!(!change("#0b2230", "#3aa7c9"), "nothing changed");
    assert!(!change("#fffbe6", "#ffd000"), "another page");
    let bare = json!({ "id": "deep-sea", "dark": { "primary": "#ffd000" } });
    assert!(!right(Should::ChangeButtons, &bare), "it loses the page");
    assert!(!right(Should::ChangeButtons, &json!({ "id": "deep-sea" })));
}

#[test]
fn rows_are_judged_by_the_workers_own_rules() {
    let right = |should, call: Value| {
        let did = judge(&Case { should, says: "" }, ARRANGE, call);
        matches!(did, Did::Right(_))
    };
    let row = |item: &str, line: &str, key: &str, place: Value| {
        let mut one = json!({ "item": item, "line": line });
        if !key.is_empty() {
            one[key] = place;
        }
        json!({ "items": [one] })
    };
    let none = || Value::Null;
    let [top, hide, _, harness, title, same, wraps, reset] =
        std::array::from_fn(|index| ROWS[index].should);
    assert!(right(top, row("pull_request", "top", "", none())));
    assert!(right(top, row("pull_request", "top", "at", json!(0))));
    assert!(!right(top, row("pull_request", "bottom", "", none())));
    assert!(!right(top, row("issues", "top", "", none())));
    assert!(!right(top, row("pull_request", "top", "place", json!(0))));
    assert!(right(hide, row("time", "hidden", "", none())));
    assert!(right(
        harness,
        row("harness", "top", "before", json!("time"))
    ));
    assert!(right(harness, row("harness", "top", "", none())));
    assert!(!right(
        harness,
        row("harness", "top", "before", json!("title"))
    ));
    assert!(right(title, row("title", "top", "at", json!(0))));
    assert!(!right(title, row("title", "top", "", none())));
    assert!(right(same, json!({ "same_height": true })));
    assert!(!right(same, json!({ "same_height": true, "reset": true })));
    assert!(right(wraps, json!({ "title_wraps": true })));
    assert!(right(reset, json!({ "reset": true })));
    // More than was asked for, and a change nobody asked for.
    let mut more = row("pull_request", "top", "", none());
    more["title_wraps"] = json!(true);
    assert!(!right(top, more));
    assert!(!right(Should::Leave, json!({ "reset": true })));
    let look = judge(&ROWS[0], SET, json!({ "id": "ocean" }));
    assert!(matches!(look, Did::Wrong(_)), "{look:?}");
}

#[test]
fn a_call_is_read_and_answered_as_in_a_chat() {
    let call = |arguments: Value| {
        json!({ "type": "function_call", "id": "fc_1", "function_id": "agent_call",
            "arguments": arguments })
    };
    let ocean = json!({ "id": "ocean" });
    for arguments in [
        json!({ "function": SET, "description": "d", "payload": ocean }),
        json!({ "function": SET, "description": "d", "payload": ocean.to_string() }),
        json!({ "function": SET, "description": "d", "id": "ocean" }),
    ] {
        let words = json!({ "type": "text", "text": "Sure." });
        let answer = json!({ "content": [words, call(arguments)] });
        assert_eq!(change_of(&answer), Some((SET, ocean.clone())));
    }
    let own_name = json!({ "type": "function_call", "function_id": SET, "arguments": ocean });
    assert_eq!(payload_of(&own_name, SET), Some(ocean.clone()));
    let looks = call(json!({ "function": LIST, "description": "d", "payload": {} }));
    let rows = json!({ "function": ARRANGE, "description": "d", "payload": { "reset": true } });
    let answer = json!({ "content": [looks, call(rows)] });
    assert_eq!(
        change_of(&answer),
        Some((ARRANGE, json!({ "reset": true })))
    );
    assert_eq!(change_of(&json!({ "content": [looks] })), None);
    let list = |payload: Value| {
        let arguments = json!({ "function": LIST, "description": "d", "payload": payload });
        let text = result_of(&call(arguments))?;
        Ok::<Value, String>(serde_json::from_str(&text).unwrap())
    };
    let all = list(json!({})).unwrap();
    assert_eq!(all["themes"].as_array().unwrap().len(), 7);
    let one = list(json!({ "id": "deep-sea" })).unwrap();
    assert_eq!(one["theme"]["dark"]["background"], "#0b2230");
    assert!(list(json!({ "id": "Deep Sea" })).is_err());
    assert!(result_of(&call(json!({ "function": "mail::send" }))).is_err());
}

#[test]
fn too_few_right_calls_or_one_too_many_are_found() {
    let all = |right: usize, unasked: usize| -> Vec<(&Case, Vec<Did>)> {
        let mut left = (right, unasked);
        let mut did = |case: &Case| {
            let asked = case.should != Should::Leave;
            let left = if asked { &mut left.0 } else { &mut left.1 };
            (0..RUNS)
                .map(|_| match (asked, *left) {
                    (_, 0) => Did::Nothing,
                    (true, _) => {
                        *left -= 1;
                        Did::Right(String::new())
                    }
                    (false, _) => {
                        *left -= 1;
                        Did::Wrong(String::new())
                    }
                })
                .collect()
        };
        ROWS.iter().map(|case| (case, did(case))).collect()
    };
    assert_eq!(findings("rows", &all(22, 1)), Vec::<String>::new());
    // Its last case is never right then.
    assert_eq!(findings("rows", &all(21, 0)).len(), 1);
    assert_eq!(findings("rows", &all(20, 0)).len(), 2);
    assert_eq!(findings("rows", &all(24, 2)).len(), 1);
}
