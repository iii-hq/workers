//! An agent's `elicitation/create` form as the Chat's question card: which
//! forms the card can show, the card's request, and the ACP answer for the
//! person's answer to it.

use serde_json::{Map, Value, json};

use crate::permission::{
    self, AnswerRequest, MAX_OPTIONS, MIN_OPTIONS, dropped, single_line, unique_labels,
};

pub const METHOD: &str = "elicitation/create";
/// The card's own limits, from the harness's `ask.rs`, and the notice's.
pub const MAX_QUESTIONS: usize = 4;
pub const MAX_HEADER_CHARS: usize = 80;
pub const MAX_QUESTION_CHARS: usize = 1000;
pub const MAX_DESCRIPTION_CHARS: usize = 200;
pub const MAX_WHY_CHARS: usize = 300;
pub const MAX_NOTICE_MESSAGE_CHARS: usize = 120;

/// A form the card can show, and how each card answer maps back.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    /// The `AskRequest` for `harness::ask::open`.
    pub request: Value,
    /// One per card question, in the card's order.
    fields: Vec<Field>,
    required: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Field {
    key: String,
    multi: bool,
    /// `(label, const)`, in the card's order.
    options: Vec<(String, String)>,
    /// The free-text property that takes the person's "Other" text.
    custom: Option<String>,
}

/// The card for a form whose every property is a choice of 2 to 4 options
/// or an optional free text paired with one choice, else `None`.
pub fn form(params: &Value) -> Option<Form> {
    if params["mode"] != "form" {
        return None;
    }
    let schema = &params["requestedSchema"];
    let properties = schema["properties"].as_object()?;
    let required: Vec<String> = match &schema["required"] {
        Value::Null => Vec::new(),
        Value::Array(keys) => keys
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => return None,
    };
    if required.iter().any(|key| !properties.contains_key(key)) {
        return None;
    }
    let mut choices = Vec::new();
    let mut texts = Vec::new();
    for (key, property) in properties {
        match choice(property)? {
            Some((multi, options)) => choices.push((key, property, multi, options)),
            None if required.contains(key) => return None,
            None => texts.push(key),
        }
    }
    if choices.is_empty() || choices.len() > MAX_QUESTIONS {
        return None;
    }
    let mut custom: Vec<Option<&String>> = vec![None; choices.len()];
    for text in texts {
        let (i, _) = choices
            .iter()
            .enumerate()
            .filter(|(_, (key, ..))| text.starts_with(&format!("{key}_")))
            .max_by_key(|(_, (key, ..))| key.len())?;
        if custom[i].replace(text).is_some() {
            return None;
        }
    }

    let one = choices.len() == 1;
    let message = params["message"].as_str().unwrap_or_default();
    let mut message_asked = false;
    let mut questions = Vec::new();
    let mut fields = Vec::new();
    for (i, ((key, property, multi, options), custom)) in
        choices.into_iter().zip(custom).enumerate()
    {
        let title = property["title"].as_str().unwrap_or_default();
        let description = property["description"].as_str().unwrap_or_default().trim();
        // omp names a choice's free text `<key>__other` and puts the question
        // in the title, with its short header, when it has one, in the description.
        // A field it found no question for has its own name as the title.
        let asks = !title.trim().is_empty() && title.trim() != key.as_str();
        let titled = asks && custom.is_some_and(|c| *c == format!("{key}__other"));
        let header = Some(single_line(
            if titled { description } else { title },
            MAX_HEADER_CHARS,
        ))
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| match one {
            true => "Question".to_string(),
            false => format!("Question {}", i + 1),
        });
        let question = if titled {
            message_asked |= title.trim() == message.trim();
            title.trim()
        } else if !description.is_empty() {
            description
        } else if one && !message.trim().is_empty() {
            message_asked = true;
            message.trim()
        } else {
            &header
        };
        let question: String = question.chars().take(MAX_QUESTION_CHARS).collect();
        let labels = unique_labels(options.iter().map(|(name, ..)| *name));
        let card_options: Vec<Value> = labels
            .iter()
            .zip(&options)
            .map(|(label, (name, _, description))| {
                let description = single_line(description, MAX_DESCRIPTION_CHARS);
                // An option with no description of its own shows what its label dropped.
                match (description.is_empty(), dropped(label, name)) {
                    (false, _) => json!({"label": label, "description": description}),
                    (true, Some(rest)) => json!({"label": label, "description": rest}),
                    (true, None) => json!({"label": label}),
                }
            })
            .collect();
        let mut card = json!({"header": header, "question": question, "options": card_options});
        if multi {
            card["multi_select"] = json!(true);
        }
        questions.push(card);
        fields.push(Field {
            key: key.clone(),
            multi,
            options: labels
                .into_iter()
                .zip(options.iter().map(|(_, value, _)| value.to_string()))
                .collect(),
            custom: custom.cloned(),
        });
    }
    let mut request = json!({"questions": questions});
    let why = single_line(message, MAX_WHY_CHARS);
    if !why.is_empty() && !message_asked {
        request["about"] = json!({"why": why});
    }
    Some(Form {
        request,
        fields,
        required,
    })
}

