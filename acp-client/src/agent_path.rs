//! The agent PATH: what an agent's command is looked up on. The worker's own
//! PATH first, as it is, then the absolute entries of the PATH the person's
//! login shell prints, then the usual install folders.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SHELL_TIMEOUT: Duration = Duration::from_secs(5);
/// One longer try after a first read timed out: a cold rc file can be slow.
pub const SHELL_RETRY_TIMEOUT: Duration = Duration::from_secs(20);
pub const SHELL_OUTPUT_MAX: usize = 64 * 1024;
pub const START_MARKER: &str = "__III_ACP_PATH_START__";
pub const END_MARKER: &str = "__III_ACP_PATH_END__";

/// Where the agent PATH comes from.
#[derive(Debug, Clone)]
pub struct PathSources {
    /// `None` is the process's `PATH`, read each time the agent PATH is built.
    pub worker: Option<String>,
    /// The login shell whose PATH is read; `None` reads none.
    pub shell: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// The usual install folders, before `usable_folders` filters them.
    pub well_known: Vec<PathBuf>,
    pub shell_timeout: Duration,
    pub shell_retry_timeout: Duration,
}

impl Default for PathSources {
    /// The worker's PATH alone: no shell is run and no folder is added.
    fn default() -> Self {
        PathSources {
            worker: None,
            shell: None,
            home: None,
            well_known: vec![],
            shell_timeout: SHELL_TIMEOUT,
            shell_retry_timeout: SHELL_RETRY_TIMEOUT,
        }
    }
}

impl PathSources {
    /// The sources of the running worker, from its `SHELL` and `HOME`.
    pub fn from_env() -> PathSources {
        if cfg!(windows) {
            return PathSources::default();
        }
        let home = std::env::var("HOME")
            .ok()
            .map(PathBuf::from)
            .filter(|home| home.is_absolute());
        PathSources {
            shell: pick_shell(
                std::env::var("SHELL").ok().as_deref(),
                &crate::process::is_executable,
            ),
            well_known: usual_folders(home.as_deref()),
            home,
            ..PathSources::default()
        }
    }
}

/// The worker's entries as they are (relative and empty ones included, as
/// before), then the absolute shell entries and folders not already in it:
/// a relative one would resolve in each conversation's folder. `None` when
/// there is no entry at all.
pub fn build(worker: Option<&str>, shell: Option<&str>, folders: &[PathBuf]) -> Option<String> {
    let mut entries: Vec<PathBuf> = worker
        .filter(|w| !w.is_empty())
        .map(|w| std::env::split_paths(w).collect())
        .unwrap_or_default();
    let shell = shell.into_iter().flat_map(std::env::split_paths);
    for entry in shell.chain(folders.iter().cloned()) {
        // One folder that cannot be joined (a `:` in its name) must not lose the rest.
        let joinable = std::env::join_paths([&entry]).is_ok_and(|j| j.to_str().is_some());
        // `Path` equality compares components: `/usr/bin/` is `/usr/bin`.
        if entry.is_absolute() && joinable && !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        return None;
    }
    std::env::join_paths(entries).ok()?.into_string().ok()
}

/// The folders install scripts put CLIs in, not filtered.
pub fn usual_folders(home: Option<&Path>) -> Vec<PathBuf> {
    if cfg!(windows) {
        return vec![];
    }
    let brew = if cfg!(target_os = "macos") {
        "/opt/homebrew/bin"
    } else {
        "/home/linuxbrew/.linuxbrew/bin"
    };
    let mut folders = vec![PathBuf::from(brew), PathBuf::from("/usr/local/bin")];
    if let Some(home) = home.filter(|home| home.is_absolute()) {
        folders.push(home.join(".local/bin"));
        folders.push(home.join(".opencode/bin"));
    }
    folders
}

/// The `folders` that are existing folders owned by root or by `home`'s
/// owner and not writable by group or others: a file another account could
/// put there would be started as the person.
#[cfg(unix)]
pub fn usable_folders(folders: &[PathBuf], home: Option<&Path>) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let person = home
        .and_then(|home| std::fs::metadata(home).ok())
        .map(|m| m.uid());
    folders
        .iter()
        .filter(|folder| {
            std::fs::metadata(folder).is_ok_and(|m| {
                m.is_dir() && (m.uid() == 0 || Some(m.uid()) == person) && m.mode() & 0o022 == 0
            })
        })
        .cloned()
        .collect()
}

#[cfg(not(unix))]
pub fn usable_folders(_folders: &[PathBuf], _home: Option<&Path>) -> Vec<PathBuf> {
    vec![]
}

