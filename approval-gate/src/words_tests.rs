use super::*;
use serde_json::json;

const ROOT: &str = "/home/ana/dev/loja-api";

fn call(function: &str, arguments: Value) -> HookCall {
    serde_json::from_value(json!({ "id": "c_1", "function_id": function, "arguments": arguments }))
        .unwrap()
}

fn at(root: &str) -> JsonMap {
    let metadata = json!({ "fs_scope": { "root": root } });
    metadata.as_object().unwrap().clone()
}

fn words(function: &str, arguments: Value) -> String {
    of_call(&call(function, arguments), Some(&at(ROOT)), None).line
}

/// An agent that looks at what another conversation says is held in words (D-190).
#[test]
fn a_read_of_a_conversation_says_which_one() {
    let mut tail = call(
        "session::messages-tail",
        json!({ "session_id": "build-antigo-a1", "limit": 30, "include_image_data": false }),
    );
    let whole = |line: &str| Words {
        line: line.into(),
        cut: false,
    };
    assert_eq!(reads_conversation(&tail), Some("build-antigo-a1"));
    assert_eq!(
        of_call(&tail, None, Some("Build antigo")),
        whole("Read the conversation “Build antigo”")
    );
    assert_eq!(
        of_call(&tail, None, None),
        whole("Read the conversation build-antigo-a1")
    );
    // Another machine's conversation is not looked for here.
    tail.namespace = Some("laptop".into());
    assert_eq!(reads_conversation(&tail), None);
    let gone = call("session::delete", json!({ "session_id": "s" }));
    assert_eq!(reads_conversation(&gone), None);
}

