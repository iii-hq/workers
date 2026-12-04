//! An agent's `session/request_permission` as the Chat's question card: the
//! card's request, the answers to the agent, and the person's answer that
//! `<ns>::harness::answer` carries back.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ASK_OPEN_FN: &str = "harness::ask::open";
pub const ASK_WITHDRAW_FN: &str = "harness::ask::withdraw";
/// The card waits for `harness::ask::open` this long; else the request is declined.
pub const ASK_OPEN_TIMEOUT_MS: u64 = 10_000;
/// The card's own limits, from the harness's `ask.rs`.
pub(crate) const MIN_OPTIONS: usize = 2;
pub(crate) const MAX_OPTIONS: usize = 4;
const MAX_LABEL_CHARS: usize = 80;
/// Leaves room for ` (<n>)` within `MAX_LABEL_CHARS`.
const REPEATED_LABEL_CHARS: usize = 74;

/// The card for one request, and the ACP option each label stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The `AskRequest` for `harness::ask::open`.
    pub request: Value,
    /// `(label, optionId)`, in the card's order.
    pub labels: Vec<(String, String)>,
}

/// The person's answer, as the harness hands it to `<ns>::harness::answer`.
// No `deny_unknown_fields`: the engine adds `_caller_worker_id`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerRequest {
    pub session_id: String,
    pub turn_id: String,
    pub question_id: String,
    #[serde(default)]
    pub answers: Vec<AnswerItem>,
    #[serde(default)]
    pub answer_text: Option<String>,
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerItem {
    #[serde(default)]
    pub header: String,
    pub choice: Option<String>,
    pub choices: Option<Vec<String>>,
    pub other: Option<String>,
    pub skipped: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// False when no running turn of this agent waits for that question.
    pub delivered: bool,
}

/// One `security` question whose options are the request's, or `None` when
/// it has fewer than two. With more than four, the first of each kind.
/// `name` is the agent's, for a tool call with no title.
pub fn card(params: &Value, name: &str) -> Option<Card> {
    let all = params["options"].as_array().into_iter().flatten();
    let mut options: Vec<&Value> = all.collect();
    if options.len() > MAX_OPTIONS {
        let mut kinds = Vec::new();
        options.retain(|o| {
            let kind = &o["kind"];
            let first = !kinds.contains(&kind);
            kinds.push(kind);
            first
        });
        options.truncate(MAX_OPTIONS);
    }
    if options.len() < MIN_OPTIONS {
        return None;
    }
    let ids: Vec<&str> = options
        .iter()
        .map(|o| o["optionId"].as_str().unwrap_or_default())
        .collect();
    let names = options.iter().zip(&ids).map(|(option, id)| {
        let name = option["name"].as_str().filter(|n| !n.trim().is_empty());
        name.unwrap_or(id)
    });
    let labels: Vec<(String, String)> = unique_labels(names)
        .into_iter()
        .zip(ids.iter().map(|id| id.to_string()))
        .collect();
    let question = match title(params) {
        Some(title) => title.to_string(),
        None => format!("{name} asks for permission"),
    };
    let options: Vec<Value> = labels.iter().map(|(l, _)| json!({"label": l})).collect();
    let request = json!({
        "questions": [{"header": "Permission", "question": question, "options": options}],
        "about": {"class": "security"},
    });
    Some(Card { request, labels })
}

/// The title of the tool call the agent asks about, when it has one.
pub fn title(params: &Value) -> Option<&str> {
    let title = params.pointer("/toolCall/title").and_then(Value::as_str);
    title.filter(|t| !t.trim().is_empty())
}

/// The `optionId` of the request's first `reject_once` option.
pub fn reject_option(params: &Value) -> Option<String> {
    let options = params["options"].as_array()?;
    let reject = options.iter().find(|o| o["kind"] == "reject_once")?;
    reject["optionId"].as_str().map(str::to_string)
}

/// The `optionId` of the request's first `allow_once` option, else of its
/// first `allow_always` option.
pub fn allow_option(params: &Value) -> Option<String> {
    let options = params["options"].as_array()?;
    let allow = ["allow_once", "allow_always"]
        .iter()
        .find_map(|kind| options.iter().find(|o| o["kind"] == *kind))?;
    allow["optionId"].as_str().map(str::to_string)
}

pub fn selected(option_id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option_id}})
}

pub fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// The option whose label the person chose; anything else rejects, and
/// never allows on the person's behalf.
pub fn outcome_for(card: &Card, reject: Option<&str>, answer: &AnswerRequest) -> Value {
    let first = answer.answers.first();
    let choice = first.and_then(|a| {
        let choices = a.choices.as_ref().and_then(|c| c.first());
        a.choice.as_ref().or(choices)
    });
    let chosen = choice
        .filter(|_| !answer.dismissed)
        .and_then(|choice| card.labels.iter().find(|(label, _)| label == choice));
    match (chosen, reject) {
        (Some((_, id)), _) => selected(id),
        (None, Some(reject)) => selected(reject),
        (None, None) => cancelled(),
    }
}

/// The card labels for these names: each on one line, at most 80
/// characters, and unique, a repeat getting ` (<n>)` that no other name's
/// own label uses.
pub(crate) fn unique_labels<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let natural: Vec<String> = names
        .into_iter()
        .map(|name| single_line(name, MAX_LABEL_CHARS))
        .collect();
    let mut labels: Vec<String> = Vec::new();
    for label in &natural {
        let mut label = label.clone();
        if labels.contains(&label) {
            let stem = single_line(&label, REPEATED_LABEL_CHARS);
            label = (2..)
                .map(|n| format!("{stem} ({n})"))
                .find(|candidate| !labels.contains(candidate) && !natural.contains(candidate))
                .expect("some number is free");
        }
        labels.push(label);
    }
    labels
}

