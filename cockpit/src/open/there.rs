//! Whether what an address names is there. Who does not answer soon is not taken
//! for a no: the app finds out as it opens it.

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::dashboard::bus::Outgoing;
use crate::dashboard::caller::{ASK, is_an_app};
use crate::dashboard::functions::Home;
use crate::dashboard::reduce::find_view;
use crate::dashboard::refusal::{Refusal, UNKNOWN_CHAT, UNKNOWN_WIDGET, UNKNOWN_WORKER};
use crate::open::address::Address;
use crate::widgets::error::codes;

/// `address`, with the id of a view for its name. A file is not looked for: the
/// answer would tell an agent what there is where it may not look.
pub async fn is(home: &Home, address: Address) -> Result<Address, Refusal> {
    match &address {
        Address::Settings { worker: None } | Address::NewChat(_) | Address::File { .. } => {}
        Address::Settings {
            worker: Some(worker),
        } => {
            if runs(home, worker).await == Some(false) {
                let message = format!("no worker of this engine is called {worker}");
                return Err(Refusal::new(UNKNOWN_WORKER, message));
            }
        }
        Address::Worker { worker } => {
            let (runs, published) = tokio::join!(runs(home, worker), published(home, worker));
            if runs == Some(false) && published == Some(false) {
                let message = format!("the registry has no worker {worker}");
                return Err(Refusal::new(UNKNOWN_WORKER, message));
            }
        }
        Address::Storage { .. } => serves(home, "storage").await?,
        Address::Page { worker, .. } => serves(home, worker).await?,
        Address::Chat { session } => {
            let chat = ask(home, "session::get", json!({ "session_id": session })).await;
            if chat.is_ok_and(|chat| chat["meta"].is_null()) {
                let message = "there is no conversation with this id";
                return Err(Refusal::new(UNKNOWN_CHAT, message));
            }
        }
        Address::Dashboard { view } => {
            home.gate.passed().await?;
            let stored = home.keeper.stored().await?;
            let view = find_view(&stored.board, view)?;
            return Ok(Address::Dashboard {
                view: stored.board.views[view].id.clone(),
            });
        }
        Address::Widget { widget } => {
            // Another conversation's than the caller's is refused by another code: it is there.
            let read = json!({ "widget_id": widget });
            let message = match ask(home, "cockpit::widgets::read", read).await {
                Err(Error::Remote { code, .. }) if code == codes::NOT_FOUND => {
                    "no agent wrote a widget with this id"
                }
                Err(Error::Remote { code, .. }) if code == "function_not_found" => {
                    "the widgets that agents write are off, in the settings of cockpit"
                }
                _ => return Ok(address),
            };
            return Err(Refusal::new(UNKNOWN_WIDGET, message));
        }
    }
    Ok(address)
}

async fn ask(home: &Home, function_id: &str, payload: Value) -> Result<Value, Error> {
    home.bus
        .call(Outgoing::new(function_id, payload, ASK))
        .await
}

fn has(list: &Value, key: &str, value: &str) -> bool {
    let mut list = list.as_array().into_iter().flatten();
    list.any(|one| one[key] == value)
}

/// Whether the engine has a worker of this name, running or in its Compose.
async fn runs(home: &Home, worker: &str) -> Option<bool> {
    let (engine, compose) = tokio::join!(
        ask(home, "engine::workers::list", json!({})),
        ask(home, "compose::status", json!({})),
    );
    let connected = engine.as_ref().is_ok_and(|all| {
        // The apps are connected too.
        has(&all["workers"], "name", worker) && !is_an_app(worker)
    });
    let contained = compose
        .as_ref()
        .is_ok_and(|all| has(&all["containers"], "container", worker));
    let no_compose =
        matches!(&compose, Err(Error::Remote { code, .. }) if code == "function_not_found");
    match connected || contained {
        true => Some(true),
        false => (engine.is_ok() && (compose.is_ok() || no_compose)).then_some(false),
    }
}

async fn published(home: &Home, worker: &str) -> Option<bool> {
    let of_it = json!({ "name": worker });
    match ask(home, "directory::registry::workers::info", of_it).await {
        Ok(_) => Some(true),
        // What iii-directory says of a name the registry has not.
        Err(error) if error.to_string().contains("D310 not_found") => Some(false),
        Err(_) => None,
    }
}

/// Whether `worker` has functions, the one with its page among them.
async fn serves(home: &Home, worker: &str) -> Result<(), Refusal> {
    let of_it = json!({ "prefix": format!("{worker}::"), "include_internal": true });
    let list = ask(home, "engine::functions::list", of_it).await;
    let none = |list: Value| list["functions"].as_array().is_some_and(Vec::is_empty);
    if list.is_ok_and(none) {
        let message = format!("no worker {worker} runs on this engine");
        return Err(Refusal::new(UNKNOWN_WORKER, message));
    }
    Ok(())
}
