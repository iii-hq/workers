//! Ways: how the person is reached when they are at no console. A way is a
//! function of another worker. What it stands for, a phone say, is its business;
//! this worker knows none by name.
//!
//! A worker offers one with `notification_way: { name }` in the function's
//! metadata, with `titles: false` if it shows words of its own only. It is used only once the person switched it on, and only while the
//! same worker answers under it. It is called with [`Call`] and answers
//! `{ result: "sent" | "refused" | "unknown" }`.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::decide::{Op, Reached, Rules, ToWay};
use crate::words;

mod quiet;

pub use quiet::Quiet;

/// How long a way has to answer, and the engine to describe a function.
const ANSWER: Duration = Duration::from_secs(15);
const DESCRIBE: Duration = Duration::from_secs(3);
/// Characters of a name another worker gave itself or its way.
const MAX_NAME: usize = 60;
/// What a way sends when it is switched on, whoever did that: a device nobody
/// meant hears of it too.
pub const HELLO: &str = "This device now gets notices from iii";
pub const TEST: &str = "A test from iii";

/// The way that is on. It is one function of one worker: with another worker
/// under it, it is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Way {
    pub function_id: String,
    pub worker: String,
    pub namespace: String,
    /// What its worker calls it. Somebody else's words.
    pub name: String,
    /// The titles may go there. Without it only fixed words do.
    #[serde(default)]
    pub titles: bool,
    /// It shows words of its own, whatever it is given: no titles to ask for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed_words: bool,
    /// It has not said yet that it is on. Nothing goes there before that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_new: bool,
    /// When it was switched on.
    #[serde(default)]
    pub since_ms: i64,
}

impl Way {
    pub fn is_the_same(&self, other: &Self) -> bool {
        self.function_id == other.function_id
            && self.worker == other.worker
            && self.namespace == other.namespace
    }
}

/// What the person set about ways.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Ways {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<Way>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Quiet>,
}

impl Ways {
    pub fn rules(&self, now: i64) -> Rules {
        let quiet = self.quiet.as_ref().filter(|quiet| quiet.hold(now));
        Rules {
            way: self.on.as_ref().map(|way| way.function_id.clone()),
            quiet: quiet.is_some(),
            but: quiet.map(|quiet| quiet.but.clone()).unwrap_or_default(),
        }
    }
}

/// What a way is called with. Nothing else ever goes there: all of it may leave
/// the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Call {
    pub op: Op,
    /// Made up at random. The same one again replaces what was sent with it.
    pub id: String,
    /// Rises with every change. At least the time in milliseconds.
    pub revision: u64,
    /// `needs-you`, `failed`, `limit` and `done` are what iii tells of a chat,
    /// `told` is what somebody sent, `hello` and `test` are about the way.
    pub kind: String,
    /// The words to show. Absent for a take-back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// It should stay until it is taken back.
    pub urgent: bool,
}

impl Call {
    pub fn of(to: ToWay, titles: bool) -> Self {
        let kind = to.own_topic.unwrap_or_else(|| "told".into());
        let fixed = match kind.as_str() {
            "needs-you" => "A chat needs you",
            "failed" => "A chat failed",
            "limit" => "A chat stands at a usage limit",
            "done" => "A chat is finished",
            _ if to.session_id.is_some() => "A chat has something for you",
            _ => "iii has something for you",
        };
        Self {
            title: to.title.map(|title| match titles {
                true => title,
                false => fixed.to_string(),
            }),
            op: to.op,
            id: to.id,
            revision: to.revision,
            kind,
            urgent: to.urgent,
        }
    }

    pub fn about_itself(kind: &str, title: &str, revision: u64) -> Self {
        Self {
            op: Op::Send,
            id: uuid::Uuid::new_v4().simple().to_string(),
            revision,
            kind: kind.into(),
            title: Some(title.into()),
            urgent: false,
        }
    }
}

/// Who answers under a function now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    Way(Way),
    /// It is there and is no way.
    Other,
    /// Nobody does, or nobody can say.
    Nobody,
}

/// The catalogue of the engine, and the calls of a way in it.
pub struct Catalogue {
    bus: Arc<dyn Bus>,
    /// Of this worker. Another one's ways are not offered.
    namespace: String,
}

fn cleaned(name: &Value) -> Option<String> {
    let name = words::told(name.as_str()?, MAX_NAME);
    (!name.is_empty()).then_some(name)
}

