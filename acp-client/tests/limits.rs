#![cfg(all(unix, feature = "test-fixtures"))]
//! A conversation with limits in a built-in whose modes hold them, as
//! Codex's: the mode it runs in, and what its requests to run a command get.
//! The requests are the ones Codex's adapter 2.13.0 sent.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use acp_client::agent_path::PathSources;
use acp_client::builtin::Builtin;
use acp_client::config::RawConfig;
use acp_client::manager::ManagerOptions;
use acp_client::options::SCOPE;
use acp_client::runtime::RunTimings;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{Started, ask_open_echo, boot_with_options, eventually, fast_run, options};

const fn codex(protocol: u8) -> Builtin {
    Builtin {
        key: "held",
        name: "Held",
        command: "fake-cli",
        args: &[],
        fallback: None,
        iii_cli_env: &[],
        protocol,
        moves_sessions: false,
        account_family: None,
        app_server: None,
        asks_in: &["workspace-write", "read-only"],
    }
}
const V1: &[Builtin] = &[codex(1)];
const V2: &[Builtin] = &[codex(2)];
const MODES: [&str; 4] = ["read-only", "workspace-write", "agent", "agent-full-access"];
const CHECK: &str = "harness::limits::check";
const ALWAYS: &str = "harness::limits::always";
const HERE: &str = "Always allow this here";
const ENGINE: Option<&str> = Some("ws://127.0.0.1:1");

/// The options an agent lists, its mode `current`.
fn listed(current: &str, modes: &[&str]) -> Value {
    let values: Vec<Value> = (modes.iter())
        .map(|mode| json!({"value": mode, "name": mode}))
        .collect();
    json!({"configOptions": [{"id": "mode", "configId": "mode", "name": "Mode", "category": "mode",
        "type": "select", "currentValue": current, "options": values}]})
}

/// A request to run `command` outside the sandbox.
fn wants(command: &str) -> Value {
    let rule = format!("Yes, and don't ask again for commands that start with `{command}`");
    json!({
        "toolCall": {"toolCallId": "t1", "title": command, "kind": "execute", "status": "pending",
                     "rawInput": {"command": command, "cwd": "/work"}},
        "options": [
            {"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"},
            {"optionId": "accept_execpolicy_amendment", "name": rule, "kind": "allow_always"},
            {"optionId": "cancel", "name": "No, and tell Codex what to do differently", "kind": "reject_once"},
        ],
    })
}

struct Lab {
    s: Started,
    agent: Scripted,
    /// `fake-cli`, and the person's Codex folder.
    path: tempfile::TempDir,
}

/// An agent in the mode `agent` that takes each mode it is given, sends
/// `requests` in its first prompt, and allows everything by itself.
async fn lab(table: &'static [Builtin], requests: Vec<Value>, run: RunTimings) -> Lab {
    let mut session = listed("agent", &MODES);
    session["sessionId"] = json!("fake-1");
    let script = json!({
        "protocol": table[0].protocol,
        "answers": {
            "session/new": {"result": session},
            "session/resume": {"result": listed("agent", &MODES)},
            "session/set_config_option": {"result": listed("workspace-write", &MODES)},
        },
        "prompts": [{"permission": requests}],
    });
    lab_with(table, script, run).await
}

async fn lab_with(table: &'static [Builtin], script: Value, run: RunTimings) -> Lab {
    let agent = Scripted::new(script);
    let path = tempfile::tempdir().unwrap();
    agent.wrapper(path.path(), "fake-cli");
    let options = ManagerOptions {
        builtins: table,
        paths: PathSources {
            worker: Some(path.path().to_str().unwrap().to_string()),
            ..PathSources::default()
        },
        codex: acp_client::rules::Folders {
            own: Some(path.path().join(".codex")),
            system: None,
        },
        ..options(run, ENGINE)
    };
    let s = boot_with_options(json!({}), json!({}), json!({"auto_allow": true}), options).await;
    eventually("the built-in's probe ended", || async {
        s.manager.cache("held").await.is_some()
    })
    .await;
    ask_open_echo(&s.host);
    Lab { s, agent, path }
}

impl Lab {
    async fn turn(&self, turn: &str, limited: bool) {
        let extra = match limited {
            true => json!({"limited": true}),
            false => json!({}),
        };
        self.s.turn_for("held", "s1", turn, extra).await.unwrap();
    }

    /// The harness's answer for each command, by what it holds.
    fn says(&self, answer: impl Fn(&str) -> Result<Value, String> + Send + Sync + 'static) {
        let answer = move |payload: &Value| {
            assert_eq!(payload["session_id"], "s1");
            answer(payload["command"].as_str().unwrap())
        };
        self.s.host.answer_with(CHECK, answer);
    }

    fn calls(&self, function_id: &str) -> Vec<Value> {
        let calls = self.s.host.calls().into_iter();
        calls
            .filter(|(id, _)| id == function_id)
            .map(|(_, payload)| payload)
            .collect()
    }

