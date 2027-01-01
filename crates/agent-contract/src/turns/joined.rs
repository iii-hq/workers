//! A message that joins a turn as it ends. The agent may have said its first
//! reply already, so the turn can hold one reply for each message.

use crate::Step;
use anyhow::{Result, bail, ensure};
use serde_json::Value;

/// The replies of the turn, in order.
#[derive(Debug, PartialEq)]
pub(super) enum Replies<'a> {
    /// It joined before the agent had said anything: one answers both.
    Together(&'a Value),
    Each(&'a Value, &'a Value),
}

impl<'a> Replies<'a> {
    /// Each reply beside the text the script expects of it.
    pub fn zip(self, step: &'a Step) -> Vec<(&'a Value, &'a str)> {
        match self {
            Self::Together(row) => vec![(row, &step.then)],
            Self::Each(first, second) => vec![(first, &step.expect), (second, &step.then)],
        }
    }
}

/// No message may be left without a reply, and none may get two.
pub(super) fn replies<'a>(rows: &'a [Value], turn: &str) -> Result<Replies<'a>> {
    let talk: Vec<(&str, &Value)> = rows
        .iter()
        .filter_map(|row| Some((row["message"]["role"].as_str()?, row)))
        .filter(|(role, _)| matches!(*role, "user" | "assistant"))
        .collect();
    let roles: Vec<&str> = talk.iter().map(|(role, _)| *role).collect();
    let found = match roles[..] {
        ["user", "user", "assistant"] => Replies::Together(talk[2].1),
        ["user", "assistant", "user", "assistant"] => Replies::Each(talk[1].1, talk[3].1),
        ["user", "assistant", "user"] => bail!("the message joined but got no reply"),
        _ => bail!("expected one reply after each message, got {roles:?}"),
    };
    ensure!(
        talk.iter()
            .filter(|(role, _)| *role == "assistant")
            .all(|(_, row)| row["origin"]["turn_id"] == turn),
        "a reply names another turn than the one the message joined"
    );
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(roles: &[&str]) -> Vec<Value> {
        let row = |(n, role): (usize, &&str)| match *role {
            "user" => json!({"entry_id":format!("e_{n}"),"message":{"role":"user"}}),
            role => {
                json!({"entry_id":format!("e_{n}"),"origin":{"turn_id":"t"},"message":{"role":role}})
            }
        };
        roles.iter().enumerate().map(row).collect()
    }

    #[test]
    fn every_message_gets_one_reply_after_it() {
        let each = rows(&["user", "assistant", "user", "assistant"]);
        assert_eq!(
            replies(&each, "t").unwrap(),
            Replies::Each(&each[1], &each[3])
        );
        let together = rows(&["user", "user", "assistant"]);
        assert_eq!(
            replies(&together, "t").unwrap(),
            Replies::Together(&together[2])
        );
        assert!(replies(&each, "other").is_err());
        for wrong in [
            &["user", "assistant", "user"][..],
            &["user", "user"],
            &["user", "assistant", "user", "assistant", "assistant"],
            &["user", "assistant", "assistant", "user"],
            &["user", "user", "assistant", "assistant"],
        ] {
            assert!(replies(&rows(wrong), "t").is_err(), "{wrong:?}");
        }
    }
}
