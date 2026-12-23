//! An agent's `elicitation/create` form as the Chat's question card: which
//! forms the card can show, the card's request, and the ACP answer for the
//! person's answer to it.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use crate::permission::{
    self, AnswerItem, AnswerRequest, MIN_OPTIONS, dropped, single_line, unique_labels,
};

pub const METHOD: &str = "elicitation/create";
/// The card's own limits, from the harness's `ask.rs`, and the notice's.
pub const MAX_QUESTIONS: usize = 4;
/// Most options one choice of a worker's card may have.
pub const MAX_FORM_OPTIONS: usize = 12;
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
    header: String,
    multi: bool,
    /// `(label, value)`, in the card's order; none for a field the person types in.
    options: Vec<(String, Value)>,
    /// The free-text property that takes the person's "Other" text.
    custom: Option<String>,
    /// The length that free text is held to.
    custom_takes: Option<Typed>,
    /// What a field with no options takes.
    typed: Option<Typed>,
}

/// A field the person types in: a text and its length limits, or a number
/// and its bounds.
#[derive(Debug, Clone, PartialEq)]
struct Typed {
    takes: Takes,
    min: Option<Num>,
    max: Option<Num>,
}

/// A number as it was written: digits stay exact, where a float rounds
/// them past 2^53.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    Whole(i128),
    Real(f64),
}

impl Num {
    /// A bound as the schema wrote it.
    fn of(bound: &Value) -> Option<Self> {
        let whole = bound.as_i64().map(i128::from);
        let whole = whole.or_else(|| bound.as_u64().map(i128::from));
        whole
            .map(Self::Whole)
            .or_else(|| bound.as_f64().map(Self::Real))
    }

    /// How this number stands to `other`, with no rounding.
    fn cmp(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Whole(a), Self::Whole(b)) => a.cmp(&b),
            (Self::Real(a), Self::Real(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
            // Past every whole number: a cast would stop at the largest or smallest.
            (Self::Whole(_), Self::Real(b)) if b >= i128::MAX as f64 => Ordering::Less,
            (Self::Whole(_), Self::Real(b)) if b < i128::MIN as f64 => Ordering::Greater,
            // Against the real one's floor, and below it when it has a fraction.
            (Self::Whole(a), Self::Real(b)) => match a.cmp(&(b.floor() as i128)) {
                Ordering::Equal if b.fract() != 0.0 => Ordering::Less,
                order => order,
            },
            (Self::Real(_), Self::Whole(_)) => other.cmp(self).reverse(),
        }
    }

    fn within(self, min: Option<Self>, max: Option<Self>) -> bool {
        min.is_none_or(|min| self.cmp(min) != Ordering::Less)
            && max.is_none_or(|max| self.cmp(max) != Ordering::Greater)
    }
}

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Whole(n) => n.fmt(f),
            Self::Real(n) => n.fmt(f),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Takes {
    Text,
    Number,
    WholeNumber,
}

impl Typed {
    /// `a whole number from 1 to 10`, `2 to 8 characters long`; `None` for
    /// a text of any length.
    fn rule(&self) -> Option<String> {
        let (kind, unit) = match self.takes {
            Takes::Text => ("", " characters long"),
            Takes::Number => ("a number", ""),
            Takes::WholeNumber => ("a whole number", ""),
        };
        let text = self.takes == Takes::Text;
        Some(match (self.min, self.max) {
            (Some(min), Some(max)) if text => format!("{min} to {max}{unit}"),
            (Some(min), Some(max)) => format!("{kind} from {min} to {max}"),
            (Some(min), None) if text => format!("at least {min}{unit}"),
            (Some(min), None) => format!("{kind} of at least {min}"),
            (None, Some(max)) if text => format!("at most {max}{unit}"),
            (None, Some(max)) => format!("{kind} of at most {max}"),
            (None, None) if text => return None,
            (None, None) => kind.to_string(),
        })
    }

