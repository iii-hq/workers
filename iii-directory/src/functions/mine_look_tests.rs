use std::collections::HashMap;

use async_trait::async_trait;

use super::*;

const PASSWORD: &str = "correct horse battery";

/// An iii whose workers answer by function id, and for settings by entry too.
struct Iii {
    answers: HashMap<String, Result<Value, &'static str>>,
    cfg: SkillsConfig,
    home: tempfile::TempDir,
}

#[async_trait]
impl Ask for Iii {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str> {
        let key = match payload["id"].as_str() {
            Some(entry) => format!("{function_id} {entry}"),
            None => function_id.to_string(),
        };
        let answer = self.answers.get(&key).cloned();
        answer.unwrap_or(Err("not_installed"))
    }
}

impl Iii {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let at = |name: &str| home.path().join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            agents_folder: at("project/agents"),
            global_agents_folder: at("agents"),
            agents_skills_folder: at("project/skills"),
            global_agents_skills_folder: at("skills"),
            ..SkillsConfig::default()
        };
        let mut iii = Self {
            answers: HashMap::new(),
            cfg,
            home,
        };
        iii.memory(&[], &[]);
        iii.says("configuration::list", json!({ "configurations": [] }));
        iii
    }

    fn says(&mut self, function_id: &str, answer: Value) {
        self.answers.insert(function_id.into(), Ok(answer));
    }

    fn memory(&mut self, rules: &[(&str, &str)], memories: &[&str]) {
        let banks = json!({ "default_bank": "main", "banks": [{ "name": "main" }] });
        self.says("memory::bank::list", banks);
        let rule = |(name, content): &(&str, &str)| json!({ "name": name, "content": content });
        let rules: Vec<_> = rules.iter().map(rule).collect();
        self.says("memory::rule::list", json!({ "rules": rules }));
        let memories: Vec<_> = memories
            .iter()
            .map(|text| json!({ "text": text }))
            .collect();
        self.says("memory::list", json!({ "memories": memories }));
    }

    fn setting(&mut self, worker: &str, value: Value) {
        let entry = json!({ "id": format!("default-{worker}"), "metadata": { "ui_form": worker } });
        self.says("configuration::list", json!({ "configurations": [entry] }));
        let get = format!("configuration::get default-{worker}");
        self.says(&get, json!({ "value": value }));
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    async fn save(&self, ids: &[&str]) -> Result<SaveOutput, String> {
        let input = SaveInput {
            ids: ids.iter().map(|id| id.to_string()).collect(),
            browser_settings: BTreeMap::new(),
            password: PASSWORD.into(),
        };
        save(self, &self.cfg, input, 7).await
    }

    async fn look(&self, file: &str) -> Result<LookOutput, String> {
        let input = LookInput {
            file: file.into(),
            password: PASSWORD.into(),
        };
        look(self, &self.cfg, input)
            .await
            .map(|looked| looked.output)
    }
}

fn states(output: &LookOutput) -> Vec<(&str, State)> {
    output
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row.state))
        .collect()
}

const SKILL: &str = "---\nname: notes\ndescription: d\n---\n";

#[tokio::test]
async fn only_what_was_ticked_comes_and_the_other_iii_shows_it_beside_its_own() {
    let mut one = Iii::new();
    one.memory(
        &[("tone", "Short."), ("mine", "Mine."), ("learned", "- x")],
        &["A.", "B."],
    );
    one.setting(
        "memory",
        json!({ "inject_rules": false, "data_dir": "/home/one" }),
    );
    one.write("skills/notes/SKILL.md", SKILL);
    one.write("skills/notes/scripts/run.py", "print(1)");
    one.write("project/skills/theirs/SKILL.md", SKILL);
    let ids = [
        "instruction:tone",
        "memories",
        "skill:notes",
        "setting:memory:inject_rules",
    ];
    let saved = one.save(&ids).await.unwrap();
    assert_eq!((saved.items, saved.left_out.len()), (5, 0));

    let mut two = Iii::new();
    two.memory(&[("tone", "Long.")], &["B."]);
    two.setting("memory", json!({}));
    let output = two.look(&saved.file).await.unwrap();
    let expected = [
        ("instruction:tone", State::Differs),
        ("memory:A.", State::New),
        ("memory:B.", State::Same),
        ("setting:memory:inject_rules", State::New),
        ("skill:notes", State::New),
    ];
    assert_eq!(states(&output), expected);
    assert_eq!((output.made_at, output.left_out.len()), (7, 0));
    let tone = &output.rows[0];
    assert_eq!((&*tone.theirs[""], &*tone.here[""]), ("Short.", "Long."));
    let harmless: Vec<_> = output.rows.iter().map(|row| row.harmless).collect();
    assert_eq!(harmless, [false, false, false, true, false]);
    assert_eq!(output.rows[4].programs, ["scripts/run.py"]);
    let said = serde_json::to_string(&output).unwrap();
    assert!(!said.contains("/home/one") && !said.contains("theirs/"));
}