/// On one line with no control characters, trimmed, at most `max` characters.
pub(crate) fn single_line(text: &str, max: usize) -> String {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    line.trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(id: &str, name: &str, kind: &str) -> Value {
        json!({"optionId": id, "name": name, "kind": kind})
    }

    fn params(options: Vec<Value>) -> Value {
        json!({"sessionId": "fake-1", "toolCall": {"toolCallId": "t1", "title": "Run ls"}, "options": options})
    }

    fn allow_reject() -> Value {
        params(vec![
            option("allow", "Allow", "allow_once"),
            option("reject", "Reject", "reject_once"),
        ])
    }

    fn labels(card: &Card) -> Vec<&str> {
        card.labels.iter().map(|(l, _)| l.as_str()).collect()
    }

    fn answered(item: Value, dismissed: bool) -> AnswerRequest {
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
            "answers": [item], "dismissed": dismissed,
        }))
        .unwrap()
    }

    #[test]
    fn a_request_becomes_one_security_question_with_the_option_names() {
        let card = card(&allow_reject(), "Fake").unwrap();
        assert_eq!(labels(&card), ["Allow", "Reject"]);
        assert_eq!(
            card.request,
            json!({
                "questions": [{"header": "Permission", "question": "Run ls",
                               "options": [{"label": "Allow"}, {"label": "Reject"}]}],
                "about": {"class": "security"},
            })
        );
        let untitled = json!({"options": allow_reject()["options"]});
        let card = super::card(&untitled, "Fake").unwrap();
        assert_eq!(
            card.request["questions"][0]["question"],
            "Fake asks for permission"
        );
    }

    #[test]
    fn more_than_four_options_keep_the_first_of_each_kind() {
        let card = card(
            &params(vec![
                option("a1", "Allow", "allow_once"),
                option("a2", "Allow too", "allow_once"),
                option("aa", "Always", "allow_always"),
                option("r1", "Reject", "reject_once"),
                option("r2", "Reject too", "reject_once"),
                option("ra", "Never", "reject_always"),
            ]),
            "Fake",
        )
        .unwrap();
        let ids: Vec<&str> = card.labels.iter().map(|(_, id)| id.as_str()).collect();
        assert_eq!(ids, ["a1", "aa", "r1", "ra"]);
        assert_eq!(labels(&card), ["Allow", "Always", "Reject", "Never"]);
    }

    #[test]
    fn labels_are_single_line_unique_and_at_most_80_chars() {
        let long = "x".repeat(100);
        let card = card(
            &params(vec![
                option("a", "Allow\nonce ", "allow_once"),
                option("b", &long, "allow_always"),
                option("c", &long, "reject_once"),
                option("d", "", "reject_always"),
            ]),
            "Fake",
        )
        .unwrap();
        let x74 = "x".repeat(74);
        assert_eq!(
            labels(&card),
            ["Allow once", &"x".repeat(80), &format!("{x74} (2)"), "d"]
        );
        assert!(card.labels.iter().all(|(l, _)| l.chars().count() <= 80));
    }

    #[test]
    fn a_repeat_never_takes_a_label_another_name_has() {
        assert_eq!(
            unique_labels(["Yes", "Yes", "Yes (2)"]),
            ["Yes", "Yes (3)", "Yes (2)"]
        );
    }

    #[test]
    fn control_characters_become_spaces() {
        assert_eq!(single_line("a\tb\u{1b}[31mc\u{7}", 80), "a b [31mc");
    }

    #[test]
    fn one_option_is_not_a_card() {
        let one = params(vec![option("no", "No", "reject_once")]);
        assert_eq!(card(&one, "Fake"), None);
        assert_eq!(reject_option(&one).as_deref(), Some("no"));
        assert_eq!(card(&json!({}), "Fake"), None);
    }

    #[test]
    fn allow_option_prefers_allow_once_then_allow_always() {
        let mixed = params(vec![
            option("r", "Reject", "reject_once"),
            option("aa", "Always", "allow_always"),
            option("a1", "Allow", "allow_once"),
            option("a2", "Allow too", "allow_once"),
        ]);
        assert_eq!(allow_option(&mixed).as_deref(), Some("a1"));
        let always = params(vec![
            option("r", "Reject", "reject_once"),
            option("aa", "Always", "allow_always"),
            option("ra", "Never", "reject_always"),
        ]);
        assert_eq!(allow_option(&always).as_deref(), Some("aa"));
        let rejects = params(vec![
            option("r", "Reject", "reject_once"),
            option("ra", "Never", "reject_always"),
        ]);
        assert_eq!(allow_option(&rejects), None);
        assert_eq!(allow_option(&params(vec![])), None);
        assert_eq!(allow_option(&json!({})), None);
    }

    #[test]
    fn answers_map_to_option_ids() {
        let request = allow_reject();
        let card = card(&request, "Fake").unwrap();
        let reject = reject_option(&request);
        let reject = reject.as_deref();
        let allow = answered(json!({"header": "Permission", "choice": "Allow"}), false);
        assert_eq!(outcome_for(&card, reject, &allow), selected("allow"));
        let multi = answered(json!({"header": "Permission", "choices": ["Allow"]}), false);
        assert_eq!(outcome_for(&card, reject, &multi), selected("allow"));
        let dismissed = answered(json!({"header": "Permission", "choice": "Allow"}), true);
        assert_eq!(outcome_for(&card, reject, &dismissed), selected("reject"));
        let other = answered(json!({"header": "Permission", "other": "maybe"}), false);
        assert_eq!(outcome_for(&card, reject, &other), selected("reject"));
        assert_eq!(outcome_for(&card, None, &other), cancelled());
    }
}
