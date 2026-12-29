//! Codex through its own app server (`codex app-server`), without the ACP
//! adapter in between. The protocol is JSON-RPC over stdio, one object per
//! line, without the `jsonrpc` field; `codex app-server generate-ts
//! --experimental` prints it for the installed version.
//!
//! - [`peer`] carries the messages: what Codex starts in the order it wrote
//!   it, and each answer to its request.
//! - [`server`] starts a connection and knows which Codex is on it.
//! - [`models`] reads the models with their efforts and speeds.
//! - [`modes`] has the permission modes, [`ask`] what Codex asks before it
//!   acts, and [`items`] what it does in a turn, each in ACP's words;
//!   [`picks`] is what a chat runs with.
//! - [`bridge`] is the chat: ACP version 2 towards the rest of the worker,
//!   the app server's protocol towards Codex.
//! - [`stored`] has the threads Codex keeps, for the list and for their earlier
//!   messages.
//! - [`spent`] counts what the model's calls used, each once.
//!
//! Runs the turns of the built-in Codex while the setting `codex_app_server`
//! is on, lists its sessions and reads their earlier messages. Its probe and
//! its sign-in still go through the adapter.

pub mod ask;
pub mod bridge;
pub mod items;
pub mod models;
pub mod modes;
pub mod peer;
pub mod picks;
pub mod server;
pub mod spent;
pub mod stored;
