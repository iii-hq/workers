use super::*;
use crate::clients::FunctionDescriptor;
use crate::config::WorkerConfig;
use crate::projects::{NewProject, ProjectPatch};
use crate::types::turn::ExposeMode;

fn switches(value: Value) -> ToolSwitches {
    ToolSwitches::read(&value)
}

fn merged(stored: Value, patch: Value) -> Value {
    ToolsPatch::parse(&patch).unwrap().merge_into(&stored)
}

/// An engine that answers nothing, `general` in the settings, and a projects
/// file of its own.
async fn offline(general: Value) -> (Deps, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let deps = crate::functions::observe::tests::disconnected_deps();
    let cfg = WorkerConfig {
        projects_file_path: dir.path().join("projects.json").to_string_lossy().into(),
        tools: switches(general),
        ..WorkerConfig::default()
    };
    crate::configuration::apply_config(&deps.config, cfg).await;
    (deps, dir)
}

async fn project(deps: &Deps, folder: &str, tools: Value) -> String {
    let path = deps.cfg().await.projects_file_path.clone();
    let new = NewProject {
        name: folder.trim_start_matches('/').into(),
        color: "teal".into(),
        folders: vec![folder.into()],
        account: None,
        autocompact: None,
        skip_permissions: None,
        tools: Some(tools),
    };
    let written = deps.projects.create(&path, new, None).await.unwrap();
    written.project.id
}

async fn policy_off(deps: &Deps, off: ToolsOff) -> CompiledPolicy {
    let functions = FunctionPolicy {
        allow: vec!["*".into()],
        deny: Vec::new(),
        expose: ExposeMode::AgentCall,
        ..Default::default()
    };
    policy_with(deps, Some(&functions), Some(&off)).await
}

fn off(value: Value) -> ToolsOff {
    ToolsOff::of(None, &switches(value))
}

fn window(messages: Value) -> Window {
    let messages: Vec<AgentMessage> = serde_json::from_value(messages).unwrap();
    let rows = messages.into_iter().enumerate();
    Window {
        candidate: rows.map(|(at, m)| (format!("e{at}"), m)).collect(),
        new_order: None,
    }
}

fn said(role: &str, text: &str) -> Value {
    match role {
        "user" => json!({"role": "user", "timestamp": 1,
            "content": [{"type": "text", "text": text}]}),
        _ => json!({"role": "function_result", "function_call_id": "c", "timestamp": 1,
            "function_id": SKILLS_GET_ID, "is_error": false, "details": {"id": text},
            "content": [{"type": "text", "text": "the skill's text"}]}),
    }
}

/// Prevents: a project that cannot except itself from the general switch, or
/// two spellings of one name that count as two.
#[test]
fn the_project_counts_before_the_general_switch_and_capitals_never() {
    let general = switches(json!({
        "skills": { "Review": false, "release": false },
        "servers": { "linear": false }
    }));
    let project = switches(json!({
        "skills": { "review": true, "Deploy": false },
        "servers": { "github": false }
    }));
    let off = ToolsOff::of(Some(&project), &general);
    assert_eq!(
        serde_json::to_value(&off).unwrap(),
        json!({
            "skills": [{ "name": "Deploy", "by": "project" }, { "name": "release", "by": "global" }],
            "servers": [{ "name": "github", "by": "project" }, { "name": "linear", "by": "global" }]
        })
    );
    assert_eq!(
        off.names(),
        json!({ "skills": ["Deploy", "release"], "servers": ["github", "linear"] })
    );
    assert_eq!(
        ToolsOff::default().names(),
        json!({ "skills": [], "servers": [] })
    );
}

/// Prevents: a switch this harness cannot read turning a skill on.
#[test]
fn a_stored_value_it_cannot_read_is_off() {
    let read = switches(json!({ "skills": { "a": "later", "b": true, "c": null }, "servers": 7 }));
    assert_eq!(
        read.skills,
        BTreeMap::from([("a".into(), false), ("b".into(), true), ("c".into(), false)])
    );
    assert!(read.servers.is_empty());
    assert!(switches(Value::Null).is_empty());
}

