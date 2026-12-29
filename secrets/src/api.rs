//! Request and response shapes of every `secrets::*` function.
//!
//! Every function that names a secret takes an optional `store`: `vault`
//! (the default: the value is encrypted in `vault.json`, referenced as
//! `secret://NAME`) or `env` (the value is an environment variable in the
//! project's `.env` or this worker's environment, referenced as `env://NAME`).
//!
//! Value-carrying types, including [`CompareAndSetRequest`], hold values in
//! [`SecretString`], so their derived `Debug`
//! prints `[REDACTED]`. A request is a JSON object. Its
//! `_caller_worker_id` is set by this worker from the caller the engine
//! names, never taken from the sender.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::detect::SourceKind;
use crate::events::HandedOutEvent;
use crate::once::BoundTo;
use crate::secret::SecretString;

/// Fully qualified ids.
pub mod ids {
    pub const SET: &str = "secrets::set";
    pub const COMPARE_AND_SET: &str = "secrets::compare-and-set";
    pub const ACCESS: &str = "secrets::access";
    pub const DELETE: &str = "secrets::delete";
    pub const GET: &str = "secrets::get";
    pub const LIST: &str = "secrets::list";
    pub const RESOLVE: &str = "secrets::resolve";
    pub const DETECT: &str = "secrets::detect";
    pub const IMPORT: &str = "secrets::import";
    pub const STATUS: &str = "secrets::status";
    pub const BACKEND_REFERENCES: &str = "secrets::backend-references";
    pub const ONCE_SET: &str = "secrets::once::set";
    pub const ONCE_STATUS: &str = "secrets::once::status";
    pub const ONCE_FORGET: &str = "secrets::once::forget";
    /// Private and observable: called with every change event.
    pub const ON_CHANGED: &str = "secrets::on-changed";
    pub const ONCE_HANDED_OUT: &str = "secrets::once::handed-out";
    /// Private and observable: called when a saved secret went to a worker once.
    pub const ONCE_ON_HANDED_OUT: &str = "secrets::once::on-handed-out";
    pub const ALL_FUNCTIONS: [&str; 15] = [
        SET,
        COMPARE_AND_SET,
        ACCESS,
        DELETE,
        GET,
        LIST,
        RESOLVE,
        DETECT,
        IMPORT,
        STATUS,
        BACKEND_REFERENCES,
        ONCE_SET,
        ONCE_STATUS,
        ONCE_FORGET,
        ONCE_HANDED_OUT,
    ];
}

/// Where a secret's value lives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StoreKind {
    /// Encrypted in `vault.json`; referenced as `secret://NAME`.
    #[default]
    Vault,
    /// An environment variable: the project's `.env`, else this worker's
    /// environment; referenced as `env://NAME`. Only who may read it is
    /// recorded here.
    Env,
}

