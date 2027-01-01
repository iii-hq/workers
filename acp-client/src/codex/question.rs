//! What Codex asks the person, and what an MCP server asks them through it,
//! as ACP's form, which the chat shows as a card. Nothing but the person's
//! own answer ever counts: `auto_allow` doesn't reach a form.

use serde_json::{Map, Value, json};

use super::ask::misleads;
use crate::elicitation::{
    self, MAX_DESCRIPTION_CHARS, MAX_HEADER_CHARS, MAX_QUESTION_CHARS, MAX_QUESTIONS, MAX_WHY_CHARS,
};

pub const OWN: &str = "item/tool/requestUserInput";
pub const SERVERS: &str = "mcpServer/elicitation/request";

/// How Codex's own terminal hands on what a person typed beside the choices.
const NONE_OF_THEM: &str = "None of the above";
const TYPED: &str = "user_note: ";

/// The field of a card with one question.
const ANSWER: &str = "answer";
const YES: &str = "yes";
const NO: &str = "no";
/// The longest name of an option a card shows whole.
const MAX_LABEL_CHARS: usize = 80;

/// One question of Codex's or of an MCP server's.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    /// The ACP request, all but its session.
    pub request: Value,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    /// Codex's, by its id of each question; whether it has choices.
    Own(Vec<(String, bool)>),
    /// A form of a server's, by the server's name of each field.
    Form(Vec<String>),
    /// A server wants a yes, which can hold for longer.
    Yes,
}

impl Question {
    /// `None` for one a card can't show, or not whole. `calls` says whether
    /// the chat shows a tool call of the named server with these arguments.
    pub fn new(
        method: &str,
        params: &Value,
        calls: impl Fn(&str, &Value) -> bool,
    ) -> Option<Question> {
        let question = match method {
            OWN => own(params),
            SERVERS => server(params, calls),
            _ => None,
        };
        question.filter(|question| elicitation::form(&question.request).is_some())
    }

    /// What Codex is told, from the answer to the form.
    pub fn answer(&self, answer: Option<&Value>) -> Value {
        let content = answer
            .filter(|answer| answer["action"] == "accept")
            .map(|answer| &answer["content"]);
        let said = match (&self.kind, content) {
            (Kind::Own(questions), content) => {
                return own_answers(questions, content.unwrap_or(&Value::Null));
            }
            (Kind::Form(names), Some(content)) => {
                let named = names.iter().enumerate();
                let filled = named.filter_map(|(i, name)| {
                    let value = content.get(field(i))?;
                    Some((name.clone(), value.clone()))
                });
                let filled: Map<String, Value> = filled.collect();
                // Every field skipped: that agrees to nothing.
                (!filled.is_empty()).then(|| accept(Value::Object(filled), None))
            }
            (Kind::Yes, Some(content)) => match content[ANSWER].as_str() {
                Some(YES) => Some(accept(Value::Null, None)),
                Some(NO) | None => None,
                Some(longer) => Some(accept(Value::Null, Some(longer))),
            },
            (_, None) => None,
        };
        // A no is the person's; a card nobody answered is none.
        let declined = content.is_some() || answer.is_some_and(|a| a["action"] == "decline");
        said.unwrap_or_else(|| refused(if declined { "decline" } else { "cancel" }))
    }
}

/// The answer to a question of this kind that isn't shown; `None` for a
/// request that is no question.
pub fn unshown(method: &str) -> Option<Value> {
    match method {
        OWN => Some(json!({"answers": {}})),
        SERVERS => Some(refused("decline")),
        _ => None,
    }
}

/// Whether Codex asks for something no card may show: what is typed there
/// stays in the chat.
pub fn is_secret(method: &str, params: &Value) -> bool {
    let mut questions = params["questions"].as_array().into_iter().flatten();
    method == OWN && questions.any(|question| question["isSecret"] == true)
}

fn accept(content: Value, persist: Option<&str>) -> Value {
    let meta = persist.map(|persist| json!({ "persist": persist }));
    json!({"action": "accept", "content": content, "_meta": meta})
}

fn refused(action: &str) -> Value {
    json!({"action": action, "content": null, "_meta": null})
}

fn form(message: &str, properties: Map<String, Value>, required: Value) -> Value {
    json!({
        "mode": "form",
        "message": message,
        "requestedSchema": {"type": "object", "properties": properties, "required": required},
    })
}

