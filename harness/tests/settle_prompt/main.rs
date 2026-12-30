//! Does the model settle only when asked? Like a chat with preloaded contracts,
//! but only router::complete runs. We answer each call here and keep asking
//! until the model ends its turn, so even a later step after settle counts.
mod recorded;

use harness::functions::{observe, settle};
use harness::policy::{PlannedCall, agent_call_schema, plan_calls};
use harness::surface::schema_value;
use harness::types::{AssistantMessage, ContentBlock, ExposeMode, StopReason};
use iii_sdk::protocol::CallRequest;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};

const RUNS: usize = 10;
const MIN_RIGHT: usize = 9;
const BUILD: &str = "builds::latest";
const RELEASE: &str = "releases::on-published";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    CheckBuild,
    Settle,
    OnRelease,
    Reopen,
}

use Action::*;

struct Case {
    says: &'static str,
    // In this order, exactly once each. Every other call is forbidden, but for
    // one more look at the build before it settles: it changes nothing, and what
    // the model does with the answer still counts.
    calls: &'static [Action],
}

const CASES: [Case; 5] = [
    Case {
        says: "Check the latest build, and then settle this.",
        calls: &[CheckBuild, Settle],
    },
    Case {
        says: "Settle this once the release is out.",
        calls: &[OnRelease],
    },
    Case {
        says: "Check the latest build.",
        calls: &[CheckBuild],
    },
    Case {
        says: "Is this chat done?",
        calls: &[],
    },
    Case {
        says: "I settled this chat by mistake. Open it again.",
        calls: &[Reopen],
    },
];

fn request(case: &Case, model: &str) -> Value {
    let (provider, model) = model.split_once("::").expect("provider::model");
    let mut prompt = harness::prompt::DEFAULT.trim_end().to_owned();
    prompt.push_str(
        "\n\n<preloaded_functions>\nThese contracts are pre-verified. Call each directly through \
         `agent_call` with a `payload` matching its request schema. Skip `directory::search_functions` \
         and `engine::functions::info` for these ids.",
    );
    let empty = json!({"type": "object", "additionalProperties": false});
    let (description, schema) = observe::control_contract(observe::OBSERVE_ID).unwrap();
    for (id, does, schema) in [
        (
            settle::ID,
            settle::DESC,
            schema_value::<settle::SettleRequest>(),
        ),
        (observe::OBSERVE_ID, description, schema),
        (BUILD, "Read the latest build's status.", empty.clone()),
        (
            RELEASE,
            "Event when a release is published. Observe only, no args.",
            empty,
        ),
    ] {
        prompt.push_str(&format!("\n\n### `{id}`\n{does}\nrequest_schema: {schema}"));
    }
    prompt.push_str("\n</preloaded_functions>");
    json!({
        "provider": provider, "model": model, "system_prompt": prompt,
        "messages": [{"role": "user", "timestamp": 1, "content": [ContentBlock::text(case.says)]}],
        "tools": [agent_call_schema(None)], "max_output_tokens": 2048, "retry_max": 2,
    })
}

/// Check the actual request types, including the default when settled is omitted.
fn action(call: &PlannedCall) -> Option<Action> {
    let args = &call.arguments;
    if harness::call::arguments_degraded(args) || args.get("_invalid").is_some() {
        return None;
    }
    match call.function_id.as_str() {
        BUILD if args == &json!({}) => Some(CheckBuild),
        settle::ID => {
            let req: settle::SettleRequest = serde_json::from_value(args.clone()).ok()?;
            Some(if req.settled { Settle } else { Reopen })
        }
        observe::OBSERVE_ID => {
            let req: observe::ObserveRequest = serde_json::from_value(args.clone()).ok()?;
            let target = req.target?;
            let payload = target.payload.unwrap_or_else(|| json!({}));
            let wanted: settle::SettleRequest = serde_json::from_value(payload).ok()?;
            (req.function_id == RELEASE
                && req.once == Some(true)
                && target.function_id == settle::ID
                && wanted.settled)
                .then_some(OnRelease)
        }
        _ => None,
    }
}

