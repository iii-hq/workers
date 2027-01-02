use std::sync::Mutex;

use age::secrecy::SecretString;
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::super::mine_file::seal;
use super::*;

const PASSWORD: &str = "correct horse battery";
const SKILL: &str = "---\nname: notes\ndescription: d\n---\n";

fn now() -> chrono::DateTime<chrono::Utc> {
    "2027-01-01T10:00:00Z".parse().unwrap()
}

/// What the workers of a made-up iii keep.
#[derive(Default)]
struct Kept {
    rules: BTreeMap<String, String>,
    /// Id, text and tag.
    memories: Vec<(String, String, String)>,
    settings: Value,
    /// Functions that refuse.
    refusing: Vec<&'static str>,
}

struct Iii {
    kept: Mutex<Kept>,
    cfg: SkillsConfig,
    places: Places,
    home: tempfile::TempDir,
}

#[async_trait]
impl Ask for Iii {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, &'static str> {
        let mut kept = self.kept.lock().unwrap();
        if kept.refusing.contains(&function_id) {
            return Err("failed");
        }
        let text = |name: &str| payload[name].as_str().unwrap_or_default().to_string();
        Ok(match function_id {
            "memory::bank::list" => {
                json!({ "default_bank": "main", "banks": [{ "name": "main" }] })
            }
            "memory::rule::list" => {
                let rule =
                    |(name, text): (&String, &String)| json!({ "name": name, "content": text });
                json!({ "rules": kept.rules.iter().map(rule).collect::<Vec<_>>() })
            }
            // As `memory` does it: an empty text deletes, or wants that there is none.
            "memory::rule::set" => {
                let (name, content) = (text("name"), text("content"));
                if kept.rules.get(&name).cloned().unwrap_or_default() != text("expected") {
                    return Err("failed");
                }
                match content.is_empty() {
                    true => kept.rules.remove(&name),
                    false => kept.rules.insert(name, content),
                };
                json!({ "ok": true })
            }
            "memory::list" => {
                let memory = |m: &(String, String, String)| json!({ "id": m.0, "text": m.1 });
                json!({ "memories": kept.memories.iter().map(memory).collect::<Vec<_>>() })
            }
            "memory::save" => {
                let new = text("text");
                if let Some(old) = kept.memories.iter().find(|m| m.1 == new) {
                    return Ok(json!({ "memory": { "id": old.0 }, "created": false }));
                }
                let id = format!("m{}", kept.memories.len());
                let tag = payload["tags"][0].as_str().unwrap_or_default().to_string();
                kept.memories.push((id.clone(), new, tag));
                json!({ "memory": { "id": id }, "created": true })
            }
            "memory::get" => {
                let id = text("id");
                let Some(m) = kept.memories.iter().find(|m| m.0 == id) else {
                    return Err("failed");
                };
                json!({ "memory": { "id": m.0, "text": m.1, "revision": 1 } })
            }
            // As `memory` does it: only what still is as it was seen.
            "memory::delete" => {
                let (id, seen) = (text("id"), &payload["expected_memory"]);
                assert_eq!(seen["revision"], 1);
                let before = kept.memories.len();
                kept.memories
                    .retain(|m| m.0 != id || seen["text"] != m.1.as_str());
                if kept.memories.len() == before {
                    return Err("failed");
                }
                json!({})
            }
            "configuration::list" => json!({ "configurations": [{
                "id": "default-memory", "metadata": { "ui_form": "memory" },
                "schema": { "properties": { "inject_rules": { "default": true } } } }] }),
            "configuration::get" => json!({ "value": kept.settings }),
            "configuration::set" => {
                assert_eq!(payload["id"], "default-memory");
                kept.settings = payload["value"].clone();
                json!({})
            }
            _ => return Err("not_installed"),
        })
    }
}

