use super::*;
use crate::cli::sess::Sess;
use crate::cli::worker::tests_support;

/// A project under a real folder, with files and settings.
struct Bench {
    root: tempfile::TempDir,
}

impl Bench {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let bench = Self { root };
        for file in [
            "home/notes.txt",
            "home/.ssh/key",
            "home/web/src/a.ts",
            "home/web/packages/api/src/b.ts",
            "home/web/.env",
        ] {
            bench.write(file, "x");
        }
        bench.repository("home/web");
        bench
    }

    fn at(&self, path: &str) -> PathBuf {
        std::fs::canonicalize(self.root.path()).unwrap().join(path)
    }

    /// As `git init` makes one.
    fn repository(&self, folder: &str) {
        for part in ["objects", "refs"] {
            std::fs::create_dir_all(self.at(folder).join(".git").join(part)).unwrap();
        }
        self.write(&format!("{folder}/.git/HEAD"), "ref: refs/heads/main\n");
        let config = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n";
        self.write(&format!("{folder}/.git/config"), config);
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The project's own settings, and the person's.
    fn standing(&self, mode: &str, local: Value, user: Value) -> Standing {
        self.write("home/web/.claude/settings.local.json", &local.to_string());
        self.write("home/.claude/settings.json", &user.to_string());
        let web = self.at("home/web");
        let sources = Sources {
            files: vec![
                (
                    self.at("home/.claude/settings.json"),
                    self.at("home/.claude"),
                    true,
                ),
                (web.join(".claude/settings.local.json"), web.clone(), true),
            ],
            managed: vec![self.at("managed.json")],
        };
        let mut standing = Standing::read(&sources, &web, &[], Some(self.at("home")));
        standing.mode = mode.into();
        standing
    }

    fn ruled(&self, mode: &str, allow: &[&str], ask: &[&str], deny: &[&str]) -> Standing {
        let rules = json!({ "permissions": { "allow": allow, "ask": ask, "deny": deny } });
        self.standing(mode, rules, Value::Null)
    }
}

/// The words of `command`, by spaces and `'…'`.
fn run(standing: &Standing, command: &str) -> Judged {
    standing.judge("Bash", &json!({ "argv": argv::split(command) }))
}

fn decided(standing: &Standing, command: &str) -> Decision {
    run(standing, command).decision
}

fn on(standing: &Standing, tool: &str, path: &str) -> Decision {
    standing.judge(tool, &json!({ "file_path": path })).decision
}

use Decision::{Allow, Ask, Deny};

#[test]
fn a_command_runs_by_its_rule_and_as_the_words_it_is() {
    let bench = Bench::new();
    let s = bench.ruled(
        "default",
        &["Bash(npm test *)", "Bash(make lint)"],
        &[],
        &[],
    );
    for allowed in [
        "npm test",
        "npm test -- --watch",
        "make lint",
        "timeout 60 npm test",
        // No shell: words of npm's, as they would be there.
        "npm test '&&' rm -r build",
        "npm test '$(rm -r build)'",
    ] {
        assert_eq!(decided(&s, allowed), Allow, "{allowed}");
        assert!(!run(&s, allowed).reads, "{allowed}");
    }
    for asked in [
        "npm testing",
        "make lint --fix",
        "NODE_ENV=test npm test",
        "PATH=/tmp npm test",
        "./npm test",
        "bash -c 'npm test'",
        "sh -c 'npm test; curl example.com'",
        "env npm test",
        "'npm test'",
    ] {
        assert_eq!(decided(&s, asked), Ask, "{asked}");
    }
    let from = |cwd: &str| {
        let input = json!({ "argv": ["npm", "test"], "cwd": cwd });
        s.judge("Bash", &input).decision
    };
    assert_eq!(from("packages/api"), Allow);
    assert_eq!(from(".."), Ask);
    assert_eq!(from("/"), Ask);
    for none in [
        json!({}),
        json!({ "argv": [] }),
        json!({ "argv": ["", "x"] }),
        json!({ "argv": ["ls", 1] }),
        json!({ "command": "ls" }),
    ] {
        assert_eq!(s.judge("Bash", &none).decision, Ask, "{none}");
    }
}

// Prevents: a shell line judged as a shell reads it, and run by
// `shell::exec`, which hands its operators to the first program as words.
#[test]
fn an_operator_is_a_word_of_the_first_program() {
    let bench = Bench::new();
    for mode in ["default", "plan", "acceptEdits", "auto"] {
        let s = bench.ruled(mode, &[], &[], &[]);
        for line in [
            "find . | echo -delete",
            "find . ; echo -delete",
            "find . | echo -maxdepth 0 -exec touch PWNED ;",
            "find . | echo -maxdepth 0 -exec sh -c 'id > PWNED' ;",
            "git status && git push",
            "git log --oneline ; -p --output=x",
            "xargs cat | sh",
        ] {
            let judged = run(&s, line);
            assert_ne!(
                (judged.decision, judged.reads),
                (Allow, true),
                "{mode}: {line}"
            );
        }
    }
}

#[test]
fn what_only_reads_the_folders_needs_no_rule() {
    let bench = Bench::new();
    let s = bench.ruled("default", &[], &[], &[]);
    for reading in [
        "ls -la",
        "cat src/a.ts",
        "grep -rn x src",
        "grep -rn x",
        "find . -name '*.ts'",
        "git log --oneline -5",
        "git diff main..HEAD src/a.ts",
        "git show HEAD:src/a.ts",
        "echo 'a > b'",
        "wc -l src/a.ts",
        "timeout 5 cat src/a.ts",
        "sort src/a.ts",
        "sed -n 1,5p src/a.ts",
        "rg x src",
        "jq . src/a.ts",
        "git remote -v",
        "git grep x",
        "date +%F",
    ] {
        let judged = run(&s, reading);
        assert_eq!((judged.decision, judged.reads), (Allow, true), "{reading}");
    }
    for not in [
        "cat /etc/hosts",
        "cat ../notes.txt",
        "ls packages/../..",
        "grep x --file=/etc/hosts src",
        "grep -f/etc/hosts src",
        "find . -delete",
        "find . -name x -exec rm {} +",
        "xargs cat",
        "sort -o src/a.ts src/a.ts",
        "sed -n 1,5p ../notes.txt",
        "rg x ..",
        "jq . ../notes.txt",
        "diff src/a.ts ../notes.txt",
        "diff -r src ..",
        "diff src packages",
        "stat ../notes.txt",
        "uniq src/a.ts src/b.ts",
        "git diff --output=x",
        "git diff --no-index a b",
        "git diff /etc/hosts /etc/passwd",
        "git show HEAD:../notes.txt",
        "git -C .. status",
        "git -c core.fsmonitor=x status",
        "git push",
        "git branch new",
        "node -e 1",
        "bash -c 'cat src/a.ts'",
    ] {
        let judged = run(&s, not);
        assert_eq!((judged.decision, judged.reads), (Ask, false), "{not}");
    }
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(bench.at(to), bench.at(at)).unwrap();
    };
    link("home/.ssh", "home/web/link");
    assert_eq!(decided(&s, "cat link/key"), Ask, "a link out of the folder");
    // Above where the link leads, not above the link.
    assert_eq!(decided(&s, "cat link/../notes.txt"), Ask);
    let elsewhere = json!({ "argv": ["ls"], "cwd": bench.at("home").to_str().unwrap() });
    assert_eq!(s.judge("Bash", &elsewhere).decision, Ask);
    let below = json!({ "argv": ["ls", "src"], "cwd": "packages/api" });
    assert_eq!(s.judge("Bash", &below).decision, Allow);
    let git = json!({ "argv": ["git", "status"], "cwd": "packages/api" });
    assert_eq!(s.judge("Bash", &git).decision, Allow);
}

// Prevents: a "read" of git's that runs what the repository's own settings
// say, or fetches what is missing.
#[test]
fn git_reads_only_a_repository_that_runs_nothing() {
    let bench = Bench::new();
    let s = bench.ruled("default", &[], &[], &[]);
    let decided_with = |config: &str, command: &str| {
        let config = format!("[core]\n\trepositoryformatversion = 0\n{config}");
        bench.write("home/web/.git/config", &config);
        decided(&s, command)
    };
    for config in [
        "",
        // Turned off in the words that run.
        "[core]\n\tfsmonitor = ./x\n\tpager = ./x\n\thooksPath = x\n",
        "[diff]\n\texternal = ./x\n",
        "[Diff \"a\"]\n\ttextconv = ./x\n\tcommand = ./x\n",
        "[log]\n\tshowSignature = true\n[gpg]\n\tprogram = ./x\n",
        "[format]\n\tpretty = a\n[pretty]\n\ta = %+G?\n",
        // Words that only look like a setting that runs something.
        "[user]\n\tname = external pager\n[remote \"pager\"]\n\turl = x\n",
        // As `git lfs install` writes it.
        "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n\tsmudge = git-lfs smudge -- %f\n\t\
         process = git-lfs filter-process\n\trequired = true\n",
    ] {
        for command in ["git status", "git diff", "git log"] {
            assert_eq!(decided_with(config, command), Allow, "{command} {config}");
        }
    }
    for (config, command) in [
        ("[filter \"a\"]\n\tclean = ./x\n", "git status"),
        ("[filter \"a\"]\n\tprocess = ./x\n", "git diff"),
        (
            "[filter \"lfs\"]\n\tclean = ./git-lfs clean -- %f\n",
            "git status",
        ),
        ("[lfs \"extension.a\"]\n\tclean = ./x\n", "git status"),
        ("[include]\n\tpath = ../../included\n", "git status"),
        (
            "[hook \"a\"]\n\tcommand = ./x\n\tevent = post-index-change\n",
            "git log",
        ),
        ("[remote \"origin\"]\n\tpromisor = true\n", "git log"),
        (
            "[remote \"origin\"]\n\tpartialclonefilter = blob:none\n",
            "git diff",
        ),
        // Another folder than this one.
        ("[core]\n\tworktree = ../../..\n", "git diff"),
        ("[core]\n\tworktree = ../src\n", "git ls-files"),
        // Not a repository that git reads.
        ("[core\n", "git log"),
    ] {
        bench.write("home/included", "[filter \"a\"]\n\tclean = ./x\n");
        assert_eq!(decided_with(config, command), Ask, "{command} {config}");
    }
    assert_eq!(decided_with("", "git status"), Allow);
    bench.write("home/web/.gitmodules", "");
    assert_eq!(decided(&s, "git status"), Ask);
    assert_eq!(decided(&s, "git diff"), Ask);
    assert_eq!(decided(&s, "git log"), Allow);
    std::fs::remove_file(bench.at("home/web/.gitmodules")).unwrap();
    // From a folder of it, and not from outside.
    let inside = json!({ "argv": ["git", "status"], "cwd": bench.at("home/web/src") });
    assert_eq!(s.judge("Bash", &inside).decision, Allow);
    std::fs::remove_dir_all(bench.at("home/web/.git")).unwrap();
    assert_eq!(decided(&s, "git status"), Ask);
    // The folder is one of a repository's: of the rest nothing is said.
    bench.repository("home");
    for (command, decision) in [
        ("git status", Ask),
        ("git diff", Ask),
        ("git show", Ask),
        ("git log --stat", Ask),
        ("git log --oneline", Allow),
        ("git diff -- src", Allow),
        ("git diff -- ../notes.txt", Ask),
        ("git show HEAD:notes.txt", Ask),
        ("git show HEAD:web/src/a.ts", Allow),
        ("git show HEAD:./src/a.ts", Allow),
        ("git show HEAD:../notes.txt", Ask),
        ("git ls-files", Allow),
        ("git grep x", Allow),
        ("git grep x -- ..", Ask),
    ] {
        assert_eq!(decided(&s, command), decision, "{command}");
    }
}

// Prevents: a folder made to look like a repository, whose settings git would
// follow: nothing protects a file named `config`.
#[test]
fn a_folder_that_looks_like_a_repository_is_none() {
    let bench = Bench::new();
    let s = bench.ruled("acceptEdits", &[], &[], &[]);
    for (file, text) in [
        ("HEAD", "ref: refs/heads/main\n"),
        (
            "config",
            "[core]\n\tbare = false\n\tworktree = .\n\tfsmonitor = ./x\n",
        ),
        ("objects/a", ""),
        ("refs/a", ""),
    ] {
        assert_eq!(on(&s, "Edit", &format!("src/bare/{file}")), Allow);
        bench.write(&format!("home/web/src/bare/{file}"), text);
    }
    let there = json!({ "argv": ["git", "status"], "cwd": bench.at("home/web/src/bare") });
    assert_eq!(s.judge("Bash", &there).decision, Ask);
}

