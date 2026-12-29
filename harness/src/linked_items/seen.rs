//! What a caller is told of linked items. The harness reads how they stand for
//! the person, who sees all of it in their own apps. An agent gets title, state,
//! checks, stack and branch of an item only when it could ask the item's worker
//! for them itself, without a person; else the item as it was named. So does any
//! other caller.

use std::collections::BTreeSet;

use super::item::LinkedItem;
use super::refresh;
use crate::caller::{Caller, Stamp, who};
use crate::calling_agent::CallingAgent;
use crate::deps::Deps;

impl LinkedItem {
    /// Whether it says more than what names it.
    pub(super) fn says_more(&self) -> bool {
        self.title.is_some()
            || self.state.is_some()
            || self.checks.is_some()
            || self.stack.is_some()
            || self.branch.is_some()
    }

    fn named_only(self) -> Self {
        Self {
            title: None,
            state: None,
            checks: None,
            stack: None,
            branch: None,
            ..self
        }
    }
}

/// `items` as the caller of the function that answers with them may see them.
pub(super) async fn by_caller(deps: &Deps, items: Vec<LinkedItem>) -> Vec<LinkedItem> {
    if !items.iter().any(LinkedItem::says_more) {
        return items;
    }
    // The harness itself asks without a call to answer.
    if iii_sdk::current_invocation().is_none() {
        return items;
    }
    let agent = match who(deps, &Stamp::now(), None).await {
        Caller::Person => return items,
        Caller::Agent(_) => CallingAgent::now(deps).await,
        Caller::Worker | Caller::Nobody => None,
    };
    let Some(agent) = agent else {
        return items.into_iter().map(LinkedItem::named_only).collect();
    };
    by(deps, items, Some(&agent)).await
}

/// `items` as this agent may see them, or as the person does.
pub(super) async fn by(
    deps: &Deps,
    items: Vec<LinkedItem>,
    agent: Option<&CallingAgent>,
) -> Vec<LinkedItem> {
    let Some(agent) = agent else {
        return items;
    };
    // A reader that isn't there now is no exception: the chat keeps what it read.
    let reader = |item: &LinkedItem| refresh::reader_of(&item.provider);
    let telling = || items.iter().filter(|item| item.says_more());
    let readers: BTreeSet<String> = telling().filter_map(reader).collect();
    let asked = readers.into_iter().map(|id| {
        let its = telling().filter(|item| reader(item).as_ref() == Some(&id));
        let request = refresh::request(its);
        async move { agent.could_call(deps, &id, &request).await.then_some(id) }
    });
    let own: BTreeSet<String> = futures_util::future::join_all(asked)
        .await
        .into_iter()
        .flatten()
        .collect();
    items
        .into_iter()
        .map(|item| match reader(&item) {
            Some(id) if own.contains(&id) => item,
            _ => item.named_only(),
        })
        .collect()
}
