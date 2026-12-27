//! What a caller is told of linked items. The harness reads how they stand for
//! the person, who sees all of it. An agent gets title, state, checks and
//! stack of an item only when it could ask the item's worker for them itself,
//! without a person; else the item as it was named.

use std::collections::BTreeSet;

use super::item::LinkedItem;
use super::refresh;
use crate::calling_agent::CallingAgent;
use crate::deps::Deps;

impl LinkedItem {
    /// Whether it says more than what names it.
    pub(super) fn says_more(&self) -> bool {
        self.title.is_some()
            || self.state.is_some()
            || self.checks.is_some()
            || self.stack.is_some()
    }

    fn named_only(self) -> Self {
        Self {
            title: None,
            state: None,
            checks: None,
            stack: None,
            ..self
        }
    }
}

/// `items` as the caller of the function that answers with them may see them.
pub(super) async fn by_caller(deps: &Deps, items: Vec<LinkedItem>) -> Vec<LinkedItem> {
    if !items.iter().any(LinkedItem::says_more) {
        return items;
    }
    let Some(agent) = CallingAgent::now(deps).await else {
        return items;
    };
    // A reader that isn't there now is no exception: the chat keeps what it read.
    let reader = |item: &LinkedItem| refresh::reader_of(&item.provider);
    let telling = || items.iter().filter(|item| item.says_more());
    let readers: BTreeSet<String> = telling().filter_map(reader).collect();
    let asked = readers.into_iter().map(|id| {
        let its = telling().filter(|item| reader(item).as_ref() == Some(&id));
        let request = refresh::request(its);
        let agent = &agent;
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
