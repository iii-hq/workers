//! Shared data structures used across the state worker.

use iii_helpers::stream::UpdateOp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateSetInput {
    /// Namespace that groups related keys (e.g. `users`, `orders`).
    pub scope: String,
    /// Identifier for the value within the scope.
    pub key: String,
    /// Arbitrary JSON value to store. Replaces any existing value at `scope`/`key`.
    #[serde(alias = "data")]
    pub value: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateGetInput {
    /// Namespace that groups related keys.
    pub scope: String,
    /// Identifier for the value within the scope.
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateDeleteInput {
    /// Namespace that groups related keys.
    pub scope: String,
    /// Identifier for the value to delete within the scope.
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateUpdateInput {
    /// Namespace that groups related keys.
    pub scope: String,
    /// Identifier for the value to update within the scope.
    pub key: String,
    /// Ordered list of update operations applied atomically to the existing value.
    pub ops: Vec<UpdateOp>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateGetGroupInput {
    /// Namespace whose keys should be listed as a group.
    pub scope: String,
}

/// Immutable read result. Cloning keeps the selected version alive without
/// copying its JSON tree. Serialization and schema are exactly a raw JSON Value.
/// The worker has one read path for both direct callers and registered handlers.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct StateValue(pub std::sync::Arc<Value>);

impl From<Value> for StateValue {
    fn from(value: Value) -> Self {
        Self(std::sync::Arc::new(value))
    }
}

impl AsRef<Value> for StateValue {
    fn as_ref(&self) -> &Value {
        &self.0
    }
}

impl std::ops::Deref for StateValue {
    type Target = Value;
    fn deref(&self) -> &Value {
        self.as_ref()
    }
}

impl JsonSchema for StateValue {
    fn schema_name() -> String {
        <Value as JsonSchema>::schema_name()
    }
    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        <Value as JsonSchema>::json_schema(generator)
    }
    fn is_referenceable() -> bool {
        <Value as JsonSchema>::is_referenceable()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateListGroupsInput {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateListGroupsResult {
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateListKeysResult {
    /// Keys stored in the scope, in the adapter's natural order.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateEntriesInput {
    /// Namespace whose entries to read.
    pub scope: String,
    /// The previous page's `next_cursor`, passed back as it came. Omit it for
    /// the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Entries per page: 100 when omitted, at most 500 (more is read as 500).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Read only the keys that start with this text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// Read only these keys, at most 500, without going over the others. The
    /// ones that are not there are left out; `prefix` and `limit` do not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
    /// The greatest keys first; the cursor goes on below the last key given.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
}

/// One key of a scope with its value.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StateEntry {
    pub key: String,
    /// The stored value, whole.
    pub value: StateValue,
    /// Set only when the value is too large to send (over 8 MB): its size in
    /// bytes of JSON. `value` is `null` then, and is not what is stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub omitted_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StateEntriesResult {
    /// The page, in byte order of the keys, or the reverse with `reverse`.
    pub entries: Vec<StateEntry>,
    /// Pass it as `cursor` for the next page. Absent on the last one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Keys in the scope now, or those that match `prefix`, on every page.
    pub total: u64,
    /// The last change that is surely in this page, as the `order` of its
    /// event: one with a greater `order` may be newer than what is here.
    /// Absent where the events have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u64>,
}

/// A scope and how many keys it holds.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StateScope {
    pub name: String,
    pub keys: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateScopesInput {}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StateScopesResult {
    /// Sorted by name. Private scopes are left out.
    pub scopes: Vec<StateScope>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StateScopeOption {
    /// The scope's name.
    pub value: String,
    pub label: String,
    /// How many keys it holds, in words.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StateScopeOptionsResult {
    pub options: Vec<StateScopeOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateWatchersInput {
    /// Namespace of the key.
    pub scope: String,
    /// The key. Omit it for whoever listens to any key of the scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// A function that observes the changes of a key, or the functions that write.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StateWatcher {
    /// The function its observer calls. For an agent's observer
    /// (`harness::observe`) this is always `harness::observer::deliver`.
    pub target: String,
    /// The worker that observes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// What to call it where `target` says nothing to a person: an agent's
    /// observer. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether every write of the key reaches it. False when that depends on
    /// what is written, how or by whom, or on conditions only the harness
    /// knows.
    pub exact: bool,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct StateWatchersResult {
    /// One per function, the ones every write reaches first: at most 100.
    pub watchers: Vec<StateWatcher>,
    /// How many there are, those past the 100 included.
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub enum StateEventType {
    #[serde(rename = "state:created")]
    Created,
    #[serde(rename = "state:updated")]
    Updated,
    #[serde(rename = "state:deleted")]
    Deleted,
}

/// Who called the state function that made a change. Either field may be
/// missing: a call made outside any function (a script, the iii app, `iii
/// call`) has only its worker's name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StateWriter {
    /// The function the write was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// The worker that function runs in, as the engine knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_name: Option<String>,
}

/// One committed state change: the input and output of `state::on-changed`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StateEventData {
    /// Always `state`.
    #[serde(rename = "type")]
    pub message_type: String,
    /// `state:created`, `state:updated` or `state:deleted`.
    pub event_type: StateEventType,
    /// Scope of the changed key.
    pub scope: String,
    /// The changed key.
    pub key: String,
    /// The value before the change; `null` for a created key.
    pub old_value: Option<Value>,
    /// The value after the change; `null` for a deleted key.
    pub new_value: Value,
    /// Who wrote. Absent when the engine did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<StateWriter>,
    /// The place of the change among all of the store's: a later one has a
    /// greater number, whatever order their events arrive in, and whatever
    /// the clock does: the store keeps the last one. Microseconds since the
    /// epoch, or one more than the last. Not kept past what a store loses: a kv
    /// store that died before a save, a Redis that failed over to a replica
    /// that missed writes. Absent when the store could not tell (a Redis user
    /// that may not run `TIME`, or not touch the key `iii-state:order`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_set_input_data_alias() {
        let json = json!({"scope": "s", "key": "k", "data": "hello"});
        let input: StateSetInput = serde_json::from_value(json).unwrap();
        assert_eq!(input.value, json!("hello"));
    }

    #[test]
    fn state_set_input_value_field() {
        let json = json!({"scope": "s", "key": "k", "value": 42});
        let input: StateSetInput = serde_json::from_value(json).unwrap();
        assert_eq!(input.value, json!(42));
    }

    #[test]
    fn state_event_type_serde() {
        let created = StateEventType::Created;
        let json = serde_json::to_value(&created).unwrap();
        assert_eq!(json, json!("state:created"));

        let back: StateEventType = serde_json::from_value(json!("state:updated")).unwrap();
        assert!(matches!(back, StateEventType::Updated));

        let deleted: StateEventType = serde_json::from_value(json!("state:deleted")).unwrap();
        assert!(matches!(deleted, StateEventType::Deleted));
    }

    #[test]
    fn state_event_data_roundtrip() {
        let json = json!({
            "type": "state_event",
            "event_type": "state:created",
            "scope": "users",
            "key": "user-1",
            "old_value": null,
            "new_value": {"name": "Alice"}
        });
        let data: StateEventData = serde_json::from_value(json).unwrap();
        assert_eq!(data.message_type, "state_event");
        assert!(matches!(data.event_type, StateEventType::Created));
        assert!(data.old_value.is_none());
        let back = serde_json::to_value(&data).unwrap();
        assert_eq!(back["type"], "state_event");
    }

    #[test]
    fn state_event_data_serializes_runtime_message_type() {
        let data = StateEventData {
            message_type: "state".to_string(),
            event_type: StateEventType::Created,
            scope: "users".to_string(),
            key: "user-1".to_string(),
            old_value: None,
            new_value: json!({"name": "Alice"}),
            writer: None,
            order: None,
        };

        let json = serde_json::to_value(data).unwrap();
        assert_eq!(json["type"], "state");
        assert_eq!(json["event_type"], "state:created");
        assert!(json.get("writer").is_none(), "an unknown writer is absent");
    }

    #[test]
    fn state_get_delete_group_roundtrip() {
        let _get: StateGetInput =
            serde_json::from_value(json!({"scope": "s", "key": "k"})).unwrap();
        let _del: StateDeleteInput =
            serde_json::from_value(json!({"scope": "s", "key": "k"})).unwrap();
        let _group: StateGetGroupInput = serde_json::from_value(json!({"scope": "s"})).unwrap();
        let _list: StateListGroupsInput = serde_json::from_value(json!({})).unwrap();
    }
}
