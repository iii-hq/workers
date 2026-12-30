//! An agent's `session/request_permission` as the Chat's question card: the
//! card's request, the answers to the agent, and the person's answer that
//! `<ns>::harness::answer` carries back.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::elicitation::{MAX_DESCRIPTION_CHARS, MAX_FORM_OPTIONS, MAX_WHY_CHARS};
use crate::rpc::Inbound;
use crate::wire;

pub const ASK_OPEN_FN: &str = "harness::ask::open";
pub const ASK_WITHDRAW_FN: &str = "harness::ask::withdraw";
/// The card waits for `harness::ask::open` this long; else the request is declined.
pub const ASK_OPEN_TIMEOUT_MS: u64 = 10_000;
/// The card's own limits, from the harness's `ask.rs`.
pub(crate) const MIN_OPTIONS: usize = 2;
pub(crate) const MAX_OPTIONS: usize = 4;
const MAX_LABEL_CHARS: usize = 80;
/// An option's name fits its label and the line under it, with a `…` at the
/// end of the one and the start of the other.
const MAX_NAME_CHARS: usize = REPEATED_LABEL_CHARS + MAX_DESCRIPTION_CHARS - 2;
/// Leaves room for ` (<n>)` within `MAX_LABEL_CHARS`.
const REPEATED_LABEL_CHARS: usize = 74;
/// What a card asks about is there whole, or there is no card: a person can't
/// say yes to what they can't read.
const MAX_QUESTION_CHARS: usize = 20_000;
/// The same for the address and the message of an MCP server.
const MAX_MCP_CHARS: usize = 2_048;
/// Of what a line in the transcript names, its start and its end each.
const BRIEF_CHARS: usize = 300;

/// The agent's session and the id of the tool call it asked about.
pub(crate) type Asker = [Value; 2];

/// The card for one request, and the ACP option each label stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The `AskRequest` for `harness::ask::open`.
    pub request: Value,
    /// `(label, optionId)`, in the card's order.
    pub labels: Vec<(String, String)>,
    /// The option ids that allow, for once or for good.
    yes: Vec<String>,
    /// What the request is about.
    of: Asker,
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
        // Nobody should say yes for good to what they can't read.
        if plain.is_some_and(|plain| plain.chars().count() > MAX_DESCRIPTION_CHARS) {
            return;
        }
        let mut option = json!({"label": label});
        if let Some(plain) = plain {
            option["description"] = json!(single_line(plain, MAX_DESCRIPTION_CHARS));
        }
        options.insert(1, option);
        self.labels.insert(1, (label.to_string(), once));
        self.here = Some((label.to_string(), keep));
    }

    /// What `outcome`, the answer to the agent, says no to, if it is a no.
    pub(crate) fn declined(&self, outcome: &Value) -> Option<Asker> {
        let id = outcome.pointer("/outcome/optionId");
        let yes = self.yes.iter().any(|yes| id == Some(&json!(yes)));
        (!yes).then(|| self.of.clone())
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

#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// False when no running turn of this agent waits for that question.
    pub delivered: bool,
}

/// Whether only the person can answer the request, whatever `auto_allow`
/// says: it asks them something, or an MCP server does.
pub fn needs_person(params: &Value) -> bool {
    is_question(params) || from_mcp_server(params)
}

/// A question sent as a permission request, its choices as options: the
/// call's id says so (Antigravity), or there are several `allow_once`
/// options and no way to refuse.
fn is_question(params: &Value) -> bool {
    let options = params["options"].as_array();
    let kinds = || {
        let options = options.into_iter().flatten();
        options.filter_map(|o| o["kind"].as_str())
    };
    call_id_starts(params, "interaction_")
        || (kinds().filter(|kind| *kind == "allow_once").count() > 1
            && !kinds().any(|kind| kind.starts_with("reject")))
}

/// A form or a link an MCP server sends the person, as Codex's adapter hands
/// it on: a link by its call's id, a form by its server and MCP's three
/// answers. The approval of an MCP tool's call is none of these.
fn from_mcp_server(params: &Value) -> bool {
    let answers = |id: &str| {
        let mut options = params["options"].as_array().into_iter().flatten();
        options.any(|o| o["optionId"] == id)
    };
    let form = params["toolCall"]["rawInput"]["serverName"].is_string()
        && ["accept", "decline", "cancel"].into_iter().all(answers);
    let asks = is_mcp_link(params) || form;
    asks && params.pointer("/_meta/is_mcp_tool_approval") != Some(&json!(true))
}

