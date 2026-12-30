use super::*;

fn call(function: &str, payload: Value) -> Value {
    json!({ "type": "function_call", "id": "c1", "function_id": "agent_call",
        "arguments": { "function": function, "description": "Running the tests", "payload": payload } })
}

/// Whether the agent's `named` is a test that `call` ran in `ws`.
fn tests(ws: &Path, named: &str, call: &Value) -> bool {
    let ran = shell_of(call).and_then(|shell| shell.ran(ws));
    steps_of(named)
        .zip(ran)
        .is_some_and(|(named, ran)| is_in(&named, &ran))
}

#[test]
fn a_command_is_a_test_only_when_its_end_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().canonicalize().unwrap();
    std::fs::create_dir(ws.join("api")).unwrap();
    let other = tempfile::tempdir().unwrap();
    let there = other.path().canonicalize().unwrap();
    let cwd = ws.to_str().unwrap();
    let exec = |payload: Value| {
        let mut payload = payload;
        if payload["cwd"].is_null() {
            payload["cwd"] = json!(cwd);
        }
        call(SHELL, payload)
    };
    let sh = |script: &str| exec(json!({ "command": "sh", "args": ["-c", script] }));

    // As it was run, or the step of it that is the test.
    for (named, ran) in [
        ("pnpm test", exec(json!({ "command": "pnpm test" }))),
        (
            "pnpm  test",
            exec(json!({ "command": "pnpm", "args": ["test"] })),
        ),
        ("pnpm test", sh("cd api && pnpm test 2>&1")),
        ("cd api && pnpm test", sh("cd api && pnpm test")),
        (
            "npm ci && npm test",
            sh("npm ci && npm test && npm run build"),
        ),
        ("pytest -k 'a or b'", sh("pytest -k \"a or b\"")),
        (
            "cargo test",
            call(CLAUDE_CODE, json!({ "command": "cargo test" })),
        ),
        (
            "cargo test",
            json!({ "id": "c1", "function_id": CLAUDE_CODE, "arguments": { "command": "cargo test" } }),
        ),
        (
            "node server.js",
            exec(json!({ "command": "node server.js", "cwd": "api" })),
        ),
        (
            "go test ./...",
            call(SHELL, json!({ "command": "go test ./..." })),
        ),
    ] {
        assert!(tests(&ws, named, &ran), "{named}: {ran}");
    }

    let out = there.to_str().unwrap();
    for (named, ran) in [
        // Its end is of something else, or nobody can tell what ran.
        ("pnpm test", sh("pnpm test | tail -20")),
        ("pnpm test", sh("pnpm test; echo done")),
        ("pnpm test", sh("pnpm test || true")),
        ("pnpm test", sh("pnpm test &")),
        ("pnpm test", sh("$RUNNER && pnpm test")),
        ("pnpm test", sh("true `x` && pnpm test")),
        ("pnpm test", sh("true\npnpm test\ntrue")),
        ("pnpm test", sh("exit 0 && pnpm test")),
        ("pnpm test", sh("exec true && pnpm test")),
        ("pnpm test", sh("! pnpm test")),
        ("pnpm test", sh("true # && pnpm test")),
        ("pnpm test", sh("true > x && pnpm test")),
        // No shell reads this one: it prints the words.
        (
            "pnpm test",
            exec(json!({ "command": "echo ok && pnpm test" })),
        ),
        // Not that command.
        ("pnpm test", sh("pnpm test:unit")),
        ("pnpm test", sh("echo pnpm test")),
        ("pnpm test api", sh("pnpm test")),
        // Not a test.
        ("pnpm build", sh("pnpm build")),
        ("cargo clippy", sh("cargo clippy")),
        ("ls", sh("ls")),
        ("npm run typecheck", sh("npm run typecheck")),
        ("cargo test --no-run", sh("cargo test --no-run")),
        ("pytest --collect-only", sh("pytest --collect-only")),
        (
            "python3 -m py_compile a.py",
            sh("python3 -m py_compile a.py"),
        ),
        // Not in the fix's copy.
        (
            "pnpm test",
            exec(json!({ "command": "pnpm test", "cwd": out })),
        ),
        ("pnpm test", sh(&format!("cd {out} && pnpm test"))),
        ("pnpm test", sh("cd .. && pnpm test")),
        ("pnpm test", sh("cd - && pnpm test")),
        (
            &format!("npm --prefix {out} test"),
            sh(&format!("npm --prefix {out} test")),
        ),
        ("npm --prefix ../x test", sh("npm --prefix ../x test")),
        // Not on this machine, or not to its end.
        (
            "pnpm test",
            exec(json!({ "command": "pnpm test", "target": { "kind": "sandbox", "id": "s" } })),
        ),
        (
            "pnpm test",
            json!({ "function_id": "agent_call", "arguments": {
                "function": SHELL, "namespace": "other", "payload": { "command": "pnpm test", "cwd": cwd } } }),
        ),
        (
            "pnpm test",
            call(
                CLAUDE_CODE,
                json!({ "command": "pnpm test", "run_in_background": true }),
            ),
        ),
        (
            "pnpm test",
            call("shell::exec_bg", json!({ "command": "pnpm test" })),
        ),
    ] {
        assert!(!tests(&ws, named, &ran), "{named}: {ran}");
    }
}

