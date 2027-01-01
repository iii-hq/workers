//! What the harness says in a prompt only where a function is there for it
//! (`prompt::with_lines`): where it goes, and that it stays as it was.
use super::*;
use crate::clients::FunctionDescriptor;
use crate::types::turn::TurnOptions;

const ASK: &str = crate::private_form::ASK_ID;
const WRITE: &str = "cockpit::widgets::write";

/// The engine has these functions, and no other.
async fn engine(stack: &Stack, functions: &[&str]) {
    let functions = functions.iter().map(|id| FunctionDescriptor {
        function_id: (*id).into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    });
    *stack.deps.functions.write().await =
        Arc::new(crate::discovery::snapshot_of(functions.collect()));
}

/// The engine has the workers `secrets` and `cockpit`, or neither.
async fn workers(stack: &Stack, here: bool) {
    engine(stack, if here { &[ASK, WRITE] } else { &[] }).await;
}

/// `words`, and after them what is said of `functions`.
fn with(words: &str, functions: &[&str]) -> String {
    crate::prompt::with_lines(words, |line| functions.contains(&line.function))
}

/// What a turn runs with after a message with these `options`.
async fn say(stack: &Stack, session: &str, options: Value) -> TurnOptions {
    let request =
        json!({ "session_id": session, "message": "hello", "model": "m", "options": options });
    handle(&stack.deps, serde_json::from_value(request).unwrap())
        .await
        .unwrap();
    ended(stack, session).await
}