fn is_mcp_link(params: &Value) -> bool {
    call_id_starts(params, "elicitation-")
}

fn call_id_starts(params: &Value, with: &str) -> bool {
    let id = params["toolCall"]["toolCallId"].as_str();
    id.is_some_and(|id| id.starts_with(with))
}

/// What an MCP server says to its form or link, a link's address first.
/// `None` when that, or the address, can't be shown whole.
fn mcp_why(params: &Value) -> Option<String> {
    let input = &params["toolCall"]["rawInput"];
    let said = |key: &str| single_line(input[key].as_str().unwrap_or_default(), usize::MAX);
    let server = cut_line(&said("serverName"), MAX_LABEL_CHARS);
    let message = said("description");
    if message.chars().count() > MAX_MCP_CHARS {
        return None;
    }
    let mut why = [server, message]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    if is_mcp_link(params) {
        let address = input["url"].as_str().filter(|url| {
            // A character that can't be seen, or looks like another, would
            // show the person another address than the server's.
            (1..=MAX_MCP_CHARS).contains(&url.len()) && url.bytes().all(|b| b.is_ascii_graphic())
        })?;
        why = match why.is_empty() {
            true => address.to_string(),
            false => format!("{address} ({why})"),
        };
    }
    Some(why)
}

/// One `security` question whose options are the request's, or `None` when
/// it has fewer than two. With more than four, the first of each kind; a
/// question keeps its choices, up to twelve, and has no card with more.
/// `name` is the agent's, for a tool call with no title.
pub fn card(params: &Value, name: &str) -> Option<Card> {
    let all = params["options"].as_array().into_iter().flatten();
    // One that holds for good is left out when the card can't show all of it.
    let whole = |option: &&Value| {
        let name = option["name"].as_str().unwrap_or_default();
        option["kind"] != "allow_always" || name.chars().count() <= MAX_NAME_CHARS
    };
    let mut options: Vec<&Value> = all.filter(whole).collect();
    if is_question(params) {
        if options.len() > MAX_FORM_OPTIONS {
            return None;
        }
    } else if options.len() > MAX_OPTIONS {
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
    let question = question(params).unwrap_or_else(|| format!("{name} asks for permission"));
    if question.chars().count() > MAX_QUESTION_CHARS {
        return None;
    }
    let yes = options
        .iter()
        .zip(&ids)
        .filter(|(option, _)| {
            option["kind"]
                .as_str()
                .is_some_and(|k| k.starts_with("allow"))
        })
        .map(|(_, id)| id.to_string())
        .collect();
    // A name cut to fit the label is shown whole under it.
    let options: Vec<Value> = labels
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
            "header": "Permission", "question": question, "options": options, "free_text": false,
        }],
        "about": {"class": "security"},
    });
    let why = match from_mcp_server(params) {
        true => Some(mcp_why(params)?),
        false => params[wire::V2_DESCRIPTION]
            .as_str()
            .map(|d| cut_line(d, MAX_WHY_CHARS)),
    };
    if let Some(why) = why.filter(|w| !w.is_empty()) {
        request["about"]["why"] = json!(why);
    }
    Some(Card {
        request,
        labels,
        yes,
        of: asker(params),
        here: None,
    })
}

/// Whose request `params` is, and about which call.
fn asker(params: &Value) -> Asker {
    ["/sessionId", "/toolCall/toolCallId"].map(|at| params.pointer(at).cloned().unwrap_or_default())
}

/// Whether `message` begins something new after the no to `no`: a tool call or
/// a request of the same session or of the conversation's own, `own`. A
/// sub-agent that works on beside it, and the declined call itself, don't.
pub(crate) fn goes_on(message: &Inbound, own: &str, no: &Asker) -> bool {
    let now = match message {
        Inbound::Request { params, .. } => asker(params),
        Inbound::Notification { params, .. }
            if params.pointer("/update/sessionUpdate") == Some(&json!("tool_call")) =>
        {
            ["/sessionId", "/update/toolCallId"]
                .map(|at| params.pointer(at).cloned().unwrap_or_default())
        }
        _ => return false,
    };
    (now[0] == no[0] || now[0] == own) && now != *no
}

