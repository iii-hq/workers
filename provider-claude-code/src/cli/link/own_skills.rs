//! The person's skills Claude Code has itself, for `skill.rs`: read from where
//! Claude Code loads them, when a message brings one.

use super::skill::{Known, blocks};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A skill's file is a page or two.
const LARGEST: u64 = 256 * 1024;
/// How the Chat opens a skill's block.
const BLOCK: &str = "<skill id=\"";

/// A skill as the handshake names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    name: String,
    /// `project`, or else the person's own.
    of_project: bool,
}

/// The skills and commands of the person's that the handshake's answer lists.
pub fn named(about: &Value) -> Vec<Named> {
    let commands = about["commands"].as_array().into_iter().flatten();
    let own = commands.filter_map(|command| {
        let of_project = match command["source"].as_str()? {
            "project" => true,
            "user" => false,
            _ => return None,
        };
        let name = command["name"].as_str()?.to_string();
        // One path below the folder of the skills, and no other.
        let plain = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':']);
        plain.then_some(Named { name, of_project })
    });
    own.collect()
}

/// Where Claude Code looks: the account's folder, and the project's.
pub struct Places {
    pub account: PathBuf,
    pub project: PathBuf,
}

/// Every copy of each skill, whole. One whose own copy cannot be read, or whose
/// name a command of the person's has too, is left out: it goes as text.
fn known(named: &[Named], places: &Places) -> Vec<Known> {
    let folders = [&places.account, &places.project];
    let file = |folder: &Path, name: &str| read(&folder.join("skills").join(name).join("SKILL.md"));
    let mut known = Vec::new();
    for Named { name, of_project } in named {
        let command = format!("{name}.md");
        let is_command = |folder: &&PathBuf| folder.join("commands").join(&command).exists();
        if folders.iter().any(is_command) || file(folders[usize::from(*of_project)], name).is_none()
        {
            continue;
        }
        let copies = folders.iter().filter_map(|folder| file(folder, name));
        known.extend(copies.map(|file| Known {
            name: name.clone(),
            file,
        }));
    }
    known
}

fn read(file: &Path) -> Option<String> {
    let size = std::fs::metadata(file).ok()?.len();
    (size <= LARGEST).then(|| std::fs::read_to_string(file).ok())?
}

/// Whether a message with these `texts` brings a skill at all.
pub fn brings_one(texts: &[String]) -> bool {
    texts.iter().any(|text| text.starts_with(BLOCK))
}

/// What to send for a message when it brings a skill Claude Code has itself:
/// its `texts`, what it `attached`, and the skill's command last. `None`: the
/// message goes as the text it is.
pub fn content(
    texts: &[String],
    attached: &str,
    named: &[Named],
    places: &Places,
) -> Option<Vec<Value>> {
    let block = |text: &String| json!({ "type": "text", "text": text });
    let texts: Vec<Value> = texts.iter().map(block).collect();
    let mut sent = blocks(&texts, &known(named, places))?;
    if !attached.is_empty() {
        let command = sent.len() - 1;
        sent.insert(command, json!({ "type": "text", "text": attached }));
    }
    Some(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "---\nname: rye\ndescription: Bakes\n---\n\nBake it.\n";

    fn places(root: &Path) -> Places {
        Places {
            account: root.join("account"),
            project: root.join("project/.claude"),
        }
    }

    fn write(folder: &Path, path: &str, text: &str) {
        let file = folder.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn message() -> Vec<String> {
        let skill =
            "<skill id=\"rye\">\nThis skill is already loaded. Follow it.\n\nBake it.\n</skill>";
        ["two loaves", skill].map(String::from).to_vec()
    }

    fn handshake(source: &str) -> Vec<Named> {
        named(&json!({ "commands": [
            { "name": "rye", "source": source },
            { "name": "compact", "builtin": true },
            { "name": "../../escape", "source": "user" },
        ] }))
    }

    #[test]
    fn a_skill_claude_code_has_becomes_its_command() {
        let root = tempfile::tempdir().unwrap();
        let places = places(root.path());
        let named = handshake("user");
        assert_eq!(named.len(), 1);
        let send = |named: &[Named]| content(&message(), "Attached: a.png", named, &places);
        assert_eq!(send(&named), None, "no file of it");
        write(&places.account, "skills/rye/SKILL.md", FILE);
        let texts: Vec<Value> = (send(&named).unwrap().into_iter())
            .map(|block| block["text"].clone())
            .collect();
        assert_eq!(texts, ["two loaves", "Attached: a.png", "/rye two loaves"]);
        let image = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":"abc"}});
        let mixed =
            super::super::pictures::with_text(vec![image.clone()], String::new(), send(&named));
        assert_eq!(mixed[0], image);
        assert_eq!(mixed[2]["text"], "Attached: a.png");
        assert_eq!(mixed[3]["text"], "/rye two loaves");
        // Claude Code says it is another one's, which is not there.
        assert_eq!(send(&handshake("project")), None);
        assert_eq!(send(&[]), None);
        let plain = ["/rye".to_string()];
        assert!(brings_one(&message()) && !brings_one(&plain));
        assert_eq!(content(&plain, "", &named, &places), None);
    }

    // Prevents: Claude Code loading something else than the message holds.
    #[test]
    fn a_second_copy_or_a_command_of_the_name_keeps_it_text() {
        for (path, text) in [
            ("skills/rye/SKILL.md", FILE.replace("Bake", "Burn")),
            ("commands/rye.md", "Burn it.".into()),
        ] {
            let root = tempfile::tempdir().unwrap();
            let places = places(root.path());
            write(&places.account, "skills/rye/SKILL.md", FILE);
            write(&places.project, path, &text);
            assert_eq!(content(&message(), "", &handshake("user"), &places), None);
        }
    }
}
