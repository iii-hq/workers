//! SnapShots: press one modifier key on both sides (both Shift keys, unless
//! set otherwise) in any app, and a picture of its front window lands in the
//! draft of a chat. Nothing is sent, and nothing else is captured.
//!
//! It is the person's own: off until they turn it on, no function takes one,
//! and an agent that asks for one is refused (`functions::snapshots`). A
//! SnapShot stays in memory only, for an hour at most, until a console page
//! took it ([`shelf`]).

pub mod keys;
#[cfg(target_os = "macos")]
mod list;
#[cfg(target_os = "macos")]
mod mac;
pub mod shelf;
pub mod window;

use std::sync::Arc;

use crate::config::SharedConfig;
use shelf::Shelf;

/// Listen for the shortcut while `snapshots` is on, for as long as the process
/// lives. `tell` hears the id of each one, on the listening thread.
pub fn listen(config: SharedConfig, shelf: Arc<Shelf>, tell: impl Fn(String) + Send + 'static) {
    #[cfg(target_os = "macos")]
    mac::listen(config, shelf, tell);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (shelf, tell);
        if config.load().snapshots {
            tracing::warn!("SnapShots are on, but only a Mac can take them for now");
        }
    }
}