impl Iii {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let top = home.path().canonicalize().unwrap();
        let at = |name: &str| top.join(name).to_string_lossy().into_owned();
        let cfg = SkillsConfig {
            agents_folder: at("project/agents"),
            global_agents_folder: at("agents"),
            agents_skills_folder: at("project/skills"),
            global_agents_skills_folder: at("skills"),
            ..SkillsConfig::default()
        };
        let places = Places {
            before: top.join("data/before.json"),
            ..Places::of(&cfg).unwrap()
        };
        let settings = json!({ "inject_rules": true, "data_dir": "here" });
        let kept = Mutex::new(Kept {
            settings,
            ..Kept::default()
        });
        Self {
            kept,
            cfg,
            places,
            home,
        }
    }

    fn rule(&self, name: &str, text: &str) {
        self.kept
            .lock()
            .unwrap()
            .rules
            .insert(name.into(), text.into());
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.home.path().join(path)).ok()
    }

    async fn sum(&self, file: &str) -> String {
        let input = LookInput {
            file: file.into(),
            password: PASSWORD.into(),
        };
        look(self, &self.cfg, input).await.unwrap().output.sum
    }

    async fn take(&self, file: &str, ids: &[&str], sum: String) -> Result<TakeOutput, String> {
        let ids = ids.iter().map(|id| id.to_string()).collect();
        let input = TakeInput {
            file: file.into(),
            password: PASSWORD.into(),
            ids,
            sum,
        };
        take(self, &self.cfg, &self.places, input, now()).await
    }

    /// As the page does it, with what it was told.
    async fn back(&self) -> Result<TakeOutput, String> {
        let kept = fs::read(&self.places.before).unwrap_or_default();
        let taken: Taken = serde_json::from_slice(&kept).unwrap_or_default();
        back(self, &self.cfg, &self.places, &taken.id).await
    }

    /// Everything that can be changed here.
    async fn all(&self) -> Vec<Item> {
        let (mut items, missed) = everything(self, &self.cfg).await;
        assert!(missed.is_empty(), "{missed:?}");
        items.sort_by_key(Item::id);
        items
    }
}

fn skill(files: &[(&str, &str)]) -> Item {
    let file = |(path, text): &(&str, &str)| SkillFile {
        path: (*path).into(),
        text: (*text).into(),
    };
    Item::Skill {
        name: "notes".into(),
        files: files.iter().map(file).collect(),
    }
}

fn instruction(name: &str, text: &str) -> Item {
    Item::Instruction {
        name: name.into(),
        text: text.into(),
    }
}

fn file(items: &[Item]) -> String {
    STANDARD.encode(seal(items, 1, SecretString::from(PASSWORD.to_string())).unwrap())
}

fn one_of_each() -> Vec<Item> {
    vec![
        instruction("tone", "Short."),
        instruction("new", "New."),
        Item::LearnedInstructions { text: "- x".into() },
        Item::Memory {
            text: "Works from Lisbon.".into(),
        },
        skill(&[("SKILL.md", SKILL), ("more/a.md", "a")]),
        Item::Agent {
            name: "reviewer".into(),
            text: "---\nname: Reviewer\ndescription: d\n---\nRead it.\n".into(),
        },
        Item::Setting {
            worker: "memory".into(),
            name: "inject_rules".into(),
            value: json!(false),
        },
        Item::Secret {
            name: "GH_TOKEN".into(),
        },
    ]
}

#[tokio::test]
async fn what_was_ticked_is_here_afterwards_and_back_undoes_it() {
    let iii = Iii::new();
    iii.rule("tone", "Long.");
    iii.write(
        "skills/notes/SKILL.md",
        "---\nname: notes\ndescription: old\n---\n",
    );
    iii.write("skills/notes/own.md", "mine");
    let before = iii.all().await;
    let items = one_of_each();
    let file = file(&items);
    let ids: Vec<_> = items.iter().map(Item::id).collect();
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();

    let taken = iii.take(&file, &ids, iii.sum(&file).await).await.unwrap();
    assert_eq!((taken.taken, taken.left.len()), (7, 0), "{:?}", taken.left);
    {
        let kept = iii.kept.lock().unwrap();
        assert_eq!(kept.rules["tone"], "Short.");
        assert_eq!(kept.rules["learned"], "- x");
        assert_eq!(kept.memories[0].2, "from-file-2027-01-01");
        // Only the one field.
        assert_eq!(
            kept.settings,
            json!({ "inject_rules": false, "data_dir": "here" })
        );
    }
    assert_eq!(iii.read("skills/notes/SKILL.md").as_deref(), Some(SKILL));
    assert_eq!(iii.read("skills/notes/more/a.md").as_deref(), Some("a"));
    assert!(iii.read("agents/reviewer.md").is_some());
    // Never deleted because the file does not have it.
    assert_eq!(iii.read("skills/notes/own.md").as_deref(), Some("mine"));

    let back = iii.back().await.unwrap();
    assert!(back.left.is_empty(), "{:?}", back.left);
    assert_eq!(iii.all().await, before);
    assert!(!iii.home.path().join("skills/notes/more").exists());
    assert!(
        iii.back()
            .await
            .unwrap_err()
            .contains("nothing to take back")
    );
}

