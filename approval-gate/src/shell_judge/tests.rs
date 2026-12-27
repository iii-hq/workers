use serde_json::{Value, json};

use super::*;

const ROOT: &str = "/work/shop";

/// A call as the gate gets it: the agent's arguments with the chat's folder.
fn call(mut arguments: Value) -> Value {
    arguments["fs_scope"] = json!({ "root": ROOT, "grants": [], "boundary": "workspace" });
    arguments
}

fn judged(arguments: Value) -> Verdict {
    judge("shell::exec", &call(arguments)).expect("a command function")
}

/// `line` as `sh -c` runs it.
fn script(line: &str) -> Verdict {
    judged(json!({ "command": "sh", "args": ["-c", line] }))
}

/// `line` split into words and run without a shell.
fn plain(line: &str) -> Verdict {
    judged(json!({ "command": line }))
}

#[track_caller]
fn needs_nobody(verdict: Verdict, what: &str) {
    assert_eq!(verdict, Verdict::NeedsNoHuman, "{what}");
}

#[track_caller]
fn asks(verdict: Verdict, what: &str) {
    assert!(matches!(verdict, Verdict::NeedsHuman(_)), "{what}");
}

#[test]
fn commands_that_only_list_need_nobody() {
    for line in [
        "ls",
        "ls -la",
        "ls -la src /work/shop /work/shop/src",
        "ls -lt --color=never src",
        "ls -",
        "ls -- -odd-name",
        "find . -name main.rs -type f",
        "find src -maxdepth 2 -not -name main.rs -print0",
        "find . -size +10k -mtime -2",
        "du -sh src",
        "du -d 1 .",
        "du --max-depth=1 src",
        "wc -l src/main.rs",
        "wc -c a b",
        "stat a.txt",
        "stat -c %s a.txt",
        "stat -c%s:%n a.txt",
        "stat --format=%s a.txt",
        "stat --printf=%s a.txt",
        "ls -l --time-style=+%F .",
        "du -d1 .",
        "echo hello world",
        "date",
        "date +%F",
        "pwd",
        "uname -a",
        "whoami",
        "basename src/main.rs",
        "dirname src/main.rs",
    ] {
        needs_nobody(plain(line), line);
        needs_nobody(script(line), line);
    }
}

#[test]
fn the_same_call_in_the_background_is_judged_the_same() {
    let harmless = call(json!({ "command": "ls", "job_id": "j1" }));
    assert_eq!(
        judge("shell::exec_bg", &harmless),
        Some(Verdict::NeedsNoHuman)
    );
    let writes = call(json!({ "command": "rm", "args": ["a"] }));
    asks(judge("shell::exec_bg", &writes).unwrap(), "rm");
    for other in ["shell::fs::rm", "shell::pty::open", "laptop::shell::exec"] {
        assert_eq!(judge(other, &harmless), None, "{other}");
    }
}

#[test]
fn a_command_that_shows_what_is_in_a_file_asks() {
    for line in [
        "cat README.md",
        "cat .env",
        "head -n 20 a",
        "head -20 a",
        "head -5c /etc/passwd",
        "tail -n5 a",
        "tail -f a",
        "grep foo a",
        "grep -r KEY .",
        "egrep foo a",
        "rg foo",
        "rg --files",
        "sed -n 1p a",
        "sort a",
        "cut -d: -f1 a",
        "uniq a",
        "diff a b",
        "cmp -l a b",
        "nl a",
        "less a",
        "od a",
        "file a",
        "md5sum a",
        "sha256sum a",
        "wc --files0-from=a",
        "wc --files0-from a",
        "du --files0-from=a",
        "du --files0-from a",
        "find -files0-from a",
    ] {
        asks(plain(line), line);
        asks(script(line), line);
    }
}

