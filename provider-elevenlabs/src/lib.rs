//! provider-elevenlabs: ElevenLabs speech behind llm-router. Speech to text
//! with Scribe and text to speech with the Eleven voices, served as
//! `provider::elevenlabs::transcribe` / `provider::elevenlabs::speak`
//! behind `router::transcribe` / `router::speak`, and the account's voices as
//! `provider::elevenlabs::voices` behind `router::voices::list`. Speech is
//! written while it is said by `provider::elevenlabs::transcribe_live`, behind
//! `router::transcribe_live`. What the key may
//! do is `provider::elevenlabs::check`, behind `router::provider::check`. The
//! countries a text can be read with are `provider::elevenlabs::accents`. No chat
//! surface: the provider declares only speech models, so chat routing never
//! lands here.

pub mod accents;
mod alignment;
pub(crate) mod answers;
pub mod check;
mod configuration;
pub mod discovery;
pub mod errors;
pub mod live;
pub mod manifest;
pub mod register;
pub mod router_client;
pub mod speech;
pub mod state;
pub mod surface;
#[cfg(test)]
mod test_bus;
#[cfg(test)]
mod test_server;
pub mod voices;

/// The provider id — also the `provider::<id>::*` function prefix and the
/// router config slice key.
pub const PROVIDER_ID: &str = "elevenlabs";
