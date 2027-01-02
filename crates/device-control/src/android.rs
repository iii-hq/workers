//! What the workers that drive Android share, an emulator's and a real phone's:
//! what `input` is told, and what `screencap` answers. They run it; nothing here
//! starts a program.

pub mod input;
pub mod lock;
#[cfg(feature = "observe")]
pub mod observe;
#[cfg(feature = "observe")]
pub mod over;
#[cfg(feature = "picture")]
pub mod picture;
#[cfg(feature = "observe")]
pub mod reading;
#[cfg(feature = "scrcpy")]
pub mod scrcpy;

/// What an adb server, and an emulator, are told, so that they find each other
/// and nobody else.
pub fn environment(port: u16) -> [(&'static str, String); 5] {
    [
        ("ANDROID_ADB_SERVER_PORT", port.to_string()),
        ("ADB_USB", "0".into()),
        ("ADB_EMU", "0".into()),
        ("ADB_MDNS", "0".into()),
        ("ADB_MDNS_AUTO_CONNECT", "0".into()),
    ]
}
