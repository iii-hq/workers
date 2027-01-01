// A `Problem` is a refusal somebody reads: rare, and never on a hot path.
#![allow(clippy::result_large_err)]

pub mod address;
pub mod agreed;
pub mod audio;
pub mod call;
pub mod choices;
pub mod cleanup;
pub mod compose;
pub mod config;
pub mod configuration;
pub mod engine;
pub mod events;
pub mod functions;
pub mod host_voices;
pub mod hotkey;
pub mod language;
pub mod language_choice;
pub mod line;
pub mod live;
pub mod manifest;
pub mod memory;
pub mod models;
mod piper_catalog;
pub mod preset_speech;
pub mod problem;
pub mod refusal;
pub mod rewrite;
pub mod router;
pub mod screens;
pub mod session;
#[cfg(voice_accelerator)]
#[doc(hidden)]
pub mod sherpa_accel;
pub mod speech_settings;
pub mod speech_text;
pub mod spoken_names;
pub mod steps;
pub mod store;
pub mod summary;
pub mod talk;
pub mod tts;
pub mod ui;
pub mod utterance;
pub mod whisper_cpp;