fn option(value: &str, title: &str, description: &Value) -> Value {
    json!({"const": value, "title": title, "description": description.as_str().unwrap_or_default()})
}

/// The question or field at `i` is `q<i>` on the card, whatever it is called
/// by who asks: the card reads a meaning into names. What is typed beside the
/// choices of Codex's is in `q<i>_other`.
fn field(i: usize) -> String {
    format!("q{i}")
}

fn other(i: usize) -> String {
    format!("q{i}_other")
}

fn own(params: &Value) -> Option<Question> {
    let asked = params["questions"].as_array()?;
    if asked.is_empty() || asked.len() > MAX_QUESTIONS || is_secret(OWN, params) {
        return None;
    }
    let mut properties = Map::new();
    let mut questions: Vec<(String, bool)> = Vec::new();
    for (i, question) in asked.iter().enumerate() {
        let id = question["id"].as_str()?;
        if questions.iter().any(|(known, _)| known == id) {
            return None;
        }
        let said = |key: &str, limit| short(question[key].as_str().unwrap_or_default(), limit);
        let options = question["options"].as_array().filter(|o| !o.is_empty());
        let asks = said("question", MAX_QUESTION_CHARS);
        let mut property = json!({"type": "string", "description": asks});
        if let Some(options) = options {
            property["title"] = json!(said("header", MAX_HEADER_CHARS));
            let options = options.iter().map(|o| {
                let label = o["label"].as_str()?;
                let more = o["description"].as_str().unwrap_or_default();
                let more = json!(short(more, MAX_DESCRIPTION_CHARS));
                Some(option(label, &short(label, MAX_LABEL_CHARS), &more))
            });
            property["oneOf"] = json!(options.collect::<Option<Vec<_>>>()?);
            if question["isOther"] == true {
                properties.insert(other(i), json!({"type": "string"}));
            }
        }
        properties.insert(field(i), property);
        questions.push((id.to_string(), options.is_some()));
    }
    Some(Question {
        // None is required: what the person skips, Codex hears nothing of.
        request: form("", properties, json!([])),
        kind: Kind::Own(questions),
    })
}

/// The start of a text that is too long for its place, which then says so.
fn short(text: &str, limit: usize) -> String {
    match text.chars().count() > limit {
        true => text.chars().take(limit - 1).chain(['…']).collect(),
        false => text.to_string(),
    }
}

fn own_answers(questions: &[(String, bool)], content: &Value) -> Value {
    let mut answers = Map::new();
    for (i, (id, has_choices)) in questions.iter().enumerate() {
        let picked = content[field(i)].as_str().map(str::to_string);
        let mut said: Vec<String> = picked.into_iter().collect();
        if let Some(typed) = content[other(i)].as_str().filter(|_| *has_choices) {
            if said.is_empty() {
                said.push(NONE_OF_THEM.into());
            }
            said.push(format!("{TYPED}{typed}"));
        }
        if !said.is_empty() {
            answers.insert(id.clone(), json!({ "answers": said }));
        }
    }
    json!({ "answers": answers })
}

fn server(params: &Value, calls: impl Fn(&str, &Value) -> bool) -> Option<Question> {
    let name = params["serverName"]
        .as_str()
        .filter(|name| !name.is_empty())?;
    // Anywhere in it: in a field's name, an option or an address too.
    if misleads(&params.to_string()) {
        return None;
    }
    let said = params["message"].as_str().unwrap_or_default().trim();
    match params["mode"].as_str()? {
        "form" => {
            let schema = &params["requestedSchema"];
            let fields = schema["properties"].as_object().filter(|p| !p.is_empty());
            match fields {
                Some(fields) => server_form(name, said, fields, &schema["required"]),
                None => server_yes(name, said, &params["_meta"], calls),
            }
        }
        "url" => server_link(name, said, params["url"].as_str()?),
        _ => None,
    }
}

