//! Claude Code's questions as the Chat's question cards (`harness::ask::open`),
//! and the person's answer back in the shape Claude Code reads.
//!
//! AskUserQuestion and the card agree closely: 1 to 4 questions, each with a
//! header, the question, 2 to 4 options (label and description) and a
//! multi-select flag; both add a free-text "other" choice themselves. The card
//! limits a label to 80 characters, so each card label remembers the label
//! Claude wrote.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::cli::js;

const MAX_QUESTIONS: usize = 4;
const MAX_OPTIONS: usize = 4;
const MAX_LABEL: usize = 80;
const MAX_HEADER: usize = 40;
/// The harness's `MAX_PREVIEW_CHARS`. Counted here in UTF-16 units, never
/// fewer than characters, so a preview cut to it always fits.
const MAX_PREVIEW: usize = 4_000;

/// A question card and, per question, each label it shows with the label Claude wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The `harness::ask::open` request: `{ questions, about }`.
    pub request: Value,
    /// Per question, (shown label, Claude's original label), in option order.
    pub labels: Vec<Vec<(String, String)>>,
}

/// At most `max` characters, cut before a trailing space.
fn cut(text: &str, max: usize) -> String {
    if js::utf16_len(text) > max {
        format!("{}…", js::trim_end(js::utf16_prefix(text, max - 1)))
    } else {
        text.to_string()
    }
}

/// One line, at most `max` characters, cut before a trailing space.
fn one_line(text: &str, max: usize) -> String {
    cut(&js::one_line(text), max)
}

/// An option's preview as Claude wrote it (markdown, so its lines stay), cut
/// to what a card takes; None when there is nothing to show. A harness from
/// before previews ignores the field.
fn option_preview(option: &Value) -> Option<String> {
    let preview = js::trim_end(option.get("preview")?.as_str()?);
    // The harness's own idea of blank, which is wider than JavaScript's.
    (!preview.trim().is_empty()).then(|| cut(preview, MAX_PREVIEW))
}

/// Labels on one line, at most 80 characters and unique within the question.
fn unique_labels<'a>(labels: impl Iterator<Item = Option<&'a Value>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in labels {
        let raw = js::or_empty(raw);
        let mut label = one_line(&raw, MAX_LABEL);
        if label.is_empty() {
            label = "—".into();
        }
        let mut n = 2;
        while out.contains(&label) {
            label = format!("{} ({n})", one_line(&raw, MAX_LABEL - 5));
            n += 1;
        }
        out.push(label);
    }
    out
}

/// A header on one line, at most 40 characters, without a colon and not one
/// of `taken`: the Android and Apple apps answer one `Header: answer` line
/// per question, so two questions with one header would read as one in
/// `answers_from_message`, and a colon would end the header early there.
fn unique_header(raw: &str, taken: &[String]) -> String {
    let mut base = one_line(&raw.replace(':', " "), MAX_HEADER);
    if base.is_empty() {
        base = "Question".into();
    }
    let mut header = base.clone();
    let mut n = 2;
    while taken.contains(&header) {
        header = format!("{} ({n})", one_line(&base, MAX_HEADER - 5));
        n += 1;
    }
    header
}

/// The card for AskUserQuestion's `questions`, or None when they do not fit one
/// (no question, or a question with fewer than two options): Claude Code then
/// asks in the terminal.
pub fn question_card(questions: &Value) -> Option<Card> {
    let list = js::array(Some(questions));
    let list = &list[..list.len().min(MAX_QUESTIONS)];
    if list.is_empty() {
        return None;
    }
    let mut card_questions = Vec::new();
    let mut labels = Vec::new();
    let mut headers: Vec<String> = Vec::new();
    for q in list {
        let options = js::array(q.get("options"));
        let options = &options[..options.len().min(MAX_OPTIONS)];
        if options.len() < 2 || js::trim(&js::or_empty(q.get("question"))).is_empty() {
            return None;
        }
        let shown = unique_labels(options.iter().map(|o| o.get("label")));
        labels.push(
            shown
                .iter()
                .zip(options)
                .map(|(label, o)| {
                    let original = match o.get("label") {
                        None | Some(Value::Null) => label.clone(),
                        Some(v) => js::to_string(v),
                    };
                    (label.clone(), original)
                })
                .collect::<Vec<_>>(),
        );
        let header = unique_header(&js::or_empty(q.get("header")), &headers);
        headers.push(header.clone());
        let card_options: Vec<Value> = shown
            .iter()
            .zip(options)
            .map(|(label, o)| {
                let mut option = json!({ "label": label });
                let description = js::or_empty(o.get("description"));
                if !js::trim(&description).is_empty() {
                    option["description"] = Value::String(one_line(&description, 300));
                }
                if let Some(preview) = option_preview(o) {
                    option["preview"] = Value::String(preview);
                }
                option
            })
            .collect();
        card_questions.push(json!({
            "header": header,
            "question": js::trim(&js::or_empty(q.get("question"))),
            "multi_select": js::truthy(q.get("multiSelect")),
            "options": card_options,
        }));
    }
    Some(Card {
        request: json!({
            "questions": card_questions, "about": { "class": "scope" }, "takes_files": true,
        }),
        labels,
    })
}

