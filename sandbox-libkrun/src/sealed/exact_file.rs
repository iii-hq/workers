//! Private, preconnected exact-file lane. The generation key is a trusted
//! binding to the run and attempt, not an authentication secret. Slot order
//! and modes on the client must come from the matching trusted manifest.
//! Register the generation before acquiring grants; keep its owner until
//! revocation and explicit drain. Neither a socket nor drain proves install.

mod client;
mod export;
mod host;

pub(crate) use client::Client;
pub(crate) use host::Owner;

#[cfg(test)]
mod tests;