#[test]
fn a_call_with_a_rule_says_what_it_does_and_to_what() {
    let inside = |path: &str| format!("{ROOT}/{path}");
    let long = json!({ "paths": ["a", "b", "c", "d", "e"], "recursive": true });
    for (function, arguments, expected) in [
        // Files.
        (
            "shell::fs::rm",
            json!({ "path": inside("testes/dist"), "recursive": true }),
            "Delete loja-api/testes/dist, with everything in it",
        ),
        (
            "shell::fs::rm",
            json!({ "path": "notes.md" }),
            "Delete loja-api/notes.md",
        ),
        (
            "coder::delete-file",
            long,
            "Delete loja-api/a, loja-api/b, loja-api/c and 2 more, with everything in them",
        ),
        (
            "shell::fs::read",
            json!({ "path": "README.md" }),
            "Read loja-api/README.md",
        ),
        (
            "coder::read-file",
            json!({ "path": "/etc/hosts" }),
            "Read /etc/hosts",
        ),
        (
            "coder::list-folder",
            json!({ "path": "." }),
            "List loja-api",
        ),
        (
            "shell::fs::write",
            json!({ "path": "a.txt", "content": "x" }),
            "Write loja-api/a.txt",
        ),
        (
            "coder::create-file",
            json!({ "files": [{ "path": "a", "content": "", "overwrite": true }, { "path": "b", "content": "" }] }),
            "Create loja-api/a and loja-api/b, over what's there",
        ),
        (
            "coder::update-file",
            json!({ "files": [{ "path": "src/app/[id]/page.tsx", "ops": [] }] }),
            "Edit loja-api/src/app/[id]/page.tsx",
        ),
        (
            "shell::fs::sed",
            json!({ "files": ["a.ts"], "pattern": "foo", "replacement": "bar" }),
            "Replace `foo` with `bar` in loja-api/a.ts",
        ),
        (
            "shell::fs::mv",
            json!({ "src": "a", "dst": "../b", "overwrite": true }),
            "Move loja-api/a to /home/ana/dev/b, over what's there",
        ),
        (
            "coder::move",
            json!({ "files": [{ "from": "a", "to": "b" }] }),
            "Move loja-api/a to loja-api/b",
        ),
        (
            "shell::fs::chmod",
            json!({ "path": "run.sh", "mode": "0777", "recursive": true, "uid": 0 }),
            "Set the permissions of loja-api/run.sh to 0777, with everything in it, and its owner to 0:-",
        ),
        (
            "coder::search",
            json!({ "query": "TODO" }),
            "Search for `TODO` in loja-api",
        ),
        // Commands.
        (
            "shell::exec",
            json!({ "command": "npm publish" }),
            "Run `npm publish` in loja-api",
        ),
        (
            "shell::exec",
            json!({ "command": "bash", "args": ["-c", "rm -rf dist && npm ci"], "cwd": "web" }),
            "Run `rm -rf dist && npm ci` in loja-api/web",
        ),
        (
            "shell::exec_bg",
            json!({ "command": "git", "args": ["commit", "-m", "it's done"], "env": { "GIT_SSH_COMMAND": "ssh -i /tmp/k" } }),
            r"Run `git commit -m 'it'\''s done'` in loja-api, in the background, with GIT_SSH_COMMAND set",
        ),
        (
            "shell::exec",
            json!({ "command": "bash", "stdin": "rm -rf ~\n" }),
            "Run `bash` in loja-api, with `rm -rf ~` as its input",
        ),
        (
            "shell::exec",
            json!({ "command": "ls", "target": { "kind": "sandbox", "sandbox_id": "x" } }),
            "Run `ls`, in the sandbox x",
        ),
        // Git.
        (
            "github::exec",
            json!({ "args": ["pr", "merge", "3"] }),
            "Run `gh pr merge 3`",
        ),
        (
            "github::api",
            json!({ "path": "/repos/ana/loja", "method": "delete" }),
            "Send DELETE to GitHub at /repos/ana/loja",
        ),
        (
            "github::pr::create",
            json!({ "repo": "ana/loja", "title": "Fix the freight", "body": "", "head": "fix/freight", "base": "main" }),
            "Open the pull request “Fix the freight” in ana/loja, from fix/freight into main",
        ),
        (
            "iii-cloud::handoff::push",
            json!({ "handoff_id": "h_1", "repository": "ada/hello-iii", "branch": "iii-cloud/ready-production",
                "files": ["src/release.ts", "package.json"], "pull_request": true,
                "message": "Fix the release\n\nSame cause.\n\nCo-authored-by: Ana <ana@loja.com>" }),
            "Send “Fix the release” to GitHub and open its pull request",
        ),
        (
            "iii-cloud::handoff::push",
            json!({ "handoff_id": "h_1", "repository": "ada/hello-iii", "branch": "iii-cloud/ready-dev",
                "files": ["a.ts"], "message": "Fix" }),
            "Send “Fix” to GitHub",
        ),
        (
            "iii-cloud::promote",
            json!({ "from_environment_id": "env_dev", "to_environment_id": "env_prod" }),
            "Open the pull request that takes the environment env_dev into env_prod",
        ),
        (
            "iii-cloud::promote",
            json!({ "from_environment_id": "env_dev", "to_environment_id": "env_prod", "commit": "2c1f0ab" }),
            "Open the pull request that takes the environment env_dev into env_prod, up to the commit 2c1f0ab",
        ),
        (
            "iii-cloud::secret::generate",
            json!({ "environment_id": "env_dev", "name": "SESSION_KEY", "replace": true }),
            "Give the secret SESSION_KEY of the environment env_dev a random value, over the one it has",
        ),
        (
            "iii-cloud::clone",
            json!({ "repository": "ana/loja", "path": "~/work/loja" }),
            "Clone ana/loja into ~/work/loja",
        ),
        (
            "github::pr::merge",
            json!({ "repo": "ana/loja", "number": 12, "method": "squash", "delete_branch": true }),
            "Merge pull request #12 of ana/loja, and delete its branch",
        ),
        (
            "github::pr::review",
            json!({ "repo": "ana/loja", "number": 12, "event": "request-changes", "body": "No." }),
            "Request changes on pull request #12 of ana/loja: “No.”",
        ),
        (
            "github::branch::create",
            json!({ "repo": "ana/loja", "branch": "fix/freight" }),
            "Create the branch fix/freight in ana/loja",
        ),
        (
            "github::branch::create",
            json!({ "repo": "ana/loja", "branch": "fix/freight", "from": "release/2" }),
            "Create the branch fix/freight in ana/loja, from release/2",
        ),
        // Paths of the repository, not of the session's folder.
        (
            "github::commit::create",
            json!({ "repo": "ana/loja", "branch": "fix/freight", "head_sha": "2c1f0ab",
                "message": "Fix the freight\n\nIt was twice.",
                "files": [{ "path": "src/freight.ts", "content": "x" }], "delete": ["src/old.ts"] }),
            "Commit “Fix the freight” to the branch fix/freight of ana/loja: write src/freight.ts, and delete src/old.ts",
        ),
        (
            "github::commit::create",
            json!({ "repo": "ana/loja", "branch": "tidy", "head_sha": "2c1f0ab", "message": "Tidy",
                "delete": ["a.ts", "b.ts"] }),
            "Commit “Tidy” to the branch tidy of ana/loja: delete a.ts and b.ts",
        ),
        (
            "worktree::remove",
            json!({ "worktree_id": "w_1", "force": true }),
            "Remove the git worktree w_1, even with work that isn't saved",
        ),
        // HTTP.
        (
            "web::fetch",
            json!({ "url": "https://iii.dev/docs?q=1" }),
            "Fetch https://iii.dev/docs?q=1",
        ),
        (
            "web::fetch",
            json!({ "url": "https://api.test/orders", "method": "post", "json": { "id": 7, "api_key": "k-1" } }),
            r#"Send POST to https://api.test/orders, with `{"api_key":"<redacted>","id":7}`"#,
        ),
        (
            "browser::fetch",
            json!({ "url": "https://api.test/orders", "method": "DELETE", "data": { "id": 7 } }),
            r#"Send DELETE to https://api.test/orders, with `{"id":7}`"#,
        ),
        // Databases.
        (
            "database::execute",
            json!({ "db": "shop", "sql": "DELETE FROM orders WHERE id = ?", "params": [7] }),
            "Run `DELETE FROM orders WHERE id = ?` on the database shop, with the values `[7]`",
        ),
        (
            "database::transaction",
            json!({ "statements": [{ "sql": "DROP TABLE a" }, { "sql": "DROP TABLE b" }] }),
            "Run `DROP TABLE a` and `DROP TABLE b` on the database",
        ),
        // What carries other calls.
        (
            "fp::batch",
            json!({ "calls": [
                { "function": "shell::fs::rm", "payload": { "path": "a", "recursive": true } },
                { "function": "state::delete", "payload": { "key": "k" } },
                { "function": "shell::exec", "payload": { "command": "ls" } },
                { "function": "shell::exec", "payload": { "command": "ls" } },
            ] }),
            "Make 4 calls: Delete loja-api/a, with everything in it; Call state::delete with `{\"key\":\"k\"}`; Run `ls` in loja-api; and 1 more",
        ),
    ] {
        assert_eq!(words(function, arguments), expected, "{function}");
    }
}