/// The answer item for question `index`: the one with its header, else the one in its place.
fn item_for<'a>(answer: &'a Value, card: &Card, index: usize) -> Option<&'a Value> {
    let items = js::array(answer.get("answers"));
    let header = card
        .request
        .get("questions")
        .and_then(|q| q.get(index))
        .and_then(|q| q.get("header"));
    let same_header: Vec<&Value> = items
        .iter()
        .filter(|a| header.is_some_and(|h| h.is_string() && a.get("header") == Some(h)))
        .collect();
    if let [only] = same_header[..] {
        Some(only)
    } else {
        items.get(index)
    }
}

/// AskUserQuestion's `answers` (question text → answer) for the card's answer.
/// Several choices are joined with ", ", as Claude Code joins them; a free-text
/// answer is passed as written. A skipped question is left out. An item's
/// `attached` (its files, saved, as text) follows its answer.
pub fn claude_answers(questions: &Value, card: &Card, answer: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let list = js::array(Some(questions));
    let list = &list[..list.len().min(MAX_QUESTIONS)];
    // `out[q.question]`: the key is the question as Claude wrote it.
    let key = |q: &Value| {
        q.get("question")
            .map_or_else(|| "undefined".to_string(), js::to_string)
    };
    for (index, q) in list.iter().enumerate() {
        let Some(item) = item_for(answer, card, index) else {
            continue;
        };
        if !js::truthy(Some(item)) || js::truthy(item.get("skipped")) {
            continue;
        }
        let original: HashMap<&str, &str> = card
            .labels
            .get(index)
            .map(|pairs| {
                pairs
                    .iter()
                    .map(|(shown, original)| (shown.as_str(), original.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        let chosen: Vec<&Value> = match (item.get("choices"), item.get("choice")) {
            (Some(Value::Array(choices)), _) => choices.iter().collect(),
            (_, None | Some(Value::Null)) => Vec::new(),
            (_, Some(choice)) => vec![choice],
        };
        let mut picked: Vec<String> = chosen
            .into_iter()
            .map(|label| match label {
                Value::String(s) => original
                    .get(s.as_str())
                    .map_or_else(|| s.clone(), |o| o.to_string()),
                other => js::to_string(other),
            })
            .collect();
        let other = js::or_empty(item.get("other"));
        if !js::trim(&other).is_empty() {
            picked.push(js::trim(&other).to_string());
        }
        let mut said = picked.join(", ");
        let attached = js::or_empty(item.get("attached"));
        if !attached.is_empty() {
            if !said.is_empty() {
                said.push_str("\n\n");
            }
            said.push_str(&attached);
        }
        if !said.is_empty() {
            out.insert(key(q), Value::String(said));
        }
    }
    // A one-question card answered only in words.
    let words = js::or_empty(answer.get("answer_text"));
    if out.is_empty() && list.len() == 1 && !js::trim(&words).is_empty() {
        out.insert(key(&list[0]), Value::String(js::trim(&words).to_string()));
    }
    out
}

/// One question's answer from the text after its `Header:` (Android and Apple: picks in option order, then Other).
fn answer_from_text(question: &Value, raw: &str) -> Value {
    let mut out = Map::new();
    if let Some(header) = question.get("header") {
        out.insert("header".into(), header.clone());
    }
    let text = js::trim(raw);
    if text.is_empty() || text == "(skipped)" {
        out.insert("skipped".into(), Value::Bool(true));
        return Value::Object(out);
    }
    let labels: Vec<&str> = js::array(question.get("options"))
        .iter()
        .filter_map(|o| o.get("label").and_then(Value::as_str))
        .collect();
    if !js::truthy(question.get("multi_select")) {
        let field = if labels.contains(&text) {
            "choice"
        } else {
            "other"
        };
        out.insert(field.into(), Value::String(text.to_string()));
        return Value::Object(out);
    }
    let mut choices: Vec<Value> = Vec::new();
    let mut rest = text;
    for label in labels {
        if rest == label {
            choices.push(label.into());
            rest = "";
            break;
        }
        if let Some(after) = rest.strip_prefix(label).and_then(|r| r.strip_prefix(", ")) {
            choices.push(label.into());
            rest = after;
        }
    }
    if !choices.is_empty() {
        out.insert("choices".into(), Value::Array(choices));
    }
    if !js::trim(rest).is_empty() {
        out.insert("other".into(), Value::String(js::trim(rest).to_string()));
    }
    Value::Object(out)
}

/// A `Header: answer` line: the header (1 to 40 characters, no colon) and the text after it.
fn header_line(line: &str) -> Option<(&str, &str)> {
    let (header, rest) = line.split_once(':')?;
    if header.is_empty() || js::utf16_len(header) > 40 {
        return None;
    }
    let rest = rest.strip_prefix([' ', '\t']).unwrap_or(rest);
    // JavaScript's `.` stops at a line terminator, so a line with one does not match.
    if rest.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    Some((header, rest))
}

/// `harness::ask::answer`'s `answers` for a card answered by a message. The
/// Android and Apple apps send a card's choices as the person's next message,
/// one `Header: answer` line per question; a question left out reads as
/// skipped. A message in any other shape answers every question in words.
/// The option of `question` that `words` names, ignoring case and a final period.
pub(crate) fn option_named(question: &Value, words: &str) -> Option<String> {
    let wanted = words.trim().trim_end_matches('.').trim().to_lowercase();
    js::array(question.get("options"))
        .iter()
        .filter_map(|o| o.get("label").and_then(Value::as_str))
        .find(|label| label.to_lowercase() == wanted)
        .map(str::to_string)
}

pub fn answers_from_message(request: &Value, text: &str) -> Vec<Value> {
    let questions = js::array(request.get("questions"));
    let header_of = |q: &Value| q.get("header").and_then(Value::as_str).map(str::to_string);
    // Header → text, in the order the headers came.
    let mut found: Vec<(String, String)> = Vec::new();
    let mut current: Option<String> = None;
    for line in js::lines(text) {
        let started = header_line(line).and_then(|(header, value)| {
            let header = js::trim(header);
            let taken = found.iter().any(|(h, _)| h == header);
            let q = questions
                .iter()
                .find(|x| header_of(x).as_deref() == Some(header) && !taken)?;
            Some((header_of(q)?, value))
        });
        if let Some((header, value)) = started {
            found.push((header.clone(), value.to_string()));
            current = Some(header);
        } else if let Some(current) = current.as_deref().filter(|c| !c.is_empty())
            && let Some((_, value)) = found.iter_mut().find(|(h, _)| h == current)
        {
            value.push('\n');
            value.push_str(line);
        }
    }
    if found.is_empty() {
        let words = js::trim(text);
        let words = if words.is_empty() {
            "(no answer)"
        } else {
            words
        };
        // One question, and the message is one of its options (as someone
        // types it: any case, maybe with a final period): that option.
        if questions.len() == 1
            && let Some(label) = option_named(&questions[0], words)
        {
            let question = &questions[0];
            let mut out = Map::new();
            if let Some(header) = question.get("header") {
                out.insert("header".into(), header.clone());
            }
            if js::truthy(question.get("multi_select")) {
                out.insert("choices".into(), json!([label]));
            } else {
                out.insert("choice".into(), Value::String(label));
            }
            return vec![Value::Object(out)];
        }
        return questions
            .iter()
            .map(|q| {
                let mut out = Map::new();
                if let Some(header) = q.get("header") {
                    out.insert("header".into(), header.clone());
                }
                out.insert("other".into(), Value::String(words.to_string()));
                Value::Object(out)
            })
            .collect();
    }
    questions
        .iter()
        .map(|q| {
            let header = header_of(q);
            let raw = found
                .iter()
                .find(|(h, _)| Some(h) == header.as_ref())
                .map_or("", |(_, v)| v.as_str());
            answer_from_text(q, raw)
        })
        .collect()
}

/// [`answers_from_message`] for a message that may also attach files
/// (`attached`: how the prompt names them). The picks come from the person's
/// words alone, so the note does not spoil an option named exactly
/// ("Allow"); it joins the last free-text answer, so Claude Code still learns
/// of the files (a pick takes no free text beside it). A message with only
/// attachments answers with the note.
pub fn answers_with_attachments(request: &Value, words: &str, attached: &str) -> Vec<Value> {
    if attached.is_empty() || js::trim(words).is_empty() {
        let text = if attached.is_empty() { words } else { attached };
        return answers_from_message(request, text);
    }
    let mut answers = answers_from_message(request, words);
    if let Some(Value::String(other)) = answers
        .iter_mut()
        .rev()
        .find_map(|a| a.get_mut("other").filter(|o| o.is_string()))
    {
        other.push_str("\n\n");
        other.push_str(attached);
    }
    answers
}

pub const TRUST: &str = "Trust folder";
/// v1 trust cards' label, still taken (contract §1.6).
pub const TRUST_V1: &str = "Trust";
pub const DONT_TRUST: &str = "Don't trust";

/// The card for a folder Claude Code does not trust yet (contract §2): the
/// question its terminal asks the first time it opens there, and the
/// `trust` object ([`crate::cli::folder::trust_object`]). The answer is
/// kept by Claude Code for the folder, so it is not a "this time only" choice.
pub fn trust_card(trust: &Value) -> Value {
    let display = trust["display"].as_str().unwrap_or_default();
    json!({
        "questions": [
            {
                "header": "Folder",
                "question": format!(
                    "Trust {display}? Claude Code asks this the first time it opens in a folder: once trusted, it can read, edit and run files there."
                ),
                "multi_select": false,
                "options": [
                    { "label": TRUST, "description": "Also applies to later conversations in this folder and to the terminal" },
                    { "label": DONT_TRUST, "description": "Claude Code does not open in this folder" },
                ],
            },
        ],
        "about": { "class": "security", "why": format!("Folder trust: {}", trust["path"].as_str().unwrap_or_default()) },
        "trust": trust,
    })
}

/// Whether a trust card's answer trusts the folder ("Trust folder", v1 "Trust").
pub fn trusts(answer: &Value) -> bool {
    matches!(chosen(answer), Some(TRUST) | Some(TRUST_V1))
}

/// The option chosen on a one-question card, if the person chose one (a
/// dismissed card chose none).
pub fn chosen(answer: &Value) -> Option<&str> {
    if js::truthy(answer.get("dismissed")) {
        return None;
    }
    let item = match answer.get("answers") {
        Some(Value::Array(items)) => items.first(),
        _ => None,
    }?;
    match item.get("choice") {
        None | Some(Value::Null) => match item.get("choices") {
            Some(Value::Array(choices)) => choices.first(),
            _ => None,
        },
        choice => choice,
    }
    .and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(labels: &[&str]) -> Value {
        Value::Array(
            labels
                .iter()
                .map(|label| json!({ "label": label }))
                .collect(),
        )
    }

    const LONG: &str = "An option that is long An option that is long An option that is long An option that is long An option that is long ";
    const SHOWN_LONG: &str =
        "An option that is long An option that is long An option that is long An option…";

    fn three() -> Value {
        json!([
            { "question": "Which database?", "header": "Database", "options": opts(&["Postgres", "SQLite"]) },
            { "question": "Which tests?", "header": "Tests", "multiSelect": true, "options": opts(&["Unit", LONG, "Load"]) },
            { "question": "Deploy?", "header": "Deploy", "options": opts(&["Yes", "No"]) },
        ])
    }

    fn labels(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_card_takes_four_questions_of_four_options() {
        let questions: Vec<Value> = (1..=5)
            .map(|n| json!({ "question": format!("Q{n}?"), "header": format!("H{n}"), "options": opts(&["a", "b", "c", "d", "e"]) }))
            .collect();
        let card = question_card(&Value::Array(questions)).unwrap();
        let shown = card.request["questions"].as_array().unwrap();
        assert_eq!(shown.len(), 4);
        assert_eq!(
            shown[3],
            json!({
                "header": "H4", "question": "Q4?", "multi_select": false,
                "options": [{ "label": "a" }, { "label": "b" }, { "label": "c" }, { "label": "d" }],
            })
        );
        assert_eq!(card.request["about"], json!({ "class": "scope" }));
        assert_eq!(card.labels.len(), 4);
        assert_eq!(
            card.labels[0],
            labels(&[("a", "a"), ("b", "b"), ("c", "c"), ("d", "d")])
        );
    }

    #[test]
    fn questions_that_do_not_fit_a_card_stay_in_the_terminal() {
        assert_eq!(
            question_card(&json!([{ "question": "Q?", "options": opts(&["a"]) }])),
            None
        );
        assert_eq!(
            question_card(&json!([{ "question": "  ", "options": opts(&["a", "b"]) }])),
            None
        );
        assert_eq!(question_card(&json!([])), None);
        assert_eq!(question_card(&json!({ "question": "Q" })), None);
        // One bad question spoils the card.
        let mixed = json!([{ "question": "Q", "options": opts(&["a", "b"]) }, { "question": "R", "options": [] }]);
        assert_eq!(question_card(&mixed), None);
    }

    #[test]
    fn card_labels_are_one_line_unique_and_clipped() {
        let card = question_card(&json!([{
            "question": "  Which?  ",
            "header": "  A   very long header that goes past forty letters ",
            "multiSelect": 1,
            "options": [{ "label": "A", "description": "  desc  " }, { "label": "A", "description": "" }, { "label": "A" }, { "description": "x" }],
        }]))
        .unwrap();
        assert_eq!(
            card.request["questions"][0],
            json!({
                "header": "A very long header that goes past forty…",
                "question": "Which?",
                "multi_select": true,
                "options": [{ "label": "A", "description": "desc" }, { "label": "A (2)" }, { "label": "A (3)" }, { "label": "—", "description": "x" }],
            })
        );
        assert_eq!(
            card.labels[0],
            labels(&[("A", "A"), ("A (2)", "A"), ("A (3)", "A"), ("—", "—")])
        );

        let card = question_card(&json!([
            { "question": "Q", "options": [{}, null, { "label": 5 }, { "label": LONG }] },
            { "question": "R", "options": [{ "label": LONG }, { "label": format!("{LONG}x") }] },
        ]))
        .unwrap();
        assert_eq!(card.request["questions"][0]["header"], "Question");
        // A second label-less option gets the JS's odd " (2)".
        assert_eq!(
            card.labels[0],
            labels(&[("—", "—"), (" (2)", " (2)"), ("5", "5"), (SHOWN_LONG, LONG)])
        );
        let twin =
            "An option that is long An option that is long An option that is long An op… (2)";
        assert_eq!(
            card.labels[1],
            labels(&[(SHOWN_LONG, LONG), (twin, &format!("{LONG}x"))])
        );

        let card = question_card(&json!([{ "question": "Q", "options": [{ "label": "a", "description": "d ".repeat(200) }, { "label": "b" }] }])).unwrap();
        let description = card.request["questions"][0]["options"][0]["description"]
            .as_str()
            .unwrap();
        assert_eq!(description, format!("{}…", "d ".repeat(150).trim_end()));
    }

    // Prevents: a file in an answer reaching Claude Code glued to a pick, or
    // not at all when it is the whole answer.
    #[test]
    fn an_answers_files_follow_its_words() {
        let questions = three();
        let card = question_card(&questions).unwrap();
        assert_eq!(card.request["takes_files"], true);
        let files = "Attachments sent from the Chat (open them with Read):\n- /tmp/a.pdf";
        let headers: Vec<&Value> = (0..2)
            .map(|n| &card.request["questions"][n]["header"])
            .collect();
        let answer = json!({ "answers": [
            { "header": headers[0], "choice": "SQLite", "attached": files },
            { "header": headers[1], "attached": files },
            { "skipped": true },
        ] });
        let out = claude_answers(&questions, &card, &answer);
        let said = |n: usize| &out[questions[n]["question"].as_str().unwrap()];
        assert_eq!(*said(0), json!(format!("SQLite\n\n{files}")));
        assert_eq!(*said(1), json!(files));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn an_options_preview_goes_on_the_card() {
        let markdown = "  let a = 1;\n\n```sql\nselect 1;\n```";
        let card = question_card(&json!([{ "question": "Q", "options": [
            { "label": "a", "preview": format!("{markdown}\n") },
            { "label": "b", "preview": "é😀".repeat(2_000) },
            { "label": "c", "preview": " \n " },
            { "label": "d", "preview": 7 },
        ] }]))
        .unwrap();
        let options = card.request["questions"][0]["options"].as_array().unwrap();
        // Lines and the first line's indent stay.
        assert_eq!(options[0]["preview"], markdown);
        let cut = options[1]["preview"].as_str().unwrap();
        assert!(cut.ends_with('…') && cut.starts_with("é😀"), "{cut}");
        assert!(js::utf16_len(cut) <= MAX_PREVIEW);
        assert!(options[2].get("preview").is_none() && options[3].get("preview").is_none());
    }

    #[test]
    fn headers_are_unique_so_a_message_answers_each_question() {
        let long = "A header that is long, a header that is long";
        let questions = json!([
            { "question": "Mode for the API?", "header": "Mode", "options": opts(&["Fast", "Safe"]) },
            { "question": "Mode for the UI?", "header": " Mode ", "options": opts(&["Fast", "Safe"]) },
            { "question": "Which one?", "options": opts(&["a", "b"]) },
            { "question": "And this?", "header": format!("{long} x"), "options": opts(&["a", "b"]) },
        ]);
        let card = question_card(&questions).unwrap();
        let headers: Vec<&str> = card.request["questions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["header"].as_str().unwrap())
            .collect();
        assert_eq!(
            headers,
            [
                "Mode",
                "Mode (2)",
                "Question",
                "A header that is long, a header that is…"
            ]
        );
        let twins = json!([
            { "question": "Q1", "header": format!("{long} 1"), "options": opts(&["a", "b"]) },
            { "question": "Q2", "header": format!("{long} 2"), "options": opts(&["a", "b"]) },
        ]);
        let twins = question_card(&twins).unwrap();
        assert_eq!(
            twins.request["questions"][1]["header"],
            "A header that is long, a header th… (2)"
        );
        // Each `Header:` line answers its own question, and Claude Code gets
        // the answers under its own question texts.
        let answers = answers_from_message(&card.request, "Mode: Fast\nMode (2): Safe");
        assert_eq!(answers[0], json!({ "header": "Mode", "choice": "Fast" }));
        assert_eq!(
            answers[1],
            json!({ "header": "Mode (2)", "choice": "Safe" })
        );
        assert_eq!(
            Value::Object(claude_answers(
                &questions,
                &card,
                &json!({ "answers": answers })
            )),
            json!({ "Mode for the API?": "Fast", "Mode for the UI?": "Safe" })
        );

        // A colon in a header would end it early in its `Header:` line.
        let colons = json!([
            { "question": "Mode for the API?", "header": "API: v2", "options": opts(&["Fast", "Safe"]) },
            { "question": "Mode for the UI?", "header": "UI", "options": opts(&["Fast", "Safe"]) },
            { "question": "Which one?", "header": " : ", "options": opts(&["a", "b"]) },
        ]);
        let card = question_card(&colons).unwrap();
        let headers: Vec<&str> = card.request["questions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["header"].as_str().unwrap())
            .collect();
        assert_eq!(headers, ["API v2", "UI", "Question"]);
        let answers = answers_from_message(&card.request, "API v2: Fast\nUI: Safe\nQuestion: b");
        assert_eq!(
            Value::Object(claude_answers(
                &colons,
                &card,
                &json!({ "answers": answers })
            )),
            json!({ "Mode for the API?": "Fast", "Mode for the UI?": "Safe", "Which one?": "b" })
        );
    }

    #[test]
    fn an_attachment_note_leaves_the_picks_alone() {
        let note = "Attachments sent from the Chat that could not be delivered (the person was told to send them again):\n- a.pdf";
        let permission = v2_card();
        assert_eq!(
            crate::cli::permission::decide(
                &permission,
                &json!({ "answers": answers_with_attachments(&permission, "Allow once", note) })
            ),
            crate::cli::permission::Decision::AllowOnce
        );
        // Free text carries the note to Claude Code.
        assert_eq!(
            answers_with_attachments(&permission, "only this once", note),
            vec![json!({ "header": "Permission", "other": format!("only this once\n\n{note}") })]
        );
        // Picks stay picks; the note joins the last free text.
        let request = question_card(&three()).unwrap().request;
        assert_eq!(
            answers_with_attachments(
                &request,
                "Database: SQLite\nTests: Unit, see the file\nDeploy: Yes",
                note
            ),
            vec![
                json!({ "header": "Database", "choice": "SQLite" }),
                json!({ "header": "Tests", "choices": ["Unit"], "other": format!("see the file\n\n{note}") }),
                json!({ "header": "Deploy", "choice": "Yes" }),
            ]
        );
        // Only attachments: the note answers; no attachment: the words do.
        assert_eq!(
            answers_with_attachments(&permission, " ", note),
            answers_from_message(&permission, note)
        );
        assert_eq!(
            answers_with_attachments(&request, "Deploy: No", ""),
            answers_from_message(&request, "Deploy: No")
        );
    }

    #[test]
    fn answers_go_back_with_claudes_labels() {
        let questions = three();
        let card = question_card(&questions).unwrap();
        assert_eq!(
            card.request["questions"][1]["options"][1]["label"],
            SHOWN_LONG
        );
        let answer = json!({ "answers": [
            { "header": "Tests", "choices": ["Unit", SHOWN_LONG], "other": " and smoke " },
            { "header": "Database", "choice": "SQLite" },
            { "header": "Deploy", "skipped": true },
        ] });
        let out = claude_answers(&questions, &card, &answer);
        assert_eq!(
            Value::Object(out.clone()),
            json!({
                "Which database?": "SQLite",
                "Which tests?": format!("Unit, {LONG}, and smoke"),
            })
        );
    }

    #[test]
    fn answers_without_a_unique_header_go_by_position() {
        let questions = three();
        let card = question_card(&questions).unwrap();
        let by_position = json!({ "answers": [
            { "choice": "Postgres" },
            { "header": "X", "choices": [], "other": "none" },
            { "header": "Deploy", "choice": "Maybe" },
        ] });
        assert_eq!(
            Value::Object(claude_answers(&questions, &card, &by_position)),
            json!({ "Which database?": "Postgres", "Which tests?": "none", "Deploy?": "Maybe" })
        );
        let twice = json!({ "answers": [{ "header": "Database", "choice": "Postgres" }, { "header": "Database", "choice": "SQLite" }, null] });
        assert_eq!(
            Value::Object(claude_answers(&questions, &card, &twice)),
            json!({ "Which database?": "Postgres", "Which tests?": "SQLite" })
        );
        let odd = json!({ "answers": [{ "choice": 7 }, { "choices": [null, "Load"] }, "x"] });
        assert_eq!(
            Value::Object(claude_answers(&questions, &card, &odd)),
            json!({ "Which database?": "7", "Which tests?": "null, Load" })
        );
    }

    #[test]
    fn a_one_question_card_takes_an_answer_in_words() {
        let one =
            json!([{ "question": "Just one?", "header": "One", "options": opts(&["a", "b"]) }]);
        let card = question_card(&one).unwrap();
        let words = json!({ "answers": [], "answer_text": "  in words  " });
        assert_eq!(
            Value::Object(claude_answers(&one, &card, &words)),
            json!({ "Just one?": "in words" })
        );
        let skipped = json!({ "answers": [{ "skipped": true }], "answer_text": "all the same" });
        assert_eq!(
            Value::Object(claude_answers(&one, &card, &skipped)),
            json!({ "Just one?": "all the same" })
        );
        let questions = three();
        let card = question_card(&questions).unwrap();
        let words = json!({ "answers": [], "answer_text": "in words" });
        assert!(claude_answers(&questions, &card, &words).is_empty());
    }

    #[test]
    fn a_message_answers_by_header_lines() {
        let request = question_card(&three()).unwrap().request;
        assert_eq!(
            answers_from_message(
                &request,
                "Database: SQLite\nTests: Unit, Load, and one more\nDeploy: (skipped)"
            ),
            vec![
                json!({ "header": "Database", "choice": "SQLite" }),
                json!({ "header": "Tests", "choices": ["Unit", "Load"], "other": "and one more" }),
                json!({ "header": "Deploy", "skipped": true }),
            ]
        );
        // Every pick, in option order; a question left out is skipped.
        assert_eq!(
            answers_from_message(&request, &format!("Tests: Unit, {SHOWN_LONG}, Load")),
            vec![
                json!({ "header": "Database", "skipped": true }),
                json!({ "header": "Tests", "choices": ["Unit", SHOWN_LONG, "Load"] }),
                json!({ "header": "Deploy", "skipped": true }),
            ]
        );
        // Picks out of option order: the first one found, the rest as other.
        assert_eq!(
            answers_from_message(&request, "Tests: Load, Unit")[1],
            json!({ "header": "Tests", "choices": ["Load"], "other": "Unit" })
        );
    }

    #[test]
    fn a_message_continues_a_header_on_the_next_lines() {
        let request = question_card(&three()).unwrap().request;
        assert_eq!(
            answers_from_message(
                &request,
                "Intro\nDatabase:Another database\nline two\r\nTests:\tLoad\nDatabase: again\n  Deploy : Yes"
            ),
            vec![
                json!({ "header": "Database", "other": "Another database\nline two" }),
                json!({ "header": "Tests", "other": "Load\nDatabase: again" }),
                json!({ "header": "Deploy", "choice": "Yes" }),
            ]
        );
        // A carriage return inside a line keeps it from being a header line.
        assert_eq!(
            answers_from_message(&request, "Database: a\rb\nDeploy: No"),
            vec![
                json!({ "header": "Database", "skipped": true }),
                json!({ "header": "Tests", "skipped": true }),
                json!({ "header": "Deploy", "choice": "No" }),
            ]
        );
    }

    #[test]
    fn a_message_without_headers_answers_every_question_in_words() {
        let request = question_card(&three()).unwrap().request;
        let other = |words: &str| {
            ["Database", "Tests", "Deploy"]
                .map(|header| json!({ "header": header, "other": words }))
                .to_vec()
        };
        assert_eq!(
            answers_from_message(&request, "  Whatever  "),
            other("Whatever")
        );
        assert_eq!(answers_from_message(&request, " \n "), other("(no answer)"));
        let header = "x".repeat(41);
        let request = json!({ "questions": [{ "header": header, "options": [] }] });
        assert_eq!(
            answers_from_message(&request, &format!("{header}: y")),
            vec![json!({ "header": header, "other": format!("{header}: y") })]
        );
    }

    #[test]
    fn a_message_naming_the_only_question_s_option_chooses_it() {
        let card = v2_card();
        for (words, expected) in [
            (
                "allow once",
                json!({ "header": "Permission", "choice": "Allow once" }),
            ),
            (
                "  Deny. ",
                json!({ "header": "Permission", "choice": "Deny" }),
            ),
            (
                "only if it is quick",
                json!({ "header": "Permission", "other": "only if it is quick" }),
            ),
        ] {
            assert_eq!(answers_from_message(&card, words), vec![expected]);
        }
        // A word that is no option's label denies, the word its note (D82)...
        assert_eq!(
            crate::cli::permission::decide(
                &card,
                &json!({ "answers": answers_from_message(&card, "Allow") })
            ),
            crate::cli::permission::Decision::Deny {
                message: Some("Allow".into())
            }
        );
        // ...and allows on a v1 card, whose option it is.
        let v1 = json!({ "questions": [{ "header": "Permission", "question": "Claude Code asks: Run make", "multi_select": false, "options": [{ "label": "Allow" }, { "label": "Deny" }] }] });
        assert_eq!(
            crate::cli::permission::decide(
                &v1,
                &json!({ "answers": answers_from_message(&v1, "allow") })
            ),
            crate::cli::permission::Decision::AllowOnce
        );
    }

    #[test]
    fn the_trust_card_says_the_answer_stays() {
        let card = trust_card(&json!({ "v": 2, "path": "/home/dev/w/app", "display": "~/w/app" }));
        let q = &card["questions"][0];
        assert!(
            q["question"]
                .as_str()
                .unwrap()
                .starts_with("Trust ~/w/app?")
        );
        assert_eq!(q["options"][0]["label"], TRUST);
        assert_eq!(q["options"][1]["label"], DONT_TRUST);
        assert_eq!(card["about"]["class"], "security");
        assert_eq!(card["trust"]["path"], "/home/dev/w/app");
        // The v1 label and the v2 one both trust.
        assert!(trusts(
            &json!({ "answers": [{ "header": "Folder", "choice": "Trust" }] })
        ));
        assert!(trusts(
            &json!({ "answers": [{ "choice": "Trust folder" }] })
        ));
        assert!(!trusts(
            &json!({ "answers": [{ "choice": "Don't trust" }] })
        ));
        assert_eq!(
            chosen(&json!({ "answers": [{ "header": "Folder", "choice": "Trust" }] })),
            Some(TRUST_V1)
        );
        assert_eq!(
            chosen(&json!({ "dismissed": true, "answers": [{ "choice": "Trust" }] })),
            None
        );
        assert_eq!(chosen(&json!({ "answers": [{ "other": "yes" }] })), None);
    }

    /// A v2 permission card with no Always (`ls` has no suggestions).
    fn v2_card() -> Value {
        let req = crate::cli::permission::Request {
            tool: "Bash".into(),
            input: json!({ "command": "ls" }),
            ..Default::default()
        };
        let place = crate::cli::permission::Place {
            cwd: "/w/app".into(),
            ..Default::default()
        };
        crate::cli::permission::card(&crate::cli::permission::object(&req, &place))
    }
}
