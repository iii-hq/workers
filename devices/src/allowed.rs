//! What only somebody at this computer allows. iii's settings can't hold it: a
//! program that connects to the engine by itself changes them without anybody
//! being asked. So it lies in a file that no function writes, and `devices
//! allow` does.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use clap::Subcommand;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::expo::ledger::now_ms;
use crate::file;
use crate::pool::address;

const FILE: &str = "allowed.json";
/// When a phone was last used, and when it was gone. The worker writes this one.
const SEEN: &str = "phones_seen.json";
/// Two simulators of half an hour.
const EXPO_MINUTES: u32 = 60;
const MOST_MINUTES: u32 = 100_000;
/// A phone nobody used for so long is allowed no more.
const PHONE_FOR_MS: u64 = 2 * 60 * 60 * 1000;
/// And none for longer than this after the command, whatever happens in between.
const PHONE_AT_MOST_MS: u64 = 8 * 60 * 60 * 1000;
/// Its use is written down no more often than this.
const NOTED_EVERY_MS: u64 = 60 * 1000;

/// For whoever allows a phone.
pub const HONEST: &str = "While this is on, programs on this computer and on iii's engine can use this phone too, not \
                          only you. The phone itself doesn't show that it is being used.";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Notes {
    #[serde(skip_serializing_if = "Option::is_none")]
    expo_minutes_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    phones: Vec<Phone>,
}

/// One real phone a person may open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phone {
    /// Its pool's address: what the settings call that can be changed.
    pool: String,
    serial: String,
    pub since_ms: u64,
    /// Until somebody says no here, not only while it is used and plugged in.
    pub stays: bool,
}

impl Phone {
    /// When it ends in any case, unless it stays.
    pub fn ends_ms(&self) -> Option<u64> {
        (!self.stays).then_some(self.since_ms.saturating_add(PHONE_AT_MOST_MS))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    used_ms: u64,
    gone_ms: u64,
}

fn place(url: &Url) -> String {
    url.as_str().trim_end_matches('/').to_string()
}

/// Whether it can stand in a command as it is.
pub fn is_a_serial(text: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b':');
    (1..=64).contains(&text.len()) && !text.starts_with('-') && text.bytes().all(fits)
}

/// Only what an address needs. The `url` crate leaves `$`, `(`, `;`, `&`, `|` and
/// `'` in one as they are.
fn is_plain(address: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/%[]".contains(&b);
    address.bytes().all(fits)
}

/// Whether a shell takes it between double quotes as it is.
fn stays_quoted(path: &str) -> bool {
    !path.contains(|c: char| c.is_control() || matches!(c, '"' | '$' | '`' | '\\' | '!'))
}

#[derive(Debug, Clone)]
pub struct Allowed {
    folder: PathBuf,
    /// Use since the last time it was written down.
    used: Arc<Mutex<HashMap<String, u64>>>,
}