#[tokio::test]
async fn what_was_not_ticked_stays_out() {
    let iii = Iii::new();
    let file = file(&one_of_each());
    let taken = iii
        .take(&file, &["instruction:new"], iii.sum(&file).await)
        .await
        .unwrap();
    assert_eq!(taken.taken, 1);
    assert_eq!(iii.all().await, [instruction("new", "New.")]);
}

// Prevents: a yes to what was shown that writes over something else.
#[tokio::test]
async fn nothing_is_written_when_something_changed_since_the_look() {
    let iii = Iii::new();
    iii.rule("tone", "Long.");
    let file = file(&one_of_each());
    let sum = iii.sum(&file).await;
    iii.rule("tone", "Changed meanwhile.");
    let before = iii.all().await;
    let refused = iii
        .take(&file, &["instruction:tone", "instruction:new"], sum)
        .await;
    assert!(refused.unwrap_err().contains("Look at the file again"));
    assert_eq!(iii.all().await, before);
    assert!(!iii.places.before.exists());
}

#[tokio::test]
async fn one_that_is_refused_is_named_and_the_others_come() {
    let iii = Iii::new();
    let file = file(&one_of_each());
    let sum = iii.sum(&file).await;
    iii.kept.lock().unwrap().refusing.push("configuration::set");
    let ids = ["setting:memory:inject_rules", "skill:notes"];
    let taken = iii.take(&file, &ids, sum).await.unwrap();
    assert_eq!((taken.taken, taken.left.len()), (1, 1));
    assert!(taken.left[0].starts_with("The setting memory.inject_rules was refused"));
    assert!(iii.read("skills/notes/SKILL.md").is_some());
}

// Prevents: a way back that loses what was written since.
#[tokio::test]
async fn back_leaves_what_was_changed_since() {
    let iii = Iii::new();
    iii.rule("tone", "Long.");
    let file = file(&one_of_each());
    let ids = ["instruction:tone", "instruction:new", "skill:notes"];
    iii.take(&file, &ids, iii.sum(&file).await).await.unwrap();
    iii.rule("tone", "Written since.");
    iii.write("skills/notes/SKILL.md", "written since");
    let back = iii.back().await.unwrap();
    assert_eq!((back.taken, back.left.len()), (1, 2), "{:?}", back.left);
    let rules = iii.kept.lock().unwrap().rules.clone();
    assert_eq!(
        rules,
        BTreeMap::from([("tone".to_string(), "Written since.".to_string())])
    );
    assert_eq!(
        iii.read("skills/notes/SKILL.md").as_deref(),
        Some("written since")
    );
    assert_eq!(iii.read("skills/notes/more/a.md"), None);
}

// Prevents: a way back that is lost because a worker was away for a moment.
#[tokio::test]
async fn back_waits_for_a_worker_that_does_not_answer() {
    let iii = Iii::new();
    let file = file(&one_of_each());
    let sum = iii.sum(&file).await;
    iii.take(&file, &["instruction:new"], sum).await.unwrap();
    iii.kept.lock().unwrap().refusing.push("memory::rule::list");
    let refused = iii.back().await.unwrap_err();
    assert!(refused.contains("memory did not answer"), "{refused}");
    iii.kept.lock().unwrap().refusing.clear();
    assert_eq!(iii.back().await.unwrap().taken, 1);
    assert!(iii.all().await.is_empty());
}

// Prevents: an older tab that undoes what came from a later file.
#[tokio::test]
async fn back_undoes_only_the_file_that_was_meant() {
    let iii = Iii::new();
    let first = file(&[instruction("one", "1.")]);
    let second = file(&[instruction("two", "2.")]);
    let sum = iii.sum(&first).await;
    let old = iii
        .take(&first, &["instruction:one"], sum)
        .await
        .unwrap()
        .way_back
        .unwrap();
    let sum = iii.sum(&second).await;
    iii.take(&second, &["instruction:two"], sum).await.unwrap();
    let before = iii.all().await;
    let refused = back(&iii, &iii.cfg, &iii.places, &old).await;
    assert!(refused.unwrap_err().contains("Another file"));
    assert_eq!(iii.all().await, before);
    // Nothing ticked: nothing to undo, and the last way back stays.
    let taken = iii
        .take(&second, &[], iii.sum(&second).await)
        .await
        .unwrap();
    assert_eq!((taken.taken, taken.way_back), (0, None));
    iii.back().await.unwrap();
    assert_eq!(iii.all().await, [instruction("one", "1.")]);
}

