//! Whether Claude Code still uses an account's folder, asked right before the
//! folder is deleted: of every Claude Code on this computer, in a tmux pane
//! or not, and of the process itself. What the feed shows won't do, it looks
//! at one Claude Code per pane and may guess. One that can't be told keeps
//! the folder, which holds a sign-in and conversations.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use sysinfo::{
    Pid, Process, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind,
};

use super::background::claude_code;
use super::launch::shell_quote;
use super::panes::is_shell_name;
use super::paths::same_dir_if_known;
use crate::activity::claude_folder_now;
use crate::procs;

/// How long until a Claude Code that can't be told, or has just started, is
/// looked at again.
const SECOND_LOOK: Duration = Duration::from_millis(200);
/// A process this young, in seconds, may still show the environment of the
/// one that started it.
const JUST_STARTED_S: u64 = 2;

/// The folder a Claude Code uses, against the one to delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    This,
    Other,
    Untold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct User {
    pid: u32,
    /// A shell script named like Claude Code: it starts it, and is not
    /// itself one (which may run as `node …/claude`).
    shell_script: bool,
    /// A shell, or `env`, whose command starts Claude Code on the folder. It
    /// may have done so already and still be open.
    starter: bool,
    /// The pane it runs in, where one is known.
    pane: Option<String>,
    other_user: bool,
    container: bool,
    just_started: bool,
    folder: Folder,
}

/// `Ok` when no Claude Code uses `dir`, else why the folder is kept.
/// `panes`: pane ids by the pid of the pane's program. Blocking.
pub fn check(dir: &Path, panes: &HashMap<u32, String>) -> Result<(), String> {
    let mut found = users(dir, panes)?;
    if found
        .iter()
        .any(|user| user.folder == Folder::Untold || user.just_started)
    {
        // One that is just starting or ending can't be told for a moment.
        std::thread::sleep(SECOND_LOOK);
        found = users(dir, panes)?;
    }
    verdict(&found)
}

fn users(dir: &Path, panes: &HashMap<u32, String>) -> Result<Vec<User>, String> {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .with_user(UpdateKind::Always),
    );
    let me = system
        .process(Pid::from_u32(std::process::id()))
        .ok_or("The processes could not be read; the folder was kept.")?
        .user_id();
    let mut out = Vec::new();
    for (pid, process) in system.processes() {
        let ended = matches!(
            process.status(),
            ProcessStatus::Zombie | ProcessStatus::Dead
        );
        if process.thread_kind().is_some() || ended {
            continue;
        }
        let cmd: Vec<String> = process
            .cmd()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let exe = process.exe().map(|exe| exe.to_string_lossy());
        let script = runs_script_claude(&cmd);
        let starter = starts_on(&cmd, dir);
        let folder = if starter {
            Folder::This
        } else if (script || claude_code(&process.name().to_string_lossy(), &cmd, exe.as_deref()))
            && !desktop_app(&cmd, process.exe())
        {
            folder_of(pid.as_u32(), dir)
        } else {
            continue;
        };
        let pane = pane_of(&system, process, panes);
        let other_user = process.user_id() != me;
        let container = procs::in_container(pid.as_u32());
        if folder == Folder::Untold {
            // Someone else's Claude Code has this folder only when it was
            // given to it: in a pane, in a container (where one's own often
            // runs as root), or maybe where macOS hides whose child it is.
            let elsewhere =
                other_user && pane.is_none() && !container && process.parent().is_some();
            if elsewhere || !procs::exists(pid.as_u32()) {
                continue;
            }
        }
        out.push(User {
            pid: pid.as_u32(),
            shell_script: script && is_shell_name(basename(&cmd[0])),
            starter,
            pane,
            other_user,
            container,
            just_started: process.run_time() < JUST_STARTED_S,
            folder,
        });
    }
    out.sort_by_key(|user| user.pid);
    // macOS hides the environment of its own shells: a script that waits for
    // the Claude Code it started is told by that one.
    let answered: HashSet<u32> = out
        .iter()
        .filter(|user| user.folder != Folder::Untold)
        .filter_map(|user| system.process(Pid::from_u32(user.pid)))
        .flat_map(|process| above(&system, process).skip(1))
        .map(|process| process.pid().as_u32())
        .collect();
    out.retain(|user| {
        user.folder != Folder::Untold || !user.shell_script || !answered.contains(&user.pid)
    });
    Ok(out)
}

