//! Git for a folder other people and agents write in: a session's workspace,
//! the repositories inside it, this worker's own stores. Such a git reads
//! what it is asked for and starts no program the settings there name: no
//! file watcher, hook, filter, merge driver, diff tool or signature program,
//! and no fetch for an object a partial clone lacks.
//!
//! A git this worker runs by itself gets [`QUIET`] and [`QUIET_ENV`]. A read a
//! page sends through `shell::exec` starts with `--no-optional-locks`: [`look`]
//! finds it and [`quieted`] rewrites it. Filters, merge drivers and hooks have
//! names of their own there, so git is asked for them first ([`listing`]).

use std::collections::BTreeSet;

/// Goes before the subcommand. A submodule or nested repository has settings
/// of its own that these do not reach, so git is kept from working in one.
pub(crate) const QUIET: [&str; 20] = [
    "-c",
    "core.fsmonitor=",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "submodule.recurse=false",
    "-c",
    "status.submoduleSummary=false",
    "-c",
    "diff.submodule=short",
    "-c",
    "log.showSignature=false",
    "-c",
    "gpg.program=gpg",
    "-c",
    "gpg.openpgp.program=gpg",
    "-c",
    "gpg.x509.program=gpgsm",
    "-c",
    "gpg.ssh.program=ssh-keygen",
];

/// Nothing is fetched to answer a read. git before 2.45 does not know the
/// first; no transport is called `none`, so the second stops it there.
pub(crate) const QUIET_ENV: [(&str, &str); 2] =
    [("GIT_NO_LAZY_FETCH", "1"), ("GIT_ALLOW_PROTOCOL", "none")];

/// Subcommands that change files, commits or refs, or talk to a remote. They
/// need the repository's filters, hooks and transport, so they run as they are
/// whatever flags they carry; so do the few that are there to start a program,
/// or take no flag that keeps them from it, or that git lets an alias replace.
/// Any other counts as a read.
const AS_GIVEN: [&str; 42] = [
    "add",
    "am",
    "apply",
    "archive",
    "bisect",
    "branch",
    "checkout",
    "checkout-index",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "commit-tree",
    "describe",
    "difftool",
    "fetch",
    "filter-branch",
    "ls-remote",
    "merge",
    "mergetool",
    "mv",
    "notes",
    "pack-redundant",
    "pull",
    "push",
    "range-diff",
    "read-tree",
    "rebase",
    "replay",
    "reset",
    "restore",
    "revert",
    "rm",
    "sparse-checkout",
    "stage",
    "submodule",
    "switch",
    "tag",
    "update-index",
    "update-ref",
    "whatchanged",
    "write-tree",
];

/// Where the subcommand stands in `argv` when it is a read as the pages send
/// it, `git --no-optional-locks ...`; None for any other command.
pub(crate) fn look(argv: &[String]) -> Option<usize> {
    if argv.first()? != "git" || argv.get(1)? != "--no-optional-locks" {
        return None;
    }
    let mut at = 2;
    while argv.get(at)?.starts_with('-') {
        at += match argv[at].as_str() {
            "-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env"
            | "--attr-source" => 2,
            _ => 1,
        };
    }
    let next = argv.get(at + 1).map(String::as_str);
    let as_given = match argv[at].as_str() {
        "stash" => next != Some("list"),
        "worktree" => next != Some("list"),
        // `-w` can stand among other letters, as in `-wt blob`.
        "hash-object" => argv[at..]
            .iter()
            .take_while(|arg| *arg != "--")
            .any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains('w')),
        name => AS_GIVEN.contains(&name),
    };
    (!as_given).then_some(at)
}

/// `argv` up to its subcommand at `at`, quiet.
fn before(argv: &[String], at: usize) -> Vec<String> {
    std::iter::once("git")
        .chain(QUIET)
        .map(str::to_string)
        .chain(argv[1..at].iter().cloned())
        .collect()
}

/// The git that lists the settings [`quieted`] goes by, asked about the same
/// folder as `argv`, each as `<name> LF <value> NUL`. It exits 1 when there
/// are none.
pub(crate) fn listing(argv: &[String], at: usize) -> Vec<String> {
    let names = r"^((filter|merge|hook)\.|submodule\..*\.(url|ignore)$|diff\.ignoresubmodules$)";
    let mut list = before(argv, at);
    list.extend(["config", "-z", "--get-regexp", names].map(str::to_string));
    list
}

