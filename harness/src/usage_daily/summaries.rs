//! What a conversation's summaries cost, in the same row as its answers.

use super::{root_of_session, update_row};
use crate::clients::context::ModelCall;
use crate::deps::Deps;

/// Add the calls one summary of `session_id` took to its root's row of today,
/// each under the model that answered it. `written`: it came to a summary, so
/// at least one call was made. When context-manager named none (an older one),
/// that call counts under `asked`, its cost as not reported. Best effort, like
/// every write to the ledger.
pub(crate) async fn record(
    deps: &Deps,
    session_id: &str,
    asked: (Option<&str>, &str),
    calls: &[ModelCall],
    written: bool,
) {
    let (provider, model) = asked;
    let unnamed = [ModelCall {
        model: model.to_string(),
        ..ModelCall::default()
    }];
    let calls = if calls.is_empty() && written {
        &unnamed
    } else {
        calls
    };
    if calls.is_empty() {
        return;
    }
    let added = async {
        let root = root_of_session(deps, session_id).await?;
        let subagent = (root != session_id).then_some(session_id);
        update_row(deps, &root, |row| {
            for call in calls {
                let provider = call.provider.as_deref().or(provider);
                let key = row.key_of(provider, &call.model);
                row.add_generation(&key, call.usage.as_ref(), subagent);
            }
        })
        .await
    }
    .await;
    if let Err(error) = added {
        tracing::warn!(session_id, %error, "a summary's usage is not in the daily ledger");
    }
}
