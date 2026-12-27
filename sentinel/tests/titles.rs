//! What a person calls this worker's functions.

use std::sync::Arc;
use std::time::Duration;

use sentinel::handover::Handover;
use sentinel::iii_runtime::harness::{IiiEngineWindow, IiiHarness};
use sentinel::iii_runtime::{
    Checkouts, IiiDb, IiiGate, IiiRegistry, IiiTelemetry, IngestQueue, Runtime,
};
use sentinel::ingest::ring::PhantomRing;
use sentinel::investigation::proxies::Proxies;
use sentinel::store::Store;
use sentinel::{
    ConfigCell, Counters, Emitter, Ingest, Investigations, Registry, Service, WorkerConfig,
    configuration, events, functions,
};

#[tokio::test]
async fn every_public_function_has_a_title() {
    let registered = iii_function_titles::registered(async |iii| {
        let config: ConfigCell = Arc::new(Arc::new(WorkerConfig::default()).into());
        let config_error = sentinel::ConfigErrorCell::default();
        let counters = Arc::new(Counters::default());
        let ring = Arc::new(PhantomRing::default());
        let runtime = Runtime::new(iii.clone(), ring.clone());
        let store = Arc::new(Store::new(IiiDb::new(runtime.clone(), "titles")));
        let telemetry = Arc::new(IiiTelemetry::new(runtime.clone()));
        let registry = Registry::new(IiiRegistry::new(runtime.clone()), Duration::ZERO);
        let checkouts = Arc::new(Checkouts::new(config.clone()));
        let queue = Arc::new(IngestQueue::new(runtime.clone(), 1));
        let deps = Arc::new(functions::Deps {
            service: Arc::new(Service::new(store.clone(), telemetry.clone())),
            ingest: Arc::new(Ingest::new(
                store.clone(),
                telemetry,
                Arc::new(registry),
                checkouts.clone(),
                counters.clone(),
                ring,
            )),
            investigations: Arc::new(Investigations::new(
                store.clone(),
                Arc::new(IiiHarness::new(runtime.clone())),
                checkouts,
                config.clone(),
            )),
            proxies: Arc::new(Proxies::new(
                Arc::new(IiiEngineWindow::new(runtime.clone())),
                config.clone(),
            )),
            handover: Arc::new(Handover::new(queue, counters.clone())),
            gate: Arc::new(IiiGate::new(runtime)),
            emitter: Emitter::new(iii.clone()),
            config: config.clone(),
            config_error: config_error.clone(),
            counters: counters.clone(),
            store,
        });
        events::register_functions(&iii);
        functions::register_all(&iii, &deps);
        let _reload = configuration::observe_reload(&iii, config, config_error, counters.clone());
        sentinel::ui::register(&iii);
        sentinel::native_ui::register(&iii)
    })
    .await;
    let event = "sentinel::on-group-changed";
    assert!(registered.contains_key(event), "{registered:?}");
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);
}
