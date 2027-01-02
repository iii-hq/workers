//! A call of an iii function in the words of Claude Code: what a side chat
//! would do, said so that the conversation's rules can speak of it.
//!
//! What is judged is what runs. A command is split into its words here, the
//! words are judged, and the function is given those words
//! ([`Plan::arguments`]): nothing splits it a second time. Each function has
//! the list of the arguments that are understood; with any other, or with a
//! value whose effect is not in the list, the plan is not `sure`, and the
//! person is asked whatever the rules allow.
//! (`tests/side-chat-corpus` holds cases that `provider-claude-code` judges
//! and `ide` runs with the functions themselves.)

use serde_json::{Map, Value, json};

/// One call, in the words of the conversation's harness.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub tool: &'static str,
    pub input: Value,
}

/// A call as it is judged and as it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// One for each thing it does: all must be allowed.
    pub calls: Vec<ToolCall>,
    /// All that it does is in `calls`. Not so: a refusal of one still counts,
    /// a yes does not.
    pub sure: bool,
    /// What the function is given.
    pub arguments: Map<String, Value>,
}

/// Why a command line is not run.
const NO_SHELL: &str = "`shell::exec` runs one program and has no shell: it would take the \
     operators of this line (| & ; < > ( ) $ `) as words of the first program. Make a call for \
     each program, or quote what is meant as text. When only a shell will do, call `bash` with \
     `args` [\"-c\", \"<line>\"]: the person is asked about it.";

/// What the call would be in Claude Code. `None`: it has no equivalent
/// there, or it says something this cannot read. An error is why it cannot
/// run at all.
pub fn translate(
    function_id: &str,
    args: &Value,
    root: Option<&str>,
) -> Option<Result<Plan, String>> {
    let object = args.as_object()?;
    // A path elsewhere (a sandbox, another machine) is not the folder's.
    if object
        .get("target")
        .is_some_and(|t| !t.is_null() && *t != json!({ "kind": "host" }) && t != "host")
    {
        return None;
    }
    let mut call = Call {
        object,
        root,
        sure: true,
        calls: Vec::new(),
        arguments: object.clone(),
    };
    let read = match function_id {
        "shell::exec" | "shell::exec_bg" => match call.command(function_id == "shell::exec_bg")? {
            Ok(()) => Some(()),
            Err(refused) => return Some(Err(refused)),
        },
        "web::fetch" => call.fetch(),
        _ => call.files(function_id),
    };
    read?;
    (!call.calls.is_empty()).then_some(())?;
    Some(Ok(Plan {
        calls: call.calls,
        sure: call.sure,
        arguments: call.arguments,
    }))
}

struct Call<'a> {
    object: &'a Map<String, Value>,
    root: Option<&'a str>,
    sure: bool,
    calls: Vec<ToolCall>,
    arguments: Map<String, Value>,
}

/// Whether `object` has nothing but `keys` (null is nothing).
fn only(object: &Map<String, Value>, keys: &[&str]) -> bool {
    object
        .iter()
        .all(|(key, value)| value.is_null() || keys.contains(&key.as_str()))
}

impl<'a> Call<'a> {
    fn known(&mut self, keys: &[&str]) {
        let own: Vec<&str> = keys.iter().copied().chain(["fs_scope", "target"]).collect();
        self.sure &= only(self.object, &own);
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.object.get(key).filter(|value| !value.is_null())
    }