/// `SHELL` when it is an absolute path to an executable, else the platform's
/// default shell when it is one. The passwd entry is not read: that needs
/// unsafe code for the rare worker started with no `SHELL`.
pub fn pick_shell(shell_env: Option<&str>, executable: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    if let Some(shell) = shell_env
        .map(Path::new)
        .filter(|shell| shell.is_absolute() && executable(shell))
    {
        return Some(shell.to_path_buf());
    }
    let default = Path::new(if cfg!(target_os = "macos") {
        "/bin/zsh"
    } else {
        "/bin/bash"
    });
    executable(default).then(|| default.to_path_buf())
}

/// The PATH `shell` prints as a login shell started with only the
/// `BASE_ENV` names of the worker's environment. Nothing else it prints is
/// kept or logged.
pub async fn read_shell_path(shell: &Path, timeout: Duration) -> Result<String, String> {
    let command = format!("echo {START_MARKER}; printenv PATH; echo {END_MARKER}");
    let env = crate::process::child_env(&|k| std::env::var(k).ok(), &BTreeMap::new(), None);
    let cwd = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"));
    let output = crate::process::read_output(
        shell,
        &["-ilc", &command],
        &env,
        &cwd,
        SHELL_OUTPUT_MAX,
        timeout,
        END_MARKER,
    )
    .await?;
    path_between_markers(&output)
        .map(str::to_string)
        .ok_or_else(|| "printed no PATH".to_string())
}

