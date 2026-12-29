//! Commands quoted in what no person wrote as one: the earlier messages, iii's
//! note, what was said aloud, and a message from another chat.
//!
//! An agent reads a prompt that starts with `/` as a command. Antigravity
//! (`agy`) runs one it knows wherever it stands in the prompt, as T3 Code found
//! (pingdotgg/t3code#64048), so a `/goal` somebody once wrote would start with
//! the earlier messages. An invisible character behind the slash keeps it a
//! word. Only the prompt gets it: the chat keeps its text, also where the agent
//! quotes the prompt ([`as_written`]).

use std::borrow::Cow;
use std::path::Path;

use serde_json::Value;

use crate::config::AgentEntry;

/// A word joiner: it shows nothing and breaks no line.
const JOINER: char = '\u{2060}';

/// Antigravity's own commands, known before the session lists any.
const ANTIGRAVITY: [&str; 11] = [
    "goal", "swarm", "teamwork", "compact", "schedule", "browser", "plan", "grill-me", "learn",
    "boost", "logout",
];

/// The commands an agent would run from the middle of a prompt.
pub(crate) struct Quoted {
    names: Vec<String>,
}

impl Quoted {
    /// None for an agent that reads a command only at the start. `listed` is
    /// what the agent listed so far (ACP `availableCommands`).
    pub(crate) fn of<'a>(
        entry: &AgentEntry,
        listed: impl IntoIterator<Item = &'a Value>,
    ) -> Option<Quoted> {
        let program = Path::new(&entry.command).file_name()?.to_str()?;
        if !matches!(program, "agy" | "agy.exe" | "agy.cmd") {
            return None;
        }
        let listed = listed
            .into_iter()
            .filter_map(|command| command["name"].as_str());
        let names = ANTIGRAVITY.into_iter().chain(listed);
        let names = names.map(|name| name.trim_start_matches('/').to_string());
        Some(Quoted {
            names: names.filter(|name| !name.is_empty()).collect(),
        })
    }

    /// `text` with none of the commands in it. A path or an address that only
    /// looks like one stays as it is.
    pub(crate) fn quiet(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        // Of the word so far: it has a slash that starts no command, it has the
        // parameters of an address, and it is in the `<id>` of a path.
        let (mut path, mut query, mut blank) = (false, false, false);
        for (at, c) in text.char_indices() {
            out.push(c);
            let closes = text[at + c.len_utf8()..].starts_with('/');
            if c == '<' && !closes && path && text[..at].ends_with('/') {
                blank = true;
                continue;
            }
            if c == '>' && blank {
                blank = false;
                continue;
            }
            if c == '/' {
                match self.starts(&text[at + 1..]) {
                    true if !in_path(&text[..at], path, query) => out.push(JOINER),
                    true => {}
                    false => path = true,
                }
            } else if !in_a_word(c) {
                (path, query, blank) = (false, false, false);
            } else if matches!(c, '?' | '&') {
                query = true;
            }
        }
        out
    }

    /// [`Quoted::quiet`] for a message: the command it starts with is what it
    /// was sent for, and stays one.
    pub(crate) fn quiet_after(&self, text: &str) -> String {
        match text.strip_prefix('/') {
            Some(rest) if self.starts(rest) => format!("/{}", self.quiet(rest)),
            _ => self.quiet(text),
        }
    }

    /// Whether `rest`, what follows a slash, is a command's name and no longer
    /// word.
    fn starts(&self, rest: &str) -> bool {
        self.names.iter().any(|name| {
            let mut rest = rest.chars();
            let named = name.chars().all(|n| {
                rest.next()
                    .is_some_and(|c| c.to_lowercase().eq(n.to_lowercase()))
            });
            named
                && match rest.next() {
                    Some('.' | '_') => !rest.next().is_some_and(is_letter),
                    Some(c) => !is_letter(c) && c != '/' && c != '-',
                    None => true,
                }
        })
    }
}

/// What the agent says after `before`, without the character: it may quote what
/// it was sent, and nobody would see why a copied command does nothing.
pub(crate) fn as_written<'a>(before: &str, said: &'a str) -> Cow<'a, str> {
    if !said.contains(JOINER) {
        return Cow::Borrowed(said);
    }
    let mut last = before.chars().next_back();
    let mut kept = said.to_string();
    kept.retain(|c| {
        let ours = c == JOINER && last == Some('/');
        if !ours {
            last = Some(c);
        }
        !ours
    });
    Cow::Owned(kept)
}