/// The git that lists the submodules `.gitmodules` has, when `argv` looks at
/// the files on disk and [`listing`] printed one in use.
pub(crate) fn submodules(argv: &[String], at: usize, listed: &str) -> Option<Vec<String>> {
    let on_disk = matches!(&*argv[at], "status" | "diff" | "diff-index" | "diff-files")
        && !argv.iter().any(|arg| arg == "--no-index");
    if !on_disk || !listed.split('\0').any(|e| e.starts_with("submodule.")) {
        return None;
    }
    let names = r"^submodule\..*\.(path|ignore)$";
    let mut list = before(argv, at);
    list.extend(["config", "--blob=:.gitmodules", "-z", "--get-regexp", names].map(str::to_string));
    Some(list)
}

/// Pathspecs that leave out the submodules set to be ignored altogether, given
/// what [`listing`] and [`submodules`] printed: the flag that keeps git from
/// looking inside a submodule goes over that setting. git takes it from the
/// repository's own settings before `.gitmodules`, and
/// `diff.ignoreSubmodules` where neither has one.
pub(crate) fn left_out(listed: &str, modules: &str) -> Vec<String> {
    let value = |text: &str, key: &str| {
        let mut entries = text.split('\0').rev().filter_map(|e| e.split_once('\n'));
        entries.find_map(|(k, value)| (k == key).then(|| value.to_string()))
    };
    let ignored = |entry: &str| {
        let (key, path) = entry.split_once('\n')?;
        let ignore = format!("{}.ignore", key.strip_suffix(".path")?);
        let ignore = value(listed, &ignore)
            .or_else(|| value(modules, &ignore))
            .or_else(|| value(listed, "diff.ignoresubmodules"));
        (ignore? == "all").then(|| format!(":(exclude,top,literal){path}"))
    };
    modules.split('\0').filter_map(ignored).collect()
}

/// `argv` as a quiet read, given what [`listing`] printed. A merge driver that
/// fails is a conflict, so nothing passes for merged without it.
pub(crate) fn quieted(argv: &[String], at: usize, listed: &str) -> Result<Vec<String>, String> {
    let mut quiet = before(argv, at);
    let mut seen = BTreeSet::new();
    for entry in listed.split('\0') {
        let key = entry.split('\n').next().unwrap_or_default();
        // `filter.<name>.clean`, where the name can hold dots too;
        // `merge.conflictStyle` has none.
        let Some((named, setting)) = key.rsplit_once('.').filter(|(n, _)| n.contains('.')) else {
            continue;
        };
        let off: &[&str] = if named.starts_with("filter.") {
            &["clean=", "smudge=", "process=", "required=false"]
        } else if named.starts_with("hook.") {
            &["enabled=false"]
        } else if setting == "driver" {
            &["driver=false"]
        } else {
            continue;
        };
        if !seen.insert(named) {
            continue;
        }
        // `-c` ends a name at its first `=`, and U+FFFD stands for bytes that
        // were not UTF-8: neither name can be told to git.
        if named.contains(['=', '\u{FFFD}']) {
            return Err(format!(
                "git was not run: this repository's settings have {named:?}, a name that \
                 cannot be switched off for a read"
            ));
        }
        for setting in off {
            quiet.extend(["-c".to_string(), format!("{named}.{setting}")]);
        }
    }

    const DIFF: [&str; 3] = [
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=dirty",
    ];
    let (to, flags): (usize, &[&str]) = match argv[at].as_str() {
        "status" => (at + 1, &DIFF[2..]),
        "diff" | "diff-index" | "diff-files" => (at + 1, &DIFF),
        // Between commits git has no need to look inside a submodule.
        "diff-tree" | "log" | "show" => (at + 1, &DIFF[..2]),
        // Behind its own `list`.
        "stash" => (at + 2, &DIFF[..2]),
        "annotate" | "blame" => (at + 1, &DIFF[1..2]),
        _ => (at, &[]),
    };
    quiet.extend_from_slice(&argv[at..to]);
    quiet.extend(flags.iter().map(|flag| flag.to_string()));
    quiet.extend_from_slice(&argv[to..]);
    Ok(quiet)
}

