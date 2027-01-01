//! The virtual devices on this machine, read from the files Android Studio and
//! `avdmanager` write. Listing them starts no program.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A virtual device as its files describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Avd {
    /// What the emulator knows it by.
    pub id: String,
    /// What a person reads.
    pub name: String,
    /// `android-35`; empty when its files don't say.
    pub runtime: String,
    /// `pixel_7`; empty when its files don't say.
    pub model: String,
    /// Its system image is installed.
    pub available: bool,
    /// Where its disks are.
    pub folder: Option<PathBuf>,
}

impl Avd {
    /// `android-35` → 35. A preview without a number has none.
    pub fn api_level(&self) -> Option<u32> {
        let level = self.runtime.strip_prefix("android-")?;
        level.split('.').next()?.parse().ok()
    }
}

/// The names the Android tools allow. Everything that reaches a program's
/// arguments or a path is checked with this first.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `key=value` lines; everything else is skipped.
fn ini(text: &str) -> HashMap<&str, &str> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

/// Every virtual device under `home`, by name.
pub fn list(home: &Path, sdk_root: Option<&Path>) -> Vec<Avd> {
    let Ok(entries) = std::fs::read_dir(home) else {
        return Vec::new();
    };
    let mut avds: Vec<Avd> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let id = path
                .file_name()?
                .to_str()?
                .strip_suffix(".ini")?
                .to_string();
            valid_id(&id).then(|| read(home, &path, id, sdk_root))
        })
        .collect();
    avds.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    avds
}

fn read(home: &Path, pointer: &Path, id: String, sdk_root: Option<&Path>) -> Avd {
    let text = std::fs::read_to_string(pointer).unwrap_or_default();
    let top = ini(&text);
    // The folder may have moved with its home: the relative path is newer.
    let folder = [
        home.parent()
            .zip(top.get("path.rel"))
            .map(|(parent, rel)| parent.join(rel)),
        top.get("path").map(PathBuf::from),
        Some(home.join(format!("{id}.avd"))),
    ]
    .into_iter()
    .flatten()
    .find(|dir| dir.is_dir());
    let config = folder
        .as_ref()
        .and_then(|dir| std::fs::read_to_string(dir.join("config.ini")).ok())
        .unwrap_or_default();
    let config = ini(&config);
    // `system-images/android-35/google_apis/arm64-v8a/`
    let image = config.get("image.sysdir.1").copied().unwrap_or_default();
    let runtime = image
        .split('/')
        .find(|part| part.starts_with("android-"))
        .or(top.get("target").copied())
        .unwrap_or_default();
    Avd {
        name: config
            .get("avd.ini.displayname")
            .filter(|name| !name.is_empty())
            .map_or_else(|| id.replace('_', " "), |name| name.to_string()),
        runtime: runtime.to_string(),
        model: config
            .get("hw.device.name")
            .copied()
            .unwrap_or_default()
            .to_string(),
        available: !image.is_empty() && sdk_root.is_some_and(|root| root.join(image).is_dir()),
        folder,
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn devices_are_read_from_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let (home, sdk) = (dir.path().join("avd"), dir.path().join("sdk"));
        write(
            home.join("Pixel_7.ini"),
            "avd.ini.encoding=UTF-8\npath=/gone/Pixel_7.avd\npath.rel=avd/Pixel_7.avd\ntarget=android-34\n",
        );
        write(
            home.join("Pixel_7.avd/config.ini"),
            "avd.ini.displayname = Pixel 7\nhw.device.name=pixel_7\nimage.sysdir.1=system-images/android-35/google_apis/arm64-v8a/\n",
        );
        std::fs::create_dir_all(sdk.join("system-images/android-35/google_apis/arm64-v8a"))
            .unwrap();
        // One whose folder is gone, and files that are no devices.
        write(
            home.join("Old_Phone.ini"),
            "path=/gone/Old_Phone.avd\ntarget=android-30\n",
        );
        write(home.join("-no-window.ini"), "path=x\n");
        write(home.join("notes.txt"), "");
        let avds = list(&home, Some(&sdk));
        assert_eq!(
            avds,
            [
                Avd {
                    id: "Old_Phone".into(),
                    name: "Old Phone".into(),
                    runtime: "android-30".into(),
                    model: String::new(),
                    available: false,
                    folder: None,
                },
                Avd {
                    id: "Pixel_7".into(),
                    name: "Pixel 7".into(),
                    runtime: "android-35".into(),
                    model: "pixel_7".into(),
                    available: true,
                    folder: Some(home.join("Pixel_7.avd")),
                },
            ]
        );
        assert_eq!(avds[1].api_level(), Some(35));
        assert!(list(&dir.path().join("nothing"), None).is_empty());
    }

    #[test]
    fn a_name_is_never_an_option_or_a_path() {
        assert!(valid_id("Pixel_7_API_35"));
        for bad in ["", "-wipe-data", "../x", "a/b", "a b", ".hidden", "a;b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
