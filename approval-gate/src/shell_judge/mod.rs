//! Whether a shell command needs a person, judged by the command itself: one
//! function (`shell::exec`) covers listing a folder and deleting it, so a mark
//! on the function cannot say it.
//!
//! The answer is yes or no. No is only for what this module takes apart
//! completely: a program on its short list ([`commands`]), with options that
//! list names, on paths inside the chat's folder. A line that joins
//! several commands ([`script`]) needs a person as soon as one of them does.
//! Everything else needs one: an unknown program, option or argument, a
//! variable, a redirection into a file, a line that cannot be read.
//!
//! What a file holds is not for this module to give away: a command that shows
//! it (`cat`, `grep`) is not on the list, whatever file it names.
//!
//! Limits, by design: it reads names, not the machine. Which file `ls` is, and
//! where a link inside the folder leads, it cannot see.

mod commands;
mod script;
#[cfg(test)]
mod tests;

use serde_json::{Map, Value};

/// The functions that run one command, given as `command` and `args`.
pub const COMMAND_FUNCTIONS: [&str; 2] = ["shell::exec", "shell::exec_bg"];

/// The arguments a judged call may have. `stdin` and `env` change what a
/// program does, `target` where it runs: a call that sets one needs a person,
/// and so does one with an argument nobody here knows.
const PLAIN_ARGUMENTS: [&str; 5] = ["command", "args", "timeout_ms", "follow_worktree", "job_id"];

/// The longest command line that is taken apart, in bytes.
const LONGEST_LINE: usize = 4_096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every part is known to only list.
    NeedsNoHuman,
    NeedsHuman(Why),
}

/// Why a command needs a person, naming the part that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The call or its line could not be taken apart.
    Unread(&'static str),
    /// This program is not on the list.
    Program(String),
    /// The program is, but not with this option or argument.
    Argument { program: String, argument: String },
    /// A path that is not known to be inside the chat's folder.
    Path { program: String, path: String },
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unread(what) => write!(f, "{what}"),
            Self::Program(program) => {
                write!(
                    f,
                    "`{program}` is not on the list of commands that only list"
                )
            }
            Self::Argument { program, argument } => {
                write!(f, "`{program}` with `{argument}` may do more than list")
            }
            Self::Path { program, path } => {
                write!(
                    f,
                    "`{program}` looks at `{path}`, which may be outside the chat's folder"
                )
            }
        }
    }
}

/// Judge a call of one of the [`COMMAND_FUNCTIONS`]; `None` for any other
/// function.
pub fn judge(function_id: &str, arguments: &Value) -> Option<Verdict> {
    if !COMMAND_FUNCTIONS.contains(&function_id) {
        return None;
    }
    Some(match judge_call(arguments) {
        Ok(()) => Verdict::NeedsNoHuman,
        Err(why) => Verdict::NeedsHuman(why),
    })
}

fn judge_call(arguments: &Value) -> Result<(), Why> {
    let Value::Object(call) = arguments else {
        return Err(Why::Unread("the call's arguments are not an object"));
    };
    let folder = Folder::of(call)?;
    for (name, value) in call {
        let plain = match name.as_str() {
            // Read below: the harness writes it over whatever the agent sent.
            "fs_scope" => true,
            "cwd" => value.as_str().is_some_and(|cwd| folder.holds(cwd)),
            name => PLAIN_ARGUMENTS.contains(&name),
        };
        if !plain && !value.is_null() {
            return Err(Why::Unread(match name.as_str() {
                "cwd" => "the command may run outside the chat's folder",
                "env" => "the call sets environment variables",
                "stdin" => "the call hands the command input",
                "target" => "the call names where the command runs",
                _ => "the call has an argument the gate does not know",
            }));
        }
    }
    let argv = argv(call)?;
    if argv.iter().map(String::len).sum::<usize>() > LONGEST_LINE {
        return Err(Why::Unread("the command is too long to take apart"));
    }
    match argv.as_slice() {
        [shell, flag, line] if matches!(shell.as_str(), "sh" | "bash") && flag == "-c" => {
            for command in script::commands(line)? {
                commands::judge(&command, folder)?;
            }
            Ok(())
        }
        argv => commands::judge(argv, folder),
    }
}

/// The program and its arguments as `shell::exec` reads them: `args` as they
/// are, or without `args` the words of `command`.
fn argv(call: &Map<String, Value>) -> Result<Vec<String>, Why> {
    const UNREAD: Why = Why::Unread("the command cannot be read");
    let command = call.get("command").and_then(Value::as_str).ok_or(UNREAD)?;
    match call.get("args") {
        None | Some(Value::Null) => shell_words::split(command).map_err(|_| UNREAD),
        Some(Value::Array(args)) => std::iter::once(Some(command))
            .chain(args.iter().map(Value::as_str))
            .map(|word| word.map(str::to_string).ok_or(UNREAD))
            .collect(),
        Some(_) => Err(UNREAD),
    }
}

/// The chat's folder, which the harness stamps on every command
/// (`fs_scope.root`) and the command runs in or below.
#[derive(Clone, Copy)]
struct Folder<'a> {
    root: &'a str,
}

impl<'a> Folder<'a> {
    /// A command without one runs wherever its worker does, so it needs a
    /// person, and so does one whose folder is the whole disk.
    fn of(call: &'a Map<String, Value>) -> Result<Self, Why> {
        call.get("fs_scope")
            .and_then(|scope| scope.get("root"))
            .and_then(Value::as_str)
            .map(|root| root.trim_end_matches('/'))
            .filter(|root| root.starts_with('/') && !climbs(root))
            .map(|root| Self { root })
            .ok_or(Why::Unread("the chat has no folder of its own"))
    }

    /// Whether `path`, as written, is this folder or lies below it. A relative
    /// one starts from the command's own folder, which is inside.
    fn holds(self, path: &str) -> bool {
        if path.is_empty() || climbs(path) || path.contains(['\0', '\n', '\r', '\\', ':']) {
            return false;
        }
        match path.strip_prefix(self.root) {
            Some(below) => below.is_empty() || below.starts_with('/'),
            None => !path.starts_with(['/', '~']),
        }
    }
}

fn climbs(path: &str) -> bool {
    path.split('/').any(|part| part == "..")
}
