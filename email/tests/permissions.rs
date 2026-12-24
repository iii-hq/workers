//! What the two permission files say about this worker's events.

use email::events::new_mail::ON_NEW_MAIL_FN;
use email::watch::event::ON_EVENT_FN;
use serde_json::Value;

/// Whether a rule for `pattern`, in which `*` stands for anything, is about
/// `id`.
fn about(pattern: &str, id: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = id.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let Some(end) = parts.next_back() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else {
            return false;
        };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(end)
}

/// The rules that deny a call of `id`.
fn denials(file: &str, id: &str) -> Vec<String> {
    let file: Value = serde_yaml_ng::from_str(file).unwrap();
    let rules = file["rules"].as_array().unwrap();
    assert!(!rules.is_empty());
    let denied = rules.iter().filter_map(|rule| match rule {
        Value::String(rule) => rule.strip_prefix('!'),
        rule if rule["action"] == "deny" => rule["function"].as_str(),
        _ => None,
    });
    denied
        .filter(|pattern| about(pattern, id))
        .map(str::to_string)
        .collect()
}

#[test]
fn no_rule_denies_an_event_which_would_keep_a_chat_from_observing_it() {
    for file in [
        include_str!("../../iii-permissions.yaml"),
        include_str!("../iii-permissions.yaml"),
    ] {
        for event in [ON_NEW_MAIL_FN, ON_EVENT_FN] {
            assert_eq!(denials(file, event), Vec::<String>::new(), "{event}");
        }
        // The rules are read as they are meant.
        assert_eq!(denials(file, "email::state::get"), ["email::state::*"]);
    }
}

#[test]
fn a_pattern_is_about_what_its_stars_leave_open() {
    for (pattern, id, is) in [
        ("email::on-new-mail", "email::on-new-mail", true),
        ("email::on-new", "email::on-new-mail", false),
        ("email::*", "email::message::on-event", true),
        ("*::on-event", "email::message::on-event", true),
        ("*::message::*", "email::message::on-event", true),
        ("*::pty::*", "email::message::on-event", false),
        ("*", "email::on-new-mail", true),
    ] {
        assert_eq!(about(pattern, id), is, "{pattern} {id}");
    }
}
