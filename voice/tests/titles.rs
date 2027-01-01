//! What a person calls this worker's functions.

use std::sync::Arc;

use tokio::sync::RwLock;
use voice::call::driver::{self, Calls};
use voice::config::WorkerConfig;
use voice::configuration::{self, ConfigCell};
use voice::engine::Engine;
use voice::events::{self, Emitter, IiiDeliverer, ON_CALL_FN};
use voice::functions::{self, AppState};
use voice::session::Sessions;
use voice::steps::Steps;
use voice::tts::Speaker;

#[tokio::test]
async fn every_public_function_has_a_title() {
    let registered = iii_function_titles::registered(async |iii| {
        let cfg: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let emitter = Arc::new(Emitter::new(Arc::new(IiiDeliverer::new(iii.clone()))));
        let engine = Arc::new(Engine::new());
        let state = Arc::new(AppState {
            sessions: Arc::new(Sessions::new(
                iii.clone(),
                engine.clone(),
                emitter.clone(),
                cfg.clone(),
            )),
            calls: Arc::new(Calls::default()),
            talks: Arc::default(),
            speaker: Arc::new(Speaker::new(emitter.clone())),
            iii: iii.clone(),
            cfg: cfg.clone(),
            engine,
            emitter,
            settings: Arc::default(),
            steps: Steps::new(iii.clone()),
            desk: Arc::default(),
        });
        events::register(&iii);
        driver::register(&iii, state.calls.clone());
        voice::talk::driver::register(&iii, state.talks.clone());
        functions::register_all(&iii, &state);
        voice::ui::register(&iii);
        functions::choices::watch(&iii, &state);
        configuration::observe_config_changes(&iii, cfg, Arc::new(|_| {}));
        state
    })
    .await;
    assert!(registered.contains_key(ON_CALL_FN), "{registered:?}");
    assert_eq!(iii_function_titles::problems(&registered), [""; 0]);
}
