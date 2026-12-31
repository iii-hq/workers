//! What is in a message: the words that Slack shows, and whom they tell.

use std::collections::HashSet;

use serde_json::Value;

/// Whom a text tells.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Told {
    /// `@channel`, `@here`, `@everyone`, or `@group`, as private channels had it.
    All(&'static str),
    Person(String),
    Group(String),
}

const ALL: [&str; 4] = ["channel", "here", "everyone", "group"];

fn all(word: &str) -> Option<Told> {
    ALL.into_iter().find(|all| *all == word).map(Told::All)
}

/// Whom `text` tells, each once. `plain`: also `@channel` as a person types it,
/// which Slack reads in some places and not in others.
pub fn told(text: &str, plain: bool) -> Vec<Told> {
    let marks = text.split('<').skip(1).filter_map(|rest| {
        let mark = rest.split(['>', '|']).next()?;
        // Without its end it is no mark.
        rest.contains('>').then_some(mark)
    });
    let marks = marks.filter_map(|mark| {
        let id = |id: &str| is_id(id).then(|| id.to_string());
        if let Some(person) = mark.strip_prefix('@') {
            return id(person).map(Told::Person);
        }
        let mark = mark.strip_prefix('!')?;
        match mark.strip_prefix("subteam^") {
            Some(group) => id(group).map(Told::Group),
            None => all(mark),
        }
    });
    let typed = text
        .split('@')
        .skip(1)
        .filter(|_| plain)
        .filter_map(|rest| {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
            all(&rest[..end.unwrap_or(rest.len())])
        });
    once(marks.chain(typed).collect())
}

/// Each once, those that tell everybody first.
pub fn once(told: Vec<Told>) -> Vec<Told> {
    let (mut first, rest): (Vec<_>, Vec<_>) = told
        .into_iter()
        .partition(|told| matches!(told, Told::All(_)));
    first.extend(rest);
    let mut known = HashSet::new();
    first.retain(|told| known.insert(told.clone()));
    first
}

/// An id as Slack writes them.
pub fn is_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit();
    (2..=32).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_uppercase())
        && id.chars().all(plain)
}

pub fn is_conversation(id: &str) -> bool {
    is_id(id) && id.starts_with(['C', 'D', 'G'])
}

pub fn is_person(id: &str) -> bool {
    is_id(id) && id.starts_with(['U', 'W'])
}

/// The time by which Slack names a message.
pub fn is_ts(ts: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    ts.len() <= 32
        && ts
            .split_once('.')
            .is_some_and(|(s, n)| digits(s) && digits(n))
}

/// Blocks or attachments: all the words in them, one block after the other, and
/// whom they tell. None for what is neither a list nor the text of one.
pub fn laid_out(value: &Value) -> Option<(String, Vec<Told>)> {
    let parsed;
    let list = match value {
        Value::Array(list) => list,
        // Slack also takes the list as a text.
        Value::String(text) => {
            parsed = serde_json::from_str::<Vec<Value>>(text).ok()?;
            &parsed
        }
        _ => return None,
    };
    let mut words = Vec::new();
    let mut told = Vec::new();
    for item in list {
        gather("", item, &mut words, &mut told);
    }
    Some((words.join(" "), once(told)))
}

/// Fields that say how something is laid out, and nothing that anybody reads.
const LAYOUT: [&str; 7] = [
    "type",
    "block_id",
    "action_id",
    "callback_id",
    "style",
    "color",
    "mrkdwn_in",
];

fn gather(field: &str, value: &Value, words: &mut Vec<String>, told: &mut Vec<Told>) {
    match value {
        Value::String(text) => match field {
            "user_id" if is_id(text) => told.push(Told::Person(text.clone())),
            "usergroup_id" if is_id(text) => told.push(Told::Group(text.clone())),
            "range" => told.extend(all(text)),
            field if LAYOUT.contains(&field) => {}
            _ => {
                told.extend(self::told(text, true));
                words.push(text.clone());
            }
        },
        Value::Array(items) => {
            for item in items {
                gather(field, item, words, told);
            }
        }
        Value::Object(fields) => {
            for (field, value) in fields {
                gather(field, value, words, told);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn person(id: &str) -> Told {
        Told::Person(id.into())
    }

    #[test]
    fn whoever_a_text_tells_is_found() {
        let text = "Hi <@U1A> and <@W2|ada>, <!subteam^S3|@crew> <!here|x> <@U1A> <#C1|general> \
                    <https://example.com|@channel> &lt;!everyone&gt;";
        let found = [
            Told::All("here"),
            person("U1A"),
            person("W2"),
            Told::Group("S3".into()),
        ];
        assert_eq!(told(text, false), found);
        // As a person types it, only where Slack reads it so.
        assert_eq!(told("Hi @channel, me@here.example", false), []);
        assert_eq!(told("Hi @channel, @channels", true), [Told::All("channel")]);
        assert_eq!(told("<!group>", false), [Told::All("group")]);
        assert_eq!(told("<!channel", false), []);
        assert_eq!(told("a < b @ c", true), []);
    }

    #[test]
    fn blocks_say_all_their_words_and_whom_they_tell() {
        let blocks = json!([
            { "type": "section", "block_id": "b1", "text": { "type": "mrkdwn", "text": "Hello @here" } },
            { "type": "rich_text", "elements": [{ "type": "rich_text_section", "elements": [
                { "type": "user", "user_id": "U1" }, { "type": "broadcast", "range": "everyone" },
                { "type": "link", "url": "https://example.com", "text": "here" } ] }] }
        ]);
        let (words, told) = laid_out(&blocks).unwrap();
        for word in ["Hello @here", "https://example.com", "here"] {
            assert!(words.contains(word), "{words}");
        }
        assert!(
            !words.contains("mrkdwn") && !words.contains("b1"),
            "{words}"
        );
        assert_eq!(
            told,
            [Told::All("here"), Told::All("everyone"), person("U1")]
        );
        assert_eq!(laid_out(&json!(blocks.to_string())), Some((words, told)));
        assert_eq!(laid_out(&json!("nonsense")), None);
        assert_eq!(laid_out(&json!({})), None);
    }

    #[test]
    fn an_id_is_no_name() {
        assert!(is_conversation("C0123ABC") && is_conversation("D1") && is_person("U1"));
        for name in [
            "general", "#general", "@ada", "C1 ", "", "C", "S123", "U1", "C1\n",
        ] {
            assert!(!is_conversation(name), "{name}");
        }
        assert!(is_ts("1405894322.002768"));
        for ts in ["", "1", "1.", ".1", "1.2.3", "a.b", "now"] {
            assert!(!is_ts(ts), "{ts}");
        }
    }
}
