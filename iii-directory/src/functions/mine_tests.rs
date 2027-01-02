use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;

use super::*;

/// Workers that answer by function id and, for settings, by entry.
#[derive(Default)]
struct Workers {
    answers: HashMap<String, Result<Value, &'static str>>,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl Ask for Workers {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str> {
        let key = match payload["id"].as_str() {
            Some(entry) => format!("{function_id} {entry}"),
            None => function_id.to_string(),
        };
        self.asked.lock().unwrap().push(key.clone());
        let answer = self.answers.get(&key).cloned();
        answer.unwrap_or(Err("not_installed"))
    }
}

fn workers(answers: &[(&str, Value)]) -> Workers {
    let answers = answers.iter().cloned();
    Workers {
        answers: answers.map(|(key, v)| (key.to_string(), Ok(v))).collect(),
        asked: Mutex::default(),
    }
}

/// `configuration::list` as it answers under Compose, where an entry's name has
/// the namespace in front.
fn entries(of: &[(&str, Value)]) -> (&'static str, Value) {
    let entry = |(worker, schema): &(&str, Value)| json!({ "id": format!("default-{worker}"), "metadata": { "ui_form": worker }, "schema": schema });
    let all: Vec<_> = of.iter().map(entry).collect();
    ("configuration::list", json!({ "configurations": all }))
}

/// Folders of a project and of the person, with one skill and one agent each.
fn folders(home: &Path) -> SkillsConfig {
    let at = |name: &str| home.join(name).to_string_lossy().into_owned();
    for (place, whose) in [("project", "theirs"), ("home", "mine")] {
        let skill = home.join(place).join("skills").join(whose);
        fs::create_dir_all(&skill).unwrap();
        fs::write(skill.join("SKILL.md"), "# text of a skill").unwrap();
        let agents = home.join(place).join("agents");
        fs::create_dir_all(&agents).unwrap();
        let text = format!("---\nname: {whose}\ndescription: text of an agent\n---\nbody");
        fs::write(agents.join(format!("{whose}.md")), text).unwrap();
    }
    SkillsConfig {
        agents_folder: at("project/agents"),
        global_agents_folder: at("home/agents"),
        agents_skills_folder: at("project/skills"),
        global_agents_skills_folder: at("home/skills"),
        ..SkillsConfig::default()
    }
}

fn names(out: &MineListOutput, kind: Kind) -> Vec<&str> {
    let of_kind = out.items.iter().filter(|item| item.kind == kind);
    of_kind.map(|item| item.name.as_str()).collect()
}

#[tokio::test]
async fn names_what_is_the_persons_and_nothing_of_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let workers = workers(&[
        (
            "memory::bank::list",
            json!({ "default_bank": "main", "banks": [
                { "name": "main", "memories": 214 }, { "name": "shop-1a2b3c", "memories": 9 }] }),
        ),
        (
            "memory::rule::list",
            json!({ "rules": [
                { "name": "tone", "content": "CONTENT", "updated_at": 5 },
                { "name": "learned", "content": "CONTENT", "updated_at": 6 }] }),
        ),
        (
            "secrets::list",
            json!({ "secrets": [
                { "name": "GH_TOKEN", "ref": "secret://GH_TOKEN", "hint": "CONTENT", "fingerprint": "CONTENT" },
                { "name": "HOME_ONLY", "ref": "env://HOME_ONLY", "hint": "" },
                { "name": "session-key", "ref": "secret://session-key", "created_by": "identity" }] }),
        ),
        entries(&[("harness", Value::Null)]),
        (
            "configuration::get default-harness",
            json!({ "value": { "co_author": true, "api_key": "CONTENT",
                "chat": { "default_model": { "model": "anthropic::claude" } } } }),
        ),
    ]);
    let out = list(&workers, &folders(dir.path())).await;

    assert_eq!(names(&out, Kind::Instruction), ["tone"]);
    assert_eq!(names(&out, Kind::LearnedInstructions), ["learned"]);
    assert_eq!(names(&out, Kind::Skill), ["mine"]);
    assert_eq!(names(&out, Kind::Agent), ["mine"]);
    assert_eq!(names(&out, Kind::Secret), ["GH_TOKEN"]);
    let settings = ["co_author", "chat.default_model.model"];
    assert_eq!(names(&out, Kind::Setting), settings);
    let memories = out.items.iter().find(|item| item.kind == Kind::Memories);
    assert_eq!(memories.unwrap().count, Some(214));
    assert_eq!(out.unread, []);

    // Prevents: a list of names that also gives away what is behind them.
    let said = serde_json::to_string(&out).unwrap();
    for text in ["CONTENT", "text of", "anthropic", "shop-1a2b3c"] {
        assert!(!said.contains(text), "{text} in {said}");
    }
}

// Prevents: "you have no memories" where the worker only did not answer.
#[tokio::test]
async fn a_worker_that_does_not_answer_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let mut workers = workers(&[entries(&[("browser", Value::Null)])]);
    let failing = ["memory::bank::list", "configuration::get default-browser"];
    for key in failing {
        workers.answers.insert(key.into(), Err("failed"));
    }
    let out = list(&workers, &folders(dir.path())).await;
    let unread: Vec<_> = out
        .unread
        .iter()
        .map(|u| (u.worker.as_str(), u.reason.as_str()))
        .collect();
    let expected = [
        ("memory", "failed"),
        ("browser", "failed"),
        ("secrets", "not_installed"),
    ];
    assert_eq!(unread, expected);
    assert_eq!(names(&out, Kind::Skill), ["mine"]);
}

