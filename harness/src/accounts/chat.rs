//! The account a chat runs on (`harness::accounts::list { session_id }`): what
//! a turn that starts now would resolve, by the code a turn uses. It decides
//! nothing and stores nothing.

use serde_json::{Map, Value};

use super::{
    Pin, Resolved, account_option, inherited, is_claude_code, pick_owned, resolve_foreign,
    resolve_session, side_chat_choice,
};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::family_of;
use crate::functions::harnesses::{III, describe_all, session_harness, targets};
use crate::functions::send::session_model_key;
use crate::side_chat::{consult, next_lock, side_chat_parent};
use crate::types::turn::TurnRecord;

/// The account `session_id` runs on, as `(family, account id)`. `None` when it
/// runs on none (an API key, an agent on a sign-in of its own), when the one
/// it is pinned to is gone, and when that can't be decided now.
pub(crate) async fn chat_account(deps: &Deps, session_id: &str) -> Option<(String, String)> {
    match resolve(deps, session_id).await {
        Ok(Resolved::Account(account)) => Some((account.family().to_string(), account.id)),
        Ok(Resolved::None | Resolved::Unknown(_)) => None,
        Ok(Resolved::Unavailable(error)) => {
            tracing::debug!(session_id, %error, "a chat's account could not be decided");
            None
        }
        Err(error) => {
            tracing::debug!(session_id, %error, "a chat's account could not be decided");
            None
        }
    }
}

async fn resolve(deps: &Deps, session_id: &str) -> Result<Resolved, HarnessError> {
    let session = deps.session().await;
    let Some(stored) = session.stored(session_id).await? else {
        return Ok(Resolved::None);
    };
    let harness = session_harness(stored.harness.as_deref(), Some(&stored.metadata));
    if harness != III {
        // Described now, not from the routes a turn may take from memory: a
        // person's own agent in a built-in's place is only a setting.
        let (_, described) = describe_all(deps).await;
        let target = targets(&described).remove(&harness);
        return Ok(match target.as_ref().and_then(family_of) {
            Some(family) => resolve_foreign(deps, session_id, family).await,
            None => Resolved::None,
        });
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let record = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let metadata = stored.metadata;
    let side_chat_of = side_chat_parent(&metadata).map(str::to_string);
    let lock = match &side_chat_of {
        Some(parent) => next_lock(deps, session_id, parent).await?,
        None => None,
    };
    let consults = match side_chat_of {
        Some(_) => consult::record(deps, session_id).await?,
        None => None,
    };
    let next = match (consults, &lock) {
        // One that consults has a model of its own, chosen before it is sent.
        (Some(consults), _) => {
            let chosen = consults.model();
            Some((Some(chosen.provider), chosen.model))
        }
        (None, Some(lock)) => Some((lock.provider.clone(), lock.model.clone())),
        (None, None) => next_model(&metadata, record.as_ref()),
    };
    let Some((provider, model)) = next else {
        return Ok(Resolved::None);
    };
    if !is_claude_code(provider.as_deref(), &model) {
        let provider = match provider {
            Some(provider) => Some(provider),
            None => deps.router().await.route(&model).await,
        };
        return Ok(match provider {
            Some(provider) => default_of(deps, &provider).await,
            None => Resolved::None,
        });
    }
    // As in `resolve_turn`.
    let parent = record.as_ref().and_then(|record| record.parent.as_ref());
    if let Some(parent) = parent {
        let options = record.as_ref().map(|record| &record.options);
        let inherited_id = options.and_then(|it| account_option(it.provider_options.as_ref()));
        return inherited(deps, session_id, parent, inherited_id, async {
            Ok(metadata)
        })
        .await;
    }
    match side_chat_of {
        Some(parent) => side_chat_choice(deps, &session, session_id, &parent, &metadata, lock)
            .await
            .map(|(resolved, _)| resolved),
        None => Ok(resolve_session(deps, &metadata).await),
    }
}

/// The provider and model of the next turn: what the session's metadata names
/// (`provider::model`, written by clients and by each send), else the last
/// turn's.
fn next_model(
    metadata: &Map<String, Value>,
    record: Option<&TurnRecord>,
) -> Option<(Option<String>, String)> {
    let named = metadata.get("model").and_then(Value::as_str);
    if let Some(named) = named.map(str::trim).filter(|named| !named.is_empty()) {
        // As the last turn named it: whether a provider was given apart from
        // the model isn't in the text.
        if let Some(options) = record.map(|record| &record.options)
            && session_model_key(&options.model, options.provider.as_deref()) == named
        {
            return Some((options.provider.clone(), options.model.clone()));
        }
        return Some(match named.split_once("::") {
            Some((provider, model)) => (Some(provider.to_string()), model.to_string()),
            None => (None, named.to_string()),
        });
    }
    record.map(|record| {
        (
            record.options.provider.clone(),
            record.options.model.clone(),
        )
    })
}

/// iii's own loop hands an account to Claude Code alone: a turn on another
/// provider runs on the default account of the family its worker holds.
async fn default_of(deps: &Deps, provider: &str) -> Resolved {
    match crate::accounts_facade::provider_family(deps, provider).await {
        Ok(Some(listed)) => pick_owned(&listed.id, &listed, Pin::default()),
        Ok(None) => Resolved::None,
        Err(error) => Resolved::Unavailable(error),
    }
}