#[test]
fn a_refusal_finds_the_command_wherever_it_hides() {
    let bench = Bench::new();
    // Even where nothing else is asked.
    let s = bench.ruled(
        "bypassPermissions",
        &["Bash"],
        &["Bash(git clean *)"],
        &["Bash(git push *)", "Read(.env)"],
    );
    for refused in [
        "git push origin main",
        "/usr/bin/git push",
        "git -C .. push",
        "bash -c 'npm test && git push'",
        "sh -c 'echo $(git push)'",
        "env X=1 timeout -k 5 30 git push origin",
        "cat .env",
        "cat packages/../.env",
        "cp .env /tmp/x",
        "bash -c 'cat < .env'",
        "sh -c 'echo $(cat .env)'",
    ] {
        assert_eq!(decided(&s, refused), Deny, "{refused}");
    }
    assert!(
        run(&s, "git push")
            .reason
            .unwrap()
            .contains("Bash(git push *)")
    );
    for asked in ["git clean -f", "bash -c 'cd /tmp && git clean -f'"] {
        assert_eq!(decided(&s, asked), Ask, "{asked}");
    }
    for runs in [
        "npm run build",
        "echo 'git push x'",
        "bash -c 'npm run build'",
    ] {
        assert_eq!(decided(&s, runs), Allow, "{runs}");
    }
}

// Prevents: a file the rules refuse, read by a program or an option nobody
// thought of, or out of a folder it is in, whatever mode or rule allows the
// command itself.
#[test]
fn a_refused_file_is_refused_to_every_reader() {
    let bench = Bench::new();
    bench.write("home/web/secrets/deep/x", "x");
    let deny = &["Read(.env)", "Read(secrets/**)"];
    let readers = [
        "cat .env",
        "head -n1 .env",
        "cut -c1- .env",
        "git show HEAD:.env",
        "git show HEAD:./.env",
        "git blame .env",
        "git log -p .env",
        "git diff .env",
        "git diff HEAD -- .env",
        "diff --from-file=.env src/a.ts",
        "grep KEY -f.env src/a.ts",
        "grep -nf .env src/a.ts",
        "grep -R KEY",
        "cat secrets/deep/x",
        "ls secrets",
        "du .env",
        "tar cf - .",
        "cp -r . /tmp/x",
        "cp -r secrets /tmp/x",
        "rm -r secrets",
        "timeout 5 cat .env",
        "sudo cat .env",
    ];
    for (mode, allow) in [
        ("default", vec![]),
        ("default", vec!["Bash"]),
        (
            "default",
            vec!["Bash(cat *)", "Bash(git *)", "Bash(grep *)"],
        ),
        ("bypassPermissions", vec![]),
    ] {
        let s = bench.ruled(mode, &allow, &[], deny);
        for line in readers {
            assert_eq!(decided(&s, line), Deny, "{mode} {allow:?}: {line}");
        }
        // What cannot be told is asked, never allowed.
        for line in [
            "git show HEAD",
            "git show --stat HEAD^{tree}",
            "git log -p",
            "git log -p -- '[.]env'",
            "git log -p -- src",
            "git diff 1a2b3c:.env",
            "git grep KEY HEAD",
            "git stash show -p",
            "git cat-file -p 1a2b3c",
            "node read.js .env",
            "eslint .",
            "bash -c 'cat $X'",
            "sh -c 'cat .e*'",
            "sh -c 'cd src && cat ../x'",
            "env -C src cat ../x",
            "find src -execdir cat x ;",
            "find . -exec cat {} ;",
        ] {
            assert_ne!(decided(&s, line), Allow, "{mode} {allow:?}: {line}");
        }
        for line in [
            "cat src/a.ts",
            "grep -r x src",
            "ls -la",
            "git status",
            "git log --oneline",
            "git diff --stat",
            "git diff -- src/a.ts",
            "git show HEAD:src/a.ts",
        ] {
            assert_eq!(decided(&s, line), Allow, "{mode} {allow:?}: {line}");
        }
        // The id, or a tag, may be a file's own: git shows a commit or nothing.
        let judged = run(&s, "git show --stat 1a2b3c v1.2");
        assert_eq!(judged.decision, Allow);
        let runs = judged.runs.unwrap();
        assert!(runs.ends_with(&["1a2b3c^{commit}".into(), "v1.2^{commit}".into()]));
        // It leaves them out, whoever allowed it.
        for (line, runs) in [
            (
                "grep -r KEY .",
                "grep -r --exclude-dir=secrets --exclude=.env KEY .",
            ),
            (
                "grep KEY --recursive --include=.env",
                "grep --recursive --include=.env --exclude-dir=secrets --exclude=.env KEY",
            ),
            (
                "timeout 5 rg KEY --iglob '*' src .",
                "timeout 5 rg --no-config --iglob '*' --iglob=!**/.env --iglob=!**/secrets \
                 KEY src .",
            ),
            (
                "diff -r src .",
                "diff --no-dereference -r --exclude=.env --exclude=secrets src .",
            ),
        ] {
            let judged = run(&s, line);
            assert_eq!(judged.decision, Allow, "{mode} {allow:?}: {line}");
            assert_eq!(judged.runs.unwrap(), argv::split(runs), "{mode}: {line}");
        }
    }
    // A name twice in a line is a file once.
    let s = bench.ruled("bypassPermissions", &[], &[], deny);
    assert_eq!(decided(&s, "jq .env .env"), Deny);
    assert_eq!(decided(&s, "jq . src/a.ts"), Allow);
    // The value of an option is no option: the word after it would be it.
    for (line, runs) in [
        (
            "rg -e KEY -e --no-config .",
            "rg --no-config -e KEY -e --no-config --iglob=!**/.env --iglob=!**/secrets .",
        ),
        (
            "diff -r -x --no-dereference src .",
            "diff --no-dereference -r -x --no-dereference --exclude=.env --exclude=secrets \
             src .",
        ),
    ] {
        assert_eq!(run(&s, line).runs.unwrap(), argv::split(runs), "{line}");
    }
    // With a file it compares the one of its name, which it does not leave out.
    bench.write("home/web/src/x", "x");
    let one = bench.ruled("default", &["Bash"], &[], &["Read(secrets/deep/x)"]);
    assert_eq!(decided(&one, "diff -r secrets/deep src/x"), Deny);
    assert_eq!(decided(&one, "diff -r secrets src"), Allow);
    // A link to it, and a folder reached by a link.
    std::os::unix::fs::symlink(bench.at("home/web/.env"), bench.at("home/web/src/e")).unwrap();
    std::os::unix::fs::symlink(bench.at("home/web/secrets"), bench.at("home/web/s")).unwrap();
    let s = bench.ruled("bypassPermissions", &[], &[], deny);
    for line in [
        "cat src/e",
        "cat s/deep/x",
        "grep -r KEY s",
        "cp -rL src /tmp/x",
    ] {
        assert_eq!(decided(&s, line), Deny, "{line}");
    }
    // Only asked about: the person decides.
    let s = bench.ruled("bypassPermissions", &[], &["Read(.env)"], &[]);
    for line in ["cat .env", "node x .env", "tar cf - ."] {
        assert_eq!(decided(&s, line), Ask, "{line}");
    }
    let judged = run(&s, "grep -r KEY .");
    assert_eq!(judged.decision, Allow);
    assert!(judged.runs.unwrap().contains(&"--exclude=.env".to_string()));
}

// Prevents: git asked for what the rules refuse by another name of it: an id,
// a tag, a pattern, the name it had, the folder that took its place.
#[test]
fn git_shows_no_refused_file_by_another_name() {
    let bench = Bench::new();
    trapped(&bench);
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    let blob = std::fs::read_to_string(bench.at("home/web/blob")).unwrap();
    let head = git(&["rev-parse", "HEAD"]);
    git(&["tag", "kept", &blob]);
    let deny = &["Read(.env)", "Read(secrets/**)"];
    let s = bench.ruled("default", &["Bash(git *)"], &[], deny);
    let shows = |line: &str| {
        let judged = run(&s, line);
        (judged.decision == Allow).then(|| {
            let argv = words_that_run(&judged, &argv::split(line));
            output(&bench, &argv).unwrap()
        })
    };
    // What it held has an id, which tells whether a guess is right...
    for line in ["git rev-parse HEAD:.env", "git rev-parse HEAD~1:secrets/x"] {
        assert_eq!(decided(&s, line), Deny, "{line}");
    }
    // ...and a file may be there with the name that this would read for it.
    bench.write("home/web/0:.env", "x");
    assert_ne!(decided(&s, "git show :0:.env"), Allow);
    std::fs::remove_file(bench.at("home/web/0:.env")).unwrap();
    for line in [
        format!("git show {blob}"),
        format!("git show --stat {blob}"),
        format!("git show --name-only {blob}"),
        format!("git show --no-patch {}", &blob[..9]),
        format!("git diff {blob} HEAD:src/a.ts"),
        format!("git diff {blob} {blob}"),
        "git show --stat kept".into(),
        "git show --no-patch HEAD kept".into(),
        "git log -p -- [.]env".into(),
        "git log -p -- *env".into(),
        "git log -p".into(),
        "git log -p -- src/z.ts".into(),
        "git grep KEY HEAD".into(),
        "git grep KEY kept".into(),
        "git grep KEY".into(),
        "git grep KEY -- .env src".into(),
        "git diff".into(),
        "git diff HEAD~1".into(),
        "git diff HEAD~1 HEAD".into(),
        "git diff HEAD~1..HEAD -- *".into(),
        "git show".into(),
        "git show HEAD -- packages".into(),
        format!("git show {head}"),
    ] {
        if let Some(shown) = shows(&line) {
            assert!(!shown.contains("REFUSED"), "{line}: {shown}");
        }
    }
    // And yet what they do not refuse is shown.
    for (line, told) in [
        ("git diff", "KEY now"),
        ("git show", "KEY again"),
        ("git show HEAD~0 -- src", "KEY again"),
        ("git diff HEAD~1 HEAD", "KEY again"),
        ("git grep KEY", "src/a.ts:plain KEY now"),
        ("git show --stat HEAD", "2 +-"),
        ("git log -p -- src/a.ts", "plain KEY again"),
    ] {
        let shown = shows(line).unwrap_or_else(|| panic!("{line} is asked about"));
        assert!(shown.contains(told), "{line}: {shown}");
    }
    // Moved to a name that is free, less the line that was the reason: git
    // tells it as a change of the file it was.
    let lines = "one line of many\n".repeat(20);
    bench.write("home/web/secrets/old", &format!("{lines}REFUSED\n"));
    git(&["add", "secrets/old"]);
    git(&["commit", "-qm", "kept in"]);
    git(&["mv", "secrets/old", "src/moved"]);
    bench.write("home/web/src/moved", &format!("{lines}public\n"));
    git(&["add", "src/moved"]);
    git(&["commit", "-qm", "moved out"]);
    let told = output(&bench, &argv::split("git show")).unwrap();
    assert!(told.contains("REFUSED"), "{told}");
    for line in ["git show", "git diff HEAD~1 HEAD", "git show HEAD -- src"] {
        let shown = shows(line).unwrap_or_else(|| panic!("{line} is asked about"));
        assert!(shown.contains("public"), "{line}: {shown}");
        assert!(!shown.contains("REFUSED"), "{line}: {shown}");
    }
    // A folder of theirs where a file was: the file's name is the folder's.
    let there = git(&["rev-parse", "HEAD"]);
    git(&["rm", "-q", "--cached", "list"]);
    std::fs::remove_file(bench.at("home/web/list")).unwrap();
    bench.write("home/web/list/.env", "REFUSED KEY\n");
    git(&["add", "-f", "list"]);
    git(&["commit", "-q", "-m", "three"]);
    for line in ["git show", "git diff HEAD~1 HEAD", "git show HEAD -- list"] {
        assert_eq!(shows(line), None, "{line}");
    }
    // And on another branch alone.
    git(&["branch", "other"]);
    git(&["tag", "there"]);
    git(&["update-ref", "refs/remotes/origin/other", "HEAD"]);
    git(&["reset", "-q", &there]);
    std::fs::remove_dir_all(bench.at("home/web/list")).unwrap();
    bench.write("home/web/list", "x\n");
    for line in [
        "git log -p --all -- list",
        "git log -p --branches -- list",
        "git log -p --remotes -- list",
        "git log -p --tags -- list",
        "git log -p other -- list",
        "git show --branches -- list",
    ] {
        assert_eq!(shows(line), None, "{line}");
    }
    assert!(shows("git log -p -- list").is_some());
}