/// A form of the server's own.
fn server_form(
    name: &str,
    said: &str,
    fields: &Map<String, Value>,
    required: &Value,
) -> Option<Question> {
    let message = whole(format!("{name}: {said}"), MAX_WHY_CHARS)?;
    let mut properties = Map::new();
    for (i, (key, asked)) in fields.iter().enumerate() {
        let mut asked = asked.as_object()?.clone();
        named(&mut asked, "oneOf");
        if let Some(Value::Object(items)) = asked.get_mut("items") {
            named(items, "anyOf");
        }
        // One without a title is known by its name only.
        let title = asked.get("title").and_then(Value::as_str);
        let title = title.filter(|title| !title.trim().is_empty());
        let title = title.unwrap_or(key).to_string();
        // A server can go on with it when the field is skipped.
        if let Some(default) = asked.get("default").filter(|default| !default.is_null()) {
            let default = match default.as_str() {
                Some(text) => format!("“{text}”"),
                None => default.to_string(),
            };
            let skipped = format!("skipped, it can count as {default}");
            let about = asked.get("description").and_then(Value::as_str);
            let about = about.map(str::trim).filter(|about| !about.is_empty());
            // A choice is asked by its description, another field by its title.
            let is_list = ["oneOf", "enum", "items"]
                .iter()
                .any(|key| asked.contains_key(*key));
            let about = match about.or(is_list.then_some(title.as_str())) {
                Some(about) => format!("{about} ({skipped})"),
                None => skipped,
            };
            asked.insert("description".into(), json!(about));
        }
        asked.insert("title".into(), json!(title));
        let asked = Value::Object(asked);
        if !fits(&asked) {
            return None;
        }
        properties.insert(field(i), asked);
    }
    let names: Vec<String> = fields.keys().cloned().collect();
    let place = |key: &Value| names.iter().position(|name| key == name.as_str());
    let required = required.as_array().into_iter().flatten();
    let required: Vec<String> = required
        .map(|key| place(key).map(field))
        .collect::<Option<_>>()?;
    Some(Question {
        request: form(&message, properties, json!(required)),
        kind: Kind::Form(names),
    })
}

/// Whether the card shows all of a field: its texts, and no limit on how many
/// may be picked, which it has no place for.
fn fits(field: &Value) -> bool {
    let within = |text: &Value, limit| {
        let text = text.as_str().unwrap_or_default();
        text.chars().count() <= limit
    };
    let items = &field["items"];
    let lists = [
        &field["oneOf"],
        &items["anyOf"],
        &field["enum"],
        &items["enum"],
    ];
    let options = lists.into_iter().filter_map(Value::as_array).flatten();
    let options: Vec<&Value> = options.collect();
    let least = field["minItems"].as_u64().unwrap_or_default();
    let most = field["maxItems"].as_u64().unwrap_or(u64::MAX);
    if least > 1 || most < options.len() as u64 {
        return false;
    }
    // A choice shows its title above the question, which is its description;
    // the others are asked by their title, with the description after it.
    let is_typed = ["boolean", "number", "integer"].contains(&field["type"].as_str().unwrap_or(""));
    let is_choice = !options.is_empty() && !is_typed;
    let (title, description) = match is_choice {
        true => (MAX_HEADER_CHARS, MAX_QUESTION_CHARS),
        false => (MAX_QUESTION_CHARS / 2, MAX_DESCRIPTION_CHARS),
    };
    within(&field["title"], title)
        && within(&field["description"], description)
        && options.into_iter().all(|option| {
            // One without a title goes by its value.
            let title = option["title"].as_str().unwrap_or_default().trim();
            let shown = if title.is_empty() { "const" } else { "title" };
            within(option, MAX_LABEL_CHARS)
                && within(&option[shown], MAX_LABEL_CHARS)
                && within(&option["description"], MAX_DESCRIPTION_CHARS)
        })
}

/// The older way to name a list's values, a list of names beside them, as
/// the one the card reads, under `key`.
fn named(list: &mut Map<String, Value>, key: &str) {
    let of = |key: &str| list.get(key).and_then(Value::as_array);
    let (Some(values), Some(names)) = (of("enum"), of("enumNames")) else {
        return;
    };
    let options = values.iter().enumerate().map(|(i, value)| {
        let value = value.as_str()?;
        let name = names.get(i).and_then(Value::as_str).unwrap_or(value);
        Some(option(value, name, &Value::Null))
    });
    if let Some(options) = options.collect::<Option<Vec<_>>>() {
        list.insert(key.into(), json!(options));
    }
}