// Prevents: an answer that isn't one shown as "you have nothing there".
#[tokio::test]
async fn an_answer_without_its_list_is_no_empty_one() {
    let main = json!({ "default_bank": "main", "banks": [{ "name": "main" }] });
    for (banks, rules) in [
        (json!({ "default_bank": "main" }), json!({ "rules": [] })),
        (main, json!({ "rules": null })),
    ] {
        let workers = workers(&[("memory::bank::list", banks), ("memory::rule::list", rules)]);
        assert_eq!(from_memory(&workers).await.1, unread("memory", "failed"));
    }
    let workers = workers(&[("secrets::list", json!({ "keys": [] }))]);
    assert_eq!(from_secrets(&workers).await.1, unread("secrets", "failed"));
}

#[tokio::test]
async fn only_listed_settings_of_the_right_kind() {
    let all = ["browser", "memory", "harness"].map(|worker| (worker, Value::Null));
    let workers = workers(&[
        entries(&all),
        (
            "configuration::get default-browser",
            json!({ "value": { "screenshot_quality": 400, "executable": "/usr/bin/x" } }),
        ),
        (
            "configuration::get default-memory",
            json!({ "value": { "inject_rules": "yes", "inject_memories": false } }),
        ),
        (
            "configuration::get default-harness",
            json!({ "value": { "chat": { "default_model": { "model": "https://a.example/v1" } } } }),
        ),
    ]);
    let (items, unread) = from_settings(&workers).await;
    let found: Vec<_> = items.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(found, ["inject_memories"]);
    assert_eq!(unread, []);
}

// Prevents: a list full of what nobody chose.
#[tokio::test]
async fn a_setting_as_the_worker_has_it_by_itself_is_not_listed() {
    let schema = json!({
        "properties": {
            "co_author": { "type": "boolean", "default": true },
            "chat": { "$ref": "#/$defs/Chat", "default": { "default_model": null } } },
        "$defs": {
            "Chat": { "properties": { "default_model": {
                "anyOf": [{ "$ref": "#/$defs/Default" }, { "type": "null" }] } } },
            "Default": { "properties": { "model": { "type": "string" } } } } });
    let listed = |value: Value| {
        let schema = schema.clone();
        async move {
            let workers = workers(&[
                entries(&[("harness", schema)]),
                (
                    "configuration::get default-harness",
                    json!({ "value": value }),
                ),
            ]);
            let (items, _) = from_settings(&workers).await;
            let place = |item: MineItem| (item.entry.unwrap(), item.name);
            items.into_iter().map(place).collect::<Vec<_>>()
        }
    };
    let by_itself = json!({ "co_author": true, "chat": { "default_model": null } });
    assert_eq!(listed(by_itself).await, []);
    let changed = json!({ "co_author": false, "chat": { "default_model": { "model": "a::b" } } });
    let at = |name: &str| ("default-harness".to_string(), name.to_string());
    let expected = [at("co_author"), at("chat.default_model.model")];
    assert_eq!(listed(changed).await, expected);

    let around = json!({ "default": { "a": { "b": 3 } }, "properties": {
        "a": { "properties": { "b": {} } } } });
    assert_eq!(default_at(&around, "/a/b"), Some(&json!(3)));
    assert_eq!(default_at(&around, "/a/c"), None);
    assert_eq!(default_at(&Value::Null, "/a"), None);
}

/// Two instances of a worker, and one that runs without Compose.
#[tokio::test]
async fn each_instance_has_settings_of_its_own() {
    let value = json!({ "value": { "inject_rules": false } });
    let workers = workers(&[
        (
            "configuration::list",
            json!({ "configurations": [
                { "id": "memory" }, { "id": "shop-memory", "metadata": { "ui_form": "memory" } },
                { "id": "memory-of-somebody", "metadata": { "ui_form": "other" } }] }),
        ),
        ("configuration::get memory", value.clone()),
        ("configuration::get shop-memory", value),
    ]);
    let (items, unread) = from_settings(&workers).await;
    let entries: Vec<_> = items.iter().map(|item| item.entry.as_deref()).collect();
    assert_eq!(entries, [Some("memory"), Some("shop-memory")]);
    assert_eq!(unread, []);
}

#[tokio::test]
async fn a_bank_that_is_not_there_is_not_asked_for_its_rules() {
    let workers = workers(&[(
        "memory::bank::list",
        json!({ "default_bank": "main", "banks": [] }),
    )]);
    assert_eq!(from_memory(&workers).await, (vec![], vec![]));
    assert_eq!(*workers.asked.lock().unwrap(), ["memory::bank::list"]);
}

#[test]
fn a_model_is_a_name_and_not_an_address() {
    for name in ["anthropic::claude-opus-5-6", "openrouter::x/y:free"] {
        assert!(is_model_name(name), "{name}");
    }
    for other in [
        "claude",
        "a::",
        "::b",
        "a::https://b.example",
        "a::b c",
        "a::b\n",
    ] {
        assert!(!is_model_name(other), "{other:?}");
    }
}

/// Each entry is asked once, and no setting stands on the list twice.
#[test]
fn the_list_of_settings_is_in_order() {
    let mut seen = std::collections::HashSet::new();
    for group in SETTINGS.chunk_by(|a, b| a.entry == b.entry) {
        assert!(seen.insert(group[0].entry), "{} twice", group[0].entry);
    }
    let mut places = std::collections::HashSet::new();
    for s in SETTINGS {
        assert!(s.at.starts_with('/') && places.insert((s.entry, s.at)));
    }
}
