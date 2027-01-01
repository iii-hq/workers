//! The file somebody's setup travels in: an `age` file with a password, and in
//! it a list of items as JSON.
//!
//! Whoever writes standing instructions steers every agent, so a file is a
//! stranger's, also one's own: sizes are measured before anything is unpacked
//! further, an item that is not plain is left out and named, and nothing here
//! writes anywhere.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::iter::once;

use age::secrecy::SecretString;
use age::{DecryptError, Decryptor, Encryptor, scrypt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::functions::prompts::validate_name;
use crate::functions::skills::validate_id_segment;

/// The whole file, packed or not.
pub const LARGEST_FILE: usize = 16 << 20;
/// One item, all files of a skill together.
pub const LARGEST_ITEM: usize = 1 << 20;
const MOST_ITEMS: usize = 5_000;
const FORMAT: &str = "iii-my-setup";
const VERSION: u64 = 1;
/// How much guessing one password costs: about a second and 256 MB, as the
/// `age` program does it. A file that asks for more is refused.
/// Tests only look whether it is kept.
const WORK: u8 = if cfg!(test) { 10 } else { 18 };
const SHORTEST_PASSWORD: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    /// A standing instruction the person wrote.
    Instruction {
        name: String,
        text: String,
    },
    /// Those `memory` took from chats by itself.
    LearnedInstructions {
        text: String,
    },
    Memory {
        text: String,
    },
    Skill {
        name: String,
        files: Vec<SkillFile>,
    },
    Agent {
        name: String,
        text: String,
    },
    /// A listed setting of a worker, by its place there.
    Setting {
        worker: String,
        name: String,
        value: Value,
    },
    /// A setting the console keeps in the browser.
    BrowserSetting {
        key: String,
        value: String,
    },
    /// Only the name: on the other machine it says what is missing.
    Secret {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillFile {
    /// Below the skill's folder.
    pub path: String,
    pub text: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct Setup {
    /// Milliseconds since epoch.
    pub made_at: u64,
    pub items: Vec<Item>,
    /// What was left out, and why, in one sentence each.
    pub left_out: Vec<String>,
}

#[derive(Serialize)]
struct Written<'a> {
    format: &'a str,
    version: u64,
    made_at: u64,
    items: &'a [Item],
}

#[derive(Deserialize)]
struct Found {
    format: String,
    version: u64,
    #[serde(default)]
    made_at: u64,
    #[serde(default)]
    items: Vec<Value>,
}

/// `items` in an encrypted file. The password is kept nowhere: without it the
/// file is worthless.
pub fn seal(items: &[Item], made_at: u64, password: SecretString) -> Result<Vec<u8>, String> {
    use age::secrecy::ExposeSecret;
    if password.expose_secret().chars().count() < SHORTEST_PASSWORD {
        return Err(format!(
            "The password needs at least {SHORTEST_PASSWORD} characters."
        ));
    }
    let failed = |_| "The file could not be made.".to_string();
    let written = Written {
        format: FORMAT,
        version: VERSION,
        made_at,
        items,
    };
    let text = serde_json::to_vec(&written).map_err(|_| failed(()))?;
    let too_much = || "This is too much for one file. Leave something out.".to_string();
    if text.len() > LARGEST_FILE || items.len() > MOST_ITEMS {
        return Err(too_much());
    }
    let mut lock = scrypt::Recipient::new(password);
    lock.set_work_factor(WORK);
    let sealing = Encryptor::with_recipients(once(&lock as _)).map_err(|_| failed(()))?;
    let mut file = Vec::new();
    let mut into = sealing.wrap_output(&mut file).map_err(|_| failed(()))?;
    into.write_all(&text).map_err(|_| failed(()))?;
    into.finish().map_err(|_| failed(()))?;
    // Encrypted it is a little larger, and `open` takes no more than this.
    if file.len() > LARGEST_FILE {
        return Err(too_much());
    }
    Ok(file)
}

/// What is in `file`. The errors are for the person and say nothing of its
/// contents.
pub fn open(file: &[u8], password: SecretString) -> Result<Setup, String> {
    if file.len() > LARGEST_FILE {
        return Err("This file is too large.".into());
    }
    let not_ours = || "This is not a file \"My setup\" made.".to_string();
    let sealed = Decryptor::new(file).map_err(|_| not_ours())?;
    if !sealed.is_scrypt() {
        return Err(not_ours());
    }
    let mut key = scrypt::Identity::new(password);
    key.set_max_work_factor(WORK);
    let opened = sealed.decrypt(once(&key as _)).map_err(|e| match e {
        DecryptError::ExcessiveWork { .. } => {
            "Opening this file would take too much work. \"My setup\" did not make it.".to_string()
        }
        _ => "The password is not the right one, or the file is damaged.".to_string(),
    })?;
    // It can unpack to more than it takes itself by little only, but nothing
    // says so before it is read.
    let mut text = Vec::new();
    let read = opened.take(LARGEST_FILE as u64 + 1).read_to_end(&mut text);
    read.map_err(|_| "The file is damaged.".to_string())?;
    if text.len() > LARGEST_FILE {
        return Err("This file is too large.".into());
    }
    let found: Found = serde_json::from_slice(&text).map_err(|_| not_ours())?;
    if found.format != FORMAT {
        return Err(not_ours());
    }
    if found.version != VERSION {
        return Err("This file comes from a newer iii-directory. Update this one first.".into());
    }
    if found.items.len() > MOST_ITEMS {
        return Err("This file has too many items.".into());
    }
    let mut setup = Setup {
        made_at: found.made_at,
        ..Setup::default()
    };
    let mut seen = HashSet::new();
    for (number, value) in found.items.into_iter().enumerate() {
        let number = number + 1;
        let Ok(item) = serde_json::from_value::<Item>(value) else {
            let why = format!("Item {number} is of a kind this iii does not know.");
            setup.left_out.push(why);
            continue;
        };
        match item.fault() {
            Some(why) => setup.left_out.push(format!("Item {number} {why}.")),
            None if !seen.insert(item.id()) => {
                setup
                    .left_out
                    .push(format!("Item {number} is in the file twice."));
            }
            None => setup.items.push(item),
        }
    }
    Ok(setup)
}

impl Item {
    /// Tells it from every other item: what the page ticks.
    pub fn id(&self) -> String {
        match self {
            Item::Instruction { name, .. } => format!("instruction:{name}"),
            Item::LearnedInstructions { .. } => "learned_instructions".into(),
            Item::Memory { text } => format!("memory:{text}"),
            Item::Skill { name, .. } => format!("skill:{name}"),
            Item::Agent { name, .. } => format!("agent:{name}"),
            Item::Setting { worker, name, .. } => format!("setting:{worker}:{name}"),
            Item::BrowserSetting { key, .. } => format!("browser_setting:{key}"),
            Item::Secret { name } => format!("secret:{name}"),
        }
    }

    /// For a sentence about it.
    pub fn named(&self) -> String {
        match self.kind_and_name() {
            ("memory", _) => "A memory".into(),
            ("learned_instructions", _) => "What iii learned from your chats".into(),
            (kind, name) => format!("The {} {name}", kind.replace('_', " ")),
        }
    }

    pub fn kind_and_name(&self) -> (&'static str, String) {
        match self {
            Item::Instruction { name, .. } => ("instruction", name.clone()),
            Item::LearnedInstructions { .. } => ("learned_instructions", String::new()),
            Item::Memory { .. } => ("memory", String::new()),
            Item::Skill { name, .. } => ("skill", name.clone()),
            Item::Agent { name, .. } => ("agent", name.clone()),
            Item::Setting { worker, name, .. } => ("setting", format!("{worker}.{name}")),
            Item::BrowserSetting { key, .. } => ("browser_setting", key.clone()),
            Item::Secret { name } => ("secret", name.clone()),
        }
    }

    /// Its texts, each with the place it is in.
    pub fn texts(&self) -> Vec<(&str, &str)> {
        match self {
            Item::Instruction { text, .. }
            | Item::LearnedInstructions { text }
            | Item::Memory { text }
            | Item::Agent { text, .. } => vec![("", text)],
            Item::Skill { files, .. } => files
                .iter()
                .map(|file| (file.path.as_str(), file.text.as_str()))
                .collect(),
            Item::BrowserSetting { value, .. } => vec![("", value)],
            Item::Setting { .. } | Item::Secret { .. } => Vec::new(),
        }
    }

    /// Why it can't be used, after "Item 3". Whether a setting is one of the
    /// listed ones is not looked at here.
    fn fault(&self) -> Option<String> {
        let size: usize = self
            .texts()
            .iter()
            .map(|(at, text)| at.len() + text.len())
            .sum();
        if size > LARGEST_ITEM {
            return Some("is too large".into());
        }
        let bad_name = match self {
            Item::Instruction { name, .. } => !is_rule_name(name),
            Item::Skill { name, .. } => validate_id_segment(name).is_err(),
            Item::Agent { name, .. } => validate_name(name).is_err(),
            Item::Secret { name } => !is_short(name),
            Item::Setting { worker, name, .. } => !is_short(worker) || !is_short(name),
            Item::BrowserSetting { key, .. } => !is_short(key),
            Item::LearnedInstructions { .. } | Item::Memory { .. } => false,
        };
        if bad_name {
            return Some("has a name that can't be used here".into());
        }
        let Item::Skill { files, .. } = self else {
            return None;
        };
        if let Some(file) = files.iter().find(|file| !is_plain_path(&file.path)) {
            return Some(format!(
                "has a file in a place it can't have: {:?}",
                file.path
            ));
        }
        let places: HashSet<_> = files.iter().map(|file| file.path.to_lowercase()).collect();
        let inside_a_file = files.iter().any(|file| {
            let path = file.path.to_lowercase();
            path.match_indices('/')
                .any(|(end, _)| places.contains(&path[..end]))
        });
        if places.len() != files.len() || inside_a_file {
            return Some("has two files in one place".into());
        }
        (!files.iter().any(|file| file.path == "SKILL.md")).then(|| "has no SKILL.md".into())
    }
}

/// As `memory` takes the name of a rule. `learned` is its own.
fn is_rule_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c);
    (1..=64).contains(&name.len())
        && name.chars().all(plain)
        && !name.starts_with(['_', '-'])
        && name != "learned"
}