/// The one line between the last start marker and a line that is the end
/// marker. The last: rc output with no final newline can sit before it on
/// its line.
fn path_between_markers(output: &str) -> Option<&str> {
    let rest = &output[output.rfind(START_MARKER)? + START_MARKER.len()..];
    let rest = rest.strip_prefix('\r').unwrap_or(rest);
    let mut lines = rest.strip_prefix('\n')?.split('\n');
    let (path, end) = (lines.next()?, lines.next()?);
    let path = path.strip_suffix('\r').unwrap_or(path);
    let end = end.strip_suffix('\r').unwrap_or(end);
    // The output is read lossily: a replaced byte means the line was not UTF-8.
    (end == END_MARKER && !path.contains(char::REPLACEMENT_CHARACTER)).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_workers_entries_come_first_and_keep_their_order() {
        assert_eq!(
            build(
                Some("/w1:rel::/w2"),
                Some("/s1:/w2/:rel2::/s2"),
                &paths(&["/k1", "/s1"]),
            )
            .as_deref(),
            Some("/w1:rel::/w2:/s1:/s2:/k1")
        );
    }

    #[test]
    fn no_entry_at_all_is_no_agent_path() {
        assert_eq!(build(None, None, &[]), None);
        assert_eq!(build(Some(""), Some(""), &[]), None);
        assert_eq!(build(None, Some("/s"), &[]).as_deref(), Some("/s"));
    }

    #[test]
    fn the_usual_folders_follow_home_and_the_platform() {
        let with_home = usual_folders(Some(Path::new("/h")));
        if cfg!(windows) {
            assert!(with_home.is_empty());
            return;
        }
        let brew = if cfg!(target_os = "macos") {
            "/opt/homebrew/bin"
        } else {
            "/home/linuxbrew/.linuxbrew/bin"
        };
        assert_eq!(
            with_home,
            paths(&[brew, "/usr/local/bin", "/h/.local/bin", "/h/.opencode/bin"])
        );
        for home in [None, Some(Path::new("rel"))] {
            assert_eq!(usual_folders(home), paths(&[brew, "/usr/local/bin"]));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_usual_folder_must_belong_to_the_person_or_root_and_not_be_shared() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let folder = |name: &str, mode: u32| {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
            dir
        };
        let a = folder("a", 0o755);
        let b = folder("b", 0o775);
        let c = folder("c", 0o757);
        let d = root.path().join("d");
        let all = vec![PathBuf::from("/"), a.clone(), b, c, d];
        assert_eq!(
            usable_folders(&all, Some(&home)),
            vec![PathBuf::from("/"), a]
        );
        assert_eq!(usable_folders(&all, None), paths(&["/"]));
    }

    #[test]
    fn pick_shell_prefers_an_executable_absolute_shell_env() {
        if cfg!(windows) {
            assert_eq!(pick_shell(Some("/x/fish"), &|_| true), None);
            return;
        }
        let default = PathBuf::from(if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/bash"
        });
        assert_eq!(
            pick_shell(Some("/x/fish"), &|_| true),
            Some(PathBuf::from("/x/fish"))
        );
        let all_but_fish = |p: &Path| p != Path::new("/x/fish");
        for shell_env in [Some("fish"), Some("/x/fish"), None] {
            assert_eq!(pick_shell(shell_env, &all_but_fish), Some(default.clone()));
            assert_eq!(pick_shell(shell_env, &|_| false), None);
        }
    }

    /// A `#!/bin/sh` script named `shell` in a new temp folder, run as the
    /// login shell: no test starts the person's own shell.
    #[cfg(unix)]
    fn fake_shell(body: &str) -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shell");
        std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, file)
    }

    #[cfg(unix)]
    async fn read_with(body: &str) -> Result<String, String> {
        let (_dir, shell) = fake_shell(body);
        read_shell_path(&shell, Duration::from_secs(5)).await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_path_between_the_markers_is_read() {
        let body = format!(
            "echo noise; echo {START_MARKER}; echo /s1:/s2; echo {END_MARKER}; echo more noise"
        );
        assert_eq!(read_with(&body).await, Ok("/s1:/s2".to_string()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_start_marker_after_rc_output_with_no_newline_counts() {
        let body = format!(
            "printf 'banner\\033]0;t\\007'; echo {START_MARKER}; echo /s1; echo {END_MARKER}"
        );
        assert_eq!(read_with(&body).await, Ok("/s1".to_string()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_shell_is_run_with_ilc_and_the_command() {
        let out = tempfile::tempdir().unwrap();
        let args = out.path().join("args");
        let body = format!("printf '%s\\n' \"$@\" > '{}'", args.display());
        let _ = read_with(&body).await;
        assert_eq!(
            std::fs::read_to_string(&args).unwrap(),
            format!("-ilc\necho {START_MARKER}; printenv PATH; echo {END_MARKER}\n")
        );
        // `printenv` is not a builtin: the system folders stay for it.
        let body = "PATH=/from/fake:/usr/bin:/bin exec /bin/sh -c \"$2\"";
        assert_eq!(
            read_with(body).await,
            Ok("/from/fake:/usr/bin:/bin".to_string())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_shell_gets_only_the_base_env() {
        let out = tempfile::tempdir().unwrap();
        let env = out.path().join("env");
        let body = format!("env > '{}'", env.display());
        let _ = read_with(&body).await;
        let env = std::fs::read_to_string(&env).unwrap();
        assert!(!env.is_empty());
        let allowed = |name: &str| {
            crate::process::BASE_ENV.contains(&name)
                || ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name)
        };
        for line in env.lines() {
            let name = line.split_once('=').map_or(line, |(name, _)| name);
            assert!(allowed(name), "{name} reached the shell:\n{env}");
        }
        assert!(std::env::vars().any(|(k, _)| k.starts_with("CARGO_")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_exit_with_markers_counts() {
        let body = format!("echo {START_MARKER}; echo /s1; echo {END_MARKER}; exit 3");
        assert_eq!(read_with(&body).await, Ok("/s1".to_string()));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn no_markers_two_lines_or_too_much_output_is_an_error() {
        assert_eq!(
            read_with("echo /s1").await,
            Err("printed no PATH".to_string())
        );
        let two = format!("echo {START_MARKER}; echo /s1; echo /s2; echo {END_MARKER}");
        assert_eq!(read_with(&two).await, Err("printed no PATH".to_string()));
        let started = std::time::Instant::now();
        let much = format!(
            "head -c 70000 /dev/zero | tr '\\0' x; echo {START_MARKER}; echo /s1; echo {END_MARKER}"
        );
        assert_eq!(
            read_with(&much).await,
            Err("printed more than 64 KiB".to_string())
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    /// Asks whether the group `pgid` still has a member, for up to 2 s: the
    /// `sleep` the shell left is reaped by init, not by the test.
    #[cfg(unix)]
    async fn group_is_gone(pgid: libc::pid_t) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            // SAFETY: signal 0 sends nothing; it only asks whether the group has a member.
            if unsafe { libc::kill(-pgid, 0) } == -1 {
                return true;
            }
            if std::time::Instant::now() > deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_shell_that_hangs_is_stopped_at_the_timeout_with_its_group() {
        let out = tempfile::tempdir().unwrap();
        let pid_file = out.path().join("pid");
        let (_dir, shell) = fake_shell(&format!(
            "echo $$ > '{}'; sleep 30 & wait",
            pid_file.display()
        ));
        let started = std::time::Instant::now();
        let read = read_shell_path(&shell, Duration::from_millis(300)).await;
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(read.as_ref().unwrap_err().contains("timed out"), "{read:?}");
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            group_is_gone(pid).await,
            "the shell's group outlived the read"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_background_child_that_keeps_stdout_open_does_not_hold_the_read() {
        let out = tempfile::tempdir().unwrap();
        let pid_file = out.path().join("pid");
        let (_dir, shell) = fake_shell(&format!(
            "echo $$ > '{}'; sleep 30 & echo {START_MARKER}; echo /s1; echo {END_MARKER}; exit 0",
            pid_file.display()
        ));
        let started = std::time::Instant::now();
        let read = read_shell_path(&shell, Duration::from_secs(3)).await;
        assert_eq!(read, Ok("/s1".to_string()));
        assert!(started.elapsed() < Duration::from_millis(1500));
        let pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            group_is_gone(pid).await,
            "the background child outlived the shell"
        );
    }
}
