//! What the workers that drive Android share, an emulator's and a real phone's:
//! what `input` is told, and what `screencap` answers. They run it; nothing here
//! starts a program.

pub mod input;
#[cfg(feature = "picture")]
pub mod picture;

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
