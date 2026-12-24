//! The browser's data directory on disk: whoever can read it is signed in
//! wherever its tabs are, so it belongs to the worker's user alone; and its
//! logins outlive the Chromium process, while its open pages do not (the
//! worker keeps its own tab list, `tabs.json`).

use std::io;
use std::path::{Path, PathBuf};

/// Create `dir` for this user only. Missing parents get the usual mode: they
/// may be shared (`./data` holds other workers' folders).
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(dir) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => Ok(()),
        other => other,
    }
}

/// Write `path` anew for this user only. Whatever was there goes first, so a
/// link left in its place is not followed.
pub fn write_private(path: &Path, content: &[u8]) -> io::Result<()> {
    use std::io::Write;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(content)
}

/// What [`make_private`] could not take away from other users.
#[derive(Debug, Default, PartialEq)]
pub struct Exposed {
    pub count: usize,
    /// The first path that failed, and why.
    pub first: Option<(PathBuf, String)>,
    /// Why `data_dir` itself keeps its mode, when it does.
    pub kept_open: Option<String>,
}

impl Exposed {
    fn add(&mut self, path: &Path, error: &io::Error) {
        self.count += 1;
        self.first
            .get_or_insert_with(|| (path.to_path_buf(), error.to_string()));
    }
}

/// Create `data_dir` for this user only, and take group and other access off
/// it and off what the worker keeps in it (`logins`, `files`), all the way down:
/// for folders made before this was the rule and files put there by hand.
/// Anything else in `data_dir` keeps its mode, and so does a `data_dir` that
/// holds more than the browser's files (a home, the project, `/tmp`). Symlinks
/// are left alone, but for `logins` themselves: what they name is not the
/// browser's. Never fails; what stays readable is returned.
#[cfg(unix)]
pub fn make_private(data_dir: &Path, logins: &[PathBuf], files: &[PathBuf]) -> Exposed {
    make_private_as(current_user(), data_dir, logins, files)
}

