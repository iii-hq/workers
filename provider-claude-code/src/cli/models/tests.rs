use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;
use crate::cli::config::{HarnessFile, OwnModel};

const ALL: [&str; 5] = effort::LEVELS;

/// A row as Claude Code reports it.
fn said(value: &str, resolved: &str, name: &str, efforts: &[&str]) -> Value {
    json!({
        "value": value, "resolvedModel": resolved, "displayName": name,
        "description": format!("{name} 9.9 · For a test"),
        "supportsEffort": !efforts.is_empty(), "supportedEffortLevels": efforts,
    })
}

/// What 2.1.357 reports with a gateway, shortened.
fn reported() -> Vec<Value> {
    vec![
        said("default", "claude-opus-5-6", "Default (recommended)", &ALL),
        said("opus", "claude-opus-5-6", "Opus", &ALL),
        said("sonnet", "claude-sonnet-5-6[1m]", "Sonnet", &ALL),
        said(
            "claude-opus-5-6",
            "claude-opus-5-6",
            "Claude Opus 5.6",
            &ALL,
        ),
        said("claude-gw-large", "claude-gw-large", "GW Large", &ALL),
        said(
            "claude-opus-4-6",
            "claude-opus-4-6",
            "Claude Opus 4.6",
            &["low", "medium", "high", "max"],
        ),
        said(
            "claude-haiku-4-5-20251001",
            "claude-haiku-4-5-20251001",
            "Claude Haiku 4.5",
            &[],
        ),
    ]
}

/// From now on Claude Code has said `rows` for `config`.
pub(crate) fn answered(config: &Config, rows: &[Value]) {
    keep(&key(config), read(rows));
}

/// From now on it has also said what applies on some of them: the effort by
/// itself, and whether the model has Ultracode.
pub(crate) fn answered_with(config: &Config, rows: &[Value], applied: &[(&str, &str, bool)]) {
    let mut answer = read(rows).unwrap();
    for (id, effort, ultracode_available) in applied {
        let applied = ask::Applied {
            effort: Some(effort.to_string()),
            ultracode: false,
            ultracode_available: *ultracode_available,
        };
        answer.applied.insert(id.to_string(), applied);
    }
    keep(&key(config), Some(answer));
}