#[test]
fn a_command_that_changes_sends_or_runs_something_asks() {
    for line in [
        "rm -rf build",
        "git push",
        "git status",
        "git log",
        "curl -X POST https://example.com",
        "sudo ls",
        "npm test",
        "./ls",
        "/bin/ls",
        "bin/ls",
        "env",
        "printenv",
        "jq . a.json",
        "awk 1 a.txt",
        "python3 -c 1",
        "xargs ls",
        "time ls",
        "command ls",
        "exec ls",
        "eval ls",
        "tee a.txt",
        "touch a.txt",
        "test -f a",
        "test -n -ne a",
        "which node",
        "which /root/x",
        "tree",
        "tree -Io x a.txt",
        "LS",
    ] {
        asks(plain(line), line);
        asks(script(line), line);
    }
    asks(plain(""), "no command");
    asks(judged(json!({ "command": "", "args": [] })), "empty name");
}

#[test]
fn an_option_that_does_more_than_list_asks() {
    for line in [
        "find . -delete",
        "find . -exec rm x +",
        "find . -name a -exec cat x +",
        "find . -execdir x +",
        "find . -ok x +",
        "find . -okdir x +",
        "find . -fprint a.txt",
        "find . -fprint0 a.txt",
        "find . -fprintf a.txt %p",
        "find . -fls a.txt",
        "find . -name",
        "find -L . -name a",
        "find . -newer /etc/passwd",
        "ls -L",
        "ls -LR .",
        "ls -H a",
        "ls --dereference",
        "ls --unknown",
        "ls --col=never",
        "du -L .",
        "du -X a .",
        "du --exclude-from=a .",
        "stat -L a",
        "stat -f a b",
        "date -s 10:00",
        "date 12271200",
        "date +%F 12271200",
        "date -r a",
        "date +%99999999d",
        "stat -c %500000000n a",
        "stat -c%500000000n a",
        "stat --format=%500000000n a",
        "stat --printf=%500000000n a",
        "du -d",
        "pwd a",
        "uname a",
        "whoami a",
        "true a",
        "wc --help",
    ] {
        asks(plain(line), line);
        asks(script(line), line);
    }
}

/// Programs read their options differently from system to system. A line whose
/// meaning hangs on that asks.
#[test]
fn a_line_that_other_systems_read_differently_asks() {
    for line in [
        "ls src -la",
        "du . -d 1",
        "du . -d /etc",
        "wc a -l",
        "wc a --",
        "stat a -c %s",
        "du -d /etc",
        "du -d ../a .",
        "du -d ~ .",
        "du -sd ~/a .",
        "stat -c /etc/passwd a",
        "stat -c .. a",
        "wc -5 a",
        "ls -5",
    ] {
        asks(plain(line), line);
        asks(script(line), line);
    }
}

#[test]
fn a_path_that_may_be_outside_the_chats_folder_asks() {
    for path in [
        "/etc/passwd",
        "/work",
        "/work/shop2",
        "/work/shopping/a",
        "/work/shop/../other",
        "..",
        "../a",
        "src/../../a",
        "~",
        "~/.profile",
        "~root/a",
        "C:/a",
        "C:\\a",
        "..\\a",
        "a\nb",
        "",
    ] {
        for (command, args) in [
            ("ls", vec![path]),
            ("ls", vec!["src", path]),
            ("ls", vec!["-la", path]),
            ("ls", vec!["--", path]),
            ("wc", vec!["-l", path]),
            ("du", vec!["-d", "1", path]),
            ("du", vec!["-d1", path]),
            ("stat", vec!["-c", "%s", path]),
            ("find", vec![path, "-name", "a"]),
            ("find", vec![".", path]),
        ] {
            let what = format!("{command} {args:?}");
            asks(judged(json!({ "command": command, "args": args })), &what);
        }
    }
}