    fn text(&self, key: &str) -> Option<&'a str> {
        self.get(key)?.as_str()
    }

    /// `path` as the function takes it: from the side chat's folder.
    fn at(&self, path: &str) -> Option<String> {
        if path.starts_with('/') {
            return Some(path.to_string());
        }
        let root = self.root?.trim_end_matches('/');
        let path = path.strip_prefix("./").unwrap_or(path);
        Some(if path.is_empty() || path == "." {
            if root.is_empty() { "/" } else { root }.to_string()
        } else {
            format!("{root}/{path}")
        })
    }

    /// What `without` leaves files out of.
    fn search(&mut self, path: &str, lists: bool) -> Option<()> {
        self.on(if lists { &["Grep", "Glob"] } else { &["Grep"] }, path)
    }

    fn on(&mut self, tools: &[&'static str], path: &str) -> Option<()> {
        let path = self.at(path)?;
        self.calls.extend(tools.iter().map(|tool| ToolCall {
            tool,
            input: json!({ "file_path": path }),
        }));
        Some(())
    }

    /// The items of the list `key`, each with nothing but `keys`.
    fn items(&mut self, key: &str, keys: &[&str]) -> Option<Vec<&'a Map<String, Value>>> {
        let items = self.get(key)?.as_array()?;
        let items: Option<Vec<_>> = items.iter().map(Value::as_object).collect();
        let items = items?;
        self.sure &= items.iter().all(|item| only(item, keys));
        Some(items)
    }

    /// A mode that lets nobody else in and makes nothing run.
    fn plain_mode(&mut self, mode: Option<&Value>, plain: &[&str]) {
        self.sure &= match mode {
            None | Some(Value::Null) => true,
            Some(mode) => mode.as_str().is_some_and(|mode| {
                let mode = mode.trim_start_matches("0o").trim_start_matches('0');
                plain.contains(&mode)
            }),
        };
    }

    // ── commands ──

    fn command(&mut self, background: bool) -> Option<Result<(), String>> {
        // `env`, `stdin` and `follow_worktree` change what the words do.
        self.known(&["command", "args", "cwd", "timeout_ms", "job_id"]);
        let command = self.text("command")?;
        let argv: Vec<String> = match self.get("args") {
            None => {
                if operates(command) {
                    return Some(Err(NO_SHELL.into()));
                }
                match shell_words::split(command) {
                    Ok(argv) => argv,
                    Err(error) => {
                        return Some(Err(format!("This command cannot be read: {error}")));
                    }
                }
            }
            Some(args) => {
                let args: Option<Vec<String>> = args
                    .as_array()?
                    .iter()
                    .map(|arg| arg.as_str().map(str::to_string))
                    .collect();
                [vec![command.to_string()], args?].concat()
            }
        };
        let program = argv.first().filter(|program| !program.is_empty())?;
        // The words that were judged are the words that run.
        self.arguments.insert("command".into(), json!(program));
        self.arguments.insert("args".into(), json!(argv[1..]));
        let cwd = match self.get("cwd") {
            Some(cwd) => self.at(cwd.as_str()?)?,
            None => self.at("")?,
        };
        let mut input = json!({ "argv": argv, "cwd": cwd });
        if background {
            input["run_in_background"] = json!(true);
        }
        self.calls.push(ToolCall {
            tool: "Bash",
            input,
        });
        Some(Ok(()))
    }

    /// A removal is a command there: its modes treat one apart.
    fn removal(&mut self, paths: &[&str]) -> Option<()> {
        let mut argv = vec!["rm".to_string(), "-r".into()];
        for path in paths {
            argv.push(self.at(path)?);
        }
        (argv.len() > 2).then_some(())?;
        let cwd = self.at("")?;
        self.calls.push(ToolCall {
            tool: "Bash",
            input: json!({ "argv": argv, "cwd": cwd }),
        });
        Some(())
    }

    // ── the web ──

    fn fetch(&mut self) -> Option<()> {
        // `headers`, `body` and `json` send something.
        self.known(&[
            "url",
            "method",
            "timeout_ms",
            "max_bytes",
            "follow_redirects",
            "response_format",
            "format",
            "content_filter",
            "target_elements",
            "excluded_tags",
            "include_links",
            "include_media",
            "offset",
            "fresh",
        ]);
        self.sure &= self.get("method").is_none_or(|method| {
            method
                .as_str()
                .is_some_and(|m| ["GET", "HEAD"].iter().any(|r| m.eq_ignore_ascii_case(r)))
        });
        let url = self.text("url")?;
        self.calls.push(ToolCall {
            tool: "WebFetch",
            input: json!({ "url": url }),
        });
        // Where one leads is another site, which nobody judged.
        self.arguments
            .insert("follow_redirects".into(), json!(false));
        Some(())
    }

    // ── files ──

    fn files(&mut self, function_id: &str) -> Option<()> {
        const FILE_MODES: [&str; 2] = ["644", "600"];
        match function_id {
            "shell::fs::read" | "shell::fs::stat" => {
                self.known(&["path"]);
                self.on(&["Read"], self.text("path")?)
            }
            "shell::fs::ls" | "coder::list-folder" => {
                self.known(&["path", "page", "page_size"]);
                self.on(&["Glob"], self.path_or_here()?)
            }
            "coder::tree" => {
                self.known(&[
                    "path",
                    "max_depth",
                    "per_folder_limit",
                    "use_default_excludes",
                    "include_hidden",
                ]);
                self.on(&["Glob"], self.path_or_here()?)
            }
            "coder::info" => {
                self.known(&[]);
                self.on(&["Read"], "")
            }
            "shell::fs::grep" => {
                self.known(&[
                    "path",
                    "pattern",
                    "recursive",
                    "ignore_case",
                    "include_glob",
                    "exclude_glob",
                    "max_matches",
                    "max_line_bytes",
                ]);
                self.search(self.text("path")?, false)
            }
            "coder::search" => {
                self.known(&[
                    "query",
                    "pattern",
                    "path",
                    "regex",
                    "ignore_case",
                    "include_globs",
                    "exclude_globs",
                    "max_matches",
                    "max_line_bytes",
                    "context_lines_before",
                    "context_lines_after",
                    "use_default_excludes",
                    "search_content",
                    "search_paths",
                    "respect_gitignore",
                    "fuzzy_paths",
                    "include_hidden",
                ]);
                // It finds files by their names too, unless it is told not to.
                let lists = self.get("search_paths") != Some(&json!(false));
                self.search(self.path_or_here()?, lists)
            }
            "coder::read-file" => {
                self.known(&[
                    "path",
                    "line_from",
                    "line_to",
                    "stat",
                    "numbered",
                    "max_output_bytes",
                    "encoding",
                    "paths",
                ]);
                if let Some(path) = self.get("path") {
                    self.on(&["Read"], path.as_str()?)?;
                }
                for item in self.get("paths").map_or(Some(&vec![]), Value::as_array)? {
                    let path = match item {
                        Value::String(path) => path,
                        item => {
                            let item = item.as_object()?;
                            let keys = ["path", "line_from", "line_to", "stat", "numbered"];
                            self.sure &= only(item, &keys);
                            item.get("path")?.as_str()?
                        }
                    };
                    self.on(&["Read"], path)?;
                }
                Some(())
            }
            "coder::create-file" => {
                self.known(&["files"]);
                let keys = [
                    "path",
                    "content",
                    "mode",
                    "parents",
                    "overwrite",
                    "expected_revision",
                ];
                for file in self.items("files", &keys)? {
                    self.plain_mode(file.get("mode"), &FILE_MODES);
                    self.on(&["Edit"], file.get("path")?.as_str()?)?;
                }
                Some(())
            }
            // It answers with the lines around the change: it reads too.
            "coder::update-file" => {
                self.known(&["files"]);
                for file in self.items("files", &["path", "ops"])? {
                    self.on(&["Read", "Edit"], file.get("path")?.as_str()?)?;
                }
                Some(())
            }
            // What has another name is not what the rules on it say.
            "coder::move" => {
                self.known(&["files"]);
                for file in self.items("files", &["from", "to", "overwrite", "parents"])? {
                    self.on(&["Read", "Edit"], file.get("from")?.as_str()?)?;
                    self.on(&["Edit"], file.get("to")?.as_str()?)?;
                }
                Some(())
            }
            "shell::fs::mv" => {
                self.known(&["src", "dst", "overwrite"]);
                self.on(&["Read", "Edit"], self.text("src")?)?;
                self.on(&["Edit"], self.text("dst")?)
            }
            "shell::fs::write" => {
                self.known(&["path", "content", "mode", "parents", "files"]);
                self.plain_mode(self.get("mode"), &FILE_MODES);
                if let Some(path) = self.get("path") {
                    self.on(&["Edit"], path.as_str()?)?;
                }
                if self.get("files").is_some() {
                    let keys = ["path", "content", "mode", "parents"];
                    for file in self.items("files", &keys)? {
                        self.plain_mode(file.get("mode"), &FILE_MODES);
                        self.on(&["Edit"], file.get("path")?.as_str()?)?;
                    }
                }
                Some(())
            }
            "shell::fs::mkdir" => {
                self.known(&["path", "mode", "parents"]);
                self.plain_mode(self.get("mode"), &["755", "700"]);
                self.on(&["Edit"], self.text("path")?)
            }
            // Who may read or run a file is no edit's to change.
            "shell::fs::chmod" => {
                self.sure = false;
                self.on(&["Edit"], self.text("path")?)
            }
            "shell::fs::sed" => {
                self.known(&[
                    "files",
                    "path",
                    "recursive",
                    "include_glob",
                    "exclude_glob",
                    "pattern",
                    "replacement",
                    "regex",
                    "first_only",
                    "ignore_case",
                ]);
                // Which files it goes through is not said.
                if let Some(path) = self.get("path") {
                    self.sure = false;
                    self.on(&["Read", "Edit"], path.as_str()?)?;
                }
                for file in self.get("files").map_or(Some(&vec![]), Value::as_array)? {
                    self.on(&["Read", "Edit"], file.as_str()?)?;
                }
                Some(())
            }
            "coder::delete-file" => {
                self.known(&["paths", "recursive", "include_protected"]);
                let paths: Option<Vec<&str>> = self
                    .get("paths")?
                    .as_array()?
                    .iter()
                    .map(Value::as_str)
                    .collect();
                self.removal(&paths?)
            }
            "shell::fs::rm" => {
                self.known(&["path", "recursive"]);
                self.removal(&[self.text("path")?])
            }
            _ => None,
        }
    }

    fn path_or_here(&self) -> Option<&'a str> {
        self.get("path").map_or(Some(""), Value::as_str)
    }
}

