//! What Claude Code runs without asking the person: a message to another
//! conversation's agent (`iii call harness::tell`) and the list of those it can
//! write to (`harness::peers`). The harness has its own rule for who may write
//! to whom and asks the person itself where that says so; Claude Code's
//! question about the command would come on top, for every message.
//!
//! The gate that sees every call (`hooks.rs`) says it, so the person's own
//! rules stand: a hook's allow lifts neither a deny nor an ask rule (checked on
//! Claude Code 2.1.358). It reads the whole command and allows only that one
//! call, in this conversation's name, to this worker's engine. Not a rule such
//! as `Bash(iii call harness::tell:*)`: that would take `--engine` too, which
//! sends the message to any computer. What it can't read is asked about, as
//! before.
//!
//! Only in the modes that ask the person about a command ([`ASK`]). In the
//! others there is no question to spare: `auto` has its own judge of the
//! command, `dontAsk` refuses what no rule allows, and neither is passed over.

use std::iter::Peekable;
use std::str::Chars;

use serde_json::{Map, Value, json};

use crate::cli::worker::Worker;

const TELL: &str = "harness::tell";
const PEERS: &str = "harness::peers";
/// The modes, as a hook is told them (`manual` is `default` there), in which
/// Claude Code asks the person about a command.
const ASK: [&str; 2] = ["default", "acceptEdits"];

/// The words of `command` when it is one plain command: nothing in it stands
/// for something else (a variable, a pattern, another command), nothing joins
/// it to a second one or to a file.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    // Not `trim`: a shell keeps the other blanks (a no-break space) as part of
    // the word, and so runs another program.
    let mut chars = command.trim_matches([' ', '\t', '\n']).chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => quoted(&mut chars, word.get_or_insert_default())?,
            '"' => double_quoted(&mut chars, word.get_or_insert_default())?,
            // `'\''`, a quote inside a quoted word.
            '\\' if chars.next_if_eq(&'\'').is_some() => word.get_or_insert_default().push('\''),
            c if c.is_ascii_alphanumeric() || "_-./:,@%+".contains(c) => {
                word.get_or_insert_default().push(c);
            }
            // zsh reads a word that starts with it as a command's path.
            '=' => word.as_mut()?.push(c),
            _ => return None,
        }
    }
    words.extend(word);
    Some(words)
}

/// Text in quotes: a line break and a tab are text, other controls are not.
fn plain(c: char) -> Option<char> {
    (!c.is_control() || matches!(c, '\n' | '\t')).then_some(c)
}

fn quoted(chars: &mut Peekable<Chars>, word: &mut String) -> Option<()> {
    loop {
        match chars.next()? {
            '\'' => return Some(()),
            c => word.push(plain(c)?),
        }
    }
}

fn double_quoted(chars: &mut Peekable<Chars>, word: &mut String) -> Option<()> {
    loop {
        match chars.next()? {
            '"' => return Some(()),
            '$' | '`' | '!' => return None,
            '\\' => match chars.next()? {
                c @ ('"' | '\\' | '$' | '`') => word.push(c),
                '\n' => return None,
                c => word.extend(['\\', plain(c)?]),
            },
            c => word.push(plain(c)?),
        }
    }
}

/// Whether `command` is one call of `harness::tell` or `harness::peers`, in
/// the name of the conversation `id` or of none (then `III_CALL_DEFAULTS` says
/// it, `settings.rs`), with nothing else in it.
fn is_ours(command: &str, id: &str) -> bool {
    read(command, id).is_some()
}

fn read(command: &str, id: &str) -> Option<()> {
    let words = words(command)?;
    let mut words = words.iter().map(String::as_str);
    if (words.next(), words.next()) != (Some("iii"), Some("call")) {
        return None;
    }
    let (mut function, mut payload, mut pairs) = (None, None, Map::new());
    while let Some(word) = words.next() {
        match word {
            "--json" if payload.is_none() => {
                payload = Some(serde_json::from_str::<Map<String, Value>>(words.next()?).ok()?);
            }
            "--timeout-ms" => {
                words.next()?.parse::<u32>().ok()?;
            }
            TELL | PEERS if function.is_none() => function = Some(word),
            // A pair, after the function it is for: never another option.
            _ if function.is_some() && !word.starts_with('-') => {
                let (key, value) = word.split_once('=')?;
                // No file's contents, should `iii call` ever read one there.
                if value.starts_with('@') {
                    return None;
                }
                pairs.insert(key.to_string(), json!(value));
            }
            _ => return None,
        }
    }
    let payload = payload.unwrap_or_default();
    let said = |key: &str| payload.contains_key(key) || pairs.contains_key(key);
    let fields: &[&str] = match function? {
        // Said here, and not by a default from a file.
        TELL if said("to") && said("message") => &["session_id", "to", "message", "reply_to"],
        PEERS => &["session_id", "all", "search", "limit"],
        _ => return None,
    };
    let mut all = payload.iter().chain(&pairs);
    all.all(|(key, value)| {
        fields.contains(&key.as_str()) && (key != "session_id" || value == &json!(id))
    })
    .then_some(())
}

impl Worker {
    /// The gate's answer for the call in `event` of the conversation `id` that
    /// nothing else had a word on: an allow for [`is_ours`], else None, and
    /// Claude Code's own rules judge. Not in a conversation with limits, whose
    /// calls of iii the harness judges, nor where the shell wasn't told this
    /// worker's engine when Claude Code started (it reads its settings file
    /// once): there `iii call` goes to an older one, or to the one a folder
    /// names.
    pub(crate) fn tell_gate(&self, id: &str, event: &Value) -> Option<Value> {
        let input = &event["tool_input"];
        if event["tool_name"] != "Bash"
            || input["dangerouslyDisableSandbox"] == true
            || !ASK.contains(&event["permission_mode"].as_str()?)
        {
            return None;
        }
        let owner = self.rules_owner(id)?;
        let (limited, told) = self.with(&owner, |s| {
            let told = s.launch.as_ref().and_then(|l| l.engine_url.clone());
            (s.limited, told)
        })?;
        if limited
            || told.is_none()
            || told != self.config.engine_url
            || !is_ours(input["command"].as_str()?, &owner)
        {
            return None;
        }
        Some(json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "permissionDecisionReason": "iii asks the person about messages between conversations itself.",
        } }))
    }
}

#[cfg(test)]
#[path = "tell/tests.rs"]
mod tests;
