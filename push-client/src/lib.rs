//! `push-client`: push notifications to the owner's devices through a push
//! relay.
//!
//! A generic worker: any worker of the engine may notify the owner's phones
//! and computers with `push-client::send` (the harness does for "Needs you").
//! It keeps the devices the iii app registered (in `state`, a private
//! scope), encrypts each message end to end with the device's own key
//! (AES-256-GCM: the relay, Apple and Google see only ciphertext), queues one
//! delivery per device (`queue`, with retries) and posts it over HTTPS to the
//! relay, only to the hosts its configuration allows. The HTTP client lives
//! here and nowhere else.

pub mod bus;
pub mod config;
pub mod configuration;
pub mod crypto;
pub mod deliver;
pub mod devices;
pub mod error;
pub mod functions;
pub mod manifest;
pub mod quick;
pub mod relay;
pub mod send;
pub mod service;
pub mod store;
pub mod types;

pub const WORKER_NAME: &str = "push-client";
pub const DESCRIPTION: &str = "Push notifications to the owner's devices through a push relay, end-to-end encrypted (push-client::*).";