/// Prevents: a client that switches one name writing over another's, a name
/// that is there twice, and a later harness's fields lost.
#[test]
fn a_patch_changes_only_the_names_it_holds() {
    let stored = json!({ "skills": { "Review": false, "release": true }, "later": { "x": 1 } });
    assert_eq!(
        merged(
            stored.clone(),
            json!({ "skills": { " review ": true }, "servers": { "linear": false } })
        ),
        json!({ "skills": { "review": true, "release": true },
            "servers": { "linear": false }, "later": { "x": 1 } })
    );
    assert_eq!(merged(stored.clone(), json!({})), stored);
    let later = json!({ "skills": { "review": false }, "servers": ["from a later harness"] });
    assert_eq!(
        merged(later.clone(), json!({ "skills": { "review": null } })),
        json!({ "servers": ["from a later harness"] })
    );
    let one = json!({ "skills": { "review": false } });
    assert_eq!(
        merged(one.clone(), json!({ "skills": { "REVIEW": null } })),
        Value::Null
    );
    // In general, on is what a name without a switch is.
    let on = ToolsPatch::parse(&json!({ "skills": { "review": true } })).unwrap();
    assert_eq!(on.general().merge_into(&one), Value::Null);

    for bad in [
        json!({ "skills": { "review": "off" } }),
        json!({ "skills": ["review"] }),
        json!({ "skills": { " ": false } }),
        json!({ "agents": { "review": false } }),
        json!([]),
        json!(false),
    ] {
        let HarnessError::Rejected(wire) = ToolsPatch::parse(&bad).unwrap_err() else {
            panic!("{bad} is refused");
        };
        let body: Value = serde_json::from_str(&wire).unwrap();
        assert_eq!(
            (&body["code"], &body["field"]),
            (&json!("bad_setting"), &json!("tools")),
            "{bad}"
        );
    }
}

/// Prevents: two windows that switch different names at once, of which only
/// the last counts, and an update that names no switch taking them away.
#[tokio::test]
async fn updates_of_different_names_both_count() {
    let (deps, _dir) = offline(Value::Null).await;
    let id = project(&deps, "/w/acme", json!({ "skills": { "old": null } })).await;
    let path = deps.cfg().await.projects_file_path.clone();
    let update = |patch: ProjectPatch| deps.projects.update(&path, &id, patch, None);
    let tools = |tools: Value| ProjectPatch {
        tools: Some(tools),
        ..ProjectPatch::default()
    };
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(!stored.contains("tools"), "nothing differs: {stored}");

    let (one, two) = tokio::join!(
        update(tools(json!({ "skills": { "review": false } }))),
        update(tools(json!({ "servers": { "linear": false } }))),
    );
    one.unwrap();
    two.unwrap();
    let both = json!({ "skills": { "review": false }, "servers": { "linear": false } });
    let renamed = ProjectPatch {
        name: Some("site".into()),
        ..ProjectPatch::default()
    };
    assert_eq!(update(renamed).await.unwrap().project.tools, both);
    assert!(update(tools(json!({ "skills": 1 }))).await.is_err());
    let one_less = tools(json!({ "skills": { "review": null } }));
    assert_eq!(
        update(one_less).await.unwrap().project.tools,
        json!({ "servers": { "linear": false } })
    );
}

/// Prevents: a new conversation whose first prompt lists what is off in the
/// project it is about to join.
#[tokio::test]
async fn a_conversation_not_stored_yet_follows_the_project_it_will_be_in() {
    let (deps, _dir) = offline(json!({ "skills": { "release": false } })).await;
    let id = project(
        &deps,
        "/w/acme",
        json!({ "skills": { "review": false, "release": true } }),
    )
    .await;
    let names = async |metadata: Value, root: Option<&str>| {
        let off = resolve_new(&deps, metadata.as_object(), root).await;
        off.names()["skills"].clone()
    };
    let (project, general) = (json!(["review"]), json!(["release"]));
    assert_eq!(names(Value::Null, Some("/w/acme/src")).await, project);
    assert_eq!(names(json!({ "project_id": id }), None).await, project);
    // Kept out of every project on purpose, and a folder of no project.
    let none = json!({ "project_id": "none" });
    assert_eq!(names(none, Some("/w/acme")).await, general);
    assert_eq!(names(Value::Null, Some("/w/other")).await, general);
}