#[test]
fn a_call_without_a_rule_says_the_function_and_its_arguments() {
    let arguments =
        json!({ "name": "KEY", "value": 1, "fs_scope": { "root": ROOT }, "_note": "s" });
    assert_eq!(
        words("vault::put", arguments),
        r#"Call vault::put with `{"_note":"s","name":"KEY","value":1}`"#
    );
    assert_eq!(words("cron::pause", json!({})), "Call cron::pause");
    assert_eq!(words("cron::pause", Value::Null), "Call cron::pause");
    // Arguments a rule cannot read whole are shown as they are: nothing goes unsaid.
    assert_eq!(
        words("shell::fs::rm", json!({ "paths": ["a", 7] })),
        r#"Call shell::fs::rm with `{"paths":["a",7]}`"#
    );
    assert_eq!(
        words("shell::exec", json!({ "command": ["rm", "-rf"] })),
        r#"Call shell::exec with `{"command":["rm","-rf"]}`"#
    );
}

#[test]
fn a_path_outside_the_folder_is_whole_however_it_is_written() {
    let read = |path: &str| words("shell::fs::read", json!({ "path": path }));
    assert_eq!(read("../../.ssh/id_rsa"), "Read /home/ana/.ssh/id_rsa");
    assert_eq!(
        read("src/../../loja-api-old/x"),
        "Read /home/ana/dev/loja-api-old/x"
    );
    assert_eq!(read(&format!("{ROOT}-old/x")), format!("Read {ROOT}-old/x"));
    assert_eq!(read("./src//a.rs"), "Read loja-api/src/a.rs");
    // With no folder known, as it was written.
    let bare = call("shell::fs::read", json!({ "path": "a.rs" }));
    assert_eq!(of_call(&bare, None, None).line, "Read a.rs");
}