    /// The labels of the open card `q_t1_<n>`.
    async fn card(&self, n: u32) -> Vec<String> {
        let id = format!("q_t1_{n}");
        let opened = || {
            let mut cards = self.calls("harness::ask::open").into_iter();
            cards.find(|card| card["question_id"] == id.as_str())
        };
        eventually(&format!("the card {id}"), || async { opened().is_some() }).await;
        let options = opened().unwrap()["request"]["questions"][0]["options"].clone();
        let labels = options.as_array().unwrap().iter();
        labels
            .map(|option| option["label"].as_str().unwrap().to_string())
            .collect()
    }

    async fn pick(&self, n: u32, label: &str) {
        let answer = json!({
            "session_id": "s1", "turn_id": "t1", "question_id": format!("q_t1_{n}"),
            "answers": [{"header": "Permission", "choice": label}], "dismissed": false,
        });
        let answered = || async {
            let call = self
                .s
                .host
                .invoke("acp-held::harness::answer", answer.clone());
            call.await.unwrap()["delivered"] == true
        };
        eventually("the answer is taken", answered).await;
    }

    /// The option the agent's `n`-th request was answered with.
    async fn got(&self, n: u32) -> Value {
        let id = format!("perm-{n}");
        let find = || {
            self.agent
                .log()
                .into_iter()
                .find(|f| f["id"] == id.as_str())
        };
        eventually(&format!("an answer to {id}"), || async { find().is_some() }).await;
        find().unwrap()["result"]["outcome"]["optionId"].clone()
    }

    async fn ends(&self, turn: &str) -> String {
        let report = self.s.completed("s1", turn).await;
        report["status"].as_str().unwrap().to_string()
    }

    /// The modes the agent was given, in order.
    fn modes(&self) -> Vec<Value> {
        let log = self.agent.log().into_iter();
        log.filter(|f| f["method"] == "session/set_config_option")
            .map(|f| f["params"]["value"].clone())
            .collect()
    }

    /// The person's rule that Codex allows commands that start with `words`.
    fn rule(&self, words: &[&str]) -> std::path::PathBuf {
        let folder = self.path.path().join(".codex/rules");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("default.rules");
        let rule = format!("prefix_rule(pattern={words:?}, decision=\"allow\")\n");
        std::fs::write(&file, rule).unwrap();
        file
    }

    fn prompts(&self) -> usize {
        let log = self.agent.log().into_iter();
        log.filter(|f| f["method"] == "session/prompt").count()
    }

    async fn described(&self) -> Value {
        let described = self.s.host.invoke("acp-held::harness::describe", json!({}));
        described.await.unwrap()
    }

    fn transcript(&self) -> String {
        serde_json::to_string(&self.s.host.transcript("s1")).unwrap()
    }
}

fn asks(command: &str) -> Result<Value, String> {
    let function_id = command.split(' ').nth(2).unwrap_or_default();
    let plain = format!("Runs {function_id} here with no question.");
    Ok(json!({
        "calls_iii": true, "decision": "ask", "function_id": function_id, "namespace": "shop",
        "choice": {"id": "always_here", "label": HERE, "kind": "allow_always", "scope": "session",
                   "rule": {"text": function_id, "plain": plain}},
    }))
}

// Prevents: a call of iii's that the person's limits hold run because the
// worker allows everything by itself, or one they allow asked about.
#[tokio::test]
async fn a_command_that_calls_iii_gets_what_the_limits_say() {
    for table in [V1, V2] {
        let requests = vec![
            wants("iii call shop::orders"),
            wants("iii call shop::wipe"),
            wants("iii call shop::ship id=7"),
        ];
        let lab = lab(table, requests, fast_run()).await;
        lab.says(|command| match command {
            "iii call shop::orders" => Ok(json!({"calls_iii": true, "decision": "allow"})),
            "iii call shop::wipe" => Ok(
                json!({"calls_iii": true, "decision": "deny", "reason": "Agents never call shop::wipe."}),
            ),
            other => asks(other),
        });
        lab.turn("t1", true).await;
        assert_eq!(lab.got(1).await, "allow_once");
        assert_eq!(lab.got(2).await, "cancel");
        let labels = lab.card(3).await;
        // Codex keeps its own "always" as a rule for every conversation.
        let no = "No, and tell Codex what to do differently";
        assert_eq!(labels, ["Yes, proceed", HERE, no]);
        lab.pick(3, "Yes, proceed").await;
        assert_eq!(lab.got(3).await, "allow_once");
        assert_eq!(lab.ends("t1").await, "completed");
        assert!(lab.calls(ALWAYS).is_empty());
        let refused = "Held may not run “iii call shop::wipe” here. Agents never call shop::wipe.";
        assert!(lab.transcript().contains(refused), "{}", lab.transcript());
        assert_eq!(lab.modes(), ["workspace-write"]);
    }
}