/// Prevents: a server that is off answered through another of its functions,
/// one whose name only starts the same refused with it, and an allow that
/// wins over the switch.
#[tokio::test]
async fn a_server_that_is_off_is_denied_by_the_policy() {
    let (deps, _dir) = offline(Value::Null).await;
    let off = off(json!({ "servers": { "Linear": false } }));
    let policy = policy_off(&deps, off).await;
    for id in ["mcp::linear::list_issues", "mcp::linear::resources::read"] {
        assert!(!policy.allows(id), "{id}");
        assert!(!policy.allows_in("laptop", id), "{id}");
    }
    for id in ["mcp::linear-work::whoami", "mcp::github::x", "state::get"] {
        assert!(policy.allows(id), "{id}");
        assert_eq!(policy.server_refusal(id), None, "{id}");
    }
    let id = "mcp::linear::list_issues";
    let refusal = policy.server_refusal(id).unwrap();
    let denied = crate::call::denied_result_with_hint(id, Some(&refusal), false, None, &[]);
    let said = denied.details["message"].as_str().unwrap();
    assert_eq!(denied.details["error"], "policy_denied");
    assert!(
        said.starts_with(
            "mcp::linear::list_issues was not run: the MCP server `Linear` is switched off in \
             the settings. Only the person can switch it on."
        ),
        "{said}"
    );
    // Nothing off: the plain policy.
    let plain = policy_off(&deps, ToolsOff::default()).await;
    assert!(plain.switched_off().is_none() && plain.allows(id));
}

/// Prevents: a server that is off reached by a call inside another one, and a
/// call refused that never reaches it.
#[tokio::test]
async fn a_call_that_names_a_server_that_is_off_is_refused() {
    let (deps, _dir) = offline(json!({ "servers": { "linear": false } })).await;
    let policy = policy_off(&deps, off(json!({ "servers": { "linear": false } }))).await;
    let nothing_off = policy_off(&deps, ToolsOff::default()).await;
    let step = |id: &str| json!({ "function": id, "payload": {} });
    let batch = |steps: Value| json!({ "calls": steps });
    let linear = "mcp::linear::whoami";
    let refused = [
        (linear, json!({})),
        (
            "fp::batch",
            batch(json!([step("state::get"), step(linear)])),
        ),
        (
            "fp::batch",
            batch(json!([{ "function": linear, "namespace": "laptop" }])),
        ),
        (
            "fp::pipe",
            json!({ "through": [{ "function": "fp::batch", "payload": batch(json!([step(linear)])) }] }),
        ),
        // A step that can't be read hides none beside it.
        ("fp::batch", batch(json!([{}, step(linear)]))),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": linear } }),
        ),
        ("engine::queue::enqueue", json!({ "function_id": linear })),
        (
            "shell::exec",
            json!({ "command": "iii call mcp::linear::whoami" }),
        ),
    ];
    for (id, payload) in refused {
        let said = policy.switch_refusal("default", id, &payload);
        let said = said.unwrap_or_else(|| panic!("{id} {payload}"));
        assert!(
            said.contains("`linear` is switched off in the settings"),
            "{said}"
        );
        assert_eq!(
            said.starts_with(&format!("it calls `{linear}`, and ")),
            id != linear,
            "{said}"
        );
        assert!(
            unattended_refusal(&deps, "s", id, &payload).await.is_some(),
            "{id}"
        );
        assert_eq!(
            nothing_off.switch_refusal("default", id, &payload),
            None,
            "{id}"
        );
    }
    // Deeper than anybody looks: refused, not passed over.
    let queued = |wrappers: usize| {
        let inner = json!({ "function_id": linear });
        let deep = (1..wrappers).fold(
            inner,
            |data, _| json!({ "function_id": "engine::queue::enqueue", "data": data }),
        );
        policy.switch_refusal("default", "engine::queue::enqueue", &deep)
    };
    assert!(queued(4).unwrap().contains("`linear` is switched off"));
    assert_eq!(queued(5).as_deref(), Some(TOO_DEEP));
    let runs = [
        ("fp::batch", batch(json!([step("mcp::github::whoami")]))),
        ("fp::batch", batch(json!([{}]))),
        ("fp::batch", json!({})),
        // A server of this name on another engine is another one.
        (
            "bridge.invoke",
            json!({ "function_id": linear, "data": {} }),
        ),
        ("laptop::fp::batch", batch(json!([step(linear)]))),
        ("state::set", batch(json!([step(linear)]))),
    ];
    for (id, payload) in runs {
        assert_eq!(policy.switch_refusal("default", id, &payload), None, "{id}");
        assert_eq!(
            unattended_refusal(&deps, "s", id, &payload).await,
            None,
            "{id}"
        );
    }
}

