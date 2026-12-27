//! An agent's `session/request_permission` as the Chat's question card: the
//! card's request, the answers to the agent, and the person's answer that
//! `<ns>::harness::answer` carries back.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::elicitation::{MAX_DESCRIPTION_CHARS, MAX_WHY_CHARS};
use crate::wire;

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
/// A v2 request's question: its title and the tool call's.
const MAX_QUESTION_CHARS: usize = 300;

/// The card for one request, and the ACP option each label stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The `AskRequest` for `harness::ask::open`.
    pub request: Value,
    /// `(label, optionId)`, in the card's order.
    pub labels: Vec<(String, String)>,
    /// `(optionId, whether it allows)`, for the options whose kind says it.
    pub allows: Vec<(String, bool)>,
    /// The label that is the harness's own "always" (`limits.rs`), and what
    /// the harness keeps when the person picks it.
    here: Option<(String, Value)>,
}

impl Card {
    /// Adds the harness's own "always" after the agent's "once", which
    /// `once` names and is all the agent hears of it.
    pub(crate) fn offer_here(
        &mut self,
        label: &str,
        plain: Option<&str>,
        once: String,
        keep: Value,
    ) {
        let options = self.request["questions"][0]["options"].as_array_mut();
        let Some(options) = options.filter(|options| options.len() < MAX_OPTIONS) else {
            return;
        };
        let mut option = json!({"label": label});
        if let Some(plain) = plain {
            option["description"] = json!(single_line(plain, MAX_DESCRIPTION_CHARS));
        }
        options.insert(1, option);
        self.labels.insert(1, (label.to_string(), once));
        self.here = Some((label.to_string(), keep));
    }

    /// What the harness keeps, when `answer` picks its own "always".
    pub(crate) fn keeps(&self, answer: &AnswerRequest) -> Option<&Value> {
        let (label, keep) = self.here.as_ref()?;
        (choice(answer) == Some(label)).then_some(keep)
    }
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

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// False when no running turn of this agent waits for that question.
    pub delivered: bool,
    /// What the person decided, on a permission card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<PermissionDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PermissionDecision {
    Allow,
    Deny,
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
    let names: Vec<&str> = options
        .iter()
        .zip(&ids)
        .map(|(option, id)| {
            let name = option["name"].as_str().filter(|n| !n.trim().is_empty());
            name.unwrap_or(id)
        })
        .collect();
    let labels: Vec<(String, String)> = unique_labels(names.iter().copied())
        .into_iter()
        .zip(ids.iter().map(|id| id.to_string()))
        .collect();
    // Only ACP v2 has a request title: the agent's own question, under a key
    // only the v2 normalizer sets.
    let asked = params[wire::V2_TITLE]
        .as_str()
        .filter(|t| !t.trim().is_empty());
    let question = match (asked, title(params)) {
        (Some(asked), Some(call)) => single_line(&format!("{asked} {call}"), MAX_QUESTION_CHARS),
        (Some(asked), None) => single_line(asked, MAX_QUESTION_CHARS),
        (None, Some(call)) => call.to_string(),
        (None, None) => format!("{name} asks for permission"),
    };
    // A name cut to fit the label is shown whole under it.
    let shown: Vec<Value> = labels
        .iter()
        .zip(&names)
        .map(|((label, _), name)| match dropped(label, name) {
            Some(rest) => json!({"label": label, "description": rest}),
            None => json!({"label": label}),
        })
        .collect();
    // The agent knows only its options: a text typed beside them would reject.
    let mut request = json!({
        "questions": [{
            "header": "Permission", "question": question, "options": shown, "free_text": false,
        }],
        "about": {"class": "security"},
    });
    let why = params[wire::V2_DESCRIPTION]
        .as_str()
        .map(|d| single_line(d, MAX_WHY_CHARS));
    if let Some(why) = why.filter(|w| !w.is_empty()) {
        request["about"]["why"] = json!(why);
    }
    let allows = options
        .iter()
        .zip(&ids)
        .filter_map(|(option, id)| match option["kind"].as_str()? {
            "allow_once" | "allow_always" => Some((id.to_string(), true)),
            "reject_once" | "reject_always" => Some((id.to_string(), false)),
            _ => None,
        })
        .collect();
    Some(Card {
        request,
        labels,
        allows,
        here: None,
    })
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

/// The `optionId` of the request's first `allow_once` option.
pub fn allow_once_option(params: &Value) -> Option<String> {
    let options = params["options"].as_array()?;
    let allow = options.iter().find(|o| o["kind"] == "allow_once")?;
    allow["optionId"].as_str().map(str::to_string)
}

pub fn selected(option_id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option_id}})
}