/// Whether the slash after `before` goes on with a path or an address.
fn in_path(before: &str, path: bool, query: bool) -> bool {
    let Some(last) = before.chars().next_back() else {
        return false;
    };
    let ends_in_letter = |text: &str| text.chars().next_back().is_some_and(is_letter);
    match last {
        // A tool's input is JSON, where a line's end is a `\n` of two characters.
        'n' | 'r' | 't' if is_escaped(before) => false,
        '/' | '\\' => true,
        // `./plan`, `../plan` and `…/plan`, not the end of a sentence.
        '.' | '…' => {
            let before = before.trim_end_matches(['.', '…']);
            path || !(ends_in_letter(before) || before.ends_with([')', ']', '}']))
        }
        // `~/plan`, not the end of ~~struck~~ text.
        '~' if !before.ends_with("~~") => true,
        // `C:/plan`.
        ':' if is_drive(before) => true,
        // `?next=/plan`.
        '=' if query => true,
        '(' | '[' | '{' => false,
        // `[slug]/plan`.
        ')' | ']' | '}' | '_' | '%' | '-' => {
            path || ends_in_letter(before.trim_end_matches([')', ']', '}', '_', '%', '-']))
        }
        c => path || is_letter(c),
    }
}

/// The last character of `text` belongs to a backslash before it.
fn is_escaped(text: &str) -> bool {
    let before = &text[..text.len() - 1];
    (before.len() - before.trim_end_matches('\\').len()) % 2 == 1
}

fn is_drive(text: &str) -> bool {
    let mut back = text.chars().rev().skip(1);
    back.next().is_some_and(|c| c.is_ascii_alphabetic()) && !back.next().is_some_and(is_letter)
}

/// A letter or a digit, also with an accent of its own.
fn is_letter(c: char) -> bool {
    c.is_alphanumeric() || ('\u{300}'..='\u{36f}').contains(&c)
}

