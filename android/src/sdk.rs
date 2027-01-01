//! Where the Android tools are. A folder that has `adb` and the emulator wins: a
//! stale `ANDROID_HOME` must not hide a complete SDK beside it.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sdk {
    pub root: PathBuf,
}

impl Sdk {
    fn adb_path(&self) -> PathBuf {
        self.root.join("platform-tools").join("adb")
    }

    /// `adb`, if it is new enough to do as it is told: an older one looks for
    /// phones on cables and on the network whatever its environment says. Its
    /// files tell, so that it need not be started to find out.
    pub fn adb(&self) -> Result<PathBuf, String> {
        let about = self.root.join("platform-tools").join("source.properties");
        let about = std::fs::read_to_string(about).unwrap_or_default();
        match major_version(&about) {
            Some(version) if version >= OLDEST_ADB => Ok(self.adb_path()),
            Some(version) => Err(format!(
                "Android's Platform-Tools {version} are too old: this worker needs \
                 {OLDEST_ADB} or newer, to be sure that no phone is touched"
            )),
            None => Err(
                "can't tell how old Android's Platform-Tools are: install them with Android \
                 Studio's SDK Manager"
                    .into(),
            ),
        }
    }

    pub fn emulator(&self) -> PathBuf {
        self.root.join("emulator").join("emulator")
    }

    /// The SDK at `configured`, or the first of the usual places that has one.
    pub fn find(configured: &str) -> Result<Self, String> {
        let places = if configured.trim().is_empty() {
            usual_places(|name| std::env::var_os(name).map(PathBuf::from))
        } else {
            vec![iii_worker_paths::resolve_path(configured.trim())]
        };
        Self::first_of(&places).ok_or_else(|| {
            "no Android tools found: install Android Studio, or the command-line tools with \
             platform-tools and emulator, or set sdk_dir in this worker's settings"
                .to_string()
        })
    }

    fn first_of(places: &[PathBuf]) -> Option<Self> {
        let having_adb = || {
            places
                .iter()
                .map(|root| Self { root: root.clone() })
                .filter(|sdk| sdk.adb_path().is_file())
        };
        having_adb()
            .find(|sdk| sdk.emulator().is_file())
            .or_else(|| having_adb().next())
    }
}

/// The first Platform-Tools every switch of [`crate::adb::environment`] is
/// known to work in.
const OLDEST_ADB: u32 = 31;

/// `Pkg.Revision=35.0.2` → 35.
fn major_version(properties: &str) -> Option<u32> {
    let revision = properties
        .lines()
        .find_map(|line| line.trim().strip_prefix("Pkg.Revision"))?;
    let revision = revision.trim_start().strip_prefix('=')?.trim();
    revision.split('.').next()?.parse().ok()
}

fn usual_places(env: impl Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .filter_map(|name| env(name))
        .collect();
    if let Some(home) = env("HOME") {
        places.push(home.join("Library/Android/sdk"));
        places.push(home.join("Android/Sdk"));
    }
    places
}

/// Where the virtual devices are kept. The emulator is told the same place.
pub fn avd_home() -> Option<PathBuf> {
    avd_home_in(|name| std::env::var_os(name).map(PathBuf::from))
}

fn avd_home_in(env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let under = |name: &str, path: &str| env(name).map(|dir| dir.join(Path::new(path)));
    env("ANDROID_AVD_HOME")
        .or_else(|| under("ANDROID_USER_HOME", "avd"))
        .or_else(|| under("ANDROID_PREFS_ROOT", ".android/avd"))
        .or_else(|| under("ANDROID_SDK_HOME", ".android/avd"))
        // Some versions of `avdmanager` made them here; Google's tools stay with
        // it only while there are any.
        .or_else(|| under("XDG_CONFIG_HOME", ".android/avd").filter(|dir| has_files(dir)))
        .or_else(|| under("HOME", ".android/avd"))
}

fn has_files(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.path().is_file()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_folder_does_not_hide_a_complete_one() {
        let dir = tempfile::tempdir().unwrap();
        let (stale, good) = (dir.path().join("old"), dir.path().join("sdk"));
        std::fs::create_dir_all(stale.join("platform-tools")).unwrap();
        std::fs::create_dir_all(good.join("platform-tools")).unwrap();
        std::fs::write(good.join("platform-tools/adb"), "").unwrap();
        // Half of one is better than nothing, and worse than a whole one.
        let half = dir.path().join("half");
        std::fs::create_dir_all(half.join("platform-tools")).unwrap();
        std::fs::write(half.join("platform-tools/adb"), "").unwrap();
        let places = [stale.clone(), half.clone(), good.clone()];
        assert_eq!(Sdk::first_of(&places).unwrap().root, half);
        std::fs::create_dir_all(good.join("emulator")).unwrap();
        std::fs::write(good.join("emulator/emulator"), "").unwrap();
        assert_eq!(Sdk::first_of(&places).unwrap().root, good);
        let found = Sdk::first_of(&[stale.clone(), good.clone()]).unwrap();
        assert_eq!(found.root, good);
        assert_eq!(Sdk::first_of(&[stale]), None);
    }

    #[test]
    fn an_adb_that_would_look_for_phones_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let sdk = Sdk {
            root: dir.path().to_path_buf(),
        };
        std::fs::create_dir_all(dir.path().join("platform-tools")).unwrap();
        let about = |text: &str| {
            let file = dir.path().join("platform-tools/source.properties");
            std::fs::write(file, text).unwrap();
            sdk.adb()
        };
        assert!(about("Pkg.UserSrc=false\nPkg.Revision=35.0.2\n").is_ok());
        assert!(about("Pkg.Revision = 31.0.0\n").is_ok());
        assert!(
            about("Pkg.Revision=30.0.5\n")
                .unwrap_err()
                .contains("too old")
        );
        assert!(about("").unwrap_err().contains("can't tell"));
    }

    #[test]
    fn the_environment_comes_before_the_usual_places() {
        let places = usual_places(|name| match name {
            "ANDROID_HOME" => Some("/opt/sdk".into()),
            "HOME" => Some("/home/me".into()),
            _ => None,
        });
        assert_eq!(places[0], Path::new("/opt/sdk"));
        assert!(places.contains(&"/home/me/Android/Sdk".into()));
    }

    #[test]
    fn virtual_devices_are_looked_for_as_the_emulator_does() {
        let home = |set: &'static str| {
            avd_home_in(move |name| {
                (name == set || name == "HOME").then(|| PathBuf::from(format!("/{name}")))
            })
        };
        assert_eq!(
            home("ANDROID_AVD_HOME").unwrap(),
            Path::new("/ANDROID_AVD_HOME")
        );
        assert_eq!(
            home("ANDROID_USER_HOME").unwrap(),
            Path::new("/ANDROID_USER_HOME/avd")
        );
        assert_eq!(home("").unwrap(), Path::new("/HOME/.android/avd"));
    }

    #[test]
    fn devices_in_the_config_folder_are_found_while_there_are_any() {
        let dir = tempfile::tempdir().unwrap();
        let home = || {
            avd_home_in(|name| match name {
                "XDG_CONFIG_HOME" => Some(dir.path().to_path_buf()),
                "HOME" => Some("/home/me".into()),
                _ => None,
            })
            .unwrap()
        };
        assert_eq!(home(), Path::new("/home/me/.android/avd"));
        let here = dir.path().join(".android/avd");
        std::fs::create_dir_all(&here).unwrap();
        assert_eq!(home(), Path::new("/home/me/.android/avd"));
        std::fs::write(here.join("Pixel_7.ini"), "").unwrap();
        assert_eq!(home(), here);
    }
}
