use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The systems whose browser folders are known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
    Windows,
}

/// The computer browsers are looked for on. Everything read starts at one of
/// these folders, so a test that passes a temporary one reads nothing else.
#[derive(Debug, Clone)]
pub struct Host {
    pub os: Os,
    pub home: PathBuf,
    /// Linux: `XDG_CONFIG_HOME`, else `~/.config`.
    pub config_home: PathBuf,
    /// Linux: `CHROME_CONFIG_HOME`, which only Chrome and Chromium follow,
    /// else [`Host::config_home`].
    pub chrome_config_home: PathBuf,
    /// Windows: `APPDATA`.
    pub app_data: Option<PathBuf>,
    /// Windows: `LOCALAPPDATA`.
    pub local_app_data: Option<PathBuf>,
    /// Which addresses sign-ins were sent to before, one per line.
    pub used_addresses: PathBuf,
}

impl Host {
    /// A computer with the usual folders below `home`.
    #[must_use]
    pub fn at(os: Os, home: &Path) -> Self {
        let config_home = home.join(".config");
        let windows = |folder: &str| (os == Os::Windows).then(|| home.join("AppData").join(folder));
        Self {
            os,
            home: home.to_path_buf(),
            chrome_config_home: config_home.clone(),
            config_home,
            app_data: windows("Roaming"),
            local_app_data: windows("Local"),
            used_addresses: home.join(".iii").join("copy-sign-ins-addresses"),
        }
    }

    /// The computer and the person this process runs as. `None` without a home
    /// folder, or on a system whose browsers aren't known.
    #[must_use]
    pub fn of_this_person() -> Option<Self> {
        let os = if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(windows) {
            Os::Windows
        } else {
            return None;
        };
        let folder = |name: &str| absolute(std::env::var_os(name));
        let home = folder("HOME").or_else(|| folder("USERPROFILE"))?;
        let mut host = Self::at(os, &home);
        if let Some(config_home) = folder("XDG_CONFIG_HOME") {
            host.config_home = config_home;
        }
        host.chrome_config_home =
            folder("CHROME_CONFIG_HOME").unwrap_or_else(|| host.config_home.clone());
        host.app_data = folder("APPDATA");
        host.local_app_data = folder("LOCALAPPDATA");
        Some(host)
    }
}

fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}
