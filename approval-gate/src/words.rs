//! What a held call does, and to what, in one line: what a person reads before allowing it.
//!
//! The line is written here from the whole arguments, never by a model, and what a call carries
//! cannot pass for the line's own words: a command is between backticks and a backtick in it is
//! escaped, a path with anything but plain characters is between quotes, what draws nothing or
//! turns the text around is shown as `�`, and what is cut says how much was left out, outside the
//! quotes. Values under credential-named keys never enter it. A credential typed inside a command
//! does, as it does in the record's `arguments_excerpt`.
//!
//! A function without a rule, or arguments that are not what its rule reads, get the function and
//! the arguments, shortened: a rule never guesses. [`Words::cut`] says when the call does more than
//! the line tells.

use std::cell::Cell;

use serde_json::Value;

use crate::redact::{REDACTED, is_credential_key, redact_secrets};
use crate::types::{AccessRequest, HookCall, JsonMap, Removes};

/// The most characters of the line, of one path or name in it, and of one command, besides the
/// note that says how much was left out.
const LINE_MAX: usize = 360;
const NAME_MAX: usize = 120;
const CODE_MAX: usize = 240;
/// How many targets of one call are named; the rest is counted.
const NAMED: usize = 3;

/// The line, and whether something of what runs is not in it: text that was shortened, a target
/// that was only counted, or an argument the line does not speak of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub line: String,
    pub cut: bool,
}

/// The conversation of this machine that `call` reads, for the line to say it by its title.
pub fn reads_conversation(call: &HookCall) -> Option<&str> {
    let reads = CONVERSATION.contains(&call.function_id.as_str()) && !away(call);
    filled(&call.arguments["session_id"]).filter(|_| reads)
}

const CONVERSATION: [&str; 4] = [
    "session::messages",
    "session::messages-tail",
    "session::messages-range",
    "session::get-message",
];

/// What `call` does, held before it runs. `conversation` is the title of the one it reads.
pub fn of_call(call: &HookCall, metadata: Option<&JsonMap>, conversation: Option<&str>) -> Words {
    let cut = Cell::new(false);
    let line = said(call, metadata, conversation, &cut);
    let line = Told::new(None, &cut).fit(&line, LINE_MAX);
    Words {
        line,
        cut: cut.get(),
    }
}

/// What a fix's sending does, as the worker that makes it says it. Who shows only this line offers the
/// whole call beside it: the files are not in it.
pub fn of_sending(sends: &Value) -> Words {
    let title = sends["title"].as_str().unwrap_or_default();
    Words {
        line: clip(&visible(title), LINE_MAX),
        cut: true,
    }
}

/// What `call` does, held because it reaches a folder its session may not use.
pub fn of_access(call: &HookCall, metadata: Option<&JsonMap>, access: &AccessRequest) -> Words {
    let cut = Cell::new(false);
    let t = Told::new(None, &cut);
    // The folder comes first in what is cut: allowing it is what the person decides.
    let needs = format!(
        ", which needs access to {}",
        t.name(&normal(&access.requested_root))
    );
    let room = LINE_MAX.saturating_sub(needs.chars().count());
    let line = t.fit(&said(call, metadata, None, &cut), room) + &needs;
    Words {
        line,
        cut: cut.get(),
    }
}

/// Whether the call runs in a namespace that is not this machine's.
fn away(call: &HookCall) -> bool {
    call.namespace.is_some() && call.namespace != call.implicit_namespace
}

fn said(
    call: &HookCall,
    metadata: Option<&JsonMap>,
    conversation: Option<&str>,
    cut: &Cell<bool>,
) -> String {
    let away = away(call);
    // The session's folder is on this machine: it says nothing of a path in another namespace.
    let root = metadata
        .filter(|_| !away)
        .and_then(|m| m.get("fs_scope")?.get("root")?.as_str());
    let t = Told {
        conversation,
        ..Told::new(root, cut)
    };
    let mut line = line(&call.function_id, &redact_secrets(&call.arguments), t, true);
    if let (true, Some(namespace)) = (away, &call.namespace) {
        line += &format!(", in the namespace {}", t.name(namespace));
    }
    line
}

/// `nested` allows the calls a call carries to be told one by one.
fn line(function: &str, args: &Value, t: Told, nested: bool) -> String {
    let target = &args["target"];
    let sandbox = target["kind"] == "sandbox";
    let t = if sandbox { t.nowhere() } else { t };
    // What a rule leaves out before it gives up is not left out of the line of the others.
    let before = t.cut.get();
    let known = files(function, args, t)
        .or_else(|| commands(function, args, t))
        .or_else(|| github(function, args, t))
        .or_else(|| fixes(function, args, t))
        .or_else(|| clouds(function, args, t))
        .or_else(|| conversations(function, args, t))
        .or_else(|| worktrees(function, args, t))
        .or_else(|| requests(function, args, t))
        .or_else(|| database(function, args, t))
        .or_else(|| nested.then(|| carried(function, args, t)).flatten());
    let Some(line) = known else {
        t.cut.set(before);
        return other(function, args, t);
    };
    if untold(args, says(function)) {
        t.cut.set(true);
    }
    match (sandbox, filled(&target["sandbox_id"])) {
        (true, Some(id)) => format!("{line}, in the sandbox {}", t.name(id)),
        (true, None) => line + ", in a sandbox",
        (false, _) => line,
    }
}