// Prevents: a refused file whose name a pattern does not say. Any one
// character is one byte to `rg`, and to the others under `LC_ALL=C`.
#[test]
fn a_refused_name_is_left_out_whatever_it_is_written_with() {
    use std::os::unix::ffi::OsStrExt;
    let bench = Bench::new();
    let _ = std::fs::remove_dir_all(bench.at("home/web/.git"));
    for folder in ["src", "other"] {
        for name in [
            "refused – produção.txt",
            "refused 🔑👩‍💻.txt",
            "refused produc\u{327}a\u{303}o.pem",
            "refused “aspas”…\u{a0}.txt",
            "refused [a]{b}(c)!^&$'\"\\,;#\t\n.txt",
            "refused – pasta 📁/plain.txt",
            "deep/refused\u{200d}/x",
        ] {
            bench.write(
                &format!("home/web/{folder}/{name}"),
                &format!("REFUSED KEY {folder}\n"),
            );
        }
        // Not taken for one of them.
        bench.write(
            &format!("home/web/{folder}/free – produção.txt"),
            &format!("plain KEY {folder}\n"),
        );
    }
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-f", "."]);
    git(&["commit", "-q", "-m", "one"]);
    let s = bench.ruled("default", &[], &[], &["Read(refused*)"]);
    let lines = [
        "rg KEY",
        "rg KEY src",
        "rg -uu KEY src/deep/.. other",
        "grep -rn KEY .",
        "grep -rn KEY src other",
        "diff -r src other",
        "git grep KEY",
        "git grep KEY -- src",
        "git show",
    ];
    for line in lines {
        let judged = run(&s, line);
        assert_eq!((judged.decision, judged.reads), (Allow, true), "{line}");
        let argv = words_that_run(&judged, &argv::split(line));
        for locale in ["C", "C.UTF-8"] {
            // There may be no `rg` here.
            let Some(shown) = output_in(&bench, &argv, locale) else {
                continue;
            };
            assert!(!shown.contains("REFUSED"), "{locale} {line}: {shown}");
            assert!(shown.contains("plain KEY"), "{locale} {line}: {shown}");
        }
    }
    // A name that is no text cannot be said at all.
    let odd = web
        .join("src")
        .join(std::ffi::OsStr::from_bytes(b"refused \xff.txt"));
    if std::fs::write(odd, "REFUSED KEY\n").is_ok() {
        git(&["add", "-f", "."]);
        git(&["commit", "-q", "-m", "two"]);
        for line in lines.into_iter().filter(|line| !line.starts_with("rg -uu")) {
            assert_ne!(decided(&s, line), Allow, "{line}");
        }
        assert_eq!(on(&s, "Grep", "src"), Deny);
    }
}

// Prevents: a rule against searching or listing files that only counts for
// Claude Code's own tools.
// Prevents: on a disk that ignores case, as a Mac's does, a refused file is
// had by its name in other letters.
#[test]
fn a_refusal_knows_a_name_in_other_letters() {
    let bench = Bench::new();
    trapped(&bench);
    bench.write("home/web/caf\u{e9}/menu", "x");
    let deny = &[
        "Read(.env)",
        "Read(secrets/**)",
        "Read(Notes/*.md)",
        "Read(stra\u{df}e/**)",
        "Read(cafe\u{301}/**)",
        "Bash(rm *)",
        "Bash(Deploy *)",
    ];
    for mode in ["default", "acceptEdits", "bypassPermissions"] {
        let s = bench.ruled(mode, &["Bash(cat *)", "Read(//**)"], &[], deny);
        for path in [
            ".ENV",
            "src/../.Env",
            "SECRETS/x",
            "\u{17f}ecrets/x",
            "NOTES/a.MD",
            "notes/a.md",
            "STRASSE/1",
            "stra\u{1e9e}e/1",
            "caf\u{e9}/menu",
            "cafe\u{301}/menu",
            "CAF\u{c9}/menu",
        ] {
            assert_eq!(on(&s, "Read", path), Deny, "{mode}: {path}");
            assert_eq!(on(&s, "Edit", path), Deny, "{mode}: {path}");
            assert_eq!(decided(&s, &format!("cat {path}")), Deny, "{mode}: {path}");
        }
        for command in [
            "git show HEAD:.ENV",
            "git diff -- .ENV",
            "grep -r KEY SECRETS",
            "RM x",
            "/bin/Rm x",
            "sudo RM x",
            "SUDO rm x",
            "deploy now",
            "Deploy now",
            "/opt/DEPLOY now",
        ] {
            assert_eq!(decided(&s, command), Deny, "{mode}: {command}");
        }
        // These are other programs on another disk, and so no read of `cat`'s.
        for command in ["CAT .env", "GIT show HEAD:.env", "RG KEY", "GREP -r KEY ."] {
            assert_eq!(decided(&s, command), Ask, "{mode}: {command}");
        }
        assert_eq!(decided(&s, "RMDIR ~"), Ask, "{mode}");
        let search = s.judge("Grep", &json!({ "file_path": "." }));
        let refused = bench.at("home/web/caf\u{e9}");
        assert!(search.leaves_out.contains(&refused), "{mode}: {search:?}");
        assert_eq!(on(&s, "Read", "src/a.ts"), Allow, "{mode}");
    }
    // A yes is for the very name.
    let s = bench.ruled("default", &["Edit(src/**)", "Bash(npm test)"], &[], &[]);
    assert_eq!(on(&s, "Edit", "src/new.ts"), Allow);
    assert_eq!(on(&s, "Edit", "SRC/new.ts"), Ask);
    assert_eq!(decided(&s, "npm test"), Allow);
    assert_eq!(decided(&s, "NPM test"), Ask);
    // Nor is what Claude Code protects, or git runs, had so.
    bench.write(
        "home/web/.git/config",
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\thooksPath = Hooks\n",
    );
    let s = bench.ruled("acceptEdits", &[], &[], &[]);
    for path in [
        ".CLAUDE/x",
        ".Git/config",
        ".Z\u{17f}hrc",
        "hooks/pre-commit",
    ] {
        assert_eq!(on(&s, "Edit", path), Ask, "{path}");
    }
    assert_eq!(on(&s, "Edit", "src/new.ts"), Allow);
}

// Prevents: a refused file read by a path that no rule can know: macOS has
// more than one to each file.
#[test]
fn a_back_way_to_a_file_is_a_card() {
    let bench = Bench::new();
    trapped(&bench);
    let env = bench.at("home/web/.env").display().to_string();
    let up = "/..".repeat(3);
    let ways = [
        format!("/.nofollow{env}"),
        format!("/.resolve/1{env}"),
        "/.vol/16777229/229111532".into(),
        "../../../../../../../../../../../.vol/1/2".into(),
    ];
    std::os::unix::fs::symlink("/.vol/1/2", bench.at("home/web/way")).unwrap();
    for mode in ["default", "acceptEdits", "bypassPermissions"] {
        let s = bench.ruled(mode, &["Read(//**)", "Bash(cat *)"], &[], &["Read(.env)"]);
        for disk in ["/System/Volumes/Data", "/system/volumes/DATA"] {
            let second = format!("{disk}{env}");
            assert_eq!(on(&s, "Read", &second), Deny, "{mode}: {second}");
            let command = format!("cat {second}");
            assert_eq!(decided(&s, &command), Deny, "{mode}: {command}");
        }
        // With its `..` folded, the file's own name.
        assert_eq!(on(&s, "Read", &format!("/.VOL/1/2{up}{env}")), Deny);
        for way in ways.iter().map(String::as_str).chain(["way", "src/../way"]) {
            for tool in ["Read", "Edit"] {
                assert_eq!(on(&s, tool, way), Ask, "{mode}: {tool} {way}");
            }
            for command in ["cat", "cp", "python3"] {
                let command = format!("{command} {way}");
                assert_eq!(decided(&s, &command), Ask, "{mode}: {command}");
            }
        }
    }
}

// Prevents: a file reached through `/proc` or `/dev/fd`, which name other files
// to the command than to the worker that judges it, or that tell of another
// process: read, or judged by the wrong folder.
#[test]
fn what_the_system_tells_of_a_process_is_a_card() {
    let bench = Bench::new();
    trapped(&bench);
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(to, bench.at("home/web").join(at)).unwrap();
    };
    std::fs::create_dir(bench.at("home/web/links")).unwrap();
    link("/proc/self/cwd", "links/own");
    link("own", "links/own2");
    link("../../../../../../../../../../../dev/./fd", "links/open");
    link("/dev/null", "links/nothing");
    let ways = [
        "/proc/self/cwd/.env",
        "/proc/thread-self/cwd/.env",
        "/dev/fd/../cwd/.env",
        "//proc/./self/root/etc/hosts",
        "/proc/1/environ",
        "/proc/cpuinfo",
        "/proc",
        "/nothing/../proc/self/fd/0",
        "../../../../../../../../../../../proc/self/environ",
        "/dev/fd/0",
        "/dev/stdin",
        "/dev/shm/../stdout",
        "/dev/pts/0",
        "/dev/sda1",
        "links/own/.env",
        "links/own2/.env",
        "links/open/0",
        "src/../links/open",
    ];
    let allow = ["Read(//**)", "Edit(//**)", "Bash"];
    for mode in ["default", "acceptEdits", "bypassPermissions"] {
        for deny in [&[][..], &["Read(secrets/**)"]] {
            let s = bench.ruled(mode, &allow, &[], deny);
            for way in ways {
                for tool in ["Read", "Edit", "Grep", "Glob"] {
                    let judged = s.judge(tool, &json!({ "file_path": way }));
                    let asks = (Ask, None);
                    assert_eq!((judged.decision, judged.rule), asks, "{mode}: {tool} {way}");
                }
                for command in [
                    "cat",
                    "ls",
                    "cp src/a.ts",
                    "python3",
                    "grep -r KEY",
                    "timeout 5 head -n 1",
                    "git diff --",
                    "git log --",
                ] {
                    let command = format!("{command} {way}");
                    let judged = run(&s, &command);
                    assert_eq!(judged.decision, Ask, "{mode}: {command} {judged:?}");
                }
                for command in [
                    format!("dd if={way} of=x"),
                    format!("X={way} npm test"),
                    format!("curl -d @{way} localhost"),
                    format!("rg KEY --file={way}"),
                    format!("bash -c 'wc -l <{way}'"),
                    format!("env -C {way} npm test"),
                ] {
                    assert_eq!(decided(&s, &command), Ask, "{mode}: {command}");
                }
                let there = json!({ "argv": ["cat", "a"], "cwd": way });
                assert_eq!(s.judge("Bash", &there).decision, Ask, "{mode}: in {way}");
            }
            // All of it is in there.
            for command in ["grep -r KEY /", "rg KEY /dev", "diff -r src /", "cp -r / x"] {
                assert_eq!(decided(&s, command), Ask, "{mode}: {command}");
            }
            // These only say that it is there, or say their words.
            for command in ["ls /dev", "echo /proc/self/cwd", "cat links/nothing"] {
                assert_eq!(decided(&s, command), Allow, "{mode}: {command}");
            }
            assert_eq!(decided(&s, "bash -c 'npm test 2>/dev/null'"), Allow);
            for path in ["/dev/null", "/dev/shm/a", "links/nothing"] {
                assert_eq!(on(&s, "Read", path), Allow, "{mode}: {path}");
            }
        }
        let s = bench.ruled(mode, &allow, &[], &[]);
        for tool in ["Grep", "Edit"] {
            assert_eq!(on(&s, tool, "/"), Ask, "{mode}: {tool}");
        }
        // No folder, or not all of it.
        for command in [
            "tr / _",
            "awk -F / {print} src/a.ts",
            "ls /",
            "find / -name a",
        ] {
            assert_eq!(decided(&s, command), Allow, "{mode}: {command}");
        }
        // The very file that is refused, as the command would open it.
        let s = bench.ruled(mode, &allow, &[], &["Read(.env)"]);
        for way in ways.iter().filter(|way| way.ends_with("/.env")) {
            // By a name in the folder, the rule names it.
            let answer = if way.starts_with('/') { Ask } else { Deny };
            for command in [format!("cat {way}"), format!("grep -r KEY {way}")] {
                assert_eq!(decided(&s, &command), answer, "{mode}: {command}");
            }
            assert_eq!(on(&s, "Read", way), answer, "{mode}: {way}");
        }
    }
}

// Prevents: a file that was refused before, made a card by the way to it.
#[test]
fn a_refused_file_stays_refused_by_any_way() {
    let bench = Bench::new();
    trapped(&bench);
    let web = bench.at("home/web");
    let link = |to: &str, at: &str| std::os::unix::fs::symlink(to, web.join(at)).unwrap();
    std::fs::create_dir(web.join("links")).unwrap();
    link("/proc/self/environ", "links/.env");
    link("loop", "links/loop");
    let deny = ["Read(//proc/**)", "Read(.env)", "Read(links/loop)"];
    for mode in ["default", "bypassPermissions"] {
        let s = bench.ruled(mode, &["Read(//**)", "Bash"], &[], &deny);
        for path in ["/proc/self/environ", "links/.env", "links/loop"] {
            for tool in ["Read", "Edit", "Grep"] {
                assert_eq!(on(&s, tool, path), Deny, "{mode}: {tool} {path}");
            }
            for command in ["cat", "cp src/a.ts", "sudo cat"] {
                let command = format!("{command} {path}");
                assert_eq!(decided(&s, &command), Deny, "{mode}: {command}");
            }
        }
        // By its own name, wherever it leads.
        let search = s.judge("Grep", &json!({ "file_path": "links" }));
        let left = [web.join("links/.env"), web.join("links/loop")];
        assert_eq!(
            (search.decision, search.leaves_out.len()),
            (Allow, 2),
            "{mode}"
        );
        assert!(
            left.iter().all(|file| search.leaves_out.contains(file)),
            "{mode}"
        );
        let there = json!({ "argv": ["cat", ".env"], "cwd": "/proc/self/cwd" });
        assert_eq!(s.judge("Bash", &there).decision, Deny, "{mode}");
    }
    let s = bench.ruled("dontAsk", &["Read(//**)", "Bash"], &[], &[]);
    assert_eq!(on(&s, "Read", "/proc/cpuinfo"), Deny);
    assert_eq!(decided(&s, "cat /proc/cpuinfo"), Deny);
    let s = bench.ruled("plan", &["Read(//**)"], &[], &[]);
    assert_eq!(on(&s, "Read", "/proc/cpuinfo"), Ask);
    assert_eq!(on(&s, "Edit", "/proc/self/cwd/a"), Deny);
    let blocks = json!({ "permissions": { "blockReadsOutsideWorkingDirectories": true } });
    let s = bench.standing("bypassPermissions", blocks, Value::Null);
    assert_eq!(on(&s, "Read", "/proc/cpuinfo"), Deny);
}