fn is_short(name: &str) -> bool {
    (1..=200).contains(&name.len()) && !name.chars().any(|c| c.is_control() || is_hidden(c))
}

/// Goes down only, and means the same on every system: no `..`, nothing
/// hidden, no drive, no name Windows keeps for itself.
pub fn is_plain_path(path: &str) -> bool {
    let plain = |part: &str| {
        let ok = |c: char| c.is_alphanumeric() || " ._-+@()[],=&'!".contains(c);
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let device = matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
        !part.is_empty()
            && !part.starts_with(['.', ' '])
            && !part.ends_with(['.', ' '])
            && part.chars().all(ok)
            && !device
    };
    path.len() <= 200 && path.split('/').count() <= 8 && path.split('/').all(plain)
}

/// One that is there and cannot be seen, or turns the reading direction around:
/// an instruction can hide behind it.
pub fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
        || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

/// The first line that looks as if it held a key or a password. Never complete:
/// the page says "looked for", not "has none".
pub fn line_with_secret(text: &str) -> Option<usize> {
    const STARTS: [&str; 17] = [
        "sk-",
        "sk_live_",
        "rk_live_",
        "ghp_",
        "gho_",
        "ghs_",
        "ghu_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xapp-",
        "AKIA",
        "ASIA",
        "AIza",
        "npm_",
        "eyJ",
    ];
    const NAMES: [&str; 7] = [
        "password", "passwd", "secret", "token", "api_key", "apikey", "api-key",
    ];
    let mixed = |word: &str| {
        word.len() >= 16
            && word.chars().any(|c| c.is_ascii_digit())
            && word.chars().any(|c| c.is_ascii_alphabetic())
    };
    let is_secret = |line: &str| {
        if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY") {
            return true;
        }
        let apart = |c: char| c.is_whitespace() || "\"'`<>(),;".contains(c);
        let words = || line.split(apart).filter(|word| !word.is_empty());
        let known = words()
            .flat_map(|word| word.rsplit(['=', ':']))
            .any(|word| STARTS.iter().any(|start| word.starts_with(start)) && mixed(word));
        // `https://somebody:password@host`
        let in_address = words().any(|word| {
            let host = word.split_once("://").map(|(_, rest)| rest);
            let who = host.and_then(|rest| rest.split(['/', '?']).next()?.rsplit_once('@'));
            who.is_some_and(|(who, _)| who.split_once(':').is_some_and(|(_, p)| !p.is_empty()))
        });
        let named = line.split_once(['=', ':']).is_some_and(|(name, value)| {
            let name = name.to_ascii_lowercase();
            let value = value.trim_matches(|c: char| apart(c));
            NAMES
                .iter()
                .any(|word| name.trim_end_matches(apart).ends_with(word))
                && !value.contains(char::is_whitespace)
                && !value.contains("://")
                && mixed(value)
        });
        known || in_address || named
    };
    text.lines().position(is_secret).map(|line| line + 1)
}

#[cfg(test)]
#[path = "mine_file_tests.rs"]
mod tests;
