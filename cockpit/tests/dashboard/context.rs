//! What the person chose for the widgets beside a conversation. With a State
//! in memory that can fail.

use std::sync::Arc;

use crate::common::store::{Fault, Store, Wire};
use cockpit::dashboard::context::{Contexts, SetRequest};
use cockpit::dashboard::refusal::Refusal;
use serde_json::{Value, json};

const AT: &str = "cockpit_context/choices";

fn on(store: &Arc<Store>) -> (Contexts, Arc<Wire>) {
    let wire = Wire::to(store);
    (Contexts::new(wire.clone()), wire)
}

fn told(wire: &Wire) -> Vec<Value> {
    let told = std::mem::take(&mut *wire.told.lock().unwrap());
    let own = told.into_iter();
    let own = own.filter(|event| event.function_id == "cockpit::context::on-changed");
    own.map(|event| event.event).collect()
}

async fn set(contexts: &Contexts, request: Value) -> Result<Value, Refusal> {
    let request: SetRequest = serde_json::from_value(request).unwrap();
    contexts.set(request).await.map(|choice| json!(choice))
}

async fn get(contexts: &Contexts) -> Value {
    json!(contexts.get().await.unwrap())
}

#[tokio::test]
async fn nothing_is_chosen_until_the_person_does() {
    let store = Arc::default();
    let (contexts, wire) = on(&store);
    let nothing = json!({ "v": 1, "rev": 0, "widgets": {}, "order": [] });
    assert_eq!(get(&contexts).await, nothing);
    assert_eq!(store.writes(), 0, "looking writes nothing");

    let hidden = json!({ "widget": "kanban/project", "shown": false });
    let said = set(&contexts, hidden.clone()).await.unwrap();
    assert_eq!(
        (&said["rev"], &said["widgets"]),
        (&json!(1), &json!({ "kanban/project": { "shown": false } }))
    );
    // Said twice it is one change.
    assert_eq!(set(&contexts, hidden).await.unwrap(), said);
    assert_eq!(json!(told(&wire)), json!([said]));
    let folded = json!({ "widget": "kanban/project", "open": false });
    let both = set(&contexts, folded).await.unwrap();
    assert_eq!(
        both["widgets"]["kanban/project"],
        json!({ "shown": false, "open": false })
    );

    // Another device, and this worker after a restart.
    let (other, _) = on(&store);
    assert_eq!(get(&other).await, both);
    // Taken back, one and then the other.
    let back = json!({ "widget": "kanban/project", "shown": null });
    let said = set(&other, back).await.unwrap();
    assert_eq!(said["widgets"]["kanban/project"], json!({ "open": false }));
    let back = json!({ "widget": "kanban/project", "open": null });
    assert_eq!(set(&other, back).await.unwrap()["widgets"], json!({}));
}

#[tokio::test]
async fn an_order_is_whole_and_each_widget_once() {
    let (contexts, _) = on(&Arc::default());
    let order = json!({ "order": ["github/pr", " kanban/project", "github/pr"] });
    let said = set(&contexts, order).await.unwrap();
    assert_eq!(said["order"], json!(["github/pr", "kanban/project"]));
    let said = set(&contexts, json!({ "widget": "a/b", "shown": true }))
        .await
        .unwrap();
    assert_eq!(
        said["order"],
        json!(["github/pr", "kanban/project"]),
        "what is left out stays"
    );
    assert_eq!(
        set(&contexts, json!({ "order": [] })).await.unwrap()["order"],
        json!([])
    );
}

#[tokio::test]
async fn what_is_no_choice_is_refused() {
    let store = Arc::default();
    let (contexts, wire) = on(&store);
    for wrong in [
        json!({ "widget": "kanban", "shown": true }),
        json!({ "widget": "/project", "shown": true }),
        json!({ "widget": "kanban/", "shown": true }),
        json!({ "widget": "kanban/a/b", "shown": true }),
        json!({ "widget": "kanban/a b", "shown": true }),
        json!({ "widget": format!("kanban/{}", "a".repeat(100)), "shown": true }),
        json!({ "shown": true }),
        json!({ "order": ["kanban"] }),
        // An agent's is of one conversation, and is chosen by another function.
        json!({ "widget": "widget/w_ad793fb6ec81457b", "shown": true }),
        json!({ "order": ["kanban/project", "widget/w_ad793fb6ec81457b"] }),
        json!({ "order": (0..201).map(|n| format!("a/{n}")).collect::<Vec<_>>() }),
    ] {
        let refused = set(&contexts, wrong.clone()).await.unwrap_err();
        assert_eq!(refused.code, "COCKPIT_BAD_CHOICE", "{wrong}");
    }
    assert_eq!((store.writes(), told(&wire).len()), (0, 0));
    set(
        &contexts,
        json!({ "widget": "a/b", "shown": true, "if_rev": 0 }),
    )
    .await
    .unwrap();
    let late = set(
        &contexts,
        json!({ "widget": "a/b", "shown": false, "if_rev": 0 }),
    )
    .await;
    assert_eq!(late.unwrap_err().code, "COCKPIT_STALE");
}

#[tokio::test]
async fn two_devices_never_lose_each_others_change() {
    let store: Arc<Store> = Arc::default();
    let (contexts, wire) = on(&store);
    set(&contexts, json!({ "widget": "a/b", "shown": false }))
        .await
        .unwrap();
    // Another device writes between this one's reading and its writing.
    let other = json!({ "v": 1, "rev": 2, "order": [],
        "widgets": { "a/b": { "shown": false }, "c/d": { "open": true, "later": 7 } } });
    store.is_overtaken_by(AT, other);
    let said = set(&contexts, json!({ "widget": "e/f", "shown": true }))
        .await
        .unwrap();
    assert_eq!(said["rev"], 3);
    let keys: Vec<_> = said["widgets"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["a/b", "c/d", "e/f"]);
    assert_eq!(
        said["widgets"]["c/d"]["later"], 7,
        "what a newer version wrote stays"
    );

    // A write that is made and whose answer is lost is one change.
    told(&wire);
    store.fails([Fault::Unheard]);
    let said = set(&contexts, json!({ "widget": "e/f", "shown": false }))
        .await
        .unwrap();
    assert_eq!((said["rev"].clone(), told(&wire).len()), (json!(4), 1));
    assert_eq!(store.records()[AT], said);
}

#[tokio::test]
async fn while_state_is_away_it_says_what_it_last_knew_and_changes_nothing() {
    let store: Arc<Store> = Arc::default();
    let (contexts, wire) = on(&store);
    let said = set(&contexts, json!({ "widget": "a/b", "shown": false }))
        .await
        .unwrap();
    told(&wire);
    store.goes_away();
    assert_eq!(get(&contexts).await, said);
    let away = set(&contexts, json!({ "widget": "a/b", "shown": true })).await;
    assert_eq!(away.unwrap_err().code, "COCKPIT_STATE_UNAVAILABLE");
    assert_eq!(told(&wire).len(), 0);
    store.comes_back(false);
    assert_eq!(get(&contexts).await, said);

    // One of a newer version isn't written over.
    store.put(AT, json!({ "v": 2, "rev": 9, "panes": [] }));
    let newer = set(&contexts, json!({ "widget": "a/b", "shown": true })).await;
    assert_eq!(newer.unwrap_err().code, "COCKPIT_STATE_UNAVAILABLE");
    assert_eq!(store.records()[AT]["rev"], 9);
}
