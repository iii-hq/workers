//! Codex through its own app server (`codex app-server`), without the ACP
//! adapter in between. The protocol is JSON-RPC over stdio, one object per
//! line, without the `jsonrpc` field; `codex app-server generate-ts
//! --experimental` prints it for the installed version.
//!
//! - [`peer`] carries the messages: what Codex starts in the order it wrote
//!   it, and each answer to its request.
//! - [`server`] starts a connection and knows which Codex is on it.
//! - [`models`] reads the models with their efforts and speeds.
//!
//! Nothing uses this yet: a chat still runs through the adapter.

pub mod models;
pub mod peer;
pub mod server;