#[test]
fn the_runners_of_many_languages_are_known() {
    for line in [
        "npm test",
        "npm start",
        "npm run test:unit",
        "pnpm --filter api test",
        "pnpm -r test",
        "yarn e2e",
        "bun test src",
        "npx vitest run",
        "pnpm exec playwright test",
        "./node_modules/.bin/jest",
        "CI=1 pnpm test",
        "env CI=1 pytest",
        ".venv/bin/pytest -q",
        "python3 -m unittest",
        "python workers/api/release.py",
        "uv run pytest",
        "cargo nextest run",
        "cargo run",
        "go run .",
        "bundle exec rspec",
        "./gradlew test",
        "make test",
        "node --test",
        "./scripts/run-tests.sh",
        "bash scripts/smoke.sh",
    ] {
        assert!(is_test(&steps_of(line).unwrap()[0]), "{line}");
    }
    for line in [
        "npm",
        "npm install",
        "npm run build",
        "pnpm --filter test build",
        "pnpm add test",
        "npx tsc",
        "python3 -c pass",
        "node -e 1",
        "make",
        "make build",
        "git commit -m test",
        "cat test.sh",
        "./deploy.sh",
        "bash deploy.sh",
        "env",
    ] {
        assert!(!is_test(&steps_of(line).unwrap()[0]), "{line}");
    }
}

#[test]
fn only_a_command_that_ended_well_passed() {
    let shell = |details: Value, is_error: bool| {
        json!({ "role": "function_result", "function_id": SHELL, "is_error": is_error,
            "timestamp": 7, "details": details })
    };
    assert_eq!(
        passed(&shell(json!({ "exit_code": 0, "timed_out": false }), false)),
        Some(7)
    );
    for details in [
        json!({ "exit_code": 1, "timed_out": false }),
        json!({ "exit_code": 0, "timed_out": true }),
        json!({ "exit_code": null }),
        Value::Null,
    ] {
        assert_eq!(passed(&shell(details.clone(), false)), None, "{details}");
    }
    assert_eq!(passed(&shell(json!({ "exit_code": 0 }), true)), None);
    let claude = |text: &str, is_error: bool| {
        json!({ "role": "function_result", "function_id": CLAUDE_CODE, "is_error": is_error,
            "timestamp": 7, "content": [{ "type": "text", "text": text }] })
    };
    assert_eq!(passed(&claude("12 passed", false)), Some(7));
    assert_eq!(passed(&claude("Exit code 1", true)), None);
    let goes_on = "Command running in background with ID: b1";
    assert_eq!(passed(&claude(goes_on, false)), None);
}