/// `cmd` is a shell, or `env`, that is about to start Claude Code on `dir`
/// and goes by its own name until then.
fn starts_on(cmd: &[String], dir: &Path) -> bool {
    let Some(program) = cmd.first() else {
        return false;
    };
    let base = basename(program);
    let dir = dir.to_string_lossy();
    let quoted = shell_quote(&dir);
    // The folder and no other that begins like it (`personal-2`).
    let names_it = |value: &str| {
        let plain = value.trim_start_matches(['\'', '"']);
        value
            .strip_prefix(quoted.as_str())
            .or_else(|| plain.strip_prefix(&*dir))
            .is_some_and(|rest| {
                rest.chars()
                    .next()
                    .is_none_or(|c| c.is_whitespace() || "'\"/;&|)".contains(c))
            })
    };
    (base == "env" || is_shell_name(base))
        && cmd[1..]
            .iter()
            .flat_map(|arg| arg.split("CLAUDE_CONFIG_DIR=").skip(1))
            .any(names_it)
}

/// `cmd` is an interpreter that runs a script called `claude`, which goes by
/// the interpreter's name on macOS (`/bin/sh /usr/local/bin/claude`).
fn runs_script_claude(cmd: &[String]) -> bool {
    let [program, script, ..] = cmd else {
        return false;
    };
    let base = basename(program).to_lowercase();
    let interpreter = is_shell_name(&base)
        || matches!(
            base.as_str(),
            "node" | "nodejs" | "bun" | "deno" | "ruby" | "perl"
        )
        || base.starts_with("python");
    interpreter && basename(script) == "claude"
}