/// What `call` deletes on this machine, only when its arguments say exactly that: a file function,
/// or an `rm` with plain paths. Nothing here is a guess: a call that may delete something else, or
/// something more, gets `None`, as one that deletes nothing does.
pub fn removes(call: &HookCall, metadata: Option<&JsonMap>) -> Option<Removes> {
    let args = &call.arguments;
    let here = matches!(args["target"]["kind"].as_str(), None | Some("host"));
    if away(call) || !here || untold(args, says(&call.function_id)) {
        return None;
    }
    let root = metadata.and_then(|m| m.get("fs_scope")?.get("root")?.as_str());
    let (paths, folder, recursive) = match call.function_id.as_str() {
        "shell::fs::rm" | "coder::delete-file" => (
            named(args)?,
            root.map(str::to_owned),
            yes(args, "recursive"),
        ),
        "shell::exec" | "shell::exec_bg" if nothing(&args["env"]) && nothing(&args["stdin"]) => {
            let (paths, recursive) = rm(args)?;
            let folder = match (filled(&args["cwd"]), root) {
                (Some(cwd), _) if cwd.starts_with('/') => Some(cwd.to_owned()),
                (Some(cwd), Some(root)) => Some(format!("{root}/{cwd}")),
                (Some(_), None) => None,
                (None, root) => root.map(str::to_owned),
            };
            (paths, folder, recursive)
        }
        _ => return None,
    };
    let whole = paths
        .into_iter()
        .map(|path| {
            let whole = match path.starts_with('/') {
                true => path.to_owned(),
                false => format!("{}/{path}", folder.as_deref()?),
            };
            // `a/../b` is another place when `a` is a link, and no `rm` takes the folder it is in.
            if whole.split('/').any(|part| part == "..") || path.ends_with("/.") || path == "." {
                return None;
            }
            Some(normal(&whole)).filter(|whole| whole != "/")
        })
        .collect::<Option<Vec<_>>>()?;
    let cut = Cell::new(false);
    let t = Told::new(root, &cut);
    let target = t.several(whole.iter().map(|path| t.place(path)).collect());
    (!whole.is_empty()).then_some(Removes {
        paths: whole,
        target,
        recursive,
    })
}

/// The paths of a file call as it has them; `None` when one cannot be read.
fn named(args: &Value) -> Option<Vec<&str>> {
    let one = (!args["path"].is_null()).then(|| filled(&args["path"]));
    let many = args["paths"].as_array().into_iter().flatten().map(filled);
    one.into_iter().chain(many).collect()
}

/// The paths of an `rm` that does nothing else, and whether it takes folders. The words of a list
/// reach `rm` as they are; a line is read only when no shell would make another thing of it.
fn rm(args: &Value) -> Option<(Vec<&str>, bool)> {
    let program = filled(&args["command"])?;
    let list = match args.get("args").filter(|list| !list.is_null()) {
        Some(list) => strings(list)?,
        None => vec![],
    };
    let line = match (program, list.as_slice()) {
        ("bash" | "sh" | "zsh", ["-c" | "-lc", script]) => Some(*script),
        (line, []) => Some(line),
        _ => None,
    };
    let mut words = match line {
        Some(line) => {
            let words: Vec<&str> = line.split([' ', '\t']).filter(|w| !w.is_empty()).collect();
            words.iter().all(|word| plain(word)).then_some(words)?
        }
        None => std::iter::once(program).chain(list).collect(),
    }
    .into_iter();
    if words.next() != Some("rm") {
        return None;
    }
    let (mut paths, mut recursive, mut options) = (Vec::new(), false, true);
    for word in words {
        match word {
            "--" if options && paths.is_empty() => options = false,
            // Where an option may still come after a path depends on the system's `rm`.
            _ if options && word.starts_with('-') && !paths.is_empty() => return None,
            "--recursive" if options => recursive = true,
            "--force" | "--verbose" if options => {}
            _ if options && word.len() > 1 && word.starts_with('-') => {
                if !word[1..].chars().all(|c| "rRfvd".contains(c)) {
                    return None;
                }
                recursive |= word.contains(['r', 'R']);
            }
            "" => return None,
            path => paths.push(path),
        }
    }
    (!paths.is_empty()).then_some((paths, recursive))
}