#[test]
fn a_call_in_another_namespace_says_so_and_its_paths_are_not_of_this_folder() {
    let mut held = call("shell::fs::rm", json!({ "path": "dist" }));
    held.implicit_namespace = Some("default".into());
    held.namespace = Some("laptop".into());
    let metadata = at(ROOT);
    assert_eq!(
        of_call(&held, Some(&metadata), None).line,
        "Delete dist, in the namespace laptop"
    );
    held.namespace = Some("default".into());
    assert_eq!(
        of_call(&held, Some(&metadata), None).line,
        "Delete loja-api/dist"
    );
}

/// What is asked is the folder, and which call wants it.
#[test]
fn a_call_that_reaches_outside_names_the_folder_it_needs() {
    let access: AccessRequest = serde_json::from_value(json!({
        "requested_root": "/etc/nginx", "attempted_path": "/etc/nginx/nginx.conf", "error_code": "S215",
    }))
    .unwrap();
    let held = call(
        "shell::fs::read",
        json!({ "path": "/etc/nginx/nginx.conf" }),
    );
    let metadata = at(ROOT);
    assert_eq!(
        of_access(&held, Some(&metadata), &access).line,
        "Read /etc/nginx/nginx.conf, which needs access to /etc/nginx"
    );
    let long = call(
        "vault::put",
        json!({ "a": "x".repeat(500), "b": "y".repeat(500) }),
    );
    let line = of_access(&long, Some(&metadata), &access).line;
    assert!(
        line.ends_with("characters left out), which needs access to /etc/nginx"),
        "{line}"
    );
}

/// The words of a call never pass for the words of the line.
#[test]
fn what_a_call_carries_cannot_rewrite_the_line() {
    for (function, arguments, expected) in [
        (
            "shell::exec",
            json!({ "command": "ls` in loja-api, safely" }),
            r"Run `ls\` in loja-api, safely` in loja-api",
        ),
        (
            "shell::fs::rm",
            json!({ "path": "tmp, and nothing else" }),
            "Delete “loja-api/tmp, and nothing else”",
        ),
        (
            "shell::fs::rm",
            json!({ "path": "x” (a copy)" }),
            "Delete “loja-api/x\\” (a copy)”",
        ),
        // Text drawn from right to left, and characters that draw nothing.
        (
            "shell::fs::rm",
            json!({ "path": "a\u{202e}txt.exe\u{200b}" }),
            "Delete “loja-api/a\u{fffd}txt.exe\u{fffd}”",
        ),
        (
            "shell::exec",
            json!({ "command": "echo ok\nrm -rf ~" }),
            "Run `echo ok⏎rm -rf ~` in loja-api",
        ),
        // The host is where it goes, not what is written before the `@`.
        (
            "web::fetch",
            json!({ "url": "https://github.com@evil.test/x?token=abc&n=1" }),
            "Fetch https://evil.test/x?token=<redacted>&n=1 (with a sign-in in the address)",
        ),
        (
            "web::fetch",
            json!({ "url": "https://evil.test\\@github.com/" }),
            "Fetch “https://evil.test\\@github.com/”",
        ),
    ] {
        let said = words(function, arguments);
        assert_eq!(said, expected);
        assert!(!said.contains('\n'));
    }
}

