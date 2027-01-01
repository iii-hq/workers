//! What reaches observers. The id belongs to the change, so another delivery
//! carries the same one.

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::print;
use crate::bus::Event;
use crate::titles;

#[derive(Deserialize, Serialize, JsonSchema)]
struct Change<T> {
    /// The same id every time this change is delivered.
    event_id: String,
    #[serde(flatten)]
    fields: T,
}

/// The change is known by what it says, its revision among it.
pub(crate) fn change(function_id: &'static str, fields: impl Serialize) -> Event {
    let fields = json!(fields);
    let event_id = print(&[function_id, &fields.to_string()]);
    told(function_id, event_id, fields)
}

/// Somebody switched something: the same switch again is another change, and
/// says the same. It is told of once.
pub(super) fn switched(function_id: &'static str, fields: impl Serialize) -> Event {
    let event_id = uuid::Uuid::new_v4().simple().to_string();
    told(function_id, event_id, fields)
}

fn told(function_id: &'static str, event_id: String, fields: impl Serialize) -> Event {
    Event {
        function_id,
        event: json!(Change { event_id, fields }),
        waits: true,
    }
}

/// A private function whose handler returns what it is called with.
pub(super) fn event<T>(iii: &IIIClient, id: &'static str, description: &'static str) -> FunctionRef
where
    T: DeserializeOwned + Serialize + JsonSchema + Send + 'static,
{
    iii.register_function(
        id,
        RegisterFunction::new(|event: Change<T>| Ok::<_, Error>(event))
            .description(description)
            .metadata(titles::metadata(id))
            .private(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{Changed, ON_CHANGED_FN};

    #[test]
    fn the_same_change_keeps_its_id() {
        let gone = Changed::TakeBack {
            id: "build".into(),
            revision: 9,
        };
        let first = change(ON_CHANGED_FN, &gone).event;
        let again = change(ON_CHANGED_FN, &gone).event;
        assert!(first["event_id"].is_string());
        assert_eq!(first["event_id"], again["event_id"]);
        let heard: Change<Changed> = serde_json::from_value(first).unwrap();
        assert_eq!(json!(heard), again);
    }
}
