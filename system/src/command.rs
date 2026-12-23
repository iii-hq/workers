//! Who runs a process and with which command, for a person about to stop it.
//!
//! A command line can hold a secret, so what looks like one never leaves this
//! file. It hides more than `iii-secret-shapes` (any long mix of letters and
//! digits goes), and does without its regular expressions in a worker that
//! reads fifty processes on every sample.

const HIDDEN: &str = "\u{2022}\u{2022}\u{2022}";
/// What a row can show of it, in characters.
const SHOWN: usize = 160;

/// The command line of process `pid`; `None` when it has none (a kernel
/// thread), cannot be read or off Linux.
pub fn command_of(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use std::io::Read;
        let mut line = Vec::new();
        std::fs::File::open(format!("/proc/{pid}/cmdline"))
            .ok()?
            .take(4096)
            .read_to_end(&mut line)
            .ok()?;
        let text = String::from_utf8_lossy(&line).replace('\0', " ");
        Some(shown(&text)).filter(|command| !command.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// The user process `pid` was started by; `None` when unreadable or off Linux.
pub fn uid_of(pid: u32) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let ids = status.lines().find_map(|l| l.strip_prefix("Uid:"))?;
        ids.split_whitespace().next()?.parse().ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// The name of user `uid`, or its number when the machine has no name for it
/// (a user of a container, for one).
pub fn user_name(uid: u32) -> String {
    let mut buffer = vec![0 as libc::c_char; 4096];
    // SAFETY: `passwd` is plain data the call fills in; its strings live in
    // `buffer`, read before either is dropped.
    unsafe {
        let mut entry: libc::passwd = std::mem::zeroed();
        let mut found = std::ptr::null_mut();
        let failed = libc::getpwuid_r(
            uid,
            &mut entry,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        );
        if failed == 0 && !found.is_null() {
            return std::ffi::CStr::from_ptr(entry.pw_name)
                .to_string_lossy()
                .into_owned();
        }
    }
    format!("user {uid}")
}

/// `command` in one line, short, and without what may be a secret: the value
/// of something named as one, the user and password of an address, and any
/// long mix of letters and digits.
fn shown(command: &str) -> String {
    let mut words = Vec::new();
    let mut hide_next = false;
    let mut before = "";
    for word in command.split_whitespace() {
        let hide = std::mem::take(&mut hide_next) && !word.starts_with('-');
        if hide && ["bearer", "basic"].contains(&word.to_ascii_lowercase().as_str()) {
            hide_next = true;
            words.push(word.to_owned());
        } else if hide {
            words.push(HIDDEN.to_owned());
        } else if let Some(at) = named_secret(word) {
            hide_next = at == word.len();
            words.push(format!(
                "{}{}",
                &word[..at],
                if hide_next { "" } else { HIDDEN }
            ));
        } else if let (true, Some((user, _))) = (before == "-u", word.split_once(':')) {
            // `curl -u user:password`, and not `python3 -u train.py`.
            words.push(format!("{user}:{HIDDEN}"));
        } else {
            words.push(without_keys(&without_login(word)));
        }
        before = word;
    }
    let line = words.join(" ");
    match line.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line,
    }
}

/// Where the value starts in a word that names a secret: after `TOKEN=`,
/// `"password":` or `?key=`; the word's end for a flag whose value is the next
/// word (`--token`, `Authorization:`).
fn named_secret(word: &str) -> Option<usize> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for (at, sep) in word.match_indices(['=', ':']) {
        let before = word[..at].trim_end_matches(['"', '\'']);
        let name = before.rsplit(|c| !part(c)).next().unwrap_or_default();
        if names_a_secret(name) {
            let end = at + sep.len();
            let left = word[end..].trim_matches(['"', '\'']);
            return Some(if left.is_empty() { word.len() } else { end });
        }
    }
    (word.starts_with('-') && names_a_secret(word)).then_some(word.len())
}

fn names_a_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "authorization",
        "cookie",
    ]
    .iter()
    .any(|word| name.contains(word))
        || ["pass", "pwd", "key", "auth"]
            .iter()
            .any(|end| name.ends_with(end))
}

/// `postgres://user:password@host/db` without its user and password.
fn without_login(word: &str) -> String {
    let Some(start) = word.find("://").map(|at| at + 3) else {
        return word.to_owned();
    };
    let host_end = word[start..]
        .find(['?', '#'])
        .map_or(word.len(), |n| start + n);
    match word[start..host_end].rfind('@') {
        Some(at) => format!("{}{HIDDEN}{}", &word[..start], &word[start + at..]),
        None => word.to_owned(),
    }
}

/// The word without its long mixes of letters and digits, as every key is.
fn without_keys(word: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    for c in word.chars().map(Some).chain([None]) {
        if let Some(c) = c.filter(|c| c.is_ascii_alphanumeric() || *c == '_') {
            run.push(c);
            continue;
        }
        let mixed = run.contains(|c: char| c.is_ascii_digit())
            && run.contains(|c: char| c.is_ascii_alphabetic());
        out.push_str(if run.len() >= 20 && mixed {
            HIDDEN
        } else {
            &run
        });
        run.clear();
        out.extend(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_shown_without_what_may_be_a_secret() {
        let key = "a1B2c3D4e5".repeat(3);
        for (command, seen) in [
            ("sh -c while :; do :; done", "sh -c while :; do :; done"),
            ("node server.js --port 3000", "node server.js --port 3000"),
            (
                "java -jar /opt/app/spring-boot-loader-3.2.1.jar",
                "java -jar /opt/app/spring-boot-loader-3.2.1.jar",
            ),
            ("ssh-keygen -t ed25519", "ssh-keygen -t ed25519"),
            (
                "app --password hunter2 --port 1",
                "app --password ••• --port 1",
            ),
            ("app --no-password --port 1", "app --no-password --port 1"),
            ("app --token=abc -v", "app --token=••• -v"),
            (
                "env DB_PASSWORD=x PORT=1 app",
                "env DB_PASSWORD=••• PORT=1 app",
            ),
            (
                "curl -H Authorization: Bearer abc http://x",
                "curl -H Authorization: Bearer ••• http://x",
            ),
            (
                "curl -u ana:pw http://x/?api_key=1",
                "curl -u ana:••• http://x/?api_key=•••",
            ),
            ("python3 -u train.py", "python3 -u train.py"),
            ("curl -d {\"secret\":\"abc\"}", "curl -d {\"secret\":•••"),
            (
                "psql postgres://ana:p@ss@db:5432/app",
                "psql postgres://•••@db:5432/app",
            ),
            (
                &format!("run ghp_{key} sk-proj-{key}"),
                "run ••• sk-proj-•••",
            ),
        ] {
            assert_eq!(shown(command), seen);
        }
        assert_eq!(shown(&"word ".repeat(100)).chars().count(), SHOWN + 1);
        assert_eq!(shown(""), "");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_says_who_started_it_and_with_what() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        // Until its own command takes the place of this test's.
        for _ in 0..100 {
            if command_of(child.id()).is_some_and(|c| c.starts_with("sleep")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (command, uid) = (command_of(child.id()), uid_of(child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(command.as_deref(), Some("sleep 30"));
        // SAFETY: a plain query.
        assert_eq!(uid, Some(unsafe { libc::getuid() }));
        assert_eq!(user_name(0), "root");
        assert_eq!(user_name(3_999_999_999), "user 3999999999");
    }
}
