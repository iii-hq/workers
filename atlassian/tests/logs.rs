//! What is logged. Alone in its file: a test that runs beside it without a subscriber can switch the log off for the
//! whole process.
mod support;

use std::io;
use std::sync::{Arc, Mutex};

use serde_json::json;
use support::{AT_GATEWAY, AT_SITE, EMAIL, MARK, World, basic, no, person};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a3_no_token_and_no_email_address_is_logged() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let world = World::new().await;
    world.at(AT_SITE, person()).await;
    world.status().await;
    world.vault.put("token-made-up-2");
    world.at(AT_SITE, no()).await;
    world.tenant().await;
    world.at(AT_GATEWAY, no()).await;
    world.status().await;
    world.live.apply(&json!({ "sites": { "example": {
        "address": "example.atlassian.net", "email": EMAIL, "token": "token-made-up-3",
    } } }));
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(
        log.contains("sites.example.token"),
        "the problem is logged: {log}"
    );
    for private in [
        EMAIL,
        MARK,
        &basic("token-made-up-1")[6..],
        &basic("token-made-up-2")[6..],
    ] {
        assert!(!log.contains(private), "{private} in {log}");
    }
}
