//! `tailscale::keys::*`: auth keys and OAuth clients of the tailnet. A new
//! key's value never comes back: it is stored in the `secrets` worker and the
//! caller gets `secret://NAME`.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::devices::strings;
use super::{FunctionSpec, schema_of, spec};
use crate::api::{Api, Request, secrets, segment};

pub const LIST_ID: &str = "tailscale::keys::list";
pub const GET_ID: &str = "tailscale::keys::get";
pub const CREATE_ID: &str = "tailscale::keys::create";
pub const DELETE_ID: &str = "tailscale::keys::delete";

const LIST_DESC: &str = "List the tailnet's auth keys, OAuth clients and other API credentials that the worker's credential may read, without their values. Without all=true, an OAuth client credential sees only OAuth clients.";
const GET_DESC: &str = "Read one auth key or OAuth client by id, without its value.";
const CREATE_DESC: &str = "Create an auth key (key_type=auth) for adding devices, or an OAuth client (key_type=client). The value is stored in the secrets worker as secret://<store_as>, readable by this worker and the listed consumers, and only that reference is returned; nothing is created when the name is taken. Give each key its own description: after an error that says a key may exist, that is how to find it with keys::list and all=true before trying again.";
const DELETE_DESC: &str = "Revoke and delete an auth key or OAuth client. An auth key then adds no more devices, but devices it already added stay on the tailnet until devices::delete. Whatever uses a deleted OAuth client loses API access, this worker included when it is the worker's own credential. A secret holding the value stays in the secrets worker.";

/// Ends the error of a create whose outcome is unknown.
const MAY_EXIST: &str = "the key may have been created and its value is lost: look for it by its description with keys::list and all=true, and delete it with keys::delete before trying again; when more than one key could be it, delete none and ask the person";

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Key {
    /// Key id.
    pub id: String,
    /// `auth` (adds devices), `client` (an OAuth client), `api` (an API access token) or
    /// `federated`; null when the API does not say.
    pub key_type: Option<String>,
    /// Description given at creation.
    pub description: String,
    /// When it was created (RFC 3339).
    pub created: Option<String>,
    /// When it expires (RFC 3339).
    pub expires: Option<String>,
    /// When it was revoked, if it was.
    pub revoked: Option<String>,
    /// Whether it can no longer be used; null when the API does not say.
    pub invalid: Option<bool>,
    /// Auth keys: usable more than once; null when the API does not say.
    pub reusable: Option<bool>,
    /// Auth keys: devices it adds are removed once offline; null when the API does not say.
    pub ephemeral: Option<bool>,
    /// Auth keys: devices it adds need no approval; null when the API does not say.
    pub preauthorized: Option<bool>,
    /// Tags given to the devices it adds, or that an OAuth client may set.
    pub tags: Vec<String>,
    /// OAuth clients: granted scopes.
    pub scopes: Vec<String>,
}

impl Key {
    /// A key as the API answered it. Without an id it is no answer, not an empty key.
    fn identified(value: &Value) -> Result<Self, String> {
        let key = Self::from_api(value);
        if key.id.is_empty() {
            return Err("api_error: the API answered without a key id".to_string());
        }
        Ok(key)
    }