/// `(name, value, description)` of one option.
type Choice<'a> = (&'a str, &'a str, &'a str);

/// `Some(Some((multi, options)))` for a choice the card can show,
/// `Some(None)` for a free-text string, `None` for anything else.
fn choice(property: &Value) -> Option<Option<(bool, Vec<Choice<'_>>)>> {
    let (multi, list) = match property["type"].as_str()? {
        "string" => (false, property),
        "array" => (true, &property["items"]),
        _ => return None,
    };
    let titled = &list[if multi { "anyOf" } else { "oneOf" }];
    let options: Vec<Choice> = if !titled.is_null() {
        titled
            .as_array()?
            .iter()
            .map(|option| {
                let value = option["const"].as_str()?;
                let title = option["title"].as_str().filter(|t| !t.trim().is_empty());
                let description = option["description"].as_str().unwrap_or_default();
                Some((title.unwrap_or(value), value, description))
            })
            .collect::<Option<_>>()?
    } else if !list["enum"].is_null() {
        list["enum"]
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(|v| (v, v, "")))
            .collect::<Option<_>>()?
    } else if multi {
        return None;
    } else {
        return Some(None);
    };
    let blank = options.iter().any(|(name, ..)| name.trim().is_empty());
    if blank || !(MIN_OPTIONS..=MAX_OPTIONS).contains(&options.len()) {
        return None;
    }
    Some(Some((multi, options)))
}

/// The ACP answer for the person's answer to the card: what they picked
/// and typed, `decline` when they dismissed it or left a required choice
/// without a value.
pub fn outcome(form: &Form, answer: &AnswerRequest) -> Value {
    if answer.dismissed {
        return decline();
    }
    let mut content = Map::new();
    for (field, item) in form.fields.iter().zip(&answer.answers) {
        if item.skipped == Some(true) {
            continue;
        }
        let value = |label: &String| {
            let option = field.options.iter().find(|(l, _)| l == label);
            option.map(|(_, value)| Value::from(value.as_str()))
        };
        if field.multi {
            let picked: Vec<Value> = item.choices.iter().flatten().filter_map(value).collect();
            if !picked.is_empty() {
                content.insert(field.key.clone(), Value::Array(picked));
            }
        } else if let Some(picked) = item.choice.as_ref().and_then(value) {
            content.insert(field.key.clone(), picked);
        }
        let other = item
            .other
            .as_deref()
            .map(str::trim)
            .filter(|o| !o.is_empty());
        if let (Some(key), Some(other)) = (&field.custom, other) {
            content.insert(key.clone(), json!(other));
        }
    }
    // omp reads the text of a choice's own `<key>__other` as the choice's value.
    let typed = |key: &String| {
        let other = format!("{key}__other");
        let own = |f: &Field| f.key == *key && f.custom.as_ref() == Some(&other);
        content.contains_key(&other) && form.fields.iter().any(own)
    };
    let unanswered = |key: &String| !content.contains_key(key) && !typed(key);
    if form.required.iter().any(unanswered) {
        return decline();
    }
    json!({"action": "accept", "content": content})
}

