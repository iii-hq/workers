//! Which workers read private values.
//!
//! A worker says so where it registers its functions: the ones that take a
//! private value, or a reference to one, carry the metadata
//! `private_values`. It promises that their payloads and their error texts
//! stay out of its traces and its logs. The engine reports the metadata and
//! whether a function can be observed, so a function that could be watched
//! is refused here; the rest is the worker's word, and no more than that.
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ALL_KEEPS, Field, HARNESS, Keep, form_codes, validate_fields};
use crate::backend::Caller;
use crate::error::{SecretsError, codes};

/// The metadata key.
pub const PRIVATE_VALUES: &str = "private_values";
const FUNCTIONS_LIST: &str = "engine::functions::list";
const LOOKUP_TIMEOUT_MS: u64 = 5_000;

/// A worker that reads private values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reader {
    /// The worker's name: what a form's `for` takes.
    pub worker: String,
    /// The functions that read them.
    pub functions: Vec<String>,
    /// The function that tries a value before it is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// How long it can live with a value.
    pub keep: Vec<Keep>,
    /// The fields it wants in a form, when it says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReadersResponse {
    pub readers: Vec<Reader>,
}

/// What one function declares.
struct Declared {
    check: bool,
    keep: Vec<Keep>,
    fields: Vec<Field>,
}

/// `true`, or `{ "check": true, "keep": ["until-removed"], "fields": [...] }`.
/// Anything else declares nothing.
fn declared(function: &Value) -> Option<Declared> {
    let said = function.get("metadata")?.get(PRIVATE_VALUES)?;
    match said {
        Value::Bool(true) => Some(Declared {
            check: false,
            keep: ALL_KEEPS.to_vec(),
            fields: Vec::new(),
        }),
        Value::Object(said) => {
            let keep = match said.get("keep") {
                None => ALL_KEEPS.to_vec(),
                Some(keep) => serde_json::from_value(keep.clone()).ok()?,
            };
            // Fields no form could have are not declared.
            let fields = said
                .get("fields")
                .and_then(|fields| serde_json::from_value(fields.clone()).ok())
                .and_then(|fields| validate_fields(fields).ok());
            Some(Declared {
                check: said.get("check") == Some(&Value::Bool(true)),
                keep,
                fields: fields.unwrap_or_default(),
            })
        }
        _ => None,
    }
}

/// The readers among `engine::functions::list`'s functions, or why a worker
/// that declares is not one.
fn parse(list: &Value, namespace: &str) -> Vec<Result<Reader, (String, String)>> {
    let mut out: Vec<Result<Reader, (String, String)>> = Vec::new();
    for function in list["functions"].as_array().into_iter().flatten() {
        let text = |field: &str| function.get(field).and_then(Value::as_str);
        let (Some(id), Some(worker)) = (text("function_id"), text("worker_name")) else {
            continue;
        };
        if text("namespace").is_some_and(|own| own != namespace)
            || worker == HARNESS
            || worker.trim().is_empty()
        {
            continue;
        }
        let Some(declared) = declared(function) else {
            continue;
        };
        let at = out.iter().position(|reader| match reader {
            Ok(reader) => reader.worker == worker,
            Err((name, _)) => name == worker,
        });
        let at = at.unwrap_or_else(|| {
            out.push(Ok(Reader {
                worker: worker.to_owned(),
                functions: Vec::new(),
                check: None,
                keep: ALL_KEEPS.to_vec(),
                fields: Vec::new(),
            }));
            out.len() - 1
        });
        if function.get("observable") != Some(&Value::Bool(false)) {
            out[at] = Err((
                worker.to_owned(),
                format!(
                    "`{id}` reads private values and can be observed; register it with observable: false"
                ),
            ));
            continue;
        }
        if let Ok(reader) = &mut out[at] {
            reader.functions.push(id.to_owned());
            if declared.check && reader.check.is_none() {
                reader.check = Some(id.to_owned());
            }
            reader.keep.retain(|keep| declared.keep.contains(keep));
            if reader.fields.is_empty() {
                reader.fields = declared.fields;
            }
        }
    }
    out
}

