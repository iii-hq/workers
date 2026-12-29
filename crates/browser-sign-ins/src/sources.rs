// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! The browsers this can look for, and which of them are here.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::host::{Host, Os};
use crate::{profiles, safari};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Chromium,
    Firefox,
    Safari,
}

/// The Windows folder a browser keeps its profiles in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowsRoot {
    Local,
    Roaming,
}

/// A browser as it installs itself. The folders are relative: on macOS to
/// `~/Library/Application Support` (Safari: to the home folder), on Linux to
/// the configuration folder (Firefox: to the home folder).
#[derive(Debug, PartialEq, Eq)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    pub engine: Engine,
    macos: Option<&'static str>,
    linux: Option<&'static str>,
    /// Other places on Linux (snap, flatpak), relative to the home folder.
    linux_others: &'static [&'static str],
    windows: Option<(WindowsRoot, &'static str)>,
    /// The keychain item with the key of its cookies: service and account.
    pub(crate) keychain: Option<(&'static str, &'static str)>,
    /// The `application` its keyring item is filed under on Linux.
    pub(crate) keyring_application: Option<&'static str>,
}

/// What a browser is without its folders and keys.
const fn unset(id: &'static str, name: &'static str) -> Browser {
    Browser {
        id,
        name,
        engine: Engine::Chromium,
        macos: None,
        linux: None,
        linux_others: &[],
        windows: None,
        keychain: None,
        keyring_application: None,
    }
}

pub const BROWSERS: &[Browser] = &[
    Browser {
        macos: Some("Google/Chrome"),
        linux: Some("google-chrome"),
        windows: Some((WindowsRoot::Local, "Google/Chrome/User Data")),
        keychain: Some(("Chrome Safe Storage", "Chrome")),
        keyring_application: Some("chrome"),
        ..unset("chrome", "Chrome")
    },
    Browser {
        macos: Some("Chromium"),
        linux: Some("chromium"),
        windows: Some((WindowsRoot::Local, "Chromium/User Data")),
        keychain: Some(("Chromium Safe Storage", "Chromium")),
        keyring_application: Some("chromium"),
        ..unset("chromium", "Chromium")
    },
    Browser {
        macos: Some("Microsoft Edge"),
        linux: Some("microsoft-edge"),
        windows: Some((WindowsRoot::Local, "Microsoft/Edge/User Data")),
        keychain: Some(("Microsoft Edge Safe Storage", "Microsoft Edge")),
        keyring_application: Some("msedge"),
        ..unset("edge", "Microsoft Edge")
    },
    Browser {
        macos: Some("BraveSoftware/Brave-Browser"),
        linux: Some("BraveSoftware/Brave-Browser"),
        windows: Some((WindowsRoot::Local, "BraveSoftware/Brave-Browser/User Data")),
        keychain: Some(("Brave Safe Storage", "Brave")),
        keyring_application: Some("brave"),
        ..unset("brave", "Brave")
    },
    Browser {
        macos: Some("Vivaldi"),
        linux: Some("vivaldi"),
        windows: Some((WindowsRoot::Local, "Vivaldi/User Data")),
        keychain: Some(("Vivaldi Safe Storage", "Vivaldi")),
        // Vivaldi files its key under Chrome's name.
        keyring_application: Some("chrome"),
        ..unset("vivaldi", "Vivaldi")
    },
    Browser {
        macos: Some("com.operasoftware.Opera"),
        linux: Some("opera"),
        windows: Some((WindowsRoot::Roaming, "Opera Software/Opera Stable")),
        keychain: Some(("Opera Safe Storage", "Opera")),
        keyring_application: Some("opera"),
        ..unset("opera", "Opera")
    },
    Browser {
        macos: Some("Arc/User Data"),
        keychain: Some(("Arc Safe Storage", "Arc")),
        ..unset("arc", "Arc")
    },
    Browser {
        macos: Some("net.imput.helium"),
        linux: Some("net.imput.helium"),
        windows: Some((WindowsRoot::Local, "imput/Helium/User Data")),
        keychain: Some(("Helium Storage Key", "Helium")),
        // Helium keeps Chromium's name in the keyring.
        keyring_application: Some("chromium"),
        ..unset("helium", "Helium")
    },
    Browser {
        engine: Engine::Safari,
        macos: Some("Library/Containers/com.apple.Safari/Data/Library/Cookies"),
        ..unset("safari", "Safari")
    },
    Browser {
        engine: Engine::Firefox,
        macos: Some("Firefox"),
        linux: Some(".mozilla/firefox"),
        linux_others: &[
            // Where Firefox 147 and later puts a new installation.
            ".config/mozilla/firefox",
            "snap/firefox/common/.mozilla/firefox",
            ".var/app/org.mozilla.firefox/.mozilla/firefox",
        ],
        windows: Some((WindowsRoot::Roaming, "Mozilla/Firefox")),
        ..unset("firefox", "Firefox")
    },
    Browser {
        engine: Engine::Firefox,
        macos: Some("zen"),
        linux: Some("zen"),
        linux_others: &[".zen", ".var/app/app.zen_browser.zen/zen"],
        windows: Some((WindowsRoot::Roaming, "zen")),
        ..unset("zen", "Zen")
    },
];

