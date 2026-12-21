//! What a worker needs to hold a harness's accounts (harness-hub
//! `contract.md`; decisions D220–D249 of its lane w7).
//!
//! A harness's **owner** is the worker behind `harness::accounts::*` for one
//! account family: it lists the accounts, signs them in, reads their usage.
//! With this crate it writes one adapter, [`Harness`], and gets the rest:
//!
//! ```rust,ignore
//! let accounts = Accounts::new(Codex::new());
//! iii_harness_accounts::register(&iii, "provider::openai-codex", &accounts);
//! // … when the worker stops:
//! accounts.shutdown().await;
//! ```
//!
//! - [`wire`]: every message of the contract. The facade takes the crate
//!   with `default-features = false` for these alone.
//! - [`Accounts`]: the accounts as folders (`accounts.json` beside them), and
//!   the one sign-in machine, which runs the CLI's own sign-in command in a
//!   hidden terminal, so the CLI writes its own files.
//! - [`register`]: `<prefix>::accounts::*` and its event.
//!
//! `README.md` says how to write an adapter; `examples/demo-owner` is one
//! over a stand-in CLI.

pub mod wire;

#[cfg(feature = "owner")]
mod accounts;
#[cfg(feature = "owner")]
mod group;
#[cfg(feature = "owner")]
mod harness;
#[cfg(feature = "owner")]
mod piped;
#[cfg(feature = "owner")]
mod printed;
#[cfg(feature = "owner")]
mod register;
#[cfg(feature = "owner")]
mod registry;
#[cfg(feature = "owner")]
mod sign_in;
#[cfg(feature = "owner")]
mod terminal;

#[cfg(feature = "owner")]
pub use {
    accounts::{Accounts, Clocks},
    harness::{Harness, Held, Identity, Page, Place, Said, Spec},
    piped::Piped,
    printed::{Exit, Printed, is_user_code, plain},
    register::{FunctionSpec, catalog, register},
    registry::{COLORS, DEFAULT, GLOBAL, data_root},
    terminal::{Command, SUPPORTED},
};

#[cfg(feature = "owner")]
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or_default()
}

#[cfg(feature = "owner")]
pub(crate) fn not_supported(message: &str) -> wire::Refusal {
    wire::Refusal::new("not_supported", message)
}