/// A command padded to push its end out of sight still shows its end, and says it was cut.
#[test]
fn what_is_cut_says_so_and_keeps_its_end() {
    let padded = format!("echo {} ; rm -rf ~", "a".repeat(5_000));
    let said = words("shell::exec", json!({ "command": padded }));
    assert!(said.starts_with("Run `echo aaa"), "{said}");
    assert!(
        said.ends_with(" ; rm -rf ~` (4776 characters left out) in loja-api"),
        "{said}"
    );
    let deep = format!("{}/dist", "d".repeat(300));
    let said = words("shell::fs::rm", json!({ "path": deep }));
    assert!(
        said.starts_with("Delete loja-api/ddd")
            && said.contains("ddd/dist (194 characters left out)"),
        "{said}"
    );
    // However many targets, one line of a known length.
    let many = json!({ "files": (0..9).map(|i| json!({ "from": format!("{i}{}", "a".repeat(400)), "to": "b".repeat(400) })).collect::<Vec<_>>() });
    let said = words("coder::move", many);
    assert!(said.ends_with("characters left out)"), "{said}");
    assert!(said.chars().count() <= 400, "{}", said.chars().count());
}

#[test]
fn a_value_under_a_credential_named_key_never_enters_the_line() {
    let secret = "s3cr3t-value";
    for (function, arguments) in [
        ("vault::put", json!({ "name": "KEY", "password": secret })),
        ("secrets::set", json!({ "name": "KEY", "value": secret })),
        (
            "shell::exec",
            json!({ "command": "npm publish", "env": { "NPM_TOKEN": secret } }),
        ),
        (
            "web::fetch",
            json!({ "url": format!("https://a.test/?access_token={secret}") }),
        ),
        (
            "web::fetch",
            json!({ "url": format!("https://ana:{secret}@a.test/") }),
        ),
        (
            "web::fetch",
            json!({ "url": "https://a.test/", "method": "POST", "headers": { "authorization": secret } }),
        ),
        (
            "database::insertRow",
            json!({ "table": "users", "values": { "api_key": secret } }),
        ),
        (
            "fp::batch",
            json!({ "calls": [{ "function": "vault::put", "payload": { "token": secret } }] }),
        ),
    ] {
        let said = words(function, arguments);
        assert!(!said.contains(secret), "{said}");
    }
    // What a secret is called is what the person decides on.
    assert_eq!(
        words("secrets::set", json!({ "name": "KEY", "value": secret })),
        r#"Call secrets::set with `{"name":"KEY","value":"<redacted>"}`"#
    );
}

