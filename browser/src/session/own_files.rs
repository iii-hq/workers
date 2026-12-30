//! No tab opens the worker's own folder (`data_dir`). An address is looked at
//! when a caller names it, and Chromium asks again before it reads any file, so
//! that also a link, a folder's listing, a script or a frame leads nowhere. What
//! turns into a download is not kept either (`own_downloads.rs`). Nor is a
//! browser beside the tabs started on it (the scraping functions' `extra_flags`).

use std::path::{Path, PathBuf};

use super::{Sessions, Tab};

/// The file a `file:` address names; None for any other address. The host is
/// left out, as Chromium does on this machine's files.
#[cfg(unix)]
fn file_of(url: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let url = url::Url::parse(url).ok().filter(|u| u.scheme() == "file")?;
    let path: Vec<u8> = percent_encoding::percent_decode_str(url.path()).collect();
    Some(std::ffi::OsString::from_vec(path).into())
}

#[cfg(not(unix))]
fn file_of(url: &str) -> Option<PathBuf> {
    let url = url::Url::parse(url).ok().filter(|u| u.scheme() == "file")?;
    url.to_file_path().ok()
}

/// `path` with every link in it followed, as far as it exists.
fn real(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut known = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(known) {
            return missing
                .iter()
                .rev()
                .fold(real, |path, name| path.join(name));
        }
        let (Some(parent), Some(name)) = (known.parent(), known.file_name()) else {
            return path.to_path_buf();
        };
        missing.push(name);
        known = parent;
    }
}

/// The flags of a command line with their values, `--name=value` or, for one
/// that expects it, `--name` and then the value. Read as Chromium does and more
/// widely: blanks around a flag and the number of dashes mean nothing. What is
/// no flag has an empty name.
fn values_of(flags: &[String]) -> Vec<(String, &str)> {
    let mut values = Vec::new();
    let mut waiting = String::new();
    for flag in flags {
        let flag = flag.trim();
        let name = flag.trim_start_matches('-');
        if name.len() == flag.len() {
            values.push((std::mem::take(&mut waiting), flag));
        } else if let Some((name, value)) = name.split_once('=') {
            waiting.clear();
            values.push((name.trim().to_ascii_lowercase(), value.trim()));
        } else {
            waiting = name.to_ascii_lowercase();
        }
    }
    values
}

impl Sessions {
    /// Refuse an address that names a file of the worker's own. The one exception
    /// is what the tabs of `profile` downloaded; None for a tab in no profile.
    pub fn refuse_own_file(&self, url: &str, profile: Option<&str>) -> Result<(), String> {
        let Some(file) = file_of(url) else {
            return Ok(());
        };
        let file = real(&file);
        if !self.is_own(&file) || profile.is_some_and(|id| self.was_downloaded_in(id, &file)) {
            return Ok(());
        }
        Err(
            "no tab opens the browser worker's own folder (`data_dir`); read a download with \
             browser::download"
                .to_string(),
        )
    }

    /// The same for an address `tab` is on its way to.
    pub fn refuse_own_file_in(&self, tab: &Tab, url: &str) -> Result<(), String> {
        self.refuse_own_file(url, tab.persists().then(|| tab.profile_id()))
    }

    /// Refuse command line flags that lead a browser beside the tabs into the
    /// worker's own folder.
    pub fn refuse_own_flags(&self, flags: &[String]) -> Result<(), String> {
        for (name, value) in values_of(flags) {
            // A list, as `--load-extension` takes one, has each of them checked.
            for path in std::iter::once(value).chain(value.split(',')) {
                let path = file_of(path).or_else(|| std::path::absolute(path).ok());
                let Some(path) = path.map(|path| real(&path)) else {
                    continue;
                };
                // The folder a browser runs on may also not have the worker's
                // in it: `--profile-directory` leads down from there.
                let around = name == "user-data-dir"
                    && self.own_folders().iter().any(|own| own.starts_with(&path));
                if around || self.is_own(&path) {
                    return Err(format!(
                        "no browser starts on the browser worker's own folder (`data_dir`), \
                         which a flag in extra_flags leads to{}",
                        if name.is_empty() {
                            String::new()
                        } else {
                            format!(": --{name}")
                        }
                    ));
                }
            }
            if name == "profile-directory" && value.contains(['/', '\\']) {
                return Err("--profile-directory is the name of a folder, not a path".to_string());
            }
        }
        Ok(())
    }