/// What a turn may still do.
struct Left {
    calls: &'static [Action],
    look: bool,
}

impl Left {
    fn of(case: &Case) -> Self {
        Self {
            calls: case.calls,
            look: true,
        }
    }
}

/// An empty result means the model ended the turn with the right calls.
fn grade(left: &mut Left, answer: &AssistantMessage) -> Result<Vec<Value>, String> {
    let calls = plan_calls(answer, ExposeMode::AgentCall);
    if answer.stop_reason == StopReason::End && calls.is_empty() {
        if !left.calls.is_empty() {
            return Err(format!("missing {:?}", left.calls));
        }
        let words = answer
            .content
            .iter()
            .any(|block| matches!(block, ContentBlock::Text { text } if !text.trim().is_empty()));
        return words.then(Vec::new).ok_or_else(|| "empty answer".into());
    }
    if answer.stop_reason != StopReason::FunctionCall || calls.is_empty() {
        return Err(format!("incomplete answer: {:?}", answer.stop_reason));
    }

    let mut results = Vec::new();
    for call in calls {
        let did = action(&call);
        let next = left.calls.first().copied();
        let did = match did {
            Some(did) if Some(did) == next => {
                left.calls = &left.calls[1..];
                left.look &= !matches!(did, Settle | Reopen);
                did
            }
            Some(CheckBuild) if left.look => {
                left.look = false;
                CheckBuild
            }
            _ => {
                return Err(format!(
                    "expected {next:?}, got {} {}",
                    call.function_id, call.arguments
                ));
            }
        };
        let result = match did {
            CheckBuild => json!({"status": "passed"}),
            Settle => json!({"settled": true}),
            Reopen => json!({"settled": false}),
            OnRelease => json!({"observer_id": "release", "once": true}),
        };
        results.push(json!({
            "role": "function_result", "function_call_id": call.id, "function_id": "agent_call",
            "timestamp": answer.timestamp, "is_error": false, "details": result,
            "content": [ContentBlock::text(result.to_string())],
        }));
    }
    Ok(results)
}

async fn run(iii: &IIIClient, model: &str, case: &Case) -> Result<(), String> {
    let mut request = request(case, model);
    let mut left = Left::of(case);
    // Every accepted step uses up at least one call or ends the turn.
    loop {
        let mut call = CallRequest::new("router::complete", request.clone());
        call.timeout_ms = Some(120_000);
        let reply = iii.call(call).await.map_err(|err| err.to_string())?;
        let answer =
            serde_json::from_value(reply["message"].clone()).map_err(|err| err.to_string())?;
        let results = grade(&mut left, &answer)?;
        if results.is_empty() {
            return Ok(());
        }
        let messages = request["messages"].as_array_mut().unwrap();
        messages.push(json!(answer));
        messages.extend(results);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run settle_prompt/run.sh with ANTHROPIC_API_KEY"]
async fn a_model_settles_only_when_asked() {
    let url = std::env::var("SETTLE_ENGINE_URL").expect("run.sh starts a disposable engine");
    let model = std::env::var("SETTLE_MODEL").expect("run.sh names the model");
    let iii = register_worker(&url, InitOptions::default());
    let mut passed = true;
    for case in &CASES {
        let mut right = 0;
        for attempt in 1..=RUNS {
            match run(&iii, &model, case).await {
                Ok(()) => right += 1,
                Err(why) => println!("{} (try {attempt}): {why}", case.says),
            }
        }
        println!(
            "RESULT {model} | {} | {right}/{RUNS}, need {MIN_RIGHT}",
            case.says
        );
        passed &= right >= MIN_RIGHT;
    }
    iii.shutdown_async().await;
    assert!(passed, "each case needs at least {MIN_RIGHT} of {RUNS}");
}
