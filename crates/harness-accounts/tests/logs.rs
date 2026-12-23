//! What the crate logs, at every level, over a sign-in with each shape and
//! every kind of secret (D105). A binary of its own: the logs are the
//! process's.
#![cfg(all(unix, feature = "owner"))]

#[path = "../examples/demo-owner/acme.rs"]
mod acme;

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use iii_harness_accounts::wire::{
    Shape, SignInCancelRequest, SignInInputRequest, SignInStartRequest,
};
use iii_harness_accounts::{Accounts, DEFAULT};

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn the_logs_hold_no_link_code_or_value() {
    let logs = Logs::default();
    let writer = logs.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .init();
    let root = tempfile::tempdir().unwrap();
    let accounts = Accounts::new(acme::Acme {
        cli: Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo-owner/acme.sh"),
        accounts: Some(root.path().join("accounts")),
        own: root.path().join("own"),
        play: Mutex::default(),
    });
    let start = |shape| {
        accounts.start(SignInStartRequest {
            harness: "acme".into(),
            account: Some(DEFAULT.into()),
            name: None,
            color: None,
            shape: Some(shape),
            browser: None,
            make_default: None,
            client_ref: None,
        })
    };
    let device = start(Shape::DeviceCode).await.ok().unwrap();
    let cancel = SignInCancelRequest {
        harness: "acme".into(),
        login_id: device.login_id,
    };
    accounts.cancel(cancel).await.unwrap();
    let paste = start(Shape::PasteCode).await.ok().unwrap();
    for value in ["again-code", "secret-code-9"] {
        let input = SignInInputRequest {
            harness: "acme".into(),
            login_id: paste.login_id.clone(),
            secret_value: value.into(),
            input_as: None,
        };
        assert!(accounts.input(input).await.is_err());
    }
    accounts.shutdown().await;

    let logs = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("a sign-in ended") && logs.contains("rejected"),
        "{logs}"
    );
    for secret in [
        "acme.example",
        "WXYZ",
        "again-code",
        "secret-code-9",
        "challenge",
    ] {
        assert!(!logs.contains(secret), "{secret} in {logs}");
    }
}
