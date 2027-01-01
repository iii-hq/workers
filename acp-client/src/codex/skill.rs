//! A skill the person picked, handed to Codex as one of its own.
//!
//! In a message of the Chat a skill is a text block with all of its text.
//! When Codex has that very file, it loads it better itself: it knows the
//! skill's folder and the other files in it. A skill it can't load it leaves
//! out without a word (tried with 0.179.0), so in any doubt the text goes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use super::peer::Peer;
use crate::host::Host;

const GET: &str = "directory::skills::get";
/// For all skills of a message together: the message waits for them.
const LIMIT_MS: u64 = 3_000;
pub const LIMIT: Duration = Duration::from_millis(LIMIT_MS);

const OPENS: &str = "<skill id=\"";
/// How a block with the whole text goes on. One that only says the skill came
/// with an earlier message goes on in another way.
const LEAD: &str =
    "This skill is already loaded. Follow it directly; do not search for or reload it.";

/// A skill's block in a message.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picked<'a> {
    /// Its place among the message's blocks.
    at: usize,
    id: &'a str,
    block: &'a str,
}

/// The skills whose text goes with the message `prompt`.
pub fn picked(prompt: &Value) -> Vec<Picked<'_>> {
    let blocks = prompt.as_array().into_iter().flatten().enumerate();
    blocks
        .filter(|(_, block)| block["type"] == "text")
        .filter_map(|(at, block)| {
            let block = block["text"].as_str()?;
            let (id, rest) = block.strip_prefix(OPENS)?.split_once("\">\n")?;
            let picked = Picked { at, id, block };
            rest.starts_with(LEAD).then_some(picked)
        })
        .collect()
}

/// A skill's block as the clients write it: `slashAttachmentBlock` of the
/// console, with the line its `skillBodyWithBaseDir` adds for the skill's
/// folder, and the terminal client without one. The contract that all of them
/// run is `tests/fixtures/skill-blocks.json`.
fn written(id: &str, body: &str, folder: Option<&str>) -> String {
    let folder = folder.map(|folder| {
        format!("\n\nSkill base directory: {folder} \u{2014} resolve the skill's relative paths (scripts/, reference/, \u{2026}) against it; keep the working directory at the user's project.")
    });
    let folder = folder.unwrap_or_default();
    format!("{OPENS}{id}\">\n{LEAD}\n\n{body}{folder}\n</skill>")
}

/// The folder of the skill's file, as the console finds it.
fn folder_of(path: &str) -> Option<&str> {
    let cut = path.rfind(['/', '\\']).filter(|cut| *cut > 0)?;
    Some(&path[..cut])
}

/// The skills that are switched on in Codex: the name of each by the path
/// Codex knows it by.
pub type Enabled = BTreeMap<String, String>;

/// The skills Codex lists: the name of each, and whether it is on, by its path.
pub type Listed = BTreeMap<String, (String, bool)>;

/// The skills Codex has in `folder` now; `None` when it doesn't say so in time.
/// Without `forceReload` it answers with the settings it read before. What only
/// a thread has off is on in this list.
pub async fn listed(peer: &Peer, folder: &str, limit: Duration) -> Option<Listed> {
    let params = json!({"cwds": [folder], "forceReload": true});
    let listed = peer.request("skills/list", params, limit).await;
    let listed = listed
        .inspect_err(|error| tracing::debug!(%error, "Codex did not list its skills"))
        .ok()?;
    let folders = listed["data"].as_array().into_iter().flatten();
    let skills = folders.filter_map(|f| f["skills"].as_array()).flatten();
    let skill = |skill: &Value| {
        let (path, name) = (skill["path"].as_str()?, skill["name"].as_str()?);
        let on = skill["enabled"] == true;
        Some((path.to_string(), (name.to_string(), on)))
    };
    Some(skills.filter_map(skill).collect())
}

/// Those of them that are on; none when Codex doesn't say so in time.
pub async fn enabled(peer: &Peer, folder: &str, limit: Duration) -> Enabled {
    let listed = listed(peer, folder, limit).await.unwrap_or_default();
    let on = listed.into_iter().filter(|(_, (_, on))| *on);
    on.map(|(path, (name, _))| (path, name)).collect()
}

/// Takes those skills out of `on` that came with one more folder and have the name
/// of one Codex had before, its `own`, and gives their paths: of two with one name
/// nobody could tell which a person means. One of its own that is off counts too, or
/// it would be back. A skill that is linked into both places Codex lists once.
pub fn take_doubles(on: &mut Enabled, own: &Listed) -> Vec<String> {
    let key = |name: &str| name.trim().to_lowercase();
    let names: BTreeSet<String> = own.values().map(|(name, _)| key(name)).collect();
    let mut doubles = Vec::new();
    on.retain(|path, name| {
        let stays = own.contains_key(path) || !names.contains(&key(name));
        if !stays {
            doubles.push(path.clone());
        }
        stays
    });
    doubles
}