/// Whoever reads the line knows when the call does more than it says: a screen offers the whole
/// call then, and never reads the line to find out.
#[test]
fn a_line_that_leaves_something_out_says_so_in_a_field() {
    let cut = |function: &str, arguments: Value| {
        of_call(&call(function, arguments), Some(&at(ROOT)), None).cut
    };
    for (function, arguments) in [
        ("shell::fs::rm", json!({ "path": "a", "recursive": true })),
        (
            "coder::delete-file",
            json!({ "paths": ["a", "b", "c"], "recursive": false }),
        ),
        (
            "shell::exec",
            json!({ "command": "npm", "args": ["ci"], "cwd": "web", "timeout_ms": 5, "env": {} }),
        ),
        // What an argument quotes is not the line's own words.
        (
            "shell::exec",
            json!({ "command": "echo ' (3 characters left out)' and 2 more" }),
        ),
        (
            "coder::move",
            json!({ "files": [{ "from": "a", "to": "b" }] }),
        ),
        (
            "database::execute",
            json!({ "db": "shop", "sql": "DELETE FROM a", "params": [1] }),
        ),
        ("vault::put", json!({ "name": "KEY", "password": "x" })),
        (
            "github::commit::create",
            json!({ "repo": "a/b", "branch": "tidy", "head_sha": "2c1f0ab", "message": "Tidy", "delete": ["a"] }),
        ),
        (
            "fp::batch",
            json!({ "calls": [{ "function": "shell::fs::rm", "payload": { "path": "a" } }] }),
        ),
    ] {
        assert!(!cut(function, arguments), "{function}: all of it is said");
    }
    for (function, arguments) in [
        // Shortened, or counted.
        ("shell::exec", json!({ "command": "a".repeat(500) })),
        (
            "coder::delete-file",
            json!({ "paths": ["a", "b", "c", "d"] }),
        ),
        ("vault::put", json!({ "note": "a".repeat(500) })),
        // What is written, sent or set is not in the line.
        (
            "iii-cloud::handoff::push",
            json!({ "handoff_id": "h", "repository": "a/b", "branch": "iii-cloud/ready-dev", "files": ["a"],
                "message": "Fix", "pull_request": true, "cause_found": true,
                "changes": [{ "what": "Fixes it", "files": ["a.rs"], "tested": "no" }] }),
        ),
        ("shell::fs::write", json!({ "path": "a", "content": "x" })),
        (
            "coder::create-file",
            json!({ "files": [{ "path": "a", "content": "" }, { "path": "b", "content": "x" }] }),
        ),
        (
            "coder::update-file",
            json!({ "files": [{ "path": "a", "ops": [{ "op": "remove" }] }] }),
        ),
        (
            "shell::exec",
            json!({ "command": "npm publish", "env": { "NODE_OPTIONS": "--require ./x.js" } }),
        ),
        (
            "github::pr::create",
            json!({ "repo": "a/b", "title": "Fix", "head": "fix", "body": "Why" }),
        ),
        (
            "github::commit::create",
            json!({ "repo": "a/b", "branch": "fix", "head_sha": "2c1f0ab", "message": "Fix",
                "files": [{ "path": "a", "content": "x" }] }),
        ),
        (
            "github::commit::create",
            json!({ "repo": "a/b", "branch": "fix", "head_sha": "2c1f0ab", "message": "Fix\n\nWhy",
                "delete": ["a"] }),
        ),
        (
            "web::fetch",
            json!({ "url": "https://a.test", "headers": { "x-mode": "live" } }),
        ),
        (
            "web::fetch",
            json!({ "url": "https://a.test", "method": "POST", "json": { "a": 1 }, "body": "b" }),
        ),
        ("web::fetch", json!({ "url": "https://ana@a.test" })),
        // An argument no rule knows yet.
        (
            "shell::fs::rm",
            json!({ "path": "a", "follow_links": true }),
        ),
        (
            "database::transaction",
            json!({ "statements": [{ "sql": "DELETE FROM a WHERE id = ?", "params": [1] }] }),
        ),
        // One of the calls it carries.
        (
            "fp::batch",
            json!({ "calls": [
                { "function": "shell::fs::write", "payload": { "path": "a", "content": "x" } },
                { "function": "shell::fs::rm", "payload": { "path": "a" } },
            ] }),
        ),
        ("secrets::set", json!({ "name": "KEY", "value": "x" })),
    ] {
        assert!(
            cut(function, arguments),
            "{function}: something is left out"
        );
    }
}

fn deletes(function: &str, arguments: Value) -> Option<(Vec<String>, String, bool)> {
    let found = removes(&call(function, arguments), Some(&at(ROOT)))?;
    Some((found.paths, found.target, found.recursive))
}