/// The function and its arguments, for a call without a rule. One about secrets shows what they
/// are called and nothing else: their values are under any key (`secrets::set` takes `value`).
fn other(function: &str, args: &Value, t: Told) -> String {
    let secret = ["secret", "credential"]
        .iter()
        .any(|word| function.to_lowercase().contains(word));
    let mut shown = serde_json::Map::new();
    for (key, value) in args.as_object().into_iter().flatten() {
        let hidden = secret && !matches!(key.as_str(), "name" | "key" | "id");
        if key == "fs_scope" || hidden {
            t.cut.set(true);
        }
        match hidden {
            _ if key == "fs_scope" => continue,
            true => shown.insert(key.clone(), REDACTED.into()),
            false => shown.insert(key.clone(), value.clone()),
        };
    }
    let function = t.name(function);
    match args {
        Value::Object(_) if shown.is_empty() => format!("Call {function}"),
        Value::Null => format!("Call {function}"),
        Value::Object(_) => format!("Call {function} with {}", t.code(&json(&shown.into()))),
        _ => format!("Call {function} with {}", t.code(&json(args))),
    }
}

// --- the rules ------------------------------------------------------------------------------

fn files(function: &str, args: &Value, t: Told) -> Option<String> {
    let what = || t.paths(args);
    Some(match function {
        "shell::fs::read" | "coder::read-file" => format!("Read {}", t.several(what()?)),
        "shell::fs::ls" | "coder::list-folder" | "coder::tree" => {
            format!("List {}", t.several(what()?))
        }
        "shell::fs::stat" => format!("Look at {}", t.several(what()?)),
        "shell::fs::write" => format!("Write {}", t.several(what()?)),
        "coder::create-file" => {
            let files = args["files"].as_array()?;
            let over = files.iter().any(|file| yes(file, "overwrite"));
            let end = if over { ", over what's there" } else { "" };
            format!("Create {}{end}", t.several(what()?))
        }
        "coder::update-file" => format!("Edit {}", t.several(what()?)),
        "shell::fs::sed" => format!(
            "Replace {} with {} in {}{}",
            t.code(args["pattern"].as_str()?),
            t.code(args["replacement"].as_str()?),
            t.several(what()?),
            if yes(args, "recursive") {
                ", with everything in it"
            } else {
                ""
            },
        ),
        "shell::fs::mkdir" => format!("Create the folder {}", t.several(what()?)),
        "shell::fs::chmod" => {
            let mode = t.name(args["mode"].as_str()?);
            let mut line = format!("Set the permissions of {} to {mode}", t.several(what()?));
            if yes(args, "recursive") {
                line += ", with everything in it";
            }
            if !args["uid"].is_null() || !args["gid"].is_null() {
                let id = |key: &str| args[key].as_u64().map_or("-".into(), |id| id.to_string());
                line += &format!(", and its owner to {}:{}", id("uid"), id("gid"));
            }
            line
        }
        "shell::fs::rm" | "coder::delete-file" => {
            let what = what()?;
            let them = if what.len() == 1 { "it" } else { "them" };
            let mut line = format!("Delete {}", t.several(what));
            if yes(args, "recursive") {
                line += &format!(", with everything in {them}");
            }
            if yes(args, "include_protected") {
                line += ", keys and .env files too";
            }
            line
        }
        "shell::fs::mv" => moved(std::slice::from_ref(args), "src", "dst", t)?,
        "coder::move" => moved(args["files"].as_array()?, "from", "to", t)?,
        "shell::fs::grep" => format!(
            "Search for {} in {}",
            t.code(args["pattern"].as_str()?),
            t.several(what()?)
        ),
        "coder::search" => format!(
            "Search for {} in {}",
            t.code(args["query"].as_str()?),
            match args["path"].as_str() {
                Some(path) => t.place(path),
                None => t.place(t.root?),
            }
        ),
        _ => return None,
    })
}

fn moved(files: &[Value], from: &str, to: &str, t: Told) -> Option<String> {
    let each = files
        .iter()
        .map(|file| {
            let at = |key: &str| Some(t.place(filled(&file[key])?));
            Some(format!("{} to {}", at(from)?, at(to)?))
        })
        .collect::<Option<Vec<_>>>()?;
    let over = files.iter().any(|file| yes(file, "overwrite"));
    let end = if over { ", over what's there" } else { "" };
    (!each.is_empty()).then(|| format!("Move {}{end}", t.several(each)))
}