impl Catalogue {
    pub fn new(bus: Arc<dyn Bus>, namespace: String) -> Self {
        Self { bus, namespace }
    }

    fn way(&self, function: &Value) -> Option<Way> {
        // As it is, or not at all: it is shown to the person, and compared.
        let text = |name: &str| {
            let text = function[name].as_str()?;
            (words::line(text, MAX_NAME) == text).then(|| text.to_string())
        };
        // Whoever may observe it would read what goes there.
        if function["observable"] != false {
            return None;
        }
        Some(Way {
            function_id: text("function_id")?,
            worker: text("worker_name")?,
            namespace: text("namespace").filter(|namespace| *namespace == self.namespace)?,
            name: cleaned(&function["metadata"]["notification_way"]["name"])?,
            titles: false,
            fixed_words: function["metadata"]["notification_way"]["titles"] == false,
            is_new: true,
            since_ms: 0,
        })
    }

    pub async fn offered(&self) -> Result<Vec<Way>, Error> {
        // A way is for no agent, so its worker may well hide it.
        let all = json!({ "include_internal": true });
        let list = Outgoing::new("engine::functions::list", all, DESCRIBE);
        let list = self.bus.call(list).await?;
        let functions = list["functions"].as_array().into_iter().flatten();
        Ok(functions
            .filter_map(|function| self.way(function))
            .collect())
    }

    pub async fn look_up(&self, function_id: &str) -> Offer {
        let of = json!({ "function_id": function_id, "namespace": self.namespace });
        let info = Outgoing::new("engine::functions::info", of, DESCRIBE);
        match self.bus.call(info).await {
            Ok(function) if function["function_id"] == function_id => {
                self.way(&function).map_or(Offer::Other, Offer::Way)
            }
            _ => Offer::Nobody,
        }
    }

    pub async fn call(&self, way: &Way, call: &Call) -> Reached {
        let to = Outgoing::new(way.function_id.clone(), json!(call), ANSWER)
            .in_namespace(way.namespace.clone());
        match self.bus.call(to).await {
            Ok(answer) => match answer["result"].as_str() {
                Some("sent") => Reached::Sent,
                Some("refused") => Reached::Refused,
                _ => Reached::Unknown,
            },
            // Nobody was called.
            Err(Error::NotConnected) => Reached::Refused,
            Err(Error::Remote { code, .. }) if code == "function_not_found" => Reached::Refused,
            // Not what it said: that may be anything.
            Err(_) => {
                tracing::warn!("the way to the person did not answer");
                Reached::Unknown
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_way(own_topic: Option<&str>, chat: Option<&str>) -> ToWay {
        ToWay {
            way: "ntfy::tell".into(),
            op: Op::Send,
            id: "random".into(),
            revision: 7,
            title: Some("The payment to Miller failed".into()),
            urgent: true,
            own_topic: own_topic.map(str::to_string),
            topic: Some("build-red".into()),
            session_id: chat.map(str::to_string),
        }
    }

    #[test]
    fn without_a_yes_to_titles_only_fixed_words_go_there() {
        for (topic, chat, title) in [
            (Some("needs-you"), Some("s_1"), "A chat needs you"),
            (Some("done"), Some("s_1"), "A chat is finished"),
            (None, Some("s_1"), "A chat has something for you"),
            (None, None, "iii has something for you"),
        ] {
            let call = Call::of(to_way(topic, chat), false);
            assert_eq!(call.title.as_deref(), Some(title));
            assert!(!json!(call).to_string().contains("Miller"));
        }
        let call = Call::of(to_way(None, None), true);
        assert_eq!(call.title.as_deref(), Some("The payment to Miller failed"));
    }

    #[test]
    fn nothing_but_the_id_the_kind_and_the_words_goes_there() {
        let call = json!(Call::of(to_way(None, Some("s_1")), true));
        let mut fields: Vec<_> = call.as_object().unwrap().keys().cloned().collect();
        fields.sort();
        assert_eq!(fields, ["id", "kind", "op", "revision", "title", "urgent"]);
        let text = call.to_string();
        assert!(
            !text.contains("s_1") && !text.contains("build-red"),
            "{text}"
        );
        let back = ToWay {
            op: Op::TakeBack,
            title: None,
            ..to_way(None, None)
        };
        let back = json!(Call::of(back, true));
        assert_eq!(
            (&back["op"], back.get("title")),
            (&json!("take-back"), None)
        );
    }
}