/// Everything about a secret except its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SecretMeta {
    pub name: String,
    /// `secret://NAME` or `env://NAME`, the string to put in versioned
    /// configuration.
    #[serde(rename = "ref")]
    pub reference: String,
    pub store: StoreKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Worker names allowed to resolve the value. Empty: nobody.
    pub consumers: Vec<String>,
    /// Masked value, e.g. `sk-ant…9f2c`; `••••` under 12 characters. Empty
    /// for an environment variable that is not set.
    pub hint: String,
    /// First 16 hex characters of HMAC-SHA256(master key, value). Changes on
    /// rotation. Vault only: an environment value can change outside this
    /// worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Env store: where the variable's value is read from now (the `.env`
    /// path, or this worker's environment); absent when it is not set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_resolved_at: Option<String>,
    /// Worker name of the last successful resolver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_resolved_by: Option<String>,
    /// The worker that keeps the value, when it is not encrypted in
    /// vault.json (`backend: worker`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// The worker that created it with `secrets::compare-and-set`; absent
    /// for its own use; absent when it was created for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SetRequest {
    /// `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`; provider keys reuse their env var name.
    pub name: String,
    /// The credential. Encrypted in the vault, or written as `NAME=value` to
    /// the project's `.env`; never returned except by `secrets::resolve`.
    // `skip_serializing` (this struct is never serialized) is how schemars
    // marks a property `writeOnly`: the contract's mark for a credential,
    // which `approval-gate` keeps from a policy function.
    #[serde(skip_serializing)]
    pub value: SecretString,
    /// `vault` (default) or `env`.
    #[serde(default)]
    pub store: StoreKind,
    /// Worker names allowed to resolve. Omit to keep the current list (`[]` for a new secret).
    #[serde(default)]
    pub consumers: Option<Vec<String>>,
    /// Omit to keep the current description; an empty string clears it.
    #[serde(default)]
    pub description: Option<String>,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or the
    /// content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// Worker-owned conditional writes to the encrypted vault only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompareAndSetRequest {
    pub name: String,
    /// Null means create only if absent; otherwise match the exact current string.
    // Both credentials are marked `writeOnly`, as `SetRequest::value` is.
    #[serde(skip_serializing)]
    pub expected: Option<SecretString>,
    #[serde(skip_serializing)]
    pub value: SecretString,
    /// Required on creation and must include the caller. Existing grants are preserved.
    pub consumers: Option<Vec<String>>,
    /// Lets a new secret name other consumers besides the caller.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareAndSetResponse {
    pub swapped: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AccessRequest {
    pub name: String,
    /// The complete new allowlist of worker names; `[]` revokes everyone.
    pub consumers: Vec<String>,
    /// `vault` (default; the secret must exist) or `env` (shares the
    /// variable, whether or not it is set yet).
    #[serde(default)]
    pub store: StoreKind,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or the
    /// content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NameRequest {
    pub name: String,
    /// `vault` (default) or `env`.
    #[serde(default)]
    pub store: StoreKind,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or the
    /// content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Deserialize, JsonSchema)]
pub struct BackendReferencesRequest {
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct BackendReferencesResponse {
    pub references: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResolveRequest {
    /// `secret://NAME`, `env://NAME`, or a bare `NAME` (the vault).
    #[serde(rename = "ref")]
    pub reference: String,
    /// For a one-use value: what it is used for, equal to the `for` it was
    /// saved with. Any other secret ignores it.
    #[serde(rename = "for", default, skip_serializing)]
    pub bound_to: Option<BoundTo>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// Values to hand out once each, to one worker.
// An unknown field is refused, here and in a field: a `for` that is misspelt or
// in the wrong place would leave a value unbound.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OnceSetRequest {
    /// `^[A-Za-z0-9_-]{16,128}$`, chosen by the caller and never used twice.
    pub request_id: String,
    /// The name of the one worker that may resolve the values.
    pub reader: String,
    /// Seconds until a value nobody read is gone: 1 to 86400, default 3600.
    #[serde(default)]
    pub expires_in_s: Option<u32>,
    /// 1 to 8 values, each with a name of its own. All are saved, or none.
    pub fields: Vec<OnceField>,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or the
    /// content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OnceField {
    /// `^[A-Za-z_][A-Za-z0-9_]{0,31}$`.
    pub name: String,
    /// 1 byte to 64 KB, kept as it is, spaces and line breaks included.
    #[serde(default, skip_serializing)]
    pub value: Option<SecretString>,
    /// In place of `value`: a saved secret whose value the reader gets, as it
    /// is when it reads it. Its consumers don't change. It needs a `for`.
    #[serde(default)]
    pub from: Option<SavedSecret>,
    /// What the value is for, any JSON up to 16 KB: `secrets::resolve` must
    /// bring the same. Left out (or null), it must bring none.
    #[serde(rename = "for", default, skip_serializing)]
    pub bound_to: Option<BoundTo>,
    /// The text is not secret, like a user name: `secrets::resolve` says so
    /// to the reader. Nothing else treats it differently.
    #[serde(default)]
    pub open: bool,
}

/// A secret the person has saved, by its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SavedSecret {
    pub name: String,
    /// `vault` (default) or `env`.
    #[serde(default)]
    pub store: StoreKind,
}

/// The request of `secrets::once::status` and `secrets::once::forget`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct OnceRequest {
    /// The `request_id` the values were saved with.
    pub request_id: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OnceSetResponse {
    /// `secret://once.<id>` for each field.
    pub refs: BTreeMap<String, String>,
    pub expires_at: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OnceState {
    /// No such request, or its time was up long ago.
    Unknown,
    /// At least one value waits for its reader.
    Saved,
    /// Every value was handed out.
    Used,
    /// The time was up before every value was read.
    Expired,
    /// `secrets::once::forget` removed what nobody had read, or came before
    /// anything was saved: a save under this id is refused.
    Forgotten,
}

/// What became of a request, never a value.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OnceStatusResponse {
    pub state: OnceState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refs: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct OnceForgetResponse {
    /// Whether this call changed anything: it removed a value, or made sure
    /// that none is saved under a `request_id` that was unknown so far.
    pub forgotten: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DetectRequest {
    /// Env var names to look for (also the secret names they would be stored under).
    pub names: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportRequest {
    pub name: String,
    /// Where the worker re-reads the value; it never travels through the caller.
    pub source: SourceKind,
    /// `vault` (default) or `env`: copied into the project's `.env` (a
    /// `dotenv` source is only shared, it is already there).
    #[serde(default)]
    pub store: StoreKind,
    /// Omit to keep the current list (`[]` for a new secret).
    #[serde(default)]
    pub consumers: Option<Vec<String>>,
    /// Omit to keep the current description; an empty string clears it.
    #[serde(default)]
    pub description: Option<String>,
    /// Proves the call acts for the person: `III_SECRETS_MANAGER_TOKEN`, or the
    /// content of the file `secrets::status` names in `manager`.
    #[serde(default, skip_serializing)]
    pub manager_token: Option<SecretString>,
    /// Id of the calling connection as the engine names it; any client value is dropped.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResponse {
    pub deleted: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub secrets: Vec<SecretMeta>,
    /// `true`: `secrets::once::set` takes one of these as `from`. A worker
    /// from before that leaves it out.
    pub once_from: bool,
}

/// The answer of `secrets::once::handed-out`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OnceHandedOutResponse {
    /// For each saved secret, the last ten times it went to a worker once; the
    /// newest first.
    pub handed_out: Vec<HandedOutEvent>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResolveResponse {
    pub name: String,
    pub value: SecretString,
    /// `true` for a value that can be read once; left out for a reference that
    /// can be read again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
    /// `true` for a one-use value saved as `open`; left out for any other.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DetectResponse {
    pub results: Vec<DetectResult>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DetectResult {
    pub name: String,
    pub stored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored_hint: Option<String>,
    pub sources: Vec<DetectedSource>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DetectedSource {
    pub kind: SourceKind,
    /// The secrets worker's environment, the `.env` path, or the login shell path.
    pub location: String,
    /// Masked value found there.
    pub hint: String,
    /// The value equals the stored one (same fingerprint).
    pub matches_stored: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeySourceKind {
    Env,
    File,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub vault_path: String,
    /// `env` when III_SECRETS_KEY supplies the master key, else `file`.
    pub key_source: KeySourceKind,
    /// The key file, when `key_source` is `file`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_path: Option<String>,
    pub count: usize,
    /// Vault file format version.
    pub version: u32,
    /// The `.env` the env store reads and writes, when the worker has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_file: Option<String>,
    /// Environment variables shared with at least one worker.
    pub env_count: usize,
    /// Whether the master key can be used now, and why not.
    pub key: KeyHealth,
    /// Where the token that lets a call change any secret is.
    pub manager: ManagerInfo,
}

/// Where the manager token is, never the token itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ManagerInfo {
    /// `env` when III_SECRETS_MANAGER_TOKEN supplies it, else `file`.
    pub token_source: KeySourceKind,
    /// The file that holds it, when `token_source` is `file`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_file: Option<String>,
}

/// Why the master key cannot be used. A `KEY_UNAVAILABLE` error carries the
/// same value at the end of its message, as `(reason: inside_project)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeyReason {
    /// The key file would sit inside the project directory, where it could
    /// be committed next to the vault.
    InsideProject,
    /// The vault was sealed with a key file that is gone.
    Missing,
    /// Nothing has been sealed yet, so there is no key file: the first
    /// stored secret creates it. Not a fault.
    NoMasterKey,
    /// `III_SECRETS_KEY` or the key file does not hold a base64 32-byte key.
    Malformed,
    /// No `HOME`, no `XDG_CONFIG_HOME` and no `key_file`: nowhere to keep a
    /// key file.
    NoLocation,
}

impl KeyReason {
    pub const ALL: [KeyReason; 5] = [
        KeyReason::InsideProject,
        KeyReason::Missing,
        KeyReason::NoMasterKey,
        KeyReason::Malformed,
        KeyReason::NoLocation,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            KeyReason::InsideProject => "inside_project",
            KeyReason::Missing => "missing",
            KeyReason::NoMasterKey => "no_master_key",
            KeyReason::Malformed => "malformed",
            KeyReason::NoLocation => "no_location",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.as_str() == text)
    }
}

/// `secrets::status.key`: the master key's health, read without creating a
/// key file or touching the vault.
#[derive(Debug, Serialize, JsonSchema)]
pub struct KeyHealth {
    /// The key loads and matches the vault.
    pub ok: bool,
    /// Why it cannot be used; absent when `ok`, and when the cause is none of
    /// these (an unreadable key file, a key that does not match the vault).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<KeyReason>,
    /// The key file in use or expected, when the key does not come from
    /// `III_SECRETS_KEY`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_file: Option<String>,
    /// The environment variable that supplies the key instead of a file.
    pub env_var: String,
    /// One shell line for the engine's host that repairs the cause, when one
    /// line does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The credentials a request carries are marked `writeOnly` in its
    /// contract, so a reader of the contract (`approval-gate`, before it asks
    /// a policy function) can keep them out of what it forwards.
    #[test]
    fn request_credentials_are_marked_write_only() {
        let set = serde_json::to_value(schemars::schema_for!(SetRequest)).unwrap();
        assert_eq!(set["properties"]["value"]["writeOnly"], json!(true));
        assert!(set["properties"]["name"].get("writeOnly").is_none());
        let swap = serde_json::to_value(schemars::schema_for!(CompareAndSetRequest)).unwrap();
        assert_eq!(swap["properties"]["value"]["writeOnly"], json!(true));
        assert_eq!(swap["properties"]["expected"]["writeOnly"], json!(true));
        let required = swap["required"].as_array().unwrap();
        assert!(!required.contains(&json!("expected")), "{required:?}");
    }

    /// The same for a one-use value, and for what it is used for: a command
    /// line can be private too.
    #[test]
    fn a_one_use_request_marks_and_redacts_its_values_and_purpose() {
        let schema = serde_json::to_value(schemars::schema_for!(OnceSetRequest)).unwrap();
        assert!(schema["properties"].get("for").is_none());
        let field = &schema["definitions"]["OnceField"]["properties"];
        assert_eq!(field["value"]["writeOnly"], json!(true));
        assert_eq!(field["for"]["writeOnly"], json!(true));
        assert!(field.get("from").is_some());
        assert!(schema["properties"].get("_caller_worker_id").is_none());
        let resolve = serde_json::to_value(schemars::schema_for!(ResolveRequest)).unwrap();
        assert_eq!(resolve["properties"]["for"]["writeOnly"], json!(true));
        assert_eq!(resolve["required"], json!(["ref"]));

        let request: OnceSetRequest = serde_json::from_value(json!({
            "request_id": "request-0000000001", "reader": "ide",
            "fields": [{
                "name": "token", "value": "made-up-value", "for": {"command": "made-up-command"}
            }],
            "manager_token": "made-up-token", "_caller_worker_id": "w-1"
        }))
        .unwrap();
        let printed = format!("{request:?} {request:#?}");
        assert!(!printed.contains("made-up"), "{printed}");
        let resolve: ResolveRequest = serde_json::from_value(
            json!({"ref": "secret://A", "for": {"command": "made-up-command"}}),
        )
        .unwrap();
        assert!(!format!("{resolve:?}").contains("made-up"));
    }

    #[test]
    fn compare_and_set_redacts_both_values_and_hides_caller() {
        let request: CompareAndSetRequest = serde_json::from_value(json!({
            "name": "SESSION", "expected": "old-secret-value", "value": "new-secret-value",
            "_caller_worker_id": "worker-1"
        }))
        .unwrap();
        let debug = format!("{request:?}");
        assert!(!debug.contains("old-secret-value"));
        assert!(!debug.contains("new-secret-value"));
        assert_eq!(request.caller_worker_id.as_deref(), Some("worker-1"));
        let schema = serde_json::to_value(schemars::schema_for!(CompareAndSetRequest)).unwrap();
        assert!(schema["properties"].get("_caller_worker_id").is_none());
        assert_eq!(
            serde_json::to_value(CompareAndSetResponse { swapped: false }).unwrap(),
            json!({"swapped": false})
        );
    }

    #[test]
    fn requests_accept_the_engine_stamped_caller() {
        let resolve: ResolveRequest =
            serde_json::from_value(json!({"ref":"secret://A","_caller_worker_id":"w-1"})).unwrap();
        assert_eq!(resolve.caller_worker_id.as_deref(), Some("w-1"));
        for payload in [
            json!({"name":"A","value":"v","_caller_worker_id":"w-1"}),
            json!({"name":"A","value":"v"}),
        ] {
            serde_json::from_value::<SetRequest>(payload).unwrap();
        }
        serde_json::from_value::<EmptyRequest>(json!({"_caller_worker_id":"w"})).unwrap();
        let set: SetRequest =
            serde_json::from_value(json!({"name":"A","value":"v","_caller_worker_id":"w-2"}))
                .unwrap();
        assert_eq!(set.caller_worker_id.as_deref(), Some("w-2"));
        let access: AccessRequest =
            serde_json::from_value(json!({"name":"A","consumers":[],"_caller_worker_id":"w-3"}))
                .unwrap();
        assert_eq!(access.caller_worker_id.as_deref(), Some("w-3"));
        let name: NameRequest =
            serde_json::from_value(json!({"name":"A","_caller_worker_id":"w-4"})).unwrap();
        assert_eq!(name.caller_worker_id.as_deref(), Some("w-4"));
        let import: ImportRequest =
            serde_json::from_value(json!({"name":"A","source":"dotenv","_caller_worker_id":"w-5"}))
                .unwrap();
        assert_eq!(import.caller_worker_id.as_deref(), Some("w-5"));
        for schema in [
            serde_json::to_value(schemars::schema_for!(SetRequest)).unwrap(),
            serde_json::to_value(schemars::schema_for!(AccessRequest)).unwrap(),
            serde_json::to_value(schemars::schema_for!(NameRequest)).unwrap(),
            serde_json::to_value(schemars::schema_for!(ImportRequest)).unwrap(),
        ] {
            assert!(schema["properties"].get("_caller_worker_id").is_none());
        }
    }

    #[test]
    fn store_defaults_to_the_vault() {
        let set: SetRequest = serde_json::from_value(json!({"name":"A","value":"v"})).unwrap();
        assert_eq!(set.store, StoreKind::Vault);
        let set: SetRequest =
            serde_json::from_value(json!({"name":"A","value":"v","store":"env"})).unwrap();
        assert_eq!(set.store, StoreKind::Env);
        let name: NameRequest = serde_json::from_value(json!({"name":"A"})).unwrap();
        assert_eq!(name.store, StoreKind::Vault);
        assert!(serde_json::from_value::<NameRequest>(json!({"name":"A","store":"disk"})).is_err());
    }

    #[test]
    fn value_carrying_types_redact_debug() {
        let set: SetRequest =
            serde_json::from_value(json!({"name":"A","value":"sk-very-secret-value-1234"}))
                .unwrap();
        let resolved = ResolveResponse {
            name: "A".into(),
            value: "sk-very-secret-value-1234".into(),
            once: false,
            open: false,
        };
        for printed in [format!("{set:?}"), format!("{resolved:#?}")] {
            assert!(!printed.contains("very-secret"), "{printed}");
        }
        // The wire form still carries it.
        assert_eq!(
            serde_json::to_value(&resolved).unwrap()["value"],
            "sk-very-secret-value-1234"
        );
    }

    #[test]
    fn a_value_is_answered_with_once_and_open_only_where_it_is() {
        let answer = |once, open| {
            serde_json::to_value(ResolveResponse {
                name: "A".into(),
                value: "v".into(),
                once,
                open,
            })
            .unwrap()
        };
        assert_eq!(answer(false, false), json!({"name": "A", "value": "v"}));
        assert_eq!(
            answer(true, false),
            json!({"name": "A", "value": "v", "once": true})
        );
        assert_eq!(
            answer(true, true),
            json!({"name": "A", "value": "v", "once": true, "open": true})
        );
        let schema = serde_json::to_value(schemars::schema_for!(ResolveResponse)).unwrap();
        assert_eq!(schema["required"], json!(["name", "value"]));
    }

    #[test]
    fn resolve_schema_hides_the_engine_field() {
        let schema = serde_json::to_value(schemars::schema_for!(ResolveRequest)).unwrap();
        assert!(schema["properties"]["ref"].is_object());
        assert!(schema["properties"].get("_caller_worker_id").is_none());
    }
}
