#![cfg(all(unix, feature = "test-fixtures"))]
//! A chat of the built-in Codex through its own app server, from the turn to
//! the transcript, and the ways back to the adapter. Both programs are the
//! fake agent: one plays the adapter, the other the app server.

mod support;

use std::path::Path;
use std::sync::Arc;

use acp_client::agent_path::PathSources;
use acp_client::builtin::{Builtin, Fallback};
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::preview::PreviewRequest;
use acp_client::runtime::SESSION_SCOPE;
use acp_client::sign_in::Phase;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, HANG, eventually, fast_run};
use tempfile::TempDir;

const THREAD: &str = "made-up-thread";

const TABLE: &[Builtin] = &[Builtin {
    key: "found",
    name: "Found CLI",
    command: "fake-adapter",
    args: &[],
    fallback: None,
    iii_cli_env: &[],
    protocol: 1,
    moves_sessions: true,
    account_family: None,
    asks_in: &[],
    app_server: Some("fake-codex"),
}];

/// The same with an adapter that npm would bring.
const FROM_NPM: &[Builtin] = &[Builtin {
    fallback: Some(Fallback {
        needs: "fake-codex",
        package: "fake-adapter@1.0.0",
        earlier: &[],
        env: "FAKE_ADAPTER_PATH",
        missing: "Install the adapter.",
        runs_needs: false,
    }),
    ..TABLE[0]
}];

/// An adapter that says `adapter` and can open an old session.
fn adapter() -> Value {
    let says = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "adapter"}});
    let hello = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    json!({"prompts": [{"updates": [says]}], "answers": {"initialize": {"result": hello}}})
}

/// A Codex of this version whose app server says `direct` in each turn.
fn app_server(version: &str) -> Value {
    let opened = json!({"thread": {"id": THREAD}, "model": "big"});
    let answers = [
        (
            "initialize",
            json!({"userAgent": format!("iii/{version} (Linux)")}),
        ),
        (
            "account/read",
            json!({"account": null, "requiresOpenaiAuth": false}),
        ),
        ("config/read", json!({"config": {}})),
        ("permissionProfile/list", json!({"data": []})),
        ("configRequirements/read", json!({"requirements": null})),
        (
            "model/list",
            json!({"data": [{"model": "big", "displayName": "Big"}]}),
        ),
        ("thread/start", opened.clone()),
        ("thread/resume", opened),
        ("turn/start", json!({"turn": {"id": "t"}})),
    ];
    let answers = answers.map(|(method, result)| (method.to_string(), json!({ "result": result })));
    let told = |method: &str, params: Value| {
        let mut params = params;
        params["threadId"] = json!(THREAD);
        json!({"jsonrpc": "2.0", "method": method, "params": params})
    };
    let after = [
        told(
            "item/agentMessage/delta",
            json!({"itemId": "m", "delta": "direct"}),
        ),
        told(
            "turn/completed",
            json!({"turn": {"id": "t", "status": "completed"}}),
        ),
    ];
    json!({"answers": serde_json::Map::from_iter(answers), "after": {"turn/start": after}})
}

struct Lab {
    host: Arc<FakeHost>,
    manager: Arc<Manager>,
    adapter: Scripted,
    codex: Scripted,
    bin: TempDir,
    folder: TempDir,
}

fn sent(agent: &Scripted, method: &str) -> Vec<Value> {
    let log = agent.log().into_iter().filter(|f| f["method"] == method);
    log.map(|frame| frame["params"].clone()).collect()
}

impl Lab {
    async fn new(codex: Option<Value>) -> Lab {
        Lab::with(codex, TABLE, true).await
    }

    /// Of a computer that has no adapter and no `npx`.
    async fn without_adapter(codex: Value, on: bool) -> Lab {
        Lab::with(Some(codex), FROM_NPM, on).await
    }

    async fn with(codex: Option<Value>, builtins: &'static [Builtin], on: bool) -> Lab {
        let bin = tempfile::tempdir().unwrap();
        let adapter = Scripted::new(adapter());
        if builtins[0].fallback.is_none() {
            adapter.wrapper(bin.path(), "fake-adapter");
        }
        let installed = codex.is_some();
        let codex = Scripted::new(codex.unwrap_or_default());
        if installed {
            codex.wrapper(bin.path(), "fake-codex");
        }
        let host = FakeHost::new();
        let options = ManagerOptions {
            builtins,
            paths: PathSources {
                worker: Some(bin.path().to_str().unwrap().to_string()),
                ..PathSources::default()
            },
            ..support::options(fast_run(), None)
        };
        let lab = Lab {
            manager: Manager::new(host.clone(), options),
            host,
            adapter,
            codex,
            bin,
            folder: tempfile::tempdir().unwrap(),
        };
        lab.set(on).await;
        eventually("the agent was probed", || async {
            lab.manager.cache("found").await.is_some()
        })
        .await;
        lab
    }