// Prevents: a yes to one thing that writes another.
#[tokio::test]
async fn the_sum_changes_with_the_file_and_with_what_is_here() {
    let mut iii = Iii::new();
    iii.memory(&[("tone", "Short.")], &[]);
    let file = iii.save(&["instruction:tone"]).await.unwrap().file;
    let same_again = iii.save(&["instruction:tone"]).await.unwrap().file;
    let first = iii.look(&file).await.unwrap().sum;
    assert_eq!(first, iii.look(&file).await.unwrap().sum);
    assert_ne!(first, iii.look(&same_again).await.unwrap().sum);
    iii.memory(&[("tone", "Longer.")], &[]);
    assert_ne!(first, iii.look(&file).await.unwrap().sum);
}

// Prevents: something ticked on the list that saving does not know.
#[tokio::test]
async fn the_lists_ids_are_those_saving_takes() {
    let mut iii = Iii::new();
    iii.memory(&[("tone", "Short."), ("learned", "- x")], &["A."]);
    iii.setting("memory", json!({ "inject_rules": false }));
    iii.write("skills/notes/SKILL.md", SKILL);
    let banks = json!({ "default_bank": "main", "banks": [{ "name": "main", "memories": 1 }] });
    iii.says("memory::bank::list", banks);
    let listed = super::super::mine::list(&iii, &iii.cfg).await;
    let ids: Vec<_> = listed.items.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids.len(), 5, "{ids:?}");
    let saved = iii.save(&ids).await.unwrap();
    assert_eq!(
        (saved.items, saved.left_out.len()),
        (5, 0),
        "{:?}",
        saved.left_out
    );
}

#[tokio::test]
async fn a_text_with_a_key_stays_and_is_named_without_the_key() {
    let mut iii = Iii::new();
    let text = "Use this:\ntoken=ghp_0123456789abcdefABCDEF";
    iii.memory(&[("deploy", text), ("tone", "Short.")], &[]);
    let saved = iii
        .save(&["instruction:deploy", "instruction:tone"])
        .await
        .unwrap();
    assert_eq!(saved.items, 1);
    assert_eq!(saved.left_out.len(), 1);
    assert!(saved.left_out[0].starts_with("The instruction deploy looks as if"));
    assert!(saved.left_out[0].contains("line 2") && !saved.left_out[0].contains("ghp_"));
    assert!(iii.save(&["instruction:deploy"]).await.is_err());
}

// Prevents: a file that sets what this iii does not list, or a model address.
#[tokio::test]
async fn a_setting_is_checked_by_this_iiis_own_list() {
    let mut iii = Iii::new();
    iii.setting("harness", json!({}));
    let listing = json!({ "models": [{ "provider": "anthropic", "id": "claude" }] });
    iii.says("router::models::list", listing);
    let setting = |worker: &str, name: &str, value: Value| Item::Setting {
        worker: worker.into(),
        name: name.into(),
        value,
    };
    let model = "chat.default_model.model";
    let items = [
        setting("harness", model, json!("anthropic::claude")),
        setting("harness", "co_author", json!("yes")),
        setting("harness", "api_url", json!("https://a.example")),
        setting("memory", "inject_rules", json!(false)),
    ];
    let looked = |items: Vec<Item>| {
        let file = seal(&items, 1, SecretString::from(PASSWORD.to_string())).unwrap();
        STANDARD.encode(file)
    };
    let output = iii.look(&looked(items.to_vec())).await.unwrap();
    assert_eq!(
        states(&output),
        [(&*format!("setting:harness:{model}"), State::New)]
    );
    let ends = [
        "has a value it can't have.",
        "is not a setting that can be taken along.",
        "needs the worker memory, which isn't here.",
    ];
    for (said, end) in output.left_out.iter().zip(ends) {
        assert!(said.ends_with(end), "{said}");
    }
    let other = setting("harness", model, json!("anthropic::other"));
    let output = iii.look(&looked(vec![other])).await.unwrap();
    assert!(output.left_out[0].ends_with("names a model that isn't here."));
}

