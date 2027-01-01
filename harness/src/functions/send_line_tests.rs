//! What iii's own prompt says only where a function is there for it
//! (`prompt::with_lines`): where it goes, and that it stays as it was.
use super::*;
use crate::clients::FunctionDescriptor;
use crate::types::turn::TurnOptions;

const LINE: &str = "\n\n# Showing something\n\n";

/// The engine has the worker `widgets`, or not.
async fn widgets(stack: &Stack, here: bool) {
    let write = FunctionDescriptor {
        function_id: "widgets::write".into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    let functions = here.then_some(write).into_iter().collect();
    *stack.deps.functions.write().await = Arc::new(crate::discovery::snapshot_of(functions));
}

/// What a turn runs with after a message with these `options`.
async fn say(stack: &Stack, session: &str, options: Value) -> TurnOptions {
    let request =
        json!({ "session_id": session, "message": "hello", "model": "m", "options": options });
    handle(&stack.deps, serde_json::from_value(request).unwrap())
        .await
        .unwrap();
    let mut turn = crate::state::get_turn(&stack.deps.iii, session, 1000)
        .await
        .unwrap()
        .unwrap();
    let options = turn.options.clone();
    turn.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    options
}

async fn prompt(stack: &Stack, session: &str, options: Value) -> String {
    say(stack, session, options).await.system_prompt.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_line_goes_where_widgets_are_offered() {
    let stack = Stack::new().await;
    let all = json!({ "allow": ["*"] });
    for (session, here, functions, goes) in [
        ("offered", true, all.clone(), true),
        (
            "asked",
            true,
            json!({ "allow": ["*"], "ask": ["widgets::*"] }),
            true,
        ),
        ("no-worker", false, all.clone(), false),
        ("not-allowed", true, json!({ "allow": ["shop::*"] }), false),
        (
            "denied",
            true,
            json!({ "allow": ["*"], "deny": ["widgets::write"] }),
            false,
        ),
    ] {
        widgets(&stack, here).await;
        let prompt = prompt(&stack, session, json!({ "functions": functions })).await;
        assert!(prompt.starts_with(crate::prompt::DEFAULT), "{session}");
        assert_eq!(prompt.contains(LINE), goes, "{session}");
    }
}

/// A provider caches the prompt: not a byte of it moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_comes_or_goes_changes_no_prompt() {
    let stack = Stack::new().await;
    for (session, here) in [("with", true), ("without", false)] {
        widgets(&stack, here).await;
        let all = json!({ "functions": { "allow": ["*"] } });
        let first = prompt(&stack, session, all.clone()).await;
        assert_eq!(first.contains(LINE), here);
        for (here, options) in [
            (!here, all.clone()),
            (here, json!({ "functions": { "allow": ["shop::*"] } })),
            // Back to the prompt that is the default.
            (
                !here,
                json!({ "system_prompt_strategy": "enrich", "functions": { "allow": ["*"] } }),
            ),
        ] {
            widgets(&stack, here).await;
            assert_eq!(prompt(&stack, session, options).await, first, "{session}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_has_the_line_where_its_words_are_iiis() {
    let stack = Stack::new().await;
    widgets(&stack, true).await;
    let profile =
        |source: Value| json!({ "name": "P", "system_prompt": "Core.", "source": source });
    let kit = |kit: &str, modified: Value| {
        profile(json!({ "kind": "kit", "kit": kit, "modified": modified }))
    };
    let mut extends = profile(json!({ "kind": "builtin" }));
    extends["extends"] = json!("default");
    let cases = [
        ("builtin", profile(json!({ "kind": "builtin" })), true),
        ("of-the-kit", kit("iii/base", json!(false)), true),
        // One letter of it, and it is the person's.
        ("edited", kit("iii/base", json!(true)), false),
        ("unsaid", kit("iii/base", Value::Null), false),
        ("another-kit", kit("acme/base", json!(false)), false),
        ("extends", extends, false),
        // The name says nothing, and an older directory doesn't either.
        ("default", profile(json!({ "kind": "local" })), false),
        ("iii", profile(Value::Null), false),
    ];
    stack.data.lock().unwrap().profiles = cases
        .iter()
        .map(|(id, profile, _)| (id.to_string(), profile.clone()))
        .collect();
    for (id, _, goes) in &cases {
        let options = json!({ "agent": id, "functions": { "allow": ["*"] } });
        let prompt = prompt(&stack, id, options).await;
        assert!(prompt.starts_with("Core."), "{id}: {prompt}");
        assert_eq!(prompt.contains(LINE), *goes, "{id}");
    }
    let shut = json!({ "agent": "builtin", "functions": { "allow": ["shop::*"] } });
    assert_eq!(prompt(&stack, "shut", shut).await, "Core.");
}

/// The words of a caller, of the person's default, of no prompt at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_that_are_not_iiis_are_left_alone() {
    let stack = Stack::new().await;
    widgets(&stack, true).await;
    let with = |prompt: Value, strategy: &str| json!({ "system_prompt": prompt, "system_prompt_strategy": strategy, "functions": { "allow": ["*"] } });
    let own = prompt(&stack, "own", with(json!("Be brief."), "override")).await;
    assert_eq!(own, "Be brief.");
    let added = prompt(&stack, "added", with(json!("Be brief."), "enrich")).await;
    assert!(added.contains(LINE) && added.ends_with("needs none.\n\nBe brief."));
    let none = say(&stack, "none", with(Value::Null, "disabled")).await;
    assert_eq!(none.system_prompt, None);

    stack.data.lock().unwrap().stored_prompt = Some("Mine.");
    let all = json!({ "functions": { "allow": ["*"] } });
    assert_eq!(prompt(&stack, "stored", all).await, "Mine.");
}

/// Its answer goes to the agent that asked, not to the person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_has_no_line() {
    let stack = Stack::new().await;
    widgets(&stack, true).await;
    stack.data.lock().unwrap().profiles = json!({ "builtin": { "name": "P", "system_prompt": "Core.", "source": { "kind": "builtin" } } });
    let mut parent = crate::types::turn::tests::record();
    parent.session_id = "parent".into();
    parent.options.functions = Some(serde_json::from_value(json!({ "allow": ["*"] })).unwrap());
    crate::state::put_turn(&stack.deps.iii, &parent, 1000)
        .await
        .unwrap();
    for (task, prompt) in [
        (
            json!({ "task": "look", "model": "m" }),
            crate::prompt::DEFAULT,
        ),
        (
            json!({ "task": "look", "model": "m", "agent": "builtin" }),
            "Core.",
        ),
    ] {
        stack
            .data
            .lock()
            .unwrap()
            .state
            .retain(|(_, key), _| !key.contains("created-child"));
        let child = crate::subagent::spawn_from_turn(&stack.deps, &parent, "call-1", &task, false)
            .await
            .unwrap();
        let child = crate::state::get_turn(&stack.deps.iii, &child.session_id, 1000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(child.options.system_prompt.as_deref(), Some(prompt));
    }
}

/// What is shown as the prompt is the one that a conversation has, or would have.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_preview_has_the_line_where_the_prompt_has() {
    let stack = Stack::new().await;
    let shown = async |request: Value| {
        let request = serde_json::from_value(request).unwrap();
        let preview = crate::functions::system_prompt::handle(&stack.deps, request)
            .await
            .unwrap();
        preview.parts[0].body.contains(LINE)
    };
    let all = json!({ "functions": { "allow": ["*"] } });
    let again =
        json!({ "session_id": "had", "selected_prompt": { "name": "mine", "body": "Mine." } });
    widgets(&stack, true).await;
    prompt(&stack, "had", all).await;
    assert!(shown(json!({ "session_id": "new" })).await);
    widgets(&stack, false).await;
    assert!(!shown(json!({ "session_id": "new" })).await);
    assert!(shown(json!({ "session_id": "had" })).await);
    assert!(shown(again).await);
}
