//! Which kinds of links can be read now, and what is missing for the others.
use futures_util::future::join;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

use crate::calls::{Caller, worker_of};
use crate::failure::Failure;
use crate::read::{DOCUMENT, PDF};

const FUNCTION_INFO: &str = "engine::functions::info";
const LOOKUP_MS: u64 = 5_000;

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct Status {
    pub kinds: Vec<KindStatus>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct KindStatus {
    /// `pdf` or `document` (Word, PowerPoint, Excel, OpenDocument, RTF, EPUB).
    pub kind: &'static str,
    /// Whether links of this kind can be read now.
    pub readable: bool,
    /// What to do, when they can't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

pub async fn status(workers: &dyn Caller) -> Status {
    let (pdf, document) = join(missing(workers, PDF), missing(workers, DOCUMENT)).await;
    let kind = |kind, missing: Option<String>| KindStatus {
        kind,
        readable: missing.is_none(),
        missing,
    };
    Status {
        kinds: vec![kind("pdf", pdf), kind("document", document)],
    }
}

/// What is missing for a call of `function`, if anything.
async fn missing(workers: &dyn Caller, function: &'static str) -> Option<String> {
    let worker = worker_of(function);
    let lookup = json!({ "function_id": function, "namespace": workers.namespace() });
    match workers.call(FUNCTION_INFO, lookup, LOOKUP_MS).await {
        Ok(_) => None,
        Err(iii_sdk::Error::Remote { code, .. }) if code.eq_ignore_ascii_case("not_found") => {
            Some(Failure::missing(worker).message)
        }
        Err(_) => Some(format!(
            "iii didn't say whether the {worker} worker is there. Ask again."
        )),
    }
}