impl Allowed {
    /// `folder`: the worker's data.
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.to_path_buf(),
            used: Arc::default(),
        }
    }

    fn read(&self) -> Result<Notes, String> {
        let path = self.folder.join(FILE);
        let refused = || {
            format!(
                "{FILE} in this worker's data can't be read, or somebody else may write it, so \
                 nothing it is about is allowed"
            )
        };
        if !is_ours_alone(&path) {
            return Err(refused());
        }
        Ok(file::read(&path)
            .map_err(|_| refused())?
            .unwrap_or_default())
    }

    /// Minutes that all of Expo's simulators may take in 24 hours, whatever the
    /// settings say. In minutes, as the price is a setting too.
    pub fn expo_minutes(&self) -> Result<u32, String> {
        let notes = self.read()?;
        Ok(notes.expo_minutes_per_day.unwrap_or(EXPO_MINUTES))
    }

    // ── real phones ─────────────────────────────────────────────────────

    fn seen(&self) -> Result<HashMap<String, Seen>, String> {
        let path = self.folder.join(SEEN);
        let refused = || {
            format!(
                "{SEEN} in this worker's data can't be read, or somebody else may write it, so no \
                 real phone is allowed"
            )
        };
        if !is_ours_alone(&path) {
            return Err(refused());
        }
        Ok(file::read(&path)
            .map_err(|_| refused())?
            .unwrap_or_default())
    }

    /// Why no phone at all is allowed, if something is wrong with the files.
    pub fn trouble(&self) -> Option<String> {
        self.read().err().or_else(|| self.seen().err())
    }

    fn note(&self, key: &str, change: impl FnOnce(&mut Seen)) {
        let noted = self.seen().and_then(|mut seen| {
            change(seen.entry(key.to_string()).or_default());
            write_ours(&self.folder.join(SEEN), &seen).map_err(|e| e.to_string())
        });
        if let Err(why) = noted {
            tracing::warn!(%why, "could not note when a phone was used");
        }
    }

    /// Whether a person may open and use this phone now, and since when. Not when
    /// anything about it can't be told.
    pub fn phone(&self, pool: &Url, serial: &str) -> Option<Phone> {
        let pool = place(pool);
        let mut phones = self.read().ok()?.phones.into_iter();
        let phone = phones.find(|p| p.pool == pool && p.serial == serial)?;
        if phone.stays {
            return Some(phone);
        }
        let key = format!("{pool} {serial}");
        let seen = self.seen().ok()?.remove(&key).unwrap_or_default();
        let used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
        let used = used.get(&key).copied().unwrap_or(0).max(seen.used_ms);
        let now = now_ms();
        // A clock that was set back allows nothing for longer.
        let lasts = phone.since_ms.max(used);
        let in_time = lasts <= now
            && now - lasts < PHONE_FOR_MS
            && phone.ends_ms().is_some_and(|ends| now < ends);
        (seen.gone_ms < phone.since_ms && in_time).then_some(phone)
    }

    /// Somebody uses it: it stays allowed for two hours from now.
    pub fn used(&self, pool: &Url, serial: &str) {
        let key = format!("{} {serial}", place(pool));
        let now = now_ms();
        {
            let mut used = self.used.lock().unwrap_or_else(PoisonError::into_inner);
            let before = used.entry(key.clone()).or_default();
            if now.saturating_sub(*before) < NOTED_EVERY_MS {
                return;
            }
            *before = now;
        }
        self.note(&key, |seen| seen.used_ms = now);
    }

    /// The phones of a pool that are allowed now, by their serials.
    pub fn phones_of(&self, pool: &Url) -> Vec<String> {
        let place = place(pool);
        let phones = self.read().map(|notes| notes.phones).unwrap_or_default();
        let mut serials: Vec<_> = (phones.into_iter())
            .filter(|p| p.pool == place)
            .map(|p| p.serial)
            .collect();
        serials.retain(|serial| self.phone(pool, serial).is_some());
        serials
    }

    /// It was unplugged: it has to be allowed again.
    pub fn is_gone(&self, pool: &Url, serial: &str) {
        let key = format!("{} {serial}", place(pool));
        self.note(&key, |seen| seen.gone_ms = now_ms());
    }

    /// What somebody types at this computer to allow it, or why there is nothing
    /// to copy. The pool's address comes from the settings, which any program on
    /// the engine changes: nothing of it may be a command of its own.
    pub fn how(&self, pool: &Url, serial: &str) -> Result<String, String> {
        let program = std::env::current_exe().unwrap_or_else(|_| "devices".into());
        self.command(&program, pool, serial)
    }

    fn command(&self, program: &Path, pool: &Url, serial: &str) -> Result<String, String> {
        let pool = place(pool);
        if !is_plain(&pool) || !is_a_serial(serial) {
            return Err(
                "the address of its pool in the settings has characters that don't belong \
                        in a command, so there is none here to copy. Look who changed it"
                    .into(),
            );
        }
        let (program, folder) = (program.display().to_string(), self.folder.display());
        let folder = folder.to_string();
        if !stays_quoted(&program) || !stays_quoted(&folder) {
            return Err(
                "the path of this worker has characters that don't belong in a command, so \
                        there is none here to copy: see `devices allow` in its README"
                    .into(),
            );
        }
        Ok(format!(
            "\"{program}\" allow --folder \"{folder}\" phone {serial} --pool \"{pool}\""
        ))
    }

    // ── the command ─────────────────────────────────────────────────────

    fn change(&self, change: impl FnOnce(&mut Notes)) -> Result<(), String> {
        let mut notes = self.read()?;
        change(&mut notes);
        let file = self.folder.join(FILE);
        write_ours(&file, &notes).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// `devices allow …`, and what holds from now on.
    pub fn run(&self, what: Option<What>) -> Result<String, String> {
        // Another folder than the worker's would change nothing, silently.
        if !self.folder.is_dir() {
            return Err(format!(
                "no devices worker keeps its data in {}: name its folder with --folder, the \
                 worker says it in its log when it starts",
                self.folder.display()
            ));
        }
        let mut said = String::new();
        match what {
            Some(What::ExpoMinutes { minutes }) => {
                self.change(|notes| notes.expo_minutes_per_day = Some(minutes))?;
            }
            Some(What::Phone {
                serial,
                pool,
                until_i_say_no,
            }) => {
                if !is_a_serial(&serial) {
                    return Err("that is no serial number: the Devices page shows it".into());
                }
                let phone = Phone {
                    pool: place(&address(&pool)?),
                    serial,
                    since_ms: now_ms(),
                    stays: until_i_say_no,
                };
                self.change(|notes| {
                    let same = |p: &Phone| p.pool == phone.pool && p.serial == phone.serial;
                    notes.phones.retain(|p| !same(p));
                    notes.phones.push(phone);
                })?;
                said = format!("{HONEST}\n");
            }
            Some(What::NoPhone { serial }) => {
                self.change(|notes| notes.phones.retain(|p| p.serial != serial))?;
            }
            None => {}
        }
        said += &format!(
            "{}\nExpo simulators: {} minutes in 24 hours, all sources together",
            self.folder.join(FILE).display(),
            self.expo_minutes()?
        );
        let phones = self.read()?.phones;
        if phones.is_empty() {
            said += "\nReal phones: none";
        }
        for phone in phones {
            let pool = address(&phone.pool)?;
            let how = match self.phone(&pool, &phone.serial) {
                Some(phone) if phone.stays => "allowed until you say no",
                Some(_) => "allowed for 8 hours, until it is unplugged, or unused for 2 hours",
                None => "was allowed, and is no more",
            };
            said += &format!("\nReal phone {} of {}: {how}", phone.serial, phone.pool);
        }
        Ok(said)
    }
}

