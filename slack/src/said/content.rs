//! What a message holds, and what the line says of it.

use serde_json::{Map, Value};

use super::line::{Line, whole};
use super::say::{NAMED, Say};
use super::words::{Told, laid_out, once, told};

/// What a message holds, in every way Slack takes it.
pub struct Content<'a> {
    pub text: Option<&'a str>,
    pub markdown: Option<&'a str>,
    pub blocks: Option<&'a Value>,
    pub also: &'a Map<String, Value>,
}

/// `as_user` may send as somebody else than the token says, by rules of Slack's
/// that depend on the app.
pub fn hides_the_sender(also: &Map<String, Value>) -> Option<&'static str> {
    let given = also.get("as_user").is_some_and(|given| !given.is_null());
    given.then_some("With as_user nobody can say who sends it: leave it out, and choose the token with use_user_token.")
}

/// What a message may have beside its words.
pub const OF_A_MESSAGE: [&str; 12] = [
    "attachments",
    "unfurl_links",
    "unfurl_media",
    "unfurl_app_links",
    "mrkdwn",
    "parse",
    "link_names",
    "username",
    "icon_emoji",
    "icon_url",
    "metadata",
    "as_user",
];

pub fn is_on(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !matches!(text.as_str(), "" | "0" | "false"),
        Some(Value::Number(number)) => number.as_i64() != Some(0),
        Some(_) => true,
    }
}

/// Data that only apps see. In any other form Slack may draw a card from it that
/// everybody in the conversation reads.
fn is_for_apps(metadata: &Value) -> bool {
    metadata.as_object().is_some_and(|fields| {
        fields.len() == 2
            && fields.get("event_type").is_some_and(Value::is_string)
            && fields.get("event_payload").is_some_and(Value::is_object)
    })
}

fn has_words(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.trim().is_empty())
}

/// None for a list without anything in it.
fn has_items(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| match value {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::String(text) => !matches!(text.trim(), "" | "[]"),
        _ => true,
    })
}

impl Content<'_> {
    /// The words of the blocks and of the attachments. None when one of them is no
    /// list that can be read.
    fn laid_out(&self) -> Option<Vec<(&'static str, String, Vec<Told>)>> {
        let both = [
            ("blocks", has_items(self.blocks)),
            ("attachments", has_items(self.also.get("attachments"))),
        ];
        let both = both.into_iter().filter_map(|(what, v)| Some((what, v?)));
        both.map(|(what, value)| laid_out(value).map(|(words, told)| (what, words, told)))
            .collect()
    }

    pub fn refused(&self) -> Option<&'static str> {
        let (text, markdown) = (has_words(self.text), has_words(self.markdown));
        let Some(laid_out) = self.laid_out() else {
            return Some("Its blocks or attachments can't be read.");
        };
        if markdown.is_some() && (text.is_some() || has_items(self.blocks).is_some()) {
            return Some("Slack takes markdown_text only without text and blocks.");
        }
        if text.is_none() && markdown.is_none() && laid_out.is_empty() {
            return Some("There is nothing in the message.");
        }
        let name = self.also.get("username");
        if name.is_some_and(|name| !name.is_string() && !name.is_null()) {
            return Some("Its username can't be read.");
        }
        let metadata = self.also.get("metadata").filter(|data| !data.is_null());
        if metadata.is_some_and(|data| !is_for_apps(data)) {
            return Some(
                "Its metadata has to be an object with event_type and event_payload, and nothing else.",
            );
        }
        None
    }

    /// Whether Slack makes mentions of names that are only written with an `@`.
    fn links_names(&self) -> bool {
        is_on(self.also.get("link_names"))
            || self.also.get("parse").is_some_and(|parse| parse == "full")
    }

    fn told(&self) -> Vec<Told> {
        let mut all = told(self.text.unwrap_or_default(), self.links_names());
        all.extend(told(self.markdown.unwrap_or_default(), true));
        for (_, _, told) in self.laid_out().unwrap_or_default() {
            all.extend(told);
        }
        once(all)
    }

    pub fn people(&self) -> impl Iterator<Item = String> + use<> {
        let people = self.told().into_iter().filter_map(|told| match told {
            Told::Person(id) => Some(id),
            _ => None,
        });
        people.take(NAMED)
    }

    /// Under which name it stands, whom it tells, and what it says.
    pub fn line(&self, say: &Say) -> Line {
        let mut line = Line::default();
        if let Some(name) = has_words(self.also.get("username").and_then(Value::as_str)) {
            line = line.own(format!(", under the name {}", whole(name)));
        }
        if is_on(self.also.get("icon_emoji")) || is_on(self.also.get("icon_url")) {
            line = line.own(", with a picture of its own");
        }
        if is_on(self.also.get("metadata")) {
            line = line.own(", with data for apps");
        }
        line = say.telling(line, &self.told());
        if self.links_names() {
            line = line.own(", and every group it names with an @");
        }
        line = line.own(": ");
        let laid_out = self.laid_out().unwrap_or_default();
        let has_blocks = laid_out.iter().any(|(what, ..)| *what == "blocks");
        let words = has_words(self.text).or(has_words(self.markdown));
        // With blocks, Slack shows the text in notifications alone.
        let mut between = "";
        if let Some(words) = words.filter(|_| !has_blocks) {
            line = line.text(words.trim());
            between = ", ";
        }
        for (what, words, _) in &laid_out {
            line = line
                .own(format!("{between}in {what} (open the whole call) "))
                .text(words.as_str());
            between = ", ";
        }
        match words.filter(|_| has_blocks) {
            Some(words) => line.own(", announced as ").start(words.trim(), 40),
            None => line,
        }
    }
}