    fn is_own(&self, file: &Path) -> bool {
        self.own_folders().iter().any(|own| file.starts_with(own))
    }

    fn own_folders(&self) -> Vec<PathBuf> {
        // Each of them besides `data_dir`: a profile may be a link to a folder on
        // another disk, and what an incognito tab downloads lies in one of its own.
        let downloads = self
            .list_tabs()
            .into_iter()
            .filter_map(|tab| tab.downloads_dir.clone());
        // Incognito and attached pages stage files outside data_dir.
        let temporary = self.live_sessions().into_iter()
            .filter(|s| !s.tab.persists())
            .flat_map(|s| s.upload_dirs.lock().unwrap_or_else(|p| p.into_inner()).clone());
        std::iter::once(self.data_dir.clone())
            .chain(self.upload_roots())
            .chain(temporary)
            .chain(self.login_dirs())
            .chain(self.other_files())
            .chain(self.chromium_dirs())
            .chain(downloads)
            .map(|own| real(&own))
            .collect()
    }

    /// Whether a tab of the profile recorded `file` as its download. Not all that
    /// is in the folder: Chromium also puts there what no tab asked for.
    fn was_downloaded_in(&self, profile: &str, file: &Path) -> bool {
        self.tabs_of(profile).iter().any(|tab| {
            let Some(folder) = &tab.downloads_dir else {
                return false;
            };
            let downloads = tab.downloads.lock().unwrap_or_else(|p| p.into_inner());
            downloads
                .iter()
                .any(|download| file == real(&folder.join(&download.guid)))
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_however_its_address_is_written() {
        let file = |url| file_of(url).map(|path| path.to_string_lossy().into_owned());
        for url in [
            "file:///data/a b.json",
            "file:///data/a%20b.json",
            "FILE:///data/x/../a%20b.json?q#part",
            "file://localhost/data/%61%20b.json",
            "file://elsewhere/data/a b.json",
        ] {
            assert_eq!(file(url).as_deref(), Some("/data/a b.json"), "{url}");
        }
        for url in ["https://a.test/data", "about:blank", "/data/a", ""] {
            assert_eq!(file(url), None, "{url}");
        }
    }

    #[test]
    fn links_are_followed_also_to_a_file_that_is_not_there_yet() {
        let dir = std::env::temp_dir().join(format!("browser-real-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::os::unix::fs::symlink(dir.join("data"), dir.join("link")).unwrap();
        let data = std::fs::canonicalize(dir.join("data")).unwrap();
        assert_eq!(real(&dir.join("link")), data);
        assert_eq!(real(&dir.join("link/new/file")), data.join("new/file"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_flag_and_its_value_are_known_in_every_spelling() {
        let of = |flags: &[&str]| {
            let flags: Vec<String> = flags.iter().map(|flag| flag.to_string()).collect();
            values_of(&flags)
                .into_iter()
                .map(|(name, value)| (name, value.to_string()))
                .collect::<Vec<_>>()
        };
        let named = [("user-data-dir".to_string(), "/a=b".to_string())];
        for flags in [
            &["--user-data-dir=/a=b"][..],
            &["-user-data-dir=/a=b"],
            &["  --User-Data-Dir=/a=b "],
            &["--user-data-dir", "/a=b"],
            &["--mute-audio", "--user-data-dir", "/a=b"],
        ] {
            assert_eq!(of(flags), named, "{flags:?}");
        }
        assert_eq!(of(&["--", "/a"]), [(String::new(), "/a".to_string())]);
        assert!(of(&["--mute-audio", "--no-pings"]).is_empty());
    }
}