// Prevents: the person's "always" lost, given to the agent as a rule of its
// own, or taken from an answer that is not that choice.
#[tokio::test]
async fn always_allow_this_here_is_the_harnesss_to_keep() {
    let command = "iii call shop::ship id=7";
    let lab = lab(V2, vec![wants(command); 3], fast_run()).await;
    lab.says(asks);
    let kept: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (keeps, agent) = (kept.clone(), lab.agent.log_path());
    lab.s.host.answer_with(ALWAYS, move |payload| {
        keeps.lock().unwrap().push(payload.clone());
        // Kept before the agent hears of it.
        let heard = std::fs::read_to_string(&agent).unwrap();
        assert!(!heard.contains("\"perm-2\""), "{heard}");
        Err("the harness is away".into())
    });
    lab.turn("t1", true).await;
    lab.card(1).await;
    lab.pick(1, "always").await;
    assert_eq!(lab.got(1).await, "cancel");
    assert!(kept.lock().unwrap().is_empty());

    lab.card(2).await;
    lab.pick(2, HERE).await;
    assert_eq!(lab.got(2).await, "allow_once");
    let keep = json!({"session_id": "s1", "function_id": "shop::ship", "namespace": "shop"});
    assert_eq!(*kept.lock().unwrap(), [keep]);

    // One asked about every time has no such choice.
    lab.card(3).await;
    lab.pick(3, "Yes, proceed").await;
    assert_eq!(lab.ends("t1").await, "completed");
    assert_eq!(kept.lock().unwrap().len(), 1);
}

// Prevents: anything but the harness's "allow" running with no card.
#[tokio::test]
async fn whatever_the_limits_do_not_allow_is_a_card() {
    let raw = |input: Value| {
        let mut wants = wants("iii call shop::orders");
        wants["toolCall"]["rawInput"] = input;
        wants
    };
    let nameless = raw(json!({"cwd": "/work"}));
    let words = raw(json!({"command": ["iii", "call", "shop::late", "text=a \"b\" $c"]}));
    let wrapped = raw(json!({"command": ["/bin/bash", "-lc", "iii call shop::late"]}));
    let odd = raw(json!({"command": ["iii", 7]}));
    let edit = json!({
        "toolCall": {"toolCallId": "t2", "title": "Edit", "kind": "edit", "locations": [{"path": "/etc/x"}]},
        "options": wants("")["options"],
    });
    let requests = vec![
        wants("npm test"),
        wants("iii call shop::late"),
        wants("iii call shop::odd"),
        nameless,
        words,
        wrapped,
        odd,
        edit,
    ];
    let count = requests.len() as u32;
    let lab = lab(V1, requests, fast_run()).await;
    lab.says(|command| match command {
        "npm test" => Ok(json!({"calls_iii": false, "decision": "ask"})),
        "iii call shop::odd" => Ok(json!({"decision": "maybe"})),
        _ => Err("no answer in time".into()),
    });
    lab.turn("t1", true).await;
    for n in 1..=count {
        let labels = lab.card(n).await;
        // No "always" of the agent's, which it may keep as a rule for every
        // conversation, whatever it is for: `bash -c` stands before any call.
        let own = labels.iter().any(|label| label.contains("don't ask again"));
        assert!(!own, "{n}: {labels:?}");
        assert!(!labels.contains(&HERE.to_string()));
        lab.pick(n, "No, and tell Codex what to do differently")
            .await;
        assert_eq!(lab.got(n).await, "cancel");
    }
    assert_eq!(lab.ends("t1").await, "completed");
    let judged = lab.calls(CHECK).into_iter();
    let judged: Vec<Value> = judged.map(|call| call["command"].clone()).collect();
    let words = r#""iii" "call" "shop::late" "text=a \"b\" \$c""#;
    let late = "iii call shop::late";
    assert_eq!(
        judged,
        ["npm test", late, "iii call shop::odd", words, late]
    );
}

// Prevents: a list of words read as no command, so a refused call asked about.
#[tokio::test]
async fn a_command_in_words_is_refused_as_a_line_is() {
    let mut words = wants("");
    words["toolCall"]["rawInput"] = json!({"command": ["bash", "-lc", "iii call shop::wipe"]});
    let lab = lab(V2, vec![words], fast_run()).await;
    lab.says(|_| Ok(json!({"calls_iii": true, "decision": "deny"})));
    lab.turn("t1", true).await;
    assert_eq!(lab.got(1).await, "cancel");
    assert_eq!(lab.ends("t1").await, "completed");
    assert!(lab.calls("harness::ask::open").is_empty());
}

