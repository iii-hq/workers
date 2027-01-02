use super::*;
use crate::writing::prompt::{CUT, EARLIER_CUT};

fn prompt(kind: &str, rules: Rules, previous: Option<&str>) -> String {
    title_prompt(kind, &rules, MAX_TITLE_CHARS, previous)
}

#[test]
fn a_title_is_read_from_the_answer_and_cleaned() {
    for (answer, title) in [
        (r#"{"title": "Fix login redirect"}"#, "Fix login redirect"),
        (
            "Sure:\n```json\n{\"title\": \"\\\"Rechnung  Mai\\\"\"}\n```",
            "Rechnung Mai",
        ),
        (r#"{"title": "Buy milk."}"#, "Buy milk"),
        (r#"{"title": "'a' vs 'b'"}"#, "'a' vs 'b'"),
        (r#"{"title": "Sorry note for Ana"}"#, "Sorry note for Ana"),
        (
            r#"{"title": "Sorry, I can't come Friday"}"#,
            "Sorry, I can't come Friday",
        ),
        (
            r#"{"title": "I can't help falling in love"}"#,
            "I can't help falling in love",
        ),
        (
            r#"{"title": "I'm unable to attend Friday"}"#,
            "I'm unable to attend Friday",
        ),
        (
            r#"{"title": "As an airline pilot: rest rules"}"#,
            "As an airline pilot: rest rules",
        ),
    ] {
        assert_eq!(
            read_title(answer, MAX_TITLE_CHARS).as_deref(),
            Some(title),
            "{answer}"
        );
    }
    for answer in [
        "",
        "I can't help with that.",
        r#"{"title": "  "}"#,
        r#"{"title": "title"}"#,
        r#"{"title": 3}"#,
        r#"{"title": "I can’t help with that."}"#,
        r#"{"title": "I can't help you"}"#,
        r#"{"title": "I cannot assist."}"#,
        r#"{"title": "Sorry, I cannot help with that"}"#,
        r#"{"title": "I'm sorry, but I can't assist with this"}"#,
        r#"{"title": "As an AI, I have no title"}"#,
        r#"{"title": "As an AI language model I can't"}"#,
        r#"{"name": "x"}"#,
        "} {",
    ] {
        assert_eq!(read_title(answer, MAX_TITLE_CHARS), None, "{answer}");
    }
}

#[test]
fn a_long_title_is_cut_between_words() {
    let title = clean(&"word ".repeat(30), MAX_TITLE_CHARS);
    assert!(title.ends_with("word…"), "{title}");
    assert!(title.chars().count() <= MAX_TITLE_CHARS);
    let title = clean(&"語".repeat(80), MAX_TITLE_CHARS);
    assert_eq!(title.chars().count(), MAX_TITLE_CHARS);
    assert_eq!(clean("word", 1), "…");
}

#[test]
fn a_long_text_keeps_its_start_and_end() {
    let message = title_message(&format!("START{}END", "é".repeat(20_000)));
    assert!(message.contains("<<<\nSTART") && message.contains("END\n>>>"));
    assert!(message.contains(CUT));
    assert!(message.chars().count() < MAX_TEXT_CHARS + 100);
}

#[test]
fn a_conversation_never_loses_its_middle() {
    let whole = "é".repeat(MAX_TEXT_CHARS);
    let message = conversation_message(&whole);
    assert!(message.contains(&whole) && !message.contains("truncated"));

    let message = conversation_message(&format!("START{whole}END"));
    assert!(message.contains(EARLIER_CUT) && message.contains("END\n>>>"));
    assert!(!message.contains("START"));
}

#[test]
fn the_persons_title_rules_replace_the_built_in_ones_and_the_style_joins_them() {
    assert!(prompt("capture", Rules::default(), None).contains("2 to 4 words"));
    let own = Rules {
        instructions: Some("Always in Latin".into()),
        ..Rules::default()
    };
    let own = prompt("capture", own, None);
    assert!(own.ends_with("Always in Latin") && !own.contains("2 to 4 words"));
    let style = Rules {
        style: Some("No jargon".into()),
        ..Rules::default()
    };
    let style = prompt("capture", style, None);
    assert!(style.ends_with("No jargon") && style.contains("2 to 4 words"));
}

#[test]
fn a_chat_has_rules_of_its_own() {
    let chat = prompt(CHAT, Rules::default(), None);
    assert!(chat.contains("PR 8588 takeover"));
    assert!(!prompt("capture", Rules::default(), None).contains("PR 8588 takeover"));
}

#[test]
fn a_previous_title_is_checked_against_the_conversation() {
    let again = prompt(CHAT, Rules::default(), Some("Fix \"login\""));
    assert!(again.contains(r#"The previous title was "Fix \"login\""."#));
    assert!(again.contains("USER messages") && again.contains("Keep the previous title unchanged"));
}