impl Browser {
    #[must_use]
    pub fn by_id(id: &str) -> Option<&'static Self> {
        BROWSERS.iter().find(|browser| browser.id == id)
    }

    /// The folders its profiles may be in, the usual one first.
    pub(crate) fn roots(&self, host: &Host) -> Vec<PathBuf> {
        match host.os {
            Os::MacOs => {
                let base = match self.engine {
                    Engine::Safari => host.home.clone(),
                    _ => host.home.join("Library").join("Application Support"),
                };
                self.macos.iter().map(|folder| base.join(folder)).collect()
            }
            Os::Linux => {
                let base = match self.id {
                    "firefox" => &host.home,
                    "chrome" | "chromium" => &host.chrome_config_home,
                    _ => &host.config_home,
                };
                let others = self.linux_others.iter().map(|other| host.home.join(other));
                self.linux
                    .iter()
                    .map(|folder| base.join(folder))
                    .chain(others)
                    .collect()
            }
            Os::Windows => {
                let Some((root, folder)) = self.windows else {
                    return Vec::new();
                };
                let base = match root {
                    WindowsRoot::Local => &host.local_app_data,
                    WindowsRoot::Roaming => &host.app_data,
                };
                base.iter().map(|base| base.join(folder)).collect()
            }
        }
    }

    /// The file with a profile's cookies, if the profile has one.
    pub(crate) fn cookie_file(&self, profile: &Path) -> Option<PathBuf> {
        let candidates: &[&str] = match self.engine {
            Engine::Firefox => &["cookies.sqlite"],
            Engine::Safari => &["Cookies.binarycookies"],
            // Chromium 96 moved the file to `Network`; an upgrade leaves the
            // old one behind.
            Engine::Chromium => &["Network/Cookies", "Cookies"],
        };
        candidates
            .iter()
            .map(|name| profile.join(name))
            .find(|path| path.is_file())
    }
}

/// A profile of a browser that is here. Made by [`sources`] only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub directory: PathBuf,
}

/// Why a browser that is here can't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    /// Chromium on Windows binds the key to the browser itself (app-bound
    /// encryption). There is no way around it, and none is tried.
    LockedToTheBrowser,
    NeedsFullDiskAccess,
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LockedToTheBrowser => {
                "On Windows it locks its cookies so that no other program can read them."
            }
            Self::NeedsFullDiskAccess => {
                "Give your terminal Full Disk Access (System Settings, Privacy & Security), \
                 then start this again."
            }
        })
    }
}

/// A browser that is here, with the profiles that have cookies, or the reason
/// why it can't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub browser: &'static Browser,
    pub profiles: Vec<Profile>,
    pub blocked: Option<Blocked>,
}

/// The browsers that are here. One counts when a profile has cookies, since
/// installers leave empty folders, or when it can't be read.
#[must_use]
pub fn sources(host: &Host) -> Vec<Source> {
    BROWSERS
        .iter()
        .filter_map(|browser| source(host, browser))
        .collect()
}

pub(crate) fn source(host: &Host, browser: &'static Browser) -> Option<Source> {
    let roots = browser.roots(host);
    let blocked = match (browser.engine, host.os) {
        (Engine::Chromium, Os::Windows) => {
            if !roots.iter().any(|root| root.join("Local State").is_file()) {
                return None;
            }
            Some(Blocked::LockedToTheBrowser)
        }
        (Engine::Safari, _) => roots
            .iter()
            .any(|root| safari::access_denied(&root.join("Cookies.binarycookies")))
            .then_some(Blocked::NeedsFullDiskAccess),
        _ => None,
    };
    let profiles = if blocked.is_some() {
        Vec::new()
    } else {
        profiles::list(host, browser, &roots)
    };
    (blocked.is_some() || !profiles.is_empty()).then_some(Source {
        browser,
        profiles,
        blocked,
    })
}
