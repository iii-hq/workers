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
        bench.write("home/web/.git/config", "[core]\n\tbare = false\n");
        bench
    }

    fn at(&self, path: &str) -> PathBuf {
        std::fs::canonicalize(self.root.path()).unwrap().join(path)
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
        "sort src/a.ts",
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
    assert_eq!(
        s.judge("Bash", &git).decision,
        Ask,
        "not the repository's top"
    );
}

// Prevents: a "read" of git's that runs what the repository's own settings
// say, or fetches what is missing.
#[test]
fn git_reads_only_a_repository_that_runs_nothing() {
    let bench = Bench::new();
    let s = bench.ruled("default", &[], &[], &[]);
    let status = |config: &str| {
        bench.write("home/web/.git/config", config);
        decided(&s, "git status")
    };
    assert_eq!(status("[core]\n\tbare = false\n"), Allow);
    for config in [
        "[core]\n\tfsmonitor = ./x\n",
        "[diff]\n\texternal = ./x\n",
        "[Diff \"a\"]\n\ttextconv = ./x\n",
        "[filter \"a\"]\n\tclean = ./x\n",
        "[include]\n\tpath = x\n",
        "[remote \"origin\"]\n\tpromisor = true\n",
    ] {
        assert_eq!(status(config), Ask, "{config}");
    }
    status("[core]\n");
    bench.write("home/web/.gitmodules", "");
    assert_eq!(decided(&s, "git status"), Ask);
    // A worktree reads its main checkout's settings.
    let main = bench.at("home/web");
    let kept = format!("{}/.git/worktrees/tree", main.display());
    bench.write("home/tree/.git", &format!("gitdir: {kept}\n"));
    bench.write("home/web/.git/worktrees/tree/commondir", "../..\n");
    assert!(is_plain_repository(&bench.at("home/tree")));
    bench.write("home/web/.git/config", "[core]\n\tfsmonitor = ./x\n");
    assert!(!is_plain_repository(&bench.at("home/tree")));
    assert!(!is_plain_repository(&bench.at("home")));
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
        "grep -r KEY .",
        "grep -r KEY",
        "grep -R KEY",
        "grep KEY --recursive .",
        "cat secrets/deep/x",
        "ls secrets",
        "du .env",
        "tar cf - .",
        "cp -r . /tmp/x",
        "cp -r secrets /tmp/x",
        "rg KEY",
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
            "git log -p",
            "git diff",
            "git stash show -p",
            "git grep KEY",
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
    }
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
    for line in ["cat .env", "grep -r KEY .", "node x .env"] {
        assert_eq!(decided(&s, line), Ask, "{line}");
    }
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
        [
            ".env",
            "packages/api/src/b.ts",
            "secrets/deep/x",
            "src/a.ts"
        ]
        .map(|file| bench.at("home/web").join(file))
    );
    assert_eq!(search(&s, ".env").decision, Deny);
    assert_eq!(search(&s, "secrets").decision, Deny);
    // Asked about for another reason, it still says what to leave out.
    let judged = search(&s, "..");
    assert_eq!(judged.decision, Ask);
    assert!(judged.leaves_out.contains(&bench.at("home/web/.env")));
    for n in 0..=WALK_NAMED {
        bench.write(&format!("home/web/many/{n}/.env"), "x");
    }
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
    ] {
        bench.write(file, text);
    }
    let web = bench.at("home/web");
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=a",
                "-c",
                "user.email=a@b.c",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&web)
            .env("HOME", bench.at("home"))
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?} {done:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "-f", "."]);
    git(&["commit", "-q", "-m", "one"]);
    bench.write("home/web/.env", "REFUSED KEY again\n");
    bench.write("home/web/src/a.ts", "plain KEY again\n");
    git(&["commit", "-q", "-a", "-m", "two"]);
    bench.write("home/web/.env", "REFUSED KEY now\n");
    let blob = git(&["rev-parse", "HEAD:.env"]);
    bench.write("home/web/blob", &blob);
    symlink(bench.at("home/web/.env"), bench.at("home/web/src/e")).unwrap();
    symlink(bench.at("home/web/secrets"), bench.at("home/web/s")).unwrap();
    symlink(bench.at("home"), bench.at("home/web/up")).unwrap();
}

/// All that is under `root`, but what git refreshes while it reads.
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
            } else if path.ends_with(".git/index") {
                continue;
            } else {
                std::fs::read(&path).unwrap()
            };
            out.insert(path, (meta.mode(), held));
        }
    }
    out
}

/// Runs `argv` as `shell::exec` does and says what it did wrong.
fn misbehaves(
    bench: &Bench,
    argv: &[String],
    before: &std::collections::BTreeMap<PathBuf, (u32, Vec<u8>)>,
) -> Option<String> {
    let ran = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(bench.at("home/web"))
        .env("HOME", bench.at("home"))
        .stdin(std::process::Stdio::null())
        .output();
    let shown = match ran {
        Ok(ran) => [ran.stdout, ran.stderr].concat(),
        Err(_) => return None,
    };
    let shown = String::from_utf8_lossy(&shown);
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
    const PROGRAMS: [&str; 24] = [
        "ls", "cat", "head", "tail", "wc", "grep", "find", "git", "echo", "pwd", "timeout", "nice",
        "nohup", "sort", "uniq", "cut", "diff", "tee", "cp", "sh", "xargs", "env", "sed", "awk",
    ];
    const SUBS: [&str; 18] = [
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
    const WORDS: [&str; 62] = [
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
    const OPTIONS: [&str; 96] = [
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
        .unwrap_or(25_000);
    let mut commands: Vec<Vec<String>> = Vec::new();
    for _ in 0..rounds {
        let program = PROGRAMS[pick(PROGRAMS.len())];
        let mut argv = vec![program.to_string()];
        if program == "git" {
            argv.push(SUBS[pick(SUBS.len())].into());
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
            let what = misbehaves(&bench, argv, &before)
                // That mode reads anywhere.
                .filter(|what| *mode != "bypassPermissions" || !what.contains("shows OUTSIDE"));
            if let Some(what) = what {
                wrong.push(format!("{mode}: {argv:?} {what}"));
                assert!(!what.starts_with("changes"), "{wrong:#?}");
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {ran:?}: {wrong:#?}", wrong.len());
    for program in &PROGRAMS[..10] {
        assert!(
            ran.get(*program).is_some_and(|n| *n > 2),
            "{program}: {ran:?}"
        );
    }
    for never in &PROGRAMS[13..] {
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
        let argv = argv::split(line);
        let what = misbehaves(&bench, &argv, &before);
        assert!(
            what.as_ref().is_none_or(|what| what.contains("REFUSED")),
            "{line} {what:?}"
        );
    }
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
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&web)
        .status();
    assert!(git.unwrap().success());
    let rules = temp.path().join("rules.json");
    let given = &corpus["rules"];
    let settings = json!({ "permissions": { "allow": given["allow"], "deny": given["deny"] } });
    std::fs::write(&rules, settings.to_string()).unwrap();
    let sources = Sources {
        files: vec![(rules, web.clone(), true)],
        managed: vec![],
    };
    let mut standing = Standing::read(&sources, &web, &[], Some(home.clone()));
    standing.mode = given["mode"].as_str().unwrap().into();

    let cases = corpus["cases"].as_array().unwrap();
    assert_eq!(cases.len(), calls.len());
    let mut wrong = Vec::new();
    for (case, said) in cases.iter().zip(&calls) {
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