#[cfg(unix)]
fn make_private_as(user: u32, data_dir: &Path, logins: &[PathBuf], files: &[PathBuf]) -> Exposed {
    let mut exposed = Exposed::default();
    if let Err(e) = create_private_dir(data_dir) {
        exposed.add(data_dir, &e);
        return exposed;
    }
    // Resolved, because an operator may point `data_dir` through a symlink.
    match std::fs::canonicalize(data_dir) {
        Ok(root) => match shared_folder(&root) {
            // First: once it is private, nothing below is reachable.
            None => take_access(&root, &mut exposed),
            reason => exposed.kept_open = reason,
        },
        Err(e) => exposed.add(data_dir, &e),
    }
    // Anyone can put a folder, or a link to one, where the browser's would be.
    let anyones = has_sticky_bit(data_dir);
    for path in files {
        if !anyones || belongs_to(user, path, &mut exposed) {
            restrict(path, &mut exposed);
        }
    }
    for path in logins {
        if anyones && !belongs_to(user, path, &mut exposed) {
            continue;
        }
        // Resolved too: a profile moved to another disk is still the browser's.
        match std::fs::canonicalize(path) {
            Ok(real) => match shared_folder(&real) {
                None => restrict(&real, &mut exposed),
                Some(reason) => exposed.add(path, &io::Error::other(reason)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => exposed.add(path, &e),
        }
    }
    exposed
}

#[cfg(not(unix))]
pub fn make_private(data_dir: &Path, _logins: &[PathBuf], _files: &[PathBuf]) -> Exposed {
    let mut exposed = Exposed::default();
    if let Err(e) = create_private_dir(data_dir) {
        exposed.add(data_dir, &e);
    }
    exposed
}

/// Why `root` cannot be the browser's alone: it is or holds the user's home
/// or the project, or it is a folder for several users, like `/tmp`.
#[cfg(unix)]
fn shared_folder(root: &Path) -> Option<String> {
    // As root the worker could close it to all of them.
    if has_sticky_bit(root) {
        return Some("it has the sticky bit, as folders that several users share do".to_string());
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let project = Some(iii_worker_paths::project_path("."));
    [(home, "the home folder"), (project, "the project folder")]
        .into_iter()
        .filter_map(|(path, what)| Some((std::fs::canonicalize(path?).ok()?, what)))
        .find(|(path, _)| path.starts_with(root))
        .map(|(_, what)| format!("it is or holds {what}"))
}

/// Whether `dir` is a folder where several users keep files: the bit stops
/// them from deleting each other's.
#[cfg(unix)]
fn has_sticky_bit(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir).is_ok_and(|meta| meta.permissions().mode() & 0o1000 != 0)
}

#[cfg(unix)]
fn current_user() -> u32 {
    // SAFETY: only reads the process's own user id.
    unsafe { libc::geteuid() }
}

/// Whether `path`, not what it links to, is there and is `user`'s. Another
/// user's is added to `exposed`.
#[cfg(unix)]
fn belongs_to(user: u32, path: &Path, exposed: &mut Exposed) -> bool {
    use std::os::unix::fs::MetadataExt;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.uid() == user => return true,
        Ok(_) => exposed.add(path, &io::Error::other("it belongs to another user")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => exposed.add(path, &e),
    }
    false
}

/// Take group and other access off `path` itself.
#[cfg(unix)]
fn take_access(path: &Path, exposed: &mut Exposed) {
    use std::os::unix::fs::PermissionsExt;
    let taken = std::fs::metadata(path).and_then(|meta| {
        let mode = meta.permissions().mode();
        if mode & 0o077 == 0 {
            return Ok(());
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o7700))
    });
    match taken {
        Err(e) if e.kind() != io::ErrorKind::NotFound => exposed.add(path, &e),
        _ => {}
    }
}

#[cfg(unix)]
fn restrict(path: &Path, exposed: &mut Exposed) {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // Gone since it was listed.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => return exposed.add(path, &e),
    };
    if meta.is_symlink() {
        return;
    }
    take_access(path, exposed);
    if !meta.is_dir() {
        return;
    }
    match std::fs::read_dir(path) {
        Ok(entries) => {
            for entry in entries.flatten() {
                restrict(&entry.path(), exposed);
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => exposed.add(path, &e),
    }
}

/// The first of the worker's own paths another user of this machine can get
/// at now: through an open `data_dir`, or directly when a login folder is a
/// link to somewhere else. In a folder several users share, also one that
/// belongs to another user.
pub fn first_exposed(data_dir: &Path, logins: &[PathBuf], files: &[PathBuf]) -> Option<PathBuf> {
    #[cfg(unix)]
    if has_sticky_bit(data_dir) {
        let mut anothers = Exposed::default();
        for path in logins.iter().chain(files) {
            belongs_to(current_user(), path, &mut anothers);
        }
        if let Some((path, _)) = anothers.first {
            return Some(path);
        }
    }
    let open = others_can_enter(data_dir);
    logins
        .iter()
        .filter(|path| open || path.is_symlink())
        .chain(files.iter().filter(|path| open && !path.is_symlink()))
        .find(|path| others_can_enter(path))
        .cloned()
}

/// Whether another user of this machine can get into `dir` now.
#[cfg(unix)]
fn others_can_enter(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(dir).is_ok_and(|meta| meta.permissions().mode() & 0o077 != 0)
}

#[cfg(not(unix))]
fn others_can_enter(_dir: &Path) -> bool {
    false
}

/// Make Chromium start on `profile` with its logins and none of the pages it
/// had open, and say whether that worked.
///
/// Chromium starts by deleting every cookie that has no expiry, unless it is
/// told to carry on where it stopped (`--restore-last-session`). It then also
/// reopens its old pages, which nobody asked for and no tab would own. After
/// a crash it keeps the cookies and reopens nothing by itself, so its last
/// exit is noted as one; its list of pages goes too. The switch is passed
/// only when both worked.
pub fn forget_open_pages(profile: &Path) -> bool {
    let default = profile.join("Default");
    let forgotten = note_crash(&default.join("Preferences")).and_then(|()| {
        match std::fs::remove_dir_all(default.join("Sessions")) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    });
    if let Err(e) = &forgotten {
        tracing::warn!(
            profile = %profile.display(),
            error = %e,
            "Chromium's open pages could not be forgotten; this launch signs out of sites whose \
             cookies have no expiry"
        );
    }
    forgotten.is_ok()
}

/// Changes that one word and leaves every other byte: Chromium signs some of
/// the values in this file. A profile that never ran has nothing to change.
fn note_crash(preferences: &Path) -> io::Result<()> {
    const KEY: &str = "\"exit_type\":\"";
    let text = match std::fs::read_to_string(preferences) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let Some(start) = text.find(KEY).map(|at| at + KEY.len()) else {
        return Ok(());
    };
    let Some(len) = text[start..].find('"') else {
        return Err(io::Error::other("Chromium's Preferences file is cut short"));
    };
    if &text[start..start + len] == "Crashed" {
        return Ok(());
    }
    let changed = format!("{}Crashed{}", &text[..start], &text[start + len..]);
    let next = preferences.with_extension("iii-tmp");
    write_private(&next, changed.as_bytes())?;
    std::fs::rename(&next, preferences)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("browser-profile-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn set(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn mode(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn a_new_data_dir_is_private_and_its_new_parent_is_not() {
        let scratch = Scratch::new();
        let data_dir = scratch.0.join("data/browser");
        assert_eq!(make_private(&data_dir, &[], &[]), Exposed::default());
        assert_eq!(mode(&data_dir), 0o700);
        // The usual mode, whatever the umask makes of it.
        std::fs::create_dir(scratch.0.join("usual")).unwrap();
        assert_eq!(
            mode(&scratch.0.join("data")),
            mode(&scratch.0.join("usual"))
        );
        assert!(!others_can_enter(&data_dir));
    }

    #[test]
    fn an_existing_data_dir_becomes_private_with_everything_in_it() {
        let scratch = Scratch::new();
        let data_dir = scratch.0.join("browser");
        let deep = data_dir.join("profile/Default");
        std::fs::create_dir_all(&deep).unwrap();
        for dir in [&data_dir, &data_dir.join("profile"), &deep] {
            set(dir, 0o755);
        }
        let tabs = data_dir.join("tabs.json");
        let tool = deep.join("tool");
        std::fs::write(&tabs, "{}").unwrap();
        std::fs::write(&tool, "").unwrap();
        set(&tabs, 0o644);
        set(&tool, 0o755);
        let guest = data_dir.join("guest");
        std::fs::write(&guest, "").unwrap();
        set(&guest, 0o644);
        assert!(others_can_enter(&data_dir));

        let owned = [
            data_dir.join("profile"),
            tabs.clone(),
            data_dir.join("none"),
        ];
        assert_eq!(make_private(&data_dir, &owned, &[]), Exposed::default());
        assert_eq!(mode(&guest), 0o644, "not the worker's file");

        assert_eq!(mode(&data_dir), 0o700);
        assert_eq!(mode(&data_dir.join("profile")), 0o700);
        assert_eq!(mode(&deep), 0o700);
        assert_eq!(mode(&tabs), 0o600);
        assert_eq!(mode(&tool), 0o700);
        assert!(!others_can_enter(&data_dir));
    }

    #[test]
    fn what_a_symlink_inside_names_keeps_its_mode() {
        let scratch = Scratch::new();
        let data_dir = scratch.0.join("browser");
        std::fs::create_dir(&data_dir).unwrap();
        let outside = scratch.0.join("outside");
        std::fs::write(&outside, "").unwrap();
        set(&outside, 0o644);
        let profile = data_dir.join("profile");
        std::fs::create_dir(&profile).unwrap();
        symlink(&outside, profile.join("link")).unwrap();
        // Chromium's own lock: a link that names no file.
        symlink("host-123", profile.join("SingletonLock")).unwrap();

        assert_eq!(make_private(&data_dir, &[profile], &[]), Exposed::default());
        assert_eq!(mode(&outside), 0o644);

        // The profile itself may be a link, to a folder on another disk.
        let moved = scratch.0.join("moved");
        std::fs::create_dir(&moved).unwrap();
        set(&moved, 0o755);
        let link = data_dir.join("moved");
        symlink(&moved, &link).unwrap();
        // Downloads may be one to a folder others use too.
        make_private(&data_dir, &[], std::slice::from_ref(&link));
        assert_eq!(mode(&moved), 0o755);
        make_private(&data_dir, &[link], &[]);
        assert_eq!(mode(&moved), 0o700);
    }

    #[test]
    fn what_others_can_get_at_is_named() {
        let scratch = Scratch::new();
        let dir = |name: &str, bits: u32| {
            let path = scratch.0.join(name);
            std::fs::create_dir(&path).unwrap();
            set(&path, bits);
            path
        };
        let data_dir = dir("browser", 0o755);
        let logins = [dir("browser/profile", 0o700), dir("browser/obscura", 0o755)];
        let files = [dir("browser/downloads", 0o755)];
        let first = || first_exposed(&data_dir, &logins, &files);
        assert_eq!(first(), Some(logins[1].clone()));
        set(&logins[1], 0o700);
        assert_eq!(first(), Some(files[0].clone()));
        // Nothing in a private folder can be reached, but for a link out of it.
        set(&data_dir, 0o700);
        assert_eq!(first(), None);
        let link = data_dir.join("lightpanda");
        symlink(dir("elsewhere", 0o755), &link).unwrap();
        assert_eq!(
            first_exposed(&data_dir, std::slice::from_ref(&link), &[]),
            Some(link.clone())
        );
    }

    #[test]
    fn a_private_file_stays_private_when_written_again() {
        let scratch = Scratch::new();
        let path = scratch.0.join("tabs.json");
        std::fs::write(&path, "old and longer").unwrap();
        set(&path, 0o644);
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(mode(&path), 0o600);

        // A link in its place is replaced, not written through.
        let outside = scratch.0.join("outside");
        std::fs::write(&outside, "theirs").unwrap();
        std::fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        write_private(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"theirs");
        assert!(!path.is_symlink());
    }

    #[test]
    fn a_folder_that_holds_the_project_keeps_its_mode() {
        let project = std::fs::canonicalize(iii_worker_paths::project_path(".")).unwrap();
        let before = mode(&project);
        let exposed = make_private(&project, &[project.join("no-such-profile")], &[]);
        assert!(exposed.kept_open.is_some());
        assert_eq!((exposed.count, mode(&project)), (0, before));
        assert!(shared_folder(Path::new("/")).is_some());
        assert!(shared_folder(&project.join("data")).is_none());
    }

    #[test]
    fn a_folder_that_users_share_keeps_its_mode() {
        let scratch = Scratch::new();
        let dir = |name: &str, bits: u32| {
            let path = scratch.0.join(name);
            std::fs::create_dir(&path).unwrap();
            set(&path, bits);
            path
        };
        let full_mode =
            |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        let shared = dir("tmp", 0o1777);
        let profile = dir("tmp/profile", 0o755);
        let downloads = dir("tmp/downloads", 0o755);
        let theirs = dir("tmp/theirs", 0o755);
        let exposed = make_private(
            &shared,
            std::slice::from_ref(&profile),
            std::slice::from_ref(&downloads),
        );
        assert!(exposed.kept_open.is_some());
        assert_eq!((exposed.count, full_mode(&shared)), (0, 0o1777));
        assert_eq!((mode(&profile), mode(&downloads)), (0o700, 0o700));
        assert_eq!(mode(&theirs), 0o755, "not the worker's folder");

        // Nor is it closed when a login folder is a link to it.
        let data_dir = dir("browser", 0o755);
        let link = data_dir.join("profile");
        symlink(&shared, &link).unwrap();
        let exposed = make_private(&data_dir, std::slice::from_ref(&link), &[]);
        assert_eq!(exposed.first.unwrap().0, link);
        assert_eq!((mode(&data_dir), full_mode(&shared)), (0o700, 0o1777));
        assert_eq!(mode(&theirs), 0o755);
    }

    #[test]
    fn what_another_user_put_in_a_shared_folder_is_left_alone() {
        let scratch = Scratch::new();
        let dir = |name: &str, bits: u32| {
            let path = scratch.0.join(name);
            std::fs::create_dir(&path).unwrap();
            set(&path, bits);
            path
        };
        let shared = dir("tmp", 0o1777);
        let system = dir("etc", 0o755);
        let profile = shared.join("profile");
        symlink(&system, &profile).unwrap();
        let downloads = dir("tmp/downloads", 0o755);
        let none = shared.join("obscura");
        // As if the worker ran as someone else than who made these.
        let other = current_user().wrapping_add(1);
        let exposed = make_private_as(
            other,
            &shared,
            &[profile.clone(), none],
            std::slice::from_ref(&downloads),
        );
        assert_eq!(exposed.count, 2);
        assert_eq!((mode(&system), mode(&downloads)), (0o755, 0o755));
        // The worker's own link is followed.
        assert_eq!(make_private(&shared, &[profile], &[downloads]).count, 0);
        assert_eq!(mode(&system), 0o700);
    }

    #[test]
    fn a_data_dir_that_cannot_be_made_is_reported() {
        let scratch = Scratch::new();
        let file = scratch.0.join("file");
        std::fs::write(&file, "").unwrap();
        let exposed = make_private(&file.join("browser"), &[], &[]);
        assert_eq!(exposed.count, 1);
        assert_eq!(exposed.first.unwrap().0, file.join("browser"));
    }

    #[test]
    fn open_pages_are_forgotten_and_the_rest_of_the_profile_stays() {
        let scratch = Scratch::new();
        let default = scratch.0.join("Default");
        std::fs::create_dir_all(default.join("Sessions")).unwrap();
        std::fs::write(default.join("Sessions/Session_1"), "").unwrap();
        std::fs::write(default.join("Cookies"), "").unwrap();
        let preferences = default.join("Preferences");
        let text = |exit: &str| {
            format!(
                r#"{{"zoom":0.10000000000000001,"profile":{{"exit_type":"{exit}","name":"é"}}}}"#
            )
        };
        std::fs::write(&preferences, text("SessionEnded")).unwrap();
        set(&preferences, 0o600);
        assert!(forget_open_pages(&scratch.0));
        assert_eq!(
            std::fs::read_to_string(&preferences).unwrap(),
            text("Crashed")
        );
        assert_eq!(mode(&preferences), 0o600);
        assert!(!default.join("Sessions").exists());
        assert!(default.join("Cookies").exists());
        // Nothing saved: nothing to forget.
        assert!(forget_open_pages(&scratch.0));
    }

    #[test]
    fn open_pages_that_cannot_be_forgotten_are_said() {
        let scratch = Scratch::new();
        std::fs::create_dir(scratch.0.join("Default")).unwrap();
        // A file where the folder should be: remove_dir_all refuses it.
        std::fs::write(scratch.0.join("Default/Sessions"), "").unwrap();
        assert!(!forget_open_pages(&scratch.0));
    }
}
