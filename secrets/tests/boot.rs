//! The real `secrets` binary against a fake engine: boot (configuration
//! entry, catalog, `secrets::on-changed`), the set → list → resolve flow with
//! engine-stamped callers, detect/import, the observer of
//! `secrets::on-changed` matched in-process, and a clean SIGTERM/SIGINT
//! shutdown. No value may appear anywhere except the one authorized
//! `secrets::resolve` result.
mod support;

use std::collections::BTreeSet;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;

const VALUE: &str = "sk-ant-api03-boot-test-value-9f2c";
const DOTENV_VALUE: &str = "sk-proj-from-dotenv-123456";
const CONSOLE: &str = "11111111-1111-1111-1111-111111111111";
const ROUTER: &str = "22222222-2222-2222-2222-222222222222";
const INTRUDER: &str = "33333333-3333-3333-3333-333333333333";
const FOREIGN_ROUTER: &str = "44444444-4444-4444-4444-444444444444";
/// Saved for one use; it must show up nowhere.
const ONCE_VALUE: &str = "made-up-one-use-value-7731";
const ONCE_ID: &str = "boot-request-0001";
/// A request in `once.json` whose time ran out while the worker was off.
const EXPIRED_ID: &str = "boot-request-0000";
/// What the test puts in `manager.token`, as an earlier start left it.
const TOKEN: &str = "boot-test-manager-token-0123456789";

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A call whose engine names `caller`. The payload carries another worker's
/// id, which must decide nothing.
fn invocation(step: u32, function_id: &str, mut data: Value, caller: &str) -> Value {
    let sent = if caller == ROUTER { INTRUDER } else { ROUTER };
    data["_caller_worker_id"] = json!(sent);
    json!({
        "type": "invokefunction",
        "invocation_id": format!("00000000-0000-0000-0000-{step:012}"),
        "function_id": function_id,
        "data": data,
        "caller": {"worker_id": caller},
    })
}

/// The scripted conversation: each step is sent once the previous result
/// arrives.
fn steps() -> Vec<Value> {
    vec![
        invocation(
            1,
            "secrets::set",
            json!({"name":"ANTHROPIC_API_KEY","value":VALUE,"consumers":["llm-router"],"description":"Anthropic","manager_token":TOKEN}),
            CONSOLE,
        ),
        invocation(2, "secrets::list", json!({}), CONSOLE),
        // Only a one-use value looks at `for`.
        invocation(
            3,
            "secrets::resolve",
            json!({"ref":"secret://ANTHROPIC_API_KEY","for":{"command":"npm"}}),
            ROUTER,
        ),
        invocation(
            4,
            "secrets::resolve",
            json!({"ref":"ANTHROPIC_API_KEY"}),
            INTRUDER,
        ),
        invocation(
            5,
            "secrets::resolve",
            json!({"ref":"secret://ANTHROPIC_API_KEY"}),
            FOREIGN_ROUTER,
        ),
        invocation(6, "secrets::resolve", json!({"ref":"not a ref"}), ROUTER),
        invocation(
            7,
            "secrets::detect",
            json!({"names":["OPENAI_API_KEY","ANTHROPIC_API_KEY"]}),
            CONSOLE,
        ),
        invocation(
            8,
            "secrets::import",
            json!({"name":"OPENAI_API_KEY","source":"dotenv","consumers":["llm-router"],"manager_token":TOKEN}),
            CONSOLE,
        ),
        invocation(9, "secrets::get", json!({"name":"OPENAI_API_KEY"}), CONSOLE),
        invocation(10, "secrets::status", json!({}), CONSOLE),
        invocation(
            11,
            "secrets::compare-and-set",
            json!({
                "name":"OPENAI_API_KEY", "expected":DOTENV_VALUE, "value":"rotated-openai-secret"
            }),
            ROUTER,
        ),
        invocation(
            12,
            "secrets::compare-and-set",
            json!({
                "name":"OPENAI_API_KEY", "expected":null, "value":"wrong-session"
            }),
            ROUTER,
        ),
        invocation(
            13,
            "secrets::compare-and-set",
            json!({
                "name":"OPENAI_API_KEY", "expected":null, "value":"intruder-session"
            }),
            FOREIGN_ROUTER,
        ),
        // Made by an observer: the router only hosts the call.
        with(
            invocation(
                14,
                "secrets::resolve",
                json!({"ref":"secret://ANTHROPIC_API_KEY"}),
                ROUTER,
            ),
            "activation",
            json!({"observer_id":"o-1","activation_id":"a-1"}),
        ),
        // The engine names no caller.
        with(
            invocation(
                15,
                "secrets::resolve",
                json!({"ref":"secret://ANTHROPIC_API_KEY"}),
                CONSOLE,
            ),
            "caller",
            Value::Null,
        ),
        // The console's name is no proof without the token.
        invocation(
            16,
            "secrets::access",
            json!({"name":"ANTHROPIC_API_KEY","consumers":["harness"]}),
            CONSOLE,
        ),
        invocation(
            17,
            "secrets::once::status",
            json!({"request_id":EXPIRED_ID}),
            CONSOLE,
        ),
        invocation(
            18,
            "secrets::once::set",
            json!({"request_id":ONCE_ID,"reader":"llm-router","fields":[{"name":"token","value":ONCE_VALUE}]}),
            CONSOLE,
        ),
        invocation(
            19,
            "secrets::once::set",
            json!({"request_id":ONCE_ID,"reader":"llm-router","fields":[{"name":"token","value":ONCE_VALUE}],"manager_token":TOKEN}),
            CONSOLE,
        ),
        invocation(
            20,
            "secrets::once::status",
            json!({"request_id":ONCE_ID}),
            INTRUDER,
        ),
    ]
}