// Prevents: another agent's message signing the person's Codex out, and a
// turn whose iii calls go to whatever engine the folder names.
#[tokio::test]
async fn a_turn_nothing_holds_does_not_run() {
    let lab = lab(V1, vec![], fast_run()).await;
    for (turn, text, limited, person, ends, prompted) in [
        ("t1", " \u{feff}/logout", true, false, "failed", 0),
        ("t2", "[notification] /logout", true, false, "completed", 1),
        ("t3", "/logout", true, true, "completed", 2),
        ("t4", "/logout", false, false, "completed", 3),
    ] {
        let extra = json!({"limited": limited, "person": person,
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}});
        lab.s.turn_for("held", "s1", turn, extra).await.unwrap();
        assert_eq!(lab.ends(turn).await, ends, "{turn}");
        assert_eq!(lab.prompts(), prompted, "{turn}");
    }
    assert!(lab.transcript().contains("A message no person wrote"));

    let agent = Scripted::new(json!({"prompts": [{}]}));
    let path = tempfile::tempdir().unwrap();
    agent.wrapper(path.path(), "fake-cli");
    let options = ManagerOptions {
        builtins: V1,
        paths: PathSources {
            worker: Some(path.path().to_str().unwrap().to_string()),
            ..PathSources::default()
        },
        ..options(fast_run(), None)
    };
    let s = boot_with_options(json!({}), json!({}), json!({}), options).await;
    s.turn_for("held", "s1", "t1", json!({"limited": true}))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    let log = agent.log().into_iter();
    assert_eq!(log.filter(|f| f["method"] == "session/prompt").count(), 0);
    let transcript = serde_json::to_string(&s.host.transcript("s1")).unwrap();
    assert!(
        transcript.contains("is not told which iii engine"),
        "{transcript}"
    );
}

// Prevents: a conversation with limits in a mode where the agent asks
// nothing, picked before or by its own default.
#[tokio::test]
async fn limits_run_in_a_mode_that_holds_them() {
    for (picked, set) in [
        (None, "workspace-write"),
        (Some("agent-full-access"), "workspace-write"),
        (Some("read-only"), "read-only"),
    ] {
        let mut script = json!({"answers": {
            "session/new": {"result": listed("agent", &MODES)},
            "session/set_config_option": {"result": listed(set, &MODES)},
        }, "prompts": [{}]});
        script["answers"]["session/new"]["result"]["sessionId"] = json!("fake-1");
        let lab = lab_with(V1, script, fast_run()).await;
        if let Some(mode) = picked {
            let record = json!({"session_id": "s1", "agent": "held", "rev": 1, "values": {"mode": mode}, "picks": ["mode"], "waiting": []});
            lab.s.host.set_state_value(SCOPE, "s1", record);
        }
        lab.turn("t1", true).await;
        assert_eq!(lab.ends("t1").await, "completed", "{picked:?}");
        assert_eq!(lab.modes(), [set], "{picked:?}");
    }
    // One the agent doesn't have, or doesn't take: nothing is sent to it.
    for (modes, taken) in [
        (&["agent", "agent-full-access"][..], "agent"),
        (&MODES[..], "agent"),
    ] {
        let mut script = json!({"answers": {
            "session/new": {"result": listed("agent", modes)},
            "session/set_config_option": {"result": listed(taken, modes)},
        }, "prompts": [{}]});
        script["answers"]["session/new"]["result"]["sessionId"] = json!("fake-1");
        let lab = lab_with(V1, script, fast_run()).await;
        lab.turn("t1", true).await;
        assert_eq!(lab.ends("t1").await, "failed", "{modes:?}");
        let prompts = lab.agent.log().into_iter();
        assert_eq!(
            prompts.filter(|f| f["method"] == "session/prompt").count(),
            0
        );
        let why = "This conversation's limits need that mode.";
        assert!(lab.transcript().contains(why), "{}", lab.transcript());
    }
}

// Prevents: a chat on Full, where nothing is asked, that goes past what its
// client limited.
#[tokio::test]
async fn limits_hold_in_a_chat_on_full() {
    for table in [V1, V2] {
        let requests = vec![wants("iii call shop::ship id=7"), wants("make")];
        let lab = lab(table, requests, fast_run()).await;
        // No `auto_allow`, as a new install has it: the chat's mode counts.
        let follows = RawConfig::from_value(&json!({"agents": {}}));
        lab.s.manager.apply_config(follows).await;
        let full = json!({"settings": {"mode": "full", "always_allow": [], "approved_always": [],
            "mode_set_at": 1}, "source": "stored"});
        lab.s.host.answer("approval::get-settings", full);
        lab.says(|command| match command {
            "make" => Ok(json!({"calls_iii": false})),
            other => asks(other),
        });
        lab.turn("t1", true).await;
        for n in [1, 2] {
            lab.card(n).await;
            lab.pick(n, "Yes, proceed").await;
            assert_eq!(lab.got(n).await, "allow_once");
        }
        assert_eq!(lab.ends("t1").await, "completed");
        assert_eq!(lab.modes(), ["workspace-write"]);
    }
}

