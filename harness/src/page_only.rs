//! Tools an MCP server marks for its app's page only (`_meta.ui.visibility`
//! without `model`; mcp-client writes it into the function's metadata). As MCP
//! Apps hosts do, an agent's call to one is refused, not just left out of its
//! lists. Whoever calls it for the page is not an agent and isn't asked here.

use std::collections::BTreeSet;

use futures_util::future::join_all;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

const READ_MS: u64 = 5_000;

/// `Err`, in words for the agent, when this call reaches such a tool: by
/// itself, or as a call its payload names. Read from the registry now, for a
/// server can change what it says of its tools.
pub async fn check(
    iii: &IIIClient,
    function_id: &str,
    namespace: Option<&str>,
    payload: &Value,
) -> Result<(), String> {
    let namespace = crate::clients::engine::resolve_namespace(function_id, namespace);
    let reached: BTreeSet<_> = crate::limits::reached(function_id, &namespace, payload)
        .into_iter()
        .filter(|(id, _)| is_mcp(id))
        .collect();
    let read = reached.iter().map(|(id, namespace)| of(iii, id, namespace));
    join_all(read).await.into_iter().collect()
}

/// Only mcp-client's functions carry the mark, so no other call waits for a
/// look at the registry. An old mesh writes the machine before the id.
fn is_mcp(function_id: &str) -> bool {
    function_id.starts_with("mcp::") || function_id.contains("::mcp::")
}

async fn of(iii: &IIIClient, function_id: &str, namespace: &str) -> Result<(), String> {
    let read = CallRequest {
        function_id: "engine::functions::info".into(),
        payload: json!({ "function_id": function_id, "namespace": namespace }),
        action: None,
        timeout_ms: Some(READ_MS),
    };
    match iii.call(read).await {
        Ok(info) if for_the_page_only(&info["metadata"]) => Err(format!(
            "`{function_id}` is only for its app's page, not for agents."
        )),
        Ok(_) => Ok(()),
        // The call itself says so, and what is there instead.
        Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("not_found") => Ok(()),
        Err(error) => {
            tracing::warn!(function_id, %error, "could not read whom an MCP tool is for");
            Err(format!(
                "`{function_id}` was not run: whether it is for agents couldn't be read. Try again."
            ))
        }
    }
}