#[test]
fn what_is_wrong_in_it_never_refuses_a_call() {
    let read = |changes: Value| {
        let mut call = json!({ "handoff_id": "h", "repository": "a/b", "branch": "b", "files": [],
            "message": "m", "pull_request": true });
        if !changes.is_null() {
            call["changes"] = changes;
        }
        let call: HandoffPushRequest = serde_json::from_value(call).unwrap();
        call.changes
    };
    for nothing in [
        Value::Null,
        json!("all of it"),
        json!({ "what": "x" }),
        json!(3),
    ] {
        assert_eq!(read(nothing.clone()), [], "{nothing}");
    }
    let said = read(json!([
        { "what": "A", "files": "a.rs", "tested": false, "more": 1 },
        { "files": ["b.rs", 3], "tested": ["x"] },
        "C",
        { "what": 4, "tested": true },
    ]));
    let one = |what: Option<&str>, files: &[&str], tested: Option<&str>| SaidChange {
        what: what.map(str::to_owned),
        files: files.iter().map(|f| (*f).to_owned()).collect(),
        tested: tested.map(str::to_owned),
    };
    assert_eq!(
        said,
        [
            one(Some("A"), &["a.rs"], Some("no")),
            one(None, &["b.rs"], None),
            one(None, &[], None),
            one(None, &[], Some("yes")),
        ]
    );
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn commit(dir: &Path) -> String {
    run(dir, &["add", "-A"]);
    run(dir, &["commit", "-q", "-m", "c"]);
    run(dir, &["rev-parse", "HEAD"])
}

fn fix(over: Option<&str>, told: Option<ToldChanges>) -> Fix {
    let mut fix = json!({ "project_id": null, "incident_id": null, "errors_since": null, "worker": null,
        "evidence": [], "study": null, "pull": null, "over": over, "told_changes": told });
    fix["project"] = json!({ "path": "/p", "repository": "a/b",
        "checkout": { "branch": "main", "head": "x", "dirty": false, "changed_files": [], "ahead": 0, "behind": 0 },
        "teams": [], "cloud_projects": [], "other_cloud_projects": [], "environments": [],
        "default_branch": "main", "environment": null, "importable": null, "github_access": null,
        "workspace": null, "fell_back_from": null, "cloud_project": null, "team": null });
    serde_json::from_value(fix).unwrap()
}

fn check(base: &str, commit: &str) -> Check {
    serde_json::from_value(json!({ "id": "c", "environment_id": "e", "commit": commit, "base": base,
        "checked_at": "2026-12-23T13:20:11Z", "duration_ms": 1, "problems": [], "run": null, "ready": true,
        "report": "", "here": { "problems": 0, "iii_version": null },
        "plan": { "status": "clean", "fingerprint": null, "digest": null, "blocking": 0, "warnings": 0,
            "at_least": false, "web_candidates": null, "error": null,
            "confirmations": { "resources": [], "overrides": [] } } }))
    .unwrap()
}

/// The changes and how many files are left out, with no message of the person's.
async fn of(
    ws: &Path,
    fix: &Fix,
    check: &Check,
    theirs: &[String],
    picked: &[Picked],
) -> Option<(Vec<FixChange>, u32)> {
    let changes = super::of(ws, fix, check, theirs, picked, None).await?;
    assert_eq!((changes.after_message, &changes.taken_out), (None, &vec![]));
    Some((changes.all, changes.more_files))
}

fn told(commit: &str, files: &[&str], tested: Option<&str>, seen: bool) -> ToldChanges {
    let change = ToldChange {
        what: Some("Reads the port".into()),
        files: files.iter().map(|f| (*f).to_owned()).collect(),
        tested: tested.map(str::to_owned),
        seen: seen.then_some(TestRun { began: 5, ended: 9 }),
    };
    ToldChanges {
        commit: commit.to_owned(),
        changes: vec![change],
    }
}

fn file(name: &str, added: u32, removed: u32, is: Option<FileIs>) -> FixFile {
    FixFile {
        file: name.into(),
        added: Some(added),
        removed: Some(removed),
        is,
    }
}

#[tokio::test]
async fn the_files_are_gits_and_the_ones_nobody_spoke_of_come_last() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let write = |name: &str, text: &[u8]| std::fs::write(ws.join(name), text).unwrap();
    run(ws, &["init", "-q", "-b", "main"]);
    write("server.ts", b"1\n2\n3\n");
    write("old name.ts", b"1\n");
    let base = commit(ws);
    run(ws, &["checkout", "-q", "-b", "fix"]);
    write("server.ts", b"1\n2\nthree\nfour\n");
    write("logo.png", b"\x00\x01\x02");
    write("health.ts", b"1\n");
    std::fs::remove_file(ws.join("old name.ts")).unwrap();
    let one = commit(ws);

    let logo = FixFile {
        added: None,
        removed: None,
        ..file("logo.png", 0, 0, Some(FileIs::New))
    };
    let server = file("server.ts", 2, 1, None);
    let rest = vec![
        file("health.ts", 1, 0, Some(FileIs::New)),
        logo.clone(),
        file("old name.ts", 0, 1, Some(FileIs::Deleted)),
    ];
    // Nobody said anything: all of them, and nothing of what they are for.
    let (all, more) = of(ws, &fix(None, None), &check(&base, &one), &[], &[])
        .await
        .unwrap();
    let mut nobody = rest.clone();
    nobody.push(server.clone());
    let files = nobody;
    assert_eq!(
        (all, more),
        (
            vec![FixChange {
                files,
                ..Default::default()
            }],
            0
        )
    );

    // A file the agent names that git does not have changed is not there.
    let of_server = |tested, seen| told(&one, &["server.ts", "nope.ts"], tested, seen);
    let cases = [
        (None, false, None, None, None),
        (Some("no"), false, Some(Tested::No), None, None),
        (Some("yes"), false, Some(Tested::Said), None, None),
        (
            Some("pnpm test"),
            false,
            Some(Tested::Said),
            Some("pnpm test"),
            None,
        ),
        (
            Some("pnpm test"),
            true,
            Some(Tested::Seen),
            Some("pnpm test"),
            Some(9),
        ),
        // The app did not run here.
        (Some("run"), false, Some(Tested::Said), Some("run"), None),
    ];
    for (said, seen, tested, with, at) in cases {
        let fix = fix(None, Some(of_server(said, seen)));
        let (all, _) = of(ws, &fix, &check(&base, &one), &[], &[]).await.unwrap();
        let first = FixChange {
            what: Some("Reads the port".into()),
            files: vec![server.clone()],
            tested,
            with: with.map(str::to_owned),
            at,
            ..Default::default()
        };
        let last = FixChange {
            files: rest.clone(),
            ..Default::default()
        };
        assert_eq!(all, [first, last], "{said:?}");
    }

    // The next fix, over that one: its own files and its own lines.
    write("server.ts", b"1\n2\nthree\nfour\nfive\n");
    let two = commit(ws);
    let next = fix(Some(&one), Some(of_server(Some("pnpm test"), true)));
    let (all, _) = of(ws, &next, &check(&base, &two), &[], &[]).await.unwrap();
    // And what was said of the commit before is not said of this one.
    let files = vec![file("server.ts", 1, 0, None)];
    assert_eq!(
        all,
        [FixChange {
            files,
            ..Default::default()
        }]
    );
    // The first one went live, with a change of somebody else that this branch took in.
    run(ws, &["checkout", "-q", "main"]);
    run(ws, &["merge", "-q", "--no-ff", "-m", "m", &one]);
    write("theirs.ts", b"1\n");
    let live = commit(ws);
    run(ws, &["checkout", "-q", "fix"]);
    run(ws, &["merge", "-q", "-m", "m", "main"]);
    let three = run(ws, &["rev-parse", "HEAD"]);
    let (all, _) = of(ws, &next, &check(&live, &three), &[], &[])
        .await
        .unwrap();
    let files = vec![file("server.ts", 1, 0, None)];
    assert_eq!(
        all,
        [FixChange {
            files,
            ..Default::default()
        }]
    );

    // Git does not say.
    assert_eq!(of(ws, &next, &check("", &two), &[], &[]).await, None);
    assert_eq!(of(ws, &next, &check("nope", &two), &[], &[]).await, None);
}

