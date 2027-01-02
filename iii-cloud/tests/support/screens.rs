//! The worker and the person's screens on a real engine.
#![allow(dead_code)]

use std::sync::Arc;

use iii_cloud::functions::register_all;
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

use super::live::{Setup, handlers};
use super::real_engine::{RealEngine, call};

/// The worker of these tests, on the fake iii cloud: what it asks about a connection is asked of this engine.
pub fn register(iii: &Arc<IIIClient>, s: &Setup) {
    *s.h.fake.engine.lock().unwrap() = Some(iii.clone());
    register_all(iii, &s.h.ctx);
}

/// A connection with a screen's name that hosts what that screen registers for itself.
pub async fn screen(engine: &RealEngine, name: &str) -> Arc<IIIClient> {
    screen_in(engine, None, name).await
}

pub async fn screen_in(engine: &RealEngine, namespace: Option<&str>, name: &str) -> Arc<IIIClient> {
    let iii = engine.client_in(namespace, name).await;
    for id in handlers(name) {
        iii.register_function(
            id.clone(),
            RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(Value::Null) }),
        );
        engine.function(&iii, &id).await;
    }
    iii
}

/// Production, as a screen gives it: what the first call was answered with goes back in the second.
pub async fn press(screen: &IIIClient, id: &str) -> Result<Value, Error> {
    const REACH: &str = "iii-cloud::handoff::reach";
    let ask = json!({"handoff_id": id, "reach": "production"});
    let first = call(screen, REACH, ask.clone()).await?;
    let mut again = ask;
    again["confirm"] = first["confirm"].clone();
    assert!(again["confirm"].is_string(), "{first}");
    call(screen, REACH, again).await
}