/// What a path or an address is written with, the slash aside.
fn in_a_word(c: char) -> bool {
    is_letter(c) || "!#$%&()*+,-.:;=?@[]_{}~…".contains(c)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::check_agent;
    use crate::history::{EARLIER_CLOSE, EARLIER_OPEN, FRAMING, strip_iii};
    use crate::turn::iii_cli_note_before_context;

    fn quoted(command: &str, listed: &[Value]) -> Option<Quoted> {
        let entry = check_agent("k", &json!({"command": command})).unwrap();
        Quoted::of(&entry, listed)
    }

    fn agy() -> Quoted {
        quoted("agy", &[]).unwrap()
    }

    /// `/goal` as the prompt has it.
    fn joined(text: &str) -> String {
        text.replace("/!", "/\u{2060}")
    }

    // Prevents: a command that starts because somebody once wrote it.
    #[test]
    fn a_quoted_command_is_only_a_word() {
        // `/!` marks where the character goes.
        for text in [
            "/!goal",
            "/!goal ship it",
            "please /!plan this",
            "one\n/!compact\ntwo",
            "\u{2028}/!goal\u{2029}/!plan\u{85}/!learn",
            "\u{a0}/!goal \u{feff}/!goal \u{200b}/!goal",
            "\"/!goal\" '/!goal' `/!goal` “/!goal”",
            "(/!goal) [/!goal] {/!goal} </!goal>",
            "**/!goal** ~~/!goal~~ _/!goal_",
            "/!goal,/!plan;/!learn",
            "/!goal. /!goal! /!goal? /!goal: x /!goal...",
            "run:/!goal x=/!goal why?/!goal and&/!goal",
            "Done./!goal",
            "<b>x</b>/!goal",
            "/!GOAL /!Grill-Me",
            "{\"command\":\"echo a\\n/!goal\\n/!plan\"}",
            "src/a.ts, /!goal",
            "src/(/!goal)",
            "a/b </!goal> wait…/!goal (done)…/!goal",
            "<b>src/</b>/!goal src/</!goal>",
        ] {
            let plain = text.replace("/!", "/");
            assert_eq!(agy().quiet(&plain), joined(text), "{text}");
        }
    }

    // Prevents: a path or an address the agent can't open any more.
    #[test]
    fn a_path_and_an_address_stay_whole() {
        for text in [
            "src/plan",
            "/plan/x",
            "/home/me/plan",
            "./plan ../plan ../../plan ~/plan",
            "C:/plan C:\\x/plan \\\\host/plan",
            "C:\\\\new/plan D:\\\\n/plan",
            "https://example.com/goal",
            "https://example.com/a/goal?x=1#top",
            "https://example.com/?next=/plan&back=/goal",
            "?next=/plan",
            "/users/<id>/plan https://example.com/<org>/plan?x=1",
            "…/plan /users/ab…/plan",
            "example.com:8080/plan",
            "app/[slug]/plan [slug]/plan (group)/plan {id}/plan",
            "a/$1/plan a/*/plan a/@b/plan my_/plan 100%/plan",
            "ordner/größe/plan gro\u{308}/plan 計画/plan",
            "/plan.md /plan-b /plan_b /plans /goalkeeper /plan2",
            "and/or either/goal",
            "file:///plan //plan",
            "no command at all",
            "",
        ] {
            assert_eq!(agy().quiet(text), text, "{text}");
        }
    }

    #[test]
    fn what_the_session_lists_counts_too() {
        let listed = [
            json!({"name": "review"}),
            json!({"name": "/plan-b"}),
            json!({"name": "日報"}),
            json!({"name": "/"}),
            json!({"description": "no name"}),
        ];
        let quoted = quoted("/opt/agy", &listed).unwrap();
        assert_eq!(
            quoted.quiet("/review /plan-b /plan-c /日報 / /goal"),
            joined("/!review /!plan-b /plan-c /!日報 / /!goal")
        );
        assert_eq!(agy().quiet("/review"), "/review");
    }

    #[test]
    fn only_antigravity_gets_it() {
        for command in ["agy", "/opt/bin/agy", "agy.exe", "agy.cmd"] {
            assert!(quoted(command, &[]).is_some(), "{command}");
        }
        for command in ["opencode", "codex-acp", "agy-other", "/agy/opencode"] {
            assert!(quoted(command, &[]).is_none(), "{command}");
        }
    }

    #[test]
    fn only_the_command_a_message_starts_with_stays_one() {
        for (text, sent) in [
            ("/goal then /plan", "/goal then /!plan"),
            ("/goal", "/goal"),
            ("/goal,/plan", "/goal,/!plan"),
            ("/srv/app: I ran /plan", "/srv/app: I ran /!plan"),
            ("/other /plan", "/other /!plan"),
            (" /goal", " /!goal"),
            ("then /goal", "then /!goal"),
        ] {
            assert_eq!(agy().quiet_after(text), joined(sent), "{text}");
        }
    }

    // Prevents: the character kept in the chat, where a later agent gets it.
    #[test]
    fn what_the_agent_quotes_is_as_it_was_written() {
        for (before, said, kept) in [
            ("", "/\u{2060}goal and /\u{2060}plan", "/goal and /plan"),
            ("try /", "\u{2060}goal", "goal"),
            ("try", "\u{2060}goal", "\u{2060}goal"),
            ("", "a\u{2060}b", "a\u{2060}b"),
            ("/", "goal", "goal"),
        ] {
            assert_eq!(as_written(before, said), kept, "{before}{said}");
        }
    }

    // Prevents: the note or the earlier messages shown as the person's words
    // when a chat reads them back from the agent's session.
    #[test]
    fn what_iii_added_is_still_found() {
        let idle = std::time::Duration::from_secs(900);
        let note = iii_cli_note_before_context(idle, None, Some("Use /goal here."));
        let earlier = format!("{FRAMING}\n{EARLIER_OPEN}\nUser: /plan it\n{EARLIER_CLOSE}\n");
        let sent = agy().quiet(&format!("{note}\n{earlier}"));
        assert_eq!(sent.matches(JOINER).count(), 2);
        assert_eq!(strip_iii(&format!("{sent}/goal mine")), "/goal mine");
        // The note says nothing that is taken for a command.
        let note = iii_cli_note_before_context(idle, None, None);
        assert_eq!(agy().quiet(&note), note);
    }
}