    async fn set(&self, on: bool) {
        let raw = json!({"agents": {}, "codex_app_server": on});
        let raw = RawConfig::from_value(&raw);
        self.manager.apply_config(raw).await;
    }

    /// Runs a turn to its end and gives what the agent said in it.
    async fn says(&self, turn: &str) -> String {
        self.says_to(turn, &["hi"]).await
    }

    /// `says`, to a message with these text blocks.
    async fn says_to(&self, turn: &str, texts: &[&str]) -> String {
        self.start(turn, texts).await;
        self.heard(turn).await
    }

    /// `says`, with these skills and servers off.
    async fn says_without(&self, turn: &str, off: (&[&str], &[&str])) -> String {
        self.start_without(turn, &["hi"], Some(off)).await;
        self.heard(turn).await
    }

    async fn heard(&self, turn: &str) -> String {
        let end = self.ended(turn).await;
        assert_eq!(end["status"], "completed", "{end}");
        let entries = self.host.transcript("s1").into_iter();
        let own = format!("e_{turn}_");
        let own = entries.filter(|e| e["id"].as_str().is_some_and(|id| id.starts_with(&own)));
        let own: Vec<String> = own.map(|entry| entry.to_string()).collect();
        let said = |text: &&str| {
            own.iter()
                .any(|entry| entry.contains(&format!("\"{text}\"")))
        };
        let said: Vec<&str> = ["adapter", "direct"].into_iter().filter(said).collect();
        said.join(" and ")
    }

    /// Sends the chat a message with these text blocks.
    async fn start(&self, turn: &str, texts: &[&str]) {
        self.start_without(turn, texts, None).await;
    }

    /// `start`, with the skills and servers that are `off`; `None` as an
    /// older harness sends it.
    async fn start_without(&self, turn: &str, texts: &[&str], off: Option<(&[&str], &[&str])>) {
        let folder: &Path = self.folder.path();
        let texts = texts.iter();
        let texts: Vec<Value> = texts
            .map(|text| json!({"type": "text", "text": text}))
            .collect();
        let message = json!({"role": "user", "content": texts, "timestamp": 0});
        let mut payload = json!({"session_id": "s1", "turn_id": turn, "harness": "acp-found",
            "message": message, "user_entry_id": format!("e_{turn}_user"), "cwd": folder});
        if let Some((skills, servers)) = off {
            payload["tools_off"] = json!({"skills": skills, "servers": servers});
        }
        let function = "acp-found::harness::turn";
        self.host.invoke(function, payload).await.unwrap();
    }

    /// The report of the turn's end.
    async fn ended(&self, turn: &str) -> Value {
        let ended = || {
            let reports = self.host.reports("s1").into_iter();
            let mut ended = reports.filter(|r| r["turn_id"] == turn && r["kind"] == "completed");
            ended.next()
        };
        eventually(&format!("turn {turn} ended"), || async {
            ended().is_some()
        })
        .await;
        ended().unwrap()
    }

    /// Whether the agent is said to leave out what is switched off.
    async fn leaves_out(&self) -> bool {
        let described = self
            .host
            .invoke("acp-found::harness::describe", json!({}))
            .await;
        described.unwrap()["capabilities"]["tools_off"] == true
    }

    /// The agent session of the chat, by the row the worker keeps.
    fn session(&self) -> Value {
        self.host.state_value(SESSION_SCOPE, "s1").unwrap()["acp_session_id"].clone()
    }
}