/// A yes or no, for a request with no fields.
fn server_yes(
    name: &str,
    said: &str,
    meta: &Value,
    calls: impl Fn(&str, &Value) -> bool,
) -> Option<Question> {
    if said.is_empty() {
        return None;
    }
    let given = &meta["tool_params"];
    let with = match given.is_null() || *given == json!({}) {
        true => String::new(),
        false => match whole(format!("With: {given}"), MAX_WHY_CHARS) {
            Some(with) => with,
            None if calls(name, given) => "The chat shows what it is called with.".into(),
            None => return None,
        },
    };
    let offers = |longer: &str| {
        let persist = &meta["persist"];
        let mut listed = persist.as_array().into_iter().flatten();
        persist == longer || listed.any(|one| one == longer)
    };
    let mut choices = vec![(YES, "Yes, just this once")];
    for (longer, title) in [
        ("session", "Yes, and don't ask again in this conversation"),
        ("always", "Yes, and never ask again"),
    ] {
        if offers(longer) {
            choices.push((longer, title));
        }
    }
    choices.push((NO, "No"));
    yes(name, said.to_string(), &with, &choices)
}

/// iii opens no address by itself.
fn server_link(name: &str, said: &str, url: &str) -> Option<Question> {
    // One that can't be seen, or looks like another letter, would show the
    // person another address than the server's.
    if url.is_empty() || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let choices = [(YES, "Yes, I open it myself"), (NO, "No")];
    let said = whole(said.to_string(), MAX_WHY_CHARS)?;
    yes(name, format!("Open this page? {url}"), &said, &choices)
}

fn yes(name: &str, question: String, why: &str, choices: &[(&str, &str)]) -> Option<Question> {
    let options: Vec<Value> = (choices.iter())
        .map(|(value, title)| option(value, title, &Value::Null))
        .collect();
    let property = json!({
        "type": "string",
        "title": whole(format!("MCP server {name}"), MAX_HEADER_CHARS)?,
        "description": whole(question, MAX_QUESTION_CHARS)?,
        "oneOf": options,
    });
    let properties = Map::from_iter([(ANSWER.to_string(), property)]);
    Some(Question {
        request: form(why, properties, json!([ANSWER])),
        kind: Kind::Yes,
    })
}