pub fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// The label the person chose, unless they dismissed the card.
fn choice(answer: &AnswerRequest) -> Option<&String> {
    let first = answer.answers.first().filter(|_| !answer.dismissed)?;
    let choices = first.choices.as_ref().and_then(|c| c.first());
    first.choice.as_ref().or(choices)
}

/// The option whose label the person chose; anything else rejects, and
/// never allows on the person's behalf.
pub fn outcome_for(card: &Card, reject: Option<&str>, answer: &AnswerRequest) -> Value {
    let chosen =
        choice(answer).and_then(|choice| card.labels.iter().find(|(label, _)| label == choice));
    match (chosen, reject) {
        (Some((_, id)), _) => selected(id),
        (None, Some(reject)) => selected(reject),
        (None, None) => cancelled(),
    }
}

/// What an answer of [`outcome_for`] decided: `None` for an option whose kind
/// does not say whether it allows. No option at all is a denial.
pub fn decision_of(card: &Card, outcome: &Value) -> Option<PermissionDecision> {
    let chosen = outcome.pointer("/outcome/optionId").and_then(Value::as_str);
    let allowed = match chosen {
        Some(id) => card.allows.iter().find(|(of, _)| of == id)?.1,
        None => false,
    };
    Some(match allowed {
        true => PermissionDecision::Allow,
        false => PermissionDecision::Deny,
    })
}

/// The card labels for these names: each on one line, at most 80
/// characters ending in `…` when cut, and unique, a repeat getting ` (<n>)`
/// that no other name's own label uses.
pub(crate) fn unique_labels<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let natural: Vec<String> = names
        .into_iter()
        .map(|name| cut_line(name, MAX_LABEL_CHARS))
        .collect();
    let mut labels: Vec<String> = Vec::new();
    for label in &natural {
        let mut label = label.clone();
        if labels.contains(&label) {
            let stem = cut_line(&label, REPEATED_LABEL_CHARS);
            label = (2..)
                .map(|n| format!("{stem} ({n})"))
                .find(|candidate| !labels.contains(candidate) && !natural.contains(candidate))
                .expect("some number is free");
        }
        labels.push(label);
    }
    labels
}

/// `single_line`, ending in `…` within `max` when it cuts.
/// What `label` dropped of `name`, as a line that goes on from it
/// (`…<the rest>`), when the label does not hold the whole name.
pub(crate) fn dropped(label: &str, name: &str) -> Option<String> {
    let full = single_line(name, usize::MAX);
    let kept = label
        .chars()
        .zip(full.chars())
        .take_while(|(l, f)| l == f)
        .count();
    if kept == full.chars().count() {
        return None;
    }
    let rest: String = full.chars().skip(kept).collect();
    Some(cut_line(
        &format!("…{}", rest.trim_start()),
        MAX_DESCRIPTION_CHARS,
    ))
}