/// Prevents: a skill or server that is off reaching the agent through a list,
/// the index, a search, or another spelling of the skill's id.
#[tokio::test]
async fn directory_answers_leave_out_what_is_off() {
    let (deps, _dir) = offline(Value::Null).await;
    let off = off(json!({ "skills": { "review": false }, "servers": { "linear": false } }));
    let policy = policy_off(&deps, off).await;
    let off = policy.switched_off().unwrap();

    let mut list = json!({ "skills": [
        { "id": "iii/base/review" },
        { "id": "kit/one", "name": "Review" },
        { "id": "kit/review", "name": "other" },
        { "id": "release" },
    ] });
    assert_eq!(off.strip("directory::skills::list", &mut list), None);
    assert_eq!(
        list["skills"],
        json!([{ "id": "kit/review", "name": "other" }, { "id": "release" }])
    );

    let block = |id: &str| {
        format!(
            "\n## {id}\n\nWhat it does.\n\nFull reference: call `directory::skills::get \
             {{ \"id\": \"{id}\" }}` (legacy `iii://{id}`).\n"
        )
    };
    let page = |count: usize, ids: &[&str]| {
        let blocks: String = ids.iter().map(|id| block(id)).collect();
        json!({ "body": format!("# Skills index\n\n{count} worker(s).\n{blocks}"),
            "workers_count": count })
    };
    let mut index = page(3, &["agent-memory", "kits/review", "shell"]);
    off.strip(SKILLS_INDEX_ID, &mut index);
    assert_eq!(index, page(2, &["agent-memory", "shell"]));

    // A directory that leaves them out itself: its text is taken as it is.
    let mut asked = json!({ "without": ["notes"] });
    off.ask_without(SKILLS_INDEX_ID, &mut asked);
    assert_eq!(asked, json!({ "without": ["notes", "review"] }));
    let mut bare = Value::Null;
    off.ask_without(SKILLS_INDEX_ID, &mut bare);
    assert_eq!(bare, json!({ "without": ["review"] }));
    let mut other = json!({});
    off.ask_without("directory::skills::list", &mut other);
    assert_eq!(other, json!({}));
    let mut index = json!({ "body": "In other words.", "workers_count": 1, "without": ["review"] });
    off.strip(SKILLS_INDEX_ID, &mut index);
    assert_eq!(
        index,
        json!({ "body": "In other words.", "workers_count": 1 })
    );

    // One that says so of only some of them: the text is cut as before.
    let two = json!({ "skills": { "review": false, "shell": false } });
    let two = policy_off(&deps, ToolsOff::of(None, &switches(two))).await;
    let two = two.switched_off().unwrap();
    for (said, left) in [
        (json!([" Review "]), page(1, &["agent-memory"])),
        (json!("review, shell"), page(1, &["agent-memory"])),
        (
            json!(["shell", " Review "]),
            page(2, &["agent-memory", "shell"]),
        ),
    ] {
        let mut index = page(2, &["agent-memory", "shell"]);
        index["without"] = said.clone();
        two.strip(SKILLS_INDEX_ID, &mut index);
        assert_eq!(index, left, "{said}");
    }

    let mut found = json!({
        "skills": [{ "id": "review", "title": "Review" }],
        "workers": [
            { "worker": "mcp", "functions": [
                { "function_id": "mcp::linear::list_issues" },
                { "function_id": "mcp::github::list_issues" }] },
            { "worker": "mcp", "functions": [{ "function_id": "mcp::linear::whoami" }] },
        ],
    });
    off.strip("directory::search_functions", &mut found);
    assert_eq!(
        found,
        json!({ "skills": [], "workers": [
            { "worker": "mcp", "functions": [{ "function_id": "mcp::github::list_issues" }] }] })
    );

    for id in [
        "iii/base/review",
        "iii://iii/base/review.md",
        "review/index",
    ] {
        let refusal = off.strip(SKILLS_GET_ID, &mut json!({ "id": id, "body": "text" }));
        let refusal = refusal.unwrap_or_else(|| panic!("{id} is refused"));
        assert!(
            refusal.contains("switched off in the settings"),
            "{refusal}"
        );
    }
    // Its name in the answer counts, also when the catalog doesn't have it.
    let get = |id: &str, name: &str| {
        off.strip(
            SKILLS_GET_ID,
            &mut json!({ "id": id, "name": name, "body": "text" }),
        )
    };
    assert!(get("kits/one", "Review").is_some());
    assert_eq!(get("kits/review", "other"), None);
    let mut other = json!({ "id": "release", "body": "text" });
    assert_eq!(off.strip(SKILLS_GET_ID, &mut other), None);
}

