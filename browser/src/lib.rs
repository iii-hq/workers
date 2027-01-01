//! Library surface for the `browser` worker: interactive Chromium sessions
//! on the iii bus, plus the native `browser::*` HTML-parsing
//! surface. The binary (`src/main.rs`) is a thin boot sequence; everything
//! testable lives here.

pub mod caller;
pub mod chromium;
pub mod config;
pub mod configuration;
pub mod deadline;
pub mod events;
pub mod field;
pub mod functions;
pub mod holder;
pub mod html_render;
pub mod judge;
pub mod live;
pub mod logging;
pub mod manifest;
pub mod native_ui;
pub mod obscura;
pub mod own_group;
pub mod pace;
pub mod pdf_render;
pub mod person;
pub mod preview;
pub mod profile;
pub mod profiles;
pub mod pull;
pub mod recorder;
pub mod scrapling;
pub mod screen;
pub mod session;
pub mod sharp;
pub mod snapshot;
pub mod ssrf;
pub mod steps;
pub mod ui;
pub mod wrong;