#[cfg(all(test, unix))]
pub(crate) mod testing {
    use std::path::Path;
    use std::process::{Command, Output};

    /// Programs for a repository's settings to name. Each one leaves a note
    /// when it runs.
    pub(crate) struct Programs(tempfile::TempDir);

    impl Programs {
        pub(crate) fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        /// The path of a program that notes it ran and then does `then`.
        pub(crate) fn add(&self, name: &str, then: &str) -> String {
            use std::os::unix::fs::PermissionsExt;
            let path = self.0.path().join(name);
            let note = self.0.path().join(format!("{name}.ran"));
            let script = format!("#!/bin/sh\n: > '{}'\n{then}\n", note.display());
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path.to_str().unwrap().to_string()
        }

        /// The programs that ran since the last call.
        pub(crate) fn ran(&self) -> Vec<String> {
            let mut ran = Vec::new();
            for entry in std::fs::read_dir(self.0.path()).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "ran") {
                    std::fs::remove_file(&path).unwrap();
                    ran.push(path.file_stem().unwrap().to_str().unwrap().to_string());
                }
            }
            ran.sort();
            ran
        }
    }

    /// The developer's own settings out of the way, and a fixed identity.
    pub(crate) const ENV: [(&str, &str); 6] = [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "t"),
        ("GIT_AUTHOR_EMAIL", "t@t"),
        ("GIT_COMMITTER_NAME", "t"),
        ("GIT_COMMITTER_EMAIL", "t@t"),
    ];

    /// Plain git, whatever it answers.
    pub(crate) fn plain(dir: &Path, args: &[&str], stdin: &str) -> Output {
        use std::io::Write;
        let mut child = Command::new("git")
            .current_dir(dir)
            .args(args)
            .envs(ENV)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // One that does not read its input may be gone already.
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        child.wait_with_output().unwrap()
    }

    /// Plain git that has to work, for setting a test up.
    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        let out = plain(dir, args, "");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A repository at `dir` with one commit of `files`.
    pub(crate) fn repository(dir: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        for (name, body) in files {
            std::fs::write(dir.join(name), body).unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "one"]);
    }

    /// A clone of `origin` at `dir` that holds commits only, with its index
    /// filled, and with `fetch` as what it would fetch the rest through.
    pub(crate) fn partial_clone(origin: &Path, dir: &Path, fetch: &str) {
        git(origin, &["config", "uploadpack.allowFilter", "true"]);
        git(origin, &["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let url = format!("file://{}", origin.display());
        let clone = ["clone", "-q", "--no-checkout", "--filter=tree:0", &url];
        git(origin, &[&clone[..], &[dir.to_str().unwrap()]].concat());
        git(dir, &["config", "remote.origin.uploadpack", fetch]);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::testing::{ENV, Programs, git, partial_clone, plain, repository};
    use super::*;
    use crate::config::{EnvConfig, ShellConfig};
    use crate::exec::policy::ExecOverrides;
    use crate::exec::{ExecOutcome, run_to_completion};
    use std::path::{Path, PathBuf};

    /// `git <args>` the way `shell::exec` runs it for a page.
    async fn exec(dir: &Path, args: &[&str], stdin: &str) -> Result<ExecOutcome, String> {
        let mut cfg = ShellConfig {
            env: EnvConfig::inherit_all(),
            max_output_bytes: 1 << 20,
            ..Default::default()
        };
        cfg.compile_denylist().unwrap();
        let mut env: std::collections::BTreeMap<String, String> = ENV
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        // The usual gpg keeps out of the developer's own keyring.
        env.insert("GNUPGHOME".into(), dir.join(".git").display().to_string());
        let overrides = ExecOverrides {
            cwd: Some(dir.to_path_buf()),
            env: Some(env),
            stdin: Some(stdin.to_string()),
            ..Default::default()
        };
        let argv: Vec<String> = std::iter::once("git")
            .chain(args.iter().copied())
            .map(str::to_string)
            .collect();
        run_to_completion(&argv, &cfg, 20_000, &overrides).await
    }

    /// A folder whose settings, and those of a repository inside it, name a
    /// program wherever git takes one for a read.
    fn folder(at: &Path, programs: &Programs) -> PathBuf {
        let root = at.join("work");
        let attributes = "*.one filter=one\n*.two filter=two\n*.conv diff=conv\n\
                          *.tool diff=tool\n*.drv merge=drv\n";
        repository(
            &root,
            &[
                (".gitattributes", attributes),
                ("a.one", "body\n"),
                ("a.two", "body\n"),
                ("a.conv", "body\n"),
                ("a.tool", "body\n"),
                ("a.drv", "body\n"),
                ("a.txt", "body\n"),
                ("same.txt", "body\n"),
            ],
        );
        let inner = root.join("inner");
        repository(
            &inner,
            &[(".gitattributes", "* filter=in\n"), ("b.txt", "body\n")],
        );
        git(&root, &["add", "inner"]);
        git(&root, &["commit", "-q", "-m", "inner"]);
        for (branch, body) in [("side", "side\n"), ("main", "main\n")] {
            if branch == "side" {
                git(&root, &["switch", "-q", "-c", branch]);
            } else {
                git(&root, &["switch", "-q", branch]);
            }
            std::fs::write(root.join("a.drv"), body).unwrap();
            git(&root, &["commit", "-q", "-m", branch, "a.drv"]);
        }
        let head = git(&root, &["cat-file", "commit", "HEAD"]);
        let (header, message) = head.split_once("\n\n").unwrap();
        let signed = format!(
            "{header}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n -----END PGP SIGNATURE-----\
             \n\n{message}\n"
        );
        let write = ["hash-object", "-t", "commit", "-w", "--stdin"];
        let signed = plain(&root, &write, &signed);
        let signed = String::from_utf8(signed.stdout).unwrap();
        git(&root, &["update-ref", "refs/heads/signed", signed.trim()]);

        let set = |dir: &Path, key: &str, value: &str| git(dir, &["config", key, value]);
        let watcher = "printf '1\\0/\\0'";
        set(&inner, "core.fsmonitor", &programs.add("in-watch", watcher));
        set(&inner, "filter.in.clean", &programs.add("in-clean", "cat"));
        set(&inner, "diff.external", &programs.add("in-diff", ""));
        std::fs::write(inner.join("b.txt"), "edit\n").unwrap();

        set(&root, "core.fsmonitor", &programs.add("watch", watcher));
        set(&root, "filter.one.clean", &programs.add("clean", "cat"));
        set(&root, "filter.two.process", &programs.add("process", ""));
        set(&root, "filter.one.required", "true");
        set(&root, "diff.external", &programs.add("external", ""));
        set(
            &root,
            "diff.conv.textconv",
            &programs.add("conv", "cat \"$1\""),
        );
        set(&root, "diff.tool.command", &programs.add("tool", ""));
        set(&root, "merge.drv.driver", &programs.add("driver", ""));
        set(&root, "gpg.program", &programs.add("gpg", "exit 1"));
        set(&root, "hook.named.event", "post-index-change");
        set(&root, "hook.named.command", &programs.add("named-hook", ""));
        let hook = root.join(".git/hooks/post-index-change");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(programs.add("hook", ""), hook).unwrap();
        set(&root, "diff.submodule", "diff");
        set(&root, "status.submoduleSummary", "true");
        set(&root, "log.showSignature", "true");
        set(&root, "submodule.recurse", "true");
        for name in ["a.one", "a.two", "a.conv", "a.tool", "a.txt"] {
            std::fs::write(root.join(name), "edit\n").unwrap();
        }
        programs.ran();
        root
    }

    /// The arguments are the ones the pages send. Each starts at least one of
    /// the folder's programs under plain git, and none through this worker.
    #[tokio::test]
    async fn a_read_runs_no_program_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let programs = Programs::new();
        let root = folder(dir.path(), &programs);
        let flag = "--no-optional-locks";
        let watch_off = "core.fsmonitor=false";
        #[rustfmt::skip]
        let reads: [&[&str]; 18] = [
            &[flag, "status", "--porcelain=v1", "-z", "--branch", "--no-ahead-behind",
              "--untracked-files=all", "--renames", "--", "."],
            &[flag, "status", "--porcelain", "--untracked-files=no"],
            &[flag, "diff", "--no-ext-diff", "--name-status", "-z", "--find-renames", "HEAD", "--", "."],
            &[flag, "diff", "--no-ext-diff", "--find-renames", "-U3", "HEAD", "--", "a.conv"],
            &[flag, "diff", "HEAD", "--relative", "-M", "--binary", "--no-color", "--no-ext-diff",
              "--no-textconv", "--", "a.one"],
            &[flag, "diff", "HEAD", "--relative", "-M", "--binary", "--no-color", "--no-ext-diff",
              "--no-textconv", "--", "inner"],
            &[flag, "diff", "HEAD", "--", "a.tool", "a.txt"],
            &[flag, "diff", "--no-index", "--no-ext-diff", "--", "/dev/null", "a.conv"],
            &[flag, "hash-object", "--", "a.one"],
            &[flag, "log", "-p", "-1", "--", "a.conv"],
            &[flag, "log", "-1", "--no-color", "--no-show-signature", "--format=%G?",
              "--end-of-options", "signed", "--"],
            &[flag, "-c", "merge.default=text", "merge-tree", "--write-tree", "main", "side"],
            // The console's side panel.
            &[flag, "-c", watch_off, "status", "--porcelain=v1", "--branch", "--untracked-files=all"],
            &[flag, "-c", watch_off, "diff", "HEAD", "--numstat"],
            &[flag, "annotate", "a.conv"],
            // The commit that added the repository inside.
            &[flag, "log", "-p", "--", "inner", "a.conv"],
            // The GitHub page. The second commit from here added the files.
            &[flag, "log", "--all", "--format=%H%x1f%P%x1f%D%x1f%an%x1f%ct%x1f%s", "--max-count=300"],
            &[flag, "show", "--stat", "--patch", "--no-color", "HEAD~2"],
        ];
        // A file with another date and the same body: git notes that down in
        // the index, and tells a hook.
        let mut date = std::time::SystemTime::UNIX_EPOCH;
        let mut touch = || {
            date += std::time::Duration::from_secs(1_000);
            let file = std::fs::File::options()
                .write(true)
                .open(root.join("same.txt"));
            file.unwrap().set_modified(date).unwrap();
        };
        let mut started = std::collections::BTreeSet::new();
        for args in reads {
            touch();
            plain(&root, args, "");
            let ran = programs.ran();
            assert!(!ran.is_empty(), "plain git {args:?}");
            started.extend(ran);
            touch();
            let out = exec(&root, args, "").await.unwrap();
            assert_eq!(programs.ran(), Vec::<String>::new(), "{args:?}: {out:?}");
        }
        // A git that does not know hooks with a name leaves that one alone.
        started.remove("named-hook");
        let all =
            "clean conv driver external gpg hook in-clean in-diff in-watch process tool watch";
        assert!(started.iter().eq(all.split(' ')), "{started:?}");

        let status = exec(&root, reads[0], "").await.unwrap();
        let changes = exec(&root, reads[2], "").await.unwrap();
        for name in ["a.one", "a.two", "a.conv", "a.tool", "a.txt"] {
            assert!(
                status.stdout.contains(&format!(" M {name}\0")),
                "{status:?}"
            );
            assert!(
                changes.stdout.contains(&format!("M\0{name}\0")),
                "{changes:?}"
            );
        }
        let merged = exec(&root, reads[11], "").await.unwrap();
        assert_eq!(
            merged.exit_code,
            Some(1),
            "a conflict, not a merge: {merged:?}"
        );

        // Asked about another folder, the names are that folder's.
        let there = [flag, "-C", root.to_str().unwrap(), "status", "--porcelain"];
        plain(dir.path(), &there, "");
        assert!(!programs.ran().is_empty());
        let out = exec(dir.path(), &there, "").await.unwrap();
        assert_eq!(out.exit_code, Some(0), "{out:?}");
        assert_eq!(programs.ran(), Vec::<String>::new());
    }

    /// The log of one file in a clone that holds commits only.
    #[tokio::test]
    async fn a_read_of_a_partial_clone_fetches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let programs = Programs::new();
        let (origin, clone) = (dir.path().join("origin"), dir.path().join("clone"));
        repository(&origin, &[("a.txt", "body\n")]);
        partial_clone(&origin, &clone, &programs.add("fetch", "exit 1"));
        #[rustfmt::skip]
        let log = [
            "--no-optional-locks", "-c", "log.follow=false", "log", "--stdin", "--topo-order",
            "--no-color", "--no-show-signature", "--format=%H", "--skip=0", "--max-count=10",
            "--parents", "--", ":(top,literal)a.txt",
        ];
        let tips = format!("{}\n", git(&clone, &["rev-parse", "HEAD"]));
        programs.ran();
        plain(&clone, &log, &tips);
        assert_eq!(programs.ran(), ["fetch"]);
        let out = exec(&clone, &log, &tips).await.unwrap();
        assert_eq!(programs.ran(), Vec::<String>::new());
        assert_ne!(out.exit_code, Some(0), "git says what is missing: {out:?}");

        // Nor to learn which submodules are ignored.
        let missing = format!("100644,{},.gitmodules", "1".repeat(40));
        git(&clone, &["update-index", "--add", "--cacheinfo", &missing]);
        git(&clone, &["config", "submodule.sub.url", "x"]);
        exec(&clone, &["--no-optional-locks", "status"], "")
            .await
            .unwrap();
        assert_eq!(programs.ran(), Vec::<String>::new());
    }

    /// With no edits inside the submodules, a read says what plain git does.
    #[tokio::test]
    async fn a_read_goes_by_what_a_submodule_is_set_to_ignore() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, root) = (dir.path().join("lib"), dir.path().join("work"));
        repository(&lib, &[("l.txt", "body\n")]);
        repository(&root, &[("a.txt", "body\n")]);
        let file = "protocol.file.allow=always";
        let url = lib.to_str().unwrap();
        for name in ["floats", "other"] {
            git(
                &root,
                &["-c", file, "submodule", "--quiet", "add", url, name],
            );
        }
        let ignore = "submodule.floats.ignore";
        git(&root, &["config", "-f", ".gitmodules", ignore, "all"]);
        git(&root, &["add", ".gitmodules"]);
        git(&root, &["commit", "-q", "-m", "submodules"]);
        let commit = ["commit", "-q", "--allow-empty", "-m", "new"];
        git(&root.join("floats"), &commit);
        // A commit that records it, for the log.
        git(&root, &["add", "-f", "floats"]);
        git(&root, &["commit", "-q", "-m", "floats"]);
        git(&root.join("floats"), &commit);
        git(&root.join("other"), &commit);
        std::fs::write(root.join("a.txt"), "edit\n").unwrap();
        let folder = root.join("folder");
        std::fs::create_dir(&folder).unwrap();

        let flag = "--no-optional-locks";
        let status = [flag, "status", "--porcelain"];
        let reads: [&[&str]; 6] = [
            &status,
            &[flag, "status", "--porcelain", "--", "."],
            &[flag, "diff", "HEAD", "--numstat"],
            &[flag, "diff", "HEAD", "--name-status", "--", ":/"],
            &[flag, "diff", "--name-only", "HEAD~1", "HEAD"],
            &[flag, "log", "--format=%s", "--name-only"],
        ];
        for (key, value, shown) in [
            // Only what `.gitmodules` says.
            ("test.none", "x", " M a.txt\n M other\n"),
            (ignore, "none", " M a.txt\n M floats\n M other\n"),
            ("diff.ignoreSubmodules", "all", " M a.txt\n"),
        ] {
            git(&root, &["config", key, value]);
            for cwd in [&root, &folder] {
                for args in reads {
                    let plain = plain(cwd, args, "").stdout;
                    let out = exec(cwd, args, "").await.unwrap();
                    let what = format!("{key}={value} {args:?}");
                    assert_eq!(out.stdout, String::from_utf8(plain).unwrap(), "{what}");
                }
            }
            let out = exec(&root, &status, "").await.unwrap();
            assert_eq!(out.stdout, shown, "{key}={value}");
            git(&root, &["config", "--unset", key]);
        }
    }

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn only_flagged_reads_are_changed() {
        for (args, at) in [
            (&["git", "--no-optional-locks", "status"][..], Some(2)),
            (
                &[
                    "git",
                    "--no-optional-locks",
                    "-c",
                    "a.b=c",
                    "-C",
                    "x",
                    "log",
                ],
                Some(6),
            ),
            (&["git", "--no-optional-locks", "stash", "list"], Some(2)),
            // Not `-w`: a file of that name.
            (
                &["git", "--no-optional-locks", "hash-object", "--", "-w"],
                Some(2),
            ),
            (&["git", "status"], None),
            (
                &["git", "-c", "a.b=c", "--no-optional-locks", "status"],
                None,
            ),
            (&["git", "--no-optional-locks"], None),
            (&["ls", "--no-optional-locks", "status"], None),
            (&["git", "--no-optional-locks", "add", "-A"], None),
            (&["git", "--no-optional-locks", "commit", "-m", "x"], None),
            (&["git", "--no-optional-locks", "reset", "--hard"], None),
            (&["git", "--no-optional-locks", "stash", "push"], None),
            (&["git", "--no-optional-locks", "stash", "show"], None),
            (&["git", "--no-optional-locks", "archive", "HEAD"], None),
            (&["git", "--no-optional-locks", "describe", "--dirty"], None),
            (&["git", "--no-optional-locks", "whatchanged", "-p"], None),
            (&["git", "--no-optional-locks", "pack-redundant"], None),
            (
                &["git", "--no-optional-locks", "worktree", "add", "x"],
                None,
            ),
            (
                &[
                    "git",
                    "--no-optional-locks",
                    "hash-object",
                    "-wt",
                    "blob",
                    "x",
                ],
                None,
            ),
            (&[], None),
        ] {
            assert_eq!(look(&argv(args)), at, "{args:?}");
        }
    }

    #[test]
    fn every_name_is_switched_off_once() {
        let read = argv(&["git", "--no-optional-locks", "stash", "list", "-p"]);
        let listed = "filter.a.b.clean\0filter.a.b.smudge\0merge.conflictstyle\0merge.m.name\0\
                      merge.m.driver\0hook.h.command\0hook.h.event\0";
        let quiet = quieted(&read, 2, listed).unwrap();
        let own = 1 + QUIET.len();
        #[rustfmt::skip]
        let expected = [
            "--no-optional-locks",
            "-c", "filter.a.b.clean=", "-c", "filter.a.b.smudge=",
            "-c", "filter.a.b.process=", "-c", "filter.a.b.required=false",
            "-c", "merge.m.driver=false", "-c", "hook.h.enabled=false",
            "stash", "list", "--no-ext-diff", "--no-textconv", "-p",
        ];
        assert_eq!(quiet[own..], expected);
        let read = argv(&["git", "--no-optional-locks", "log", "-p"]);
        let quiet = quieted(&read, 2, "").unwrap();
        assert_eq!(quiet[own + 2..], ["--no-ext-diff", "--no-textconv", "-p"]);
        for listed in ["filter.a=b.clean\0", "hook.a\u{FFFD}.command\0"] {
            assert!(quieted(&read, 2, listed).is_err(), "{listed}");
        }
    }

    /// One command cannot switch such a name off, so git is not run.
    #[tokio::test]
    async fn a_read_says_which_name_keeps_it_from_running() {
        let dir = tempfile::tempdir().unwrap();
        let programs = Programs::new();
        repository(dir.path(), &[("a.txt", "body\n")]);
        let config = format!(
            "[filter \"a=b\"]\n\tclean = {}\n",
            programs.add("clean", "cat")
        );
        let path = dir.path().join(".git/config");
        let before = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, before + &config).unwrap();
        std::fs::write(dir.path().join(".gitattributes"), "* filter=a=b\n").unwrap();
        std::fs::write(dir.path().join("a.txt"), "edit\n").unwrap();
        let read = ["--no-optional-locks", "status", "--porcelain"];
        plain(dir.path(), &read, "");
        assert_eq!(programs.ran(), ["clean"]);
        let error = exec(dir.path(), &read, "").await.unwrap_err();
        assert!(error.contains("filter.a=b"), "{error}");
        assert_eq!(programs.ran(), Vec::<String>::new());
    }
}