#[tokio::test]
async fn a_long_list_is_counted_and_what_was_said_lasts_while_the_files_do() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    run(ws, &["init", "-q", "-b", "main"]);
    std::fs::write(ws.join("a"), "1\n").unwrap();
    let base = commit(ws);
    run(ws, &["checkout", "-q", "-b", "fix"]);
    for at in 0..70 {
        std::fs::write(ws.join(format!("f{at:02}")), "1\n").unwrap();
    }
    let one = commit(ws);
    let said = told(&one, &["f03"], Some("no"), false);
    let (all, more) = of(
        ws,
        &fix(None, Some(said.clone())),
        &check(&base, &one),
        &[],
        &[],
    )
    .await
    .unwrap();
    let sizes: Vec<usize> = all.iter().map(|c| c.files.len()).collect();
    assert_eq!((sizes, more), (vec![1, 59], 10));

    std::fs::write(ws.join("f04"), "2\n").unwrap();
    let two = commit(ws);
    assert_eq!(still_said(ws, said.clone(), &two).await, said.changes);
    // What was seen of its test is of the file as it was.
    let seen = told(&one, &["f03"], Some("pnpm test"), true);
    std::fs::write(ws.join("f03"), "2\n").unwrap();
    let three = commit(ws);
    assert_eq!(still_said(ws, said.clone(), &three).await, said.changes);
    let no_word_of_a_test = told(&one, &["f03"], None, false);
    assert_eq!(
        still_said(ws, seen, &three).await,
        no_word_of_a_test.changes
    );
}

fn says_of(what: &str, files: &[&str]) -> ToldChange {
    ToldChange {
        what: Some(what.into()),
        files: files.iter().map(|f| (*f).to_owned()).collect(),
        tested: None,
        seen: None,
    }
}