fn with(mut frame: Value, field: &str, value: Value) -> Value {
    frame[field] = value;
    frame
}

fn reply(frame: &Value, result: Value) -> Value {
    json!({
        "type": "invocationresult",
        "invocation_id": frame["invocation_id"],
        "function_id": frame["function_id"],
        "result": result,
    })
}

#[tokio::test]
async fn boot_serves_the_contract_and_stops_on_sigterm() {
    check(Some("-TERM")).await;
}

#[cfg(unix)]
#[tokio::test]
async fn sigint_also_stops_cleanly() {
    check(Some("-INT")).await;
}

async fn check(signal: Option<&str>) {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(".env"),
        format!("# provider keys\nexport OPENAI_API_KEY=\"{DOTENV_VALUE}\"\n"),
    )
    .unwrap();
    let once_file = project.join("data/secrets/once.json");
    std::fs::create_dir_all(once_file.parent().unwrap()).unwrap();
    let left = json!({"version":1,"requests":{EXPIRED_ID:{
        "reader":"llm-router","expires_at":chrono::Utc::now().timestamp_millis() - 1,
        "fields":{"token":{
            "id":"once.0123456789abcdef0123456789abcdef",
            "sealed":{"nonce":"AAAA","ciphertext":"b2xkLXNlYWxlZC12YWx1ZQ=="}
        }}
    }}});
    std::fs::write(&once_file, left.to_string()).unwrap();
    let xdg = root.path().join("xdg");
    let token_file = xdg.join("iii/secrets/manager.token");
    std::fs::create_dir_all(token_file.parent().unwrap()).unwrap();
    std::fs::write(&token_file, TOKEN).unwrap();

    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let mut script = steps().into_iter();
    let engine = support::fake_engine(move |frame| {
        tx.send(frame.clone()).unwrap();
        let mut replies = Vec::new();
        match frame["type"].as_str().unwrap_or_default() {
            "invokefunction" if frame["invocation_id"].is_string() => {
                let result = match frame["function_id"].as_str().unwrap() {
                    "configuration::ensure" => {
                        json!({"action":"seeded","entry":{"id":frame["data"]["id"],"value":frame["data"]["initial_value"]}})
                    }
                    "configuration::get" => json!({"value":{"data_dir":"data/secrets","key_file":null}}),
                    "engine::workers::list" => json!({"workers":[
                        {"id":CONSOLE,"name":"ade","namespace":"default"},
                        {"id":ROUTER,"name":"llm-router","namespace":"default"},
                        {"id":INTRUDER,"name":"harness","namespace":"default"},
                        {"id":FOREIGN_ROUTER,"name":"llm-router","namespace":"someone-else"}
                    ]}),
                    _ => json!({}),
                };
                replies.push(reply(&frame, result));
            }
            // Registered last (bind_reload): the catalog is complete. Ack
            // secrets::on-changed with one observer of ANTHROPIC_API_KEY and
            // local dispatch, so the worker matches its own calls.
            "registerfunction" if frame["id"] == "secrets::on-config-change" => {
                replies.push(json!({
                    "type":"functionregistered","id":"secrets::on-changed","namespace":"default",
                    "revision":1,"local_dispatch":true,
                    "observers":[{
                        "id":"sub-1","args":{},
                        "filters":{"input.ref":{"$eq":"secret://ANTHROPIC_API_KEY"}},
                        "target":"subscriber::on-secret",
                        "capture":["input","output","caller"],"on":"success"
                    }]
                }));
            }
            "observerack" if frame["id"] == "sub-1" => {
                replies.extend(script.next());
            }
            "invocationresult" => replies.extend(script.next()),
            _ => {}
        }
        replies
    })
    .await;

    let mut child = Command::new(env!("CARGO_BIN_EXE_secrets"))
        .env("III_URL", &engine.url)
        .env("III_COMPOSE_DIR", &project)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("HOME", root.path().join("home"))
        .env("RUST_LOG", "debug")
        .env("OTEL_ENABLED", "false")
        .env_remove("III_SECRETS_KEY")
        .env_remove("III_SECRETS_MANAGER_TOKEN")
        .env_remove("III_CONFIG_NAME")
        .env_remove("SHELL")
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let logs = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        let _ = stderr.read_to_string(&mut text);
        text
    });
    let mut worker = Worker(child);

    let mut frames = Vec::new();
    let mut results = std::collections::BTreeMap::new();
    let mut delivered = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while results.len() < steps().len() || delivered.is_empty() {
            let frame = rx.recv().await.expect("engine connection stays open");
            if frame["type"] == "invocationresult" {
                let step: u32 = frame["invocation_id"].as_str().unwrap()[24..]
                    .parse()
                    .unwrap();
                results.insert(step, frame.clone());
            }
            if frame["type"] == "invocationsobserved" {
                for item in frame["items"].as_array().into_iter().flatten() {
                    if item["function_id"] == "secrets::on-changed"
                        && item["matched"]
                            .as_array()
                            .is_some_and(|m| m.contains(&json!("sub-1")))
                    {
                        delivered.push(item.clone());
                    }
                }
            }
            frames.push(frame);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("scripted conversation finished; frames so far: {frames:#?}"));

    // Catalog, reload sink and secrets::on-changed all expose typed schemas.
    let functions: BTreeSet<&str> = frames
        .iter()
        .filter(|f| f["type"] == "registerfunction")
        .filter_map(|f| f["id"].as_str())
        .collect();
    let mut expected: BTreeSet<&str> = secrets::api::ids::ALL_FUNCTIONS.into_iter().collect();
    expected.insert("secrets::on-config-change");
    expected.insert("secrets::on-changed");
    expected.insert("secrets::once::on-handed-out");
    assert_eq!(functions, expected);
    let registration = |id: &str| {
        frames
            .iter()
            .find(|f| f["type"] == "registerfunction" && f["id"] == id)
            .unwrap_or_else(|| panic!("{id} registered"))
    };
    // Registry publication rejects the permissive "unknown" schema.
    let typed = |schema: &Value| {
        [
            "type",
            "properties",
            "$ref",
            "allOf",
            "anyOf",
            "oneOf",
            "enum",
            "items",
            "const",
        ]
        .iter()
        .any(|key| schema.get(key).is_some())
    };
    for frame in frames.iter().filter(|f| f["type"] == "registerfunction") {
        for field in ["request_format", "response_format"] {
            assert!(
                typed(&frame[field]),
                "{} {field}: {}",
                frame["id"],
                frame[field]
            );
        }
    }
    // secrets::on-changed: private, takes no args, returns the change event.
    let on_changed = registration("secrets::on-changed");
    assert_eq!(on_changed["private"], true);
    assert!(on_changed.get("args_format").is_none());
    assert!(on_changed["response_format"]["properties"]["action"].is_object());
    assert!(on_changed["request_format"]["properties"]["ref"].is_object());
    let handed_out = registration("secrets::once::on-handed-out");
    assert_eq!(handed_out["private"], true);
    for id in ["secrets::once::on-handed-out", "secrets::once::handed-out"] {
        assert_eq!(registration(id)["metadata"]["trace_hidden"], true, "{id}");
    }
    assert!(handed_out["response_format"]["properties"]["worker"].is_object());
    // Every secrets::* function refuses observers: an observer gets the
    // input, and a key can be pasted into any field, not only `value`.
    for id in secrets::api::ids::ALL_FUNCTIONS {
        assert_eq!(registration(id)["observable"], false, "{id}");
    }
    let references = registration("secrets::backend-references");
    assert_eq!(references["metadata"]["internal"], true);
    assert!(
        references["request_format"]["properties"]
            .get("_caller_worker_id")
            .is_none()
    );
    let set_schema = registration("secrets::set");
    assert!(set_schema["request_format"]["properties"]["value"].is_object());
    assert!(
        set_schema["response_format"]["properties"]
            .get("value")
            .is_none()
    );
    let ensure = frames
        .iter()
        .find(|f| f["function_id"] == "configuration::ensure")
        .expect("configuration entry registered");
    assert_eq!(ensure["data"]["id"], "secrets");
    assert_eq!(
        ensure["data"]["initial_value"],
        json!({"data_dir":"data/secrets","key_file":null,"env_file":".env"})
    );

    let result = |step: u32| results[&step]["result"].clone();
    let error = |step: u32| results[&step]["error"].clone();

    let set = result(1);
    assert_eq!(set["ref"], "secret://ANTHROPIC_API_KEY");
    assert_eq!(set["hint"], "sk-ant…9f2c");
    assert_eq!(set["consumers"], json!(["llm-router"]));
    assert!(set.get("value").is_none());
    let listed = result(2);
    assert_eq!(listed["secrets"].as_array().unwrap().len(), 1);
    assert!(!listed.to_string().contains("boot-test-value"));

    assert_eq!(result(3), json!({"name":"ANTHROPIC_API_KEY","value":VALUE}));
    assert_eq!(error(4)["code"], "SECRET_FORBIDDEN", "{}", results[&4]);
    assert_eq!(
        error(5)["code"],
        "SECRET_FORBIDDEN",
        "another namespace's router is not ours"
    );
    assert_eq!(error(6)["code"], "INVALID_REFERENCE");
    assert_eq!(error(14)["code"], "SECRET_FORBIDDEN", "{}", results[&14]);
    assert_eq!(error(15)["code"], "SECRET_FORBIDDEN", "{}", results[&15]);

    let detected = result(7);
    let openai = &detected["results"][0];
    assert_eq!(openai["name"], "OPENAI_API_KEY");
    assert_eq!(openai["stored"], false);
    assert_eq!(openai["sources"][0]["kind"], "dotenv");
    assert_eq!(openai["sources"][0]["hint"], "sk-pro…3456");
    assert_eq!(
        openai["sources"][0]["location"],
        project.join(".env").display().to_string()
    );
    let anthropic = &detected["results"][1];
    assert_eq!(anthropic["stored"], true);
    assert_eq!(anthropic["stored_hint"], "sk-ant…9f2c");
    assert_eq!(anthropic["sources"], json!([]));

    let imported = result(8);
    assert_eq!(imported["name"], "OPENAI_API_KEY");
    assert_eq!(imported["hint"], "sk-pro…3456");
    assert_eq!(result(9)["name"], "OPENAI_API_KEY");

    let status = result(10);
    let vault_path = project.join("data/secrets/vault.json");
    assert_eq!(status["vault_path"], vault_path.display().to_string());
    assert_eq!(status["key_source"], "file");
    assert_eq!(status["count"], 2);
    assert_eq!(status["version"], 1);
    assert_eq!(result(11), json!({"swapped":true}));
    assert_eq!(result(12), json!({"swapped":false}));
    assert_eq!(error(13)["code"], "SECRET_FORBIDDEN");
    assert_eq!(error(16)["code"], "SECRET_FORBIDDEN");
    assert_eq!(
        status["manager"],
        json!({"token_source":"file","token_file":token_file.display().to_string()})
    );
    // Erased at the start, still known as expired.
    assert_eq!(result(17)["state"], "expired");
    let once = std::fs::read_to_string(&once_file).unwrap();
    assert!(!once.contains("b2xkLXNlYWxlZC12YWx1ZQ=="), "{once}");
    // Saved with the token alone, and then only the reference is shown.
    assert_eq!(error(18)["code"], "SECRET_FORBIDDEN");
    let saved = result(19);
    assert!(
        saved["refs"]["token"]
            .as_str()
            .unwrap()
            .starts_with("secret://once."),
        "{saved}"
    );
    assert_eq!(
        result(20),
        json!({"state":"saved","refs":saved["refs"],"expires_at":saved["expires_at"]})
    );
    assert!(!once.contains(ONCE_VALUE));
    assert!(!frames.iter().any(|f| f.to_string().contains(ONCE_VALUE)));
    // Nothing the worker says carries the token.
    assert!(!frames.iter().any(|f| f.to_string().contains(TOKEN)));
    // Nor a value's fingerprint: not in a reply, the event or a schema. Quoted,
    // as a field is: the paths in the replies may have the word in them.
    assert!(
        !frames
            .iter()
            .any(|f| f.to_string().contains("\"fingerprint\""))
    );
    let key_path = std::path::PathBuf::from(status["key_path"].as_str().unwrap());
    assert!(
        key_path.starts_with(xdg.join("iii/secrets")),
        "{key_path:?}"
    );
    // The key's health: the file in use, no reason, no fix.
    assert_eq!(
        status["key"],
        json!({"ok": true, "key_file": status["key_path"], "env_var": "III_SECRETS_KEY"})
    );

    // The observer filtered on secret://ANTHROPIC_API_KEY: one creation, no
    // value. The handler returns the event it is called with, so the report
    // carries it once.
    assert_eq!(delivered.len(), 1, "{delivered:?}");
    let event = &delivered[0]["input"];
    assert_eq!(delivered[0]["output_is_input"], true);
    assert_eq!(event["name"], "ANTHROPIC_API_KEY");
    assert_eq!(event["action"], "created");

    // The only frame carrying a value is the authorized resolve result.
    let carrying: Vec<&Value> = frames
        .iter()
        .filter(|f| {
            let text = f.to_string();
            text.contains(VALUE) || text.contains(DOTENV_VALUE)
        })
        .collect();
    assert_eq!(carrying, vec![&results[&3]]);

    let vault = std::fs::read_to_string(&vault_path).unwrap();
    assert!(!vault.contains(VALUE) && !vault.contains(DOTENV_VALUE));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&vault_path), 0o600);
        assert_eq!(mode(vault_path.parent().unwrap()), 0o700);
        assert_eq!(mode(&key_path), 0o600);
        // Written readable by others above; the worker narrows it.
        assert_eq!(mode(&token_file), 0o600);
        assert_eq!(mode(key_path.parent().unwrap()), 0o700);
    }

    #[cfg(unix)]
    if let Some(signal) = signal {
        let status = Command::new("kill")
            .arg(signal)
            .arg(worker.0.id().to_string())
            .status()
            .unwrap();
        assert!(status.success());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let exit = loop {
            if let Some(exit) = worker.0.try_wait().unwrap() {
                break exit;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "worker exits after {signal}"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(exit.success(), "{exit:?}");
    }
    #[cfg(not(unix))]
    let _ = signal;
    let _ = worker.0.kill();
    let _ = worker.0.wait();
    let logs = logs.join().unwrap();
    assert!(logs.contains("secrets ready"), "{logs}");
    assert!(
        !logs.contains(VALUE) && !logs.contains(DOTENV_VALUE) && !logs.contains(ONCE_VALUE),
        "{logs}"
    );
}