/// The person declined.
pub fn decline() -> Value {
    json!({"action": "decline"})
}

/// The person did not see the question or made no choice.
pub fn cancel() -> Value {
    json!({"action": "cancel"})
}

/// The answer to an agent request the person will not see: `cancel()` for
/// [`METHOD`], `permission::cancelled()` for anything else.
pub fn unshown(method: &str) -> Value {
    match method == METHOD {
        true => cancel(),
        false => permission::cancelled(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER: &str =
        "Type your own answer, or add a note to the option you chose above (optional).";

    /// The adapter's request for one question.
    fn one_question() -> Value {
        json!({"mode": "form", "message": "Which database?",
          "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "string", "title": "DB", "oneOf": [
              {"const": "Postgres", "title": "Postgres", "description": "relational"},
              {"const": "Redis", "title": "Redis"}]},
            "question_0_custom": {"type": "string", "title": "Other", "description": OTHER}}}})
    }

    /// The adapter's request for two questions, the second a multi-select.
    fn two_questions() -> Value {
        json!({"mode": "form", "sessionId": "fake-1",
          "message": "Please answer the following questions.",
          "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "string", "title": "DB", "description": "Which database?",
              "oneOf": [
                {"const": "Postgres", "title": "Postgres", "description": "relational"},
                {"const": "Redis", "title": "Redis"}]},
            "question_0_custom": {"type": "string", "title": "Other", "description": OTHER},
            "question_1": {"type": "array", "title": "Features", "description": "Which features?",
              "items": {"anyOf": [
                {"const": "Auth", "title": "Auth"},
                {"const": "Logs", "title": "Logs"},
                {"const": "Cache", "title": "Cache"}]}},
            "question_1_custom": {"type": "string", "title": "Other",
              "description": "Type your own answer to add to your selection above (optional)."}}}})
    }

    /// A form with these properties and `required`.
    fn with(properties: Value, required: Value) -> Value {
        json!({"mode": "form", "requestedSchema": {"type": "object",
          "properties": properties, "required": required}})
    }

    fn pick() -> Value {
        json!({"type": "string", "oneOf": [{"const": "a"}, {"const": "b"}]})
    }

    fn text() -> Value {
        json!({"type": "string"})
    }

    fn request(params: &Value) -> Value {
        form(params).expect("the card can show it").request
    }

    fn answer(answers: Value, dismissed: bool) -> AnswerRequest {
        serde_json::from_value(json!({
            "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
            "answers": answers, "dismissed": dismissed,
        }))
        .unwrap()
    }

    fn accept(content: Value) -> Value {
        json!({"action": "accept", "content": content})
    }

    #[test]
    fn the_agents_question_becomes_one_card_question() {
        assert_eq!(
            request(&one_question()),
            json!({"questions": [{"header": "DB", "question": "Which database?", "options": [
                {"label": "Postgres", "description": "relational"}, {"label": "Redis"}]}]})
        );
    }

    #[test]
    fn several_choices_take_their_text_from_their_description_and_the_message_is_the_why() {
        assert_eq!(
            request(&two_questions()),
            json!({
                "questions": [
                    {"header": "DB", "question": "Which database?", "options": [
                        {"label": "Postgres", "description": "relational"}, {"label": "Redis"}]},
                    {"header": "Features", "question": "Which features?", "multi_select": true,
                     "options": [{"label": "Auth"}, {"label": "Logs"}, {"label": "Cache"}]},
                ],
                "about": {"why": "Please answer the following questions."},
            })
        );
    }

    /// omp 19.8.7's request for an `ask` tool form with one radio group, as
    /// captured live: the question is the property's title and the group's
    /// free text is `<key>__other`.
    fn omp_form() -> Value {
        json!({"mode": "form", "sessionId": "01a29ab2-a76d-716d-add0-f478fdfc58f1",
          "message": "Fill in the form",
          "requestedSchema": {"type": "object", "properties": {
            "database": {"type": "string", "title": "Which database should the project use?",
              "oneOf": [
                {"const": "Postgres", "title": "Postgres"},
                {"const": "SQLite", "title": "SQLite"},
                {"const": "Redis", "title": "Redis"}]},
            "database__other": {"type": "string",
              "title": "Which database should the project use? \u{2014} Other",
              "description": "Your own answer instead"}}}})
    }

    #[test]
    fn omps_question_is_the_title_and_a_typed_answer_goes_to_its_other_field() {
        let form = form(&omp_form()).expect("the card can show it");
        assert_eq!(
            form.request,
            json!({
                "questions": [{"header": "Question",
                    "question": "Which database should the project use?",
                    "options": [{"label": "Postgres"}, {"label": "SQLite"}, {"label": "Redis"}]}],
                "about": {"why": "Fill in the form"},
            })
        );
        let typed = answer(json!([{"header": "Question", "other": " Valkey "}]), false);
        assert_eq!(
            outcome(&form, &typed),
            accept(json!({"database__other": "Valkey"}))
        );
        let picked = answer(json!([{"header": "Question", "choice": "Redis"}]), false);
        assert_eq!(
            outcome(&form, &picked),
            accept(json!({"database": "Redis"}))
        );
    }

    #[test]
    fn a_typed_answer_fills_omps_required_choice() {
        let mut params = omp_form();
        params["requestedSchema"]["required"] = json!(["database"]);
        let form = form(&params).expect("the card can show it");
        let typed = answer(json!([{"header": "Question", "other": "Valkey"}]), false);
        assert_eq!(
            outcome(&form, &typed),
            accept(json!({"database__other": "Valkey"}))
        );
        let skipped = answer(json!([{"header": "Question", "skipped": true}]), false);
        assert_eq!(outcome(&form, &skipped), decline());
    }

    #[test]
    fn another_choice_named_like_omps_free_text_fills_no_required_choice() {
        let choice = json!({"type": "string", "enum": ["a", "b"]});
        let params = json!({"mode": "form", "message": "Pick", "requestedSchema": {
            "type": "object",
            "properties": {"q": choice, "q__other": choice},
            "required": ["q"],
        }});
        let form = form(&params).expect("two choices the card can show");
        let only_the_other = answer(
            json!([
                {"header": "Question 1", "skipped": true},
                {"header": "Question 2", "choice": "a"},
            ]),
            false,
        );
        assert_eq!(outcome(&form, &only_the_other), decline());
    }

    #[test]
    fn a_title_that_is_only_the_fields_name_is_not_omps_question() {
        // omp titles a field that has no label, caption or section title with its name.
        let mut params = omp_form();
        params["message"] = json!("Pick the store for sessions");
        params["requestedSchema"]["properties"]["database"]["title"] = json!("database");
        let card = request(&params);
        assert_eq!(card["questions"][0]["header"], "database");
        assert_eq!(
            card["questions"][0]["question"],
            "Pick the store for sessions"
        );
        assert!(card["about"].is_null(), "{card}");
    }

    #[test]
    fn a_blank_title_is_not_omps_question() {
        let mut params = omp_form();
        params["requestedSchema"]["properties"]["database"]["title"] = json!(" ");
        let card = request(&params);
        assert_eq!(card["questions"][0]["header"], "Question");
        assert_eq!(card["questions"][0]["question"], "Fill in the form");
    }

    #[test]
    fn omps_dialog_takes_each_header_from_the_description() {
        let long = "Which database should the project use for the sessions it keeps between two restarts of the server?";
        assert!(long.chars().count() > MAX_HEADER_CHARS);
        let other = json!({"type": "string", "title": "Other (type your own)"});
        let params = json!({"mode": "form", "message": "Answer 2 questions",
          "requestedSchema": {"type": "object", "properties": {
            "q0": {"type": "string", "title": long, "description": "Database", "oneOf": [
              {"const": "Postgres", "title": "Postgres", "description": "relational"},
              {"const": "Redis", "title": "Redis"}]},
            "q0__other": other,
            "q1": {"type": "array", "title": "Which features?", "items": {"anyOf": [
              {"const": "Auth", "title": "Auth"}, {"const": "Logs", "title": "Logs"}]}},
            "q1__other": other}}});
        assert_eq!(
            request(&params),
            json!({
                "questions": [
                    {"header": "Database", "question": long, "options": [
                        {"label": "Postgres", "description": "relational"}, {"label": "Redis"}]},
                    {"header": "Question 2", "question": "Which features?", "multi_select": true,
                     "options": [{"label": "Auth"}, {"label": "Logs"}]},
                ],
                "about": {"why": "Answer 2 questions"},
            })
        );
    }

    #[test]
    fn a_message_that_only_repeats_omps_question_is_no_why() {
        let params = json!({"mode": "form", "message": "Which database?",
          "requestedSchema": {"type": "object", "properties": {
            "q0": {"type": "string", "title": "Which database?", "oneOf": [
              {"const": "Postgres", "title": "Postgres"}, {"const": "Redis", "title": "Redis"}]},
            "q0__other": {"type": "string", "title": "Other (type your own)"}}}});
        assert_eq!(
            request(&params),
            json!({"questions": [{"header": "Question", "question": "Which database?",
                "options": [{"label": "Postgres"}, {"label": "Redis"}]}]})
        );
    }

    #[test]
    fn enum_choices_and_untitled_choices() {
        let params = with(
            json!({
                "a": {"type": "string", "enum": ["a", "b"]},
                "b": {"type": "array", "items": {"enum": ["x", "y", "z"]}},
            }),
            Value::Null,
        );
        assert_eq!(
            request(&params),
            json!({"questions": [
                {"header": "Question 1", "question": "Question 1",
                 "options": [{"label": "a"}, {"label": "b"}]},
                {"header": "Question 2", "question": "Question 2", "multi_select": true,
                 "options": [{"label": "x"}, {"label": "y"}, {"label": "z"}]},
            ]})
        );
    }

    #[test]
    fn four_choices_and_four_options_are_shown() {
        let four = json!({"type": "string", "enum": ["a", "b", "c", "d"]});
        let params = with(
            json!({"q1": four, "q2": pick(), "q3": pick(), "q4": pick()}),
            Value::Null,
        );
        let questions = request(&params)["questions"].clone();
        assert_eq!(questions.as_array().map(Vec::len), Some(4));
        assert_eq!(questions[0]["options"].as_array().map(Vec::len), Some(4));
    }

    #[test]
    fn a_choice_too_long_for_its_label_shows_the_rest_as_its_description() {
        let long = format!("{} end", "w".repeat(90));
        let choice = json!({"type": "string", "enum": [long, "short"]});
        let options =
            request(&with(json!({"q": choice}), Value::Null))["questions"][0]["options"].clone();
        assert_eq!(
            options,
            json!([
                {"label": format!("{}…", "w".repeat(79)), "description": format!("…{} end", "w".repeat(11))},
                {"label": "short"},
            ])
        );
    }

    #[test]
    fn a_free_text_pairs_with_the_longest_choice_key_it_extends() {
        let params = with(
            json!({"q": pick(), "q_a": pick(), "q_a_custom": text()}),
            Value::Null,
        );
        let form = form(&params).expect("the card can show it");
        let typed = answer(
            json!([{"header": "Question 1", "choice": "a"}, {"header": "Question 2", "other": "mine"}]),
            false,
        );
        assert_eq!(
            outcome(&form, &typed),
            accept(json!({"q": "a", "q_a_custom": "mine"}))
        );
    }

    #[test]
    fn forms_the_card_cannot_show_are_none() {
        let mut url = one_question();
        url["mode"] = json!("url");
        let five_options = json!({"type": "string", "enum": ["a", "b", "c", "d", "e"]});
        let cases = [
            ("a url form", url),
            (
                "no requestedSchema",
                json!({"mode": "form", "message": "Pick"}),
            ),
            (
                "properties an array",
                json!({"mode": "form", "requestedSchema": {"properties": []}}),
            ),
            ("no property", with(json!({}), Value::Null)),
            ("only free text", with(json!({"q": text()}), Value::Null)),
            (
                "a boolean",
                with(json!({"q": pick(), "z": {"type": "boolean"}}), Value::Null),
            ),
            (
                "a number",
                with(json!({"q": pick(), "z": {"type": "number"}}), Value::Null),
            ),
            (
                "an integer",
                with(json!({"q": pick(), "z": {"type": "integer"}}), Value::Null),
            ),
            (
                "one option",
                with(json!({"q": {"type": "string", "enum": ["a"]}}), Value::Null),
            ),
            (
                "five options",
                with(json!({"q": five_options}), Value::Null),
            ),
            (
                "five choices",
                with(
                    json!({"q1": pick(), "q2": pick(), "q3": pick(), "q4": pick(), "q5": pick()}),
                    Value::Null,
                ),
            ),
            (
                "a numeric const",
                with(
                    json!({"q": {"type": "string", "oneOf": [{"const": 1}, {"const": "b"}]}}),
                    Value::Null,
                ),
            ),
            (
                "an empty enum value",
                with(
                    json!({"q": {"type": "string", "enum": ["", "b"]}}),
                    Value::Null,
                ),
            ),
            (
                "a blank const with no title",
                with(
                    json!({"q": {"type": "string", "oneOf": [{"const": " "}, {"const": "b"}]}}),
                    Value::Null,
                ),
            ),
            (
                "a required free text",
                with(
                    json!({"q": pick(), "q_custom": text()}),
                    json!(["q_custom"]),
                ),
            ),
            (
                "a free text no choice extends",
                with(json!({"q": pick(), "notes": text()}), Value::Null),
            ),
            (
                "two free texts for one choice",
                with(
                    json!({"q": pick(), "q_a": text(), "q_b": text()}),
                    Value::Null,
                ),
            ),
            (
                "a required key that is no property",
                with(json!({"q": pick()}), json!(["missing"])),
            ),
            (
                "a required that is no array",
                with(json!({"q": pick()}), json!("q")),
            ),
        ];
        for (case, params) in cases {
            assert_eq!(form(&params), None, "{case}");
        }
        // The same shapes with what made them unshowable taken out are shown.
        assert!(
            form(&with(
                json!({"q": pick(), "q_custom": text()}),
                json!(["q"])
            ))
            .is_some()
        );
    }

    #[test]
    fn blank_texts_fall_back() {
        let titled = |title: &str| {
            with(
                json!({"q": {"type": "string", "title": title, "enum": ["a", "b"]}}),
                Value::Null,
            )
        };
        let blank_title = request(&titled(" \n "));
        assert_eq!(blank_title["questions"][0]["header"], "Question");

        let mut described = titled("T");
        described["requestedSchema"]["properties"]["q"]["description"] = json!("  ");
        described["message"] = json!(" Pick one ");
        let card = request(&described);
        assert_eq!(card["questions"][0]["question"], "Pick one");
        assert_eq!(card.get("about"), None, "the message is the question");
        described["message"] = Value::Null;
        assert_eq!(request(&described)["questions"][0]["question"], "T");

        let options = with(
            json!({"q": {"type": "string", "oneOf": [
                {"const": "a", "title": "  "},
                {"const": "b", "title": "B", "description": "\n"}]}}),
            Value::Null,
        );
        assert_eq!(
            request(&options)["questions"][0]["options"],
            json!([{"label": "a"}, {"label": "B"}])
        );

        let mut blank_message = with(json!({"q1": pick(), "q2": pick()}), Value::Null);
        blank_message["message"] = json!("   ");
        assert_eq!(request(&blank_message).get("about"), None);
    }

    #[test]
    fn card_texts_are_bounded() {
        let title = format!("{}\n{}", "h".repeat(10), "t".repeat(289));
        let option_description = format!("line\n{}", "x".repeat(495));
        let mut params = with(
            json!({
                "q1": {"type": "string", "title": title, "description": "d".repeat(2000),
                  "oneOf": [
                    {"const": "a", "title": "Same", "description": option_description},
                    {"const": "b", "title": "Same"}]},
                "q2": pick(),
            }),
            Value::Null,
        );
        params["message"] = json!(format!("m\n{}", "m".repeat(498)));
        let card = request(&params);
        let question = &card["questions"][0];
        assert_eq!(
            question["header"],
            format!("{} {}", "h".repeat(10), "t".repeat(69))
        );
        assert_eq!(question["question"], "d".repeat(1000));
        assert_eq!(
            question["options"],
            json!([
                {"label": "Same", "description": format!("line {}", "x".repeat(195))},
                {"label": "Same (2)"},
            ])
        );
        assert_eq!(card["about"]["why"], format!("m {}", "m".repeat(298)));
        let form = form(&params).unwrap();
        let picked = answer(
            json!([{"header": "", "choice": "Same (2)"}, {"header": "", "skipped": true}]),
            false,
        );
        assert_eq!(outcome(&form, &picked), accept(json!({"q1": "b"})));
    }

    #[test]
    fn answers_become_accept_content() {
        let form = form(&two_questions()).unwrap();
        let picks = answer(
            json!([
                {"header": "DB", "choice": "Postgres"},
                {"header": "Features", "choices": ["Logs", "Auth"]},
            ]),
            false,
        );
        assert_eq!(
            outcome(&form, &picks),
            accept(json!({"question_0": "Postgres", "question_1": ["Logs", "Auth"]}))
        );
        let other = answer(
            json!([
                {"header": "DB", "other": " SQLite "},
                {"header": "Features", "skipped": true},
            ]),
            false,
        );
        assert_eq!(
            outcome(&form, &other),
            accept(json!({"question_0_custom": "SQLite"}))
        );
        let skipped = answer(
            json!([
                {"header": "DB", "skipped": true},
                {"header": "Features", "skipped": true},
            ]),
            false,
        );
        assert_eq!(outcome(&form, &skipped), accept(json!({})));
        let unknown = answer(
            json!([
                {"header": "DB", "choice": "MySQL"},
                {"header": "Features", "choices": ["Nope", "Cache"]},
            ]),
            false,
        );
        assert_eq!(
            outcome(&form, &unknown),
            accept(json!({"question_1": ["Cache"]}))
        );
    }

    #[test]
    fn a_dismissed_card_or_a_missing_required_value_declines() {
        let form_two = form(&two_questions()).unwrap();
        let picked = json!([
            {"header": "DB", "choice": "Postgres"},
            {"header": "Features", "choices": ["Logs"]},
        ]);
        assert_eq!(outcome(&form_two, &answer(picked, true)), decline());

        let mut required = two_questions();
        required["requestedSchema"]["required"] = json!(["question_0"]);
        let required = form(&required).unwrap();
        let skipped = answer(
            json!([
                {"header": "DB", "skipped": true},
                {"header": "Features", "choices": ["Logs"]},
            ]),
            false,
        );
        assert_eq!(outcome(&required, &skipped), decline());

        let mut only_choice = one_question();
        let schema = &mut only_choice["requestedSchema"];
        schema["properties"]
            .as_object_mut()
            .unwrap()
            .remove("question_0_custom");
        schema["required"] = json!(["question_0"]);
        let only_choice = form(&only_choice).unwrap();
        let other = answer(json!([{"header": "DB", "other": "SQLite"}]), false);
        assert_eq!(outcome(&only_choice, &other), decline());
    }

    #[test]
    fn unshown_answers_by_method() {
        assert_eq!(unshown(METHOD), json!({"action": "cancel"}));
        assert_eq!(cancel(), json!({"action": "cancel"}));
        assert_eq!(decline(), json!({"action": "decline"}));
        assert_eq!(
            unshown("session/request_permission"),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }
}