/// What the turn of this session runs with. It has ended since.
async fn ended(stack: &Stack, session: &str) -> TurnOptions {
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
async fn a_line_goes_where_its_function_is_offered() {
    let stack = Stack::new().await;
    let all = json!({ "allow": ["*"] });
    let both = [ASK, WRITE];
    for (session, here, functions, goes) in [
        ("offered", &both[..], all.clone(), &both[..]),
        ("no-widgets", &[ASK], all.clone(), &[ASK]),
        ("no-secrets", &[WRITE], all.clone(), &[WRITE]),
        ("none", &[], all.clone(), &[]),
        (
            "asked",
            &both,
            json!({ "allow": ["*"], "ask": ["cockpit::widgets::*", "secrets::*"] }),
            &both,
        ),
        ("not-allowed", &both, json!({ "allow": ["shop::*"] }), &[]),
        (
            "no-write",
            &both,
            json!({ "allow": ["*"], "deny": [WRITE] }),
            &[ASK],
        ),
        (
            "no-form",
            &both,
            json!({ "allow": ["*"], "deny": ["secrets::*"] }),
            &[WRITE],
        ),
    ] {
        engine(&stack, here).await;
        let prompt = prompt(&stack, session, json!({ "functions": functions })).await;
        assert_eq!(prompt, with(crate::prompt::DEFAULT, goes), "{session}");
    }
}

/// A provider caches the prompt: not a byte of it moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_comes_or_goes_changes_no_prompt() {
    let stack = Stack::new().await;
    let all = json!({ "functions": { "allow": ["*"] } });
    for (session, here) in [("with", true), ("without", false)] {
        workers(&stack, here).await;
        let first = prompt(&stack, session, all.clone()).await;
        let goes: &[&str] = if here { &[ASK, WRITE] } else { &[] };
        assert_eq!(first, with(crate::prompt::DEFAULT, goes));
        for (here, options) in [
            (!here, all.clone()),
            (here, json!({ "functions": { "allow": ["shop::*"] } })),
            // One turn that no person answers: the harness refuses its form.
            (here, json!({ "output": { "type": "json" } })),
            // Back to the prompt that is the default.
            (
                !here,
                json!({ "system_prompt_strategy": "enrich", "functions": { "allow": ["*"] } }),
            ),
        ] {
            workers(&stack, here).await;
            assert_eq!(prompt(&stack, session, options).await, first, "{session}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_profile_has_the_form_and_iiis_alone_have_the_rest() {
    let stack = Stack::new().await;
    workers(&stack, true).await;
    let words = |words: &str, source: Value| json!({ "name": "P", "system_prompt": words, "source": source });
    let profile = |source: Value| words("Core.", source);
    let kit = |kit: &str, modified: Value| {
        profile(json!({ "kind": "kit", "kit": kit, "modified": modified }))
    };
    let local = json!({ "kind": "local" });
    let mut extends = profile(json!({ "kind": "builtin" }));
    extends["extends"] = json!("default");
    // It says something of its own: what is added isn't guessed from that.
    let speaks = "Ask for keys with `secrets::form::ask`.";
    let cases = [
        ("builtin", profile(json!({ "kind": "builtin" })), true),
        ("of-the-kit", kit("iii/base", json!(false)), true),
        // One letter of it, and it is the person's.
        ("edited", kit("iii/base", json!(true)), false),
        ("unsaid", kit("iii/base", Value::Null), false),
        ("another-kit", kit("acme/base", json!(false)), false),
        ("extends", extends, false),
        // The name says nothing, and an older directory doesn't either.
        ("default", profile(local.clone()), false),
        ("iii", profile(Value::Null), false),
        ("speaks", words(speaks, local), false),
    ];
    let profiles: Value = cases
        .iter()
        .map(|(id, profile, _)| (id.to_string(), profile.clone()))
        .collect();
    stack.data.lock().unwrap().profiles = profiles.clone();
    for (id, profile, iiis) in &cases {
        let goes: &[&str] = if *iiis { &[ASK, WRITE] } else { &[ASK] };
        let words = profile["system_prompt"].as_str().unwrap();
        let options = json!({ "agent": id, "functions": { "allow": ["*"] } });
        assert_eq!(prompt(&stack, id, options).await, with(words, goes), "{id}");

        let shut = json!({ "agent": id, "functions": { "allow": ["shop::*"] } });
        assert_eq!(prompt(&stack, &format!("{id}-shut"), shut).await, words);
    }

    // The profile is as its author left it: it is read, and nothing else.
    let data = stack.data.lock().unwrap();
    assert_eq!(data.profiles, profiles);
    let asked = |id: &&str| id.starts_with("directory::agents::");
    let mut calls = data.calls.iter().map(|(id, _)| id.as_str()).filter(asked);
    assert!(calls.all(|id| id == "directory::agents::get"));
}

/// Nobody is there to fill a form in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_begins_with_a_json_turn_has_no_form() {
    let stack = Stack::new().await;
    workers(&stack, true).await;
    stack.data.lock().unwrap().profiles =
        json!({ "mine": { "name": "P", "system_prompt": "Core.", "source": { "kind": "local" } } });
    let mut options = json!({ "functions": { "allow": ["*"] }, "output": { "type": "json" } });
    let first = prompt(&stack, "default", options.clone()).await;
    assert_eq!(first, with(crate::prompt::DEFAULT, &[WRITE]));
    options["agent"] = json!("mine");
    assert_eq!(prompt(&stack, "profile", options).await, "Core.");
}

/// The words of a caller, of the person's default, of no prompt at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_that_are_no_profiles_nor_iiis_are_left_alone() {
    let stack = Stack::new().await;
    workers(&stack, true).await;
    let said = |prompt: Value, strategy: &str| json!({ "system_prompt": prompt, "system_prompt_strategy": strategy, "functions": { "allow": ["*"] } });
    let own = prompt(&stack, "own", said(json!("Be brief."), "override")).await;
    assert_eq!(own, "Be brief.");
    let added = prompt(&stack, "added", said(json!("Be brief."), "enrich")).await;
    let iiis = with(crate::prompt::DEFAULT, &[ASK, WRITE]);
    assert_eq!(added, format!("{iiis}\n\nBe brief."));
    let none = say(&stack, "none", said(Value::Null, "disabled")).await;
    assert_eq!(none.system_prompt, None);

    stack.data.lock().unwrap().stored_prompt = Some("Mine.");
    let all = json!({ "functions": { "allow": ["*"] } });
    assert_eq!(prompt(&stack, "stored", all).await, "Mine.");
}

/// Its answer goes to the agent that asked, not to the person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_has_no_line() {
    let stack = Stack::new().await;
    workers(&stack, true).await;
    let profile =
        |kind: &str| json!({ "name": "P", "system_prompt": "Core.", "source": { "kind": kind } });
    stack.data.lock().unwrap().profiles =
        json!({ "builtin": profile("builtin"), "mine": profile("local") });
    let mut parent = crate::types::turn::tests::record();
    parent.session_id = "parent".into();
    parent.options.functions = Some(serde_json::from_value(json!({ "allow": ["*"] })).unwrap());
    crate::state::put_turn(&stack.deps.iii, &parent, 1000)
        .await
        .unwrap();
    for (agent, prompt) in [
        (Value::Null, crate::prompt::DEFAULT),
        (json!("builtin"), "Core."),
        (json!("mine"), "Core."),
    ] {
        let mut task = json!({ "task": "look", "model": "m" });
        if !agent.is_null() {
            task["agent"] = agent;
        }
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

/// What a task runs with that no turn starts, as a worker or the CLI does.
async fn spawned(stack: &Stack, session: &str, agent: Value, options: Value) -> Option<String> {
    let mut task =
        json!({ "session_id": session, "task": "look", "model": "m", "options": options });
    if !agent.is_null() {
        task["agent"] = agent;
    }
    crate::functions::spawn::handle(&stack.deps, serde_json::from_value(task).unwrap())
        .await
        .unwrap();
    ended(stack, session).await.system_prompt
}

/// It is a conversation at the top, and the harness lets it show a form: it is
/// told what one that begins with a message is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_without_a_parent_turn_has_the_lines() {
    let stack = Stack::new().await;
    workers(&stack, true).await;
    let profile =
        |kind: &str| json!({ "name": "P", "system_prompt": "Core.", "source": { "kind": kind } });
    stack.data.lock().unwrap().profiles =
        json!({ "builtin": profile("builtin"), "mine": profile("local") });
    let all = json!({ "functions": { "allow": ["*"] } });
    let with_words = |strategy: &str| {
        let mut options = all.clone();
        options["system_prompt"] = json!("Be brief.");
        options["system_prompt_strategy"] = json!(strategy);
        options
    };
    let mut json_turn = all.clone();
    json_turn["output"] = json!({ "type": "json" });
    let default = crate::prompt::DEFAULT;
    let iiis = with(default, &[ASK, WRITE]);
    let (none, builtin, mine) = (Value::Null, json!("builtin"), json!("mine"));
    for (session, agent, options, prompt) in [
        ("default", &none, all.clone(), Some(iiis.clone())),
        (
            "builtin",
            &builtin,
            all.clone(),
            Some(with("Core.", &[ASK, WRITE])),
        ),
        ("mine", &mine, all.clone(), Some(with("Core.", &[ASK]))),
        // By its own policy.
        (
            "not-allowed",
            &none,
            json!({ "functions": { "allow": ["shop::*"] } }),
            Some(default.into()),
        ),
        (
            "no-form",
            &mine,
            json!({ "functions": { "allow": ["*"], "deny": ["secrets::*"] } }),
            Some("Core.".into()),
        ),
        // Nobody answers a turn that owes a JSON value.
        (
            "json",
            &none,
            json_turn.clone(),
            Some(with(default, &[WRITE])),
        ),
        ("json-mine", &mine, json_turn, Some("Core.".into())),
        (
            "enrich",
            &none,
            with_words("enrich"),
            Some(format!("{iiis}\n\nBe brief.")),
        ),
        (
            "override",
            &none,
            with_words("override"),
            Some("Be brief.".into()),
        ),
        ("disabled", &none, with_words("disabled"), None),
    ] {
        assert_eq!(
            spawned(&stack, session, agent.clone(), options).await,
            prompt,
            "{session}"
        );
    }

    stack.data.lock().unwrap().stored_prompt = Some("Mine.");
    let stored = spawned(&stack, "stored", none, all).await;
    assert_eq!(stored.as_deref(), Some("Mine."));
}

/// Another task for the same conversation: what was said of a function stays,
/// and nothing comes to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_for_a_conversation_that_is_there_keeps_its_lines() {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().profiles =
        json!({ "mine": { "name": "P", "system_prompt": "Core.", "source": { "kind": "local" } } });
    let all = json!({ "functions": { "allow": ["*"] } });
    for (session, here) in [("with", true), ("without", false)] {
        workers(&stack, here).await;
        let first = spawned(&stack, session, Value::Null, all.clone()).await;
        workers(&stack, !here).await;
        let again = spawned(&stack, session, Value::Null, all.clone()).await;
        assert_eq!(again, first, "{session}");
        // Under a person's words goes only what is for every profile.
        let goes: &[&str] = if here { &[ASK] } else { &[] };
        let other = spawned(&stack, session, json!("mine"), all.clone()).await;
        assert_eq!(other, Some(with("Core.", goes)), "{session}");
    }

    // One that began with a message.
    workers(&stack, true).await;
    let first = prompt(&stack, "said", all.clone()).await;
    workers(&stack, false).await;
    let task = spawned(&stack, "said", Value::Null, all).await;
    assert_eq!(task, Some(first));
}