/// No mark is one for everybody. One that can't be read is none for the model.
fn for_the_page_only(metadata: &Value) -> bool {
    let visibility = &metadata["ui"]["visibility"];
    let names_the_model = |who: &Vec<Value>| who.iter().any(|who| who == "model");
    !visibility.is_null() && !visibility.as_array().is_some_and(names_the_model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::observe::{OBSERVE_ID, invoke};
    use crate::policy::CompiledPolicy;
    use crate::side_chat::tests::{Fake, MAIN};
    use crate::types::turn::FunctionPolicy;

    const PAGE: &str = "mcp::garden::save_view";
    const BOTH: &str = "mcp::garden::show_beds";
    const PLAIN: &str = "mcp::garden::water";
    const AWAY: &str = "mcp::garden::away";

    async fn garden() -> Fake {
        let fake = Fake::with_conversation().await;
        let ui = |visibility: Value| json!({ "ui": { "visibility": visibility } });
        fake.data.lock().unwrap().functions = [
            (PAGE, ui(json!(["app"]))),
            (BOTH, ui(json!(["app", "model"]))),
            (PLAIN, json!({ "mcp": { "server": "garden" } })),
            (AWAY, Value::Null),
        ]
        .map(|(id, metadata)| (id.to_string(), metadata))
        .into();
        fake
    }

    /// What the agent gets, and whether `id` ran.
    async fn called(fake: &Fake, id: &str, payload: Value) -> (bool, String) {
        let policy = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..FunctionPolicy::default()
        }));
        let before = fake.calls_to(id).len();
        let engine = fake.deps.engine().await;
        let result = invoke(
            &fake.deps, &engine, &policy, id, None, &payload, MAIN, true, None,
        )
        .await;
        let ran = fake.calls_to(id).len() > before;
        assert!(ran || result.is_error, "{id}");
        (ran, serde_json::to_string(&result.content).unwrap())
    }

    fn step(id: &str) -> Value {
        json!({ "function": id, "payload": {} })
    }

    #[test]
    fn the_mark_is_a_list_that_leaves_the_model_out() {
        for (visibility, only) in [
            (Value::Null, false),
            (json!(["model"]), false),
            (json!(["model", "app"]), false),
            (json!(["app"]), true),
            // Odd ones say something, and not that it is for the model.
            (json!([]), true),
            (json!("app"), true),
            (json!("model"), true),
            (json!({ "model": true }), true),
            (json!(["Model"]), true),
        ] {
            let metadata = json!({ "ui": { "visibility": visibility } });
            assert_eq!(for_the_page_only(&metadata), only, "{visibility}");
        }
        for metadata in [Value::Null, json!({}), json!({ "ui": "odd" })] {
            assert!(!for_the_page_only(&metadata), "{metadata}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_never_runs_a_tool_for_the_page_only() {
        let fake = garden().await;
        let (ran, said) = called(&fake, PAGE, json!({})).await;
        assert!(!ran && said.contains("only for its app's page"), "{said}");
        for id in [BOTH, PLAIN] {
            assert!(called(&fake, id, json!({})).await.0, "{id}");
        }
        // Nobody can say whom it is for.
        let (ran, said) = called(&fake, AWAY, json!({})).await;
        assert!(!ran && said.contains("couldn't be read"), "{said}");
        // The page's own call doesn't come through here.
        let page = CallRequest {
            function_id: PAGE.into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(READ_MS),
        };
        assert!(fake.deps.iii.call(page).await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nor_as_a_step_of_a_pipe_or_a_batch() {
        let fake = garden().await;
        let pipe = |id: &str| json!({ "through": [step(PLAIN), step(id)] });
        let batch = |id: &str| json!({ "calls": [step(PLAIN), step(id)] });
        for (id, runs) in [(PAGE, false), (BOTH, true)] {
            let nested = json!({ "calls": [{ "function": "fp::pipe", "payload": pipe(id) }] });
            for (outer, payload) in [
                ("fp::pipe", pipe(id)),
                ("fp::batch", batch(id)),
                ("fp::batch", nested),
            ] {
                let (ran, said) = called(&fake, outer, payload).await;
                assert_eq!(ran, runs, "{outer} {id}: {said}");
            }
        }
    }

    // Prevents: one refusal letting through what another one refuses, when
    // calls for the person, for nobody's agent and for the page meet in one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn beside_or_inside_each_other_each_refusal_holds() {
        let fake = garden().await;
        let refused = [
            ("harness::projects::update", "only a person changes"),
            ("harness::app::choose", "Agents never call"),
            (PAGE, "only for its app's page"),
        ];
        let orders: [&[usize]; 15] = [
            &[0],
            &[1],
            &[2],
            &[0, 1],
            &[1, 0],
            &[0, 2],
            &[2, 0],
            &[1, 2],
            &[2, 1],
            &[0, 1, 2],
            &[0, 2, 1],
            &[1, 0, 2],
            &[1, 2, 0],
            &[2, 0, 1],
            &[2, 1, 0],
        ];
        let around = |steps: Vec<Value>| {
            let pipe = json!({ "through": steps });
            let last = json!({ "function": "fp::pipe", "payload": pipe });
            [
                ("fp::pipe", pipe),
                ("fp::batch", json!({ "calls": steps })),
                ("fp::batch", json!({ "calls": [step(BOTH), last] })),
            ]
        };
        for order in orders {
            let mut steps = vec![step(PLAIN)];
            steps.extend(order.iter().map(|at| step(refused[*at].0)));
            steps.push(step(BOTH));
            for (outer, payload) in around(steps) {
                let (ran, said) = called(&fake, outer, payload).await;
                let why = order.iter().any(|at| said.contains(refused[*at].1));
                assert!(!ran && why, "{outer} {order:?}: {said}");
            }
        }
        // The same without them runs, so it was they that were refused.
        for (outer, payload) in around(vec![step(PLAIN), step(BOTH)]) {
            let (ran, said) = called(&fake, outer, payload).await;
            assert!(ran, "{outer}: {said}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nor_through_what_it_observes() {
        let fake = garden().await;
        let observe = |target: Value, conditions: Value| {
            json!({ "function_id": "shop::restock", "namespace": "default",
                "target": target, "conditions": conditions,
                "lifecycle": { "expires_in_ms": 60_000 } })
        };
        let page = json!({ "function_id": PAGE });
        let in_a_pipe = json!({ "function_id": "fp::pipe",
            "payload": { "through": [step(PAGE)] } });
        for (target, conditions) in [
            (page.clone(), json!([])),
            (in_a_pipe.clone(), json!([])),
            // One that only notifies, on a condition.
            (Value::Null, json!([page.clone()])),
        ] {
            let asked = observe(target, conditions);
            let (_, said) = called(&fake, OBSERVE_ID, asked.clone()).await;
            assert!(said.contains("only for its app's page"), "{asked}: {said}");
        }
        let gate = json!({ "function_id": crate::hooks::ON_POST_TURN_FN, "target": page });
        let (_, said) = called(&fake, OBSERVE_ID, gate).await;
        assert!(said.contains("only for its app's page"), "{said}");
    }
}