/// A config folder and a fake `claude` of its own.
struct Fake {
    dir: tempfile::TempDir,
    config: Config,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::from_file(&HarnessFile::default()).unwrap().unwrap();
        config.config_dir = dir.path().join("cfg");
        config.claude_bin = dir.path().join("claude");
        std::fs::create_dir(&config.config_dir).unwrap();
        Self { dir, config }
    }

    fn settings(&self, settings: &str) {
        std::fs::write(self.config.config_dir.join("settings.json"), settings).unwrap();
    }

    /// Runs `body` in the fake's folder. The executable is written once and
    /// only reads `claude.sh` (`catalog.rs` says why).
    fn claude(&self, body: &str) {
        let out = self.dir.path().display();
        let script = format!("cd '{out}'\necho run >> runs\n{body}\n");
        std::fs::write(self.dir.path().join("claude.sh"), script).unwrap();
        let bin = &self.config.claude_bin;
        if !bin.exists() {
            std::fs::write(bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
            std::fs::set_permissions(bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    /// Asks when it is due, and waits until `n` runs answered or gave up.
    async fn runs(&self, n: u64) {
        refresh(&self.config);
        let mut state = with_kept(&key(&self.config), |k| k.state.subscribe());
        tokio::time::timeout(Duration::from_secs(15), state.wait_for(|s| s.runs >= n))
            .await
            .expect("the run did not end")
            .unwrap();
    }

    /// The answer is old, and no run is in progress any more.
    async fn grows_old(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while with_kept(&key(&self.config), |k| k.pending) {
            assert!(Instant::now() < deadline, "the run goes on");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        with_kept(&key(&self.config), |k| k.next = None);
    }

    /// What the last answer has, or the fixed list without one.
    fn ids(&self) -> Vec<String> {
        kept(&self.config).map_or_else(fixed_ids, |answer| {
            answer.models.iter().map(|m| m.id.clone()).collect()
        })
    }
}

/// Reads the request, then answers with `models`. It does not say what
/// applies on them, like an older Claude Code.
fn answers(models: &[Value]) -> String {
    let answer = json!({ "type": "control_response", "response": {
        "subtype": "success", "request_id": "models", "response": { "models": models } } });
    let no = json!({ "type": "control_response", "response": {
        "subtype": "error", "request_id": "model-0", "error": "Unsupported control request subtype" } });
    format!(
        "read -r asked\necho \"$asked\" >> asked\nprintf '%s\\n' '{{\"type\":\"system\"}}' '{answer}'\nread -r more\necho '{no}'"
    )
}

fn ids(list: &Value) -> Vec<String> {
    js::array(list.get("models"))
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect()
}

fn fixed_ids() -> Vec<String> {
    catalog::fixed().into_iter().map(|m| m.id).collect()
}

#[test]
fn reported_rows_become_models_once_each_without_the_pointer() {
    let answer = read(&reported()).unwrap();
    let listed: Vec<(&str, &str, usize)> = answer
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.name.as_str(), m.efforts.len()))
        .collect();
    assert_eq!(
        listed,
        [
            ("claude-opus-5-6", "Opus 5.6", 5),
            ("claude-sonnet-5-6", "Sonnet 5.6", 5),
            ("claude-gw-large", "GW Large", 5),
            ("claude-opus-4-6", "Claude Opus 4.6", 4),
            ("claude-haiku-4-5-20251001", "Claude Haiku 4.5", 0),
        ]
    );
    assert_eq!(answer.default.as_deref(), Some("claude-opus-5-6"));
    assert_eq!(answer.aliases["sonnet"], "claude-sonnet-5-6");

    // A family's next model takes its name from the row's description, and
    // one the settings point elsewhere keeps the id that runs it.
    let answer = read(&[
        said("opus", "claude-opus-9-9", "Opus", &ALL),
        said("haiku", "acme/small[1m]", "acme/small[1m]", &ALL),
    ])
    .unwrap();
    assert_eq!(answer.models[0].name, "Opus 9.9");
    assert_eq!(answer.models[1].id, "acme/small[1m]");
    // Both windows of one model are one row, which starts at the first's.
    let row = |id: &str| said(id, id, "Opus 4.6", &ALL);
    let answer = read(&[row("claude-opus-4-6"), row("claude-opus-4-6[1m]")]).unwrap();
    assert_eq!(answer.models.len(), 1);
    assert!(!answer.models[0].starts_1m);
    // Without `resolvedModel` (an older Claude Code) the family's name runs it.
    let old = json!({ "value": "opus", "displayName": "Opus", "description": "Opus 4.9 · Old" });
    let answer = read(&[old]).unwrap();
    assert_eq!(
        (answer.models[0].id.as_str(), answer.models[0].name.as_str()),
        ("opus", "Opus 4.9")
    );
    assert!(read(&[]).is_none());
    assert!(read(&[json!({ "value": "default" }), json!("x")]).is_none());
}

/// Claude Code leaves out models it still runs. Nobody loses one they had,
/// except where the settings say which ones may run.
#[test]
fn the_fixed_ones_it_does_not_report_stay_after_the_reported() {
    let fake = Fake::new();
    let answer = read(&reported());
    let listed = ids(&rows(&fake.config, answer.as_ref()));
    assert_eq!(listed[..2], ["claude-opus-5-6", "claude-sonnet-5-6"]);
    assert_eq!(
        listed[5..],
        [
            "claude-haiku-5-5",
            "claude-fable-5-2",
            "claude-opus-5-5",
            "claude-sonnet-5-5"
        ]
    );
    let settings = json!({ "availableModels": ["opus", "sonnet"] });
    std::fs::write(
        fake.config.config_dir.join("settings.json"),
        settings.to_string(),
    )
    .unwrap();
    assert_eq!(ids(&rows(&fake.config, answer.as_ref())).len(), 5);
}

// Prevents: a new conversation on a model the settings do not let run.
#[test]
fn a_default_that_is_not_listed_gives_way_to_the_first_that_is() {
    let fake = Fake::new();
    let answer = Answer {
        models: vec![Listed {
            id: "claude-sonnet-5-6".into(),
            name: "Sonnet 5.6".into(),
            efforts: vec!["low".into()],
            ..Default::default()
        }],
        default: Some("claude-opus-5-6".into()),
        ..read(&reported()).unwrap()
    };
    for settings in [
        r#"{"availableModels":["sonnet"]}"#,
        r#"{"availableModels":["sonnet"],"model":"claude-opus-5-5"}"#,
    ] {
        fake.settings(settings);
        let list = rows(&fake.config, Some(&answer));
        assert_eq!(ids(&list), ["claude-sonnet-5-6"], "{settings}");
        let default = &list["providers"][0]["default_model"];
        assert_eq!(default, "claude-sonnet-5-6", "{settings}");
    }
}

#[test]
fn a_row_says_only_what_is_known_of_its_model() {
    let fake = Fake::new();
    let answer = read(&reported());
    let list = rows(&fake.config, answer.as_ref());
    let models = list["models"].as_array().unwrap();
    // Its options: `options/tests.rs`.
    let mut first = models[0].clone();
    let options = first.as_object_mut().unwrap().remove("option_descriptors");
    assert!(options.unwrap().is_array());
    assert_eq!(
        first,
        json!({
            "id": "claude-opus-5-6", "provider": "claude-code", "display_name": "Opus 5.6",
            "context_window": 1_000_000, "supports_thinking": true, "supports_thinking_off": false,
            "reasoning_efforts": [{ "effort": "low" }, { "effort": "medium" }, { "effort": "high" }, { "effort": "xhigh" }, { "effort": "max" }],
            "supports_vision": true,
        })
    );
    // A gateway's model: Claude Code says neither its window nor images.
    assert!(models[2].get("context_window").is_none());
    assert!(models[2].get("supports_vision").is_none());
    assert_eq!(models[3]["context_window"], 200_000);
    assert_eq!(models[4]["supports_thinking"], false);
    assert!(models[4].get("reasoning_efforts").is_none());
}

#[test]
fn the_default_model_and_effort_come_from_the_settings() {
    let fake = Fake::new();
    let answer = read(&reported());
    let provider = |answer: Option<&Answer>| rows(&fake.config, answer)["providers"][0].clone();
    assert_eq!(provider(None)["default_model"], "claude-opus-5-6");
    fake.settings(
        r#"{"model":"sonnet[1m]","modelSettings":{"claude-sonnet-5-6":{"effortLevel":"max"}}}"#,
    );
    for answer in [None, answer.as_ref()] {
        let provider = provider(answer);
        assert_eq!(provider["id"], "claude-code");
        assert_eq!(provider["display_name"], "Claude Code");
        assert_eq!(provider["default_model"], "claude-sonnet-5-6");
        assert_eq!(provider["default_thinking_level"], "max");
        assert!(provider["icon_svg"].as_str().unwrap().contains("<svg"));
    }
    // An effort the model does not have is no default.
    fake.settings(r#"{"model":"claude-opus-4-6","modelSettings":{"claude-opus-4-6":{"effortLevel":"xhigh"}}}"#);
    let provider = provider(answer.as_ref());
    assert_eq!(provider["default_model"], "claude-opus-4-6");
    assert!(provider.get("default_thinking_level").is_none());
}

#[test]
fn own_models_stand_beside_the_reported_ones_and_win() {
    let mut fake = Fake::new();
    let own = |id: &str, name: Option<&str>, efforts: Option<&[&str]>| OwnModel {
        id: id.into(),
        display_name: name.map(str::to_string),
        efforts: efforts.map(|e| e.iter().map(|e| e.to_string()).collect()),
    };
    fake.config.models = vec![
        own("claude-gw-large", Some("My Large"), None),
        own("claude-opus-4-6", None, Some(&["high"])),
        own("acme/own", None, None),
    ];
    answered(&fake.config, &reported());
    let list = rows(&fake.config, kept(&fake.config).as_deref());
    // In the reported one's place, once, with what it leaves out as reported.
    assert_eq!(
        ids(&list)[2..5],
        [
            "claude-gw-large",
            "claude-opus-4-6",
            "claude-haiku-4-5-20251001"
        ]
    );
    assert_eq!(ids(&list).last().unwrap(), "acme/own");
    let models = list["models"].as_array().unwrap();
    assert_eq!(models[2]["display_name"], "My Large");
    assert_eq!(models[2]["reasoning_efforts"].as_array().unwrap().len(), 5);
    assert_eq!(models[3]["display_name"], "Claude Opus 4.6");
    assert_eq!(
        models[3]["reasoning_efforts"],
        json!([{ "effort": "high" }])
    );
    assert_eq!(models.last().unwrap()["display_name"], "acme/own");
    assert_eq!(name(&fake.config, "claude-gw-large"), "My Large");
    // Beside the fixed list too.
    assert_eq!(ids(&rows(&fake.config, None)).len(), fixed_ids().len() + 3);
}

#[test]
fn a_name_becomes_the_id_that_runs_it() {
    let fake = Fake::new();
    let id = |name: &str| id_for(&fake.config, name);
    assert_eq!(id("opus").as_deref(), Some("claude-opus-5-6"));
    answered(
        &fake.config,
        &[
            said("opus", "claude-opus-9-9", "Opus", &ALL),
            said("acme/large[1m]", "acme/large[1m]", "Large", &ALL),
        ],
    );
    for (name, expected) in [
        ("opus", Some("claude-opus-9-9")),
        ("opus[1m]", Some("claude-opus-9-9")),
        ("claude-opus-5-6[1m]", Some("claude-opus-5-6")),
        // The window is asked for by name where the model has another.
        ("acme/large[1m]", Some("acme/large[1m]")),
        ("claude-opus-4-6[1m]", Some("claude-opus-4-6[1m]")),
        ("not-listed", Some("not-listed")),
        (" ", None),
        ("[1m]", None),
    ] {
        assert_eq!(id(name).as_deref(), expected, "{name:?}");
    }
}

#[tokio::test]
async fn claude_code_is_asked_once_and_the_answer_served_until_it_is_old() {
    let fake = Fake::new();
    fake.claude(&format!(
        "echo \"$*\" >> args\n{}\ncat > /dev/null",
        answers(&reported())
    ));
    fake.runs(1).await;
    assert_eq!(ids(&model_list(&fake.config).await).len(), 5 + 4);
    let asked: Value = serde_json::from_str(fake.read("asked").trim()).unwrap();
    assert_eq!(asked["type"], "control_request");
    assert_eq!(asked["request"], json!({ "subtype": "initialize" }));
    let args = fake.read("args");
    for part in [
        "--input-format stream-json",
        "--no-session-persistence",
        "\"disableAllHooks\":true",
        "--strict-mcp-config",
    ] {
        assert!(args.contains(part), "{part}: {args}");
    }
    model_list(&fake.config).await;
    assert_eq!(fake.read("runs").lines().count(), 1);

    // Old, the last one is served while the next comes, asked for once.
    fake.grows_old().await;
    fake.claude(&format!("{}\ncat > /dev/null", answers(&reported()[..2])));
    let (a, b) = tokio::join!(model_list(&fake.config), model_list(&fake.config));
    assert_eq!((ids(&a).len(), ids(&b).len()), (5 + 4, 5 + 4));
    fake.runs(2).await;
    assert_eq!(fake.ids(), ["claude-opus-5-6"]);
    assert_eq!(fake.read("runs").lines().count(), 2);

    // A run that fails keeps it, and is not repeated at once.
    fake.grows_old().await;
    fake.claude("echo broken");
    fake.runs(3).await;
    assert_eq!(fake.ids(), ["claude-opus-5-6"]);
    model_list(&fake.config).await;
    assert_eq!(fake.read("runs").lines().count(), 3);
}

#[tokio::test]
async fn without_an_answer_the_fixed_list_is_served() {
    // No `claude` at all.
    let fake = Fake::new();
    assert_eq!(ids(&model_list(&fake.config).await), fixed_ids());
    let none = json!({ "type": "control_response", "response": {
        "subtype": "error", "request_id": "models", "error": "Unsupported control request subtype" } });
    let other = json!({ "type": "control_response", "response": {
        "request_id": "another", "response": { "models": reported() } } });
    for body in [
        "echo 'unknown option --input-format' >&2; exit 1".to_string(),
        "echo garbage".to_string(),
        format!("echo '{none}'"),
        format!("echo '{other}'"),
        answers(&[]),
    ] {
        let fake = Fake::new();
        fake.claude(&body);
        fake.runs(1).await;
        assert!(kept(&fake.config).is_none(), "{body}");
        assert_eq!(fake.ids(), fixed_ids(), "{body}");
    }
}

/// The same run says what each model starts at, and an answer about another
/// model (this one may not run here) counts for none.
#[tokio::test]
async fn the_run_says_what_each_model_starts_at() {
    let fake = Fake::new();
    let rows = [
        said("opus", "claude-opus-5-6", "Opus", &ALL),
        said("claude-gw-large", "claude-gw-large", "GW Large", &ALL),
    ];
    let answer = json!({ "type": "control_response", "response": {
        "subtype": "success", "request_id": "models", "response": { "models": rows } } });
    let head = r#"{"type":"control_response","response":{"subtype":"success","request_id":""#;
    fake.claude(&format!(
        r#"read -r asked
printf '%s\n' '{answer}'
while read -r asked; do
  echo "$asked" >> asked
  id=$(echo "$asked" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
  case "$asked" in
    *apply_flag_settings*)
      model=$(echo "$asked" | sed 's/.*"model":"\([^"]*\)".*/\1/')
      case "$model" in claude-gw-*) model=claude-opus-5-6;; esac
      echo '{head}'$id'","response":null}}}}' ;;
    *)
      echo '{head}'$id'","response":{{"applied":{{"model":"'$model'","effort":"medium","ultracode":false,"ultracodeAvailable":true}}}}}}}}' ;;
  esac
done"#
    ));
    fake.runs(1).await;
    let answer = kept(&fake.config).unwrap();
    let opus = &answer.applied["claude-opus-5-6"];
    assert_eq!(opus.effort.as_deref(), Some("medium"));
    assert!(opus.ultracode_available && !opus.ultracode);
    assert!(!answer.applied.contains_key("claude-gw-large"));
    // The ones it did not report are asked about too.
    assert!(answer.applied.contains_key("claude-opus-5-5"));
    let asked = fake.read("asked");
    let first: Value = serde_json::from_str(asked.lines().next().unwrap()).unwrap();
    assert_eq!(
        first["request"],
        json!({ "subtype": "apply_flag_settings", "settings": { "model": "claude-opus-5-6" } })
    );
}

// Prevents: a picker that waits for a `claude` that hangs.
#[tokio::test]
async fn a_slow_claude_holds_nobody_up() {
    let fake = Fake::new();
    fake.claude("exec sleep 30");
    let started = Instant::now();
    assert_eq!(ids(&model_list(&fake.config).await), fixed_ids());
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    // The next ones, while it still hangs, do not wait at all.
    let started = Instant::now();
    model_list(&fake.config).await;
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(fake.read("runs").lines().count(), 1);
}

#[tokio::test]
async fn a_run_that_takes_too_long_is_given_up() {
    let fake = Fake::new();
    fake.claude("exec sleep 30");
    let started = Instant::now();
    let limit = Duration::from_millis(300);
    let asked = ask::ask(
        &fake.config.claude_bin,
        &clean_env(&fake.config),
        None,
        limit,
    )
    .await;
    assert!(asked.is_none());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

// Prevents: a gateway's models that never show, because the run ended before
// Claude Code had asked the gateway for them.
#[tokio::test]
async fn a_run_outlives_its_answer_while_a_gateway_is_asked() {
    let fake = Fake::new();
    fake.settings(
        r#"{"env":{"CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY":"1","ANTHROPIC_BASE_URL":"http://127.0.0.1:8931/x","CLAUDE_CODE_GATEWAY_MODEL_DISCOVERY_TIMEOUT_MS":"1500"}}"#,
    );
    // The cache is written a while after the answer, unless the input closes
    // before, as when the run is ended.
    fake.claude(&format!(
        "echo \"$NO_PROXY $no_proxy $HTTPS_PROXY\" >> proxy\necho \"$*\" >> args\nif [ -e cache ]; then\n{}\nelse\n{}\nfi\n(sleep 0.3; touch cache) > /dev/null 2>&1 &\ncat > /dev/null\nkill $! 2> /dev/null",
        answers(&reported()),
        answers(&reported()[..2]),
    ));
    fake.runs(1).await;
    assert_eq!(fake.ids(), ["claude-opus-5-6"]);
    // The second run, right after it, lists what the first one found.
    fake.runs(2).await;
    assert!(
        fake.ids().contains(&"claude-gw-large".to_string()),
        "{:?}",
        fake.ids()
    );
    // Only the gateway is reached, whatever the person's settings say.
    let proxy = fake.read("proxy");
    assert_eq!(
        proxy.lines().next(),
        Some("127.0.0.1:8931 127.0.0.1:8931 http://127.0.0.1:9")
    );
    assert!(fake.read("args").contains(r#""NO_PROXY":"127.0.0.1:8931""#));
}

#[test]
fn a_gateway_is_asked_only_when_discovery_is_on() {
    let gateway = |settings: &str, env: &[(&str, &str)]| {
        let env: Vec<_> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        ask::gateway(&serde_json::from_str(settings).unwrap(), &env)
            .map(|g| (g.address, g.takes.as_millis()))
    };
    const ON: (&str, &str) = ("CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY", "true");
    let url = |url| ("ANTHROPIC_BASE_URL", url);
    let at = |address: &str, ms| Some((address.to_string(), ms));
    assert_eq!(
        gateway("{}", &[ON, url("https://gw.example/v1")]),
        at("gw.example", 3_000)
    );
    assert_eq!(
        gateway("{}", &[ON, url("http://user:secret@gw.example:8080")]),
        at("gw.example:8080", 3_000)
    );
    // The settings win over the environment.
    let settings = r#"{"env":{"ANTHROPIC_BASE_URL":"https://own.example","CLAUDE_CODE_GATEWAY_MODEL_DISCOVERY_TIMEOUT_MS":900000}}"#;
    assert_eq!(
        gateway(settings, &[ON, url("https://gw.example")]),
        at("own.example", 30_000)
    );
    assert_eq!(gateway("{}", &[url("https://gw.example")]), None);
    assert_eq!(gateway("{}", &[ON]), None);
    assert_eq!(gateway("{}", &[ON, url("not a url")]), None);
    assert_eq!(gateway("{}", &[ON, url("https://api.anthropic.com")]), None);
    for off in ["", "0", "False"] {
        assert_eq!(
            gateway("{}", &[(ON.0, off), url("https://gw.example")]),
            None,
            "{off:?}"
        );
    }
}

#[test]
fn asking_can_run_on_any_thread() {
    fn send<T: Send>(_: &T) {}
    let config = Config::from_file(&HarnessFile::default()).unwrap().unwrap();
    send(&model_list(&config));
    send(&ask::ask(Path::new("/nonexistent"), &[], None, LIMIT));
}