/// `None` for a text the card would cut: nobody can agree to what they
/// don't see.
fn whole(text: String, limit: usize) -> Option<String> {
    (text.chars().count() <= limit).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elicitation;

    fn ask(method: &str, params: &Value) -> Option<Question> {
        Question::new(method, params, |_, _| false)
    }

    /// The card the chat shows, by the worker's own reading of the form.
    fn card(question: &Question) -> Value {
        elicitation::form(&question.request).unwrap().request
    }

    fn accepted(content: Value) -> Value {
        json!({"action": "accept", "content": content})
    }

    fn codexs() -> Value {
        json!({"threadId": "t", "turnId": "u", "itemId": "i", "questions": [
            {"id": "z_first", "header": "Store", "question": "Which one?", "isOther": true, "isSecret": false,
             "options": [{"label": "SQLite (Recommended)", "description": "One file."},
                         {"label": "Postgres", "description": "A server."}]},
            {"id": "a_second", "header": "Tests", "question": "Write some?", "isOther": false, "isSecret": false,
             "options": [{"label": "Yes", "description": ""}, {"label": "No", "description": ""}]},
            {"id": "name", "header": "Name", "question": "What is it called?", "isOther": true, "isSecret": false,
             "options": null},
        ]})
    }

    #[test]
    fn codexs_questions_keep_their_order_and_choices() {
        let card = card(&ask(OWN, &codexs()).unwrap());
        let questions = card["questions"].as_array().unwrap();
        assert_eq!(questions.len(), 3);
        assert_eq!(questions[0]["header"], "Store");
        assert_eq!(questions[0]["question"], "Which one?");
        assert_eq!(
            questions[0]["options"][0],
            json!({"label": "SQLite (Recommended)", "description": "One file."})
        );
        // Typing is offered where Codex takes it.
        assert!(questions[0].get("free_text").is_none());
        assert_eq!(questions[1]["header"], "Tests");
        assert_eq!(questions[1]["free_text"], false);
        assert_eq!(questions[2]["question"], "What is it called?");
        assert_eq!(questions[2]["options"], json!([]));
    }

    #[test]
    fn codex_hears_what_was_picked_and_typed_and_nothing_of_the_rest() {
        let question = ask(OWN, &codexs()).unwrap();
        let answer = |content| question.answer(Some(&accepted(content)))["answers"].clone();
        assert_eq!(
            answer(json!({"q0": "Postgres", "q2": "heron"})),
            json!({"z_first": {"answers": ["Postgres"]}, "name": {"answers": ["heron"]}})
        );
        assert_eq!(
            answer(json!({"q0_other": "DuckDB"})),
            json!({"z_first": {"answers": ["None of the above", "user_note: DuckDB"]}})
        );
        for nothing in [
            None,
            Some(json!({"action": "decline"})),
            Some(json!({"action": "cancel"})),
            Some(accepted(json!({}))),
        ] {
            assert_eq!(question.answer(nothing.as_ref()), json!({"answers": {}}));
        }
    }

    #[test]
    fn a_secret_and_more_questions_than_a_card_has_are_not_asked() {
        let mut secret = codexs();
        secret["questions"][2]["isSecret"] = json!(true);
        assert!(is_secret(OWN, &secret) && !is_secret(OWN, &codexs()));
        assert_eq!(ask(OWN, &secret), None);
        let mut many = codexs();
        let one = many["questions"][1].clone();
        many["questions"] = json!([one, one, one, one, one]);
        assert_eq!(ask(OWN, &many), None);
        assert_eq!(ask(OWN, &json!({"questions": []})), None);
        // The answers of two with one id would be one.
        let mut same = codexs();
        same["questions"][1]["id"] = json!("z_first");
        assert_eq!(ask(OWN, &same), None);
    }

    #[test]
    fn a_long_text_of_codexs_says_that_it_is_cut() {
        let mut long = codexs();
        let label = "l".repeat(100);
        long["questions"][0]["question"] = json!("q".repeat(MAX_QUESTION_CHARS + 1));
        long["questions"][0]["options"][0] =
            json!({"label": label, "description": "d".repeat(300)});
        let question = ask(OWN, &long).unwrap();
        let shown = card(&question)["questions"][0].clone();
        for text in [
            &shown["question"],
            &shown["options"][0]["label"],
            &shown["options"][0]["description"],
        ] {
            assert!(text.as_str().unwrap().ends_with('…'), "{text}");
        }
        // Codex hears its own label.
        let told = question.answer(Some(&accepted(json!({ "q0": label }))));
        assert_eq!(told["answers"]["z_first"]["answers"], json!([label]));
    }

    fn servers(mode: &str, more: Value) -> Value {
        let mut params = json!({"threadId": "t", "turnId": null, "serverName": "docs", "mode": mode,
            "_meta": null, "message": "Delete all pages?"});
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    }

    #[test]
    fn a_yes_or_no_of_a_servers_is_asked_in_its_name() {
        let empty = json!({"type": "object", "properties": {}});
        let question = ask(SERVERS, &servers("form", json!({"requestedSchema": empty}))).unwrap();
        let shown = card(&question);
        assert_eq!(shown["questions"][0]["header"], "MCP server docs");
        assert_eq!(shown["questions"][0]["question"], "Delete all pages?");
        assert_eq!(shown["questions"][0]["free_text"], false);
        let labels = |card: &Value| -> Vec<String> {
            let options = card["questions"][0]["options"].as_array().unwrap().iter();
            options
                .map(|o| o["label"].as_str().unwrap().into())
                .collect()
        };
        assert_eq!(labels(&shown), ["Yes, just this once", "No"]);
        let answer = |content| question.answer(Some(&accepted(content)));
        assert_eq!(
            answer(json!({"answer": "yes"})),
            json!({"action": "accept", "content": null, "_meta": null})
        );
        assert_eq!(answer(json!({"answer": "no"}))["action"], "decline");
        // Nothing said is never a yes.
        assert_eq!(answer(json!({}))["action"], "decline");
        assert_eq!(question.answer(None)["action"], "cancel");
        for action in ["decline", "cancel"] {
            assert_eq!(
                question.answer(Some(&json!({ "action": action })))["action"],
                action
            );
        }

        // Before a tool runs: with what, and for how long a yes may hold.
        let meta = json!({"persist": ["session", "always"], "tool_params": {"page": "all"}});
        let tool = servers("form", json!({"requestedSchema": empty, "_meta": meta}));
        let question = ask(SERVERS, &tool).unwrap();
        let shown = card(&question);
        assert_eq!(shown["about"]["why"], r#"With: {"page":"all"}"#);
        assert_eq!(labels(&shown).len(), 4);
        for longer in ["session", "always"] {
            let said = question.answer(Some(&accepted(json!({ "answer": longer }))));
            assert_eq!(said["_meta"]["persist"], longer);
        }
    }

    #[test]
    fn what_a_card_cant_show_whole_is_not_asked() {
        let empty = json!({"type": "object", "properties": {}});
        let form = |more: Value| {
            let mut params = servers("form", json!({ "requestedSchema": empty }));
            for (key, value) in more.as_object().unwrap() {
                params[key] = value.clone();
            }
            params
        };
        let long = "x".repeat(MAX_QUESTION_CHARS + 1);
        for more in [
            json!({ "message": long }),
            json!({"message": ""}),
            json!({"message": "Delete \u{202e}segap"}),
            json!({"serverName": ""}),
            json!({"serverName": "x".repeat(80)}),
            json!({"mode": "openai/form"}),
            json!({"mode": "made up"}),
            json!({"_meta": {"tool_params": {"text": long}}}),
            json!({"_meta": {"tool_params": long}}),
        ] {
            assert_eq!(ask(SERVERS, &form(more.clone())), None, "{more}");
        }
        // Too much for the card, but the chat has the call.
        let much = form(json!({"_meta": {"tool_params": {"text": long}}}));
        let shows = |server: &str, given: &Value| server == "docs" && given["text"] == long;
        let question = Question::new(SERVERS, &much, shows).unwrap();
        assert_eq!(
            card(&question)["about"]["why"],
            "The chat shows what it is called with."
        );
    }

    #[test]
    fn a_servers_form_is_filled_in_on_the_card() {
        let schema = json!({"type": "object", "required": ["size"], "properties": {
            "size": {"type": "string", "title": "Size", "enum": ["s", "l"], "enumNames": ["Small", "Large"]},
            "tags": {"type": "array", "title": "Tags",
                     "items": {"type": "string", "enum": ["a", "b"], "enumNames": ["Alpha", "Beta"]}},
            "count": {"type": "integer", "title": "How many?", "minimum": 1},
        }});
        let params = servers(
            "form",
            json!({"requestedSchema": schema, "message": "An order"}),
        );
        let question = ask(SERVERS, &params).unwrap();
        let shown = card(&question);
        assert_eq!(shown["about"]["why"], "docs: An order");
        assert_eq!(shown["questions"].as_array().unwrap().len(), 3);
        let labels = shown["questions"].to_string();
        for name in ["Small", "Large", "Alpha", "Beta"] {
            assert!(labels.contains(name), "{name}: {labels}");
        }
        // By the server's own names again, which are sorted here.
        let filled = json!({"q0": 2, "q1": "s", "q2": ["a"]});
        let told = json!({"count": 2, "size": "s", "tags": ["a"]});
        assert_eq!(
            question.answer(Some(&accepted(filled))),
            json!({"action": "accept", "content": told, "_meta": null})
        );
        // All skipped is no yes.
        assert_eq!(
            question.answer(Some(&accepted(json!({})))),
            refused("decline")
        );
        let long = "x".repeat(MAX_WHY_CHARS);
        for more in [
            json!({"requestedSchema": schema, "message": long}),
            json!({"requestedSchema": {"type": "object", "properties": {"a": "text"}}}),
        ] {
            assert_eq!(ask(SERVERS, &servers("form", more)), None);
        }
    }

    fn with_fields(fields: Value) -> Value {
        let schema = json!({"type": "object", "properties": fields});
        servers(
            "form",
            json!({"requestedSchema": schema, "message": "An order"}),
        )
    }

    /// A field is asked by its name when it has no title, and one whose name
    /// goes on from another's is still one of its own.
    #[test]
    fn each_field_of_a_servers_form_is_a_question_of_its_own() {
        let fields = json!({
            "env": {"type": "string", "enum": ["test", "live"]},
            "env_note": {"type": "string", "title": "Reason"},
            "mail": {"type": "string"},
        });
        let question = ask(SERVERS, &with_fields(fields)).unwrap();
        let shown = card(&question);
        let questions = shown["questions"].as_array().unwrap();
        assert_eq!(questions.len(), 3);
        assert_eq!(questions[0]["header"], "env");
        assert_eq!(questions[0]["free_text"], false);
        assert_eq!(questions[1]["question"], "Reason");
        assert_eq!(questions[2]["question"], "mail");
        let told = question.answer(Some(&accepted(json!({"q0": "live", "q1": "why not"}))));
        assert_eq!(
            told["content"],
            json!({"env": "live", "env_note": "why not"})
        );
    }

    #[test]
    fn a_servers_form_a_card_would_cut_is_not_asked() {
        let text = |n| "x".repeat(n);
        for field in [
            json!({"type": "boolean", "title": "Go on?", "description": text(MAX_DESCRIPTION_CHARS + 1)}),
            json!({"type": "string", "title": text(MAX_QUESTION_CHARS)}),
            json!({"type": "string", "title": text(MAX_HEADER_CHARS + 1), "enum": ["a", "b"]}),
            json!({"type": "string", "enum": ["a", text(MAX_LABEL_CHARS + 1)]}),
            json!({"type": "string", "oneOf": [{"const": "a", "title": text(MAX_LABEL_CHARS + 1)}, {"const": "b"}]}),
            json!({"type": "string", "oneOf": [
                {"const": "a", "description": text(MAX_DESCRIPTION_CHARS + 1)}, {"const": "b"}]}),
            json!({"type": "array", "items": {"enum": ["a", text(MAX_LABEL_CHARS + 1)]}}),
            json!({"type": "string", "oneOf": [{"const": text(MAX_LABEL_CHARS + 1), "title": ""}, {"const": "b"}]}),
            json!({"type": "array", "minItems": 2, "items": {"enum": ["a", "b", "c"]}}),
            json!({"type": "array", "maxItems": 1, "items": {"enum": ["a", "b", "c"]}}),
            json!({"type": "string", "enum": ["only"]}),
            json!({"type": "string", "enum": (0..13).map(|n| n.to_string()).collect::<Vec<_>>()}),
        ] {
            assert_eq!(ask(SERVERS, &with_fields(json!({ "a": field }))), None);
        }
        let five = (0..5).map(|n| (format!("f{n}"), json!({"type": "string"})));
        let five = with_fields(Value::Object(five.collect()));
        assert_eq!(ask(SERVERS, &five), None);
        let any =
            json!({"type": "array", "minItems": 1, "maxItems": 2, "items": {"enum": ["a", "b"]}});
        assert!(ask(SERVERS, &with_fields(json!({ "a": any }))).is_some());
    }

    /// What a skipped field can count as is said on the card.
    #[test]
    fn a_fields_default_shows() {
        let fields = json!({
            "share": {"type": "boolean", "title": "Share it?", "default": true},
            "size": {"type": "string", "title": "Size", "enum": ["s", "l"], "default": "l"},
        });
        let shown = card(&ask(SERVERS, &with_fields(fields)).unwrap());
        let asks = |i: usize| shown["questions"][i]["question"].as_str().unwrap();
        assert!(asks(0).contains("can count as true"), "{}", asks(0));
        assert!(asks(1).contains("can count as “l”"), "{}", asks(1));
    }

    #[test]
    fn a_link_shows_its_whole_address() {
        let link = |url: &str| servers("url", json!({"url": url, "message": "Sign in to go on."}));
        let question = ask(SERVERS, &link("https://example.com/in?for=docs")).unwrap();
        let shown = card(&question);
        assert_eq!(
            shown["questions"][0]["question"],
            "Open this page? https://example.com/in?for=docs"
        );
        assert_eq!(shown["about"]["why"], "Sign in to go on.");
        let long = format!("https://example.com/{}", "x".repeat(MAX_QUESTION_CHARS));
        for url in [
            "",
            "https://example.com/a b",
            "https://ex\u{430}mple.com",
            &long,
        ] {
            assert_eq!(ask(SERVERS, &link(url)), None, "{url}");
        }
    }
}