#[test]
fn the_folder_is_the_one_the_harness_names() {
    let list = |scope: Value| {
        judge(
            "shell::exec",
            &json!({ "command": "ls", "fs_scope": scope }),
        )
        .unwrap()
    };
    needs_nobody(list(json!({ "root": "/work/shop/" })), "a trailing slash");
    for scope in [
        json!(null),
        json!({}),
        json!({ "root": "" }),
        json!({ "root": "/" }),
        json!({ "root": "//" }),
        json!({ "root": "shop" }),
        json!({ "root": "/work/../etc" }),
        json!({ "root": 7 }),
        json!("/work/shop"),
    ] {
        asks(list(scope.clone()), &scope.to_string());
    }
    let without = json!({ "command": "ls" });
    asks(judge("shell::exec", &without).unwrap(), "no folder");
}

#[test]
fn a_command_may_name_a_folder_inside_the_chats() {
    let from = |cwd: Value| judged(json!({ "command": "ls", "cwd": cwd }));
    for inside in ["/work/shop", "/work/shop/src", "src", "."] {
        needs_nobody(from(json!(inside)), inside);
    }
    needs_nobody(from(Value::Null), "none");
    for outside in ["/", "/work", "/work/shop2", "..", "~", "src/../..", ""] {
        asks(from(json!(outside)), outside);
    }
    asks(from(json!(["/work/shop"])), "not a text");
}

#[test]
fn an_argument_that_changes_what_runs_asks() {
    for (name, value) in [
        ("env", json!({ "LANG": "C" })),
        ("env", json!({})),
        ("stdin", json!("rm a")),
        ("target", json!({ "kind": "sandbox", "sandbox_id": "s" })),
        ("shell", json!(true)),
        ("Command", json!("rm")),
    ] {
        let mut arguments = json!({ "command": "ls" });
        arguments[name] = value;
        asks(judged(arguments), name);
    }
    let harmless =
        json!({ "command": "ls", "env": null, "timeout_ms": 5, "follow_worktree": false });
    needs_nobody(judged(harmless), "nothing set");
    for unread in [
        json!({ "command": ["ls"] }),
        json!({ "command": "ls", "args": "-la" }),
        json!({ "command": "ls", "args": ["-la", 7] }),
        json!({ "args": ["-la"] }),
        json!({ "command": "ls 'src" }),
    ] {
        asks(judged(unread.clone()), &unread.to_string());
    }
    let not_an_object = judge("shell::exec", &json!("ls")).unwrap();
    asks(not_an_object, "not an object");
}

/// `args` is taken as it is: no word in it is split or read by a shell.
#[test]
fn given_arguments_are_not_split_again() {
    let echo = json!({ "command": "echo", "args": ["$(rm a)", ";", "rm", "a"] });
    needs_nobody(judged(echo), "echo prints it");
    let line = json!({ "command": "ls -la", "args": [] });
    asks(judged(line), "a program called `ls -la`");
    // Without a shell an operator is a word like any other.
    asks(plain("ls; rm a"), "`ls;` is no program on the list");
    needs_nobody(plain("ls src | wc"), "three paths, no pipe");
}

#[test]
fn every_command_of_a_line_is_judged() {
    for line in [
        "ls && wc README.md",
        "ls src | wc -l",
        "ls; pwd;",
        "ls\npwd\n\n",
        "ls &&\n  pwd",
        "ls||pwd",
        "ls 'a file' \"another one\"",
        "find . -name '*.rs'",
        "echo \"a|b;c&d>e\" 'f$(g)'",
        "ls missing 2>/dev/null",
        "ls missing 2>&1 | wc -l",
        "ls >/dev/null; pwd",
    ] {
        needs_nobody(script(line), line);
    }
    for line in [
        "ls && rm a",
        "rm a && ls",
        "ls; rm a",
        "ls\nrm a",
        "ls | xargs rm",
        "ls || rm a",
        "ls;rm a",
        "ls|sh",
        "ls | grep a",
        "ls && cat a",
    ] {
        asks(script(line), line);
    }
}