/// How the default prompt and the built-in `iii` said it before it was a line.
const BEFORE: &str = "\
Always ask for a key, a password, a token or a postal address with a private form, never in the
conversation and never with `harness::ask`: call `secrets::form::ask { title, why, for, name, fields }`.
`for` is the one worker that uses it (see `secrets::form::readers`; to one with `fields` send only
`{ id, suggested }`). Your turn ends there; a notification gives you `secret://NAME` to write where it
takes the value, never the value itself.";

/// A conversation that an older harness began goes on being told, whatever
/// resolves its prompt again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_that_had_the_paragraph_has_the_line() {
    let stack = Stack::new().await;
    workers(&stack, false).await;
    let all = json!({ "allow": ["*"] });
    let begun = async |session: &str, before: &str| {
        prompt(&stack, session, json!({ "functions": all })).await;
        let mut turn = crate::state::get_turn(&stack.deps.iii, session, 1000)
            .await
            .unwrap()
            .unwrap();
        let (top, rest) = crate::prompt::DEFAULT.split_once("\n\n").unwrap();
        turn.options.system_prompt = Some(format!("{top}\n\n{before}{rest}"));
        crate::state::put_turn(&stack.deps.iii, &turn, 1000)
            .await
            .unwrap();
        turn.options.system_prompt.unwrap()
    };
    let asks = with(crate::prompt::DEFAULT, &[ASK]);
    let before = format!("{BEFORE}\n\n");

    begun("enrich", &before).await;
    let added = json!({ "system_prompt": "Be brief.", "system_prompt_strategy": "enrich", "functions": all });
    for _ in 0..2 {
        // Again from the prompt that the first of these left.
        let now = prompt(&stack, "enrich", added.clone()).await;
        assert_eq!(now, format!("{asks}\n\nBe brief."));
    }

    begun("bare", &before).await;
    let bare = json!({ "system_prompt_strategy": "enrich", "functions": all });
    assert_eq!(prompt(&stack, "bare", bare.clone()).await, asks);

    begun("task", &before).await;
    let options = json!({ "functions": all });
    let task = spawned(&stack, "task", Value::Null, options.clone()).await;
    assert_eq!(task, Some(asks));

    // A message that names no prompt leaves it as it is, to the byte.
    let had = begun("said", &before).await;
    assert_eq!(prompt(&stack, "said", options).await, had);

    // One that never had it isn't told now.
    begun("never", "").await;
    let never = prompt(&stack, "never", bare).await;
    assert_eq!(never, crate::prompt::DEFAULT);
}