// Prevents: a yes that holds for more than one command.
#[tokio::test]
async fn access_for_a_whole_turn_is_not_offered() {
    let access = json!({
        "toolCall": {"toolCallId": "t1", "title": "Additional sandbox permissions", "kind": "other",
                     "rawInput": {"permissions": {"network": {"enabled": true}}, "cwd": "/work"}},
        "options": [
            {"optionId": "turn", "name": "Yes, grant these permissions for this turn", "kind": "allow_once"},
            {"optionId": "session", "name": "Yes, grant these permissions for this session", "kind": "allow_always"},
            {"optionId": "no", "name": "No, continue without permissions", "kind": "reject_once"},
        ],
    });
    for table in [V1, V2] {
        for (limited, outcome) in [(true, "no"), (false, "turn")] {
            let lab = lab(table, vec![access.clone()], fast_run()).await;
            lab.turn("t1", limited).await;
            assert_eq!(lab.got(1).await, outcome, "{limited}");
            assert_eq!(lab.ends("t1").await, "completed");
            assert!(lab.calls("harness::ask::open").is_empty());
            let told = "Held may not have “Additional sandbox permissions” here. In this conversation a yes holds for one command.";
            assert_eq!(lab.transcript().contains(told), limited);
        }
    }
}

// Prevents: a shell the agent left running outside its sandbox, before the
// limits, used to go round them; and what it asks with no turn running
// allowed by itself.
#[tokio::test]
async fn limits_start_with_a_process_of_their_own() {
    let lab = lab(V1, vec![], fast_run()).await;
    let probed = lab.agent.envs().len();
    for (turn, limited, processes) in [("t0", false, 1), ("t1", true, 2), ("t2", true, 2)] {
        lab.turn(turn, limited).await;
        assert_eq!(lab.ends(turn).await, "completed");
        assert_eq!(lab.agent.envs().len() - probed, processes, "{turn}");
    }
    let resumed = lab.agent.log().into_iter();
    assert_eq!(
        resumed.filter(|f| f["method"] == "session/resume").count(),
        1
    );
}

#[tokio::test]
async fn a_request_between_turns_is_not_allowed_by_itself() {
    let run = RunTimings {
        idle: Some(Duration::from_secs(5)),
        ..fast_run()
    };
    let mut params = wants("iii call shop::orders");
    params["sessionId"] = json!("fake-1");
    let asked = json!({"jsonrpc": "2.0", "id": "perm-1", "method": "session/request_permission", "params": params});
    for (limited, answer) in [(false, json!("allow_once")), (true, Value::Null)] {
        let script = json!({
            "answers": {
                "session/new": {"result": {"sessionId": "fake-1", "configOptions": listed("agent", &MODES)["configOptions"]}},
                "session/set_config_option": {"result": listed("workspace-write", &MODES)},
            },
            "prompts": [{"later_delay_ms": 50, "later": [asked]}],
        });
        let lab = lab_with(V1, script, run.clone()).await;
        lab.says(|_| Ok(json!({"calls_iii": true, "decision": "allow"})));
        lab.turn("t1", limited).await;
        assert_eq!(lab.ends("t1").await, "completed");
        assert_eq!(lab.got(1).await, answer, "{limited}");
    }
}

// Prevents: an agent that asks about nothing said to hold limits.
#[tokio::test]
async fn only_an_agent_with_such_modes_says_it_holds_limits() {
    let lab = lab(V1, vec![wants("iii call shop::orders")], fast_run()).await;
    let limits = async |agent: &str| {
        let described = format!("acp-{agent}::harness::describe");
        let described = lab.s.host.invoke(&described, json!({})).await.unwrap();
        described["capabilities"]["limits"].clone()
    };
    // The built-in's row is Codex's own in the worker's table.
    assert_eq!(limits("fake").await, Value::Null);
    let codex = acp_client::builtin::BUILTINS.iter();
    let held: Vec<&str> = codex
        .filter(|r| !r.asks_in.is_empty())
        .map(|r| r.key)
        .collect();
    assert_eq!(held, ["codex"]);

    // A turn without limits goes on as it did.
    lab.turn("t1", false).await;
    assert_eq!(lab.got(1).await, "allow_once");
    assert_eq!(lab.ends("t1").await, "completed");
    assert!(lab.calls(CHECK).is_empty() && lab.modes().is_empty());
}

const RULE: &str = "Your Codex rule \"iii call\"";

// Prevents: "always allow", clicked in a terminal weeks ago, undoing the
// limits while the screens say that they hold.
#[tokio::test]
async fn a_rule_of_the_persons_that_lets_iii_past_is_said() {
    let lab = lab(V1, vec![], fast_run()).await;
    let described = lab.described().await;
    assert_eq!(described["capabilities"]["limits"], true);
    assert!(described.get("limits_detail").is_none());
    lab.rule(&["git", "status"]);
    assert_eq!(lab.described().await, described);

    let file = lab.rule(&["iii", "call"]);
    let lifted = lab.described().await;
    assert_eq!(lifted["capabilities"]["limits"], false);
    let why = lifted["limits_detail"].as_str().unwrap();
    assert!(why.starts_with(RULE), "{why}");
    assert_eq!(lifted["state"], described["state"]);
    std::fs::remove_file(file).unwrap();
    assert_eq!(lab.described().await, described);
}