#[tokio::test]
async fn a_chat_runs_through_the_app_server_and_back_through_the_adapter() {
    let lab = Lab::new(Some(app_server("0.179.0"))).await;
    let probes = sent(&lab.codex, "thread/start").len();
    assert_eq!(lab.says("t1").await, "direct");
    assert_eq!(lab.says("t2").await, "direct");
    assert_eq!(lab.session(), THREAD);
    // One process and one thread for both, opened read-only.
    let opened = sent(&lab.codex, "thread/start");
    assert_eq!(opened.len(), probes + 1);
    assert!(opened.iter().all(|thread| thread["sandbox"] == "read-only"));
    assert_eq!(sent(&lab.codex, "turn/start").len(), 2);
    assert_eq!(lab.adapter.log(), Vec::<Value>::new());
    // What the agent can do is what Codex itself said.
    let cache = lab.manager.cache("found").await.unwrap();
    assert!(cache.direct && cache.caps.system_prompt);

    // Switched off, the same thread goes on through the adapter.
    lab.set(false).await;
    assert_eq!(lab.says("t3").await, "adapter");
    assert_eq!(sent(&lab.adapter, "session/load")[0]["sessionId"], THREAD);
    assert_eq!(lab.session(), THREAD);
    // And on again, back here.
    lab.set(true).await;
    assert_eq!(lab.says("t4").await, "direct");
    assert_eq!(sent(&lab.codex, "thread/resume")[0]["threadId"], THREAD);
}

#[tokio::test]
async fn codex_loads_a_picked_skill_itself_and_the_adapter_gets_its_text() {
    let skills = tempfile::tempdir().unwrap();
    let file = skills.path().join("SKILL.md");
    std::fs::write(&file, "---\nname: one\n---\nDo it.\n").unwrap();
    let mut codex = app_server("0.179.0");
    let listed = json!({"name": "one", "path": file, "enabled": true});
    codex["answers"]["skills/list"] = json!({"result": {"data": [{"skills": [listed]}]}});
    let lab = Lab::new(Some(codex)).await;
    let get = "directory::skills::get";
    let known = json!({"id": "one", "path": file, "body": "Do it.\n"});
    lab.host.answer(get, known);
    let block = "<skill id=\"one\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\nDo it.\n\n</skill>";
    let texts = ["/skill:one please", block];

    assert_eq!(lab.says_to("t1", &texts).await, "direct");
    let input = json!([
        {"type": "text", "text": texts[0], "text_elements": []},
        {"type": "skill", "name": "one", "path": file},
    ]);
    assert_eq!(sent(&lab.codex, "turn/start")[0]["input"], input);

    // Through the adapter the message goes as it is, and nobody is asked.
    lab.set(false).await;
    assert_eq!(lab.says_to("t2", &texts).await, "adapter");
    let prompt = sent(&lab.adapter, "session/prompt")[0]["prompt"].clone();
    let blocks = prompt.as_array().unwrap().iter();
    let told: Vec<&str> = blocks.filter_map(|b| b["text"].as_str()).collect();
    assert_eq!(told, texts);
    let calls = lab.host.calls().into_iter();
    assert_eq!(calls.filter(|(id, _)| id == get).count(), 1);
}

/// Prevents: a skill or a server that stays on in a chat although it is off
/// for its project, and one that stays off after it was switched on again.
#[tokio::test]
async fn what_is_switched_off_is_off_in_codex_from_the_next_message_on() {
    let skills = tempfile::tempdir().unwrap();
    let file = skills.path().join("SKILL.md");
    std::fs::write(&file, "Do it.\n").unwrap();
    let mut codex = app_server("0.179.0");
    let listed = [
        json!({"name": "one", "path": file, "enabled": true}),
        json!({"name": "two", "path": "/made/up/two/SKILL.md", "enabled": true}),
    ];
    codex["answers"]["skills/list"] = json!({"result": {"data": [{"skills": listed}]}});
    codex["answers"]["config/read"] =
        json!({"result": {"config": {"mcp_servers": {"Linear": {"command": "x"}}}}});
    let lab = Lab::new(Some(codex)).await;
    let known = json!({"id": "one", "path": file, "body": "Do it.\n"});
    lab.host.answer("directory::skills::get", known);
    assert!(lab.leaves_out().await);
    let probes = sent(&lab.codex, "thread/start").len();
    let checks = sent(&lab.codex, "initialize").len();

    // One that is off and picked by hand still arrives, as text.
    let block = "<skill id=\"one\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\nDo it.\n\n</skill>";
    let off: (&[&str], &[&str]) = (&["ONE"], &["linear", "not in Codex"]);
    lab.start_without("t1", &[block], Some(off)).await;
    assert_eq!(lab.heard("t1").await, "direct");
    let config = sent(&lab.codex, "thread/start")[probes]["config"].clone();
    let rule = json!([{"path": file, "enabled": false}, {"name": "one", "enabled": false}]);
    assert_eq!(config["skills.config"], rule);
    assert_eq!(config["mcp_servers"], json!({"Linear": {"enabled": false}}));
    let text = json!([{"type": "text", "text": block, "text_elements": []}]);
    assert_eq!(sent(&lab.codex, "turn/start")[0]["input"], text);

    // The same again, in other words, and an older harness: the same Codex.
    let same: (&[&str], &[&str]) = (&["one"], &["not in codex", "Linear"]);
    assert_eq!(lab.says_without("t2", same).await, "direct");
    assert_eq!(lab.says("t3").await, "direct");
    assert!(sent(&lab.codex, "thread/resume").is_empty());

    // On again: Codex starts anew and goes on with the same thread.
    assert_eq!(lab.says_without("t4", (&[], &[])).await, "direct");
    let resumed = sent(&lab.codex, "thread/resume");
    assert_eq!(resumed.len(), 1);
    assert_eq!(resumed[0]["threadId"], THREAD);
    let config = resumed[0]["config"].as_object().unwrap();
    assert!(!config.contains_key("skills.config") && !config.contains_key("mcp_servers"));
    assert_eq!(sent(&lab.codex, "initialize").len(), checks + 2);

    lab.set(false).await;
    assert!(!lab.leaves_out().await);
}

