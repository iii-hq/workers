//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

use std::collections::BTreeMap;
use std::sync::Arc;

use memory::config::WorkerConfig;
use memory::deps::Deps;
use memory::events::Emitter;
use memory::functions;
use memory::store::Store;
use serde_json::{Value, json};
use tokio::sync::RwLock;

const NEEDS_NO_HUMAN: &[&str] = &["memory::providers"];

const NOT_MARKED: &[&str] = &[
    "memory::bank::create",
    "memory::bank::delete",
    "memory::bank::list",
    "memory::conversations",
    "memory::correct",
    "memory::delete",
    "memory::doctor",
    "memory::get",
    "memory::journal",
    "memory::list",
    "memory::local-only",
    "memory::move",
    "memory::pin",
    "memory::preview",
    "memory::recall",
    "memory::reload",
    "memory::restore",
    "memory::rule::list",
    "memory::rule::set",
    "memory::save",
    "memory::supersede",
    "memory::tags",
    "memory::transcript",
    "memory::update",
];

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().to_path_buf()).unwrap();
    let registered = iii_function_titles::registered(async |iii| {
        let deps = Arc::new(Deps {
            hook_binding: Arc::default(),
            iii: iii.clone(),
            store: Arc::new(RwLock::new(Arc::new(store))),
            config: Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
            emitter: Arc::new(Emitter::new(iii.clone())),
            closed_tickets: Default::default(),
        });
        functions::register_all(&iii, &deps);
    })
    .await;
    let marks: BTreeMap<String, Value> = registered
        .into_iter()
        .map(|(id, metadata)| (id, metadata["needs_human"].clone()))
        .collect();
    let expected: BTreeMap<String, Value> =
        [(NEEDS_NO_HUMAN, json!(false)), (NOT_MARKED, Value::Null)]
            .into_iter()
            .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
            .collect();
    assert_eq!(marks, expected);
}
