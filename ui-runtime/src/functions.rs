//! The app's calls (app projects/worker-ui-on-engine, "The app's calls"): `ui-runtime::open`, `post`, `renew`,
//! `close` and `gc`. Errors are `Error::Remote` with the contract's codes.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::bundle;
use crate::quickjs;
use crate::runtime::{PostEntry, RtError, Runtime, validate_hash, validate_ns};

pub const OPEN_FN: &str = "ui-runtime::open";
pub const POST_FN: &str = "ui-runtime::post";
pub const RENEW_FN: &str = "ui-runtime::renew";
pub const CLOSE_FN: &str = "ui-runtime::close";
pub const GC_FN: &str = "ui-runtime::gc";

fn remote(e: RtError) -> Error {
    Error::Remote {
        code: e.code().to_string(),
        message: e.message(),
        stacktrace: None,
    }
}

/// An input whose error never repeats a value of it. serde's own words quote one of the wrong type, an error goes to
/// the engine's traces, and this one may be what the person typed: it says where, and what was expected there.
#[derive(Debug, Clone)]
pub struct Unquoted<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Unquoted<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let input = Value::deserialize(input)?;
        serde_path_to_error::deserialize(input)
            .map(Self)
            .map_err(|e| {
                let (at, said) = (e.path().to_string(), e.inner().to_string());
                // Both ends are the type's own words: the name of a field, and what follows the value.
                let said = if said.starts_with("missing field `") {
                    &said
                } else if let Some(expected) = said.rfind("expected ") {
                    &said[expected..]
                } else {
                    "not valid"
                };
                serde::de::Error::custom(format_args!("{at}: {said}"))
            })
    }
}

