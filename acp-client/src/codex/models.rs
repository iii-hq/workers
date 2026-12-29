//! The models Codex offers, each with its own efforts and speeds.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::peer::{Peer, PeerError};

const LIST_LIMIT: Duration = Duration::from_secs(20);
/// More pages than any list has: a cursor that never ends.
const MAX_PAGES: usize = 20;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    /// What a chat's options name it by, as Codex's ACP adapter does; empty
    /// for one that has only its `model`.
    #[serde(default)]
    id: String,
    /// What a turn names; `id` can differ from it.
    pub model: String,
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    hidden: bool,
    #[serde(default, rename = "supportedReasoningEfforts")]
    pub efforts: Vec<Effort>,
    #[serde(default)]
    pub default_reasoning_effort: Option<String>,
    #[serde(default, rename = "serviceTiers")]
    pub speeds: Vec<Speed>,
    /// The speed the list suggests. Codex doesn't use it by itself: a turn that
    /// names none runs at the standard one.
    #[serde(default)]
    pub default_service_tier: Option<String>,
    #[serde(default)]
    input_modalities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effort {
    /// Codex's own value, such as `xhigh`, `max` or `ultra`: any text, since
    /// a newer Codex brings new ones.
    pub reasoning_effort: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Speed {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
}

impl Model {
    pub fn id(&self) -> &str {
        match self.id.is_empty() {
            true => &self.model,
            false => &self.id,
        }
    }

    pub fn takes_images(&self) -> bool {
        self.input_modalities.iter().any(|kind| kind == "image")
    }
}

/// Every model a person can choose, in Codex's order. One that this worker
/// can't read is left out, not the list. An answer without a list is an
/// error: it says nothing about which models there are.
pub async fn list(peer: &Peer) -> Result<Vec<Model>, PeerError> {
    let mut models = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..MAX_PAGES {
        let params = match &cursor {
            Value::Null => json!({}),
            cursor => json!({"cursor": cursor}),
        };
        let mut page = peer.request("model/list", params, LIST_LIMIT).await?;
        // `get_mut`: an answer that is no object is no panic.
        let mut take = |key: &str| page.get_mut(key).map(Value::take).unwrap_or_default();
        let Value::Array(rows) = take("data") else {
            return Err(PeerError::Unreadable {
                method: "model/list".into(),
            });
        };
        models.extend(rows.into_iter().filter_map(model));
        let next = take("nextCursor");
        if next.is_null() || next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(models)
}

fn model(row: Value) -> Option<Model> {
    match serde_json::from_value::<Model>(row) {
        Ok(model) => Some(model).filter(|model| !model.hidden),
        Err(error) => {
            tracing::warn!(%error, "left out a model of Codex's that could not be read");
            None
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::peer::MAX_LINE_BYTES;
    use super::super::peer::tests::connect;
    use super::*;

    /// What Codex 0.179.0 answered, two pages of models.
    pub(crate) fn recorded() -> Value {
        let text = include_str!("../../tests/fixtures/codex/0.179.0.json");
        serde_json::from_str(text).unwrap()
    }

    /// What `pages` were read as, and the cursor each page was asked with.
    async fn answered(pages: Vec<Value>) -> (Result<Vec<Model>, PeerError>, Vec<Value>) {
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        tokio::join!(list(&peer), async {
            let mut cursors = Vec::new();
            for page in pages {
                let asked = codex.next().await;
                assert_eq!(asked["method"], "model/list");
                cursors.push(asked["params"]["cursor"].clone());
                codex.send(json!({"id": asked["id"], "result": page})).await;
            }
            cursors
        })
    }

    async fn listed(pages: Vec<Value>) -> (Vec<Model>, Vec<Value>) {
        let (models, cursors) = answered(pages).await;
        (models.unwrap(), cursors)
    }

    #[tokio::test]
    async fn the_recorded_models_come_with_all_their_efforts_and_speeds() {
        let Value::Array(pages) = recorded()["model/list"].take() else {
            panic!("the recording has pages");
        };
        let next = pages[0]["nextCursor"].clone();
        let (models, cursors) = listed(pages).await;
        assert_eq!(cursors, [Value::Null, next]);
        assert_eq!(models.len(), 12);
        let first = &models[0];
        assert_eq!(first.model, "gpt-6.3-astra");
        assert!(first.is_default && first.takes_images());
        let efforts: Vec<&str> = (first.efforts.iter())
            .map(|effort| effort.reasoning_effort.as_str())
            .collect();
        let all = [
            "low",
            "medium",
            "high",
            "xhigh",
            "max",
            "ultra",
            "persistent",
        ];
        assert_eq!(efforts, all);
        assert_eq!(first.speeds[0].id, "priority");
        // Another model has fewer.
        let last = models.last().unwrap();
        assert_eq!((last.model.as_str(), last.efforts.len()), ("gpt-5.5", 4));
    }

    /// A newer Codex brings new ones, as it brought `persistent`.
    #[tokio::test]
    async fn efforts_this_worker_does_not_know_stay_with_their_words_and_their_place() {
        let effort = |name: &str, says: &str| json!({"reasoningEffort": name, "description": says});
        let row = json!({
            "model": "m", "displayName": "M", "defaultReasoningEffort": "galactic",
            "supportedReasoningEfforts": [
                effort("ultra", "Delegates"),
                effort("galactic", "Not made yet"),
                effort("low", "Quick"),
            ],
        });
        let (models, _) = listed(vec![json!({"data": [row]})]).await;
        let efforts: Vec<(&str, &str)> = (models[0].efforts.iter())
            .map(|effort| {
                (
                    effort.reasoning_effort.as_str(),
                    effort.description.as_str(),
                )
            })
            .collect();
        assert_eq!(
            efforts,
            [
                ("ultra", "Delegates"),
                ("galactic", "Not made yet"),
                ("low", "Quick")
            ]
        );
        let default = models[0].default_reasoning_effort.as_deref();
        assert_eq!(default, Some("galactic"));
    }

    #[tokio::test]
    async fn hidden_and_unreadable_models_are_left_out_and_a_cursor_that_stays_ends_it() {
        let named = |name: &str| json!({"model": name, "displayName": name});
        let mut hidden = named("secret");
        hidden["hidden"] = json!(true);
        let page = |rows: Vec<Value>| json!({"data": rows, "nextCursor": "same"});
        let pages = vec![
            page(vec![named("a"), hidden, json!({"model": 5})]),
            page(vec![named("b")]),
        ];
        let (models, _) = listed(pages).await;
        let names: Vec<&str> = models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(models[0].efforts.is_empty() && !models[0].takes_images());
    }

    #[tokio::test]
    async fn an_answer_without_a_list_is_an_error_also_on_a_later_page() {
        let unreadable = PeerError::Unreadable {
            method: "model/list".into(),
        };
        let odd = [
            json!("no"),
            json!([1]),
            json!(7),
            Value::Null,
            json!({"data": 1}),
        ];
        for odd in odd {
            let first = json!({"data": [], "nextCursor": "more"});
            for pages in [vec![odd.clone()], vec![first, odd]] {
                assert_eq!(answered(pages).await.0, Err(unreadable.clone()));
            }
        }
        assert_eq!(answered(vec![json!({"data": []})]).await.0, Ok(vec![]));
    }
}
