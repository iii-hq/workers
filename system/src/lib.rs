//! The `system` worker: the machine the engine runs on (CPU, memory and
//! swap, load, temperatures, GPUs, disk I/O, space, network), now and over
//! 24 hours, sampled every second only while someone observes it.
//! Spec: tech-specs/2026-11-worker-widgets/system-worker.md.

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("the system worker reads Linux's /proc and /sys or macOS's IOKit: no Windows build");

pub mod boot;
pub mod config;
pub mod functions;
pub mod manifest;
pub mod model;
pub mod native_ui;
pub mod reading;
pub mod ring;
pub mod sampler;
pub mod series;
pub mod unix;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

/// The readers of this OS.
pub mod platform {
    #[cfg(target_os = "linux")]
    pub use crate::linux::Probe;
    #[cfg(target_os = "macos")]
    pub use crate::macos::Probe;
}