/// Prevents: an agent that goes on following a skill it loaded before it was
/// switched off, one told so again at every turn, one never told that it may
/// again, and a skill the person sends along by hand taken back at once.
#[tokio::test]
async fn a_loaded_skill_that_is_switched_off_is_said_once() {
    let (deps, _dir) = offline(Value::Null).await;
    let review = policy_off(&deps, off(json!({ "skills": { "review": false } }))).await;
    let none = policy_off(&deps, ToolsOff::default()).await;
    let notice = |policy: &CompiledPolicy, prompt: Option<&str>, w: &Window, told: Option<&str>| {
        let entries: Vec<LoadedEntry> = told
            .map(|text| {
                serde_json::from_value(json!({ "entry_id": "e0", "custom": {
                    "custom_type": crate::window::MODEL_NOTICE,
                    "data": { "kind": SKILLS_OFF_NOTICE_KIND, "text": text } } }))
                .unwrap()
            })
            .into_iter()
            .collect();
        loaded_skills_notice(policy, prompt, &entries, w, told)
    };
    let block = "<skill id=\"kits/review\">\nReview so.\n</skill>";
    let by_agent = window(json!([
        said("result", "kits/review"),
        said("user", "Go on")
    ]));
    let by_person = window(json!([
        said("user", block),
        said("result", "release"),
        said("user", "Go on")
    ]));
    let fresh = window(json!([said("result", "release"), said("user", "Go on")]));

    let text = notice(&review, None, &by_agent, None).expect("the agent loaded it");
    assert!(
        text.contains("switched off now: `review` (in the settings). Do not follow them"),
        "{text}"
    );
    let (person, profile) = (
        notice(&review, None, &by_person, None),
        notice(&review, Some(block), &fresh, None),
    );
    assert_eq!(
        (person.as_ref(), profile.as_ref()),
        (Some(&text), Some(&text))
    );

    assert_eq!(notice(&review, None, &by_agent, Some(&text)), None);
    let again = notice(&none, None, &by_agent, Some(&text)).expect("it is on again");
    assert!(again.contains("follow them again"), "{again}");
    assert_eq!(notice(&none, None, &by_agent, Some(&again)), None);

    assert_eq!(notice(&review, None, &fresh, None), None, "not loaded");
    assert_eq!(notice(&none, None, &by_agent, None), None, "nothing off");
    let picked = window(json!([said("result", "release"), said("user", block)]));
    assert_eq!(notice(&review, None, &picked, None), None);

    // A compaction took the skill's text away and left what was told of it.
    assert_eq!(notice(&review, None, &fresh, Some(&text)), None);
    let again = notice(&none, None, &fresh, Some(&text)).expect("it is on again");
    assert!(again.contains("follow them again"), "{again}");

    // It took both away.
    let empty = window(json!([]));
    assert_eq!(
        notice(&review, None, &empty, Some(&text)),
        Some(text.clone())
    );
    assert_eq!(notice(&none, None, &empty, Some(&text)), None);
}

/// Prevents: a skill taken back in the middle of the work the person picked it
/// for, because a notification has started the next turn.
#[tokio::test]
async fn a_skill_picked_by_hand_counts_until_the_person_writes_again() {
    let (deps, _dir) = offline(Value::Null).await;
    let review = policy_off(&deps, off(json!({ "skills": { "review": false } }))).await;
    let block = "<skill id=\"kits/review\">\nReview so.\n</skill>";
    let later = window(json!([
        said("user", block),
        said("result", "release"),
        said("user", "The build ended")
    ]));
    let notice = |origin: Value| {
        let last = json!({ "entry_id": "e2", "origin": origin });
        let entries: Vec<LoadedEntry> = vec![serde_json::from_value(last).unwrap()];
        loaded_skills_notice(&review, None, &entries, &later, None)
    };
    assert_eq!(notice(json!({ "notification": true })), None);
    assert!(notice(Value::Null).is_some(), "the person wrote it");

    // The skill came with the notification, not with the person's words after it.
    let by_machine = json!({ "entry_id": "e0", "origin": { "notification": true } });
    let entries: Vec<LoadedEntry> = vec![serde_json::from_value(by_machine).unwrap()];
    let after = window(json!([said("user", block), said("user", "Go on")]));
    assert!(loaded_skills_notice(&review, None, &entries, &after, None).is_some());
}