/// The process is Claude's desktop app or one of its helpers, which don't
/// show their folder: `exe` is the app's on macOS (the Claude Code it brings
/// is a `claude.app`, in lower case), or Electron's by the data file beside
/// it. On Linux these write their command line over with one string, their
/// environment with it, and a helper hides `exe` too. Electron can also run a
/// script, Claude Code's for one: its arguments or its title then say so.
fn desktop_app(cmd: &[String], exe: Option<&Path>) -> bool {
    let helper = cmd.first().is_some_and(|line| line.contains(" --type="));
    let app = exe.is_some_and(|exe| {
        exe.to_string_lossy().contains("/Claude.app/Contents/")
            || exe.with_file_name("icudtl.dat").is_file()
    });
    let no_script = cmd.split_first().is_none_or(|(program, args)| {
        program.contains('/') && args.iter().all(|arg| arg.starts_with('-'))
    });
    helper || (app && no_script)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn folder_of(pid: u32, dir: &Path) -> Folder {
    let on_it = claude_folder_now(pid).and_then(|folder| {
        if procs::has_own_files(pid)? {
            on_it_there(pid, &folder, dir)
        } else {
            on_it(&folder, dir)
        }
    });
    match on_it {
        Some(true) => Folder::This,
        Some(false) => Folder::Other,
        None => Folder::Untold,
    }
}

/// `folder` is `dir` or inside it; `None` when the disk doesn't say.
fn on_it(folder: &Path, dir: &Path) -> Option<bool> {
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let inside = || Some(real(folder)?.starts_with(real(dir)?));
    Some(same_dir_if_known(folder, dir)? || inside().unwrap_or(false))
}

/// [`on_it`] for a process that has files of its own, as in a container: the
/// folder may have another path there, and another folder may have its path.
fn on_it_there(pid: u32, folder: &Path, dir: &Path) -> Option<bool> {
    let wanted = match std::fs::metadata(dir) {
        Ok(meta) => (meta.dev(), meta.ino()),
        // Nothing is left to delete.
        Err(error) => return (error.kind() == ErrorKind::NotFound).then_some(false),
    };
    for path in folder.ancestors() {
        match procs::file_seen_by(pid, path) {
            Ok(found) if found == wanted => return Some(true),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some(false)
}

/// `process` and those it runs under, nearest first.
fn above<'a>(system: &'a System, process: &'a Process) -> impl Iterator<Item = &'a Process> {
    std::iter::successors(Some(process), move |process| {
        system.process(process.parent()?)
    })
    // A process tree is never this deep; a loop in a racing read ends here.
    .take(64)
}

fn pane_of(system: &System, process: &Process, panes: &HashMap<u32, String>) -> Option<String> {
    above(system, process).find_map(|process| panes.get(&process.pid().as_u32()).cloned())
}

fn verdict(users: &[User]) -> Result<(), String> {
    const KEEP: &str = "or remove the account and keep its folder.";
    let on = |folder: Folder| users.iter().filter(move |user| user.folder == folder);
    let panes: BTreeSet<&str> = on(Folder::This)
        .filter(|user| !user.starter)
        .filter_map(|user| user.pane.as_deref())
        .collect();
    match panes.len() {
        0 => {}
        1 => {
            return Err(format!(
                "1 Claude Code pane still runs on it: move or close it first, {KEEP}"
            ));
        }
        count => {
            return Err(format!(
                "{count} Claude Code panes still run on it: move or close them first, {KEEP}"
            ));
        }
    }
    let whose = |user: &User| match user.other_user {
        true => "Another user's Claude Code",
        false => "Claude Code",
    };
    if let Some(user) = on(Folder::This).find(|user| !user.starter) {
        let place = if user.container {
            " in a container"
        } else {
            ""
        };
        return Err(format!(
            "{} still runs on it{place} (process {}): end it first, {KEEP}",
            whose(user),
            user.pid
        ));
    }
    if let Some(user) = on(Folder::This).next() {
        let place = match &user.pane {
            Some(pane) => format!("in pane {pane}"),
            None => format!("(process {})", user.pid),
        };
        return Err(format!(
            "A shell that starts Claude Code on it is still open {place}: close it first, {KEEP}"
        ));
    }
    if let Some(user) = on(Folder::Untold).next() {
        let place = match &user.pane {
            Some(pane) => format!("in pane {pane}"),
            None if user.container => format!("in a container (process {})", user.pid),
            None => format!("as process {}", user.pid),
        };
        return Err(format!(
            "{} runs {place}, and the worker can't tell on which account: end it first, {KEEP}",
            whose(user)
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(pid: u32, pane: Option<&str>, folder: Folder) -> User {
        User {
            pid,
            shell_script: false,
            starter: false,
            pane: pane.map(str::to_string),
            other_user: false,
            container: false,
            just_started: false,
            folder,
        }
    }

    #[test]
    fn a_folder_goes_only_when_nobody_uses_it() {
        use Folder::{Other, This, Untold};
        assert_eq!(verdict(&[]), Ok(()));
        assert_eq!(
            verdict(&[user(1, Some("%1"), Other), user(2, None, Other)]),
            Ok(())
        );
        let why = |users: &[User]| verdict(users).unwrap_err();
        // Two processes in one pane are one pane.
        let one = why(&[user(1, Some("%1"), This), user(2, Some("%1"), This)]);
        assert!(
            one.starts_with("1 Claude Code pane still runs on it"),
            "{one}"
        );
        let two = why(&[user(1, Some("%1"), This), user(2, Some("%2"), This)]);
        assert!(
            two.starts_with("2 Claude Code panes still run on it"),
            "{two}"
        );
        let outside = why(&[user(1, Some("%1"), Other), user(77, None, This)]);
        assert!(
            outside.contains("still runs on it (process 77)"),
            "{outside}"
        );
        let untold = why(&[user(1, None, Other), user(2, Some("%4"), Untold)]);
        assert!(
            untold.contains("in pane %4") && untold.contains("can't tell"),
            "{untold}"
        );
        let untold = why(&[user(78, None, Untold)]);
        assert!(untold.contains("as process 78"), "{untold}");
    }

    #[test]
    fn a_refusal_says_whose_it_is_and_where() {
        let why = |users: &[User]| verdict(users).unwrap_err();
        let shell = User {
            starter: true,
            ..user(5, None, Folder::This)
        };
        let open = why(std::slice::from_ref(&shell));
        assert!(
            open.starts_with("A shell that starts Claude Code on it is still open (process 5)"),
            "{open}"
        );
        let in_pane = why(&[User {
            starter: true,
            ..user(5, Some("%3"), Folder::This)
        }]);
        assert!(in_pane.contains("is still open in pane %3"), "{in_pane}");
        // The Claude Code it started says more.
        let running = why(&[shell, user(6, None, Folder::This)]);
        assert!(
            running.starts_with("Claude Code still runs on it (process 6)"),
            "{running}"
        );
        let contained = |other_user, folder| User {
            other_user,
            container: true,
            ..user(7, None, folder)
        };
        let mine = why(&[contained(false, Folder::This)]);
        assert!(
            mine.starts_with("Claude Code still runs on it in a container (process 7)"),
            "{mine}"
        );
        let roots = why(&[contained(true, Folder::Untold)]);
        assert!(
            roots.starts_with("Another user's Claude Code runs in a container (process 7)"),
            "{roots}"
        );
    }

    #[test]
    fn the_desktop_app_is_not_claude_code() {
        let app = |cmd: &[&str], exe: &str| {
            let cmd: Vec<String> = cmd.iter().map(|arg| arg.to_string()).collect();
            desktop_app(&cmd, Some(Path::new(exe)))
        };
        let mac = "/Applications/Claude.app/Contents/MacOS/Claude";
        // Another user's: macOS shows no arguments.
        assert!(app(&[], mac));
        assert!(app(&[mac], mac));
        let helper = "/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper";
        assert!(app(&[helper, "--type=gpu-process"], helper));
        // Linux: one string, and Electron's data file beside the program.
        let base =
            std::env::temp_dir().join(format!("tmux-desktop-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("icudtl.dat"), "").unwrap();
        let linux = base.join("claude-desktop").to_string_lossy().into_owned();
        let main = app(&[&format!("{linux} --ozone-platform=x11")], &linux);
        let script = app(&[&linux, "--no-warnings", "/x/claude-code/cli.js"], &linux);
        let titled = app(&["claude"], &linux);
        std::fs::remove_dir_all(&base).unwrap();
        assert!(main);
        assert!(desktop_app(
            &[format!("{linux} --type=renderer --lang=en")],
            None
        ));
        // Claude Code, run by the app's own program or the one it brings.
        assert!(!script && !titled);
        assert!(!app(&[mac, "/x/claude-code/cli.js"], mac));
        assert!(!app(
            &["claude", "--resume"],
            "/Users/me/Library/Application Support/Claude/claude-code/2.1.348/claude.app/Contents/MacOS/claude"
        ));
        assert!(!app(&["/usr/local/bin/claude"], "/usr/local/bin/claude"));
    }

    #[test]
    fn a_folder_inside_the_accounts_folder_uses_it_too() {
        let base =
            std::env::temp_dir().join(format!("tmux-in-use-{}", uuid::Uuid::new_v4().simple()));
        let team = base.join("team");
        std::fs::create_dir_all(team.join("nested")).unwrap();
        std::fs::create_dir_all(base.join("home/projects")).unwrap();
        // A shared item: a link in the folder that leads out of it.
        std::os::unix::fs::symlink(base.join("home/projects"), team.join("projects")).unwrap();
        let found = [
            on_it(&team, &team),
            on_it(&team.join("nested"), &team),
            on_it(&team.join("projects"), &team),
            on_it(&base, &team),
            on_it(&team.join("../home"), &team),
            on_it(&base.join("missing"), &team),
        ];
        std::fs::remove_dir_all(&base).unwrap();
        assert_eq!(found, [true, true, false, false, false, false].map(Some));
    }

    #[test]
    fn a_shell_about_to_start_claude_code_counts() {
        let starts = |cmd: &[&str]| {
            let cmd: Vec<String> = cmd.iter().map(|arg| arg.to_string()).collect();
            starts_on(&cmd, Path::new("/accounts/team"))
        };
        assert!(starts(&[
            "sh",
            "-c",
            "env CLAUDE_CONFIG_DIR=/accounts/team claude"
        ]));
        assert!(starts(&[
            "env",
            "CLAUDE_CONFIG_DIR=/accounts/team",
            "claude"
        ]));
        assert!(starts(&[
            "-zsh",
            "-c",
            "CLAUDE_CONFIG_DIR='/accounts/team' claude"
        ]));
        assert!(!starts(&[
            "env",
            "CLAUDE_CONFIG_DIR=/accounts/other",
            "claude"
        ]));
        assert!(!starts(&[
            "fish",
            "-c",
            "env CLAUDE_CONFIG_DIR=/accounts/team-2 claude"
        ]));
        assert!(!starts(&["ls", "/accounts/team"]));
        assert!(!starts(&[
            "tmux",
            "new",
            "env CLAUDE_CONFIG_DIR=/accounts/team claude"
        ]));
        assert!(!starts(&[]));
    }

    #[test]
    fn a_script_called_claude_is_known_by_its_interpreter() {
        let script = |cmd: &[&str]| {
            let cmd: Vec<String> = cmd.iter().map(|arg| arg.to_string()).collect();
            runs_script_claude(&cmd)
        };
        assert!(script(&["/bin/sh", "/usr/local/bin/claude"]));
        assert!(script(&[
            "/opt/Python.app/Contents/MacOS/Python",
            "/x/claude"
        ]));
        assert!(!script(&["man", "claude"]));
        assert!(!script(&["vim", "/home/dev/claude"]));
        assert!(!script(&["/bin/sh"]));
    }
}