#[test]
fn a_line_that_cannot_be_taken_apart_for_sure_asks() {
    for line in [
        "",
        "   ",
        ";",
        "ls &",
        "ls & rm a",
        "ls &rm",
        "ls &&",
        "&& ls",
        "| ls",
        "ls |",
        "ls | | pwd",
        "ls && ; pwd",
        "ls |& wc",
        "ls &>/dev/null",
        "ls a > b",
        "ls a >> b",
        "ls a >b",
        "wc < a",
        "wc <<< a",
        "wc << a\na",
        "> a",
        "2>/dev/null",
        "2>/dev/null ls",
        "ls 2>/dev/nullx",
        "ls >/dev/null2",
        "ls 2> a",
        "ls 12>/dev/null",
        "echo $(rm a)",
        "echo `rm a`",
        "echo \"$(rm a)\"",
        "echo \"`rm a`\"",
        "echo $HOME",
        "echo \"$HOME\"",
        "echo ${HOME}",
        "echo \"a\\\"; rm a; \\\"\"",
        "echo a\\ b",
        "echo $'a'",
        "echo \"\\\"\"; rm a; echo \\\"",
        "echo \"a\\b\"",
        "echo 'a\0b'",
        "ls \"a\rb\"",
        "A=1 ls",
        "A= ls",
        "-A=1 ls",
        "ls a=b",
        "ls --color=$HOME",
        "ls --color=~",
        "(ls)",
        "{ ls; }",
        "ls() { rm a; }",
        "! ls",
        "if ls; then rm a; fi",
        "for a in b; do ls; done",
        "ls *.rs",
        "ls ?",
        "ls [ab]",
        "ls {a,b}",
        "ls ~/a",
        "ls # a",
        "ls 'a",
        "ls \"a",
        "echo \"!!\"",
        "ls \u{a0}",
        "ls\u{2028}rm a",
        "ls\r\nrm a",
        "ls\0rm",
        "echo é",
    ] {
        asks(script(line), line);
    }
}

#[test]
fn only_a_plain_shell_line_is_taken_apart() {
    for (shell, args) in [
        ("sh", json!(["-c"])),
        ("sh", json!(["-c", "ls", "name"])),
        ("sh", json!(["-lc", "ls"])),
        ("sh", json!(["-ic", "ls"])),
        ("sh", json!(["script.sh"])),
        ("sh", json!([])),
        ("bash", json!(["--rcfile", "a", "-ic", "ls"])),
        ("zsh", json!(["-c", "ls"])),
        ("/bin/sh", json!(["-c", "ls"])),
    ] {
        let what = format!("{shell} {args}");
        asks(judged(json!({ "command": shell, "args": args })), &what);
    }
    needs_nobody(judged(json!({ "command": "bash -c 'ls | wc'" })), "split");
    asks(script("sh -c ls"), "a shell inside the line");
}

#[test]
fn a_line_too_long_to_read_asks() {
    needs_nobody(plain(&format!("echo {}", "a".repeat(4_000))), "short");
    asks(plain(&format!("echo {}", "a".repeat(5_000))), "long");
}

#[test]
fn the_reason_names_the_part_that_asked() {
    for (verdict, words) in [
        (script("ls && git push"), "`git`"),
        (script("ls | wc -x a.txt"), "`-x`"),
        (script("ls src /etc/hosts"), "`/etc/hosts`"),
        (script("ls && cat .env"), "`cat`"),
        (script("ls > a.txt"), "cannot take apart"),
        (judged(json!({ "command": "ls", "stdin": "a" })), "input"),
    ] {
        let Verdict::NeedsHuman(why) = verdict else {
            panic!("{words}: nobody was asked");
        };
        assert!(why.to_string().contains(words), "{why}");
    }
    let Verdict::NeedsHuman(long) = plain(&"x".repeat(500)) else {
        panic!("nobody was asked");
    };
    assert!(long.to_string().chars().count() < 160, "{long}");
}