// Prevents: a memory of the person's own deleted by the way back.
#[tokio::test]
async fn back_deletes_only_memories_the_file_brought() {
    let iii = Iii::new();
    let old = ("m9".to_string(), "Mine.".to_string(), String::new());
    iii.kept.lock().unwrap().memories.push(old.clone());
    let memory = |text: &str| Item::Memory { text: text.into() };
    let file = file(&[memory("Mine."), memory("Theirs.")]);
    let ids = ["memory:Mine.", "memory:Theirs."];
    iii.take(&file, &ids, iii.sum(&file).await).await.unwrap();
    assert_eq!(iii.kept.lock().unwrap().memories.len(), 2);
    iii.back().await.unwrap();
    assert_eq!(iii.kept.lock().unwrap().memories, [old]);
}

// Prevents: a memory the person rewrote being deleted with the file's, also
// when another one has the old words by now.
#[tokio::test]
async fn back_leaves_a_memory_that_was_rewritten_since() {
    let iii = Iii::new();
    let memory = |text: &str| Item::Memory { text: text.into() };
    let file = file(&[memory("Works from Lisbon."), memory("Likes tea.")]);
    let ids = ["memory:Works from Lisbon.", "memory:Likes tea."];
    iii.take(&file, &ids, iii.sum(&file).await).await.unwrap();
    {
        let mut kept = iii.kept.lock().unwrap();
        kept.memories[0].1 = "Works from Porto.".into();
        let again = ("m7".into(), "Works from Lisbon.".into(), String::new());
        kept.memories.push(again);
    }
    let back = iii.back().await.unwrap();
    assert_eq!((back.taken, back.left.len()), (1, 1), "{:?}", back.left);
    assert!(back.left[0].contains("was changed here in the meantime"));
    let kept = iii.kept.lock().unwrap();
    let left: Vec<_> = kept.memories.iter().map(|m| m.1.as_str()).collect();
    assert_eq!(left, ["Works from Porto.", "Works from Lisbon."]);
}

// Prevents: a skill that is here but can't be read shown as new, and the
// file's put in between its files.
#[tokio::test]
async fn a_skill_that_is_here_and_cannot_be_compared_stays_out() {
    let iii = Iii::new();
    iii.write("skills/notes/SKILL.md", SKILL);
    let picture = iii.home.path().join("skills/notes/picture.png");
    fs::write(&picture, [0xff, 0xfe]).unwrap();
    let file = file(&one_of_each());
    let input = LookInput {
        file: file.clone(),
        password: PASSWORD.into(),
    };
    let output = look(&iii, &iii.cfg, input).await.unwrap().output;
    assert!(output.rows.iter().all(|row| row.id != "skill:notes"));
    assert_eq!(
        output.left_out,
        ["The skill notes is here already and can't be compared: \
          it has a file that is no text: \"picture.png\"."]
    );
    let taken = iii.take(&file, &["skill:notes"], output.sum).await.unwrap();
    assert_eq!((taken.taken, taken.way_back), (0, None));
    assert_eq!(iii.read("skills/notes/SKILL.md").as_deref(), Some(SKILL));
    assert_eq!(iii.read("skills/notes/more/a.md"), None);
    assert!(picture.exists());
}

// Prevents: a skill folder that is a link, and a file written behind it.
#[cfg(unix)]
#[tokio::test]
async fn nothing_is_written_through_a_link() {
    let iii = Iii::new();
    let elsewhere = iii.home.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::create_dir(iii.home.path().join("skills")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, iii.home.path().join("skills/notes")).unwrap();
    let file = file(&one_of_each());
    let taken = iii
        .take(&file, &["skill:notes"], iii.sum(&file).await)
        .await
        .unwrap();
    assert_eq!(taken.taken, 0);
    // Nor when the link only comes after the look.
    let new = skill(&[("SKILL.md", SKILL)]);
    let written = write(&iii, &iii.places, None, Some(&new), "").await;
    assert!(written.is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn the_way_back_is_for_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let iii = Iii::new();
    let file = file(&one_of_each());
    iii.take(&file, &["instruction:new"], iii.sum(&file).await)
        .await
        .unwrap();
    let mode = iii.places.before.metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

// Prevents: a memory's text in the traces, whose id is its text.
#[test]
fn the_record_names_items_and_holds_no_text() {
    let mut items = one_of_each();
    items.push(Item::Memory {
        text: "zebra".into(),
    });
    let record = kinds_and_names(&items);
    for text in ["Lisbon", "zebra", "- x", "Read it"] {
        assert!(!record.contains(text), "{record}");
    }
    assert!(record.contains("skill:notes") && record.contains("instruction:new"));
    assert!(record.contains("memories: 2"), "{record}");
    assert_eq!(kinds_and_names([]), "");
}
