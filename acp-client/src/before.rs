//! What a person should know of an agent before their first message to it.
//! `harness::describe` says it, the harness passes it on, and the ADE shows it
//! in its model picker and above the composer.

use serde_json::{Value, json};

use crate::builtin::Builtin;
use crate::config::AgentEntry;

/// One or two plain sentences that name the agent, with a page to read more
/// on (`https` only). The harness leaves out one of more than 400 characters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Notice {
    pub text: &'static str,
    pub url: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Before {
    pub notice: Option<Notice>,
    /// The agent can't ask before a step, so it takes no message in a chat on
    /// Manual or Auto. This only says so: the turn is what refuses.
    pub full_only: bool,
}

impl Before {
    pub const NONE: Before = Before {
        notice: None,
        full_only: false,
    };

    /// What `entry`'s row in `table` says, when `entry` is that built-in, or
    /// the agent of iii's own that it runs: a person's own entry may run
    /// anything.
    pub fn of(table: &[Builtin], entry: &AgentEntry) -> Before {
        let installed = entry.installed.as_ref();
        if let Some(adapter) = installed.and_then(|i| i.adapter.as_ref()) {
            return adapter.before;
        }
        let row = table.iter().find(|r| entry.builtin && r.key == entry.key);
        row.map_or(Before::NONE, |r| r.before)
    }

    /// Adds it to a `harness::describe` answer. What isn't so is left out, as
    /// a harness that doesn't know the fields ignores them.
    pub fn tell(self, answer: &mut Value) {
        if let Some(Notice { text, url }) = self.notice {
            answer["notice"] = json!({"text": text});
            if let Some(url) = url {
                answer["notice"]["url"] = json!(url);
            }
        }
        if self.full_only {
            answer["full_only"] = json!(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtin::BUILTINS;

    fn told(before: Before) -> Value {
        let mut answer = json!({"id": "acp-made-up"});
        before.tell(&mut answer);
        answer
    }

    #[test]
    fn only_what_is_so_is_said() {
        assert_eq!(told(Before::NONE), json!({"id": "acp-made-up"}));
        let notice = Notice {
            text: "Made-up runs on your own account.",
            url: None,
        };
        let bare = Before {
            notice: Some(notice),
            full_only: false,
        };
        assert_eq!(
            told(bare),
            json!({"id": "acp-made-up", "notice": {"text": "Made-up runs on your own account."}})
        );
        let all = Before {
            notice: Some(Notice {
                url: Some("https://example.com/plans"),
                ..notice
            }),
            full_only: true,
        };
        assert_eq!(
            told(all),
            json!({
                "id": "acp-made-up",
                "notice": {"text": "Made-up runs on your own account.", "url": "https://example.com/plans"},
                "full_only": true,
            })
        );
    }

    /// The harness drops a longer or an unsafe one whole, so nobody would see it.
    #[test]
    fn what_the_built_ins_say_is_what_the_harness_takes() {
        for row in BUILTINS {
            let Some(notice) = row.before.notice else {
                continue;
            };
            let length = notice.text.chars().count();
            assert!((1..=400).contains(&length), "{}: {length}", row.key);
            assert!(
                notice.url.is_none_or(|url| url.starts_with("https://")),
                "{}",
                row.key
            );
        }
    }
}