/// Prevents: work Codex began by itself that is lost to a switch.
#[tokio::test]
async fn a_switch_waits_while_codex_works_by_itself() {
    let mut codex = app_server("0.179.0");
    let told =
        |method: &str, params: Value| json!({"jsonrpc": "2.0", "method": method, "params": params});
    let says = |item: &str, text: &str| {
        let params = json!({"threadId": THREAD, "itemId": item, "delta": text});
        told("item/agentMessage/delta", params)
    };
    let own = json!({"id": "own", "status": "inProgress"});
    let after = codex["after"]["turn/start"].as_array_mut().unwrap();
    after.push(told(
        "turn/started",
        json!({"threadId": THREAD, "turn": own}),
    ));
    after.push(says("o", "by itself"));
    codex["record_steer"] = json!(true);
    codex["answers"]["turn/steer"] = json!({"result": {}});
    let done = json!({"threadId": THREAD, "turn": {"id": "own", "status": "completed"}});
    codex["after"]["turn/steer"] = json!([says("p", "direct"), told("turn/completed", done)]);
    let lab = Lab::new(Some(codex)).await;
    assert_eq!(lab.says_without("t1", (&[], &[])).await, "direct");
    eventually("Codex went on by itself", || async {
        let entries = lab.host.transcript("s1").into_iter();
        entries
            .map(|e| e.to_string())
            .any(|e| e.contains("by itself"))
    })
    .await;

    // Into the turn that runs, and off once that is over.
    let off: (&[&str], &[&str]) = (&["one"], &[]);
    assert_eq!(lab.says_without("t2", off).await, "direct");
    let steered = sent(&lab.codex, "turn/steer");
    assert_eq!(steered.len(), 1);
    assert!(steered[0]["clientUserMessageId"].is_string());
    assert!(sent(&lab.codex, "thread/resume").is_empty());
    assert_eq!(lab.says_without("t3", off).await, "direct");
    let resumed = sent(&lab.codex, "thread/resume");
    assert_eq!(resumed.len(), 1);
    // Codex lists none here, so the name goes as it came.
    let rule = json!([{"name": "one", "enabled": false}]);
    assert_eq!(resumed[0]["config"]["skills.config"], rule);
}