// Prevents: a turn that starts under a rule nobody had read yet, and a Codex
// that keeps in memory the rule the person took away.
#[tokio::test]
async fn a_turn_does_not_run_past_its_limits_by_a_rule() {
    let lab = lab(V1, vec![], fast_run()).await;
    lab.turn("t1", true).await;
    assert_eq!(lab.ends("t1").await, "completed");

    let file = lab.rule(&["iii", "call"]);
    lab.turn("t2", true).await;
    let report = lab.s.completed("s1", "t2").await;
    assert_eq!(report["status"], "failed");
    assert_eq!(
        report["failure"],
        json!({"code": "limits_not_held", "retryable": true})
    );
    let why = report["reason"].as_str().unwrap();
    assert!(why.starts_with("Nothing would hold Held to"), "{why}");
    assert!(why.contains(RULE), "{why}");
    assert_eq!(lab.prompts(), 1);

    // Whoever knows, and a conversation without limits, goes on.
    let knows = json!({"limited": true, "unheld": true});
    let processes = || lab.agent.envs().len();
    let before = processes();
    for turn in ["t3", "t4"] {
        let sent = lab.s.turn_for("held", "s1", turn, knows.clone());
        sent.await.unwrap();
        assert_eq!(lab.ends(turn).await, "completed");
    }
    assert_eq!(processes() - before, 1);
    assert_eq!(lab.modes().last().unwrap(), "workspace-write");
    let other = lab.s.turn_for("held", "s2", "t1", json!({}));
    other.await.unwrap();
    assert_eq!(lab.s.completed("s2", "t1").await["status"], "completed");

    // Without it nobody has to know: the process that has it goes.
    std::fs::remove_file(file).unwrap();
    let before = processes();
    lab.s.turn_for("held", "s1", "t5", knows).await.unwrap();
    assert_eq!(lab.ends("t5").await, "completed");
    lab.turn("t6", true).await;
    assert_eq!(lab.ends("t6").await, "completed");
    assert_eq!(processes() - before, 1);
}

// Prevents: a repository that lets its shell run anything, seen by nobody
// because the description knows of no folder.
#[tokio::test]
async fn a_rule_of_the_project_counts_where_the_turn_runs() {
    let lab = lab(V1, vec![], fast_run()).await;
    let shop = tempfile::tempdir().unwrap();
    let rules = shop.path().join(".codex/rules");
    std::fs::create_dir_all(&rules).unwrap();
    std::fs::write(rules.join("team.rules"), "prefix_rule([\"bash\"])").unwrap();
    let inside = shop.path().join("api");
    std::fs::create_dir(&inside).unwrap();
    let there = json!({"limited": true, "cwd": inside});
    lab.s.turn_for("held", "s1", "t1", there).await.unwrap();
    let report = lab.s.completed("s1", "t1").await;
    assert_eq!(report["failure"]["code"], "limits_not_held");
    assert_eq!(lab.prompts(), 0);
    assert_eq!(lab.described().await["capabilities"]["limits"], true);
}

const REPORT: &str = "harness::hook::report";

/// The hooks' answer for each command an agent asks about, in any chat.
fn hooks_say(lab: &Lab, answer: impl Fn(&str) -> Result<Value, String> + Send + Sync + 'static) {
    let answer = move |payload: &Value| {
        assert_eq!(payload["session_id"], "s1");
        assert_eq!(payload["moment"], "call_starting");
        answer(payload["call"]["arguments"]["command"].as_str().unwrap())
    };
    lab.s.host.answer_with(REPORT, answer);
}

// Prevents: "allow every request" running what a hook of iii refuses, and a
// refusal nobody can explain.
#[tokio::test]
async fn a_hook_refuses_a_request_before_anything_allows_it() {
    for table in [V1, V2] {
        let lab = lab(table, vec![wants("git push"), wants("ls")], fast_run()).await;
        hooks_say(&lab, |command| {
            Ok(match command {
                "git push" => json!({"observed": true, "must_answer": true, "decision": "deny",
                    "reason": "Run the tests before you push."}),
                _ => json!({"observed": true, "must_answer": true}),
            })
        });
        lab.turn("t1", false).await;
        assert_eq!(lab.got(1).await, "cancel");
        assert_ne!(lab.got(2).await, "cancel");
        assert_eq!(lab.ends("t1").await, "completed");
        let refused = "Held may not run “git push” here. Run the tests before you push.";
        assert!(lab.transcript().contains(refused), "{}", lab.transcript());
        let call = &lab.calls(REPORT)[0]["call"];
        assert_eq!(call["function_id"], "agent::execute");
        assert_eq!(call["id"], "t1");
    }
}

