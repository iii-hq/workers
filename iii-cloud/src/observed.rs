//! Who observes this worker's functions. An observer is told what a call was given and what it answered, and an agent may
//! make one without asking anybody. So a function takes none until it is named here: `functions::register` tells the
//! engine so, and what registers itself another way is refused by the hook.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{IIIClient, ObserveRejection, Observer};
use serde_json::{Value, json};

use crate::ctx::{Ctx, ON_CHANGE_FN};
use crate::screen::is_screen;

/// Anybody observes these: what they tell is what an agent may read. The lines of a log as they are go out by `on-log`
/// and `on-stream`, which only a screen observes, as all that is not named here.
const OPEN: [&str; 1] = [ON_CHANGE_FN];

/// How often the engine is asked about an observer, how long between, and how long in all: the SDK waits 30 seconds.
const TRIES: u32 = 4;
const BETWEEN: Duration = Duration::from_millis(200);
const ASKS: Duration = Duration::from_secs(20);

/// Before any function that isn't closed by its registration: the hook runs for each observer of one, those that were
/// there before this worker too, and none is told anything until it let it in.
pub fn guard(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let of = ctx.clone();
    iii.on_observer_added(move |seen: Observer| {
        let ctx = of.clone();
        async move { added(&ctx, seen.id(), seen.function_id(), seen.filters()).await }
    });
    let of = ctx.clone();
    iii.on_observer_removed(move |seen: Observer| {
        of.overheard.lock().unwrap().remove(seen.id());
        async {}
    });
}

async fn added(
    ctx: &Ctx,
    id: &str,
    function: &str,
    filters: &Value,
) -> Result<(), ObserveRejection> {
    if OPEN.contains(&function) {
        return Ok(());
    }
    let Ok(Some(handler)) = tokio::time::timeout(ASKS, of_a_screen(ctx, id)).await else {
        return Err(ObserveRejection::new(
            "PERSON_ONLY",
            format!(
                "Only the person's screens observe {function}. Read the log with iii-cloud::logs::said; observe {ON_CHANGE_FN} to know when to look."
            ),
        ));
    };
    if !is_closed(ctx, &handler).await {
        let mut all = ctx.overheard.lock().unwrap();
        all.insert(id.to_string(), follow_of(filters));
    }
    Ok(())
}

/// What is called for this observer, when a screen made it. None as well when the engine doesn't say who did.
async fn of_a_screen(ctx: &Ctx, id: &str) -> Option<Value> {
    for n in 0..TRIES {
        if n > 0 {
            tokio::time::sleep(BETWEEN).await;
        }
        let asked = ctx.plat.call("engine::observers::get", json!({ "id": id }));
        let Ok(mut of) = asked.await else {
            continue;
        };
        let text = |at: &str| {
            let text = of.pointer(at).and_then(Value::as_str);
            text.filter(|t| !t.is_empty()).map(str::to_owned)
        };
        // A connection that observes the moment it opens has its name a little later.
        let name = match (text("/worker/worker_name"), text("/worker/worker_id")) {
            (Some(name), _) => Some(name),
            (None, Some(worker)) => crate::power::name_of(ctx, &worker).await,
            (None, None) => None,
        };
        if let Some(name) = name {
            return is_screen(own_name(&name)).then(|| of["target"].take());
        }
    }
    None
}

/// The name without what the proxy puts before it (`rbac-proxy:<session>:`).
fn own_name(name: &str) -> &str {
    let through = name.strip_prefix("rbac-proxy:");
    let own = through.and_then(|name| name.split_once(':'));
    own.map_or(name, |(_, own)| own)
}

/// Whether nobody else can observe a screen's handler, and so read there what it is called with.
async fn is_closed(ctx: &Ctx, handler: &Value) -> bool {
    for n in 0..TRIES {
        if n > 0 {
            tokio::time::sleep(BETWEEN).await;
        }
        let asked = ctx.plat.call("engine::functions::info", handler.clone());
        if let Ok(of) = asked.await {
            return of.get("observable") == Some(&Value::Bool(false));
        }
    }
    false
}

/// The one follow an observer hears, from its filters as the engine writes them. None: any of them.
pub(crate) fn follow_of(filters: &Value) -> Option<String> {
    let all = filters.get("$and")?.as_array()?;
    let of = all
        .iter()
        .find_map(|one| one.get("input.follow_id")?.get("$eq")?.as_str());
    of.map(str::to_owned)
}

/// Whether somebody else may hear what is told of this follow.
pub(crate) fn is_overheard(ctx: &Ctx, follow: &str) -> bool {
    let all = ctx.overheard.lock().unwrap();
    all.values()
        .any(|of| of.as_deref().is_none_or(|of| of == follow))
}
