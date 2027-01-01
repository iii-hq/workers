//! Which of the two ways Claude Code runs a conversation: as a background
//! session (`bg.rs`), or over its input and output (this folder).

use serde::{Deserialize, Serialize};

/// `harness.connection` of the worker's configuration, and what a conversation
/// ran on last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    #[default]
    Background,
    Stream,
}

impl Way {
    pub fn is_background(&self) -> bool {
        *self == Self::Background
    }
}

/// What a conversation's next message does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// It runs as it did.
    Stay(Way),
    /// It runs as it did, though the setting says otherwise by now: something
    /// still runs in it, and Claude Code opens a session only once.
    Held(Way),
    /// It moves here, in the same Claude session, once the old one has let go.
    Move(Way),
}

/// `ran`: how the conversation ran, `None` for one that has no session yet.
/// `at_work`: a turn, a command in the background, a sub-agent or a wake-up
/// belongs to its running Claude Code and would end with it.
pub fn next(setting: Way, ran: Option<Way>, at_work: bool) -> Next {
    match ran {
        None => Next::Move(setting),
        Some(ran) if ran == setting => Next::Stay(ran),
        Some(ran) if at_work => Next::Held(ran),
        Some(_) => Next::Move(setting),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a command that runs in the background ended by a setting
    // somebody changed, or a session opened twice.
    #[test]
    fn a_conversation_moves_only_while_nothing_runs_in_it() {
        use Way::{Background, Stream};
        for (setting, ran) in [(Stream, Background), (Background, Stream)] {
            assert_eq!(next(setting, Some(ran), true), Next::Held(ran));
            assert_eq!(next(setting, Some(ran), false), Next::Move(setting));
            for at_work in [true, false] {
                assert_eq!(next(ran, Some(ran), at_work), Next::Stay(ran));
            }
            assert_eq!(next(setting, None, false), Next::Move(setting));
        }
    }
}