/// D-331: what comes back after a message of the person's says what is different, what is not there any more, and that
/// it is the same.
#[tokio::test]
async fn what_is_ready_after_a_message_is_compared_with_what_was() {
    use AfterMessage::{Changed, Same};
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let write = |name: &str, text: &str| std::fs::write(ws.join(name), text).unwrap();
    run(ws, &["init", "-q", "-b", "main"]);
    for name in ["release.py", "app.py", "freight.py", "lock"] {
        write(name, "1\n");
    }
    let base = commit(ws);
    run(ws, &["checkout", "-q", "-b", "fix"]);
    for name in [
        "release.py",
        "app.py",
        "freight.py",
        "region.py",
        "lock",
        "log",
    ] {
        write(name, "2\n");
    }
    let one = commit(ws);
    let route = says_of("Adds a route", &["app.py"]);
    let weight = says_of("Charges by weight", &["release.py", "freight.py"]);
    let region = says_of("Names the region", &["region.py"]);
    let first = vec![route.clone(), weight.clone(), region.clone()];
    let before = BeforeMessage {
        base: base.clone(),
        commit: one.clone(),
        changes: first.clone(),
        older: None,
    };
    let now = async |commit: &str, changes: &[ToldChange]| {
        let told = ToldChanges {
            commit: commit.to_owned(),
            changes: changes.to_vec(),
        };
        let mut fix = fix(None, Some(told));
        fix.evidence = vec!["File \"/app/release.py\", line 9".into()];
        let now = super::of(ws, &fix, &check(&base, commit), &[], &[], Some(&before)).await;
        let now = now.unwrap();
        let line = |c: &FixChange| {
            let mark = match (c.after_message, c.main) {
                (true, false) => "after ",
                (false, true) => "main ",
                (true, true) => "both ",
                _ => "",
            };
            let what = c.what.as_deref().unwrap_or("-");
            format!("{mark}{what}: {}", files(c).join(" "))
        };
        let lines = |all: &[FixChange]| all.iter().map(line).collect::<Vec<_>>();
        let mut out = now.taken_out.iter().flat_map(|c| &c.files);
        assert!(out.all(|f| f.added.is_none() && f.removed.is_none() && f.is.is_none()));
        (
            now.after_message.unwrap(),
            lines(&now.all),
            lines(&now.taken_out),
        )
    };
    let as_it_was = [
        "Charges by weight: release.py freight.py",
        "Adds a route: app.py",
        "Names the region: region.py",
        "-: lock log",
    ];
    let as_it_was = (Same, as_it_was.map(str::to_owned).to_vec(), vec![]);
    assert_eq!(now(&one, &first).await, as_it_was);
    // A commit that leaves everything as it was is the same.
    run(ws, &["commit", "-q", "--allow-empty", "-m", "again"]);
    let again = run(ws, &["rev-parse", "HEAD"]);
    assert_eq!(now(&again, &first).await, as_it_was);

    // What is different is first, and the main one says that it is. Of files with no words, only the different ones.
    write("app.py", "3\n");
    write("lock", "3\n");
    std::fs::remove_file(ws.join("region.py")).unwrap();
    std::fs::remove_file(ws.join("log")).unwrap();
    let two = commit(ws);
    let (how, all, out) = now(&two, &first).await;
    let (is, gone) = (
        [
            "after Adds a route: app.py",
            "after -: lock",
            "main Charges by weight: release.py freight.py",
        ],
        ["Names the region: region.py", "-: log"],
    );
    assert_eq!(
        (how, all, out),
        (
            Changed,
            is.map(str::to_owned).to_vec(),
            gone.map(str::to_owned).to_vec()
        )
    );

    // Of two that are different, the main one is the first. One that lost a file is different, and not out.
    write("freight.py", "1\n");
    let three = commit(ws);
    let (_, all, out) = now(&three, &first).await;
    let is = [
        "after Charges by weight: release.py",
        "after Adds a route: app.py",
        "after -: lock",
    ];
    assert_eq!(
        (all, out),
        (
            is.map(str::to_owned).to_vec(),
            gone.map(str::to_owned).to_vec()
        )
    );

    // The same change in another file goes on.
    write("place.py", "1\n");
    let four = commit(ws);
    let moved = says_of("Names the region", &["place.py"]);
    let (_, all, out) = now(&four, &[route, weight, moved]).await;
    assert!(
        all.contains(&"after Names the region: place.py".to_owned()),
        "{all:?}"
    );
    assert_eq!(out, ["-: log"]);
}

