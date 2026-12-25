//! The messages that the harness, or a worker, writes in a chat by itself. The model has to read them, so
//! they are `user` messages like the person's; only the origin of the entry tells them apart.

use serde_json::{Value, json};

/// The mark of what a worker tells the agent by itself (`options.worker_note` of `harness::send`): one
/// sentence that says it to the person. The harness refuses it to an agent.
const WORKER_NOTE: &str = "worker_note";

/// The mark of a message a worker, or a screen, wrote around the person's words (`options.person_text` of
/// `harness::send`): the words, which are all of it that is theirs.
const PERSON_TEXT: &str = "person_text";

/// What the harness puts on the origin of each. `harness::send` takes no origin, so no message that
/// somebody sends can have one.
const NOTES: [&str; 7] = [
    // An event the chat follows, a sub-agent that ended, an observer that is gone.
    "notification",
    // The skills it may load are others.
    "skill_update",
    // Its answer is not what was asked for.
    "validation",
    // Its answer was cut: it goes on from there.
    "resume",
    // Nobody answered its question in time.
    "ask_expired",
    // The person deleted the chat of a sub-agent.
    "deletion_operation_id",
    WORKER_NOTE,
];

/// The origin of a message that `worker` wrote by itself. `says` is one line, cut when it is long.
pub fn worker_note(worker: &str, says: &str) -> Option<Value> {
    let says = says.split_whitespace().collect::<Vec<_>>().join(" ");
    let says: String = says.chars().take(300).collect();
    (!says.is_empty()).then(|| json!({ WORKER_NOTE: says, "worker": worker }))
}

/// What a worker's own message says to the person: shown in place of the message, and as no word of theirs.
pub fn said_by_a_worker(origin: Option<&Value>) -> Option<&str> {
    origin?.get(WORKER_NOTE)?.as_str()
}

/// The origin of a message that has more in it than `words`, which are the person's.
pub fn around_the_persons(words: &str) -> Option<Value> {
    let words = words.trim();
    (!words.is_empty()).then(|| json!({ PERSON_TEXT: words }))
}

/// The person's words in a message with more in it: shown in its place, as theirs.
pub fn words_of_the_person(origin: Option<&Value>) -> Option<&str> {
    origin?.get(PERSON_TEXT)?.as_str()
}

/// Whether a `user` message with this origin is the person's: one that came as they wrote it has none.
pub fn is_the_persons(origin: Option<&Value>) -> bool {
    origin.is_none() || words_of_the_person(origin).is_some()
}

/// Whether the harness, or a worker by itself, wrote the message of an entry with this origin. False is
/// somebody's word, or one nobody can say whose it is: a turn's id alone is also on what the person
/// types in the terminal of an agent. Never told by the text, which anyone can copy.
pub fn harness_wrote(origin: Option<&Value>) -> bool {
    NOTES.iter().any(|note| {
        origin
            .and_then(|origin| origin.get(note))
            .is_some_and(|mark| mark == true || mark.is_string())
    })
}

/// `text` without the `iii-context` block on top of it (the control plane's, the Console's): what the
/// person wrote.
pub fn without_context(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("<iii-context ") else {
        return text;
    };
    // The block they write, and the one-line form of older ones.
    let end = rest
        .find("\n</iii-context>")
        .map(|at| at + "\n</iii-context>".len())
        .or_else(|| rest.find("/>").map(|at| at + 2));
    match end {
        Some(end) => rest[end..].trim_start_matches(['\r', '\n']),
        None => text,
    }
}

/// The id of the entry that brings the chat the answer to a question (`harness::ask`). The harness keeps
/// the key of that send for itself, so no message that somebody sends can have it.
pub fn answer_entry_id(session_id: &str, question_id: &str) -> String {
    let mut id = String::from("e_idem_");
    for byte in format!("ask:{session_id}/{question_id}").bytes() {
        match byte {
            b if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') => id.push(byte as char),
            _ => id.push_str(&format!("~{byte:02X}")),
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mark_of_the_harness_says_that_it_wrote_it() {
        for note in [
            json!({ "notification": true, "binding": "b1" }),
            json!({ "skill_update": true }),
            json!({ "turn_id": "t1", "validation": true }),
            json!({ "turn_id": "t1", "resume": true }),
            json!({ "ask_expired": true }),
            json!({ "deletion_operation_id": "op1" }),
            worker_note("iii-cloud", "It told\nyour agent.").unwrap(),
        ] {
            assert!(harness_wrote(Some(&note)), "{note}");
        }
        for other in [
            json!(null),
            json!({}),
            json!("skill_update"),
            json!({ "skill_update": false }),
            json!({ "skill_update": null }),
            json!({ "turn_id": "t1" }),
            json!({ "spawn": true }),
            json!({ "reaction": true }),
        ] {
            assert!(!harness_wrote(Some(&other)), "{other}");
        }
        let theirs = around_the_persons(" Ship it ").unwrap();
        assert!(!harness_wrote(Some(&theirs)) && is_the_persons(Some(&theirs)));
        assert_eq!(words_of_the_person(Some(&theirs)), Some("Ship it"));
        assert_eq!(around_the_persons(" "), None);
        assert!(!harness_wrote(None));
        let note = worker_note("iii-cloud", " It told\n your agent. ").unwrap();
        assert_eq!(said_by_a_worker(Some(&note)), Some("It told your agent."));
        assert_eq!(worker_note("iii-cloud", " \n"), None);
    }
}
