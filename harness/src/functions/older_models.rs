//! Marks the older models in another harness's list (`legacy: true`), for a
//! picker to fold away, as llm-router marks its own. llm-router has the file
//! that knows them, which is newer than any worker, so no harness needs a list.

use std::collections::HashSet;

use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use super::harnesses::{
    self, HarnessModelsRequest, HarnessModelsResponse, III, ModelRow, registered,
};
use crate::deps::Deps;
use crate::error::HarnessError;

const ROUTER_MODELS_OLDER: &str = "router::models::older";

/// The field of a row, llm-router's word for it.
const LEGACY: &str = "legacy";

/// How long the marks may take: the list is as good without them.
const TIMEOUT_MS: u64 = 1_000;

/// `harness::harnesses::models`: [`harnesses::models`] with the marks.
pub(super) async fn models(
    deps: &Deps,
    request: HarnessModelsRequest,
) -> Result<HarnessModelsResponse, HarnessError> {
    let mut list = harnesses::models(deps, request).await?;
    // The router's own rows have theirs.
    if list.harness != III {
        mark_older(deps, &mut list.models).await;
    }
    Ok(list)
}

/// Marks the rows that do not say it themselves. Without a router that knows
/// the question, or an answer in time, the list stays as it is.
async fn mark_older(deps: &Deps, rows: &mut [ModelRow]) {
    let ids = unmarked(rows);
    if ids.is_empty() || !registered(&*deps.functions().await, ROUTER_MODELS_OLDER) {
        return;
    }
    let call = deps.iii.call(CallRequest {
        function_id: ROUTER_MODELS_OLDER.to_string(),
        payload: json!({ "ids": ids }),
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    });
    let limit = std::time::Duration::from_millis(TIMEOUT_MS + 100);
    match tokio::time::timeout(limit, call).await {
        Ok(Ok(answer)) => mark(rows, &answer["older"]),
        Ok(Err(error)) => tracing::debug!(%error, "older models not marked"),
        Err(_) => tracing::debug!("older models not marked: llm-router did not answer in time"),
    }
}

/// The ids of the rows without a mark of their own, whatever it says.
fn unmarked(rows: &[ModelRow]) -> Vec<String> {
    let rows = rows.iter().filter(|row| !row.extra.contains_key(LEGACY));
    rows.map(|row| row.id.clone()).collect()
}

/// Marks those of `rows` that are in `older`. Not where nothing newer would be
/// left: folded away, the list would be empty.
fn mark(rows: &mut [ModelRow], older: &Value) {
    let older: HashSet<&str> = older
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let is_older = |row: &ModelRow| match row.extra.get(LEGACY) {
        Some(own) => own == &Value::Bool(true),
        None => older.contains(row.id.as_str()),
    };
    if rows.iter().all(is_older) {
        return;
    }
    for row in rows.iter_mut().filter(|row| is_older(row)) {
        row.extra.insert(LEGACY.into(), Value::Bool(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<ModelRow> {
        serde_json::from_value(json!([
            { "id": "wren-4", "provider": "cc" },
            { "id": "wren-5", "provider": "cc" },
            { "id": "wren-3", "provider": "cc", "legacy": false },
        ]))
        .unwrap()
    }

    // Prevents: a harness that knows its models better overruled.
    #[test]
    fn a_row_that_says_it_itself_is_left_alone() {
        assert_eq!(unmarked(&rows()), ["wren-4", "wren-5"]);
        let mut marked = rows();
        mark(&mut marked, &json!(["wren-4", "wren-3"]));
        let legacy: Vec<_> = marked.iter().map(|row| row.extra.get(LEGACY)).collect();
        assert_eq!(legacy, [Some(&json!(true)), None, Some(&json!(false))]);
    }

    // Prevents: a plan with earlier models only that shows an empty picker.
    #[test]
    fn a_list_with_nothing_newer_stays_as_it_is() {
        let mut marked = rows();
        marked.pop();
        let before = marked.clone();
        mark(&mut marked, &json!(["wren-4", "wren-5"]));
        assert_eq!(marked, before);
    }

    #[test]
    fn an_answer_nobody_can_read_marks_nothing() {
        for odd in [json!(null), json!("wren-4"), json!([4, {}])] {
            let mut marked = rows();
            mark(&mut marked, &odd);
            assert_eq!(marked, rows());
        }
    }
}