/// Prevents: a skill picked for one message, a second time, that the agent goes
/// on following: it was told to stop only before that message.
#[tokio::test]
async fn a_skill_picked_again_is_taken_back_again() {
    let (deps, _dir) = offline(Value::Null).await;
    let review = policy_off(&deps, off(json!({ "skills": { "review": false } }))).await;
    let block = "<skill id=\"kits/review\">\nReview so.\n</skill>";
    let picked = said("user", block);
    let (answer, words) = (said("result", "release"), said("user", "Go on"));
    let entry = |id: &str, text: &str| -> LoadedEntry {
        serde_json::from_value(json!({ "entry_id": id, "custom": {
            "custom_type": crate::window::MODEL_NOTICE,
            "data": { "kind": SKILLS_OFF_NOTICE_KIND, "text": text } } }))
        .unwrap()
    };
    let once = window(json!([picked, answer, words]));
    let text =
        loaded_skills_notice(&review, None, &[], &once, None).expect("it was for one message");

    // Told at e1, picked again at e3.
    let told = said("user", &text);
    let twice = json!([picked, told, answer, picked]);
    let entries = [entry("e1", &text)];
    assert_eq!(
        loaded_skills_notice(&review, None, &entries, &window(twice), None),
        None,
        "this message is what it was picked for"
    );
    let later = window(json!([picked, told, answer, picked, answer, words]));
    assert_eq!(
        loaded_skills_notice(&review, None, &entries, &later, None),
        Some(text.clone())
    );
    // In two messages in a row, before anything was said: the second one counts.
    let in_a_row = window(json!([picked, answer, picked]));
    assert_eq!(
        loaded_skills_notice(&review, None, &[], &in_a_row, None),
        None
    );
    // Another one that is off is named, and not the one in use.
    let both = json!({ "skills": { "review": false, "release": false } });
    let both = policy_off(&deps, off(both)).await;
    let said_now = loaded_skills_notice(
        &both,
        None,
        &entries,
        &window(json!([picked, told, answer, picked])),
        None,
    );
    let said_now = said_now.expect("the agent loaded the other one after it was told");
    assert!(
        said_now.contains("`release`") && !said_now.contains("`review`"),
        "{said_now}"
    );

    let entries = [entry("e1", &text), entry("e5", &text)];
    let told_again = window(json!([
        picked, told, answer, picked, answer, told, answer, words
    ]));
    assert_eq!(
        loaded_skills_notice(&review, None, &entries, &told_again, None),
        None
    );
}

/// Prevents: the list, or the functions a turn offers, naming what is off.
#[tokio::test]
async fn the_offered_functions_leave_a_server_out() {
    let (deps, _dir) = offline(Value::Null).await;
    let function = |id: &str| FunctionDescriptor {
        function_id: id.into(),
        namespace: "default".into(),
        description: None,
        parameters: None,
    };
    let snapshot = crate::discovery::snapshot_of(vec![
        function("mcp::linear::whoami"),
        function("mcp::github::whoami"),
    ]);
    let both = policy_off(&deps, ToolsOff::default()).await;
    let one = policy_off(&deps, off(json!({ "servers": { "linear": false } }))).await;
    assert_eq!(snapshot.permitted_digests(&both).len(), 2);
    assert_eq!(snapshot.permitted_digests(&one).len(), 1);
}