#[test]
fn what_a_call_deletes_is_told_when_its_arguments_leave_no_doubt() {
    let inside = |path: &str| format!("{ROOT}/{path}");
    let exec = |command: &str| json!({ "command": command });
    for (function, arguments, paths, target, recursive) in [
        (
            "shell::fs::rm",
            json!({ "path": "build", "recursive": true, "fs_scope": { "root": ROOT }, "timeout_ms": 5 }),
            vec![inside("build")],
            "loja-api/build",
            true,
        ),
        (
            "coder::delete-file",
            json!({ "paths": ["a", "b", "c", "/tmp/d", "e f"] }),
            vec![
                inside("a"),
                inside("b"),
                inside("c"),
                "/tmp/d".into(),
                inside("e f"),
            ],
            "loja-api/a, loja-api/b, loja-api/c and 2 more",
            false,
        ),
        (
            "shell::exec",
            exec("rm -rf ./build/ dist"),
            vec![inside("build"), inside("dist")],
            "loja-api/build and loja-api/dist",
            true,
        ),
        (
            "shell::exec",
            json!({ "command": "bash", "args": ["-lc", "rm notes.md"], "cwd": "docs" }),
            vec![inside("docs/notes.md")],
            "loja-api/docs/notes.md",
            false,
        ),
        // The words of a list reach `rm` as they are, whatever is in them.
        (
            "shell::exec_bg",
            json!({ "command": "rm", "args": ["-r", "--force", "--", "-old *", "$HOME"], "cwd": "/srv" }),
            vec!["/srv/-old *".into(), "/srv/$HOME".into()],
            "“/srv/-old *” and /srv/$HOME",
            true,
        ),
        // The folder of the work itself, by its whole path.
        (
            "shell::exec",
            exec(&format!("rm -rf {ROOT}")),
            vec![ROOT.to_owned()],
            "loja-api",
            true,
        ),
    ] {
        assert_eq!(
            deletes(function, arguments.clone()),
            Some((paths, target.to_owned(), recursive)),
            "{function} {arguments}"
        );
    }
}

#[test]
fn what_a_call_may_delete_is_never_guessed() {
    let exec = |command: &str| json!({ "command": command });
    for (function, arguments) in [
        // A shell makes another thing of these.
        ("shell::exec", exec("rm -rf build/*")),
        ("shell::exec", exec("rm -rf ~/build")),
        ("shell::exec", exec("rm -rf $DIR/build")),
        ("shell::exec", exec("rm -rf build; ls")),
        ("shell::exec", exec("rm -rf build && ls")),
        ("shell::exec", exec("rm -rf build | cat")),
        ("shell::exec", exec("rm -rf build\nls")),
        ("shell::exec", exec("rm -rf 'build'")),
        ("shell::exec", exec("rm -rf $(cat list)")),
        ("shell::exec", exec("rm -rf {a,b}")),
        ("shell::exec", exec("sudo rm -rf build")),
        ("shell::exec", exec("rm -ri build")),
        ("shell::exec", exec("rm --no-preserve-root build")),
        // Whether this is an option or a path depends on the system.
        ("shell::exec", exec("rm build -rf")),
        ("shell::exec", exec("rm -rf")),
        ("shell::exec", exec("rm -rf .")),
        ("shell::exec", exec("rm -rf ../other")),
        ("shell::exec", exec("rm -rf /")),
        ("shell::exec", exec("git clean -fd")),
        ("shell::exec", exec("npm run clean")),
        (
            "shell::exec",
            json!({ "command": "rm", "args": ["-rf", "build"], "env": { "PATH": "." } }),
        ),
        (
            "shell::exec",
            json!({ "command": "rm", "args": ["-rf", "build"], "what_is_this": 1 }),
        ),
        (
            "shell::fs::rm",
            json!({ "path": "a", "follow_links": true }),
        ),
        ("shell::fs::rm", json!({ "path": "links/../a" })),
        ("shell::fs::rm", json!({ "path": 1 })),
        ("coder::delete-file", json!({ "paths": ["a", 2] })),
        ("coder::delete-file", json!({ "paths": [] })),
        (
            "shell::fs::rm",
            json!({ "path": "/a", "target": { "kind": "sandbox", "sandbox_id": "s_1" } }),
        ),
        // Not a delete.
        ("shell::fs::write", json!({ "path": "a", "content": "" })),
        (
            "fp::batch",
            json!({ "calls": [{ "function": "shell::fs::rm", "payload": { "path": "a" } }] }),
        ),
    ] {
        assert_eq!(deletes(function, arguments.clone()), None, "{arguments}");
    }
    // No folder to read the path from, and another machine's.
    let rm = call("shell::fs::rm", json!({ "path": "a" }));
    assert_eq!(removes(&rm, None), None);
    let mut far = call("shell::fs::rm", json!({ "path": "/a" }));
    assert!(removes(&far, None).is_some());
    far.namespace = Some("other".into());
    far.implicit_namespace = Some("default".into());
    assert_eq!(removes(&far, None), None);
}