/// Nobody but this user may write it. True when it isn't there.
fn is_ours_alone(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(file) {
        // SAFETY: geteuid only answers a number.
        Ok(meta) => {
            meta.is_file() && meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() }
        }
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

/// The old one stays until the new one is whole, and only this user reads it.
fn write_ours(file: &Path, notes: &impl Serialize) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let new = file.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    out.write_all(&serde_json::to_vec_pretty(notes)?)?;
    out.sync_all()?;
    std::fs::rename(&new, file)
}

/// Without any, `devices allow` says what holds.
#[derive(Debug, Clone, PartialEq, Eq, Subcommand)]
pub enum What {
    /// Minutes that Expo's simulators may take in 24 hours, all sources together.
    /// 60 unless it is said here; 0 allows none.
    ExpoMinutes {
        #[arg(value_parser = clap::value_parser!(u32).range(0..=i64::from(MOST_MINUTES)))]
        minutes: u32,
    },
    /// A person may open and use this real phone on the Devices page: for 8 hours,
    /// until it is unplugged, or nobody used it for 2 hours. While this is on,
    /// programs on this computer and on iii's engine can use the phone too. The
    /// phone itself doesn't show that it is being used.
    Phone {
        /// Its serial number, as the Devices page shows it.
        serial: String,
        /// The address of its Simlock pool.
        #[arg(long)]
        pool: String,
        /// For a phone kept for testing: until `no-phone`.
        #[arg(long)]
        until_i_say_no: bool,
    },
    /// Not any more, wherever it is. If it is open, it goes back.
    NoPhone { serial: String },
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("devices-allowed-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn write(&self, text: &str, mode: u32) {
            let file = self.0.join(FILE);
            std::fs::write(&file, text).unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(mode)).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const STUDIO: &str = "https://studio.example.com/simlock";