async fn listed(
    caller: &dyn Caller,
    worker: Option<&str>,
) -> Result<Vec<Result<Reader, (String, String)>>, SecretsError> {
    let mut request = json!({ "include_internal": true });
    if let Some(worker) = worker {
        request["worker"] = json!(worker);
    }
    let list = caller
        .call(FUNCTIONS_LIST, request, LOOKUP_TIMEOUT_MS)
        .await
        .map_err(|_| {
            SecretsError::new(
                codes::CALLER_LOOKUP_FAILED,
                "could not ask the engine which workers read private values",
            )
        })?;
    Ok(parse(&list, &caller.namespace()))
}

/// Every connected worker that reads private values.
pub async fn all(caller: &dyn Caller) -> Result<Vec<Reader>, SecretsError> {
    let mut readers: Vec<Reader> = listed(caller, None).await?.into_iter().flatten().collect();
    readers.retain(|reader| !reader.keep.is_empty());
    readers.sort_unstable_by(|a, b| a.worker.cmp(&b.worker));
    Ok(readers)
}

/// `worker`, if it is connected and reads private values. The engine must
/// also know it as the host of what it declares: a connection without a name
/// can register a function that only looks like this worker's.
pub async fn find(caller: &dyn Caller, worker: &str) -> Result<Reader, SecretsError> {
    let refused = |why: String| SecretsError::new(form_codes::READER_NOT_READY, why);
    let reader = match listed(caller, Some(worker))
        .await?
        .into_iter()
        .find(|reader| match reader {
            Ok(reader) => reader.worker == worker,
            Err((name, _)) => name == worker,
        }) {
        Some(Ok(reader)) => reader,
        Some(Err((_, why))) => return Err(refused(why)),
        None => {
            return Err(refused(format!(
                "no connected worker `{worker}` declares that it reads private values (`{PRIVATE_VALUES}` in a function's metadata; the README of `secrets` has the lines). `for` takes a worker's name; secrets::form::readers lists them"
            )));
        }
    };
    for function in &reader.functions {
        let host = caller
            .host_of(function, LOOKUP_TIMEOUT_MS)
            .await
            .map_err(|_: Error| {
                SecretsError::new(
                    codes::CALLER_LOOKUP_FAILED,
                    "could not ask the engine who serves the worker's functions",
                )
            })?;
        if host.as_deref() != Some(worker) {
            return Err(refused(format!(
                "`{function}` is not served by a connected worker named `{worker}`"
            )));
        }
    }
    Ok(reader)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn function(id: &str, worker: &str, said: Value) -> Value {
        json!({
            "function_id": id,
            "worker_name": worker,
            "namespace": "default",
            "observable": false,
            "metadata": { "private_values": said },
        })
    }

    #[test]
    fn a_worker_reads_private_values_when_it_says_so_and_nobody_can_watch() {
        let mut watched = function("shipping::send", "shipping", json!(true));
        watched.as_object_mut().unwrap().remove("observable");
        let list = json!({ "functions": [
            function("payments::charge", "payments", json!(true)),
            function("payments::try", "payments", json!({ "check": true, "keep": ["until-removed", "conversation"],
                "fields": [{ "id": "key", "label": "Secret key", "kind": "secret" }] })),
            { "function_id": "payments::list", "worker_name": "payments", "namespace": "default" },
            { "function_id": "todo::list", "worker_name": "todo", "namespace": "default", "metadata": { "private_values": "yes" } },
            watched,
            function("shipping::other", "shipping", json!(true)),
            { "function_id": "far::read", "worker_name": "far", "namespace": "staging", "observable": false, "metadata": { "private_values": true } },
            function("harness::anything", "harness", json!(true)),
        ]});
        let found = parse(&list, "default");
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(
            serde_json::to_value(found[0].clone().unwrap()).unwrap(),
            json!({
                "worker": "payments",
                "functions": ["payments::charge", "payments::try"],
                "check": "payments::try",
                "keep": ["until-removed", "conversation"],
                "fields": [{ "id": "key", "label": "Secret key", "kind": "secret" }],
            })
        );
        let (worker, why) = found[1].clone().unwrap_err();
        assert_eq!(worker, "shipping");
        assert!(why.contains("observable: false"), "{why}");
    }
}