/// Prevents: a stopped message that Codex answers all the same, or a Stop
/// that costs the chat its Codex.
#[tokio::test]
async fn a_stop_before_a_message_with_a_skill_went_out_ends_its_turn() {
    let skills = tempfile::tempdir().unwrap();
    let file = skills.path().join("SKILL.md");
    std::fs::write(&file, "Do it.\n").unwrap();
    let mut codex = app_server("0.179.0");
    let listed = json!({"name": "one", "path": file, "enabled": true});
    codex["answers"]["skills/list"] = json!({"result": {"data": [{"skills": [listed]}]}});
    let lab = Lab::new(Some(codex)).await;
    let get = "directory::skills::get";
    let probes = sent(&lab.codex, "thread/start").len();
    lab.host.answer_with(get, |_| Err(HANG.into()));
    let block = "<skill id=\"one\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\nDo it.\n\n</skill>";
    lab.start("t1", &["go", block]).await;
    eventually("the skill was looked up", || async {
        lab.host.calls().iter().any(|(id, _)| id == get)
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    let cancel = "acp-found::harness::cancel";
    lab.host.invoke(cancel, stop).await.unwrap();
    assert_eq!(lab.ended("t1").await["status"], "cancelled");

    assert_eq!(lab.says("t2").await, "direct");
    let started = sent(&lab.codex, "turn/start");
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["input"][0]["text"], "hi");
    assert_eq!(sent(&lab.codex, "thread/start").len(), probes + 1);
    assert!(sent(&lab.codex, "thread/resume").is_empty());
}

/// Prevents: a chat that started while Codex was missing keeps what is off for
/// good, although every other chat leaves it out by now.
#[tokio::test]
async fn a_chat_on_the_adapter_goes_over_to_codex_with_a_switch_once_it_can_run() {
    let mut lab = Lab::new(None).await;
    // The adapter's chat is a thread of Codex, which opens it under the same id.
    let mut thread = adapter();
    thread["answers"]["session/new"] = json!({"result": {"sessionId": THREAD}});
    lab.adapter.rewrite(thread);
    let off: (&[&str], &[&str]) = (&["one"], &[]);
    assert_eq!(lab.says_without("t1", off).await, "adapter");
    lab.codex = Scripted::new(app_server("0.179.0"));
    lab.codex.wrapper(lab.bin.path(), "fake-codex");
    // Nobody has seen it run yet.
    assert_eq!(lab.says_without("t2", off).await, "adapter");

    let message = json!({"role": "user", "timestamp": 0,
        "content": [{"type": "text", "text": "hi"}]});
    let other = json!({"session_id": "s2", "turn_id": "o1", "harness": "acp-found",
        "message": message, "user_entry_id": "e_o1_user", "cwd": lab.folder.path()});
    let turn = "acp-found::harness::turn";
    lab.host.invoke(turn, other).await.unwrap();
    eventually("Codex ran another chat", || async {
        lab.leaves_out().await
    })
    .await;
    assert_eq!(lab.says_without("t3", off).await, "direct");
    assert_eq!(sent(&lab.codex, "thread/resume")[0]["threadId"], THREAD);
}

/// Prevents: a chat that fails because the installed Codex is missing or old,
/// while the adapter brings one of its own.
#[tokio::test]
async fn without_a_codex_that_has_it_the_adapter_runs_the_turn() {
    // One that knows no app server ends at once.
    let broken = json!({"answers": {"initialize": {"exit": 2}}});
    for codex in [None, Some(app_server("0.100.0")), Some(broken)] {
        let lab = Lab::new(codex).await;
        assert_eq!(lab.says("t1").await, "adapter");
        // It can't leave out what is off: it says so, and a switch changes nothing.
        assert!(!lab.leaves_out().await);
        assert_eq!(
            lab.says_without("t2", (&["one"], &["two"])).await,
            "adapter"
        );
        assert!(sent(&lab.adapter, "session/load").is_empty());
        assert!(sent(&lab.codex, "thread/start").is_empty());
        assert_eq!(sent(&lab.adapter, "session/prompt").len(), 2);
    }
    // One that is there and may not be run.
    let lab = Lab::new(None).await;
    std::fs::write(lab.bin.path().join("fake-codex"), "no program").unwrap();
    assert_eq!(lab.says("t1").await, "adapter");
}

/// The app server of [`app_server`] with one stored thread in `folder`.
fn with_a_past(version: &str, folder: &Path) -> Value {
    let mut script = app_server(version);
    let thread = json!({"id": THREAD, "cwd": folder, "name": null, "preview": "Fix the build",
        "updatedAt": 1_798_547_074});
    let turn = |id: &str, items: Value| json!({"id": id, "items": items, "status": "completed"});
    let first = turn(
        "t1",
        json!([
            {"type": "userMessage", "id": "u1", "content": [{"type": "text", "text": "Fix the build"}]},
            {"type": "commandExecution", "id": "c1", "command": "/bin/bash -lc 'make'", "cwd": folder,
             "status": "completed", "commandActions": [], "aggregatedOutput": "built\n", "exitCode": 0},
            {"type": "agentMessage", "id": "m1", "text": "It builds again."},
        ]),
    );
    for (method, page) in [
        ("thread/list", json!([thread])),
        ("thread/turns/list", json!([first])),
    ] {
        script["answers"][method] = json!({"result": {"data": page, "nextCursor": null}});
    }
    script
}

async fn listed(lab: &Lab) -> Value {
    let id = "acp-found::harness::sessions";
    lab.host.invoke(id, json!({})).await.unwrap()
}

async fn previewed(lab: &Lab) -> Value {
    let asked =
        json!({"harness": "acp-found", "agent_session_id": THREAD, "cwd": lab.folder.path()});
    let asked: PreviewRequest = serde_json::from_value(asked).unwrap();
    serde_json::to_value(lab.manager.preview(asked).await.unwrap()).unwrap()
}

#[tokio::test]
async fn old_sessions_are_listed_and_read_without_the_adapter() {
    let lab = Lab::new(Some(app_server("0.180.0"))).await;
    lab.codex.rewrite(with_a_past("0.180.0", lab.folder.path()));
    let before = lab.adapter.log().len();

    let list = listed(&lab).await;
    assert_eq!(list["status"], "ok", "{list}");
    assert_eq!(
        list["sessions"],
        json!([{"agent_session_id": THREAD, "cwd": lab.folder.path(), "title": "Fix the build",
                "updated_at": "2026-12-29T12:24:34Z"}])
    );
    let preview = previewed(&lab).await;
    assert_eq!(preview["status"], "ok", "{preview}");
    let messages = preview["messages"].to_string();
    for part in ["Fix the build", "make", "It builds again."] {
        assert!(messages.contains(part), "{part}: {messages}");
    }
    // Read, not opened: another Codex may be at work in it.
    assert_eq!(sent(&lab.codex, "thread/resume"), Vec::<Value>::new());
    assert_eq!(lab.adapter.log().len(), before, "the adapter was started");
}

#[tokio::test]
async fn an_older_codex_leaves_old_sessions_to_the_adapter() {
    let lab = Lab::new(Some(app_server("0.155.0"))).await;
    let mut script = adapter();
    script["answers"]["initialize"]["result"]["agentCapabilities"]["sessionCapabilities"] =
        json!({"list": {}});
    let row = json!({"sessionId": "old", "cwd": lab.folder.path(), "title": "From the adapter"});
    script["answers"]["session/list"] = json!({"result": {"sessions": [row]}});
    lab.adapter.rewrite(script);
    let list = listed(&lab).await;
    assert_eq!(list["sessions"][0]["title"], "From the adapter", "{list}");

    // Its messages too: this adapter replays none.
    let preview = previewed(&lab).await;
    assert_eq!(preview["messages"], json!([]), "{preview}");
    assert_eq!(sent(&lab.adapter, "session/load").len(), 1);

    // And with the setting off nobody asks the app server.
    lab.set(false).await;
    let before = lab.codex.log().len();
    assert_eq!(listed(&lab).await["status"], "ok");
    assert_eq!(lab.codex.log().len(), before);
}

#[tokio::test]
async fn without_a_codex_the_adapter_lists() {
    let lab = Lab::new(None).await;
    let mut script = adapter();
    script["answers"]["initialize"]["result"]["agentCapabilities"]["sessionCapabilities"] =
        json!({"list": {}});
    script["answers"]["session/list"] = json!({"result": {"sessions": []}});
    lab.adapter.rewrite(script);
    let list = listed(&lab).await;
    assert_eq!(list["status"], "ok", "{list}");
    assert_eq!(sent(&lab.adapter, "session/list").len(), 1);
}

#[tokio::test]
async fn a_long_past_is_read_from_its_end_and_told_in_order() {
    let lab = Lab::new(Some(app_server("0.180.0"))).await;
    let mut script = with_a_past("0.180.0", lab.folder.path());
    let turn = |text: &str| {
        json!({"id": text, "status": "completed", "items": [
            {"type": "userMessage", "id": text, "content": [{"type": "text", "text": text}]}]})
    };
    script["answers"]["thread/turns/list"] = json!([
        {"result": {"data": [turn("third"), turn("second")], "nextCursor": "more"}},
        {"result": {"data": [turn("first")], "nextCursor": null}},
    ]);
    lab.codex.rewrite(script);
    let preview = previewed(&lab).await;
    let texts: Vec<&str> = (preview["messages"].as_array().unwrap().iter())
        .map(|message| message["text"].as_str().unwrap())
        .collect();
    assert_eq!(texts, ["first", "second", "third"]);
    assert_eq!(preview["truncated"], false);
    let asked = sent(&lab.codex, "thread/turns/list");
    assert_eq!((asked.len(), &asked[1]["cursor"]), (2, &json!("more")));
}

async fn state(lab: &Lab) -> (String, String) {
    let rows = lab.manager.list().await.agents;
    let row = serde_json::to_value(rows.iter().find(|row| row.agent == "found").unwrap()).unwrap();
    let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
    (text("state"), text("detail"))
}

#[tokio::test]
async fn codex_needs_no_adapter_while_the_setting_is_on() {
    let lab = Lab::without_adapter(app_server("0.180.0"), false).await;
    let (off, detail) = state(&lab).await;
    assert_eq!(off, "soon");
    assert!(detail.starts_with("Install the adapter."), "{detail}");

    lab.set(true).await;
    eventually("Codex is ready", || async {
        state(&lab).await.0 == "ready"
    })
    .await;
    assert_eq!(lab.says("t1").await, "direct");

    lab.set(false).await;
    eventually("it needs the adapter again", || async {
        state(&lab).await.0 == "soon"
    })
    .await;
}

#[tokio::test]
async fn a_codex_too_old_for_it_still_says_what_to_install() {
    let lab = Lab::without_adapter(app_server("0.155.0"), true).await;
    let (state, detail) = state(&lab).await;
    assert_eq!(state, "soon");
    assert!(detail.starts_with("Install the adapter."), "{detail}");
    let list = listed(&lab).await;
    assert_eq!(
        list,
        json!({"status": "failed", "message": "Install the adapter."})
    );
}

#[tokio::test]
async fn a_sign_in_with_a_code_and_a_sign_out_need_no_adapter() {
    let mut signed_out = app_server("0.180.0");
    signed_out["answers"]["account/read"] =
        json!({"result": {"account": null, "requiresOpenaiAuth": true}});
    let lab = Lab::without_adapter(signed_out.clone(), true).await;
    assert_eq!(state(&lab).await.0, "sign_in");

    // From the next process on somebody is signed in, but not with ChatGPT:
    // that login Codex would keep.
    let mut signed_in = app_server("0.180.0");
    let answers = &mut signed_in["answers"];
    answers["account/read"] =
        json!({"result": {"account": {"type": "apiKey"}, "requiresOpenaiAuth": true}});
    answers["account/login/start"] = json!({"result": {"type": "chatgptDeviceCode", "loginId": "l",
        "verificationUrl": "https://auth.example/device", "userCode": "ABCD-1234"}});
    answers["account/logout"] = json!({"result": {}});
    signed_in["after"]["account/login/start"] = json!([
        {"jsonrpc": "2.0", "method": "account/login/completed", "params": {"loginId": "other", "success": false}},
        {"jsonrpc": "2.0", "method": "account/login/completed", "params": {"loginId": "l", "success": true}},
    ]);
    lab.codex.rewrite(signed_in);
    let begun = lab.manager.sign_in_start("found", None).await.unwrap();
    let mut now = begun.clone();
    while now.methods.is_empty() {
        now = lab
            .manager
            .sign_in_status(&now.id, now.version, None)
            .await
            .unwrap();
    }
    let ways: Vec<&str> = now.methods.iter().map(|way| way.id.as_str()).collect();
    assert_eq!(ways, ["chat-gpt-device-code", "chat-gpt"]);
    let id = &begun.id;
    now = lab.manager.sign_in_choose(id, ways[0], None).await.unwrap();
    while !matches!(now.state, Phase::Done | Phase::Failed) {
        now = lab
            .manager
            .sign_in_status(id, now.version, None)
            .await
            .unwrap();
    }
    assert_eq!(now.state, Phase::Done, "{now:?}");
    let way = json!({"type": "chatgptDeviceCode"});
    assert_eq!(sent(&lab.codex, "account/login/start"), [way]);
    assert_eq!(state(&lab).await.0, "ready");

    lab.codex.rewrite({
        signed_out["answers"]["account/logout"] = json!({"result": {}});
        signed_out
    });
    let row = lab.manager.sign_out("found").await.unwrap();
    assert_eq!(row.state, "sign_in");
    assert_eq!(sent(&lab.codex, "account/logout").len(), 1);
}
