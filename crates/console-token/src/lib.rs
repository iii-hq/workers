//! Says to the `notifications` worker that a call came through the console.
//!
//! It says that and nothing more. Nothing else may build on it, least of all a
//! permission: it only decides whether a switch also silences questions.
//!
//! The worker writes the token to a file when it starts, the console's server
//! reads it there and adds it to the page's calls. Both work out the place by
//! themselves. On two machines, or as two users, there is none, and questions
//! stay loud.

use std::path::PathBuf;

use serde_json::Value;

/// The request field that carries it.
pub const FIELD: &str = "console_token";
/// Two random ids in hex, and nothing else in the file.
const LENGTH: usize = 64;

/// Whether `function_id` takes the token.
pub fn takes_token(function_id: &str) -> bool {
    matches!(
        function_id,
        "notifications::settings::set" | "notifications::settings::questions"
    )
}

fn folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let folder = home.join(".config/iii/notifications");
    folder.is_absolute().then_some(folder)
}

fn is_token(text: &str) -> bool {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    text.len() == LENGTH && text.bytes().all(hex)
}

/// The token, if there is one that can be trusted to be ours.
pub fn read() -> Option<String> {
    files::read(&folder()?)
}

/// Writes one if there is none. For the worker, when it starts.
pub fn make() -> Option<String> {
    files::make(&folder()?)
}

/// Whether both are the same, in the same time whatever they are.
pub fn same(one: &str, other: &str) -> bool {
    let differ = one
        .bytes()
        .zip(other.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    std::hint::black_box(differ) == 0 && one.len() == LENGTH && other.len() == LENGTH
}

/// Puts `token` into `payload` in place of whatever stood there: what a page
/// says of itself does not count.
pub fn attach(payload: &mut Value, token: Option<String>) {
    let Some(fields) = payload.as_object_mut() else {
        return;
    };
    match token {
        Some(token) => fields.insert(FIELD.to_owned(), Value::String(token)),
        None => fields.remove(FIELD),
    };
}

#[cfg(unix)]
mod files {
    use std::fs::{DirBuilder, File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::Path;

    use super::{LENGTH, is_token};

    const FILE: &str = "console.token";

    fn own_user() -> u32 {
        // SAFETY: it takes nothing and cannot fail.
        unsafe { libc::geteuid() }
    }

    /// The folder is ours and nobody else can put a file into it.
    fn is_ours(folder: &Path) -> bool {
        std::fs::symlink_metadata(folder)
            .is_ok_and(|it| it.is_dir() && it.uid() == own_user() && it.mode() & 0o022 == 0)
    }

    pub fn read(folder: &Path) -> Option<String> {
        if !is_ours(folder) {
            return None;
        }
        // Neither a link nor a pipe that never ends.
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(folder.join(FILE))
            .ok()?;
        // Of the open file, not of its name.
        let it = file.metadata().ok()?;
        let closed = it.uid() == own_user() && it.mode() & 0o077 == 0;
        if !it.is_file() || !closed || it.len() != LENGTH as u64 {
            return None;
        }
        let mut text = String::with_capacity(LENGTH);
        Read::by_ref(&mut file)
            .take(LENGTH as u64 + 1)
            .read_to_string(&mut text)
            .ok()?;
        is_token(&text).then_some(text)
    }

    /// One that is there and cannot be used is left alone: somebody put it there.
    pub fn make(folder: &Path) -> Option<String> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .ok()?;
        if !is_ours(folder) {
            return None;
        }
        if std::fs::symlink_metadata(folder.join(FILE)).is_err() {
            // Whole or not at all: a half-written one would stay for good. Of
            // two that make one, the first name stands.
            let own = folder.join(format!("{FILE}.{}", uuid::Uuid::new_v4().simple()));
            let made = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&own)
                .ok()
                .and_then(write);
            if made.is_some() {
                let _ = std::fs::hard_link(&own, folder.join(FILE));
            }
            let _ = std::fs::remove_file(&own);
            made?;
        }
        read(folder)
    }

    fn write(mut file: File) -> Option<()> {
        let random = || uuid::Uuid::new_v4().simple().to_string();
        file.write_all(format!("{}{}", random(), random()).as_bytes())
            .ok()?;
        file.sync_all().ok()
    }
}

/// Without a way to tell whose a file is there is no token.
#[cfg(not(unix))]
mod files {
    use std::path::Path;

    pub fn read(_: &Path) -> Option<String> {
        None
    }

    pub fn make(_: &Path) -> Option<String> {
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;

    use serde_json::json;

    use super::*;

    fn folder() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        mode(folder.path(), 0o700);
        folder
    }

    fn mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn it_is_made_once_and_read_by_both() {
        let folder = folder();
        let folder = folder.path().join("iii/notifications");
        assert_eq!(files::read(&folder), None);
        let token = files::make(&folder).unwrap();
        assert!(is_token(&token));
        assert_eq!(files::make(&folder).as_deref(), Some(token.as_str()));
        assert_eq!(files::read(&folder), Some(token));
        let names = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(names, 1, "nothing is left of making it");
    }

    #[test]
    fn of_many_that_make_one_at_once_all_have_the_same() {
        let folder = folder();
        let make = || files::make(folder.path());
        let made: Vec<_> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(make)).collect();
            threads.into_iter().map(|it| it.join().unwrap()).collect()
        });
        assert!(made[0].is_some());
        assert!(made.iter().all(|token| *token == made[0]));
    }

    #[test]
    fn a_file_that_others_could_read_or_write_is_none() {
        for open in [0o640, 0o604, 0o620, 0o666] {
            let folder = folder();
            files::make(folder.path()).unwrap();
            mode(&folder.path().join("console.token"), open);
            assert_eq!(files::read(folder.path()), None, "{open:o}");
        }
        let folder = folder();
        files::make(folder.path()).unwrap();
        mode(folder.path(), 0o770);
        assert_eq!(files::read(folder.path()), None, "a folder others write to");
    }

    #[test]
    fn a_link_and_any_other_file_are_none_and_stay_as_they_are() {
        let folder = folder();
        let real = folder.path().join("real");
        std::fs::write(&real, "a".repeat(LENGTH)).unwrap();
        mode(&real, 0o600);
        symlink(&real, folder.path().join("console.token")).unwrap();
        assert_eq!(files::make(folder.path()), None);

        for text in [
            "",
            "short",
            &"g".repeat(LENGTH),
            &"a".repeat(LENGTH + 1),
            &"A".repeat(LENGTH),
        ] {
            let folder = tempfile::tempdir().unwrap();
            mode(folder.path(), 0o700);
            let file = folder.path().join("console.token");
            std::fs::write(&file, text).unwrap();
            mode(&file, 0o600);
            assert_eq!(files::make(folder.path()), None, "{text}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
    }

    #[test]
    fn only_the_same_is_the_same() {
        let token = "0123456789abcdef".repeat(4);
        assert!(same(&token, &token.clone()));
        assert!(!same(&token, &token.replace("f0", "f1")));
        for short in ["", "0123", &token[..63]] {
            assert!(!same(short, &token) && !same(&token, short) && !same(short, short));
        }
    }

    #[test]
    fn what_a_page_says_of_itself_does_not_count() {
        let mut payload = json!({ "mode": "off", "console_token": "mine" });
        attach(&mut payload, None);
        assert_eq!(payload, json!({ "mode": "off" }));
        attach(&mut payload, Some("t".into()));
        attach(&mut payload, Some("u".into()));
        assert_eq!(payload["console_token"], "u");
    }
}
