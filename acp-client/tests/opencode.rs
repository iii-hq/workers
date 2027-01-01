#![cfg(all(feature = "test-fixtures", unix))]
//! OpenCode has no mode that asks: in a chat on Manual or Auto its process
//! starts with rules that do.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use support::fake_agent::as_program;
use support::{Started, boot_with, eventually, fast_run};

const GATE: &str = "approval::get-settings";
const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";
const LIST: &str = "agent list";
const LIST_2: &str = "debug agents --standalone";

/// OpenCode that lists `own`, and `given` once it has rules of ours.
fn script(version: &str, own: Value, given: Value) -> Value {
    json!({
        "prints": own,
        "prints_given": given,
        "answers": {"initialize": {"result": {
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": true},
            "agentInfo": {"name": "OpenCode", "version": version},
        }}},
        "prompts": [{"updates": [{"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "ok"}}]}],
    })
}

type Rule = (&'static str, &'static str, &'static str);

/// Build, whose shell may not remove, and a sub-agent that only looks.
const BUILD: [Rule; 2] = [("*", "*", "allow"), ("bash", "rm *", "deny")];
const EXPLORE: [Rule; 3] = [
    ("*", "*", "deny"),
    ("grep", "*", "allow"),
    ("bash", "*", "allow"),
];

/// As version 1 prints them.
fn listed(build: &[Rule], explore: &[Rule]) -> Value {
    let rules = |rules: &[Rule]| {
        let rule = |(permission, pattern, action): &Rule| json!({"permission": permission, "pattern": pattern, "action": action});
        serde_json::to_string_pretty(&rules.iter().map(rule).collect::<Vec<_>>()).unwrap()
    };
    let (build, explore) = (rules(build), rules(explore));
    json!({LIST: format!("build (primary)\n  {build}\nexplore (subagent)\n  {explore}")})
}

/// The same with ours after them, and `after` ours for Build.
fn listed_with_ours(after: &[Rule]) -> Value {
    let looks = [
        "read *",
        "glob *",
        "grep *",
        "list *",
        "lsp *",
        "question *",
        "skill *",
        "task *",
        "todoread *",
        "todowrite *",
        "plan_enter *",
        "plan_exit *",
    ];
    let mut build = BUILD.to_vec();
    build.push(("**", "*", "ask"));
    // Build asks as the chat's own, so it is no sub-agent.
    for look in looks {
        build.push((look, "*", "allow"));
        if look == "task *" {
            build.push((look, "build", "deny"));
        }
    }
    build.extend([("bash *", "*", "ask"), ("bash *", "rm *", "deny")]);
    build.extend(after);
    let mut explore = EXPLORE.to_vec();
    let ours = [
        ("**", "*", "deny"),
        ("grep *", "*", "allow"),
        ("bash *", "*", "deny"),
        ("task *", "*", "deny"),
        ("task *", "build", "deny"),
    ];
    explore.extend(ours);
    listed(&build, &explore)
}

fn opencode_1() -> Value {
    script("1.19.6", listed(&BUILD, &EXPLORE), listed_with_ours(&[]))
}

/// OpenCode in chats that follow their permission mode, `chat` for now.
async fn opencode(script: Value, env: Value, chat: &str) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("opencode");
    entry["name"] = json!("OpenCode");
    entry["env"] = env;
    let s = boot_with(script, entry, json!({"auto_allow": null}), fast_run(), None).await;
    on(&s, chat);
    (dir, s)
}

fn on(s: &Started, chat: &str) {
    let settings = json!({"settings": {"mode": chat}, "source": "stored"});
    s.host.answer_with(GATE, move |_| Ok(settings.clone()));
}

async fn run(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

/// The rules each process of the chat started with, but for those that only
/// listed.
fn started_with(s: &Started) -> Vec<Option<Value>> {
    let envs = s.agent.envs().into_iter();
    let chats = envs.filter(|env| env["III_SESSION_ID"] == "s1");
    let settings = chats.map(|env| {
        let text = env[SETTINGS].as_str()?.to_string();
        Some(serde_json::from_str(&text).unwrap())
    });
    settings.collect()
}

#[tokio::test]
async fn a_chat_that_asks_starts_opencode_with_its_rules_turned_to_ask() {
    for chat in ["manual", "auto"] {
        let (_dir, s) = opencode(opencode_1(), json!({}), chat).await;
        assert_eq!(run(&s, "t1").await["status"], "completed");
        let started = started_with(&s);
        let [Some(settings)] = &started[..] else {
            panic!("{chat}: {started:?}");
        };
        let rules = &settings["mode"]["build"]["permission"];
        assert_eq!(rules["**"], json!({"*": "ask"}));
        assert_eq!(rules["bash *"], json!({"*": "ask", "rm *": "deny"}));
        assert_eq!(rules["read *"], json!({"*": "allow"}));
        let rules = &settings["agent"]["explore"]["permission"];
        assert_eq!(rules["grep *"], json!({"*": "allow"}));
        assert_eq!(rules["bash *"], json!({"*": "deny"}));
        // It lists them in the chat's folder, where the project's rules are.
        let folder = s.folder.path().canonicalize().unwrap();
        let cwds = s.agent.cwds();
        assert!(cwds.iter().rev().take(3).all(|cwd| *cwd == folder));
        let described = s.host.invoke("acp-fake::harness::describe", json!({}));
        let described = described.await.unwrap();
        assert_eq!(described["capabilities"]["mode_follows"], true);
        let view = json!({"session_id": "s1"});
        let view = s.host.invoke("acp-fake::harness::options::get", view);
        let view = view.await.unwrap();
        assert_eq!(view["rules_follow"], true);
        assert_eq!(view["mode_follows"], false);
    }
}

fn opencode_2() -> Value {
    let rule =
        |action: &str, effect: &str| json!({"action": action, "resource": "*", "effect": effect});
    let listed = |rules: &[Value]| {
        let agents = json!([{"id": "build", "mode": "primary", "permissions": rules}]);
        json!({LIST_2: agents.to_string()})
    };
    let own = vec![rule("*", "allow"), rule("shell", "deny")];
    let looks = [
        "read",
        "glob",
        "grep",
        "question",
        "skill",
        "subagent",
        "execute",
        "todowrite",
        "opencode_list_mcp_resources",
    ];
    let mut given = [own.clone(), vec![rule("*", "ask")]].concat();
    given.extend(looks.map(|look| rule(look, "allow")));
    given.push(rule("shell", "deny"));
    script("2.4.1", listed(&own), listed(&given))
}

/// The adapter started after a failed server handshake has to receive the
/// same rules as the server.
#[tokio::test]
async fn the_chats_mode_still_applies_after_fallback() {
    let (_dir, mut entry) = as_program("opencode");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"FAKE_OLD_SERVER":"1"});
    let settings = json!({"auto_allow":"chat","opencode_server":true});
    let s = boot_with(opencode_2(), entry, settings, fast_run(), None).await;
    on(&s, "manual");
    assert_eq!(run(&s, "t1").await["status"], "completed");
    let methods = s.methods();
    // The server was asked who it is and nothing else: the message goes out once.
    let mut server = methods.iter().filter(|m| m.starts_with("/api/")).peekable();
    assert!(server.peek().is_some() && server.all(|m| m == "/api/info"));
    let prompts = methods.iter().filter(|m| *m == "session/prompt");
    assert_eq!(prompts.count(), 1);
    // The server that isn't one, then the adapter.
    let started = started_with(&s);
    assert_eq!(started.len(), 2);
    assert!(started[0].is_some());
    assert_eq!(started[0], started[1]);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn opencode_2_is_asked_for_its_rules_in_its_own_way() {
    let rule =
        |action: &str, effect: &str| json!({"action": action, "resource": "*", "effect": effect});
    let (_dir, s) = opencode(opencode_2(), json!({}), "manual").await;
    run(&s, "t1").await;
    let started = started_with(&s);
    let settings = started[0].as_ref().unwrap();
    let rules = settings["agents"]["build"]["permissions"]
        .as_array()
        .unwrap();
    assert_eq!(rules.first(), Some(&rule("*", "ask")));
    assert!(rules.contains(&rule("read", "allow")));
    assert_eq!(rules.last(), Some(&rule("shell", "deny")));
}

#[tokio::test]
async fn a_change_of_the_chats_mode_starts_opencode_anew() {
    let (_dir, s) = opencode(opencode_1(), json!({}), "full").await;
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);
    on(&s, "manual");
    run(&s, "t2").await;
    on(&s, "auto");
    run(&s, "t3").await;
    let started = started_with(&s);
    assert_eq!(started.len(), 2, "Manual and Auto start alike: {started:?}");
    assert!(started[1].is_some());
    // A gate that is gone doesn't loosen it.
    let gone = "remote error (function_not_found): no such function";
    s.host.answer_with(GATE, move |_| Err(gone.into()));
    run(&s, "t4").await;
    assert_eq!(started_with(&s).len(), 2);
    on(&s, "full");
    run(&s, "t5").await;
    assert_eq!(started_with(&s)[2..], [None]);
    // The same conversation all along.
    let methods = s.methods();
    assert_eq!(methods.iter().filter(|m| *m == "session/new").count(), 1);
}

#[tokio::test]
async fn a_chat_put_on_manual_before_opencode_has_the_message_sends_it_nothing() {
    let (_dir, s) = opencode(opencode_1(), json!({}), "full").await;
    // The harness writes down the earlier messages after OpenCode started.
    let put = Arc::new(AtomicBool::new(false));
    let puts = put.clone();
    s.host.answer_with("harness::handoff::render", move |_| {
        puts.store(true, Ordering::SeqCst);
        Ok(Value::Null)
    });
    s.host.answer_with(GATE, move |_| {
        let mode = match put.load(Ordering::SeqCst) {
            false => "full",
            true => "manual",
        };
        Ok(json!({"settings": {"mode": mode}, "source": "stored"}))
    });
    let end = run(&s, "t1").await;
    assert_eq!(end["status"], "failed");
    let why = end["reason"].to_string();
    assert!(why.contains("OpenCode didn't get the message"), "{end}");
    assert!(!s.methods().contains(&"session/prompt".to_string()));
    // The next one finds an OpenCode that asks.
    assert_eq!(run(&s, "t2").await["status"], "completed");
    let started = started_with(&s);
    assert!(matches!(started[..], [None, Some(_)]), "{started:?}");
}

/// The version known is that of its last start.
#[tokio::test]
async fn an_opencode_that_is_another_version_by_now_is_asked_the_other_way() {
    let mut script = opencode_1();
    script["answers"]["initialize"]["result"]["agentInfo"]["version"] = json!("2.6.7");
    let (_dir, s) = opencode(script, json!({}), "manual").await;
    assert_eq!(run(&s, "t1").await["status"], "completed");
    let settings = started_with(&s)[0].clone().unwrap();
    let rules = &settings["mode"]["build"]["permission"];
    assert_eq!(rules["bash *"], json!({"*": "ask", "rm *": "deny"}));
}

#[tokio::test]
async fn opencode_that_would_not_ask_is_not_started() {
    let own = || listed(&BUILD, &EXPLORE);
    for (script, why) in [
        (
            script("1.19.6", json!({LIST: "Unknown command"}), json!({})),
            "it did not list the rules of its agents",
        ),
        (
            script("2.4.1", json!({LIST_2: "[]"}), json!({})),
            "it did not list the rules of its agents",
        ),
        (
            script("1.3.15", own(), listed_with_ours(&[])),
            "this version is too old for it",
        ),
        // Ours are not there, or something after them allows more.
        (
            script("1.19.6", own(), own()),
            "settings of yours or your organisation's, or a plugin, allow more to its agent build",
        ),
        (
            script("1.19.6", own(), listed_with_ours(&[("bash", "*", "allow")])),
            "settings of yours or your organisation's, or a plugin, allow more to its agent build",
        ),
    ] {
        let (_dir, s) = opencode(script, json!({}), "manual").await;
        let completed = run(&s, "t1").await;
        assert_eq!(completed["status"], "failed", "{completed}");
        let reason = completed["reason"].as_str().unwrap();
        assert!(reason.starts_with("OpenCode would not ask before it acts"));
        assert!(reason.contains(why), "{reason}");
        assert_eq!(started_with(&s), []);
        // On Full it asks nobody anyway.
        on(&s, "full");
        assert_eq!(run(&s, "t2").await["status"], "completed");
    }
}

#[tokio::test]
async fn settings_in_the_entry_and_a_written_out_auto_allow_win() {
    let own = r#"{"permission":{"edit":"ask"}}"#;
    let env = json!({SETTINGS: own});
    let (_dir, s) = opencode(opencode_1(), env, "manual").await;
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [Some(serde_json::from_str(own).unwrap())]);

    let (_dir, entry) = as_program("opencode");
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(opencode_1(), entry, top, fast_run(), None).await;
    on(&s, "manual");
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);

    // Another agent gets none of it.
    let (_dir, entry) = as_program("other");
    let top = json!({"auto_allow": null});
    let s = boot_with(opencode_1(), entry, top, fast_run(), None).await;
    on(&s, "manual");
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);
}