/// The title of the tool call the agent asks about, when it has one.
pub fn title(params: &Value) -> Option<&str> {
    let title = params.pointer("/toolCall/title").and_then(Value::as_str);
    title.filter(|t| !t.trim().is_empty())
}

/// What the card asks, whole.
fn question(params: &Value) -> Option<String> {
    // Only ACP v2 has a request title: the agent's own question, under a key
    // only the v2 normalizer sets.
    let asked = params[wire::V2_TITLE]
        .as_str()
        .filter(|t| !t.trim().is_empty());
    match (asked, title(params)) {
        (Some(asked), Some(call)) => Some(single_line(&format!("{asked} {call}"), usize::MAX)),
        (Some(asked), None) => Some(single_line(asked, usize::MAX)),
        (None, call) => call.map(str::to_string),
    }
}

/// How long the request's question is, when that is too long for a card.
pub(crate) fn too_long(params: &Value) -> Option<usize> {
    let chars = question(params)?.chars().count();
    (chars > MAX_QUESTION_CHARS).then_some(chars)
}

/// `text` for a line in the transcript: a long one without its middle.
pub(crate) fn brief(text: &str) -> String {
    let more = text.chars().count().saturating_sub(2 * BRIEF_CHARS);
    if more == 0 {
        return text.to_string();
    }
    let start: String = text.chars().take(BRIEF_CHARS).collect();
    let end: String = text.chars().skip(BRIEF_CHARS + more).collect();
    format!("{start} … ({more} more characters) … {end}")
}

/// The `optionId` of the request's first `reject_once` option.
pub fn reject_option(params: &Value) -> Option<String> {
    let options = params["options"].as_array()?;
    let reject = options.iter().find(|o| o["kind"] == "reject_once")?;
    reject["optionId"].as_str().map(str::to_string)
}

/// The `optionId` of the request's first `allow_once` option. Only the person
/// chooses an `allow_always`: it holds beyond the request, and with some
/// agents beyond the chat.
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

