//! Library surface for the `android` worker: Android emulators on the iii bus.
//! The binary (`src/main.rs`) is a thin boot sequence; everything testable
//! lives here.

pub mod adb;
pub mod avd;
pub mod config;
pub mod configuration;
pub mod emulators;
pub mod events;
pub mod functions;
pub mod manifest;
pub mod media;
pub mod process;
pub mod reading;
pub mod recording;
pub mod sdk;
pub mod shell;
pub mod ui;
mod video;

#[cfg(test)]
extern crate self as android;