/// Prevents: an agent that changes a switch, for a project or in general, and
/// one that can't change a project's other fields any more.
#[tokio::test]
async fn only_a_person_changes_the_switches() {
    let (deps, _dir) = offline(Value::Null).await;
    let engine = deps.engine().await;
    let policy = policy_off(&deps, ToolsOff::default()).await;
    let tools = json!({ "skills": { "review": true } });
    let settings = json!({ "patch": { "tools": tools } });
    for (id, arguments) in [
        (projects::CREATE_ID, json!({ "name": "a", "tools": tools })),
        (
            projects::UPDATE_ID,
            json!({ "id": "prj_a", "tools": tools }),
        ),
        (chat_settings::SET_ID, settings),
    ] {
        let answer = crate::functions::observe::invoke(
            &deps, &engine, &policy, id, None, &arguments, "s", false, None,
        )
        .await;
        assert!(answer.is_error, "{id}");
        assert_eq!(
            answer.details["error"],
            json!({ "code": "person_only",
                "message": "Only a person switches skills and servers. Tell them which one and why." }),
            "{id}"
        );
    }
    for (id, arguments) in [
        (projects::UPDATE_ID, json!({ "id": "prj_a", "name": "b" })),
        (projects::UPDATE_ID, json!({ "id": "prj_a", "tools": null })),
        (
            chat_settings::SET_ID,
            json!({ "patch": { "claude_code": {} } }),
        ),
        ("state::set", json!({ "tools": tools })),
    ] {
        let said = agent_refusal(id, "default", &arguments);
        assert_eq!(said, None, "{id}: {arguments}");
    }
}

/// Prevents: a switch changed by a call that the agent's call makes, also by
/// an observer's.
#[tokio::test]
async fn only_a_person_changes_the_switches_in_a_call_inside_another() {
    let (deps, _dir) = offline(Value::Null).await;
    let tools = json!({ "servers": { "linear": true } });
    let general = json!({ "patch": { "tools": tools } });
    let set = chat_settings::SET_ID;
    let batch =
        |id: &str, payload: &Value| json!({ "calls": [{ "function": id, "payload": payload }] });
    let pipe = |id: &str, into: &str| {
        json!({ "through": [
            { "function": "state::get", "payload": {} },
            { "function": id, "payload": { "id": "prj_a" }, "into": into },
        ] })
    };
    let mut deep = json!({ "function_id": set, "data": { "patch": {} } });
    for _ in 0..5 {
        deep = json!({ "function_id": "engine::queue::enqueue", "data": deep });
    }
    for (id, payload) in [
        ("fp::batch", batch(set, &general)),
        (
            "fp::batch",
            batch(
                "fp::batch",
                &batch(projects::UPDATE_ID, &json!({ "tools": tools })),
            ),
        ),
        (
            "engine::queue::enqueue",
            json!({ "function_id": set, "data": general }),
        ),
        (
            "cron::schedules::create",
            json!({ "target": { "function_id": set, "input": general } }),
        ),
        ("fp::pipe", pipe(projects::UPDATE_ID, "/tools/servers")),
        ("fp::pipe", pipe(set, "/patch")),
        ("fp::pipe", pipe(set, "")),
        ("engine::queue::enqueue", deep),
    ] {
        assert!(
            agent_refusal(id, "default", &payload).is_some(),
            "{id}: {payload}"
        );
        let unattended = unattended_refusal(&deps, "s", id, &payload).await;
        assert!(unattended.is_some(), "{id}: {payload}");
    }
    for (id, payload) in [
        (
            "fp::batch",
            batch(projects::UPDATE_ID, &json!({ "name": "b" })),
        ),
        ("fp::pipe", pipe(projects::UPDATE_ID, "/name")),
        ("fp::pipe", pipe(set, "/patch/idle")),
    ] {
        let said = agent_refusal(id, "default", &payload);
        assert_eq!(said, None, "{id}: {payload}");
    }
}

/// Prevents: a skill that is off loaded inside another call, whose answer
/// goes to the agent as it is.
#[tokio::test]
async fn a_skill_is_loaded_with_a_call_of_its_own_while_one_is_off() {
    let (deps, _dir) = offline(Value::Null).await;
    let review = policy_off(&deps, off(json!({ "skills": { "review": false } }))).await;
    let linear = policy_off(&deps, off(json!({ "servers": { "linear": false } }))).await;
    let payload = json!({ "id": "kits/review" });
    let batch = json!({ "calls": [{ "function": SKILLS_GET_ID, "payload": payload }] });
    let said = review.switch_refusal("default", "fp::batch", &batch);
    let said = said.expect("nobody looks through a batch's answer");
    assert!(
        said.contains("load each skill with a call of its own"),
        "{said}"
    );
    assert_eq!(
        review.switch_refusal("default", SKILLS_GET_ID, &payload),
        None
    );
    assert_eq!(linear.switch_refusal("default", "fp::batch", &batch), None);
}