/// `single_line`, ending in `…` within `max` when it cuts.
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
    fn a_yes_for_good_nobody_can_read_whole_is_not_offered() {
        let options = |chars: usize| {
            let request = json!({"toolCall": {"title": "ls"}, "options": [
                {"optionId": "once", "name": "Allow", "kind": "allow_once"},
                {"optionId": "always", "name": "a".repeat(chars), "kind": "allow_always"},
                {"optionId": "no", "name": "n".repeat(chars), "kind": "reject_once"},
            ]});
            let card = super::card(&request, "Fake").unwrap();
            card.request["questions"][0]["options"].clone()
        };
        let fits = options(MAX_NAME_CHARS);
        assert_eq!(fits.as_array().unwrap().len(), 3);
        let rest = fits[1]["description"].as_str().unwrap();
        assert!(!rest.ends_with('…'), "all of it is there: {rest}");
        let over = options(MAX_NAME_CHARS + 1);
        let labels: Vec<&str> = over
            .as_array()
            .unwrap()
            .iter()
            .map(|o| &o["label"].as_str().unwrap()[..1])
            .collect();
        assert_eq!(labels, ["A", "n"]);

        let mut card = super::card(
            &json!({"options": [
                {"optionId": "once", "name": "Allow", "kind": "allow_once"},
                {"optionId": "no", "name": "Deny", "kind": "reject_once"},
            ]}),
            "Fake",
        )
        .unwrap();
        card.offer_here(
            "Always here",
            Some(&"p".repeat(201)),
            "once".into(),
            json!({}),
        );
        assert_eq!(
            card.request["questions"][0]["options"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        card.offer_here("Always here", Some("Runs ls."), "once".into(), json!({}));
        assert_eq!(
            card.request["questions"][0]["options"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn a_line_in_the_transcript_names_a_long_command_by_its_start_and_end() {
        assert_eq!(brief("ls -la"), "ls -la");
        let long = brief(&format!("echo {}; rm -rf x", "x".repeat(1000)));
        assert!(
            long.starts_with("echo xxx") && long.ends_with("x; rm -rf x"),
            "{long}"
        );
        assert!(long.contains("(415 more characters)"), "{long}");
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
        // One nobody can read whole is no question.
        let of = |chars: usize| {
            let mut request = request.clone();
            request["toolCall"]["title"] = json!("x".repeat(chars));
            request
        };
        let whole = of(MAX_QUESTION_CHARS - "Run command? ".len());
        let card = super::card(&whole, "Fake").unwrap();
        let question = card.request["questions"][0]["question"].as_str().unwrap();
        assert_eq!(question.chars().count(), MAX_QUESTION_CHARS);
        assert_eq!(too_long(&whole), None);
        let more = of(MAX_QUESTION_CHARS);
        assert!(super::card(&more, "Fake").is_none());
        assert_eq!(too_long(&more), Some(MAX_QUESTION_CHARS + 13));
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
    fn only_an_allow_once_is_answered_for_the_person() {
        let mixed = params(vec![
            option("r", "Reject", "reject_once"),
            option("aa", "Always", "allow_always"),
            option("a1", "Allow", "allow_once"),
            option("a2", "Allow too", "allow_once"),
        ]);
        assert_eq!(allow_once_option(&mixed).as_deref(), Some("a1"));
        let always = params(vec![
            option("r", "Reject", "reject_once"),
            option("aa", "Always", "allow_always"),
        ]);
        assert_eq!(allow_once_option(&always), None);
        assert_eq!(allow_once_option(&params(vec![])), None);
        assert_eq!(allow_once_option(&json!({})), None);
    }

    /// `n` choices, with no way to refuse.
    fn choices(n: usize) -> Value {
        let choice = |i| option(&format!("c{i}"), &format!("Choice {i}"), "allow_once");
        params((1..=n).map(choice).collect())
    }

    #[test]
    fn a_question_needs_the_person_and_an_approval_does_not() {
        assert!(needs_person(&choices(2)));
        // One option, or a way to refuse: an approval.
        assert!(!needs_person(&choices(1)));
        assert!(!needs_person(&allow_reject()));
        // Codex's extra permissions: two ways to allow once, and a no.
        let permissions = params(vec![
            option("turn", "Yes, for this turn", "allow_once"),
            option("strict", "Yes, with review", "allow_once"),
            option("session", "Yes, for this session", "allow_always"),
            option("no", "No", "reject_once"),
        ]);
        assert!(!needs_person(&permissions));
        assert_eq!(allow_once_option(&permissions).as_deref(), Some("turn"));

        let mut named = allow_reject();
        named["toolCall"]["toolCallId"] = json!("interaction_7");
        assert!(needs_person(&named));
        assert!(!needs_person(&json!({})));
    }

    #[test]
    fn a_question_keeps_up_to_twelve_choices() {
        for n in [5, 12] {
            let card = card(&choices(n), "Fake").unwrap();
            assert_eq!(card.labels.len(), n);
            assert_eq!(card.request["questions"][0]["free_text"], false);
            assert_eq!(
                card.request["questions"][0]["options"][n - 1]["label"],
                format!("Choice {n}")
            );
        }
        assert_eq!(card(&choices(13), "Fake"), None);
    }

    /// What an MCP server asks, as Codex's adapter sends it.
    fn mcp(call: Value) -> Value {
        json!({
            "toolCall": call,
            "options": [
                option("accept", "Allow", "allow_once"),
                option("allow_session", "Allow for this session", "allow_always"),
                option("decline", "Deny", "reject_once"),
                option("cancel", "Cancel", "reject_once"),
            ],
        })
    }

    fn mcp_link(url: &str) -> Value {
        mcp(json!({
            "toolCallId": "elicitation-1", "kind": "fetch", "title": "MCP server requests to open a URL",
            "rawInput": {"serverName": "docs", "description": "Sign in\nto go on.", "url": url},
        }))
    }

    #[test]
    fn what_an_mcp_server_asks_needs_the_person_and_its_tools_approval_does_not() {
        let form = mcp(json!({
            "toolCallId": "mcp-1", "kind": "other", "title": "Question from MCP server",
            "rawInput": {"serverName": "docs", "description": "Delete all pages?"},
        }));
        assert!(needs_person(&form));
        // Another agent's approval may have the same three answers.
        let mut other = form.clone();
        other["toolCall"]["rawInput"] = json!({"command": "ls"});
        assert!(!needs_person(&other));
        let shown = card(&form, "Codex").unwrap();
        assert_eq!(shown.request["about"]["why"], "docs: Delete all pages?");
        assert_eq!(shown.request["questions"][0]["free_text"], false);
        // Shown whole, or not at all.
        let mut long = form.clone();
        let text = "x".repeat(MAX_MCP_CHARS);
        long["toolCall"]["rawInput"]["description"] = json!(text);
        let shown = card(&long, "Codex").unwrap();
        assert_eq!(shown.request["about"]["why"], format!("docs: {text}"));
        long["toolCall"]["rawInput"]["description"] = json!(format!("{text}x"));
        assert_eq!(card(&long, "Codex"), None);
        assert!(needs_person(&long));
        assert!(needs_person(&mcp_link("https://example.com")));

        // The approval of a tool's call.
        let mut approval = params(vec![
            option("allow_once", "Allow", "allow_once"),
            option("allow_always", "Always allow", "allow_always"),
            option("cancel", "Cancel", "reject_once"),
        ]);
        approval["_meta"] = json!({"is_mcp_tool_approval": true});
        assert!(!needs_person(&approval));
        // A link with an approval's options is still a link.
        let mut link = mcp_link("https://example.com");
        link["options"] = approval["options"].clone();
        assert!(needs_person(&link));
        for mark in [json!(false), json!("true"), Value::Null] {
            link["_meta"] = json!({"is_mcp_tool_approval": mark});
            assert!(needs_person(&link), "{mark}");
        }
    }

    #[test]
    fn a_links_card_shows_its_whole_address_or_there_is_none() {
        let long = format!("https://example.com/{}", "x".repeat(MAX_MCP_CHARS - 20));
        for url in ["https://example.com/sign-in?for=docs", &long] {
            let card = card(&mcp_link(url), "Codex").unwrap();
            assert_eq!(
                card.request["about"]["why"],
                format!("{url} (docs: Sign in to go on.)")
            );
        }
        let hidden = "https://example.com/\u{202e}moc.elpmaxe";
        for url in ["", "https://example.com/a b", hidden, &format!("{long}x")] {
            assert_eq!(card(&mcp_link(url), "Codex"), None, "{url}");
        }
        let mut none = mcp_link("");
        none["toolCall"]["rawInput"] = json!({"serverName": "docs"});
        assert_eq!(card(&none, "Codex"), None);
        assert!(needs_person(&none));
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

    #[test]
    fn only_something_new_of_the_same_or_the_own_session_goes_on_after_a_no() {
        let call = |session: &str, kind: &str, id: &str| Inbound::Notification {
            method: "session/update".into(),
            params: json!({"sessionId": session, "update": {"sessionUpdate": kind, "toolCallId": id}}),
        };
        let asks = |session: &str, id: &str| Inbound::Request {
            id: json!(1),
            method: "session/request_permission".into(),
            params: json!({"sessionId": session, "toolCall": {"toolCallId": id}}),
        };
        let no = |session: &str| [json!(session), json!("t1")];
        let cases = [
            ("own", call("own", "tool_call", "t2"), true),
            ("own", asks("own", "t2"), true),
            ("child", call("child", "tool_call", "t2"), true),
            ("child", call("own", "tool_call", "t1"), true),
            // The declined call itself, and one that works on beside it.
            ("own", call("own", "tool_call", "t1"), false),
            ("own", call("own", "tool_call_update", "t2"), false),
            ("own", call("child", "tool_call", "t2"), false),
            ("own", asks("child", "t2"), false),
            ("own", Inbound::Fence(1), false),
        ];
        for (declined, message, goes) in cases {
            assert_eq!(
                goes_on(&message, "own", &no(declined)),
                goes,
                "{declined} {message:?}"
            );
        }
    }
}