/// D-330: the agent sent its fix, and then what the check asked for, and the change of the fix lost its words.
#[test]
fn what_the_agent_said_of_a_file_stays_until_it_says_something_else_of_it() {
    let first = || {
        vec![
            says_of("Charges by weight", &["release.py", "freight.py"]),
            says_of("Adds a test", &["test_release.py"]),
        ]
    };
    let health = says_of("Adds /health", &["server.py"]);
    assert_eq!(
        joined(first(), vec![health.clone()]),
        [first(), vec![health.clone()]].concat()
    );
    assert_eq!(joined(first(), vec![]), first());
    // What names one of them again takes its place, and the other keeps its words.
    let again = says_of("Charges by weight and size", &["release.py", "size.py"]);
    assert_eq!(
        joined(first(), vec![health.clone(), again.clone()]),
        [
            again,
            says_of("Charges by weight", &["freight.py"]),
            says_of("Adds a test", &["test_release.py"]),
            health,
        ]
    );
}

#[test]
fn the_main_change_is_of_the_file_where_it_broke() {
    let first = |files: &[&str], error: &[&str]| {
        let mut all: Vec<&str> = files.to_vec();
        let error: Vec<String> = error.iter().map(|line| (*line).to_owned()).collect();
        main_first(&mut all, &error, |file| vec![*file]);
        // The others keep their order.
        let rest: Vec<&str> = files.iter().filter(|f| **f != all[0]).copied().collect();
        assert_eq!(all[1..], rest);
        all[0].to_owned()
    };
    let shop = [
        "server.py",
        "app/main.py",
        "app/release.py",
        "app/freight.py",
    ];
    let python = [
        "[api] Traceback (most recent call last):",
        "[api]   File \"/srv/app/main.py\", line 3, in <module>",
        "[api]   File \"/srv/app/release.py\", line 9, in run",
        "[api]   File \"/usr/lib/python3.12/site-packages/app/freight.py\", line 1, in x",
        "[api] KeyError: 'weight'",
    ];
    assert_eq!(first(&shop, &python), "app/release.py");
    // The end of the trace that the fix touched.
    assert_eq!(first(&["server.py", "app/main.py"], &python), "app/main.py");
    assert_eq!(first(&["server.py", "a.py"], &python), "server.py");
    assert_eq!(first(&shop, &["boom"]), "server.py");
    assert_eq!(first(&["a.py"], &[]), "a.py");
    // A stack of JavaScript says first where it broke.
    let node = [
        "[web] TypeError: x is not a function",
        "[web]     at price (/app/src/cart/index.ts:4:2)",
        "[web]     at serve (/app/src/index.ts:20:5)",
        "[web]     at run (/app/node_modules/http/src/tax.ts:1:1)",
        "[web] Node.js v22",
    ];
    let files = ["src/tax.ts", "src/index.ts", "src/cart/index.ts"];
    assert_eq!(first(&files, &node), "src/cart/index.ts");
    // One of the same name in another folder is not it.
    assert_eq!(first(&["a", "src/tax/index.ts"], &node), "a");
    // The folder of the worker is the root of its container.
    let copied = ["  File \"/app/release.py\", line 9"];
    assert_eq!(
        first(&["a.py", "api/release.py"], &copied),
        "api/release.py"
    );
}

#[test]
fn a_line_of_the_agent_has_no_secret() {
    let key = format!("ghp_{}", "a1B2".repeat(9));
    let said = format!("Sends  {key}\nto postgres://me:hunter22@db/x with sesame-9");
    assert_eq!(
        clean(&said, &["sesame-9".into()], 160),
        "Sends [redacted] to postgres://[redacted]@db/x with [redacted]"
    );
    // What the page of a version hides in a commit's message is hidden here too.
    let hex = "0a1b2c3d4e5f6071".repeat(4);
    for (said, shown) in [
        (format!("used iiia_{hex} here"), "used [redacted] here"),
        (
            "ran with DB_PASS=natal57x".into(),
            "ran with DB_PASS=[redacted]",
        ),
        (
            format!("read https://files.acme.io/a.pdf?sig={hex}"),
            "read https://files.acme.io/a.pdf?sig=[redacted]",
        ),
        (
            "Fixes the port that the server listens on".into(),
            "Fixes the port that the server listens on",
        ),
    ] {
        assert_eq!(clean(&said, &[], 160), shown);
    }
    let long = clean(&"é".repeat(200), &[], 160);
    assert_eq!((long.chars().count(), long.ends_with('…')), (160, true));
}