    /// The field's value for what the person typed, `None` when the field
    /// does not take it.
    fn value(&self, text: &str) -> Option<Value> {
        let within = |n: Num| n.within(self.min, self.max);
        if self.takes == Takes::Text {
            let length = Num::Whole(text.chars().count() as i128);
            return within(length).then(|| json!(text));
        }
        // A whole number is checked and sent as typed: past 2^53 a float
        // rounds its digits.
        if let Some(typed) = whole(text) {
            let within = within(Num::Whole(typed));
            return match (within, i64::try_from(typed), u64::try_from(typed)) {
                (false, ..) => None,
                (true, Ok(n), _) => Some(json!(n)),
                (true, _, Ok(n)) => Some(json!(n)),
                // Too large to send whole: only a number field takes it, rounded.
                (true, ..) => (self.takes == Takes::Number).then(|| json!(typed as f64)),
            };
        }
        // A fraction, or a whole number past what an `i128` holds.
        let n = text.parse::<f64>().ok().filter(|n| n.is_finite())?;
        (self.takes == Takes::Number && within(Num::Real(n))).then(|| json!(n))
    }
}

/// The card for a form of up to four fields, each a choice of 2 to 12
/// options, a yes or no, a text or a number, else `None`. An optional free
/// text that alone extends one choice's key is that choice's own free text.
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
    // Each question takes one text of its own at most: more fields than
    // that make no card, and are not worth matching against each other.
    if properties.len() > 2 * MAX_QUESTIONS {
        return None;
    }
    let mut asked = Vec::new();
    for (key, property) in properties {
        asked.push((key, property, kind(property)?));
    }
    let mut own: Vec<Vec<&String>> = vec![Vec::new(); asked.len()];
    for (text, _, kind) in &asked {
        let free = matches!(kind, Kind::Typed(typed) if typed.takes == Takes::Text);
        if !free || required.contains(text) {
            continue;
        }
        let extended = asked
            .iter()
            .enumerate()
            .filter(|(_, (key, property, kind))| {
                let listed = matches!(kind, Kind::Choice(..)) && property["type"] != "boolean";
                listed && text.starts_with(&format!("{key}_"))
            })
            .max_by_key(|(_, (key, ..))| key.len());
        if let Some((i, _)) = extended {
            own[i].push(text);
        }
    }
    let own: Vec<Option<&String>> = own
        .into_iter()
        .map(|texts| match texts[..] {
            [text] => Some(text),
            _ => None,
        })
        .collect();
    let asked: Vec<_> = asked
        .into_iter()
        .zip(own.iter().copied())
        .filter(|((key, ..), _)| !own.contains(&Some(*key)))
        .collect();
    if asked.is_empty() || asked.len() > MAX_QUESTIONS {
        return None;
    }

    let one = asked.len() == 1;
    // omp's message for a form with no text of its own says nothing.
    let message = params["message"].as_str().unwrap_or_default();
    let message = Some(message)
        .filter(|m| m.trim() != "Fill in the form")
        .unwrap_or_default();
    let mut message_asked = false;
    let mut questions = Vec::new();
    let mut fields = Vec::new();
    for (i, ((key, property, kind), custom)) in asked.into_iter().enumerate() {
        let (multi, options, typed) = match kind {
            Kind::Choice(multi, options) => (multi, options, None),
            Kind::Typed(typed) => (false, Vec::new(), Some(typed)),
        };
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
        // A field to type in and a yes or no are asked by their own title;
        // the description (a placeholder, a note) follows it.
        let labelled = asks && (typed.is_some() || property["type"] == "boolean");
        // Bounded, so the question itself always has room.
        let note = single_line(description, MAX_DESCRIPTION_CHARS);
        let note = Some(note.as_str()).filter(|note| labelled && !note.is_empty());
        let question = if titled || labelled {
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
        // A typed field says what it takes, after the question.
        let rule = typed.as_ref().and_then(Typed::rule);
        let notes: Vec<&str> = note.into_iter().chain(rule.as_deref()).collect();
        let rule = match notes.is_empty() {
            true => String::new(),
            false => format!(" ({})", notes.join("; ")),
        };
        let room = MAX_QUESTION_CHARS.saturating_sub(rule.chars().count());
        let question: String = question.chars().take(room).chain(rule.chars()).collect();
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
        // A choice with no free text of its own takes only its options.
        if typed.is_none() && custom.is_none() {
            card["free_text"] = json!(false);
        }
        questions.push(card);
        fields.push(Field {
            key: key.clone(),
            header,
            multi,
            options: labels
                .into_iter()
                .zip(options.into_iter().map(|(_, value, _)| value))
                .collect(),
            custom: custom.cloned(),
            custom_takes: custom.and_then(|key| match self::kind(&properties[key]) {
                Some(Kind::Typed(typed)) => Some(typed),
                _ => None,
            }),
            typed,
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
type Choice<'a> = (&'a str, Value, &'a str);

/// One property as the card asks it.
enum Kind<'a> {
    /// Whether several may be picked, and the options.
    Choice(bool, Vec<Choice<'a>>),
    Typed(Typed),
}

/// The whole number the decimal `text` writes, as `3.0` and `1e3` do, read
/// from its digits. `None` for a fraction, and for a number whose digits or
/// power of ten an `i128` cannot hold.
fn whole(text: &str) -> Option<i128> {
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let (units, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = format!("{units}{fraction}").parse::<i128>().ok()?;
    // The number is `digits` times ten to the power of `shift`. An `i32`
    // exponent leaves room for the subtraction.
    let shift = i64::from(exponent.parse::<i32>().ok()?) - fraction.len() as i64;
    if digits == 0 {
        return Some(0);
    }
    let by = 10_i128.checked_pow(u32::try_from(shift.unsigned_abs()).ok()?)?;
    match shift < 0 {
        true => (digits % by == 0).then(|| digits / by),
        false => digits.checked_mul(by),
    }
}

/// How the card asks `property`, `None` for one it cannot ask.
fn kind(property: &Value) -> Option<Kind<'_>> {
    let typed = |takes, min: &str, max: &str| {
        let (min, max) = (Num::of(&property[min]), Num::of(&property[max]));
        Some(Kind::Typed(Typed { takes, min, max }))
    };
    let (multi, list) = match property["type"].as_str()? {
        "string" => (false, property),
        "array" => (true, &property["items"]),
        "boolean" => {
            let options = vec![("Yes", json!(true), ""), ("No", json!(false), "")];
            return Some(Kind::Choice(false, options));
        }
        "number" => return typed(Takes::Number, "minimum", "maximum"),
        "integer" => return typed(Takes::WholeNumber, "minimum", "maximum"),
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
                Some((title.unwrap_or(value), json!(value), description))
            })
            .collect::<Option<_>>()?
    } else if !list["enum"].is_null() {
        list["enum"]
            .as_array()?
            .iter()
            .map(|value| value.as_str().map(|v| (v, json!(v), "")))
            .collect::<Option<_>>()?
    } else if multi {
        return None;
    } else {
        return typed(Takes::Text, "minLength", "maxLength");
    };
    let blank = options.iter().any(|(name, ..)| name.trim().is_empty());
    if blank || !(MIN_OPTIONS..=MAX_FORM_OPTIONS).contains(&options.len()) {
        return None;
    }
    Some(Kind::Choice(multi, options))
}

/// What the person typed for `item`, unless they skipped it.
fn typed_in(item: &AnswerItem) -> Option<&str> {
    let other = item.other.as_deref().map(str::trim);
    other.filter(|o| !o.is_empty() && item.skipped != Some(true))
}

/// What the person typed that its field does not take, as a sentence for
/// the card that asks again; `None` when every typed value fits.
pub fn mistyped(form: &Form, answer: &AnswerRequest) -> Option<String> {
    if answer.dismissed {
        return None;
    }
    let mut answers = form.fields.iter().zip(&answer.answers);
    answers.find_map(|(field, item)| {
        let typed = field.typed.as_ref().or(field.custom_takes.as_ref())?;
        let text = typed_in(item)?;
        let rule = typed.rule().filter(|_| typed.value(text).is_none())?;
        let text = single_line(text, MAX_NOTICE_MESSAGE_CHARS);
        Some(format!("For “{}”, “{text}” is not {rule}.", field.header))
    })
}

/// The ACP answer for the person's answer to the card: what they picked
/// and typed, `decline` when they dismissed it or left a required field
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
        let other = typed_in(item);
        if let Some(typed) = &field.typed {
            // What the field does not take is left out: `mistyped` names it.
            if let Some(value) = other.and_then(|text| typed.value(text)) {
                content.insert(field.key.clone(), value);
            }
            continue;
        }
        let value = |label: &String| {
            let option = field.options.iter().find(|(l, _)| l == label);
            option.map(|(_, value)| value.clone())
        };
        if field.multi {
            let picked: Vec<Value> = item.choices.iter().flatten().filter_map(value).collect();
            if !picked.is_empty() {
                content.insert(field.key.clone(), Value::Array(picked));
            }
        } else if let Some(picked) = item.choice.as_ref().and_then(value) {
            content.insert(field.key.clone(), picked);
        }
        let takes = |text: &&str| {
            let held = field.custom_takes.as_ref();
            held.is_none_or(|typed| typed.value(text).is_some())
        };
        if let (Some(key), Some(other)) = (&field.custom, other.filter(takes)) {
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
        params["message"] = json!("Pick a database");
        let card = request(&params);
        assert_eq!(card["questions"][0]["header"], "Question");
        assert_eq!(card["questions"][0]["question"], "Pick a database");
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
                {"header": "Question 1", "question": "Question 1", "free_text": false,
                 "options": [{"label": "a"}, {"label": "b"}]},
                {"header": "Question 2", "question": "Question 2", "multi_select": true,
                 "free_text": false,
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
        let letters: Vec<String> = ('a'..='m').map(String::from).collect();
        let thirteen_options = json!({"type": "string", "enum": letters});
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
            (
                "one option",
                with(json!({"q": {"type": "string", "enum": ["a"]}}), Value::Null),
            ),
            (
                "thirteen options",
                with(json!({"q": thirteen_options}), Value::Null),
            ),
            (
                "an object",
                with(json!({"q": pick(), "z": {"type": "object"}}), Value::Null),
            ),
            (
                "a list of free texts",
                with(
                    json!({"q": {"type": "array", "items": {"type": "string"}}}),
                    Value::Null,
                ),
            ),
            (
                "five questions",
                with(
                    json!({"q1": pick(), "q2": text(), "q3": {"type": "boolean"},
                        "q4": {"type": "number"}, "q5": pick()}),
                    Value::Null,
                ),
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

    /// A text, a whole number and a yes or no, as a form's own fields.
    fn fields_form() -> Value {
        with(
            json!({
                "name": {"type": "string", "title": "Name", "description": "Service name",
                    "minLength": 2, "maxLength": 8},
                "replicas": {"type": "integer", "title": "Replicas", "minimum": 1, "maximum": 10},
                "tls": {"type": "boolean", "title": "TLS", "description": "Use TLS?"}}),
            json!(["replicas"]),
        )
    }

    // Prevents: a form with a field to type in, or a yes or no, having no card,
    // so the agent hears its question went unanswered and may end the turn.
    #[test]
    fn a_text_a_number_and_a_yes_or_no_are_card_questions() {
        assert_eq!(
            request(&fields_form()),
            json!({"questions": [
                {"header": "Name", "question": "Name (Service name; 2 to 8 characters long)",
                    "options": []},
                {"header": "Replicas", "question": "Replicas (a whole number from 1 to 10)",
                    "options": []},
                {"header": "TLS", "question": "TLS (Use TLS?)", "free_text": false,
                    "options": [{"label": "Yes"}, {"label": "No"}]}]})
        );
        let form = form(&fields_form()).unwrap();
        let typed = answer(
            json!([
                {"header": "Name", "other": " api "},
                {"header": "Replicas", "other": " 3 "},
                {"header": "TLS", "choice": "No"},
            ]),
            false,
        );
        assert_eq!(mistyped(&form, &typed), None);
        assert_eq!(
            outcome(&form, &typed),
            accept(json!({"name": "api", "replicas": 3, "tls": false}))
        );
        // A field left out is left out, and a required one declines.
        let skipped = |header: &str| {
            let mut answers = json!([
                {"header": "Name", "other": "api"},
                {"header": "Replicas", "other": "3"},
                {"header": "TLS", "choice": "Yes"},
            ]);
            let mut items = answers.as_array_mut().unwrap().iter_mut();
            *items.find(|a| a["header"] == header).unwrap() =
                json!({"header": header, "skipped": true});
            outcome(&form, &answer(answers, false))
        };
        assert_eq!(skipped("Name"), accept(json!({"replicas": 3, "tls": true})));
        assert_eq!(skipped("Replicas"), decline());
    }

    // Prevents: what the person typed going to the agent as a value its field
    // does not take, or the turn ending over a typing slip.
    #[test]
    fn a_typed_value_its_field_does_not_take_is_named() {
        let form = form(&fields_form()).unwrap();
        let said = |name: &str, replicas: &str| {
            let typed = json!([
                {"header": "Name", "other": name},
                {"header": "Replicas", "other": replicas},
                {"header": "TLS", "choice": "Yes"},
            ]);
            mistyped(&form, &answer(typed, false))
        };
        let replicas = |typed: &str| {
            Some(format!(
                "For “Replicas”, “{typed}” is not a whole number from 1 to 10."
            ))
        };
        assert_eq!(said("api", "ten"), replicas("ten"));
        assert_eq!(said("api", "0"), replicas("0"));
        assert_eq!(said("api", "11"), replicas("11"));
        assert_eq!(said("api", "3.5"), replicas("3.5"));
        assert_eq!(said("api", "NaN"), replicas("NaN"));
        assert_eq!(said("api", "3.0"), None);
        assert_eq!(
            said("a", "3"),
            Some("For “Name”, “a” is not 2 to 8 characters long.".to_string())
        );
        assert_eq!(
            said("a-long-name", "3"),
            Some("For “Name”, “a-long-name” is not 2 to 8 characters long.".to_string())
        );
        // A dismissed card and a skipped field have nothing typed.
        let dismissed = answer(json!([{"header": "Name", "other": "a"}]), true);
        assert_eq!(mistyped(&form, &dismissed), None);
    }

    // Prevents: a whole number past what a float holds getting by its bound,
    // or reaching the agent as another number than the one typed.
    #[test]
    fn a_whole_number_is_checked_and_sent_as_typed() {
        let typed = |takes, max| Typed {
            takes,
            min: None,
            max,
        };
        let capped = typed(Takes::WholeNumber, Some(Num::Whole(9007199254740992)));
        let sent = |field: &Typed, text: &str| field.value(text).map(|value| value.to_string());
        assert_eq!(
            sent(&capped, "9007199254740992").as_deref(),
            Some("9007199254740992")
        );
        assert_eq!(sent(&capped, "9007199254740993"), None);
        let whole = typed(Takes::WholeNumber, None);
        assert_eq!(
            sent(&whole, "18446744073709551615").as_deref(),
            Some("18446744073709551615")
        );
        assert_eq!(
            sent(&whole, "-9223372036854775808").as_deref(),
            Some("-9223372036854775808")
        );
        // Past what an integer can be sent as, a whole-number field takes nothing.
        assert_eq!(sent(&whole, "18446744073709551616"), None);
        assert_eq!(sent(&whole, "1e30"), None);
        assert_eq!(sent(&whole, "1e3").as_deref(), Some("1000"));
        // A number field takes it as the float it is.
        let number = typed(Takes::Number, None);
        assert_eq!(
            number.value("18446744073709551616"),
            Some(json!(18446744073709551616.0))
        );
        assert_eq!(number.value("1.5"), Some(json!(1.5)));
        // A bound past 2^53 is the one the schema wrote, not its nearest float.
        let form = form(&with(
            json!({"n": {"type": "integer", "maximum": 9007199254740995_i64}}),
            Value::Null,
        ))
        .unwrap();
        let typed = |text: &str| answer(json!([{"header": "Question", "other": text}]), false);
        assert_eq!(
            mistyped(&form, &typed("9007199254740996")).as_deref(),
            Some(
                "For “Question”, “9007199254740996” is not a whole number of at most 9007199254740995."
            )
        );
        assert_eq!(mistyped(&form, &typed("9007199254740995")), None);
        assert_eq!(
            outcome(&form, &typed("9007199254740995")).to_string(),
            r#"{"action":"accept","content":{"n":9007199254740995}}"#
        );
        // A bound with a fraction still holds for a whole number.
        let half = Typed {
            takes: Takes::WholeNumber,
            min: Some(Num::Real(1.5)),
            max: Some(Num::Real(3.5)),
        };
        assert_eq!(half.value("1"), None);
        assert_eq!(half.value("2"), Some(json!(2)));
        assert_eq!(half.value("3"), Some(json!(3)));
        assert_eq!(half.value("4"), None);
    }

    // Prevents: a fraction a float rounds away passing for a whole number, and
    // a whole number written with a point or an exponent losing its last digits.
    #[test]
    fn a_whole_number_is_read_from_its_digits() {
        let whole = Typed {
            takes: Takes::WholeNumber,
            min: None,
            max: None,
        };
        assert_eq!(whole.value("8000000000000000.5"), None);
        assert_eq!(whole.value("3.0000000000000000000001"), None);
        assert_eq!(whole.value("1e-3"), None);
        assert_eq!(whole.value("3.0"), Some(json!(3)));
        assert_eq!(whole.value("1.5e1"), Some(json!(15)));
        assert_eq!(whole.value("1000e-3"), Some(json!(1)));
        // Nothing, however it is written, and an exponent no number has.
        assert_eq!(whole.value("0e39"), Some(json!(0)));
        assert_eq!(whole.value("1.1e-9223372036854775808"), None);
        let sent = whole
            .value("9007199254740993.0")
            .map(|value| value.to_string());
        assert_eq!(sent.as_deref(), Some("9007199254740993"));
    }

    // Prevents: a bound past every integer comparing as equal to the largest
    // or the smallest one.
    #[test]
    fn a_bound_past_every_integer_still_holds() {
        let at_least = Typed {
            takes: Takes::Number,
            min: Some(Num::Real(1e40)),
            max: None,
        };
        assert_eq!(
            at_least.value("170141183460469231731687303715884105727"),
            None
        );
        assert_eq!(at_least.value("1e41"), Some(json!(1e41)));
        let at_most = Typed {
            takes: Takes::Number,
            min: None,
            max: Some(Num::Real(-1e40)),
        };
        assert_eq!(
            at_most.value("-170141183460469231731687303715884105728"),
            None
        );
        assert_eq!(at_most.value("-1e41"), Some(json!(-1e41)));
    }

    // Prevents: a form far past what a card shows holding its turn while
    // every text is matched against every field.
    #[test]
    fn a_form_with_far_too_many_fields_is_refused_at_once() {
        let properties: Map<String, Value> =
            (0..30_000).map(|i| (format!("k{i}"), text())).collect();
        let params = with(Value::Object(properties), Value::Null);
        let started = std::time::Instant::now();
        assert!(form(&params).is_none());
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
    }

    // Prevents: a long description pushing the question itself off the card,
    // and the card past the length the harness takes.
    #[test]
    fn a_long_description_leaves_room_for_the_question() {
        let long = "x".repeat(1000);
        let params = with(
            json!({"name": {"type": "string", "title": "Service name", "description": long,
                "minLength": 2}}),
            Value::Null,
        );
        let card = request(&params);
        let question = card["questions"][0]["question"].as_str().unwrap();
        assert!(question.starts_with("Service name (xxx"), "{question}");
        assert!(
            question.ends_with("x; at least 2 characters long)"),
            "{question}"
        );
        assert_eq!(
            question.chars().count(),
            "Service name (; at least 2 characters long)".len() + MAX_DESCRIPTION_CHARS
        );
    }

    #[test]
    fn a_number_keeps_its_fraction_and_names_the_bound_it_has() {
        let number = |property: Value| {
            let form = form(&with(json!({"n": property}), Value::Null)).unwrap();
            let question = form.request["questions"][0]["question"].clone();
            let typed = answer(json!([{"header": "Question", "other": "2.5"}]), false);
            (question, mistyped(&form, &typed), outcome(&form, &typed))
        };
        assert_eq!(
            number(json!({"type": "number"})),
            (
                json!("Question (a number)"),
                None,
                accept(json!({"n": 2.5}))
            )
        );
        assert_eq!(
            number(json!({"type": "number", "minimum": 0.5})).0,
            json!("Question (a number of at least 0.5)")
        );
        let (question, problem, answered) = number(json!({"type": "integer", "maximum": 2}));
        assert_eq!(question, json!("Question (a whole number of at most 2)"));
        assert_eq!(
            problem,
            Some("For “Question”, “2.5” is not a whole number of at most 2.".to_string())
        );
        // What the field does not take is not sent.
        assert_eq!(answered, accept(json!({})));
        // A whole number too large for a float goes as typed.
        let form = form(&with(json!({"n": {"type": "integer"}}), Value::Null)).unwrap();
        let big = answer(
            json!([{"header": "Question", "other": "9007199254740993"}]),
            false,
        );
        assert_eq!(
            outcome(&form, &big).to_string(),
            r#"{"action":"accept","content":{"n":9007199254740993}}"#
        );
    }

    // Prevents: a lone field's card asking "Fill in the form", or its
    // placeholder, with the question itself nowhere on the card (omp).
    #[test]
    fn a_typed_fields_title_is_its_question() {
        let asked = |message: &str, properties: Value| {
            let mut params = with(properties, Value::Null);
            params["message"] = json!(message);
            request(&params)
        };
        let port = json!({"type": "number", "title": "Which port?", "description": "e.g. 8080",
            "minimum": 1024, "maximum": 65535});
        assert_eq!(
            asked("Fill in the form", json!({"port": port})),
            json!({"questions": [{"header": "Which port?",
                "question": "Which port? (e.g. 8080; a number from 1024 to 65535)",
                "options": []}]})
        );
        // A box's own label, with the form's message as the why.
        let tls = json!({"type": "boolean", "title": "Enable TLS", "description": "Security"});
        assert_eq!(
            asked("Pick the transport", json!({"tls": tls})),
            json!({"questions": [{"header": "Enable TLS", "question": "Enable TLS (Security)",
                "free_text": false, "options": [{"label": "Yes"}, {"label": "No"}]}],
                "about": {"why": "Pick the transport"}})
        );
        // A title that only names the field asks nothing: the message does.
        let named = json!({"type": "number", "title": "port"});
        assert_eq!(
            asked("Which port?", json!({"port": named}))["questions"][0]["question"],
            "Which port? (a number)"
        );
        // omp's message for a form with no text of its own is no why either.
        let two =
            json!({"a": {"type": "string", "title": "A"}, "b": {"type": "string", "title": "B"}});
        assert!(asked("Fill in the form", two).get("about").is_none());
    }

    // Prevents: a text field beside a yes or no (`tls`, `tls_cert`) taken for
    // the yes or no's free text, and so never asked.
    #[test]
    fn a_yes_or_no_has_no_free_text_of_its_own() {
        let params = with(
            json!({"tls": {"type": "boolean", "title": "TLS"},
                "tls_cert": {"type": "string", "title": "Certificate"}}),
            Value::Null,
        );
        assert_eq!(
            request(&params),
            json!({"questions": [
                {"header": "TLS", "question": "TLS", "free_text": false,
                    "options": [{"label": "Yes"}, {"label": "No"}]},
                {"header": "Certificate", "question": "Certificate", "options": []}]})
        );
    }

    // Prevents: text typed in the card's free-text row for a choice the agent
    // gave no free text to, which the worker could only drop.
    #[test]
    fn a_choice_takes_up_to_twelve_options_and_free_text_only_with_its_own() {
        let letters: Vec<String> = ('a'..='l').map(String::from).collect();
        let long = with(
            json!({"q": {"type": "string", "enum": letters}}),
            Value::Null,
        );
        let question = &request(&long)["questions"][0];
        assert_eq!(question["options"].as_array().unwrap().len(), 12);
        assert_eq!(question["free_text"], false);
        let own = with(json!({"q": pick(), "q_custom": text()}), Value::Null);
        assert!(request(&own)["questions"][0].get("free_text").is_none());
    }

    // Prevents: a choice's own free text reaching the agent longer or shorter
    // than the agent's schema takes, when the same text as a field of its own
    // opens the card again.
    #[test]
    fn a_choices_own_free_text_keeps_its_length_bounds() {
        let form = form(&with(
            json!({"q": pick(), "q_custom": {"type": "string", "maxLength": 8}}),
            Value::Null,
        ))
        .unwrap();
        let typed = |text: &str| answer(json!([{"header": "Question", "other": text}]), false);
        let long = typed("a text of twenty char");
        assert_eq!(
            mistyped(&form, &long).as_deref(),
            Some("For “Question”, “a text of twenty char” is not at most 8 characters long.")
        );
        assert_eq!(outcome(&form, &long), accept(json!({})));
        assert_eq!(mistyped(&form, &typed("12345678")), None);
        assert_eq!(
            outcome(&form, &typed("12345678")),
            accept(json!({"q_custom": "12345678"}))
        );
    }

    // Prevents: a text field that is a question of its own being taken for a
    // choice's free text, and so never asked.
    #[test]
    fn a_free_text_that_is_not_one_choices_own_is_a_question() {
        let headers = |params: Value| -> Vec<Value> {
            let questions = request(&params)["questions"].clone();
            let questions = questions.as_array().unwrap().iter();
            questions.map(|q| q["header"].clone()).collect()
        };
        let titled = |title: &str| json!({"type": "string", "title": title});
        let mut choice = pick();
        choice["title"] = json!("Pick");
        // Required, extending no choice, or one of two that extend the same choice.
        assert_eq!(
            headers(with(
                json!({"q": choice, "q_custom": titled("Why")}),
                json!(["q_custom"])
            )),
            [json!("Pick"), json!("Why")]
        );
        assert_eq!(
            headers(with(
                json!({"q": choice, "notes": titled("Notes")}),
                Value::Null
            )),
            [json!("Notes"), json!("Pick")]
        );
        assert_eq!(
            headers(with(
                json!({"q": choice, "q_a": titled("A"), "q_b": titled("B")}),
                Value::Null
            )),
            [json!("Pick"), json!("A"), json!("B")]
        );
        assert_eq!(
            headers(with(json!({"only": titled("Only")}), Value::Null)),
            [json!("Only")]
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