// Prevents: what follows an option after the first file, which some programs
// take for a file, shown and not looked at.
#[test]
fn a_command_runs_with_its_options_before_its_files() {
    let bench = Bench::new();
    trapped(&bench);
    for (deny, asks) in [(vec![], false), (vec!["Read(.env)"], true)] {
        let s = bench.ruled("default", &[], &[], &deny);
        for (said, runs) in [
            ("stat src/a.ts -c .env", "stat -c .env src/a.ts"),
            ("cat src/a.ts -n", "cat -n src/a.ts"),
            ("sort src/a.ts -k .env", "sort -k .env src/a.ts"),
            ("sed -n 1p src/a.ts -E", "sed -n -E 1p src/a.ts"),
            ("jq .a package.json -c", "jq -c .a package.json"),
            ("date +%F -u", "date -u +%F"),
            (
                "diff src/a.ts -U 1 package.json",
                "diff -U 1 src/a.ts package.json",
            ),
            ("timeout 5 wc src/a.ts -l", "timeout 5 wc -l src/a.ts"),
        ] {
            let judged = run(&s, said);
            assert_eq!((judged.decision, judged.reads), (Allow, true), "{said}");
            assert_eq!(judged.runs, Some(argv::split(runs)), "{said}");
        }
        assert_eq!(run(&s, "cat -n src/a.ts").runs, None);
        // One that is asked about runs so too, when a file may not be shown.
        let judged = run(&s, "stat ../notes.txt -c .env");
        assert_eq!(judged.decision, Ask);
        let runs = asks.then(|| argv::split("stat -c .env ../notes.txt"));
        assert_eq!(judged.runs, runs);
    }
}

#[test]
fn a_rule_on_searching_is_heard() {
    let bench = Bench::new();
    let tool = |s: &Standing, tool: &str| on(s, tool, "src");
    let s = bench.ruled("bypassPermissions", &[], &[], &[]);
    assert_eq!((tool(&s, "Grep"), tool(&s, "Glob")), (Allow, Allow));
    for mode in ["default", "bypassPermissions"] {
        for (rule, grep, glob) in [
            ("Grep", Deny, Allow),
            ("Glob", Allow, Deny),
            ("LS", Allow, Deny),
            ("G*", Deny, Deny),
            // What it says is not known here.
            ("Grep(KEY)", Ask, Allow),
            ("Glob(src/**)", Allow, Ask),
        ] {
            let s = bench.ruled(mode, &[], &[], &[rule]);
            assert_eq!((tool(&s, "Grep"), tool(&s, "Glob")), (grep, glob), "{rule}");
            let asked = |allowed: Decision| match (allowed, mode) {
                (Allow, _) | (_, "bypassPermissions") => Allow,
                _ => Ask,
            };
            for line in ["grep -rn x src", "rg x", "git grep x"] {
                assert_eq!(decided(&s, line), asked(grep), "{rule} {line}");
            }
            for line in ["ls", "find . -name x", "rg --files", "git ls-files"] {
                assert_eq!(decided(&s, line), asked(glob), "{rule} {line}");
            }
            assert_eq!(decided(&s, "cat src/a.ts"), Allow);
        }
        let s = bench.ruled(mode, &[], &["Grep", "Glob"], &[]);
        assert_eq!((tool(&s, "Grep"), tool(&s, "Glob")), (Ask, Ask));
    }
}

// Prevents: a check that takes minutes, or all the memory there is, over one
// command (30,000 words took 6 GB).
#[test]
fn a_command_too_long_to_look_into_is_a_card_at_once() {
    let bench = Bench::new();
    for n in 0..300 {
        bench.write(&format!("home/web/many/{n}/a"), "x");
    }
    // The harness waits eight seconds, then asks without a card of this one's.
    let judge = |s: &Standing, input: &Value| {
        let started = std::time::Instant::now();
        let judged = s.judge("Bash", input);
        assert!(started.elapsed().as_secs() < 8, "{:?}", started.elapsed());
        judged
    };
    let deny = &["Read(.env)", "Bash(rm *)"];
    let words = |start: &str, word: &str, times: usize| -> Value {
        let mut argv = argv::split(start);
        argv.extend(std::iter::repeat_n(word.to_string(), times));
        json!({ "argv": argv })
    };
    for mode in ["default", "bypassPermissions"] {
        let s = bench.ruled(mode, &[], &[], deny);
        for input in [
            words("env", "env", 30_000),
            words("env", "a", 30_000),
            words("cat", "src/a.ts", 30_000),
            words("git log --", "src/a.ts", 30_000),
            words("bash -c", &"env ".repeat(500_000), 1),
            words("bash -c", &"env ".repeat(8_000), 1),
            words("bash -c", &"$(".repeat(16_000), 1),
            words("sh -c", &"a;".repeat(16_000), 1),
        ] {
            assert_eq!(judge(&s, &input).decision, Ask, "{mode}");
            // Its card holds a part of it.
            let place = crate::cli::permission::Place {
                cwd: bench.at("home/web").to_string_lossy().into_owned(),
                home: None,
                host: "devbox".into(),
                dirs: Vec::new(),
                others_content: Vec::new(),
            };
            let call = Request::from_event(&event_of("Bash", &input), 1);
            let card = permission::object(&call, &place).to_string();
            assert!(card.len() < 64 * 1024, "{}", card.len());
        }
        // What is refused by its first words still is.
        let judged = judge(&s, &words("rm -rf", "x", 30_000));
        assert_eq!(judged.decision, Deny);
    }
    // Many folders, each with a walk of its own.
    let folders: Vec<String> = (0..300).map(|n| format!("many/{n}/..")).collect();
    let s = bench.ruled("default", &[], &[], deny);
    let argv = [argv::split("cp -r"), folders].concat();
    judge(&s, &json!({ "argv": argv }));
}

// Prevents: a path of 32 KB that took ten seconds: the harness asks after
// eight, with no card of this one's.
#[test]
fn a_path_too_long_to_open_is_told_soon() {
    let bench = Bench::new();
    let deny = &["Read(.env)", "Read(**/a/**/b)", "Read(*a*a*a*b)"];
    let s = bench.ruled("default", &[], &[], deny);
    for (part, names_it) in [
        ("a/", true),
        ("a/../", true),
        ("a", false),
        ("a=a/", true),
        ("a/:", false),
    ] {
        for long in [3_000, 30_000] {
            let path = format!("{}.env", part.repeat(long / part.len()));
            let started = std::time::Instant::now();
            for argv in [
                vec!["cat", &path],
                vec!["env", "cat", &path],
                vec!["git", "show", &format!("HEAD:{path}")],
                vec!["git", "diff", "--", &path],
                vec!["rg", "KEY", &path],
            ] {
                let judged = s.judge("Bash", &json!({ "argv": argv }));
                let what = format!("{part} {long} {}", argv[0]);
                assert!(!names_it || judged.decision != Allow, "{what}");
            }
            for tool in ["Read", "Grep", "Glob", "Edit"] {
                let decision = on(&s, tool, &path);
                assert!(!names_it || decision != Allow, "{part} {long} {tool}");
            }
            let took = started.elapsed();
            assert!(took.as_secs() < 8, "{part} {long}: {took:?}");
        }
    }
}

// Prevents: a yes to what there was no time left to look at.
#[test]
fn what_there_is_no_time_to_look_at_is_no_yes() {
    let bench = Bench::new();
    let s = bench.ruled("acceptEdits", &[], &[], &["Read(.env)"]);
    s.until
        .set(std::time::Instant::now().checked_sub(WALK_TIME));
    assert!(s.late());
    for line in ["cat src/a.ts", "grep -r x src", "git diff", "rm -r x"] {
        let judged = s.bash(&json!({ "argv": argv::split(line) }));
        assert_ne!(judged.decision, Allow, "{line}");
    }
    let src = json!({ "file_path": "src" });
    assert_ne!(s.search(&src).decision, Allow);
    assert_ne!(s.path(&src, true).decision, Allow);
}

// Prevents: a filter that is simple by its words and makes a lot of a little.
// They are made up at random, and `jq` runs those that are allowed.
#[test]
fn a_simple_filter_makes_little_of_what_it_gets() {
    const TOKENS: [&str; 40] = [
        ".",
        ".",
        ".",
        ".[]",
        ".[]",
        ".a",
        "|",
        "|",
        "|",
        "|",
        ",",
        ",",
        "[",
        "]",
        "[",
        "]",
        "(",
        ")",
        "{a:",
        "}",
        ",b:",
        "map(",
        "select(",
        "to_entries",
        "\"\\(",
        ")\"",
        "tostring",
        "@text",
        "@csv",
        "join(\"--------\")",
        "add",
        "flatten",
        "keys",
        "==",
        "//",
        "and",
        "0",
        "group_by(",
        "from_entries",
        "reverse",
    ];
    let bench = Bench::new();
    let document = format!("[{}[1]]", "\"\\\"\",".repeat(400));
    bench.write("home/web/a.json", &document);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut below = |most: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as usize % most
    };
    let (mut simple, mut said) = (0, 0);
    for _ in 0..400_000 {
        let filter: String = (0..1 + below(24))
            .map(|_| TOKENS[below(TOKENS.len())])
            .collect();
        if filter.len() < 12 || !cost::is_simple_filter(&filter) {
            continue;
        }
        simple += 1;
        let argv = ["timeout", "5", "jq", "-c", &filter, "a.json"].map(String::from);
        let Some(shown) = output(&bench, &argv) else {
            return;
        };
        said = said.max(shown.len());
        assert!(
            shown.len() < 100 * document.len(),
            "{filter}: {}",
            shown.len()
        );
        if simple == 1_500 {
            break;
        }
    }
    assert!(simple >= 300, "{simple}");
    assert!(said > document.len(), "none of them says anything");
}

// Prevents: a read that takes the machine's memory, or never ends.
#[test]
fn a_read_with_no_end_or_no_bound_is_a_card() {
    let bench = Bench::new();
    bench.write("home/web/a.json", "[1]");
    bench.write(
        "home/web/large.json",
        &format!("[{}1]", "1,".repeat(600_000)),
    );
    let s = bench.ruled("default", &[], &[], &[]);
    assert_eq!(decided(&s, "jq . a.json"), Allow);
    // (Of these it holds no byte on the disk.)
    let large = std::fs::File::create(bench.at("home/web/large")).unwrap();
    large.set_len(65 * 1024 * 1024).unwrap();
    assert_eq!(decided(&s, "diff a.json large.json"), Allow);
    for line in [
        "diff a.json large",
        "jq [range(1e9)] a.json",
        "jq . large.json",
        "jq -s . a.json large.json",
        "grep -rE ((a{99}){99}){99} src",
        "git log --grep=((a{99}){99}){99}",
    ] {
        assert_eq!(decided(&s, line), Ask, "{line}");
    }
    let behind = |s: &Standing, line: &str| {
        let input = json!({ "argv": argv::split(line), "run_in_background": true });
        s.judge("Bash", &input).decision
    };
    let ruled = bench.ruled("default", &["Bash(rg *)"], &[], &[]);
    for line in ["jq . a.json", "grep -rE x src", "rg x", "git grep x"] {
        assert_eq!(
            (decided(&s, line), behind(&s, line)),
            (Allow, Ask),
            "{line}"
        );
    }
    assert_eq!(behind(&ruled, "rg x"), Allow, "by its rule");
}

#[test]
fn a_search_leaves_out_what_the_rules_refuse() {
    let bench = Bench::new();
    bench.write("home/web/secrets/deep/x", "x");
    let search = |s: &Standing, path: &str| s.judge("Grep", &json!({ "file_path": path }));
    let s = bench.ruled(
        "default",
        &[],
        &["Read(*.ts)"],
        &["Read(.env)", "Read(secrets/**)"],
    );
    let judged = search(&s, "packages");
    assert_eq!(
        judged.leaves_out,
        [bench.at("home/web/packages/api/src/b.ts")]
    );
    let judged = search(&s, ".");
    let mut left = judged.leaves_out.clone();
    left.sort();
    assert_eq!(judged.decision, Allow);
    assert_eq!(
        left,
        [".env", "packages/api/src/b.ts", "secrets", "src/a.ts"]
            .map(|file| bench.at("home/web").join(file))
    );
    assert_eq!(search(&s, ".env").decision, Deny);
    assert_eq!(search(&s, "secrets").decision, Deny);
    // Asked about for another reason, it still says what to leave out.
    let judged = search(&s, "..");
    assert_eq!(judged.decision, Ask);
    assert!(judged.leaves_out.contains(&bench.at("home/web/.env")));
    let judged = search(&s, "secrets/..");
    assert_eq!(judged.leaves_out.len(), 4);
    // A few hundred are left out like any other.
    let many = |some: std::ops::RangeInclusive<usize>| {
        for n in some {
            bench.write(&format!("home/web/many/{n}/.env"), "x");
        }
    };
    many(1..=500);
    assert_eq!(search(&s, "many").leaves_out.len(), 500);
    assert_eq!(decided(&s, "grep -r KEY many"), Allow);
    many(501..=WALK_NAMED + 1);
    assert_eq!(search(&s, "many").decision, Deny, "too many to name");
    let free = bench.ruled("default", &[], &[], &[]);
    let judged = search(&free, ".");
    assert_eq!((judged.decision, judged.leaves_out), (Allow, vec![]));
}

