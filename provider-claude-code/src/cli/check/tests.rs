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
            "home/web/.git/config",
        ] {
            bench.write(file, "x");
        }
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

fn run(standing: &Standing, command: &str) -> Judged {
    standing.judge("Bash", &json!({ "command": command }))
}

fn decided(standing: &Standing, command: &str) -> Decision {
    run(standing, command).decision
}

fn on(standing: &Standing, tool: &str, path: &str) -> Decision {
    standing.judge(tool, &json!({ "file_path": path })).decision
}

use Decision::{Allow, Ask, Deny};

#[test]
fn a_line_runs_when_every_command_of_it_is_allowed_or_only_reads() {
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
        "NODE_ENV=test npm test",
        "timeout 60 npm test",
        "npm test 2>&1 | head -20",
        "git status && npm test > /dev/null",
        "cd packages/api && npm test",
    ] {
        assert_eq!(decided(&s, allowed), Allow, "{allowed}");
        assert!(!run(&s, allowed).reads, "{allowed}");
    }
    for asked in [
        "npm testing",
        "npm test && rm -r build",
        "npm test; curl example.com",
        "npm test $(rm -r build)",
        "npm test `rm -r build`",
        "npm test & rm -r build",
        "npm test\nrm -r build",
        "make lint --fix",
        "PATH=/tmp npm test",
        "npm test > out.txt",
        "npm test | tee out.txt",
        "cd / && npm test",
        "cd packages/api; npm test",
        "cd .. && npm test",
    ] {
        assert_eq!(decided(&s, asked), Ask, "{asked}");
    }
}

#[test]
fn what_only_reads_the_folders_needs_no_rule() {
    let bench = Bench::new();
    let s = bench.ruled("default", &[], &[], &[]);
    for reading in [
        "ls -la",
        "cat src/a.ts",
        "grep -rn 'x' src | head -5 | sort | uniq -c",
        "find . -name '*.ts'",
        "cd packages/api && ls src",
        "git log --oneline -5",
        "git diff main..HEAD src/a.ts",
        "git show HEAD:src/a.ts",
        "echo \"a > b\"",
        "wc -l < src/a.ts",
    ] {
        let judged = run(&s, reading);
        assert_eq!((judged.decision, judged.reads), (Allow, true), "{reading}");
    }
    for not in [
        "cat /etc/hosts",
        "cat ../notes.txt",
        "cat ~/notes.txt",
        "ls packages/../..",
        "grep x --file=/etc/hosts src",
        "find . -delete",
        "find . -name x -exec rm {} +",
        "find * -name x",
        "echo /etc/hosts | xargs cat",
        "sort -o src/a.ts src/a.ts",
        "uniq src/a.ts src/b.ts",
        "echo x > src/a.ts",
        "cat < /etc/hosts",
        "git diff --output=x",
        "git diff --no-index a b",
        "git -C .. status",
        "git -c core.fsmonitor=x status",
        "git push",
        "git branch new",
        "cd packages/api && git status",
        "node -e 1",
    ] {
        let judged = run(&s, not);
        assert_eq!((judged.decision, judged.reads), (Ask, false), "{not}");
    }
    std::os::unix::fs::symlink(bench.at("home/.ssh"), bench.at("home/web/link")).unwrap();
    assert_eq!(decided(&s, "cat link/key"), Ask, "a link out of the folder");
    let elsewhere = json!({ "command": "ls", "cwd": bench.at("home").to_str().unwrap() });
    assert_eq!(s.judge("Bash", &elsewhere).decision, Ask);
    let below = json!({ "command": "ls src", "cwd": "packages/api" });
    assert_eq!(s.judge("Bash", &below).decision, Allow);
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
        "npm test && git push",
        "echo \"$(git push)\"",
        "for r in a; do git push $r; done",
        "X=1 timeout -k 5 30 git push origin",
        "cat .env",
        "cat packages/../.env",
        "cp .env /tmp/x",
        "cat < .env",
        "echo $(cat .env)",
    ] {
        assert_eq!(decided(&s, refused), Deny, "{refused}");
    }
    assert!(
        run(&s, "git push")
            .reason
            .unwrap()
            .contains("Bash(git push *)")
    );
    for asked in ["cd /tmp && git clean -f", "echo \"$(git clean -f)\""] {
        assert_eq!(decided(&s, asked), Ask, "{asked}");
    }
    for runs in [
        "npm run build",
        "echo $HOME > /tmp/x",
        "echo \"git push x\"",
    ] {
        assert_eq!(decided(&s, runs), Allow, "{runs}");
    }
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
        "/bin/rm -rf ~".into(),
        "rm -rf ~/".into(),
        "rm -rf $HOME".into(),
        "rm -rf \"$DIR\"/*".into(),
        "rm -rf .".into(),
        "rm -rf ..".into(),
        "rm -rf *".into(),
        "rm -rf ./*".into(),
        "cd src && rm -rf ../../web".into(),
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
    assert_eq!(decided(&s, "echo x > src/a.ts"), Deny);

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
    assert_eq!(decided(&s, "anything $(at all)"), Allow);
    assert_eq!(decided(&s, "anything > .git/hooks/x"), Ask);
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
        "https://acme.dev/",
        "file:///etc/hosts",
        "x",
    ] {
        assert_eq!(fetch(asked), Ask, "{asked}");
    }
    assert_eq!(fetch("https://evil.org/"), Deny);
    let asked = s.judge("WebFetch", &json!({ "url": "https://other.org/x?y" }));
    assert_eq!(asked.rule.as_deref(), Some("WebFetch(domain:other.org)"));
}

#[test]
fn an_offered_rule_allows_this_call_and_no_other() {
    let bench = Bench::new();
    let mut s = bench.ruled("default", &[], &[], &[]);
    let rule = |s: &Standing, command: &str| run(s, command).rule;
    assert_eq!(
        rule(&s, "npm test -- a 2>&1 | head -3").as_deref(),
        Some("Bash(npm test -- a)")
    );
    for none in [
        "npm test && npm run build",
        "npm test *.ts",
        "npm test > out.txt",
        "npm test $X",
    ] {
        assert_eq!(rule(&s, none), None, "{none}");
    }
    let given = Rule::parse("Bash(npm test -- a)", &s.cwd).unwrap();
    s.rules.allow.push(given);
    assert_eq!(decided(&s, "npm test -- a | head -9"), Allow);
    assert_eq!(decided(&s, "npm test -- ab"), Ask);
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
    let npm = || ask_worker(&w, "Bash", json!({ "command": "npm i" }), &[]);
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
    let input = json!({ "command": "npm test" });
    let asked = ask_worker(&w, "Bash", input.clone(), &[]);
    assert_eq!(asked["decision"], "ask");
    assert_eq!(asked["rule"], "Bash(npm test)");
    assert_eq!(asked["card"]["tool"], "Bash");
    assert!(asked["card"]["plain"].is_string());
    let given = ask_worker(&w, "Bash", input, &["Bash(npm test)"]);
    assert_eq!(given["decision"], "allow");
    assert!(given["card"].is_null());
    let push = json!({ "command": "git push" });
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
    let npm = || ask_worker(&w, "Bash", json!({ "command": "npm test -- a" }), &[]);
    assert_eq!(npm()["decision"], "allow");
    let listed = w.permissions_list("c1").unwrap();
    let id = listed["groups"][0]["rules"][0]["id"].as_str().unwrap();
    w.permissions_remove("c1", id).await.unwrap();
    assert_eq!(npm()["decision"], "ask");
}
