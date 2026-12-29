//! Which chat a terminal belongs to.
//!
//! A terminal remembers the chat it was opened from, so the console can show
//! it again wherever that chat is open, whichever pane it started in. The chat
//! decides only what is SHOWN and offered. It must never decide what is
//! allowed: a caller can write any chat id into its input, so attach, adopt,
//! write and close keep to their own checks and never read it.

use iii_calling_chat::{Call, SESSION_STAMP, calling_chat};

/// The chat a terminal is opened from, by the rule every worker shares
/// (`crates/calling-chat`): what the harness says about the call, else the
/// `conversation_id` input.
///
/// Call it in the handler's task: a spawned one has no invocation.
pub(super) fn opened_from(input: Option<&str>) -> Option<String> {
    let call = iii_sdk::current_invocation();
    let stamp = call
        .as_ref()
        .and_then(|call| call.metadata.as_ref()?.get(SESSION_STAMP)?.as_str());
    calling_chat(Call {
        stamp,
        baggage: call.as_ref().and_then(|call| call.baggage.as_deref()),
        input,
    })
}

/// The chat this call comes from by the harness's word, `None` for a console
/// page, a person or a shell. Nothing a caller claims counts here.
pub(super) fn calling() -> Option<String> {
    opened_from(None)
}

/// Why no more terminals open, and where the running ones are: they outlive
/// the pane that showed them, so the ones in the way can be out of sight.
pub(super) fn limit_message<'a>(
    max: usize,
    holders: impl Iterator<Item = Option<&'a str>>,
    conversation_id: Option<&str>,
) -> String {
    let (mut here, mut other_chats, mut no_chat) = (0, 0, 0);
    for holder in holders {
        match holder {
            None => no_chat += 1,
            Some(_) if holder == conversation_id => here += 1,
            Some(_) => other_chats += 1,
        }
    }
    let held: Vec<String> = [
        (here, "in this chat"),
        (other_chats, "in other chats"),
        (no_chat, "outside any chat"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, place)| format!("{count} {place}"))
    .collect();
    let held = if held.is_empty() {
        String::new()
    } else {
        format!(": {}", held.join(", "))
    };
    let way_out = if other_chats > 0 {
        "Close one you no longer need; a chat's hidden terminals come back when you open the terminal there and it has none open."
    } else {
        "Close one you no longer need."
    };
    format!("terminal session limit reached ({max}){held}. {way_out}")
}

#[cfg(test)]
mod tests {
    use super::limit_message;

    #[test]
    fn the_limit_says_who_holds_the_terminals() {
        let holders = [Some("a"), Some("b"), Some("b"), None];
        assert_eq!(
            limit_message(4, holders.into_iter(), Some("a")),
            "terminal session limit reached (4): 1 in this chat, 2 in other chats, 1 outside any chat. \
             Close one you no longer need; a chat's hidden terminals come back when you open the terminal there and it has none open."
        );
        assert_eq!(
            limit_message(2, [Some("a"), Some("a")].into_iter(), Some("a")),
            "terminal session limit reached (2): 2 in this chat. Close one you no longer need."
        );
    }
}