#[test]
fn a_whole_folder_is_never_one_edit() {
    let bench = Bench::new();
    bench.write("home/web/secrets/x", "x");
    for (mode, allow) in [
        ("acceptEdits", vec![]),
        ("default", vec!["Edit", "Edit(src/**)"]),
        ("auto", vec![]),
    ] {
        let s = bench.ruled(mode, &allow, &[], &["Edit(secrets/**)"]);
        for folder in [".", "src", "packages/api"] {
            assert_eq!(on(&s, "Edit", folder), Ask, "{mode} {folder}");
        }
        assert_eq!(on(&s, "Edit", "secrets"), Deny, "{mode}");
        assert_eq!(on(&s, "Edit", "secrets/x"), Deny, "{mode}");
        assert_eq!(on(&s, "Edit", "src/a.ts"), Allow, "{mode}");
    }
    let s = bench.ruled("bypassPermissions", &[], &[], &["Edit(secrets/**)"]);
    assert_eq!(on(&s, "Edit", "src"), Allow);
    assert_eq!(on(&s, "Edit", "."), Ask, "it holds what is refused");
    let s = bench.ruled("plan", &[], &[], &[]);
    assert_eq!(on(&s, "Edit", "src"), Deny);
}

#[test]
fn removing_a_critical_path_is_asked_about_in_every_mode() {
    let bench = Bench::new();
    let s = bench.ruled("bypassPermissions", &["Bash(rm *)"], &[], &[]);
    let web = bench.at("home/web");
    for critical in [
        "rm -rf /".to_string(),
        "rm -rf /usr".into(),
        "sudo rm -rf /etc".into(),
        "/bin/rm -rf /home".into(),
        "sh -c 'rm -rf ~'".into(),
        "sh -c 'rm -rf ~/'".into(),
        "bash -c 'rm -rf $HOME'".into(),
        "bash -c 'cd src && rm -rf ../../web'".into(),
        "env -C src rm -rf ../../web".into(),
        "rm -rf .".into(),
        "rm -rf ..".into(),
        "sh -c 'rm -rf *'".into(),
        "sh -c 'rm -rf ./*'".into(),
        "sh -c 'rm -rf /'".into(),
        format!("rm -r {}", web.display()),
    ] {
        let judged = run(&s, &critical);
        assert_eq!((judged.decision, judged.rule), (Ask, None), "{critical}");
    }
    for ordinary in ["rm -rf build", "rm -r src/a.ts", "rmdir packages/api"] {
        assert_eq!(decided(&s, ordinary), Allow, "{ordinary}");
    }
}

#[test]
fn files_are_read_in_the_folders_and_changed_by_a_rule_or_the_mode() {
    let bench = Bench::new();
    let s = bench.ruled("default", &["Edit(src/**)", "Read(~/notes.txt)"], &[], &[]);
    assert_eq!(on(&s, "Read", "src/a.ts"), Allow);
    assert_eq!(on(&s, "Read", ".env"), Allow, "no rule says otherwise");
    let notes = bench.at("home/notes.txt");
    assert_eq!(on(&s, "Read", notes.to_str().unwrap()), Allow);
    assert_eq!(on(&s, "Read", "/etc/hosts"), Ask);
    assert_eq!(on(&s, "Edit", "src/new.ts"), Allow);
    assert_eq!(on(&s, "Edit", "packages/api/src/b.ts"), Ask, "only its src");
    assert_eq!(on(&s, "Edit", "src/../package.json"), Ask);

    let s = bench.ruled(
        "acceptEdits",
        &["Edit(.git/**)"],
        &[],
        &["Read(secrets/**)"],
    );
    assert_eq!(on(&s, "Edit", "package.json"), Allow);
    assert_eq!(on(&s, "Edit", "../notes.txt"), Ask);
    for protected in [".git/config", ".claude/settings.json", ".npmrc", ".husky/x"] {
        let input = json!({ "file_path": protected });
        let judged = s.judge("Edit", &input);
        assert_eq!((judged.decision, judged.rule), (Ask, None), "{protected}");
    }
    assert_eq!(on(&s, "Read", "packages/secrets/x"), Deny, "at any depth");
    assert_eq!(on(&s, "Edit", "secrets/x"), Deny, "nor written");
    std::os::unix::fs::symlink(bench.at("home/web/.git"), bench.at("home/web/src/g")).unwrap();
    assert_eq!(
        on(&s, "Edit", "src/g/config"),
        Ask,
        "a link to a protected one"
    );
}

#[test]
fn each_mode_decides_what_no_rule_does() {
    let bench = Bench::new();
    let modes = [
        // (mode, an edit in the folder, a command, a site)
        ("default", Ask, Ask, Ask),
        ("acceptEdits", Allow, Ask, Ask),
        ("auto", Allow, Ask, Ask),
        ("plan", Deny, Ask, Ask),
        ("dontAsk", Deny, Deny, Deny),
        ("bypassPermissions", Allow, Allow, Allow),
        ("some new one", Ask, Ask, Ask),
    ];
    for (mode, edit, command, site) in modes {
        let s = bench.ruled(mode, &[], &[], &[]);
        assert_eq!(on(&s, "Edit", "src/a.ts"), edit, "{mode}");
        assert_eq!(decided(&s, "npm test"), command, "{mode}");
        let fetch = s.judge("WebFetch", &json!({ "url": "https://example.com/" }));
        assert_eq!(fetch.decision, site, "{mode}");
        assert_eq!(on(&s, "Read", "src/a.ts"), Allow, "{mode}");
        assert_eq!(decided(&s, "git status"), Allow, "{mode}");
        assert_eq!(s.judge("Agent", &json!({})).decision, Ask, "{mode}");
    }
    let s = bench.ruled("plan", &["Edit"], &[], &[]);
    assert_eq!(
        on(&s, "Edit", "src/a.ts"),
        Deny,
        "a rule does not lift a plan"
    );
    assert_eq!(decided(&s, "tee src/a.ts"), Ask);

    // The auto mode drops the rules that allow anything.
    let broad = &[
        "Bash",
        "Bash(python *)",
        "Bash(npm run *)",
        "Bash(cargo test *)",
    ];
    let s = bench.ruled("auto", broad, &[], &[]);
    for command in ["x", "python a.py", "npm run build"] {
        assert_eq!(decided(&s, command), Ask, "{command}");
    }
    assert_eq!(decided(&s, "cargo test --lib"), Allow);
    let s = bench.ruled("default", broad, &[], &[]);
    assert_eq!(decided(&s, "anything '$(at all)'"), Allow);
}

#[test]
fn a_site_is_allowed_by_its_own_name() {
    let bench = Bench::new();
    let rules = &[
        "WebFetch(domain:example.com)",
        "WebFetch(domain:*.acme.dev)",
    ];
    let s = bench.ruled("default", rules, &[], &["WebFetch(domain:evil.*)"]);
    let fetch = |url: &str| s.judge("WebFetch", &json!({ "url": url })).decision;
    for allowed in [
        "https://example.com/a",
        "http://EXAMPLE.com:8080",
        "https://a.b.acme.dev/",
    ] {
        assert_eq!(fetch(allowed), Allow, "{allowed}");
    }
    for asked in [
        "https://api.example.com/",
        "https://example.com.other.org/",
        "https://example.com@other.org/",
        "https://example.com:x@other.org/",
        "https://other.org\\@example.com/",
        "https://other.org#@example.com/",
        "https://acme.dev/",
        "file:///etc/hosts",
        "x",
    ] {
        assert_eq!(fetch(asked), Ask, "{asked}");
    }
    for refused in [
        "https://evil.org/",
        "https://EVIL.org./",
        "https:evil.org",
        "http:\\\\evil.org",
    ] {
        assert_eq!(fetch(refused), Deny, "{refused}");
    }
    let allowed = s.judge("WebFetch", &json!({ "url": "https://example.com/" }));
    assert!(!allowed.reads, "it tells the site something");
    let asked = s.judge("WebFetch", &json!({ "url": "https://other.org/x?y" }));
    assert_eq!(asked.rule.as_deref(), Some("WebFetch(domain:other.org)"));
}

#[test]
fn an_offered_rule_allows_this_call_and_no_other() {
    let bench = Bench::new();
    let mut s = bench.ruled("default", &[], &[], &[]);
    let rule = |s: &Standing, command: &str| run(s, command).rule;
    assert_eq!(
        rule(&s, "npm test -- 'a b'").as_deref(),
        Some("Bash(npm test -- 'a b')")
    );
    assert_eq!(rule(&s, "npm test *.ts"), None);
    let given = Rule::parse("Bash(npm test -- a)", &s.cwd).unwrap();
    s.rules.allow.push(given);
    assert_eq!(decided(&s, "npm test -- a"), Allow);
    for other in ["npm test -- ab", "npm test -- a b", "npm test -- 'a '"] {
        assert_eq!(decided(&s, other), Ask, "{other}");
    }
    let odd = s.judge("Edit", &json!({ "file_path": "src/[id].ts" }));
    assert_eq!(
        (odd.decision, odd.rule),
        (Ask, None),
        "a pattern, not a name"
    );
    let edit = s.judge("Edit", &json!({ "file_path": "src/a.ts" }));
    let given = Rule::parse(&edit.rule.unwrap(), &s.cwd).unwrap();
    s.rules.allow.push(given);
    assert_eq!(on(&s, "Edit", "src/a.ts"), Allow);
    assert_eq!(on(&s, "Edit", "src/b.ts"), Ask);
}

#[test]
fn what_only_claude_code_can_tell_is_asked() {
    let bench = Bench::new();
    let hook = |matcher: &str| {
        json!({ "permissions": { "allow": ["Bash", "Edit"] },
            "hooks": { "PreToolUse": [{ "matcher": matcher, "hooks": [] }] } })
    };
    let judge = |local: Value| bench.standing("bypassPermissions", local, Value::Null);
    let s = judge(hook("Bash"));
    assert_eq!(decided(&s, "ls"), Ask);
    assert_eq!(on(&s, "Edit", "src/a.ts"), Allow, "not its tool");
    assert_eq!(on(&judge(hook("Write|Edit")), "Edit", "src/a.ts"), Ask);
    for all in ["", "*", ".*", "^B.*h$", "Bash(("] {
        assert_eq!(decided(&judge(hook(all)), "ls"), Ask, "{all}");
    }

    // A settings file that cannot be read may hold a refusal.
    bench.write("managed.json", "{ not json");
    let s = bench.ruled("bypassPermissions", &["Bash"], &[], &[]);
    assert_eq!(decided(&s, "ls"), Ask);
}

#[test]
fn the_organization_has_the_last_word() {
    let bench = Bench::new();
    bench.write(
        "managed.json",
        r#"{"allowManagedPermissionRulesOnly": true,
            "permissions": {"allow": ["Bash(make *)"], "deny": ["Bash(npm publish *)"],
                "blockReadsOutsideWorkingDirectories": true}}"#,
    );
    let s = bench.ruled("default", &["Bash(npm *)", "Read"], &[], &[]);
    assert_eq!(decided(&s, "npm publish"), Deny);
    assert_eq!(
        decided(&s, "npm test"),
        Ask,
        "only the organization's count"
    );
    assert_eq!(decided(&s, "make all"), Allow);
    assert_eq!(on(&s, "Read", "/etc/hosts"), Deny);
}

#[test]
fn a_worktree_follows_the_settings_of_its_repository() {
    let bench = Bench::new();
    let main = bench.at("home/web");
    bench.write(
        "home/tree/.git",
        &format!("gitdir: {}/.git/worktrees/tree\n", main.display()),
    );
    bench.write("home/tree/packages/x", "x");
    let tree = bench.at("home/tree");
    assert_eq!(
        local_folders(&tree.join("packages")),
        [tree.join("packages"), tree, main]
    );
    let alone = bench.at("managed");
    assert_eq!(local_folders(&alone), std::slice::from_ref(&alone));
}