impl<T: JsonSchema> JsonSchema for Unquoted<T> {
    fn is_referenceable() -> bool {
        T::is_referenceable()
    }
    fn schema_name() -> String {
        T::schema_name()
    }
    fn schema_id() -> std::borrow::Cow<'static, str> {
        T::schema_id()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        T::json_schema(generator)
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct OpenInput {
    /// The app's id for this VM, `^[A-Za-z0-9._:-]{1,128}$`; observe `ui-runtime::on-vm-event {vm_id}` first.
    pub vm_id: String,
    /// The worker whose UI runs: `<ns>::native-ui` holds its descriptor and serves its bundle.
    pub ns: String,
    /// The sha256 of the bundle the app expects (the descriptor's `bundle.hash`), 64 lowercase hex.
    pub hash: String,
    /// The engine namespace of the descriptor when several have it (default `default`).
    #[serde(default)]
    pub namespace: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OpenOutput {
    /// The VM's engine, "quickjs 2026-06-04".
    pub engine: String,
    /// The VM's C ABI.
    pub abi: i32,
    /// How long the VM lives without `renew` or `post`.
    pub lease_ms: u64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PostInput {
    pub vm_id: String,
    /// The VM's posts counted from 0: applied in this order.
    pub seq: u64,
    pub entries: Vec<PostEntryInput>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PostEntryInput {
    /// One host→VM entry in json-v0, a JSON array as text (`[2,4,1,[]]`).
    pub text: String,
    /// Replaces a queued entry with the same key.
    #[serde(default)]
    pub key: Option<String>,
    /// May be dropped when the VM falls behind.
    #[serde(default)]
    pub drop: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct VmIdInput {
    pub vm_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Empty {}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct RenewOutput {
    pub lease_ms: u64,
}

/// Checks an `open`'s arguments.
pub fn check_open(input: &OpenInput) -> Result<(), RtError> {
    crate::runtime::validate_vm_id(&input.vm_id)?;
    validate_ns(&input.ns)?;
    validate_hash(&input.hash)?;
    Ok(())
}

/// The entries of a post, each a JSON array.
pub fn check_entries(entries: Vec<PostEntryInput>) -> Result<Vec<PostEntry>, RtError> {
    entries
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let is_array = e.text.trim_start().starts_with('[')
                && serde_json::from_str::<serde::de::IgnoredAny>(&e.text).is_ok();
            if !is_array {
                return Err(RtError::InvalidArgs(format!(
                    "entries[{i}].text must be a JSON array"
                )));
            }
            Ok(PostEntry {
                text: e.text,
                key: e.key,
                drop: e.drop,
            })
        })
        .collect()
}

pub fn register(iii: &Arc<IIIClient>, runtime: &Runtime) {
    let (rt, client) = (runtime.clone(), iii.clone());
    iii.register_function(
        OPEN_FN,
        RegisterFunction::new_async(move |Unquoted(input): Unquoted<OpenInput>| {
            let (rt, client) = (rt.clone(), client.clone());
            async move {
                check_open(&input).map_err(remote)?;
                let reservation = rt.reserve(&input.vm_id).map_err(remote)?;
                let source =
                    bundle::fetch(&client, &input.ns, &input.hash, input.namespace.as_deref())
                        .await
                        .map_err(remote)?;
                rt.start(reservation, &input.ns, source, &input.hash);
                Ok::<_, Error>(OpenOutput {
                    engine: quickjs::engine().to_string(),
                    abi: quickjs::abi(),
                    lease_ms: rt.config().lease.as_millis() as u64,
                })
            }
        })
        .description(
            "Open a VM for a worker's native UI (the iii app's): fetch <ns>::native-ui's bundle, check it \
             against hash, compile and start loading it. Observe ui-runtime::on-vm-event {vm_id} first.",
        ),
    );

    let rt = runtime.clone();
    iii.register_function(
        POST_FN,
        RegisterFunction::new(move |Unquoted(input): Unquoted<PostInput>| {
            let entries = check_entries(input.entries).map_err(remote)?;
            rt.post(&input.vm_id, input.seq, entries).map_err(remote)?;
            Ok::<_, Error>(Empty {})
        })
        .description(
            "Queue host→VM entries (json-v0) for a VM's next turn, applied in seq order; renews the lease.",
        ),
    );

    let rt = runtime.clone();
    iii.register_function(
        RENEW_FN,
        RegisterFunction::new(move |Unquoted(input): Unquoted<VmIdInput>| {
            let lease = rt.renew(&input.vm_id).map_err(remote)?;
            Ok::<_, Error>(RenewOutput {
                lease_ms: lease.as_millis() as u64,
            })
        })
        .description("Renew a VM's lease: it closes when the app stops renewing it."),
    );

    let rt = runtime.clone();
    iii.register_function(
        CLOSE_FN,
        RegisterFunction::new(move |Unquoted(input): Unquoted<VmIdInput>| {
            rt.close(&input.vm_id);
            Ok::<_, Error>(Empty {})
        })
        .description("Close a VM (an unknown id too). No event follows."),
    );

    let rt = runtime.clone();
    iii.register_function(
        GC_FN,
        RegisterFunction::new(move |Unquoted(input): Unquoted<VmIdInput>| {
            rt.gc(&input.vm_id).map_err(remote)?;
            Ok::<_, Error>(Empty {})
        })
        .description("Run a VM's cycle collector at its next turn."),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entries_must_be_arrays() {
        let ok = check_entries(vec![PostEntryInput {
            text: "[2,4,1,[]]".into(),
            key: None,
            drop: false,
        }])
        .unwrap();
        assert_eq!(ok[0].text, "[2,4,1,[]]");
        for bad in ["", "{}", "1],[2", "[1"] {
            let e = check_entries(vec![PostEntryInput {
                text: bad.into(),
                key: None,
                drop: false,
            }])
            .unwrap_err();
            assert_eq!(e.code(), "INVALID_ARGS", "{bad}");
        }
    }

    #[test]
    fn an_inputs_error_says_where_and_what_not_the_value() {
        let error = |input: Value| {
            serde_json::from_value::<Unquoted<PostInput>>(input)
                .unwrap_err()
                .to_string()
        };
        let post = |entry: Value| json!({ "vm_id": "a", "seq": 0, "entries": [entry] });
        for (input, says) in [
            (json!("tea, expected late"), ".: expected struct PostInput"),
            (
                json!({ "vm_id": "a", "entries": [] }),
                ".: missing field `seq`",
            ),
            (
                json!({ "vm_id": 5, "seq": 0, "entries": [] }),
                "vm_id: expected a string",
            ),
            (
                json!({ "vm_id": "a", "seq": "tea", "entries": [] }),
                "seq: expected u64",
            ),
            (
                json!({ "vm_id": "a", "seq": -5, "entries": [] }),
                "seq: expected u64",
            ),
            (
                post(json!({ "key": "tea" })),
                "entries[0]: missing field `text`",
            ),
            (
                post(json!({ "text": "[]", "drop": "tea, expected late" })),
                "entries[0].drop: expected a boolean",
            ),
        ] {
            assert_eq!(error(input), says);
        }
        let right = post(json!({ "text": "[1]", "more": "of a newer app" }));
        let Unquoted(read) = serde_json::from_value::<Unquoted<PostInput>>(right).unwrap();
        assert_eq!(read.entries[0].text, "[1]");
        assert_eq!(
            schemars::schema_for!(Unquoted<PostInput>),
            schemars::schema_for!(PostInput)
        );
    }

    #[test]
    fn open_checks_its_arguments() {
        let good = OpenInput {
            vm_id: "abc-kanban-1".into(),
            ns: "kanban".into(),
            hash: "a".repeat(64),
            namespace: None,
        };
        assert!(check_open(&good).is_ok());
        for bad in [
            OpenInput {
                vm_id: "has space".into(),
                ..good.clone()
            },
            OpenInput {
                ns: "Kanban".into(),
                ..good.clone()
            },
            OpenInput {
                hash: "A".repeat(64),
                ..good.clone()
            },
        ] {
            assert_eq!(check_open(&bad).unwrap_err().code(), "INVALID_ARGS");
        }
    }
}