fn cut_line(text: &str, max: usize) -> String {
    let line = single_line(text, usize::MAX);
    match line.chars().count() > max {
        true => format!("{}…", single_line(&line, max - 1)),
        false => line,
    }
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
                               "options": [{"label": "Allow"}, {"label": "Reject"}], "free_text": false}],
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
    fn a_v1_request_with_a_title_and_description_gets_the_usual_card() {
        let mut request = allow_reject();
        let usual = card(&request, "Fake").unwrap();
        request["title"] = json!("Run command?");
        request["description"] = json!("It lists the files.");
        assert_eq!(card(&request, "Fake").unwrap(), usual);
    }

    #[test]
    fn a_v2_request_asks_its_title_with_the_tool_call_and_says_why() {
        let mut request = allow_reject();
        request["_v2Title"] = json!("Run command?");
        request["_v2Description"] = json!("It lists the files.");
        request["toolCall"]["title"] = json!("ls\n-la");
        let card = card(&request, "Fake").unwrap();
        assert_eq!(
            card.request,
            json!({
                "questions": [{"header": "Permission", "question": "Run command? ls -la",
                               "options": [{"label": "Allow"}, {"label": "Reject"}], "free_text": false}],
                "about": {"class": "security", "why": "It lists the files."},
            })
        );
        // No tool title: the title alone; a blank description gives no why.
        request["toolCall"] = json!({"toolCallId": "t1"});
        request["_v2Description"] = json!("  ");
        let card = super::card(&request, "Fake").unwrap();
        assert_eq!(card.request["questions"][0]["question"], "Run command?");
        assert_eq!(card.request["about"], json!({"class": "security"}));
        // The question is capped.
        request["toolCall"]["title"] = json!("x".repeat(400));
        let card = super::card(&request, "Fake").unwrap();
        let question = card.request["questions"][0]["question"].as_str().unwrap();
        assert_eq!(question.chars().count(), MAX_QUESTION_CHARS);
        assert!(question.starts_with("Run command? xxx"));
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

    /// The machine's history says what the person decided: it is the option's
    /// kind that tells, never its name.
    #[test]
    fn an_answer_says_whether_it_allowed_by_the_kind_of_its_option() {
        let options = vec![
            option("a", "Sure", "allow_once"),
            option("b", "Always", "allow_always"),
            option("c", "Allow nothing", "reject_once"),
            option("d", "Explain", "other"),
        ];
        let card = card(&params(options), "Fake").unwrap();
        let said = |item: Value, dismissed: bool| {
            let answer = answered(item, dismissed);
            decision_of(&card, &outcome_for(&card, Some("c"), &answer))
        };
        let choice = |label: &str| said(json!({ "choice": label }), false);
        use PermissionDecision::{Allow, Deny};
        assert_eq!(choice("Sure"), Some(Allow));
        assert_eq!(choice("Always"), Some(Allow));
        assert_eq!(choice("Allow nothing"), Some(Deny));
        assert_eq!(choice("Explain"), None);
        // Words that choose no option refuse, and so does a dismissed card.
        assert_eq!(said(json!({ "other": "Sure" }), false), Some(Deny));
        assert_eq!(said(json!({ "choice": "Sure" }), true), Some(Deny));
        assert_eq!(decision_of(&card, &cancelled()), Some(Deny));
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
        let (x79, x73) = ("x".repeat(79), "x".repeat(73));
        assert_eq!(
            labels(&card),
            [
                "Allow once",
                &format!("{x79}…"),
                &format!("{x73}… (2)"),
                "d"
            ]
        );
        assert!(card.labels.iter().all(|(l, _)| l.chars().count() <= 80));
    }

    #[test]
    fn a_cut_name_ends_in_an_ellipsis_and_its_description_goes_on_from_it() {
        let rule = format!(
            "Yes, and don't ask again for commands that start with `{}`",
            "e".repeat(60)
        );
        let other = format!("{rule} too");
        let card = card(
            &params(vec![
                option("allow_once", "Yes, proceed", "allow_once"),
                option("amend", &rule, "allow_always"),
                option("amend_too", &other, "allow_always"),
                option("cancel", "No", "reject_once"),
            ]),
            "Fake",
        )
        .unwrap();
        let cut: String = rule.chars().take(79).collect();
        let stem: String = rule.chars().take(73).collect();
        assert_eq!(
            card.request["questions"][0]["options"],
            json!([
                {"label": "Yes, proceed"},
                {"label": format!("{cut}…"), "description": format!("…{}", &rule[79..])},
                {"label": format!("{stem}… (2)"), "description": format!("…{}", &other[73..])},
                {"label": "No"},
            ])
        );
        for (label, id) in &card.labels {
            let pick = answered(json!({"header": "Permission", "choice": label}), false);
            assert_eq!(outcome_for(&card, None, &pick), selected(id));
        }
        // A description is cut too, with the same mark; a label that holds the whole name has none.
        assert_eq!(dropped(&"z".repeat(80), &"z".repeat(80)), None);
        assert_eq!(dropped("ab…", "ab   cd"), Some("…cd".into()));
        assert_eq!(dropped("Yes (2)", "Yes"), None);
        let long = "y".repeat(300);
        let card = super::card(
            &params(vec![
                option("a", &long, "allow_once"),
                option("r", "No", "reject_once"),
            ]),
            "Fake",
        )
        .unwrap();
        let description = card.request["questions"][0]["options"][0]["description"]
            .as_str()
            .unwrap();
        assert_eq!(
            description,
            format!("…{}…", "y".repeat(MAX_DESCRIPTION_CHARS - 2))
        );
    }

    #[test]
    fn the_cut_copy_of_two_identical_names_that_fit_gets_its_rest() {
        let name = "z".repeat(78);
        let card = card(
            &params(vec![
                option("a", &name, "allow_once"),
                option("b", &name, "allow_always"),
                option("r", "No", "reject_once"),
            ]),
            "Fake",
        )
        .unwrap();
        assert_eq!(
            card.request["questions"][0]["options"],
            json!([
                {"label": name},
                {"label": format!("{}… (2)", "z".repeat(73)), "description": "…zzzzz"},
                {"label": "No"},
            ])
        );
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