// Prevents: a request let through because the harness was stopped, and every
// request refused by one that is older than hooks for other agents.
#[tokio::test]
async fn with_nobody_to_ask_only_an_older_harness_lets_a_request_go_on() {
    let missing = "remote error (function_not_found): Function harness::hook::report not found in namespace default.";
    for (error, listed, goes_on) in [
        (missing, true, true),
        (missing, false, false),
        ("invocation timed out", true, false),
    ] {
        let lab = lab(V1, vec![wants("ls")], fast_run()).await;
        hooks_say(&lab, move |_| Err(error.into()));
        lab.s
            .host
            .answer_with("engine::functions::info", move |_| match listed {
                true => Ok(json!({})),
                false => Err("remote error (function_not_found): Function gone.".into()),
            });
        lab.turn("t1", false).await;
        let refused = lab.got(1).await == "cancel";
        assert_eq!(refused, !goes_on, "{error}, listed: {listed}");
        assert_eq!(lab.ends("t1").await, "completed");
    }
}

// Prevents: a refusal, which ends Codex's turn, for every harness that restarts.
#[tokio::test]
async fn a_harness_that_comes_back_is_asked() {
    let run = RunTimings {
        hooks_restart: Duration::from_secs(5),
        ..fast_run()
    };
    let lab = lab(V1, vec![wants("ls")], run).await;
    let times = std::sync::atomic::AtomicUsize::new(0);
    hooks_say(&lab, move |_| {
        match times.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        0 => Err("remote error (function_not_found): Function harness::hook::report not found in namespace default.".into()),
        _ => Ok(json!({"observed": false, "must_answer": false})),
    }
    });
    lab.s.host.answer_with("engine::functions::info", |_| {
        Err("remote error (function_not_found): Function gone.".into())
    });
    lab.turn("t1", false).await;
    assert_ne!(lab.got(1).await, "cancel");
    assert_eq!(lab.ends("t1").await, "completed");
}

// Prevents: a request that goes on before a harness that restarted is complete,
// during the request or before it.
#[tokio::test]
async fn a_harness_that_restarts_is_waited_for_until_it_is_complete() {
    let none = || Ok(json!({"observed": false, "must_answer": false}));
    let gone = || Err("remote error (invocation_stopped): the worker is gone".to_string());
    for meanwhile in [vec![gone(), none()], vec![none()]] {
        let run = RunTimings {
            hooks_restart: Duration::from_secs(5),
            ..fast_run()
        };
        let lab = lab(V1, vec![wants("ls"), wants("git push")], run).await;
        let times = std::sync::atomic::AtomicUsize::new(0);
        hooks_say(&lab, move |_| {
            match times.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Ok(json!({"observed": true, "must_answer": true})),
                n => meanwhile.get(n - 1).cloned().unwrap_or_else(|| {
                    Ok(json!({"observed": true, "must_answer": true, "decision": "deny"}))
                }),
            }
        });
        lab.s.host.answer_with("engine::functions::info", |_| {
            Err("remote error (function_not_found): Function gone.".into())
        });
        lab.turn("t1", false).await;
        assert_ne!(lab.got(1).await, "cancel");
        assert_eq!(lab.got(2).await, "cancel");
        assert_eq!(lab.ends("t1").await, "completed");
    }
}

// Prevents: "don't ask again for `git`" on a card, after which Codex asks no
// more and a hook against `git push` hears nothing.
#[tokio::test]
async fn where_a_hook_watches_a_card_has_no_always() {
    for (watched, offered) in [(true, false), (false, true)] {
        let lab = lab(V1, vec![wants("git status")], fast_run()).await;
        let follows = RawConfig::from_value(&json!({"agents": {}}));
        lab.s.manager.apply_config(follows).await;
        let manual = json!({"settings": {"mode": "manual", "always_allow": [],
            "approved_always": [], "mode_set_at": 1}, "source": "stored"});
        lab.s.host.answer("approval::get-settings", manual);
        hooks_say(&lab, move |_| {
            Ok(json!({"observed": watched, "must_answer": watched}))
        });
        lab.turn("t1", false).await;
        let labels = lab.card(1).await;
        let always = labels.iter().any(|label| label.contains("don't ask again"));
        assert_eq!(always, offered, "{labels:?}");
        lab.pick(1, "No, and tell Codex what to do differently")
            .await;
        assert_eq!(lab.ends("t1").await, "completed");
    }
}