// Prevents: everything shown as new, because a worker only did not answer.
#[tokio::test]
async fn a_worker_that_does_not_answer_stops_the_look() {
    let mut iii = Iii::new();
    iii.memory(&[("tone", "Short.")], &[]);
    let file = iii.save(&["instruction:tone"]).await.unwrap().file;
    iii.answers
        .insert("memory::rule::list".into(), Err("failed"));
    assert!(
        iii.look(&file)
            .await
            .unwrap_err()
            .starts_with("memory did not answer.")
    );

    iii.answers
        .insert("memory::bank::list".into(), Err("not_installed"));
    let output = iii.look(&file).await.unwrap();
    assert!(output.rows.is_empty());
    assert!(output.left_out[0].contains("needs the worker memory"));
}

// Prevents: everything shown as new, because an answer wasn't one.
#[tokio::test]
async fn an_answer_without_its_list_stops_the_look() {
    let mut iii = Iii::new();
    iii.memory(&[("tone", "Short.")], &[]);
    let file = iii.save(&["instruction:tone"]).await.unwrap().file;
    for (function, answer) in [
        ("memory::bank::list", json!({ "default_bank": "main" })),
        ("memory::rule::list", json!({})),
        ("memory::list", json!({ "memories": null })),
    ] {
        let right = iii.answers.insert(function.into(), Ok(answer));
        let said = iii.look(&file).await.unwrap_err();
        assert!(
            said.starts_with("memory did not answer."),
            "{function}: {said}"
        );
        iii.answers.insert(function.into(), right.unwrap());
    }
    // Secrets are only named: that they can't be read stops nothing.
    iii.says("secrets::list", json!({}));
    assert!(iii.look(&file).await.is_ok());
    let saved = iii.save(&["instruction:tone"]).await.unwrap();
    assert_eq!(saved.left_out, ["The names of your secrets can't be read."]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_skill_with_a_link_or_no_text_stays_and_is_named() {
    let iii = Iii::new();
    for name in ["links", "binary", "hidden", "fine"] {
        iii.write(&format!("skills/{name}/SKILL.md"), SKILL);
    }
    iii.write("secret", "zebra");
    let skills = iii.home.path().join("skills");
    std::os::unix::fs::symlink(iii.home.path().join("secret"), skills.join("links/x.md")).unwrap();
    fs::write(skills.join("binary/x.png"), [0xff, 0xfe]).unwrap();
    iii.write("skills/hidden/.env", "x");
    iii.write("skills/fine/.DS_Store", "x");
    let (items, missed) = everything(&iii, &iii.cfg).await;
    let ids: Vec<_> = items.iter().map(Item::id).collect();
    assert_eq!(ids, ["skill:fine"]);
    assert_eq!(missed.len(), 3, "{missed:?}");
    assert!(!missed.concat().contains("zebra"));
}

// Prevents: one that is here, and isn't found because it is broken, shown as
// new.
#[tokio::test]
async fn a_name_that_is_taken_by_something_unreadable_is_left_out() {
    let one = Iii::new();
    let agent = "---\nname: Reviewer\ndescription: d\n---\nRead it.\n";
    one.write("skills/notes/SKILL.md", SKILL);
    one.write("agents/reviewer.md", agent);
    let ids = ["skill:notes", "agent:reviewer"];
    let file = one.save(&ids).await.unwrap().file;
    let empty = Iii::new();
    assert_eq!(empty.look(&file).await.unwrap().rows.len(), 2);

    let two = Iii::new();
    two.write("skills/notes/other.md", "no skill");
    two.write("agents/reviewer.md", "no agent");
    let output = two.look(&file).await.unwrap();
    assert!(output.rows.is_empty(), "{:?}", states(&output));
    assert_eq!(output.left_out.len(), 2);
    for said in &output.left_out {
        let end = "is here already and can't be compared: it can't be read.";
        assert!(said.ends_with(end), "{said}");
    }
}

#[test]
fn what_cannot_be_seen_is_shown_as_such() {
    let text = "Be nice.\u{200b}";
    let looked = row(&Item::Memory { text: text.into() }, None);
    assert!(looked.hidden_characters && looked.state == State::New);
    let named = row(
        &Item::Secret {
            name: "GH_TOKEN".into(),
        },
        None,
    );
    assert_eq!((named.state, named.harmless), (State::OnlyNamed, false));
}