fn commands(function: &str, args: &Value, t: Told) -> Option<String> {
    let run = |command: String| {
        let mut line = format!("Run {}", t.code(&command));
        if let Some(folder) = args["cwd"].as_str().or(t.root) {
            line += &format!(" in {}", t.place(folder));
        }
        line
    };
    let mut line = match function {
        "shell::exec" => run(command(args)?),
        "shell::exec_bg" => run(command(args)?) + ", in the background",
        _ => return None,
    };
    let env: Vec<String> = args["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, _)| t.name(key))
        .collect();
    if !env.is_empty() {
        // Their values may be credentials: only what they are called is said.
        t.cut.set(true);
        line += &format!(", with {} set", t.several(env));
    }
    Some(line + &input(args, t))
}

/// The line a shell would read. `bash -c` is left out: what it runs is the command.
fn command(args: &Value) -> Option<String> {
    let program = filled(&args["command"])?;
    let Some(list) = args.get("args").filter(|list| !list.is_null()) else {
        return Some(program.to_owned());
    };
    let words = strings(list)?;
    if let ("bash" | "sh" | "zsh", ["-c" | "-lc", script]) = (program, words.as_slice()) {
        return Some((*script).to_owned());
    }
    Some(argv(program, &words))
}

/// Nothing in it means something else to a shell.
fn plain(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-+@:=,%".contains(c))
}

fn argv(program: &str, words: &[&str]) -> String {
    std::iter::once(&program)
        .chain(words)
        .map(|word| match plain(word) {
            true => (*word).to_owned(),
            false => format!("'{}'", word.replace('\'', r"'\''")),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a command reads as its input: with `bash`, it is what runs.
fn input(args: &Value, t: Told) -> String {
    filled(&args["stdin"])
        .map(|text| format!(", with {} as its input", t.code(text)))
        .unwrap_or_default()
}

fn github(function: &str, args: &Value, t: Told) -> Option<String> {
    let function = function.strip_prefix("github::")?;
    let repo = || Some(t.name(filled(&args["repo"])?));
    let numbered = |what: &str| {
        Some(format!(
            "{what} #{} of {}",
            args["number"].as_u64()?,
            repo()?
        ))
    };
    let body = |key: &str| {
        filled(&args[key])
            .map(|text| format!(": {}", t.quoted(text)))
            .unwrap_or_default()
    };
    Some(match function {
        "exec" => {
            let line = argv("gh", &strings(&args["args"])?);
            format!("Run {}{}", t.code(&line), input(args, t))
        }
        "api" => {
            let method = args["method"].as_str().unwrap_or("GET").to_uppercase();
            let sent = ["body", "fields"].iter().find(|key| !args[**key].is_null());
            let sent = sent
                .map(|key| format!(", with {}", t.code(&json(&args[*key]))))
                .unwrap_or_default();
            let path = t.name(filled(&args["path"])?);
            format!("Send {} to GitHub at {path}{sent}", t.name(&method))
        }
        "pr::view" | "pr::diff" | "pr::checks" => {
            format!("Read {}", numbered("pull request")?)
        }
        "pr::create" => {
            let mut line = format!(
                "Open {}the pull request {} in {}, from {}",
                if yes(args, "draft") {
                    "as a draft "
                } else {
                    ""
                },
                t.quoted(args["title"].as_str()?),
                repo()?,
                t.name(filled(&args["head"])?)
            );
            if let Some(base) = filled(&args["base"]) {
                line += &format!(" into {}", t.name(base));
            }
            line
        }
        "pr::edit" => format!("Edit {}", numbered("pull request")?),
        "pr::comment" => format!("Comment on {}{}", numbered("pull request")?, body("body")),
        "pr::review" => {
            let does = match args["event"].as_str()? {
                "approve" => "Approve",
                "request-changes" => "Request changes on",
                "comment" => "Comment on",
                _ => return None,
            };
            format!("{does} {}{}", numbered("pull request")?, body("body"))
        }
        "pr::merge" => {
            let mut line = format!("Merge {}", numbered("pull request")?);
            if yes(args, "delete_branch") {
                line += ", and delete its branch";
            }
            if yes(args, "auto") {
                line += ", once its checks pass";
            }
            line
        }
        "issue::view" => format!("Read {}", numbered("issue")?),
        "issue::create" => format!(
            "Open the issue {} in {}",
            t.quoted(args["title"].as_str()?),
            repo()?
        ),
        "issue::edit" => format!("Edit {}", numbered("issue")?),
        "issue::comment" => format!("Comment on {}{}", numbered("issue")?, body("body")),
        "issue::close" => format!("Close {}{}", numbered("issue")?, body("comment")),
        "run::rerun" => format!(
            "Run the workflow run {} of {} again",
            args["run_id"].as_u64()?,
            repo()?
        ),
        "run::cancel" => format!(
            "Cancel the workflow run {} of {}",
            args["run_id"].as_u64()?,
            repo()?
        ),
        "workflow::run" => {
            let workflow = t.name(filled(&args["workflow"])?);
            let mut line = format!("Start the workflow {workflow} of {}", repo()?);
            if let Some(on) = filled(&args["ref"]) {
                line += &format!(" on {}", t.name(on));
            }
            if !args["inputs"].is_null() {
                line += &format!(", with {}", t.code(&json(&args["inputs"])));
            }
            line
        }
        "release::create" => {
            let does = if yes(args, "draft") {
                "Draft"
            } else {
                "Publish"
            };
            let tag = t.name(filled(&args["tag"])?);
            format!("{does} the release {tag} of {}", repo()?)
        }
        "branch::create" => {
            let branch = t.name(filled(&args["branch"])?);
            let mut line = format!("Create the branch {branch} in {}", repo()?);
            if let Some(from) = filled(&args["from"]) {
                line += &format!(", from {}", t.name(from));
            }
            line
        }
        "commit::create" => {
            let first = filled(&args["message"])?.trim().lines().next()?;
            let branch = t.name(filled(&args["branch"])?);
            let written = in_repo(&args["files"], t)?;
            let deleted = in_repo(&args["delete"], t)?;
            let does = match (written.is_empty(), deleted.is_empty()) {
                (true, true) => return None,
                (false, true) => format!("write {}", t.several(written)),
                (true, false) => format!("delete {}", t.several(deleted)),
                (false, false) => format!(
                    "write {}, and delete {}",
                    t.several(written),
                    t.several(deleted)
                ),
            };
            if filled(&args["message"])?.trim() != first {
                t.cut.set(true);
            }
            let message = t.quoted(first);
            format!(
                "Commit {message} to the branch {branch} of {}: {does}",
                repo()?
            )
        }
        _ => return None,
    })
}

/// `iii-cloud::handoff::push`, when the worker that makes it does not say what it would do: the
/// commit's first line, and never all it has.
fn fixes(function: &str, args: &Value, t: Told) -> Option<String> {
    if function != "iii-cloud::handoff::push" {
        return None;
    }
    t.cut.set(true);
    let first = filled(&args["message"])?
        .lines()
        .find(|line| !line.trim().is_empty())?;
    let first = clip(&visible(first.trim()), NAME_MAX);
    let then = match yes(args, "pull_request") {
        true => " and open its pull request",
        false => "",
    };
    Some(format!("Send “{first}” to GitHub{then}"))
}

/// The paths of a repository on GitHub, which are not of the session's folder. `None` when one of
/// them cannot be read.
fn in_repo(list: &Value, t: Told) -> Option<Vec<String>> {
    let items = list.as_array().into_iter().flatten();
    items
        .map(|item| Some(t.name(filled(item).or_else(|| filled(&item["path"]))?)))
        .collect()
}

/// What is only the person's in iii cloud, and new enough that a machine's rules may not name it: the
/// worker refuses it from an agent whatever they answer, and the line still says what was asked.
fn clouds(function: &str, args: &Value, t: Told) -> Option<String> {
    let named = |key: &str| Some(t.name(filled(&args[key])?));
    Some(match function {
        "iii-cloud::promote" => {
            let (from, to) = (named("from_environment_id")?, named("to_environment_id")?);
            let until = match &args["commit"] {
                Value::Null => String::new(),
                commit => format!(", up to the commit {}", t.name(filled(commit)?)),
            };
            format!("Open the pull request that takes the environment {from} into {to}{until}")
        }
        "iii-cloud::secret::generate" => {
            let over = match yes(args, "replace") {
                true => ", over the one it has",
                false => "",
            };
            let (name, of) = (named("name")?, named("environment_id")?);
            format!("Give the secret {name} of the environment {of} a random value{over}")
        }
        "iii-cloud::clone" => format!(
            "Clone {} into {}",
            named("repository")?,
            t.name(filled(&args["path"])?)
        ),
        _ => return None,
    })
}

/// By its title, or by its id when the one who holds it does not know it.
fn conversations(function: &str, args: &Value, t: Told) -> Option<String> {
    let id = filled(&args["session_id"]).filter(|_| CONVERSATION.contains(&function))?;
    let name = t.conversation.map_or_else(|| t.name(id), |c| t.quoted(c));
    Some(format!("Read the conversation {name}"))
}

/// `text`, or its beginning, for a line that says elsewhere that it is not all.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_owned(),
    }
}

fn worktrees(function: &str, args: &Value, t: Told) -> Option<String> {
    let id = || Some(t.name(filled(&args["worktree_id"])?));
    Some(match function {
        "worktree::create" => {
            let mut line = format!(
                "Create a git worktree of {}",
                t.place(filled(&args["repo_path"])?)
            );
            if let Some(branch) = filled(&args["branch"]) {
                line += &format!(" on the branch {}", t.name(branch));
            }
            line
        }
        "worktree::remove" => {
            let mut line = format!("Remove the git worktree {}", id()?);
            if yes(args, "delete_branch") {
                line += ", with its branch";
            }
            if yes(args, "force") {
                line += ", even with work that isn't saved";
            }
            line
        }
        "worktree::land" => {
            let target = t.name(filled(&args["target_branch"])?);
            let mut line = format!("Land the git worktree {} on {target}", id()?);
            if let Some(test) = filled(&args["test_cmd"]) {
                line += &format!(", after {}", t.code(test));
            }
            line
        }
        _ => return None,
    })
}

fn requests(function: &str, args: &Value, t: Told) -> Option<String> {
    let url = || Some(t.address(filled(&args["url"])?));
    Some(match function {
        "web::fetch" | "browser::fetch" => {
            let method = args["method"].as_str().unwrap_or("GET").to_uppercase();
            let body = if function == "web::fetch" {
                "body"
            } else {
                "data"
            };
            let sent = match (&args["json"], &args[body]) {
                (Value::Null, Value::Null) => String::new(),
                (Value::Null, Value::String(body)) => format!(", with {}", t.code(body)),
                (Value::Null, sent) | (sent, _) => format!(", with {}", t.code(&json(sent))),
            };
            match method.as_str() {
                "GET" => format!("Fetch {}{sent}", url()?),
                _ => format!("Send {} to {}{sent}", t.name(&method), url()?),
            }
        }
        "browser::navigate" => format!("Open {} in the browser", url()?),
        _ => return None,
    })
}

fn database(function: &str, args: &Value, t: Told) -> Option<String> {
    let function = function.strip_prefix("database::")?;
    let on = || match filled(&args["db"]) {
        Some(db) => format!("on the database {}", t.name(db)),
        None => "on the database".to_owned(),
    };
    let sql = |of: &Value| {
        filled(&of["sql"])
            .or(filled(&of["query"]))
            .map(|sql| t.code(sql))
    };
    let values = match &args["params"] {
        params if nothing(params) => String::new(),
        params => format!(", with the values {}", t.code(&json(params))),
    };
    Some(match function {
        "query" | "execute" => format!("Run {} {}{values}", sql(args)?, on()),
        "transactionQuery" | "transactionExecute" => {
            format!("Run {} in an open transaction{values}", sql(args)?)
        }
        "transaction" | "executeBatch" => {
            let each = args["statements"].as_array()?.iter().map(sql);
            let each = each.collect::<Option<Vec<_>>>().filter(|e| !e.is_empty())?;
            format!("Run {} {}", t.several(each), on())
        }
        "insertRow" => format!(
            "Add a row to {} {}: {}",
            t.name(filled(&args["table"])?),
            on(),
            t.code(&json(&args["values"]))
        ),
        _ => return None,
    })
}

/// The calls `fp::batch` and `fp::pipe` make: allowing the one allows them all.
fn carried(function: &str, args: &Value, t: Told) -> Option<String> {
    let (calls, how) = match function {
        "fp::batch" => (args["calls"].as_array()?, ""),
        "fp::pipe" => (args["through"].as_array()?, ", each fed by the one before"),
        _ => return None,
    };
    let each = calls
        .iter()
        .take(NAMED)
        .map(|call| {
            let function = filled(&call["function"])?;
            Some(match filled(&call["namespace"]) {
                Some(namespace) => format!(
                    "{}, in the namespace {}",
                    line(function, &call["payload"], t.nowhere(), false),
                    t.name(namespace)
                ),
                None => line(function, &call["payload"], t, false),
            })
        })
        .collect::<Option<Vec<_>>>()
        .filter(|each| !each.is_empty())?;
    let rest = match calls.len() - each.len() {
        0 => String::new(),
        n => {
            t.cut.set(true);
            format!("; and {n} more")
        }
    };
    let calls = match calls.len() {
        1 => "1 call".to_owned(),
        n => format!("{n} calls"),
    };
    Some(format!("Make {calls}{how}: {}{rest}", each.join("; ")))
}

/// The arguments a rule's line says, by their keys, those of what it lists (`files`) with the
/// others. A key that is not here was left out of the line, and the line says so: a function whose
/// arguments grow never hides one.
fn says(function: &str) -> &'static [&'static str] {
    match function {
        "shell::fs::read" | "shell::fs::stat" | "shell::fs::ls" | "coder::read-file"
        | "coder::list-folder" | "coder::tree" | "coder::update-file" | "shell::fs::write" => {
            &["path", "paths", "files"]
        }
        "coder::create-file" => &["files", "path", "overwrite"],
        "shell::fs::mkdir" => &["path", "parents"],
        "shell::fs::sed" => &["files", "path", "pattern", "replacement", "recursive"],
        "shell::fs::chmod" => &["path", "paths", "mode", "uid", "gid", "recursive"],
        "shell::fs::rm" | "coder::delete-file" => {
            &["path", "paths", "recursive", "include_protected"]
        }
        "shell::fs::mv" => &["src", "dst", "overwrite"],
        "coder::move" => &["files", "from", "to", "overwrite"],
        "shell::fs::grep" => &["path", "paths", "pattern", "recursive"],
        "coder::search" => &["path", "query"],
        "shell::exec" | "shell::exec_bg" => &["command", "args", "cwd", "env", "stdin"],
        "github::exec" => &["args", "stdin"],
        "github::api" => &["path", "method", "body", "fields"],
        "github::pr::create" => &["repo", "title", "head", "base", "draft"],
        "github::pr::comment" | "github::issue::comment" => &["repo", "number", "body"],
        "github::pr::review" => &["repo", "number", "event", "body"],
        "github::pr::merge" => &["repo", "number", "delete_branch", "auto"],
        "github::issue::create" => &["repo", "title"],
        "github::issue::close" => &["repo", "number", "comment"],
        "github::run::rerun" | "github::run::cancel" => &["repo", "run_id"],
        "github::workflow::run" => &["repo", "workflow", "ref", "inputs"],
        "github::release::create" => &["repo", "tag", "draft"],
        "github::branch::create" => &["repo", "branch", "from"],
        // With another commit than `head_sha` there, nothing is written: it does nothing more.
        "github::commit::create" => &[
            "repo", "branch", "message", "files", "path", "delete", "head_sha",
        ],
        // The worker takes no hand-off but the calling chat's own, and `cause_found` and `changes`
        // change only what the page says of the fix.
        "iii-cloud::handoff::push" => &[
            "repository",
            "branch",
            "files",
            "message",
            "pull_request",
            "handoff_id",
            "id",
            "cause_found",
            "changes",
        ],
        "iii-cloud::promote" => &["from_environment_id", "to_environment_id", "commit"],
        "iii-cloud::secret::generate" => &["environment_id", "name", "replace"],
        "iii-cloud::clone" => &["repository", "path"],
        // Which part of the conversation is read, and how it is given back: it is still that conversation.
        "session::messages"
        | "session::messages-tail"
        | "session::messages-range"
        | "session::get-message" => &[
            "session_id",
            "limit",
            "cursor",
            "roles",
            "entry_id",
            "entry_ids",
            "after_entry_id",
            "before_entry_id",
            "from_entry_id",
            "to_entry_id",
            "until_entry_id",
            "include_custom",
            "custom_types",
            "include_image_data",
            "content",
        ],
        "worktree::create" => &["repo_path", "branch"],
        "worktree::remove" => &["worktree_id", "delete_branch", "force"],
        "worktree::land" => &["worktree_id", "target_branch", "test_cmd"],
        "web::fetch" => &["url", "method", "json", "body"],
        "browser::fetch" => &["url", "method", "json", "data"],
        "browser::navigate" => &["url", "session_id"],
        "database::query" | "database::execute" => &["db", "sql", "query", "params"],
        "database::transactionQuery" | "database::transactionExecute" => {
            &["transaction_id", "sql", "query", "params"]
        }
        "database::transaction" | "database::executeBatch" => &["db", "statements", "sql", "query"],
        "database::insertRow" => &["db", "table", "values"],
        "fp::batch" => &["calls", "id", "function", "payload", "namespace"],
        "fp::pipe" => &["through", "function", "payload", "namespace"],
        _ if function.starts_with("github::") => &["repo", "number"],
        _ => &[],
    }
}

/// Two names of one argument: a rule says one of them.
const EITHER: [[&str; 2]; 4] = [
    ["body", "fields"],
    ["json", "body"],
    ["json", "data"],
    ["sql", "query"],
];

/// Whether an argument that does something is not in what the rule says.
fn untold(args: &Value, says: &[&str]) -> bool {
    // Where it runs is said apart, and how long it may take changes nothing it does.
    const ASIDE: [&str; 3] = ["fs_scope", "target", "timeout_ms"];
    const LISTS: [&str; 4] = ["files", "calls", "through", "statements"];
    let twice = EITHER.iter().any(|pair| {
        pair.iter()
            .all(|key| says.contains(key) && !nothing(&args[*key]))
    });
    twice
        || args.as_object().into_iter().flatten().any(|(key, value)| {
            let key = key.as_str();
            let listed = || value.as_array().filter(|_| LISTS.contains(&key));
            !nothing(value)
                && !ASIDE.contains(&key)
                && (!says.contains(&key)
                    || listed().is_some_and(|items| items.iter().any(|item| untold(item, says))))
        })
}

/// An argument given and empty: it asks for nothing.
fn nothing(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

// --- reading the arguments ------------------------------------------------------------------

fn filled(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

fn yes(args: &Value, key: &str) -> bool {
    args[key] == true
}

fn strings(list: &Value) -> Option<Vec<&str>> {
    list.as_array()?.iter().map(Value::as_str).collect()
}

fn json(value: &Value) -> String {
    value.to_string()
}

// --- how it is shown ------------------------------------------------------------------------

/// Writes the parts of a line, and keeps whether something of the call is not in it.
#[derive(Clone, Copy)]
struct Told<'a> {
    /// The session's folder, when the call's paths are of this machine.
    root: Option<&'a str>,
    /// The title of the conversation the call reads.
    conversation: Option<&'a str>,
    cut: &'a Cell<bool>,
}

impl<'a> Told<'a> {
    fn new(root: Option<&'a str>, cut: &'a Cell<bool>) -> Self {
        Self {
            root,
            conversation: None,
            cut,
        }
    }

    /// For a call whose paths are not of the session's folder.
    fn nowhere(self) -> Self {
        Self { root: None, ..self }
    }

    /// The paths of a file call. `None` when one of them cannot be read: what is not named must not
    /// go unsaid.
    fn paths(self, args: &Value) -> Option<Vec<String>> {
        let mut found = Vec::new();
        if !args["path"].is_null() {
            found.push(self.place(filled(&args["path"])?));
        }
        for key in ["paths", "files"] {
            for item in args[key].as_array().into_iter().flatten() {
                let path = filled(item).or_else(|| filled(&item["path"]))?;
                found.push(self.place(path));
            }
        }
        (!found.is_empty()).then_some(found)
    }

    /// A path, from the name of the session's folder when it is inside it, and whole when it is not:
    /// `loja-api/testes/dist`, `/etc/hosts`.
    fn place(self, path: &str) -> String {
        let Some(root) = self.root.map(normal) else {
            return self.name(path);
        };
        let whole = if path.starts_with('/') {
            normal(path)
        } else {
            normal(&format!("{root}/{path}"))
        };
        let folder = root.rsplit('/').next().unwrap_or_default();
        match whole.strip_prefix(&root) {
            Some(rest) if !folder.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
                self.name(&format!("{folder}{rest}"))
            }
            _ => self.name(&whole),
        }
    }

    /// The address with the host it goes to: a sign-in before it (`https://github.com@evil.test`) and
    /// the credentials of its query are left out.
    fn address(self, url: &str) -> String {
        let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (host, path) = rest.split_at(end);
        let (sign_in, host) = match host.rsplit_once('@') {
            Some((_, host)) => {
                self.cut.set(true);
                (" (with a sign-in in the address)", host)
            }
            None => ("", host),
        };
        let path = match path.split_once('?') {
            Some((path, query)) => {
                let query = query.split('&').map(|pair| match pair.split_once('=') {
                    Some((key, _)) if is_credential_key(key) => format!("{key}={REDACTED}"),
                    _ => pair.to_owned(),
                });
                format!("{path}?{}", query.collect::<Vec<_>>().join("&"))
            }
            None => path.to_owned(),
        };
        let scheme = match scheme {
            "" => String::new(),
            scheme => format!("{scheme}://"),
        };
        self.name(&format!("{scheme}{host}{path}")) + sign_in
    }

    /// "a", "a and b", "a, b and c", "a, b, c and 4 more".
    fn several(self, mut items: Vec<String>) -> String {
        let more = items.len().saturating_sub(NAMED);
        items.truncate(NAMED);
        if more > 0 {
            self.cut.set(true);
            return format!("{} and {more} more", items.join(", "));
        }
        let last = items.pop().unwrap_or_default();
        match items.is_empty() {
            true => last,
            false => format!("{} and {last}", items.join(", ")),
        }
    }

    /// A path, an address or a name: bare when it is made of plain characters, else between quotes.
    fn name(self, text: &str) -> String {
        let plain = !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_alphanumeric() || "/._-+@~:?&=%#$[]()<>*".contains(c));
        let (shown, left) = self.shorten(&visible(text), NAME_MAX);
        match plain {
            true => format!("{shown}{left}"),
            false => format!("“{}”{left}", shown.replace('”', "\\”")),
        }
    }

    /// Words somebody wrote: a title, a comment.
    fn quoted(self, text: &str) -> String {
        let (shown, left) = self.shorten(&visible(text), NAME_MAX);
        format!("“{}”{left}", shown.replace('”', "\\”"))
    }

    /// A command, a statement or JSON, between backticks.
    fn code(self, text: &str) -> String {
        let (shown, left) = self.shorten(&visible(text.trim()), CODE_MAX);
        format!("`{}`{left}", shown.replace('`', "\\`"))
    }

    /// The start and the end of what is longer than `max`, and how much was left out: what a long
    /// command does last is not hidden by what comes first.
    fn shorten(self, text: &str, max: usize) -> (String, String) {
        let long = text.chars().count();
        if long <= max {
            return (text.to_owned(), String::new());
        }
        self.cut.set(true);
        let start = max * 3 / 5;
        let end = max - start;
        let head: String = text.chars().take(start).collect();
        let tail: String = text.chars().skip(long - end).collect();
        (
            format!("{head}…{tail}"),
            format!(" ({} characters left out)", long - max),
        )
    }

    fn fit(self, line: &str, max: usize) -> String {
        let (line, left) = self.shorten(line, max);
        line + &left
    }
}

/// An absolute path without `.`, `..` and repeated slashes, as the text of it goes: links are not
/// followed.
fn normal(path: &str) -> String {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

/// The text with every character it has: a line break is `⏎`, any other space is a space, and
/// what draws nothing or changes the direction of the text is `�`.
fn visible(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            '\n' => '⏎',
            c if c.is_whitespace() => ' ',
            c if c.is_control() || hidden(c) => char::REPLACEMENT_CHARACTER,
            c => c,
        })
        .collect()
}

fn hidden(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x2800 | 0x3164
            | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB | 0xE0000..=0xE0FFF
    )
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