#[tokio::test]
async fn a_stop_ends_the_wait_for_opencodes_rules() {
    let (_dir, s) = opencode(
        script("1.19.6", json!({LIST: null}), json!({})),
        json!({}),
        "manual",
    )
    .await;
    let before = s.agent.envs().len();
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("OpenCode was asked for its rules", || async {
        s.agent.envs().len() > before
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", stop)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(started_with(&s), []);
}

/// In version 1 one would win over what Plan and the person's rules refuse.
#[tokio::test]
async fn a_card_of_opencode_1_offers_no_always() {
    let mut script = opencode_1();
    let option = |id: &str, kind: &str| json!({"optionId": id, "name": id, "kind": kind});
    script["prompts"][0]["permission"] = json!({
        "toolCall": {"toolCallId": "c1", "title": "bash"},
        "options": [option("once", "allow_once"), option("always", "allow_always"),
            option("reject", "reject_once")],
    });
    for (chat, wanted) in [("manual", 2), ("full", 0)] {
        let (_dir, s) = opencode(script.clone(), json!({}), chat).await;
        support::ask_open_echo(&s.host);
        s.turn("s1", "t1", json!({})).await.unwrap();
        let options = || {
            let calls = s.host.calls().into_iter();
            let opened = calls.filter(|(id, _)| id == "harness::ask::open");
            opened
                .map(|(_, asked)| asked["request"]["questions"][0]["options"].clone())
                .next()
        };
        if wanted == 0 {
            assert_eq!(s.completed("s1", "t1").await["status"], "completed");
            assert_eq!(options(), None);
            continue;
        }
        eventually("the card opens", || async { options().is_some() }).await;
        assert_eq!(
            options(),
            Some(json!([{"label": "once"}, {"label": "reject"}]))
        );
    }
}