/// What `turn/start` takes for each of the `picked` that Codex loads itself,
/// by the block's place. The others go as text.
///
/// A thread keeps the settings it was opened with (tried with 0.156.0 and
/// 0.180.0), so a skill has to be among those that were on then, `at_opening`,
/// and still be on.
pub async fn items(
    host: &dyn Host,
    peer: &Peer,
    folder: &str,
    at_opening: &Enabled,
    picked: &[Picked<'_>],
) -> HashMap<usize, Value> {
    let deadline = Instant::now() + LIMIT;
    let mut items = HashMap::new();
    if at_opening.is_empty() {
        return items;
    }
    let mut loads = enabled(peer, folder, LIMIT).await;
    loads.retain(|path, _| at_opening.contains_key(path));
    for skill in picked {
        let file = timeout_at(deadline, file_of(host, skill)).await;
        if let Some(item) = file.ok().flatten().and_then(|file| item(&loads, &file)) {
            items.insert(skill.at, item);
        }
    }
    items
}

/// The skill's real file, while iii has the skill as the block has it. A
/// block with anything else in it is not only the skill's.
async fn file_of(host: &dyn Host, skill: &Picked<'_>) -> Option<PathBuf> {
    let id = skill.id;
    let known = host.call(GET, json!({"id": id}), LIMIT_MS).await.ok()?;
    let (body, path) = (known["body"].as_str()?, known["path"].as_str()?);
    let is_same = [folder_of(path), None]
        .into_iter()
        .any(|folder| written(id, body, folder) == skill.block);
    let path = (is_same && known["id"] == id).then_some(path)?;
    std::fs::canonicalize(path).ok()
}

/// The skill in `file`, by Codex's own path: it knows no other.
fn item(loads: &Enabled, file: &Path) -> Option<Value> {
    let is_file = |path: &str| std::fs::canonicalize(path).is_ok_and(|real| real == file);
    let (path, name) = loads.iter().find(|(path, _)| is_file(path))?;
    Some(json!({"type": "skill", "name": name, "path": path}))
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::peer::MAX_LINE_BYTES;
    use super::super::peer::tests::connect;
    use super::*;
    use crate::host::{FunctionDef, Handler, Registration};

    /// iii's side: what `directory::skills::get` answers for an id. `None`
    /// never answers.
    pub(crate) struct Directory(pub(crate) Option<Vec<(&'static str, Value)>>);

    #[async_trait::async_trait]
    impl Host for Directory {
        fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
            unreachable!("nothing registers")
        }
        async fn call(&self, function: &str, payload: Value, _: u64) -> Result<Value, String> {
            assert_eq!(function, GET);
            let Some(skills) = &self.0 else {
                return std::future::pending().await;
            };
            let known = skills.iter().find(|(id, _)| payload["id"] == *id);
            known
                .map(|(_, answer)| answer.clone())
                .ok_or_else(|| "function_not_found".to_string())
        }
    }

    fn file(root: &Path, id: &str) -> PathBuf {
        root.join(id).join("SKILL.md")
    }

    fn body(id: &str) -> String {
        format!("\n# {id}\n\nThe steps of {id}.\n")
    }

    /// Writes the skill `id` below `root`, and gives iii's answer for it.
    pub(crate) fn write(root: &Path, id: &str) -> Value {
        let (file, body) = (file(root, id), body(id));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, format!("---\nname: {id}\n---\n{body}")).unwrap();
        json!({"id": id, "path": file, "body": body})
    }

    /// The skill's block, as the console writes it.
    pub(crate) fn block(root: &Path, id: &str) -> String {
        let folder = root.join(id);
        format!(
            "<skill id=\"{id}\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\n{}\n\nSkill base directory: {} \u{2014} resolve the skill's relative paths (scripts/, reference/, \u{2026}) against it; keep the working directory at the user's project.\n</skill>",
            body(id),
            folder.display()
        )
    }

    /// Codex's list with these skills, each switched on or off.
    pub(crate) fn listed(root: &Path, skills: &[(&str, bool)]) -> Value {
        let skills = skills.iter().map(|(id, enabled)| {
            json!({"name": id, "description": "Made up", "path": file(root, id),
                "scope": "user", "enabled": enabled, "pluginId": null})
        });
        let skills: Vec<Value> = skills.collect();
        json!({"data": [{"cwd": "/work/project", "skills": skills, "errors": []}]})
    }

    pub(crate) fn as_item(root: &Path, id: &str) -> Value {
        json!({"type": "skill", "name": id, "path": file(root, id)})
    }

    /// Prevents: two skills of one name, one the person switched off that is back as
    /// a copy, and one of Codex's own that goes off because another folder has it too.
    #[test]
    fn a_double_leaves_codexs_own_skills() {
        let of = |skills: &[(&str, &str, bool)]| -> Listed {
            let skills = skills.iter();
            skills
                .map(|(path, name, on)| (path.to_string(), (name.to_string(), *on)))
                .collect()
        };
        let own = of(&[
            ("/own/copied", "copied", true),
            ("/own/off", "off", false),
            // The other folder has a link to this one, so Codex lists it once.
            ("/own/linked", "linked", true),
            ("/project/linked", "linked", true),
        ]);
        let mut on: Enabled = own
            .iter()
            .filter(|(_, (_, on))| *on)
            .map(|(path, (name, _))| (path.clone(), name.clone()))
            .collect();
        for (path, name) in [("alone", "alone"), ("copied", "Copied"), ("off", "off")] {
            on.insert(format!("/claude/{path}"), name.into());
        }
        assert_eq!(
            take_doubles(&mut on, &own),
            ["/claude/copied", "/claude/off"]
        );
        let left: Vec<_> = on.keys().map(String::as_str).collect();
        assert_eq!(
            left,
            [
                "/claude/alone",
                "/own/copied",
                "/own/linked",
                "/project/linked"
            ]
        );
    }

    /// These skills, as they were on when the thread was opened.
    fn on(root: &Path, ids: &[&str]) -> Enabled {
        let path = |id: &str| file(root, id).to_str().unwrap().to_string();
        ids.iter().map(|id| (path(id), id.to_string())).collect()
    }

    /// The items for a message of `texts`, when Codex answers `skills/list`
    /// with `answer`, or never.
    async fn items_for(
        host: &Directory,
        at_opening: &Enabled,
        texts: &[String],
        answer: Option<Value>,
    ) -> HashMap<usize, Value> {
        let blocks = texts
            .iter()
            .map(|text| json!({"type": "text", "text": text}));
        let prompt: Value = blocks.collect();
        let picked = picked(&prompt);
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        let items = items(host, &peer, "/work/project", at_opening, &picked);
        let (items, ()) = tokio::join!(items, async {
            let asked = codex.next().await;
            assert_eq!(asked["method"], "skills/list");
            let now = json!({"cwds": ["/work/project"], "forceReload": true});
            assert_eq!(asked["params"], now);
            if let Some(mut answer) = answer {
                answer["id"] = asked["id"].clone();
                codex.send(answer).await;
            }
        });
        items
    }

    /// Prevents: every skill going as text, unnoticed, because a client words
    /// its block another way.
    #[test]
    fn the_block_is_the_one_the_clients_write() {
        let contract = include_str!("../../tests/fixtures/skill-blocks.json");
        let contract: Value = serde_json::from_str(contract).unwrap();
        for case in contract["blocks"].as_array().unwrap() {
            let text = |key: &str| case[key].as_str();
            let (id, block) = (text("id").unwrap(), text("block").unwrap());
            let folder = text("path").and_then(folder_of);
            assert_eq!(written(id, text("body").unwrap(), folder), block, "{case}");
            let prompt = json!([{"type": "text", "text": block}]);
            assert_eq!(picked(&prompt), [Picked { at: 0, id, block }], "{case}");
        }
    }

    /// Prevents: words that are lost because they stand in a skill's block.
    #[tokio::test]
    async fn only_a_block_with_nothing_else_in_it_becomes_the_skill() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = write(root, "team/one");
        let console = block(root, "team/one");
        let line = console.find("\n\nSkill base directory: ").unwrap();
        // The terminal client names no folder.
        let terminal = format!("{}\n</skill>", &console[..line]);
        let texts = [
            console.clone(),
            terminal.clone(),
            console.replace("reload it.\n", "reload it. And hurry.\n"),
            console.replace("project.\n", "project. And hurry.\n"),
            console.replace("project.\n", "project.\nAnd hurry.\n"),
            console.replace("directory: ", "directory: /elsewhere"),
            terminal.replace("The steps", "And hurry. The steps"),
            format!("{console}\nAnd hurry."),
            format!("Use {console}"),
            "<skill id=\"team/one\">\nThis skill was already loaded by an earlier message in this conversation. Follow that skill block directly; do not reload it.\n</skill>".into(),
        ];
        for changed in &texts[2..] {
            assert!(*changed != console && *changed != terminal, "{changed}");
        }
        let host = Directory(Some(vec![("team/one", known)]));
        let answer = json!({"result": listed(root, &[("team/one", true)])});
        let items = items_for(&host, &on(root, &["team/one"]), &texts, Some(answer)).await;
        let one = as_item(root, "team/one");
        assert_eq!(items, HashMap::from([(0, one.clone()), (1, one)]));
    }

    #[tokio::test]
    async fn each_skill_of_a_message_is_decided_for_itself() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = vec![
            ("one", write(root, "one")),
            ("two", write(root, "two")),
            ("three", write(root, "three")),
        ];
        let texts = [
            "do it".to_string(),
            block(root, "one"),
            block(root, "two"),
            block(root, "three"),
        ];
        // The second one is not in Codex's list.
        let answer = json!({"result": listed(root, &[("three", true), ("one", true)])});
        let opened = on(root, &["one", "two", "three"]);
        let items = items_for(&Directory(Some(known)), &opened, &texts, Some(answer)).await;
        let expected = [(1, as_item(root, "one")), (3, as_item(root, "three"))];
        assert_eq!(items, HashMap::from(expected));
    }

    /// Prevents: a skill Codex leaves out without a word, or another text
    /// than the one the person picked.
    #[tokio::test]
    async fn in_any_doubt_the_text_goes() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = write(root, "one");
        write(root, "other");
        let with = |field: &str, value: Value| {
            let mut known = known.clone();
            known[field] = value;
            Some(known)
        };
        let now = json!({"result": listed(root, &[("one", true)])});
        let (opened, texts) = (on(root, &["one"]), [block(root, "one")]);
        let cases = [
            (
                "not in Codex's list",
                Some(known.clone()),
                json!({"result": listed(root, &[("other", true)])}),
            ),
            (
                "switched off",
                Some(known.clone()),
                json!({"result": listed(root, &[("one", false)])}),
            ),
            ("another text", with("body", json!("Changed.")), now.clone()),
            ("another id", with("id", json!("two")), now.clone()),
            ("no path", with("path", Value::Null), now.clone()),
            (
                "a file that is gone",
                with("path", json!(file(root, "gone"))),
                now.clone(),
            ),
            ("no worker that has skills", None, now.clone()),
            (
                "a list that fails",
                Some(known.clone()),
                json!({"error": {"code": -32600, "message": "no"}}),
            ),
            (
                "a list in another form",
                Some(known.clone()),
                json!({"result": {}}),
            ),
        ];
        for (case, known, answer) in cases {
            let host = Directory(Some(
                known.map(|known| ("one", known)).into_iter().collect(),
            ));
            let items = items_for(&host, &opened, &texts, Some(answer)).await;
            assert!(items.is_empty(), "{case}: {items:?}");
        }
        let host = Directory(Some(vec![("one", known)]));
        // On now, and off when the thread was opened: it doesn't load it.
        let before = on(root, &["other"]);
        let items = items_for(&host, &before, &texts, Some(now.clone())).await;
        assert!(items.is_empty());
        // Without any of that, Codex loads it.
        let items = items_for(&host, &opened, &texts, Some(now)).await;
        assert_eq!(items[&0], as_item(root, "one"));
    }

    /// Prevents: a message that hangs because one side is slow.
    #[tokio::test(start_paused = true)]
    async fn a_slow_answer_is_not_waited_for() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = write(root, "one");
        let texts = [block(root, "one")];
        let opened = on(root, &["one"]);
        let limit = Duration::from_millis(LIMIT_MS + 100);

        let started = Instant::now();
        let host = Directory(Some(vec![("one", known)]));
        assert!(items_for(&host, &opened, &texts, None).await.is_empty());
        assert!(started.elapsed() < limit);

        let started = Instant::now();
        let answer = json!({"result": listed(root, &[("one", true)])});
        let items = items_for(&Directory(None), &opened, &texts, Some(answer)).await;
        assert!(items.is_empty());
        assert!(started.elapsed() < limit);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_linked_skill_is_found_and_sent_by_codexs_own_path() {
        let root = tempfile::tempdir().unwrap();
        let (real, link) = (root.path().join("real"), root.path().join("link"));
        let known = write(&real, "one");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let answer = json!({"result": listed(&link, &[("one", true)])});
        let host = Directory(Some(vec![("one", known)]));
        let opened = on(&link, &["one"]);
        let items = items_for(&host, &opened, &[block(&real, "one")], Some(answer)).await;
        assert_eq!(items[&0], as_item(&link, "one"));
    }
}