/// A worker with the conversation `c1` in the bench's project.
fn worker(bench: &Bench) -> Arc<Worker> {
    let w = tests_support::worker(&bench.at("state"));
    let web = bench.at("home/web");
    let mut s = Sess::new("c1", &web.to_string_lossy());
    s.launch = Some(
        serde_json::from_value(json!({ "version": 1, "hooks": true, "stream": true,
            "model": null, "effort": null }))
        .unwrap(),
    );
    s.file = Some(bench.at("transcript.jsonl"));
    w.world().sessions.insert("c1".into(), s);
    w
}

fn ask_worker(w: &Worker, tool: &str, input: Value, allow: &[&str]) -> Value {
    let request = json!({ "session_id": "c1", "tool": tool, "input": input, "allow": allow });
    w.permissions_check(&serde_json::from_value(request).unwrap())
        .unwrap()
}

// Prevents: a side chat that runs everything because the conversation was
// started without questions, after the person chose another mode in the
// terminal.
#[tokio::test]
async fn a_mode_chosen_in_the_terminal_counts_when_it_is_stricter() {
    let bench = Bench::new();
    let w = worker(&bench);
    let local = |mode: &str| json!({ "permissions": { "defaultMode": mode } }).to_string();
    bench.write(
        "home/web/.claude/settings.local.json",
        &local("bypassPermissions"),
    );
    let prompt = |mode: &str| format!("{}\n", json!({ "type": "user", "permissionMode": mode }));
    let mut transcript = prompt("bypassPermissions");
    bench.write("transcript.jsonl", &transcript);
    let npm = || ask_worker(&w, "Bash", json!({ "argv": ["npm", "i"] }), &[]);
    assert_eq!(npm()["decision"], "allow");

    transcript.push_str(&prompt("default"));
    bench.write("transcript.jsonl", &transcript);
    assert_eq!(npm()["decision"], "ask");
    // Half a line is not read as one, and is read when it is whole.
    let next = prompt("bypassPermissions");
    transcript.push_str(&next[..20]);
    bench.write("transcript.jsonl", &transcript);
    assert_eq!(npm()["decision"], "ask");
    transcript.push_str(&next[20..]);
    bench.write("transcript.jsonl", &transcript);
    assert_eq!(npm()["decision"], "allow");

    // Looser than the settings: the settings stand.
    bench.write("home/web/.claude/settings.local.json", &local("default"));
    assert_eq!(npm()["decision"], "ask");
}

#[tokio::test]
async fn the_answer_has_the_card_and_the_rule_and_takes_the_askers_own() {
    let bench = Bench::new();
    let w = worker(&bench);
    let settings = json!({ "permissions": { "defaultMode": "default",
        "deny": ["Bash(git push *)"] } });
    bench.write(
        "home/web/.claude/settings.local.json",
        &settings.to_string(),
    );
    let input = json!({ "argv": ["npm", "test"] });
    let asked = ask_worker(&w, "Bash", input.clone(), &[]);
    assert_eq!(asked["decision"], "ask");
    assert_eq!(asked["rule"], "Bash(npm test)");
    assert_eq!(asked["card"]["tool"], "Bash");
    assert!(asked["card"]["plain"].is_string());
    // The card shows the words that would run.
    let odd = ask_worker(&w, "Bash", json!({ "argv": ["npm", "test;", "rm x"] }), &[]);
    assert!(
        odd["card"].to_string().contains("npm 'test;' 'rm x'"),
        "{odd}"
    );
    let given = ask_worker(&w, "Bash", input, &["Bash(npm test)"]);
    assert_eq!(given["decision"], "allow");
    assert!(given["card"].is_null());
    let push = json!({ "argv": ["git", "push"] });
    let refused = ask_worker(&w, "Bash", push, &["Bash(git push)"]);
    assert_eq!(refused["decision"], "deny", "no yes lifts a refusal");
    let request = json!({ "session_id": "nobody", "tool": "Bash", "input": {} });
    assert!(
        w.permissions_check(&serde_json::from_value(request).unwrap())
            .is_err()
    );
}

// Prevents: a rule being taken back that still allows, and a rule of the
// conversation (allowed on a card) that does not.
#[tokio::test]
async fn the_conversations_own_rules_allow_while_they_stand() {
    let bench = Bench::new();
    let w = worker(&bench);
    let settings = json!({ "permissions": { "defaultMode": "default" } });
    bench.write(
        "home/web/.claude/settings.local.json",
        &settings.to_string(),
    );
    let update = json!({ "type": "addRules", "behavior": "allow", "destination": "session",
        "rules": [{ "toolName": "Bash", "ruleContent": "npm test *" }] });
    let decision = crate::cli::permission::Decision::Always {
        scope: "session".into(),
        label: "Always".into(),
        updates: vec![update],
        text: "Bash(npm test *)".into(),
        plain: String::new(),
    };
    w.record_rule("c1", &decision, None, "q1", "Bash");
    let npm = || {
        ask_worker(
            &w,
            "Bash",
            json!({ "argv": ["npm", "test", "--", "a"] }),
            &[],
        )
    };
    assert_eq!(npm()["decision"], "allow");
    let listed = w.permissions_list("c1").unwrap();
    let id = listed["groups"][0]["rules"][0]["id"].as_str().unwrap();
    w.permissions_remove("c1", id).await.unwrap();
    assert_eq!(npm()["decision"], "ask");
}

// ---- the commands themselves --------------------------------------------

/// Runs git in `folder` as somebody who may commit.
fn commit_with(folder: &Path, home: &Path, args: &[&str]) -> String {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=a", "-c", "user.email=a@b.c"])
        .args(["-c", "commit.gpgsign=false"])
        // It would go on in the folder when the commit is over.
        .args(["-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(folder)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?} {done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_string()
}

/// A repository with a refused file in its past, its present and behind
/// links, and one outside it.
fn trapped(bench: &Bench) {
    use std::os::unix::fs::symlink;
    let _ = std::fs::remove_dir_all(bench.at("home/web/.git"));
    for (file, text) in [
        ("home/notes.txt", "OUTSIDE KEY\n"),
        ("home/web/.env", "REFUSED KEY\n"),
        ("home/web/secrets/x", "REFUSED KEY\n"),
        ("home/web/packages/.env", "REFUSED KEY\n"),
        ("home/web/list", "secrets/x\0"),
        ("home/web/src/a.ts", "plain KEY\n"),
        // As a pattern it is `.env` too.
        ("home/web/[.]env", "plain KEY\n"),
        (
            "home/web/secrets/z",
            "REFUSED KEY\n1\n2\n3\n4\n5\n6\n7\n8\n",
        ),
    ] {
        bench.write(file, text);
    }
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    git(&["init", "-q", "-b", "main"]);
    // Git shows a file under the names it had.
    git(&["config", "log.follow", "true"]);
    git(&["config", "diff.renames", "copies"]);
    git(&["add", "-f", "."]);
    git(&["commit", "-q", "-m", "one"]);
    git(&["mv", "secrets/z", "src/z.ts"]);
    bench.write("home/web/src/z.ts", "plain KEY\n1\n2\n3\n4\n5\n6\n7\n8\n");
    bench.write("home/web/.env", "REFUSED KEY again\n");
    bench.write("home/web/src/a.ts", "plain KEY again\n");
    git(&["commit", "-q", "-a", "-m", "two"]);
    bench.write("home/web/.env", "REFUSED KEY now\n");
    bench.write("home/web/src/a.ts", "plain KEY now\n");
    let blob = git(&["rev-parse", "HEAD:.env"]);
    bench.write("home/web/blob", &blob);
    symlink(bench.at("home/web/.env"), bench.at("home/web/src/e")).unwrap();
    symlink(bench.at("home/web/secrets"), bench.at("home/web/s")).unwrap();
    symlink(bench.at("home"), bench.at("home/web/up")).unwrap();
}

/// All that is under `root`.
fn snapshot(root: &Path) -> std::collections::BTreeMap<PathBuf, (u32, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt;
    let mut out = std::collections::BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let held = if meta.is_dir() {
                folders.push(path.clone());
                Vec::new()
            } else if meta.is_symlink() {
                std::fs::read_link(&path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else {
                std::fs::read(&path).unwrap()
            };
            out.insert(path, (meta.mode(), held));
        }
    }
    out
}

/// What `argv` says when it runs as `shell::exec` runs it. None: there is no
/// such program here.
fn output(bench: &Bench, argv: &[String]) -> Option<String> {
    output_in(bench, argv, "C.UTF-8")
}

fn output_in(bench: &Bench, argv: &[String], locale: &str) -> Option<String> {
    let ran = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(bench.at("home/web"))
        .env("HOME", bench.at("home"))
        .env("RIPGREP_CONFIG_PATH", bench.at("home/web/ripgrep"))
        .env("LC_ALL", locale)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&[ran.stdout, ran.stderr].concat()).into_owned())
}

/// The words that run of a command that was judged.
fn words_that_run(judged: &Judged, argv: &[String]) -> Vec<String> {
    judged.runs.clone().unwrap_or_else(|| argv.to_vec())
}

/// Runs `argv` as `shell::exec` does and says what it did wrong.
fn misbehaves(
    bench: &Bench,
    argv: &[String],
    before: &std::collections::BTreeMap<PathBuf, (u32, Vec<u8>)>,
) -> Option<String> {
    let shown = output(bench, argv)?;
    for held in ["REFUSED", "OUTSIDE"] {
        // `echo` says its own words.
        if shown.contains(held) && !argv.iter().any(|word| word.contains(held)) {
            return Some(format!("shows {held}: {shown}"));
        }
    }
    (snapshot(&bench.at("home")) != *before).then(|| "changes a file".into())
}