    fn studio() -> Url {
        address(STUDIO).unwrap()
    }

    fn phone(until_i_say_no: bool) -> Option<What> {
        Some(What::Phone {
            serial: "R5CT10".into(),
            pool: format!("{STUDIO}/"),
            until_i_say_no,
        })
    }

    #[test]
    fn nothing_of_the_settings_becomes_a_command_of_its_own() {
        let allowed = Allowed::new(Path::new("/srv/iii data"));
        let program = Path::new("/opt/iii/devices");
        let how = |pool: &str| allowed.command(program, &address(pool).unwrap(), "R5CT10");
        assert_eq!(
            how("https://studio.example.com:8443/sim_lock/%20a").unwrap(),
            "\"/opt/iii/devices\" allow --folder \"/srv/iii data\" phone R5CT10 --pool \
             \"https://studio.example.com:8443/sim_lock/%20a\""
        );
        assert!(how("http://[::1]:7070").is_ok());
        for path in [
            "a;curl", "$(id)", "a&b", "a|b", "a'b", "a`id`", "a!b", "a*b", "a(b)", "a\\b", "a,b",
        ] {
            let why = how(&format!("https://studio.example.com/{path}"));
            // The crate turns some of them into others, which are fine then.
            if let Ok(command) = why {
                assert!(!command.contains(path), "{command}");
            }
        }
        for path in ["a;curl", "$(id)", "a&b", "a|b", "a'b", "a(b)"] {
            let why = how(&format!("https://studio.example.com/{path}")).unwrap_err();
            assert!(why.contains("none here to copy"), "{why}");
        }
        for program in ["/opt/$(id)/devices", "/opt/a\"b", "/opt/`id`", "/opt/a\nb"] {
            let pool = address("https://studio.example.com").unwrap();
            assert!(
                allowed
                    .command(Path::new(program), &pool, "R5CT10")
                    .is_err()
            );
        }
    }

    #[test]
    fn little_is_allowed_until_somebody_says_more_here() {
        let folder = Folder::new("more");
        let allowed = Allowed::new(&folder.0);
        assert_eq!(allowed.expo_minutes(), Ok(60));
        assert!(allowed.run(None).unwrap().contains("60 minutes"));
        assert!(!folder.0.join(FILE).exists(), "looking writes nothing");
        let said = allowed.run(Some(What::ExpoMinutes { minutes: 240 }));
        assert!(said.unwrap().contains("240 minutes"));
        assert_eq!(allowed.expo_minutes(), Ok(240));
        let mode = std::fs::metadata(folder.0.join(FILE)).unwrap();
        assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        allowed.run(Some(What::ExpoMinutes { minutes: 0 })).unwrap();
        assert_eq!(allowed.expo_minutes(), Ok(0));
    }

    #[test]
    fn a_phone_is_allowed_by_its_serial_at_its_pool_and_no_other() {
        let folder = Folder::new("phone");
        let allowed = Allowed::new(&folder.0);
        assert!(allowed.phone(&studio(), "R5CT10").is_none());
        let said = allowed.run(phone(false)).unwrap();
        assert!(said.starts_with(HONEST), "{said}");
        assert!(allowed.phone(&studio(), "R5CT10").is_some());
        assert_eq!(allowed.phones_of(&studio()), ["R5CT10"]);
        assert!(allowed.phone(&studio(), "R5CT11").is_none());
        let other = address("https://studio.example.com").unwrap();
        assert!(allowed.phone(&other, "R5CT10").is_none());
        assert_eq!(allowed.expo_minutes(), Ok(60), "that stays as it was");
        let no = What::NoPhone {
            serial: "R5CT10".into(),
        };
        assert!(allowed.run(Some(no)).unwrap().contains("phones: none"));
        assert!(allowed.phone(&studio(), "R5CT10").is_none());
        for bad in ["", "-x", "a b", "a;b", "$(x)"] {
            assert!(!is_a_serial(bad), "{bad}");
        }
    }