/// Whether a command line has, outside quotes, what a shell would act on.
fn operates(line: &str) -> bool {
    let mut chars = line.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                chars.next();
            }
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '|' | '&' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '\n' | '\r') => {
                return true;
            }
            (None, _) => {}
        }
    }
    false
}

/// `arguments` of a command that runs `argv` and not what it was given: what
/// was judged is what runs. Not to be had of any other function.
pub fn running(
    function_id: &str,
    arguments: &mut Map<String, Value>,
    argv: &[String],
) -> Option<()> {
    let (program, args) = argv.split_first()?;
    matches!(function_id, "shell::exec" | "shell::exec_bg").then_some(())?;
    arguments.insert("command".into(), json!(program));
    arguments.insert("args".into(), json!(args));
    Some(())
}

/// How many files and folders one search is told to leave out.
const LEFT_OUT: usize = 2_000;

/// `arguments` of a search through `folder` that leaves `files` out, a folder
/// ending in a slash. Not to be had when the function takes no such list, or
/// the call wrote it in a way of its own.
pub fn without(
    function_id: &str,
    arguments: &mut Map<String, Value>,
    folder: &str,
    files: &[String],
) -> Option<()> {
    let key = match function_id {
        "coder::search" => "exclude_globs",
        "shell::fs::grep" => "exclude_glob",
        _ => return files.is_empty().then_some(()),
    };
    if files.is_empty() {
        return Some(());
    }
    if arguments.get(key).is_none_or(Value::is_null) {
        arguments.insert(key.into(), json!([]));
    }
    (files.len() <= LEFT_OUT).then_some(())?;
    let globs = arguments.get_mut(key)?.as_array_mut()?;
    let folder = format!("{}/", folder.trim_end_matches('/'));
    for file in files {
        let path = file.trim_end_matches('/');
        // By where it is in there; by its name when it was reached otherwise.
        let name = match path.strip_prefix(&folder) {
            Some(under) => under,
            None => path.rsplit('/').next()?,
        };
        (!name.is_empty()).then_some(())?;
        // A character with a meaning of its own there stands for any one.
        let special = ['*', '?', '[', ']', '{', '}', '\\', '!', ','];
        let name = name.replace(special, "?");
        let mut left = vec![format!("**/{name}")];
        if file.ends_with('/') {
            left.push(format!("**/{name}/**"));
        }
        for glob in left.into_iter().map(Value::from) {
            if !globs.contains(&glob) {
                globs.push(glob);
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: Option<&str> = Some("/home/ana/web");

    fn plan(function_id: &str, args: Value) -> Plan {
        translate(function_id, &args, ROOT)
            .unwrap_or_else(|| panic!("{function_id} {args}"))
            .unwrap()
    }

    fn calls(function_id: &str, args: Value) -> Vec<(&'static str, Value)> {
        let calls = plan(function_id, args).calls;
        calls.into_iter().map(|c| (c.tool, c.input)).collect()
    }

    fn file(tool: &'static str, path: &str) -> (&'static str, Value) {
        (tool, json!({ "file_path": path }))
    }

    // Prevents: a command judged by one reading of its words and run by
    // another.
    #[test]
    fn the_words_that_are_judged_are_the_words_that_run() {
        for (args, argv) in [
            (
                json!({ "command": "cargo test --all" }),
                vec!["cargo", "test", "--all"],
            ),
            (
                json!({ "command": "echo 'a b' \"c\"d e\\ f" }),
                vec!["echo", "a b", "cd", "e f"],
            ),
            (json!({ "command": "echo a # b" }), vec!["echo", "a"]),
            (
                json!({ "command": "echo '| x' \"$(id)\" \\;" }),
                vec!["echo", "| x", "$(id)", ";"],
            ),
            (
                json!({ "command": "rm", "args": ["-rf", "my dir", "it's", "$HOME", "|"] }),
                vec!["rm", "-rf", "my dir", "it's", "$HOME", "|"],
            ),
            (json!({ "command": "ls x", "args": [] }), vec!["ls x"]),
            (json!({ "command": "ls", "args": null }), vec!["ls"]),
        ] {
            let plan = plan("shell::exec", args.clone());
            assert_eq!(plan.calls[0].input["argv"], json!(argv), "{args}");
            assert_eq!(plan.calls[0].input["cwd"], "/home/ana/web");
            assert_eq!(plan.arguments["command"], argv[0], "{args}");
            assert_eq!(plan.arguments["args"], json!(argv[1..]), "{args}");
            assert!(plan.sure, "{args}");
        }
        let args = json!({ "command": "npm run dev", "cwd": "packages/api", "job_id": "a" });
        let plan = plan("shell::exec_bg", args);
        assert_eq!(
            plan.calls[0].input,
            json!({ "argv": ["npm", "run", "dev"], "cwd": "/home/ana/web/packages/api",
                "run_in_background": true })
        );
        assert_eq!(plan.arguments["cwd"], "packages/api");
    }

    #[test]
    fn a_line_for_a_shell_is_not_run_without_one() {
        for line in [
            "find . | echo -maxdepth 0 -exec sh -c 'id > PWNED' ';'",
            "npm test && git push",
            "ls; rm -r x",
            "cat < a",
            "echo x > a",
            "echo $(id)",
            "echo `id`",
            "echo $HOME",
            "ls &",
            "ls\nrm x",
            "(ls)",
            "echo 'a'|sh",
            "echo \"a\"|sh",
        ] {
            let answer = translate("shell::exec", &json!({ "command": line }), ROOT);
            assert!(
                answer.unwrap().unwrap_err().contains("has no shell"),
                "{line}"
            );
        }
        let open = translate("shell::exec", &json!({ "command": "echo 'a" }), ROOT);
        assert!(open.unwrap().is_err());
    }

    #[test]
    fn what_changes_a_command_from_outside_is_not_sure() {
        for args in [
            json!({ "command": "ls", "env": { "GIT_DIR": "x" } }),
            json!({ "command": "sh", "stdin": "id" }),
            json!({ "command": "ls", "follow_worktree": true }),
            json!({ "command": "ls", "something_new": true }),
        ] {
            assert!(!plan("shell::exec", args.clone()).sure, "{args}");
        }
        assert!(
            plan(
                "shell::exec",
                json!({ "command": "ls", "env": null, "timeout_ms": 5 })
            )
            .sure
        );
        for none in [
            json!({ "command": "ls", "args": "-la" }),
            json!({ "command": "ls", "args": [1] }),
            json!({ "command": ["ls"] }),
            json!({ "command": "" }),
            json!({ "command": "ls", "cwd": 1 }),
            json!({ "command": "ls", "target": { "kind": "sandbox", "sandbox_id": "x" } }),
            json!({ "command": "ls", "target": { "kind": "host", "x": 1 } }),
        ] {
            assert_eq!(translate("shell::exec", &none, ROOT), None, "{none}");
        }
        let nowhere = translate("shell::exec", &json!({ "command": "ls" }), None);
        assert_eq!(nowhere, None, "which folder it runs in is not known");
    }

    #[test]
    fn a_fetch_that_sends_something_is_not_sure_and_none_follows_a_redirect() {
        let url = "https://example.com/a";
        for args in [
            json!({ "url": url }),
            json!({ "url": url, "method": "get", "format": "markdown" }),
            json!({ "url": url, "method": "HEAD", "follow_redirects": true }),
        ] {
            let plan = plan("web::fetch", args.clone());
            assert!(plan.sure, "{args}");
            assert_eq!(plan.arguments["follow_redirects"], false);
            assert_eq!(plan.calls[0].input, json!({ "url": url }));
        }
        for args in [
            json!({ "url": url, "method": "POST" }),
            json!({ "url": url, "method": "DELETE" }),
            json!({ "url": url, "method": 1 }),
            json!({ "url": url, "body": "x" }),
            json!({ "url": url, "json": { "a": 1 } }),
            json!({ "url": url, "headers": { "cookie": "x" } }),
            json!({ "url": url, "proxy": "x" }),
        ] {
            let plan = plan("web::fetch", args.clone());
            assert!(!plan.sure, "{args}");
            assert_eq!(plan.arguments["follow_redirects"], false);
        }
        assert_eq!(translate("web::fetch", &json!({ "url": 1 }), ROOT), None);
    }

    #[test]
    fn every_path_a_call_touches_is_judged() {
        let at = |path: &str| format!("/home/ana/web/{path}");
        assert_eq!(
            calls(
                "coder::read-file",
                json!({ "path": "a", "paths": ["./b", { "path": "/c" }] })
            ),
            [
                file("Read", &at("a")),
                file("Read", &at("b")),
                file("Read", "/c")
            ]
        );
        assert_eq!(
            calls("coder::tree", json!({})),
            [file("Glob", "/home/ana/web")]
        );
        assert_eq!(
            calls("coder::info", json!({})),
            [file("Read", "/home/ana/web")]
        );
        assert_eq!(
            calls("coder::search", json!({ "query": "x", "path": "src" })),
            [file("Grep", &at("src")), file("Glob", &at("src"))]
        );
        assert_eq!(
            calls(
                "coder::search",
                json!({ "query": "x", "search_paths": false })
            ),
            [file("Grep", "/home/ana/web")]
        );
        assert_eq!(
            calls("shell::fs::grep", json!({ "pattern": "x", "path": "." })),
            [file("Grep", "/home/ana/web")]
        );
        assert_eq!(
            calls(
                "coder::move",
                json!({ "files": [{ "from": "a", "to": "b" }] })
            ),
            [
                file("Read", &at("a")),
                file("Edit", &at("a")),
                file("Edit", &at("b"))
            ]
        );
        assert_eq!(
            calls("shell::fs::mv", json!({ "src": "a", "dst": "b" })),
            [
                file("Read", &at("a")),
                file("Edit", &at("a")),
                file("Edit", &at("b"))
            ]
        );
        assert_eq!(
            calls(
                "shell::fs::write",
                json!({ "path": "a", "content": "x",
                "files": [{ "path": "b", "content": "y" }] })
            ),
            [file("Edit", &at("a")), file("Edit", &at("b"))]
        );
        assert_eq!(
            calls(
                "shell::fs::sed",
                json!({ "files": ["a"], "path": "b", "pattern": "x",
                "replacement": "y" })
            ),
            [
                file("Read", &at("b")),
                file("Edit", &at("b")),
                file("Read", &at("a")),
                file("Edit", &at("a"))
            ]
        );
        assert_eq!(
            calls("coder::delete-file", json!({ "paths": ["a", "/b c"] })),
            [(
                "Bash",
                json!({ "argv": ["rm", "-r", at("a"), "/b c"], "cwd": "/home/ana/web" })
            )]
        );
        assert_eq!(
            calls("shell::fs::rm", json!({ "path": "-x" })),
            [(
                "Bash",
                json!({ "argv": ["rm", "-r", at("-x")], "cwd": "/home/ana/web" })
            )]
        );
    }

    #[test]
    fn what_an_edit_does_not_do_is_not_sure() {
        let sure = |function_id: &str, args: Value| plan(function_id, args).sure;
        assert!(sure(
            "shell::fs::sed",
            json!({ "files": ["a"], "pattern": "x", "replacement": "" })
        ));
        for args in [
            json!({ "path": ".", "pattern": "x", "replacement": "" }),
            json!({ "path": "a", "recursive": false, "pattern": "x", "replacement": "" }),
        ] {
            assert!(!sure("shell::fs::sed", args.clone()), "{args}");
        }
        for args in [
            json!({ "path": "a", "mode": "0600" }),
            json!({ "path": ".", "mode": "0777", "recursive": true }),
        ] {
            assert!(!sure("shell::fs::chmod", args.clone()), "{args}");
        }
        let write = |mode: Value| json!({ "path": "a", "content": "", "mode": mode });
        let create =
            |mode: Value| json!({ "files": [{ "path": "a", "content": "", "mode": mode }] });
        for (mode, plain) in [
            (json!("0644"), true),
            (json!("600"), true),
            (json!(null), true),
            (json!("0755"), false),
            (json!("4755"), false),
            (json!("666"), false),
            (json!(420), false),
        ] {
            assert_eq!(
                sure("shell::fs::write", write(mode.clone())),
                plain,
                "{mode}"
            );
            assert_eq!(
                sure("coder::create-file", create(mode.clone())),
                plain,
                "{mode}"
            );
        }
        for (function_id, args) in [
            (
                "coder::create-file",
                json!({ "files": [{ "path": "a", "content": "", "link": "/x" }] }),
            ),
            (
                "coder::update-file",
                json!({ "files": [{ "path": "a", "ops": [], "to": "b" }] }),
            ),
            (
                "coder::move",
                json!({ "files": [{ "from": "a", "to": "b", "copy": true }] }),
            ),
            (
                "coder::read-file",
                json!({ "paths": [{ "path": "a", "file": "b" }] }),
            ),
            ("coder::read-file", json!({ "path": "a", "file_path": "b" })),
            ("coder::search", json!({ "query": "x", "paths": ["/etc"] })),
            ("shell::fs::mkdir", json!({ "path": "a", "mode": "0777" })),
        ] {
            assert!(!sure(function_id, args.clone()), "{function_id} {args}");
        }
    }

    #[test]
    fn what_it_cannot_read_has_no_translation() {
        for (function_id, args) in [
            ("todo::write", json!({ "todos": [] })),
            ("coder::scaffold-worker", json!({ "name": "x" })),
            ("fp::pipe", json!({ "through": [] })),
            ("coder::read-file", json!({})),
            ("coder::read-file", json!({ "paths": [{ "file": "a" }] })),
            ("coder::create-file", json!({ "path": "a", "content": "" })),
            ("coder::update-file", json!({ "files": [{ "ops": [] }] })),
            ("coder::delete-file", json!({ "paths": [] })),
            ("coder::delete-file", json!({ "paths": "a" })),
            ("shell::fs::mv", json!({ "src": "a" })),
            (
                "shell::fs::read",
                json!({ "path": "a", "target": { "kind": "sandbox" } }),
            ),
            ("shell::fs::read", json!([])),
        ] {
            assert_eq!(
                translate(function_id, &args, ROOT),
                None,
                "{function_id} {args}"
            );
        }
        assert_eq!(
            translate("coder::tree", &json!({ "path": "a" }), None),
            None
        );
    }

    #[test]
    fn a_search_is_told_what_to_leave_out() {
        let leave = |function_id: &str, args: Value, files: &[&str]| {
            let mut args = args.as_object().unwrap().clone();
            let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
            without(function_id, &mut args, "/w", &files).map(|()| Value::Object(args))
        };
        assert_eq!(
            leave(
                "coder::search",
                json!({ "query": "x", "exclude_globs": ["dist/**"] }),
                &[
                    "/w/.env",
                    "/w/a/.env",
                    "/w/a[1]*.ts",
                    "/w/b/kept/",
                    "/real/w/.key"
                ]
            ),
            Some(
                json!({ "query": "x", "exclude_globs": ["dist/**", "**/.env", "**/a/.env",
                "**/a?1??.ts", "**/b/kept", "**/b/kept/**", "**/.key"] })
            )
        );
        assert_eq!(
            leave("shell::fs::grep", json!({ "path": "." }), &["/w/.env"]),
            Some(json!({ "path": ".", "exclude_glob": ["**/.env"] }))
        );
        assert_eq!(
            leave("coder::search", json!({ "exclude_globs": "x" }), &["/a"]),
            None
        );
        let many: Vec<String> = (0..=LEFT_OUT).map(|n| format!("/w/{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(leave("coder::search", json!({}), &many), None);
        assert_eq!(leave("coder::read-file", json!({}), &["/a"]), None);
        assert_eq!(leave("coder::read-file", json!({}), &[]), Some(json!({})));
    }

    // Prevents: a command judged by some words and run by others.
    #[test]
    fn a_command_runs_with_the_words_it_was_allowed_with() {
        let given = json!({ "command": "git status", "cwd": "a", "args": null });
        let mut args = given.as_object().unwrap().clone();
        let argv = ["git", "--no-pager", "status"].map(String::from);
        running("shell::exec", &mut args, &argv).unwrap();
        assert_eq!(
            Value::Object(args.clone()),
            json!({ "command": "git", "args": ["--no-pager", "status"], "cwd": "a" })
        );
        assert_eq!(running("coder::search", &mut args, &argv), None);
        assert_eq!(running("shell::exec", &mut args, &[]), None);
    }

    /// What `ide` runs and `provider-claude-code` judges of each case of the
    /// corpus. `UPDATE_GOLDENS=1` writes it anew.
    #[test]
    fn the_corpus_is_said_in_claude_codes_words() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/side-chat-corpus");
        let corpus = std::fs::read_to_string(format!("{dir}/cases.json")).unwrap();
        let corpus: Value = serde_json::from_str(&corpus).unwrap();
        // `"git…"`: git with the options that all its reads have.
        let git: Vec<String> = serde_json::from_value(corpus["git…"].clone()).unwrap();
        let mut lines = Vec::new();
        for case in corpus["cases"].as_array().unwrap() {
            let function_id = case["function"].as_str().unwrap();
            let answer = case["answer"].as_str().unwrap();
            let said = match translate(function_id, &case["args"], Some("/w/web")) {
                None => {
                    assert_eq!(answer, "ask", "{case}");
                    Value::Null
                }
                Some(Err(_)) => {
                    assert_eq!(answer, "refused", "{case}");
                    json!({ "refused": true })
                }
                Some(Ok(mut plan)) => {
                    let left: Vec<String> =
                        serde_json::from_value(case["leaves_out"].clone()).unwrap_or_default();
                    let folder = plan.calls[0].input["file_path"]
                        .as_str()
                        .unwrap_or_default();
                    without(function_id, &mut plan.arguments, folder, &left).unwrap();
                    if let Some(runs) = case["runs"].as_array() {
                        let words = |word: &Value| match word.as_str().unwrap() {
                            "git…" => git.clone(),
                            word => vec![word.to_string()],
                        };
                        let argv: Vec<String> = runs.iter().flat_map(words).collect();
                        running(function_id, &mut plan.arguments, &argv).unwrap();
                    }
                    assert!(
                        matches!(answer, "ask" | "deny") || plan.sure && answer != "refused",
                        "{case}"
                    );
                    let calls: Vec<Value> = plan
                        .calls
                        .iter()
                        .map(|call| json!({ "tool": call.tool, "input": call.input }))
                        .collect();
                    json!({ "sure": plan.sure, "calls": calls, "arguments": plan.arguments })
                }
            };
            lines.push(format!("  {said}"));
        }
        let said = format!("[\n{}\n]\n", lines.join(",\n"));
        let golden = format!("{dir}/calls.json");
        if std::env::var_os("UPDATE_GOLDENS").is_some() {
            std::fs::write(&golden, &said).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&golden).unwrap(), said);
    }
}