/// What is shown as the prompt is the one that a conversation has, or would
/// have: also what was added to a person's profile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_preview_has_the_lines_where_the_prompt_has() {
    let stack = Stack::new().await;
    let shown = async |request: Value| {
        let request = serde_json::from_value(request).unwrap();
        let preview = crate::functions::system_prompt::handle(&stack.deps, request)
            .await
            .unwrap();
        preview.parts[0].body.clone()
    };
    let iiis = with(crate::prompt::DEFAULT, &[ASK, WRITE]);
    let again =
        json!({ "session_id": "had", "selected_prompt": { "name": "mine", "body": "Mine." } });
    stack.data.lock().unwrap().profiles =
        json!({ "mine": { "name": "P", "system_prompt": "Core.", "source": { "kind": "local" } } });
    workers(&stack, true).await;
    let all = json!({ "allow": ["*"] });
    prompt(&stack, "had", json!({ "functions": all })).await;
    prompt(&stack, "own", json!({ "agent": "mine", "functions": all })).await;
    assert_eq!(shown(json!({ "session_id": "new" })).await, iiis);
    workers(&stack, false).await;
    assert_eq!(
        shown(json!({ "session_id": "new" })).await,
        crate::prompt::DEFAULT
    );
    assert_eq!(shown(json!({ "session_id": "had" })).await, iiis);
    assert_eq!(shown(again).await, iiis);
    assert_eq!(
        shown(json!({ "session_id": "own" })).await,
        with("Core.", &[ASK])
    );
}
