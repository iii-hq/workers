//! `push`: send one notification to APNs or FCM.
//!
//! A generic adapter: it knows device tokens, topics and payloads, nothing of
//! who sends or why. The HTTP/2 client and the JWT signer live here and
//! nowhere else. `push::apns::send` and `push::fcm::send` answer an outcome
//! (`sent`, `unregistered`, `retry`, `rejected`) and retry only once, after a
//! provider says its token expired; durable retries are the caller's queue.
//! `mode: mock` sends nothing and records, for the callers' tests.

pub mod apns;
pub mod clock;
pub mod config;
pub mod configuration;
pub mod error;
pub mod events;
pub mod fcm;
pub mod functions;
pub mod http;
pub mod manifest;
pub mod mock;
pub mod outcome;
pub mod secrets;
pub mod service;
pub mod types;

pub const DESCRIPTION: &str =
    "Push notifications through APNs and FCM HTTP v1, with a mock mode for tests (push::*).";
