//! What a person calls this worker's functions.

use std::sync::Arc;

use memory::config::WorkerConfig;
use memory::deps::Deps;
use memory::events::{self, Emitter, ON_ITEM_CHANGED_FN};
use memory::functions::{self, rest};
use memory::store::Store;
use tokio::sync::RwLock;

#[tokio::test]
async fn every_public_function_has_a_title() {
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
        events::register_all(&iii);
        functions::register_all(&iii, &deps);
        rest::register(&iii, &deps);
        memory::hook_binding::register(&iii, &deps);
        memory::ui::register(&iii);
        memory::configuration::observe_config_changes(
            &iii,
            deps.config.clone(),
            deps.store.clone(),
        );
        memory::native_ui::register(&iii)
    })
    .await;
    assert!(
        registered.contains_key(ON_ITEM_CHANGED_FN),
        "{registered:?}"
    );
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);
}