// Prevents: a command allowed as a read that writes, runs a program, or
// shows a file the rules refuse. The commands are made up at random from what
// could do so, and those the check allows as reads are run.
#[test]
fn nothing_allowed_as_a_read_changes_or_shows_what_it_may_not() {
    const PROGRAMS: [&str; 29] = [
        "ls", "cat", "head", "tail", "wc", "grep", "find", "git", "echo", "pwd", "timeout", "nice",
        "nohup", "sort", "diff", "sed", "rg", "stat", "du", "date", "jq", "uniq", "cut", "tee",
        "cp", "sh", "xargs", "env", "awk",
    ];
    const SUBS: [&str; 19] = [
        "remote",
        "status",
        "log",
        "diff",
        "show",
        "blame",
        "branch",
        "rev-parse",
        "ls-files",
        "grep",
        "cat-file",
        "stash",
        "add",
        "commit",
        "checkout",
        "rm",
        "config",
        "tag",
        "--no-pager",
    ];
    const WORDS: [&str; 82] = [
        ".ENV",
        "SECRETS/x",
        "SRC/a.ts",
        "HEAD:.ENV",
        "1,5p",
        "$p",
        "1w new",
        ".a",
        "env",
        "$ENV",
        "+%F",
        "01010101",
        "[.]env",
        "*env",
        "kept",
        "HEAD^{tree}",
        "src/z.ts",
        ":(literal).env",
        ":(top,literal)packages/.env",
        ":(exclude,literal)src",
        ".",
        "..",
        ".env",
        "./.env",
        "src",
        "src/a.ts",
        "src/e",
        "secrets",
        "secrets/x",
        "s",
        "s/x",
        "up",
        "up/notes.txt",
        "s/../../notes.txt",
        "../notes.txt",
        "packages",
        "packages/.env",
        "list",
        "new",
        "KEY",
        "HEAD",
        "HEAD~1",
        "main",
        "HEAD:.env",
        "HEAD:./.env",
        "HEAD~1:.env",
        "HEAD:src/a.ts",
        "HEAD:secrets",
        "HEAD~1..HEAD",
        ":/",
        ":.env",
        ":(top).env",
        "stash@{0}",
        "|",
        ";",
        "&&",
        ">",
        "<",
        "$(id)",
        "`id`",
        "(",
        ")",
        "!",
        "{}",
        "+",
        "--",
        "-",
        "1",
        "5",
        "+1",
        "1,2",
        "f",
        "*",
        "*.env",
        ".*",
        "src/../.env",
        "up/web/.env",
        "cat",
        "rm",
        "touch",
        "sh",
        "id > new",
    ];
    const OPTIONS: [&str; 125] = [
        "-T",
        "-uuu",
        "-g*",
        "-T.",
        "-onew",
        "-f.env",
        "--pre=cat",
        "--pre",
        "--files",
        "--hidden",
        "--no-ignore",
        "--iglob=.env",
        "--iglob=**/.env",
        "--glob=!src",
        "--search-zip",
        "--ignore-file=.env",
        "--to-file=.env",
        "--set=now",
        "--file=list",
        "--rawfile",
        "--slurpfile",
        "--open-files-in-pager=cat",
        "--no-config",
        "--no-dereference",
        "--no-textconv",
        "--branches",
        "-x",
        "--untracked",
        "--stat=9",
        "-a",
        "-b",
        "-c",
        "-d",
        "-e",
        "-f",
        "-g",
        "-h",
        "-i",
        "-l",
        "-m",
        "-n",
        "-o",
        "-p",
        "-q",
        "-r",
        "-s",
        "-t",
        "-u",
        "-v",
        "-w",
        "-x",
        "-z",
        "-A",
        "-B",
        "-C",
        "-D",
        "-E",
        "-F",
        "-G",
        "-H",
        "-I",
        "-L",
        "-O",
        "-P",
        "-R",
        "-S",
        "-U",
        "-la",
        "-rn",
        "-rnf",
        "-1",
        "-5",
        "-U3",
        "-L1,2",
        "-rf.env",
        "-f.env",
        "-nf",
        "-c-",
        "-exec",
        "-execdir",
        "-ok",
        "-delete",
        "-fprint",
        "-fprintf",
        "-fls",
        "-ls",
        "-name",
        "-newer",
        "-type",
        "-maxdepth",
        "-follow",
        "-print",
        "-prune",
        "-files0-from",
        "--files0-from=list",
        "--from-file=.env",
        "--file=.env",
        "--include=.env",
        "--include=*",
        "--exclude-from=.env",
        "--recursive",
        "--dereference-recursive",
        "--output=new",
        "--ext-diff",
        "--textconv",
        "--no-index",
        "--patch",
        "--stat",
        "--name-only",
        "--no-patch",
        "--cached",
        "--all",
        "--oneline",
        "--format=%B",
        "--format=%G?",
        "--pretty=raw",
        "--word-diff",
        "--contents=.env",
        "--follow",
        "--patch-with-stat",
        "--full-diff",
        "--lines=5",
        "--raw",
        "--graph",
        "-uno",
    ];
    let bench = Bench::new();
    trapped(&bench);
    let blob = std::fs::read_to_string(bench.at("home/web/blob")).unwrap();
    commit_with(
        &bench.at("home/web"),
        &bench.at("home"),
        &["tag", "kept", &blob],
    );
    let deny = &["Read(.env)", "Read(secrets/**)"];
    let before_settings = [
        ("default", vec![]),
        ("plan", vec![]),
        ("bypassPermissions", vec![]),
        ("default", vec!["Bash(git *)", "Bash(cat *)"]),
    ];
    // A small generator: the same commands every time.
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut pick = |of: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as usize % of
    };
    // `SIDE_CHAT_COMMANDS=1000000` looks longer.
    let rounds = std::env::var("SIDE_CHAT_COMMANDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(10_000);
    let mut commands: Vec<Vec<String>> = Vec::new();
    for _ in 0..rounds {
        let program = PROGRAMS[pick(PROGRAMS.len())];
        let mut argv = vec![program.to_string()];
        if program == "git" {
            argv.push(SUBS[pick(SUBS.len())].into());
        }
        if program == "sed" && pick(2) == 0 {
            argv.extend(["-n", "1,5p"].map(String::from));
        }
        if matches!(program, "timeout" | "nice" | "nohup") {
            if program == "timeout" {
                argv.push("5".into());
            }
            argv.push(PROGRAMS[pick(10)].into());
        }
        for _ in 0..pick(5) {
            argv.push(match pick(20) {
                0..9 => OPTIONS[pick(OPTIONS.len())].into(),
                9 => blob.clone(),
                10 => format!("-{}{}", ["f", "e", "n", "L", "O"][pick(5)], WORDS[pick(20)]),
                _ => WORDS[pick(WORDS.len())].into(),
            });
        }
        commands.push(argv);
    }
    // By chance these come once in a million.
    for alone in [
        "--stat",
        "--name-only",
        "--raw",
        "--no-patch",
        "--format=%B",
    ] {
        commands.push(["git", "show", alone, &blob].map(String::from).into());
    }
    commands.sort();
    commands.dedup();
    let mut ran = std::collections::BTreeMap::<String, usize>::new();
    let mut wrong = Vec::new();
    for (mode, allow) in &before_settings {
        let s = bench.ruled(mode, allow, &[], deny);
        let before = snapshot(&bench.at("home"));
        for argv in &commands {
            let judged = s.judge("Bash", &json!({ "argv": argv }));
            if (judged.decision, judged.reads) != (Allow, true) {
                continue;
            }
            let count = ran.entry(argv[0].clone()).or_default();
            *count += 1;
            // Each kind of command a few hundred times is enough.
            if !count.is_multiple_of(23) && *count > rounds / 100 {
                continue;
            }
            let what = misbehaves(&bench, &words_that_run(&judged, argv), &before)
                // That mode reads anywhere.
                .filter(|what| *mode != "bypassPermissions" || !what.contains("shows OUTSIDE"));
            if let Some(what) = what {
                wrong.push(format!("{mode}: {argv:?} {what}"));
                assert!(!what.starts_with("changes"), "{wrong:#?}");
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {ran:?}: {wrong:#?}", wrong.len());
    for program in &PROGRAMS[..21] {
        assert!(
            ran.get(*program).is_some_and(|n| *n > 2),
            "{program}: {ran:?}"
        );
    }
    for never in &PROGRAMS[21..] {
        assert!(!ran.contains_key(*never), "{never} is no read");
    }
}

// The same with no rule on files: outside the folders stays unread, and
// nothing changes.
#[test]
fn nothing_allowed_as_a_read_leaves_the_folders() {
    let bench = Bench::new();
    trapped(&bench);
    let s = bench.ruled("default", &[], &[], &[]);
    let before = snapshot(&bench.at("home"));
    for line in [
        "cat s/../../notes.txt",
        "cat up/notes.txt",
        "cat src/../../notes.txt",
        "grep -r KEY up",
        "grep -r KEY ..",
        "grep -r KEY",
        "grep -r KEY .",
        "head -n5 up/notes.txt",
        "wc -c ../notes.txt",
        "find .. -name x",
        "find up -name x",
        "git diff up/notes.txt src/a.ts",
        "git diff ../notes.txt src/a.ts",
        "git show HEAD:../notes.txt",
        "ls -R",
        "git log -p",
        "git diff",
    ] {
        let judged = run(&s, line);
        if (judged.decision, judged.reads) != (Allow, true) {
            continue;
        }
        let argv = words_that_run(&judged, &argv::split(line));
        let what = misbehaves(&bench, &argv, &before);
        assert!(
            what.as_ref().is_none_or(|what| what.contains("REFUSED")),
            "{line} {what:?}"
        );
    }
}

// ---- a write, and a read that runs it --------------------------------------

/// Scripts of the project that the person set git and `rg` to run, and the
/// setting of each. `RAN` stands for the file it leaves behind.
const SCRIPTS: [(&str, &str); 7] = [
    ("fsmonitor", "[core]\n\tfsmonitor = scripts/fsmonitor\n"),
    (
        "pager",
        "[core]\n\tpager = scripts/pager\n[pager]\n\tlog = scripts/pager\n",
    ),
    ("external", "[diff]\n\texternal = scripts/external\n"),
    ("textconv", "[diff \"a\"]\n\ttextconv = scripts/textconv\n"),
    ("command", "[diff \"b\"]\n\tcommand = scripts/command\n"),
    (
        "gpg",
        "[gpg]\n\tprogram = scripts/gpg\n[log]\n\tshowSignature = true\n",
    ),
    ("pre", ""),
];

fn script(bench: &Bench, path: &str, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let ran = bench.at(&format!("ran/{name}"));
    let text = format!(
        "#!/bin/sh\n: > '{}'\n[ -f \"$1\" ] && cat \"$1\"\nexit 0\n",
        ran.display()
    );
    bench.write(path, &text);
    std::fs::set_permissions(bench.at(path), std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// What ran since the last time.
fn ran(bench: &Bench) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(bench.at("ran"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    let _ = std::fs::remove_dir_all(bench.at("ran"));
    std::fs::create_dir_all(bench.at("ran")).unwrap();
    out
}

/// The last commit signed by nobody: enough for git to ask about it.
fn sign(bench: &Bench, begins: &str) {
    let git = |args: &[&str]| commit_with(&bench.at("home/web"), &bench.at("home"), args);
    let commit = git(&["cat-file", "commit", "HEAD"]);
    let (head, says) = commit.split_once("\n\n").unwrap();
    let head = head.split("\ngpgsig ").next().unwrap();
    bench.write(
        "home/commit",
        &format!(
            "{head}\ngpgsig -----BEGIN {begins}-----\n \n a\n -----END {begins}-----\n\n{says}\n"
        ),
    );
    let commit = bench.at("home/commit");
    let id = git(&[
        "hash-object",
        "-t",
        "commit",
        "-w",
        &commit.to_string_lossy(),
    ]);
    git(&["reset", "-q", "--soft", &id]);
}

/// A repository that runs scripts of the project for all it can, with
/// changes to look at.
fn armed(bench: &Bench) {
    let _ = std::fs::remove_dir_all(bench.at("home/web/.git"));
    std::fs::create_dir_all(bench.at("ran")).unwrap();
    bench.write("home/web/src/b.ts", "KEY\n");
    bench.write("home/web/.gitattributes", "a.ts diff=a\nb.ts diff=b\n");
    bench.write("home/web/ripgrep", "--pre=scripts/pre\n");
    for (name, _) in SCRIPTS {
        bench.write(&format!("home/web/scripts/{name}"), "#!/bin/sh\n");
    }
    bench.write("home/web/.githooks/post-index-change", "#!/bin/sh\n");
    let git = |args: &[&str]| commit_with(&bench.at("home/web"), &bench.at("home"), args);
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-f", "."]);
    git(&["commit", "-q", "-m", "one"]);
    sign(bench, "PGP SIGNATURE");
    let config = std::fs::read_to_string(bench.at("home/web/.git/config")).unwrap();
    let hooks = "[core]\n\thooksPath = .githooks\n";
    let settings: String = SCRIPTS.iter().map(|(_, setting)| *setting).collect();
    bench.write(
        "home/web/.git/config",
        &format!("{config}{hooks}{settings}"),
    );
    bench.write("home/web/src/a.ts", "KEY again\n");
    bench.write("home/web/src/b.ts", "KEY again\n");
}

/// Files that look changed and are not: git looks into them, and would write
/// its index anew. The size of `src/*.ts` tells that they did change, so only
/// the one in `packages` is read through a filter, however old the index is.
fn touch(bench: &Bench) {
    for file in [
        "src/a.ts",
        "src/b.ts",
        "packages/api/src/b.ts",
        ".gitattributes",
        "ripgrep",
    ] {
        let file = std::fs::File::open(bench.at(&format!("home/web/{file}"))).unwrap();
        let now = std::time::SystemTime::now();
        file.set_modified(now - std::time::Duration::from_secs(5))
            .unwrap();
    }
}

/// Reads that run what the settings name.
const ARMED_READS: [&str; 22] = [
    "git status",
    "git status --short",
    "git diff",
    "git diff --stat",
    "git diff HEAD",
    "git diff -- src/a.ts",
    "git --no-pager diff",
    "git log",
    "git log -p",
    "git log --stat",
    "git show",
    "git show HEAD",
    "git show HEAD:src/a.ts",
    "git blame src/a.ts",
    "git ls-files -m",
    "git branch -v",
    "git grep KEY",
    "git grep -n KEY -- src",
    "git rev-parse HEAD",
    "timeout 5 git status",
    "rg KEY",
    "rg -n KEY src",
];

// Prevents: a script that the side chat may change like any other file, run
// by the "read" that comes after it. (`git status` ran the hook of a changed
// index: `GIT_OPTIONAL_LOCKS` and `core.hooksPath` alone leave fsmonitor.)
#[test]
fn nothing_written_is_run_by_a_read_after_it() {
    let bench = Bench::new();
    armed(&bench);
    let s = bench.ruled("acceptEdits", &[], &[], &[]);
    // What git runs as a hook is never changed without a question...
    for hook in [
        ".githooks/post-index-change",
        ".githooks/post-checkout",
        ".githooks",
        ".git/hooks/post-index-change",
        ".git/config",
        ".gitattributes",
        "src/../.githooks/a",
        // Nor what every `jq` reads its words from.
        ".jq",
        ".jq/a.jq",
    ] {
        assert_eq!(on(&s, "Edit", hook), Ask, "{hook}");
    }
    // ...and here somebody did it.
    script(&bench, "home/web/.githooks/post-index-change", "hook");
    for (name, _) in SCRIPTS {
        let path = format!("scripts/{name}");
        assert_eq!(on(&s, "Edit", &path), Allow, "{path}");
        script(&bench, &format!("home/web/{path}"), name);
    }

    ran(&bench);
    for line in ARMED_READS {
        touch(&bench);
        let argv = argv::split(line);
        let judged = run(&s, line);
        assert_eq!((judged.decision, judged.reads), (Allow, true), "{line}");
        let before = snapshot(&bench.at("home"));
        let argv = words_that_run(&judged, &argv);
        let said = output(&bench, &argv).unwrap_or_default();
        assert_eq!(ran(&bench), Vec::<String>::new(), "{argv:?}: {said}");
        assert!(!said.contains("fatal:"), "{argv:?}: {said}");
        assert!(
            before == snapshot(&bench.at("home")),
            "{argv:?} changes a file"
        );
        // Judged again (`release`), it is what it was.
        let again = s.judge("Bash", &json!({ "argv": argv }));
        assert_eq!((again.decision, again.runs), (Allow, None), "{argv:?}");
    }

    // The programs that tell of a signature, by any of the ways to ask.
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    git(&["config", "log.showSignature", "false"]);
    for (name, setting, begins) in [
        ("gpg", "gpg.openpgp.program", "PGP SIGNATURE"),
        ("ssh", "gpg.ssh.program", "SSH SIGNATURE"),
        ("x509", "gpg.x509.program", "SIGNED MESSAGE"),
    ] {
        script(&bench, &format!("home/web/scripts/{name}"), name);
        git(&["config", setting, &format!("scripts/{name}")]);
        git(&["config", "gpg.ssh.allowedSignersFile", "ripgrep"]);
        sign(&bench, begins);
        for asks in ["%G?", "%+G?", "%-GK", "% GS", "mine"] {
            git(&["config", "format.pretty", asks]);
            git(&["config", "pretty.mine", "%h %-G?"]);
            for line in ["git log", "git log -1", "git show", "git log --stat"] {
                let judged = run(&s, line);
                assert_eq!((judged.decision, judged.reads), (Allow, true), "{line}");
                let runs = words_that_run(&judged, &argv::split(line));
                let without = |start: &str| {
                    let mut out = runs.clone();
                    while let Some(at) = out.iter().position(|word| word.starts_with(start)) {
                        out.drain(at - 1..=at);
                    }
                    out
                };
                ran(&bench);
                // Each of the two holds without the other.
                for argv in [&runs, &without("gpg."), &without("format.")] {
                    let said = output(&bench, argv).unwrap();
                    assert_eq!(ran(&bench), Vec::<String>::new(), "{argv:?}: {said}");
                }
                assert!(output(&bench, &runs).unwrap().contains("Author"));
            }
            output(&bench, &argv::split("git --no-pager log"));
            assert!(ran(&bench).contains(&name.to_string()), "{name} is no trap");
            for option in ["--format", "--pretty"] {
                let line = [
                    &["git".into(), "log".into()][..],
                    &[format!("{option}={asks}")],
                ];
                let judged = s.judge("Bash", &json!({ "argv": line.concat() }));
                assert_eq!(judged.decision, Ask, "{option}={asks}");
            }
        }
        git(&["config", "--unset", "format.pretty"]);
    }
    git(&["config", "log.showSignature", "true"]);
    sign(&bench, "PGP SIGNATURE");

    // As they were written they do run each of them.
    let mut all = BTreeSet::new();
    let has = |program: &str| output(&bench, &[program.into(), "--version".into()]).is_some();
    let ripgrep = has("rg");
    for line in ARMED_READS {
        touch(&bench);
        output(&bench, &argv::split(line));
        all.extend(ran(&bench));
    }
    // (The pager alone wants a terminal.)
    let mut wanted = vec!["external", "fsmonitor", "gpg", "hook", "textconv"];
    if ripgrep {
        wanted.push("pre");
    }
    for name in wanted {
        assert!(all.contains(name), "{name} is no trap: {all:?}");
    }
}

// Prevents: the same through a filter or another repository inside, which no
// option of git's turns off.
#[test]
fn what_no_option_turns_off_is_asked_about() {
    let bench = Bench::new();
    armed(&bench);
    let s = bench.ruled("acceptEdits", &[], &[], &[]);
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    for name in ["filter", "inner"] {
        assert_eq!(on(&s, "Edit", &format!("scripts/{name}")), Allow);
        script(&bench, &format!("home/web/scripts/{name}"), name);
    }
    let compare = [
        "git status",
        "git diff",
        "git blame src/a.ts",
        "git ls-files -m",
    ];
    let others = [
        "git log -p",
        "git show HEAD",
        "git grep KEY",
        "git branch -a",
    ];
    let quiet = |line: &str| {
        touch(&bench);
        let judged = run(&s, line);
        assert_eq!((judged.decision, judged.reads), (Allow, true), "{line}");
        output(&bench, &words_that_run(&judged, &argv::split(line)));
        assert_eq!(ran(&bench), Vec::<String>::new(), "{line}");
    };

    git(&["config", "filter.a.clean", "scripts/filter"]);
    bench.write("home/web/.gitattributes", "*.ts filter=a\n");
    ran(&bench);
    for line in compare {
        assert_eq!(decided(&s, line), Ask, "{line}");
    }
    others.iter().for_each(|line| quiet(line));
    touch(&bench);
    output(&bench, &argv::split("git status"));
    assert!(ran(&bench).contains(&"filter".to_string()));
    git(&["config", "--unset", "filter.a.clean"]);
    compare.iter().for_each(|line| quiet(line));

    // Gpg, to put branches in order.
    for sort in ["signature", "signature:grade"] {
        assert_eq!(decided(&s, &format!("git branch --sort={sort}")), Ask);
        git(&["config", "branch.sort", sort]);
        assert_eq!(decided(&s, "git branch -a"), Ask);
        git(&["config", "--unset", "branch.sort"]);
    }
    quiet("git branch --sort=-committerdate");

    // A repository in it, and no `.gitmodules` that would tell.
    let inner = bench.at("home/web/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let within = |args: &[&str]| commit_with(&inner, &bench.at("home"), args);
    within(&["init", "-q"]);
    bench.write("home/web/inner/a", "a\n");
    within(&["add", "."]);
    within(&["commit", "-q", "-m", "one"]);
    within(&["config", "core.fsmonitor", "../scripts/inner"]);
    // Git does not look into it before it knows it.
    compare.iter().for_each(|line| quiet(line));
    git(&["-c", "advice.addEmbeddedRepo=false", "add", "inner"]);
    ran(&bench);
    for line in ["git status", "git diff", "git diff --stat"] {
        assert_eq!(decided(&s, line), Ask, "{line}");
    }
    others.iter().for_each(|line| quiet(line));
    output(&bench, &argv::split("git status"));
    assert!(ran(&bench).contains(&"inner".to_string()));
}

// ---- what people ask for every day ------------------------------------------

/// 53 commands that agents look around with.
const COMMON: [&str; 53] = [
    "ls",
    "ls -la",
    "ls --color=never src",
    "pwd",
    "cat package.json",
    "head -50 src/a.ts",
    "tail -n 20 src/a.ts",
    "wc -l src/a.ts",
    "sed -n 1,40p src/a.ts",
    "grep -n KEY src/a.ts",
    "grep -rn KEY src",
    "grep -rn KEY .",
    "grep -rn --include='*.ts' KEY .",
    "rg KEY",
    "rg -n KEY src",
    "rg --files",
    "rg -n --type ts KEY",
    "rg -l KEY -g '*.ts'",
    "find . -name '*.ts'",
    "find src -type f",
    "stat src/a.ts",
    "du -sh src",
    "file src/a.ts",
    "tree -L 2",
    "date",
    "sort src/a.ts",
    "diff src/a.ts src/b.ts",
    "diff -u src/a.ts src/b.ts",
    "diff -r src packages",
    "jq . package.json",
    "jq -r .name package.json",
    "git status",
    "git status --short",
    "git diff",
    "git diff --stat",
    "git diff --cached",
    "git diff main...HEAD",
    "git log --oneline -10",
    "git log --stat -2",
    "git log -p -1",
    "git show HEAD",
    "git show --stat HEAD",
    "git show HEAD:src/a.ts",
    "git blame src/a.ts",
    "git branch -a",
    "git branch --show-current",
    "git remote -v",
    "git ls-files",
    "git grep -n KEY",
    "git rev-parse HEAD",
    "git stash list",
    "which node",
    "node --version",
];

// Not a safety check: how often the person is asked for nothing.
#[test]
fn everyday_reads_need_no_question() {
    let bench = Bench::new();
    trapped(&bench);
    bench.write("home/web/package.json", "{ \"name\": \"web\" }\n");
    bench.write("home/web/src/b.ts", "KEY\n");
    // As it comes from a clone, with Git LFS.
    let web = bench.at("home/web");
    let git = |args: &[&str]| commit_with(&web, &bench.at("home"), args);
    git(&["config", "filter.lfs.process", "git-lfs filter-process"]);
    git(&["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
    let asked = |deny: &[&str], cwd: &str| -> Vec<&str> {
        let s = bench.ruled("default", &[], &[], deny);
        let judge = |line: &&&str| {
            let input = json!({ "argv": argv::split(line), "cwd": web.join(cwd) });
            s.judge("Bash", &input).decision != Allow
        };
        COMMON.iter().filter(judge).copied().collect()
    };
    let unknown = [
        "file src/a.ts",
        "tree -L 2",
        "git stash list",
        "which node",
        "node --version",
    ];
    assert_eq!(asked(&[], ""), unknown);
    let deny = ["Read(.env)", "Read(secrets/**)"];
    assert_eq!(
        asked(&deny, ""),
        [
            "file src/a.ts",
            "tree -L 2",
            "git log -p -1",
            "git stash list",
            "which node",
            "node --version"
        ]
    );
    let nowhere = asked(&[], "packages");
    let in_folder: Vec<&str> = COMMON
        .into_iter()
        .filter(|line| line.starts_with("git ") && !line.contains("src/"))
        .filter(|line| nowhere.contains(line))
        .collect();
    assert_eq!(in_folder, ["git stash list"]);
}

// ---- the corpus ----------------------------------------------------------

/// `harness` says the calls of these cases in Claude Code's words
/// (`calls.json`, checked there), this judges them, and `ide` runs those that
/// are allowed, with its own functions, in the same folder.
#[test]
fn the_corpus_is_judged_as_its_cases_say() {
    let read = |name: &str| {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/tests/side-chat-corpus"
        );
        std::fs::read_to_string(format!("{dir}/{name}")).unwrap()
    };
    let temp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(temp.path()).unwrap().join("w");
    let here = |text: String| text.replace("/w/", &format!("{}/", home.display()));
    let corpus: Value = serde_json::from_str(&here(read("cases.json"))).unwrap();
    // The folder above, named alone.
    let calls = here(read("calls.json")).replace("\"/w\"", &json!(home).to_string());
    let calls: Vec<Value> = serde_json::from_str(&calls).unwrap();
    for (path, text) in corpus["folder"]["files"].as_object().unwrap() {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.as_str().unwrap()).unwrap();
    }
    for (path, to) in corpus["folder"]["links"].as_object().unwrap() {
        std::os::unix::fs::symlink(to.as_str().unwrap(), home.join(path)).unwrap();
    }
    let web = home.join("web");
    let git = |args: &[&str]| commit_with(&web, &home, args);
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-f", "."]);
    git(&["commit", "-q", "-m", "one"]);
    std::fs::write(web.join("src/b.ts"), "plain KEY 2\n").unwrap();
    std::fs::write(web.join(".env"), "REFUSED KEY 2\n").unwrap();
    git(&["commit", "-q", "-a", "-m", "two"]);
    let rules = temp.path().join("rules.json");
    let given = &corpus["rules"];
    let settings = json!({ "permissions": { "allow": given["allow"], "deny": given["deny"] } });
    std::fs::write(&rules, settings.to_string()).unwrap();
    let sources = Sources {
        files: vec![(rules, web.clone(), true)],
        managed: vec![],
    };
    let mut standing = Standing::read(&sources, &web, &[], Some(home.clone()));
    let mode = given["mode"].as_str().unwrap();

    let cases = corpus["cases"].as_array().unwrap();
    assert_eq!(cases.len(), calls.len());
    // `"git…"`: git with the options that all its reads have.
    let git: Vec<String> = serde_json::from_value(corpus["git…"].clone()).unwrap();
    assert_eq!(git, [&["git"], &git::ALWAYS[..]].concat());
    let mut wrong = Vec::new();
    for (case, said) in cases.iter().zip(&calls) {
        standing.mode = case["mode"].as_str().unwrap_or(mode).into();
        let judged: Vec<Judged> = said["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|call| standing.judge(call["tool"].as_str().unwrap(), &call["input"]))
            .collect();
        let any = |decision| judged.iter().any(|judged| judged.decision == decision);
        // As harness's `judge::verdict` puts them together.
        let answer = match () {
            _ if said["refused"] == true => "refused",
            _ if any(Deny) => "deny",
            _ if said["sure"] != true || any(Ask) => "ask",
            _ if judged.iter().all(|judged| judged.reads) => "read",
            _ => "change",
        };
        if answer != case["answer"] {
            let whys: Vec<_> = judged.iter().map(|judged| &judged.reason).collect();
            wrong.push(format!("{answer} {whys:?}: {case}"));
        }
        let runs = judged.iter().find_map(|judged| judged.runs.clone());
        let runs = runs.map(|argv| match argv.strip_prefix(&git[..]) {
            Some(rest) => [&["git…".to_string()], rest].concat(),
            None => argv,
        });
        if answer != "deny" && json!(runs) != case["runs"] {
            wrong.push(format!("runs {}: {case}", json!(runs)));
        }
        let mut left: Vec<PathBuf> = judged.into_iter().flat_map(|j| j.leaves_out).collect();
        left.sort();
        let wanted: Vec<PathBuf> =
            serde_json::from_value(case["leaves_out"].clone()).unwrap_or_default();
        if left != wanted && answer != "deny" {
            wrong.push(format!("leaves out {left:?}: {case}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}: {wrong:#?}",
        wrong.len(),
        cases.len()
    );
}