    #[test]
    fn it_ends_after_two_hours_without_use_and_when_it_is_unplugged() {
        let folder = Folder::new("ends");
        let hour = 60 * 60 * 1000;
        let since = |ago: u64, stays: bool| {
            let notes = Notes {
                phones: vec![Phone {
                    pool: STUDIO.into(),
                    serial: "R5CT10".into(),
                    since_ms: now_ms() - ago,
                    stays,
                }],
                ..Notes::default()
            };
            folder.write(&serde_json::to_string(&notes).unwrap(), 0o600);
        };
        let is_allowed = |allowed: &Allowed| allowed.phone(&studio(), "R5CT10").is_some();
        since(hour, false);
        let allowed = Allowed::new(&folder.0);
        assert!(is_allowed(&allowed));
        since(3 * hour, false);
        assert!(!is_allowed(&allowed));
        // Used in between, also as the next start of the worker knows it.
        allowed.used(&studio(), "R5CT10");
        assert!(is_allowed(&allowed) && is_allowed(&Allowed::new(&folder.0)));
        // But never for longer than eight.
        since(8 * hour - 60_000, false);
        assert!(is_allowed(&allowed));
        since(8 * hour, false);
        assert!(!is_allowed(&allowed));
        since(3 * hour, false);

        allowed.is_gone(&studio(), "R5CT10");
        assert!(!is_allowed(&allowed));
        allowed.used(&studio(), "R5CT10");
        assert!(!is_allowed(&allowed), "it has to be allowed again");
        since(3 * hour, true);
        assert!(is_allowed(&allowed), "one that stays");
        // Allowed in the very millisecond it was unplugged, it wouldn't count.
        std::thread::sleep(std::time::Duration::from_millis(2));
        since(0, false);
        assert!(is_allowed(&allowed) && allowed.trouble().is_none());
        std::fs::write(folder.0.join(SEEN), "{").unwrap();
        assert!(!is_allowed(&allowed), "it can't be told");
        assert!(allowed.trouble().unwrap().contains(SEEN));
    }

    #[test]
    fn what_can_t_be_read_or_others_may_write_allows_nothing() {
        let folder = Folder::new("broken");
        let allowed = Allowed::new(&folder.0);
        let fine = r#"{"expo_minutes_per_day":500}"#;
        folder.write(fine, 0o600);
        assert_eq!(allowed.expo_minutes(), Ok(500));
        for (text, mode) in [
            ("{", 0o600),
            (r#"{"expo_minutes_per_day":-1}"#, 0o600),
            (r#"{"expo":1}"#, 0o600),
            (fine, 0o622),
            (fine, 0o644),
        ] {
            folder.write(text, mode);
            assert!(allowed.expo_minutes().is_err(), "{text} {mode:o}");
            assert!(allowed.phone(&studio(), "R5CT10").is_none());
            assert!(allowed.trouble().unwrap().contains(FILE));
            assert!(allowed.run(Some(What::ExpoMinutes { minutes: 9 })).is_err());
            let left = std::fs::read_to_string(folder.0.join(FILE)).unwrap();
            assert_eq!(left, text, "it isn't written over");
        }
    }

    #[test]
    fn a_link_allows_nothing() {
        let folder = Folder::new("link");
        let elsewhere = folder.0.join("elsewhere.json");
        std::fs::write(&elsewhere, r#"{"expo_minutes_per_day":500}"#).unwrap();
        std::fs::set_permissions(&elsewhere, PermissionsExt::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, folder.0.join(FILE)).unwrap();
        assert!(Allowed::new(&folder.0).expo_minutes().is_err());
    }

    #[test]
    fn a_folder_that_is_no_worker_s_is_refused() {
        let nowhere = Allowed::new(Path::new("/nowhere/devices"));
        let error = nowhere.run(Some(What::ExpoMinutes { minutes: 9 }));
        assert!(error.unwrap_err().contains("--folder"));
    }
}