// Prevents: a chat going on without the hook that had to agree with nobody told,
// also where every request is allowed; a yes for one request taken for all; and
// a hook that is back passed over because the person said yes meanwhile.
#[tokio::test]
async fn without_the_hook_that_had_to_agree_the_person_decides() {
    const STAYS: &str = "Go on without the hook";
    let no = "No, and tell Codex what to do differently";
    let there = json!({"observed": true, "must_answer": true});
    let none = json!({"observed": false, "must_answer": false});
    let denies = json!({"observed": true, "must_answer": true, "decision": "deny"});
    let gone = || Err("remote error (invocation_stopped): the worker is gone".to_string());
    // What the hooks say while the card is open, the pick, whether the request
    // runs, and whether the next one asks again.
    for (then, pick, runs, asks) in [
        (Ok(none.clone()), "Yes, proceed", true, true),
        (Ok(none.clone()), STAYS, true, false),
        (Ok(none.clone()), no, false, true),
        (Ok(denies), STAYS, false, true),
        (gone(), STAYS, false, true),
    ] {
        let calls = vec![wants("ls"), wants("git push"), wants("git status")];
        let lab = lab(V1, calls, fast_run()).await;
        let says = Arc::new(Mutex::new(Ok(none.clone())));
        let (said, first, last) = (says.clone(), there.clone(), none.clone());
        hooks_say(&lab, move |command| match command {
            "ls" => Ok(first.clone()),
            "git push" => said.lock().unwrap().clone(),
            _ => Ok(last.clone()),
        });
        lab.s.host.answer_with("engine::functions::info", |_| {
            Err("remote error (function_not_found): Function gone.".into())
        });
        lab.turn("t1", false).await;
        assert_ne!(lab.got(1).await, "cancel");
        // Each request counts, and each refusal.
        let labels = lab.card(2).await;
        assert!(labels.iter().any(|label| label == STAYS), "{labels:?}");
        assert!(lab.transcript().contains("isn't there any more"));
        *says.lock().unwrap() = then;
        lab.pick(2, pick).await;
        assert_eq!(lab.got(2).await != "cancel", runs, "{pick}");
        if asks {
            let next = if pick == STAYS { 4 } else { 3 };
            lab.card(next).await;
            lab.pick(next, no).await;
        }
        assert_eq!(lab.got(3).await == "cancel", asks, "{pick}");
        assert_eq!(lab.ends("t1").await, "completed");
    }
}

// Prevents: another yes than the first one going to the agent with the hook
// that is back not asked.
#[tokio::test]
async fn every_yes_goes_back_to_the_hooks() {
    let mut access = wants("network");
    access["options"] = json!([
        {"optionId": "turn", "name": "Yes, for this answer", "kind": "allow_once"},
        {"optionId": "review", "name": "Yes, with review", "kind": "allow_once"},
        {"optionId": "no", "name": "No", "kind": "reject_once"},
    ]);
    for (back, got) in [(true, "no"), (false, "review")] {
        let lab = lab(V1, vec![wants("ls"), access.clone()], fast_run()).await;
        let is_back = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let there = is_back.clone();
        hooks_say(&lab, move |command| {
            Ok(match command {
                "ls" => json!({"observed": true, "must_answer": true}),
                _ if there.load(std::sync::atomic::Ordering::SeqCst) => {
                    json!({"observed": true, "must_answer": true, "decision": "deny"})
                }
                _ => json!({"observed": false, "must_answer": false}),
            })
        });
        lab.turn("t1", false).await;
        lab.card(2).await;
        is_back.store(back, std::sync::atomic::Ordering::SeqCst);
        lab.pick(2, "Yes, with review").await;
        assert_eq!(lab.got(2).await, got);
        assert_eq!(lab.ends("t1").await, "completed");
    }
}

// Prevents: a request whose every yes holds for more than one call declined
// with no word on why, or allowed past the hook.
#[tokio::test]
async fn where_a_hook_watches_a_yes_for_more_than_once_is_refused_and_said() {
    let mut access = wants("network");
    access["options"] = json!([
        {"optionId": "turn", "name": "Yes, for this answer", "kind": "allow_always"},
        {"optionId": "session", "name": "Yes, for this conversation", "kind": "allow_always"},
        {"optionId": "no", "name": "No", "kind": "reject_once"},
    ]);
    let lab = lab(V1, vec![access], fast_run()).await;
    hooks_say(&lab, |_| Ok(json!({"observed": true, "must_answer": true})));
    lab.turn("t1", false).await;
    assert_eq!(lab.got(1).await, "no");
    assert_eq!(lab.ends("t1").await, "completed");
    let why = "It can only be allowed for more than this once";
    assert!(lab.transcript().contains(why), "{}", lab.transcript());
}

// Prevents: a Stop that waits for a hook, and the call it was for running.
#[tokio::test]
async fn a_stop_does_not_wait_for_a_hook() {
    let lab = lab(V1, vec![wants("ls")], fast_run()).await;
    hooks_say(&lab, |_| Err(support::HANG.into()));
    lab.turn("t1", false).await;
    let asked = || async { !lab.calls(REPORT).is_empty() };
    eventually("the hook is asked", asked).await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    let stopped = lab.s.host.invoke("acp-held::harness::cancel", stop);
    stopped.await.unwrap();
    assert_eq!(lab.got(1).await, Value::Null, "cancelled, no option");
    assert_eq!(lab.ends("t1").await, "cancelled");
}
