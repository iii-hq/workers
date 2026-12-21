//! An accounts owner over a stand-in CLI, to see the contract answered by an
//! engine without any real harness:
//!
//! ```bash
//! III_URL=ws://127.0.0.1:49975 ACME_ROOT=$(mktemp -d) cargo run --example demo-owner
//! iii trigger provider::acme::accounts::list '{}'
//! ```
//!
//! It keeps its accounts and Acme's own folder in `ACME_ROOT`. `ACME_PLAY`
//! is how the stand-in behaves (`quick`: the device code signs in by itself
//! after 3 s; see `acme.sh`).

mod acme;

use std::path::{Path, PathBuf};

use iii_harness_accounts::Accounts;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().init();
    let url = std::env::var("III_URL").expect("III_URL, the engine to connect to");
    let root = std::env::var_os("ACME_ROOT").expect("ACME_ROOT, a folder to keep accounts in");
    let root = PathBuf::from(root);
    let accounts = Accounts::new(acme::Acme {
        cli: Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/demo-owner/acme.sh"),
        accounts: Some(root.join("accounts")),
        own: root.join("own"),
        play: std::env::var("ACME_PLAY").unwrap_or_default().into(),
    });
    let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
    iii_harness_accounts::register(&iii, "provider::acme", &accounts);
    stopped().await;
    // First the sign-ins and their CLIs, then the connection.
    accounts.shutdown().await;
    iii.shutdown_async().await;
}

/// Once somebody stops it.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("a handler for SIGTERM");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