    fn from_api(value: &Value) -> Self {
        let text = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let opt = |field: &str| {
            value
                .get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && !s.starts_with("0001-01-01"))
                .map(ToOwned::to_owned)
        };
        let create = value
            .pointer("/capabilities/devices/create")
            .unwrap_or(&Value::Null);
        let flag = |field: &str| create.get(field).and_then(Value::as_bool);
        let mut tags = strings(create, "tags");
        if tags.is_empty() {
            tags = strings(value, "tags");
        }
        Self {
            id: text("id"),
            key_type: opt("keyType"),
            description: text("description"),
            created: opt("created"),
            expires: opt("expires"),
            revoked: opt("revoked"),
            invalid: value.get("invalid").and_then(Value::as_bool),
            reusable: flag("reusable"),
            ephemeral: flag("ephemeral"),
            preauthorized: flag("preauthorized"),
            tags,
            scopes: strings(value, "scopes"),
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// Every key the credential may read. Without it, a user's API access token lists only
    /// that user's keys, and an OAuth client only the tailnet's OAuth clients.
    #[serde(default)]
    pub all: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// Keys, without values.
    pub keys: Vec<Key>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyInput {
    /// Key id from keys::list.
    pub key_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeyType {
    /// An auth key, for adding devices.
    Auth,
    /// An OAuth client (trust credential).
    Client,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInput {
    /// Secret name to store the new value under (`secret://<store_as>`); must not exist yet.
    pub store_as: String,
    /// `auth` (default) or `client`.
    #[serde(default = "default_key_type")]
    pub key_type: KeyType,
    /// What it is for, at most 50 letters, digits, spaces and hyphens. Unique, so an
    /// uncertain create can be told from other keys.
    #[serde(default)]
    pub description: Option<String>,
    /// Auth keys: usable more than once.
    #[serde(default)]
    pub reusable: bool,
    /// Auth keys: devices it adds are removed once offline.
    #[serde(default)]
    pub ephemeral: bool,
    /// Auth keys: devices it adds need no approval.
    #[serde(default)]
    pub preauthorized: bool,
    /// Tags for the devices it adds, or that the client may set (required with the
    /// scopes `devices:core` and `auth_keys`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// OAuth clients: scopes to grant, such as `devices:core:read`.
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Auth keys: seconds until it expires (Tailscale's default is 90 days).
    #[serde(default)]
    pub expiry_seconds: Option<u64>,
    /// Workers besides this one that may read the stored value.
    #[serde(default)]
    pub consumers: Vec<String>,
}

fn default_key_type() -> KeyType {
    KeyType::Auth
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CreateOutput {
    /// The new key, without its value.
    pub key: Key,
    /// Where the value is kept: `secret://<store_as>`.
    pub secret: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteOutput {
    /// Key id that was deleted.
    pub key_id: String,
    /// Always true when the call succeeds.
    pub deleted: bool,
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ListInput, ListOutput>(LIST_ID, LIST_DESC),
        spec::<KeyInput, Key>(GET_ID, GET_DESC),
        spec::<CreateInput, CreateOutput>(CREATE_ID, CREATE_DESC),
        spec::<KeyInput, DeleteOutput>(DELETE_ID, DELETE_DESC),
    ]
}

/// The input, without quoting it back: serde's own message repeats a value or a
/// field it cannot use, and an error's text goes into the call's trace.
pub(crate) fn parse<T: DeserializeOwned>(mut input: Value) -> Result<T, String> {
    // Names with a leading `_` are the engine's, such as `_caller_worker_id`, which it adds
    // to a call. Every other unknown field is refused.
    if let Some(fields) = input.as_object_mut() {
        fields.retain(|name, _| !name.starts_with('_'));
    }
    serde_json::from_value(input).map_err(|error| {
        let text = error.to_string();
        if text.starts_with("missing field `") {
            format!("invalid_request: {text}")
        } else {
            "invalid_request: a field is unknown, or its value does not fit the function's request schema".to_string()
        }
    })
}

pub(crate) fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_of::<T>()).expect("schema serializes")
}

/// Registers a function whose input may hold a key pasted by mistake: an
/// observer would get a copy of it, so nobody may observe the function.
macro_rules! register_key_fn {
    ($iii:expr, $api:expr, $id:expr, $desc:expr, $input:ty, $output:ty, $handler:path) => {{
        let api = $api.clone();
        $iii.register_function(
            $id,
            RegisterFunction::new_async(move |input: Value| {
                let api = api.clone();
                async move {
                    let input = parse::<$input>(input).map_err(Error::Handler)?;
                    $handler(&api, input).await.map_err(Error::Handler)
                }
            })
            .description($desc)
            .request_format(schema::<$input>())
            .response_format(schema::<$output>())
            .observable(false),
        );
    }};
}

pub fn register(iii: &IIIClient, api: &Arc<Api>) {
    register_key_fn!(iii, api, LIST_ID, LIST_DESC, ListInput, ListOutput, list);
    register_key_fn!(iii, api, GET_ID, GET_DESC, KeyInput, Key, get);
    register_key_fn!(
        iii,
        api,
        CREATE_ID,
        CREATE_DESC,
        CreateInput,
        CreateOutput,
        create
    );
    register_key_fn!(
        iii,
        api,
        DELETE_ID,
        DELETE_DESC,
        KeyInput,
        DeleteOutput,
        delete
    );
}

pub async fn list(api: &Api, input: ListInput) -> Result<ListOutput, String> {
    let mut request = Request::get(api.tailnet_path("/keys"));
    if input.all {
        request = request.query("all", "true");
    }
    let (body, _) = secrets::withhold(api.send(request).await?.body);
    // Read as an empty list, a broken answer would pass for proof that no key exists.
    let Some(keys) = body.get("keys").and_then(Value::as_array) else {
        return Err(
            "api_error: the API answered without a list of keys; there may still be some"
                .to_string(),
        );
    };
    let keys = keys
        .iter()
        .map(Key::identified)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ListOutput { keys })
}

/// A key's id as a path segment. What is refused is not repeated: it may be a key.
fn key_id(value: &str) -> Result<String, String> {
    if value.contains("tskey-") {
        return Err("invalid_request: key_id takes a key's id, not the key".to_string());
    }
    segment("key_id", value)
        .map_err(|_| "invalid_request: key_id must be letters, digits and `-_.@:` only".to_string())
}

pub async fn get(api: &Api, input: KeyInput) -> Result<Key, String> {
    let path = api.tailnet_path(&format!("/keys/{}", key_id(&input.key_id)?));
    let (body, _) = secrets::withhold(api.send(Request::get(path)).await?.body);
    Key::identified(&body)
}

/// A new key's value, held only until it is stored or used: it never prints.
pub(crate) struct KeyValue(String);

impl KeyValue {
    #[cfg(test)]
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for KeyValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(secrets::WITHHELD)
    }
}

/// Has the admin API make a key; no value when its answer lacks it. `unsure` ends an error
/// after which a key may exist.
pub(crate) async fn mint(
    api: &Api,
    body: Value,
    unsure: &'static str,
) -> Result<(Key, Option<KeyValue>), String> {
    let request = Request::post(api.tailnet_path("/keys"), body).if_unsure(unsure);
    take_value(api.send(request).await?.body, unsure)
}

/// The new key and its value, taken out of the API's answer.
fn take_value(answer: Value, unsure: &str) -> Result<(Key, Option<KeyValue>), String> {
    let (clean, withheld) = secrets::withhold(answer);
    let key = Key::identified(&clean).map_err(|error| format!("{error}; {unsure}"))?;
    let value = withheld.into_iter().find(|taken| taken.path == "/key");
    Ok((key, value.map(|taken| KeyValue(taken.value))))
}

pub async fn create(api: &Api, input: CreateInput) -> Result<CreateOutput, String> {
    // Errors and the secret's name are readable, so a key pasted here must go no further.
    if [&input.store_as]
        .into_iter()
        .chain(&input.description)
        .chain(&input.tags)
        .chain(&input.scopes)
        .chain(&input.consumers)
        .any(|text| text.contains("tskey-"))
    {
        return Err("invalid_request: no field takes a key's value".to_string());
    }
    if input
        .tags
        .iter()
        .any(|t| !t.starts_with("tag:") || t.len() <= 4)
    {
        return Err("invalid_request: tags look like `tag:server`".to_string());
    }
    let mut body = match input.key_type {
        KeyType::Auth => {
            if !input.scopes.is_empty() {
                return Err("invalid_request: scopes are for key_type=client only".to_string());
            }
            let mut body = json!({
                "keyType": "auth",
                "capabilities": { "devices": { "create": {
                    "reusable": input.reusable,
                    "ephemeral": input.ephemeral,
                    "preauthorized": input.preauthorized,
                    "tags": input.tags,
                }}},
            });
            if let Some(seconds) = input.expiry_seconds {
                body["expirySeconds"] = json!(seconds);
            }
            body
        }
        KeyType::Client => {
            if input.scopes.is_empty() {
                return Err("invalid_request: an OAuth client needs at least one scope".to_string());
            }
            // Refused rather than dropped: an OAuth client does not expire.
            if input.expiry_seconds.is_some()
                || input.reusable
                || input.ephemeral
                || input.preauthorized
            {
                return Err("invalid_request: expiry_seconds, reusable, ephemeral and preauthorized are for key_type=auth only".to_string());
            }
            json!({ "keyType": "client", "scopes": input.scopes, "tags": input.tags })
        }
    };
    if let Some(description) = input.description.filter(|d| !d.is_empty()) {
        body["description"] = json!(description);
    }
    // Before the key exists, so a key is never minted only to be lost.
    secrets::ensure_free(api.engine(), &input.store_as).await?;
    secrets::ensure_storable(api.engine(), &input.consumers).await?;
    let (key, value) = mint(api, body, MAY_EXIST).await?;
    let Some(value) = value else {
        return Err(format!(
            "api_error: key {} was created but the API answered without its value; delete it with keys::delete",
            key.id
        ));
    };
    let secret = secrets::store(
        api.engine(),
        &input.store_as,
        value.expose(),
        &input.consumers,
    )
    .await
    .map_err(|error| {
        format!(
            "{error}; key {} was created: if its value is lost, delete it with keys::delete",
            key.id
        )
    })?;
    Ok(CreateOutput { key, secret })
}

pub async fn delete(api: &Api, input: KeyInput) -> Result<DeleteOutput, String> {
    let key_id = key_id(&input.key_id)?;
    let path = api.tailnet_path(&format!("/keys/{key_id}"));
    api.send(Request::new(reqwest::Method::DELETE, path).discard_body())
        .await?;
    Ok(DeleteOutput {
        key_id,
        deleted: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_field_is_refused_but_for_the_engines_own() {
        // Dropped silently, `expirySeconds` would give a key of 90 days, and
        // `consumer` one that nobody else can ever read.
        fn check<T: DeserializeOwned>(known: Value, misspelled: &str) {
            let mut input = known;
            input["_caller_worker_id"] = json!("w1");
            input["_added_later"] = json!(1);
            assert!(parse::<T>(input.clone()).is_ok(), "{input}");
            input[misspelled] = json!(1);
            let error = parse::<T>(input).err().expect("refused");
            assert!(error.starts_with("invalid_request:"), "{error}");
            assert!(!error.contains(misspelled), "{error}");
        }
        check::<CreateInput>(json!({ "store_as": "A" }), "expirySeconds");
        check::<CreateInput>(json!({ "store_as": "A" }), "consumer");
        check::<ListInput>(json!({}), "All");
        check::<KeyInput>(json!({ "key_id": "k1" }), "keyid");
    }

    #[test]
    fn a_new_value_never_prints() {
        let answer = json!({ "id": "k1", "key": "made-up-value" });
        let taken = take_value(answer, MAY_EXIST).unwrap();
        assert_eq!(taken.1.as_ref().unwrap().expose(), "made-up-value");
        let printed = format!("{taken:?}");
        assert!(printed.contains(secrets::WITHHELD), "{printed}");
        assert!(!printed.contains("made-up-value"), "{printed}");
    }
}
