//! `claude-code::permissions::check`: what a conversation may do now, asked
//! about one call before anything makes it (chat-harnesses H38).
//!
//! The side chat of a conversation is an iii session: its calls never reach
//! Claude Code, which judges the conversation's own. This says of a call
//! what Claude Code would, in its order: the deny rules, the ask rules, the
//! allow rules, the mode. It answers `allow` only for what the rules, the
//! mode and the call's text prove; whatever it cannot tell (a hook's answer,
//! the auto mode's classifier, a settings file it cannot read, a program it
//! does not know) is `ask`. `rules::covers` reads the same rules loosely, to
//! ask once too often: it must never allow.
//!
//! A command comes as the words the program gets ([`argv`]): what is judged
//! is what runs. What only reads is a short list ([`reads`]), and some of it
//! runs with more words than it was written with ([`Judged::runs`]): to run
//! no program of the repository's ([`git`]), and to leave out what the rules
//! refuse. A file the rules refuse is refused to every program that names
//! it, or a folder that holds it and that cannot be left out of. And what a
//! read may cost is bounded ([`cost`]).

mod argv;
mod cost;
pub(crate) mod git;
mod reads;

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

use crate::cli::permission::{self, Request};
use crate::cli::worker::Worker;
use argv::Word;
use git::Named;
use reads::{Kind, LeavesOut, Reading, Shows};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    Ask,
}

/// What becomes of a call.
#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub decision: Decision,
    /// Why not `allow`, for the person or the model.
    pub reason: Option<String>,
    /// It changes nothing.
    pub reads: bool,
    /// The rule that would allow this call, and nothing more, from now on.
    pub rule: Option<String>,
    /// `Grep`: files and folders under the folder that the rules refuse, for
    /// the search to leave out.
    pub leaves_out: Vec<PathBuf>,
    /// `Bash`: the words that must run, when they are not those that were
    /// asked about.
    pub runs: Option<Vec<String>>,
}

impl Judged {
    fn allow(reads: bool) -> Self {
        Self {
            decision: Decision::Allow,
            reason: None,
            reads,
            rule: None,
            leaves_out: Vec::new(),
            runs: None,
        }
    }

    fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Deny,
            reason: Some(reason.into()),
            reads: false,
            rule: None,
            leaves_out: Vec::new(),
            runs: None,
        }
    }

    fn ask(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Ask,
            reason: Some(reason.into()),
            reads: false,
            rule: None,
            leaves_out: Vec::new(),
            runs: None,
        }
    }

    fn with(mut self, rule: Option<String>) -> Self {
        self.rule = rule;
        self
    }
}

/// A permission rule, `Tool` or `Tool(content)`.
#[derive(Debug, Clone, PartialEq)]
struct Rule {
    tool: String,
    content: Option<String>,
    text: String,
    /// Where its `/path` starts.
    anchor: PathBuf,
}

impl Rule {
    fn parse(text: &str, anchor: &Path) -> Option<Self> {
        let text = text.trim();
        let (tool, content) = match text.split_once('(') {
            Some((tool, rest)) => (tool, Some(rest.strip_suffix(')')?.trim())),
            None => (text, None),
        };
        // `Bash(*)` is `Bash`; a file tool's stays in its folders.
        let content = content.filter(|c| !c.is_empty()).filter(|c| {
            *c != "*"
                || matches!(
                    tool,
                    "Read" | "Edit" | "Write" | "NotebookEdit" | "MultiEdit"
                )
        });
        (!tool.is_empty()).then(|| Self {
            tool: tool.to_string(),
            content: content.map(str::to_string),
            text: text.to_string(),
            anchor: anchor.to_path_buf(),
        })
    }
}

#[derive(Debug, Clone, Default)]
struct Rules {
    deny: Vec<Rule>,
    ask: Vec<Rule>,
    allow: Vec<Rule>,
}

/// What a conversation runs under.
#[derive(Debug, Clone, Default)]
struct Standing {
    cwd: PathBuf,
    /// Its working directories, resolved, the project folder first.
    dirs: Vec<PathBuf>,
    home: Option<PathBuf>,
    rules: Rules,
    mode: String,
    block_reads: bool,
    block_writes: bool,
    /// The matchers of the hooks that may refuse or ask about a call.
    hooks: Vec<String>,
    /// Why its rules cannot all be known.
    unknown: Option<String>,
    /// Until when one judgement may look through folders, and how many files
    /// it looked at.
    until: Cell<Option<std::time::Instant>>,
    looked: Cell<usize>,
}

const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

const PROTECTED_DIRS: [&str; 11] = [
    ".git",
    ".vscode",
    ".idea",
    ".husky",
    ".cargo",
    ".devcontainer",
    ".yarn",
    ".mvn",
    ".claude",
    "dev-mods",
    // A file or a folder, which every `jq` reads its words from.
    ".jq",
];

const PROTECTED_FILES: [&str; 42] = [
    ".gitconfig",
    ".gitmodules",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_aliases",
    ".bash_logout",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    ".zlogout",
    ".profile",
    ".envrc",
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pnp.cjs",
    ".pnp.loader.mjs",
    ".pnpmfile.cjs",
    "bunfig.toml",
    ".bunfig.toml",
    ".bazelrc",
    ".bazelversion",
    ".bazeliskrc",
    ".pre-commit-config.yaml",
    "lefthook.yml",
    "lefthook.yaml",
    ".lefthook.yml",
    ".lefthook.yaml",
    "gradle-wrapper.properties",
    "maven-wrapper.properties",
    ".devcontainer.json",
    ".ripgreprc",
    "pyrightconfig.json",
    ".mcp.json",
    ".claude.json",
    "remote-settings.json",
    "settings.json",
    "settings.local.json",
    "managed-settings.json",
    ".gitattributes",
];

/// What a program does with the files it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Says its words, whatever they are.
    None,
    /// Shows that a file is there, its size or its dates.
    Names,
    Reads,
    Writes,
    /// Not known here.
    Unknown,
}

fn use_of(words: &[Word]) -> Use {
    let has = |starts: &str| words[1..].iter().any(|word| word.text.starts_with(starts));
    match argv::program(&words[0]) {
        "echo" | "printf" | "true" | "false" | "pwd" => Use::None,
        // What git shows of a file's past is judged apart.
        "ls" | "du" | "stat" | "tree" | "test" | "[" | "basename" | "dirname" | "realpath"
        | "readlink" | "cd" | "which" | "git" => Use::Names,
        "sed" if has("-i") || has("--in-place") => Use::Writes,
        "cat" | "head" | "tail" | "less" | "more" | "grep" | "egrep" | "fgrep" | "zgrep" | "rg"
        | "ag" | "ack" | "sed" | "awk" | "gawk" | "sort" | "uniq" | "wc" | "nl" | "od" | "xxd"
        | "hexdump" | "base64" | "base32" | "strings" | "diff" | "cmp" | "comm" | "cut" | "tr"
        | "paste" | "join" | "tac" | "rev" | "fold" | "fmt" | "file" | "jq" | "yq" | "bat"
        | "source" | "." | "md5sum" | "sha1sum" | "sha256sum" | "cksum" | "tar" | "zip"
        | "gzip" | "bzip2" | "xz" | "zstd" => Use::Reads,
        "tee" | "cp" | "mv" | "ln" | "install" | "dd" | "rm" | "rmdir" | "unlink" | "shred"
        | "truncate" | "touch" | "mkdir" | "chmod" | "chown" | "rsync" | "scp" => Use::Writes,
        _ => Use::Unknown,
    }
}

/// Subcommands of git that show what files held.
const GIT_CONTENTS: [&str; 16] = [
    "annotate",
    "archive",
    "blame",
    "bundle",
    "cat-file",
    "checkout",
    "diff",
    "fast-export",
    "format-patch",
    "grep",
    "log",
    "reflog",
    "restore",
    "show",
    "stash",
    "whatchanged",
];

/// What the files a command names say of it.
enum Reach {
    Clear,
    Refused(String),
    Unsure(String),
}

/// A command that only reads, as it runs.
struct Plan {
    reading: Reading,
    argv: Vec<String>,
    /// As it was written it would show what the rules refuse.
    narrowed: bool,
}

/// The files under a folder that rules refuse, or a folder of them.
enum Under {
    Files(Vec<PathBuf>),
    /// More than are worth naming, or a folder too large to look through.
    Untold,
}

/// How much of the folders one judgement looks through, and how many files
/// are named.
const WALK_ENTRIES: usize = 400_000;
const WALK_TIME: std::time::Duration = std::time::Duration::from_secs(3);
const WALK_NAMED: usize = 2_000;

/// The longest path that the system opens, and the longest name in one.
const PATH_MAX: usize = 4096;
const NAME_MAX: usize = 255;

/// How many files a git command is given by name.
const GIT_NAMED: usize = 400;

/// Of a search that goes through `/proc`.
const WHOLE_SYSTEM: &str = "It reads what the system tells of its processes too.";

/// A path as named, as the file system reaches it, and as it reaches the
/// name with its `..` folded (what is not there yet may be read either way).
type Places = [PathBuf; 3];

/// What is known of where a path leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Told,
    /// Not which file it opens ([`permission::goes_a_back_way`]).
    Back,
    /// A part of it cannot be read.
    Lost,
}

impl Standing {
    fn judge(&self, tool: &str, input: &Value) -> Judged {
        self.looked.set(0);
        self.until.set(Some(std::time::Instant::now() + WALK_TIME));
        match tool {
            "Bash" => self.bash(input),
            "Read" => self.path(input, false),
            "Edit" => self.path(input, true),
            "Grep" => self.by_tool("Grep", || self.search(input)),
            "Glob" => self.by_tool("Glob", || self.path(input, false)),
            "WebFetch" => self.fetch(input),
            _ => Judged::ask("Claude Code's rules for it are not known here."),
        }
    }

    /// Whether this judgement took as long as it may.
    fn late(&self) -> bool {
        self.until
            .get()
            .is_some_and(|until| std::time::Instant::now() > until)
    }

    /// The first of `rules` on a tool that finds or searches files.
    fn tool_rule<'a>(&self, rules: &'a [Rule], tool: &str) -> Option<&'a Rule> {
        rules.iter().find(|rule| {
            rule.tool == tool
                || (tool == "Glob" && rule.tool == "LS")
                || (rule.tool.contains('*') && wildcard(&rule.tool, tool))
        })
    }

    /// What `judge` says, once the rules on `tool` itself have spoken. What
    /// one says between brackets is not known here: it is asked about.
    fn by_tool(&self, tool: &str, judge: impl FnOnce() -> Judged) -> Judged {
        let denied = self.tool_rule(&self.rules.deny, tool);
        if let Some(rule) = denied.filter(|rule| rule.content.is_none()) {
            return Judged::deny(by_rule(rule));
        }
        let mut judged = judge();
        let asked = self.tool_rule(&self.rules.ask, tool).or(denied);
        if let Some(rule) = asked
            && judged.decision == Decision::Allow
        {
            let leaves_out = std::mem::take(&mut judged.leaves_out);
            judged = Judged::ask(asked_by(rule));
            judged.leaves_out = leaves_out;
        }
        judged
    }

    /// Whether the hooks may have their say on `tool`.
    fn hooked(&self, tool: &str) -> bool {
        let names: &[&str] = match tool {
            "Edit" => &EDITS,
            "Read" => &["Read", "Grep", "Glob", "LS"],
            "Bash" => &["Bash"],
            _ => &["WebFetch"],
        };
        self.hooks.iter().any(|matcher| {
            let matcher = matcher.trim();
            if matcher.is_empty() || matcher == "*" {
                return true;
            }
            let plain = |c: char| c.is_ascii_alphanumeric() || "_-|, ".contains(c);
            if matcher.chars().all(plain) {
                return matcher
                    .split(['|', ','])
                    .any(|name| names.contains(&name.trim()));
            }
            regex::Regex::new(matcher).map_or(true, |re| names.iter().any(|name| re.is_match(name)))
        })
    }

    /// What asks whatever the allow rules and the mode say.
    fn always_asks(&self, tool: &str) -> Option<Judged> {
        if let Some(why) = &self.unknown {
            return Some(Judged::ask(why.clone()));
        }
        self.hooked(tool).then(|| {
            Judged::ask("A hook of Claude Code decides about it, and only Claude Code can run it.")
        })
    }

    fn bypass(&self) -> bool {
        self.mode == "bypassPermissions"
    }

    /// The end of the order: no rule spoke of the call.
    fn by_mode(&self, reason: &str, rule: Option<String>) -> Judged {
        if self.mode == "dontAsk" {
            return Judged::deny("The conversation's mode refuses what no rule allows.");
        }
        Judged::ask(reason).with(rule)
    }

    // ---- files ----------------------------------------------------------

    /// Where `path` leads, when all of it is told.
    fn places(&self, path: &str, from: &Path) -> Option<Places> {
        let (places, way) = self.reached(path, from)?;
        (way == Way::Told).then_some(places)
    }

    /// What is known of where `path` leads, for the rules that refuse: where
    /// it is not told, the name stands for the place. None: there is no
    /// time to look, or it is too long to be opened.
    fn reached(&self, path: &str, from: &Path) -> Option<(Places, Way)> {
        // Before a `..` is folded: after a link it is not the folder above.
        let whole = from.join(path);
        let named = fold(&whole);
        if named.as_os_str().len() > PATH_MAX || self.late() {
            return None;
        }
        // One too long to be opened is reached by its folded name alone.
        let whole = match path.len() > PATH_MAX {
            true => &named,
            false => &whole,
        };
        let ways = [whole, &named].map(|way| way.to_string_lossy());
        let [real, folded] = ways.each_ref().map(|way| permission::resolve(way));
        let way = if ways.iter().any(|way| permission::goes_a_back_way(way)) {
            Way::Back
        } else if real.is_none() || folded.is_none() {
            Way::Lost
        } else {
            Way::Told
        };
        let is_long = |part: Component| part.as_os_str().len() > NAME_MAX;
        if way != Way::Told && named.components().any(is_long) {
            return None;
        }
        let or_named = |place: Option<PathBuf>| place.unwrap_or_else(|| named.clone());
        Some(([named.clone(), or_named(real), or_named(folded)], way))
    }

    fn inside(&self, places: &Places) -> bool {
        places[1..]
            .iter()
            .all(|place| self.dirs.iter().any(|dir| place.starts_with(dir)))
    }

    /// The first of `rules` for `tools` that matches the file.
    fn file_rule<'a>(
        &self,
        rules: &'a [Rule],
        tools: &[&str],
        places: &Places,
        allows: bool,
    ) -> Option<&'a Rule> {
        rules.iter().find(|rule| {
            let named = tools.contains(&rule.tool.as_str())
                || (!allows && rule.tool.contains('*') && wildcard(&rule.tool, tools[0]));
            if !named {
                return false;
            }
            let Some(content) = &rule.content else {
                return true;
            };
            if content == "*" {
                return !allows || self.inside(places);
            }
            // A path belongs to `Read` or `Edit`; the other names take none.
            if !matches!(rule.tool.as_str(), "Read" | "Edit") {
                return false;
            }
            let matches = |place: &PathBuf| self.pattern(content, &rule.anchor, place, allows);
            if allows {
                places.iter().all(matches)
            } else {
                places.iter().any(matches)
            }
        })
    }

    /// Whether the gitignore pattern `pattern` matches `path`. What this
    /// does not read of the syntax matches for a refusal, never for a yes, and
    /// so does a name that some disks take for the pattern's ([`unfussy`]).
    fn pattern(&self, pattern: &str, anchor: &Path, path: &Path, allows: bool) -> bool {
        if pattern.starts_with('!') || (allows && pattern.contains(['[', '\\', '{'])) {
            return false;
        }
        if let Some(rest) = pattern.strip_prefix("//") {
            return matches_from(Path::new("/"), rest, path, false, allows);
        }
        if let Some(rest) = pattern.strip_prefix("~/") {
            return self
                .home
                .as_deref()
                .is_some_and(|home| matches_from(home, rest, path, false, allows));
        }
        if let Some(rest) = pattern.strip_prefix('/') {
            return matches_from(anchor, rest, path, false, allows);
        }
        let dotted = pattern.strip_prefix("./");
        let rest = dotted.unwrap_or(pattern);
        let inner = rest.trim_end_matches('/');
        let one_folder = inner
            .strip_suffix("/**")
            .is_some_and(|dir| !dir.contains('/'));
        let anywhere = if allows {
            dotted.is_none() && !inner.contains('/')
        } else {
            !inner.contains('/') || one_folder
        };
        let from = |base: &Path| matches_from(base, rest, path, anywhere, allows);
        from(&self.cwd) || (!allows && self.dirs.iter().any(|dir| from(dir)))
    }

    fn protected(&self, places: &Places) -> bool {
        places.iter().any(|place| {
            let parts: Vec<String> = place
                .components()
                .filter_map(|c| match c {
                    Component::Normal(part) => Some(unfussy(&part.to_string_lossy()).into_owned()),
                    _ => None,
                })
                .collect();
            let Some((file, dirs)) = parts.split_last() else {
                return true;
            };
            PROTECTED_FILES.contains(&file.as_str())
                || parts.iter().any(|p| PROTECTED_DIRS.contains(&p.as_str()))
                || dirs.windows(2).any(|w| w[0] == ".config" && w[1] == "git")
        }) || self.runs_as_a_hook(places)
    }

    /// Whether git runs the file by itself: it is in the folder that
    /// `core.hooksPath` names, or that folder would be in it.
    fn runs_as_a_hook(&self, places: &Places) -> bool {
        let Some(hooks) = git::hooks_folder(&places[1], self.home.as_deref()) else {
            return false;
        };
        let real = permission::resolve(&hooks.to_string_lossy());
        let told = |path: &Path| PathBuf::from(&*unfussy(&path.to_string_lossy()));
        let hooks = [Some(fold(&hooks)), real].into_iter().flatten();
        let hooks: Vec<PathBuf> = hooks.map(|hooks| told(&hooks)).collect();
        places.iter().any(|place| {
            let place = told(place);
            let held = |hooks: &PathBuf| place.starts_with(hooks) || hooks.starts_with(&place);
            hooks.iter().any(held)
        })
    }

    fn path(&self, input: &Value, writes: bool) -> Judged {
        let Some(path) = input["file_path"].as_str().filter(|p| !p.trim().is_empty()) else {
            return Judged::ask("It names no file.");
        };
        self.file(path, &self.cwd.clone(), writes)
    }

    fn file(&self, path: &str, from: &Path, writes: bool) -> Judged {
        let tool = if writes { "Edit" } else { "Read" };
        const UNTOLD: &str = "Where its path leads cannot be told.";
        let Some((places, way)) = self.reached(path, from) else {
            return Judged::ask(UNTOLD);
        };
        // A rule against reading a file refuses writing it too.
        let refused = self
            .file_rule(&self.rules.deny, &["Read"], &places, false)
            .or_else(|| {
                writes
                    .then(|| self.file_rule(&self.rules.deny, &EDITS, &places, false))
                    .flatten()
            });
        if let Some(rule) = refused {
            return Judged::deny(by_rule(rule));
        }
        let inside = self.inside(&places);
        if !inside
            && (if writes {
                self.block_writes
            } else {
                self.block_reads
            })
        {
            return Judged::deny("Its settings refuse files outside its folders.");
        }
        if writes && self.mode == "plan" {
            return Judged::deny("The conversation is planning: it changes no file now.");
        }
        if way != Way::Told {
            return self.by_mode(UNTOLD, None);
        }
        let names: &[&str] = if writes { &EDITS } else { &["Read"] };
        if let Some(rule) = self.file_rule(&self.rules.ask, names, &places, false) {
            return Judged::ask(asked_by(rule));
        }
        if let Some(asks) = self.always_asks(tool) {
            return asks;
        }
        if writes && places[1].is_dir() {
            // All that it holds goes with it.
            let holds = self.refused_under(&places, &[&self.rules.deny, &self.rules.ask], true);
            let nothing = matches!(&holds, Under::Files(files) if files.is_empty());
            if !self.bypass() || !nothing || permission::holds_a_back_way(&places[1]) {
                return self.by_mode("It changes a whole folder.", None);
            }
        }
        if self.bypass() {
            return Judged::allow(!writes);
        }
        if places.iter().any(|place| place.starts_with("/net")) {
            return self.by_mode("It is on another computer.", None);
        }
        if writes && self.protected(&places) {
            return self.by_mode(
                "It changes a file that Claude Code protects from its own rules.",
                None,
            );
        }
        let edits_here = matches!(self.mode.as_str(), "acceptEdits" | "auto");
        if inside && (!writes || edits_here) {
            return Judged::allow(!writes);
        }
        if self
            .file_rule(&self.rules.allow, names, &places, true)
            .is_some()
        {
            return Judged::allow(!writes);
        }
        let rule = (places[0] == places[1] && places[0] == places[2])
            .then(|| exact_path(&places[0]))
            .flatten()
            .map(|path| format!("{tool}({path})"));
        self.by_mode(
            if writes {
                "No rule allows changing this file."
            } else {
                "It is outside the conversation's folders."
            },
            rule,
        )
    }

    /// Whether a rule refuses or asks about files: all its names, for a use
    /// that may write.
    fn file_names(writes: bool) -> &'static [&'static str] {
        if writes {
            &["Read", "Edit", "Write", "MultiEdit", "NotebookEdit"]
        } else {
            &["Read"]
        }
    }

    fn guards(&self, writes: bool) -> bool {
        let names = Self::file_names(writes);
        [&self.rules.deny, &self.rules.ask]
            .into_iter()
            .flatten()
            .any(|rule| names.contains(&rule.tool.as_str()) || rule.tool.contains('*'))
    }

    /// The files under the folder `places` that one of `rules` names.
    fn refused_under(&self, places: &Places, rules: &[&Vec<Rule>], writes: bool) -> Under {
        let names = Self::file_names(writes);
        let mut found = Vec::new();
        if !self.guards(writes) {
            return Under::Files(found);
        }
        // Each folder by its real path and by the name it was reached by.
        let mut folders = vec![(places[1].clone(), places[0].clone())];
        while let Some((real, named)) = folders.pop() {
            // A Mac's own disks, with every file by a second path.
            if real.starts_with("/System/Volumes") {
                return Under::Untold;
            }
            let entries = match std::fs::read_dir(&real) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Under::Untold,
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    return Under::Untold;
                };
                self.looked.set(self.looked.get() + 1);
                if self.looked.get() > WALK_ENTRIES || self.late() {
                    return Under::Untold;
                }
                let at = [real.join(entry.file_name()), named.join(entry.file_name())];
                let Ok(kind) = entry.file_type() else {
                    return Under::Untold;
                };
                let (places, way) = if kind.is_symlink() {
                    // Some programs follow it.
                    match self.reached(&at[0].to_string_lossy(), Path::new("/")) {
                        Some(reached) => reached,
                        None => return Under::Untold,
                    }
                } else {
                    ([at[1].clone(), at[0].clone(), at[0].clone()], Way::Told)
                };
                if rules
                    .iter()
                    .any(|rules| self.file_rule(rules, names, &places, false).is_some())
                {
                    if found.len() == WALK_NAMED {
                        return Under::Untold;
                    }
                    // No pattern says a name that is no text.
                    if at[0].to_str().is_none() {
                        return Under::Untold;
                    }
                    // Of a folder, all that it holds.
                    found.push(at[0].clone());
                } else if way != Way::Told {
                    return Under::Untold;
                } else if kind.is_dir() {
                    let [real, named] = at;
                    folders.push((real, named));
                }
            }
        }
        Under::Files(found)
    }

    /// `Grep`: a search shows what is in every file under its folder, but
    /// those it is told to leave out.
    fn search(&self, input: &Value) -> Judged {
        let path = input["file_path"].as_str().unwrap_or_default();
        // First: what cannot be told now cannot be told after it either.
        let folder = self.places(path, &self.cwd).filter(|p| p[1].is_dir());
        let mut judged = self.path(input, false);
        let Some(places) = folder.filter(|_| judged.decision != Decision::Deny) else {
            return judged;
        };
        match self.refused_under(&places, &[&self.rules.deny, &self.rules.ask], false) {
            Under::Files(files) => {
                if judged.decision == Decision::Allow && permission::holds_a_back_way(&places[1]) {
                    judged = self.by_mode(WHOLE_SYSTEM, None);
                }
                judged.leaves_out = files;
            }
            Under::Untold => {
                return Judged::deny(
                    "Which of its files the conversation may not read cannot be told: search a \
                     narrower folder.",
                );
            }
        }
        judged
    }

    // ---- the web --------------------------------------------------------

    fn fetch(&self, input: &Value) -> Judged {
        let url = input["url"].as_str().unwrap_or_default();
        // The parser of the worker that fetches it.
        let host = reqwest::Url::parse(url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .and_then(|url| Some(host_name(url.host_str()?)));
        let of = |rules: &[Rule]| -> Option<Rule> {
            rules
                .iter()
                .find(|rule| {
                    rule.tool == "WebFetch"
                        && match rule.content.as_deref() {
                            None => true,
                            Some(content) => content
                                .strip_prefix("domain:")
                                .zip(host.as_deref())
                                .is_some_and(|(domain, host)| domain_matches(domain, host)),
                        }
                })
                .cloned()
        };
        if let Some(rule) = of(&self.rules.deny) {
            return Judged::deny(by_rule(&rule));
        }
        if let Some(rule) = of(&self.rules.ask) {
            return Judged::ask(asked_by(&rule));
        }
        if let Some(asks) = self.always_asks("WebFetch") {
            return asks;
        }
        let Some(host) = &host else {
            return self.by_mode("Its address cannot be read.", None);
        };
        if self.bypass() || of(&self.rules.allow).is_some() {
            // It tells the site something, if only its address.
            return Judged::allow(false);
        }
        self.by_mode(
            "No rule allows this site.",
            Some(format!("WebFetch(domain:{host})")),
        )
    }

    // ---- commands -------------------------------------------------------

    fn bash(&self, input: &Value) -> Judged {
        let words: Option<Vec<String>> = input["argv"].as_array().and_then(|words| {
            words
                .iter()
                .map(|word| word.as_str().map(str::to_string))
                .collect()
        });
        let Some(argv) = words.filter(|words| words.first().is_some_and(|w| !w.is_empty())) else {
            return Judged::ask("It has no command.");
        };
        let words = argv::words(&argv);
        let folder = match input["cwd"].as_str() {
            Some(cwd) => self.places(cwd, &self.cwd).map(|[_, real, _]| real),
            None => Some(self.cwd_real().to_path_buf()),
        };
        // Its own words, and nothing they may hide.
        let long = argv::is_too_long(&argv);
        let plan = folder
            .as_deref()
            .filter(|_| !long)
            .and_then(|folder| self.plan(&words, folder));
        let mut judged = self.command(input, &words, long, folder.as_deref(), plan.as_ref());
        let runs = plan.filter(|plan| plan.narrowed || judged.reads);
        if judged.decision != Decision::Deny {
            judged.runs = runs.map(|plan| plan.argv).filter(|runs| *runs != argv);
        }
        judged
    }

    fn command(
        &self,
        input: &Value,
        words: &[Word],
        long: bool,
        folder: Option<&Path>,
        plan: Option<&Plan>,
    ) -> Judged {
        let (forms, whole) = if long {
            (vec![words.to_vec()], false)
        } else {
            argv::refused_as(words)
        };
        let line = argv::text(words);
        let refusal = |rules: &[Rule]| -> Option<Rule> {
            rules
                .iter()
                .filter(|rule| rule.tool == "Bash" || wildcard(&rule.tool, "Bash"))
                .find(|rule| match rule.content.as_deref() {
                    None => true,
                    Some(content) => {
                        // The forms have the program's name in small letters too.
                        let program = content.find([' ', ':']).unwrap_or(content.len());
                        let small = [&unfussy(&content[..program]), &content[program..]].concat();
                        let matches = |words: &Vec<Word>| {
                            command_matches(content, words) || command_matches(&small, words)
                        };
                        parameter(content, input) || content == line || forms.iter().any(matches)
                    }
                })
                .cloned()
        };
        if let Some(rule) = refusal(&self.rules.deny) {
            return Judged::deny(by_rule(&rule));
        }
        let reach = match plan {
            _ if long => Reach::Unsure("It is too long to tell what it does.".into()),
            // It shows nothing that they refuse, or runs without it.
            Some(_) => Reach::Clear,
            None => self.reach(words, &forms, folder),
        };
        let reach = match reach {
            Reach::Refused(why) => return Judged::deny(why),
            _ if folder.is_none() => Reach::Unsure("Where it runs cannot be told.".into()),
            reach => reach,
        };
        let known = folder.filter(|_| !goes_elsewhere(&forms));
        if forms
            .iter()
            .any(|words| self.removes_critical(words, known))
        {
            return Judged::ask("It removes a folder that Claude Code always asks about.");
        }
        if let Some(rule) = refusal(&self.rules.ask) {
            return Judged::ask(asked_by(&rule));
        }
        if let Some(asks) = self.always_asks("Bash") {
            return asks;
        }
        if let Reach::Unsure(why) = reach {
            return self.by_mode(&why, None);
        }
        if !whole {
            return self.by_mode("What it runs cannot be told from its text.", None);
        }

        let here = folder.filter(|folder| self.dirs.iter().any(|dir| folder.starts_with(dir)));
        let reads = here
            .zip(plan)
            .is_some_and(|(folder, plan)| self.only_reads(plan, folder));
        // There nothing stops one that never ends.
        let background = input["run_in_background"] == true;
        if reads && !background {
            return Judged::allow(true);
        }
        if self.bypass() && !self.block_reads {
            return Judged::allow(false);
        }
        if here.is_some() && self.command_allowed(words) {
            return Judged::allow(false);
        }
        let rule = here.and_then(|_| exact_command(words));
        let why = match reads {
            true => "It reads in the background, where it has no limit of time.",
            false => "No rule allows this command.",
        };
        self.by_mode(why, rule)
    }

    /// What the rules on files say of a command: of each file it names, of
    /// the files in each folder it names, and of what git kept of them. With
    /// no such rule, whether it is told which files it names.
    fn reach(&self, words: &[Word], forms: &[Vec<Word>], folder: Option<&Path>) -> Reach {
        let guarded = self.guards(true);
        // `find` alone names files; what it runs does more.
        let finds = argv::program(&words[0]) == "find" && !acts(words);
        let runs = argv::runs_another(words) && !finds;
        let used = if finds {
            Use::Names
        } else if runs {
            // What it runs is one of the forms: all count.
            let uses = forms[1..].iter().map(|form| use_of(form));
            uses.filter(|used| matches!(used, Use::Names | Use::Reads | Use::Writes))
                .max_by_key(|used| *used as u8)
                .unwrap_or(Use::Unknown)
        } else {
            use_of(words)
        };
        if used == Use::None {
            return Reach::Clear;
        }
        let expands = |word: &Word| word.text.contains(['$', '`', '*', '?', '[', '~']);
        let untold = words[1..].iter().any(expands) || goes_elsewhere(forms);
        let mut unsure = (guarded && runs && untold)
            .then(|| "Which files it reads cannot be told from its text.".to_string());

        let from = folder.unwrap_or(&self.cwd);
        let writes = matches!(used, Use::Writes | Use::Unknown);
        let names = Self::file_names(writes);
        let mut named_one = false;
        let mut folders = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let filter = jq_filter(words);
        for word in forms.iter().flatten() {
            if !seen.insert(word.text.as_str()) || filter == Some(word.text.as_str()) {
                continue;
            }
            if self.late() {
                break;
            }
            for (at, path) in paths_in(&word.text).into_iter().enumerate() {
                let path = self.expanded(&path);
                let Some((places, way)) = self.reached(&path, from) else {
                    continue;
                };
                if let Some(rule) = self.file_rule(&self.rules.deny, names, &places, false) {
                    if used == Use::Unknown {
                        unsure.get_or_insert(by_rule(rule));
                    } else {
                        return Reach::Refused(by_rule(rule));
                    }
                }
                if let Some(rule) = self.file_rule(&self.rules.ask, names, &places, false) {
                    unsure.get_or_insert(asked_by(rule));
                }
                if way == Way::Back {
                    unsure.get_or_insert("Which file it names cannot be told.".into());
                    named_one |= at == 0;
                }
                if way != Way::Told {
                    continue;
                }
                if at == 0 && places[1].exists() && word.text != words[0].text {
                    named_one = true;
                    if places[1].is_dir() {
                        folders.push(places);
                    }
                }
            }
        }
        if self.late() {
            unsure.get_or_insert("Which files it reads takes too long to tell.".into());
        }
        if !named_one && forms.iter().any(|form| searches_here(form)) {
            folders.extend(self.places(".", from));
        }
        if runs || used != Use::Names {
            let walks = forms.iter().any(|form| goes_through(form));
            for places in &folders {
                if walks && permission::holds_a_back_way(&places[1]) {
                    unsure.get_or_insert(WHOLE_SYSTEM.into());
                }
                for (rules, denies) in [(&self.rules.deny, true), (&self.rules.ask, false)] {
                    let why = match self.refused_under(places, &[rules], writes) {
                        Under::Files(files) => match files.first() {
                            None => continue,
                            Some(file) => format!(
                                "{} is in there, and the conversation may not read or change it \
                                 freely.",
                                clean(&file.to_string_lossy())
                            ),
                        },
                        Under::Untold => {
                            unsure.get_or_insert(
                                "Which files are in there cannot be told.".to_string(),
                            );
                            continue;
                        }
                    };
                    if denies && matches!(used, Use::Reads | Use::Writes) {
                        return Reach::Refused(why);
                    }
                    unsure.get_or_insert(why);
                }
            }
        }
        let keeps = |form: &Vec<Word>| {
            argv::program(&form[0]) == "git"
                && form
                    .get(1)
                    .is_some_and(|sub| GIT_CONTENTS.contains(&sub.text.as_str()))
        };
        if guarded && forms.iter().any(keeps) {
            unsure.get_or_insert("What it shows of older files cannot be told.".into());
        }
        unsure.map_or(Reach::Clear, Reach::Unsure)
    }

    /// `path`, `~` being the home folder.
    fn expanded(&self, path: &str) -> String {
        match (&self.home, path.strip_prefix('~')) {
            (Some(home), Some(rest)) if rest.is_empty() || rest.starts_with('/') => {
                format!("{}{rest}", home.to_string_lossy())
            }
            _ => path.to_string(),
        }
    }

    /// An `rm` or `rmdir` of the root, a folder right under it, the home
    /// folder, or a working directory, its parents or all it holds.
    fn removes_critical(&self, words: &[Word], folder: Option<&Path>) -> bool {
        matches!(argv::program(&words[0]), "rm" | "rmdir")
            && words[1..]
                .iter()
                .filter(|word| !word.text.starts_with('-'))
                .any(|word| self.critical(&word.text, folder))
    }

    fn critical(&self, text: &str, folder: Option<&Path>) -> bool {
        // What a shell makes of it is not known.
        if text.contains(['$', '`']) || (text.starts_with('~') && !text.starts_with("~/")) {
            return true;
        }
        let text = self.expanded(text);
        // `dir/*` takes all that `dir` holds.
        let (text, all) = match text.strip_suffix("/*") {
            Some("") => ("/".to_string(), true),
            Some(dir) => (dir.to_string(), true),
            None if text == "*" => (".".to_string(), true),
            None => (text, false),
        };
        // Relative to a folder that is not known, unless it is absolute.
        if folder.is_none() && !text.starts_with('/') {
            return true;
        }
        let Some(places) = self.places(&text, folder.unwrap_or(Path::new("/"))) else {
            return true;
        };
        places.iter().any(|place| {
            place.components().count() <= 2
                || self.home.as_deref().is_some_and(|home| home == place)
                || self.cwd.starts_with(place)
                || (all && self.dirs.iter().any(|dir| dir.starts_with(place)))
                || self.dirs.first().is_some_and(|dir| dir.starts_with(place))
        })
    }

    /// Whether every shell command is allowed.
    fn whole_shell(&self) -> bool {
        self.mode != "auto"
            && self
                .rules
                .allow
                .iter()
                .any(|rule| rule.tool == "Bash" && rule.content.is_none())
    }

    fn command_allowed(&self, words: &[Word]) -> bool {
        if self.whole_shell() {
            return true;
        }
        let line = argv::text(words);
        let forms = argv::allowed_as(words);
        let bash = |rule: &&Rule| rule.tool == "Bash";
        let mut contents = self
            .rules
            .allow
            .iter()
            .filter(bash)
            .filter_map(|rule| rule.content.as_deref());
        contents.any(|content| {
            if !content.contains('*') && content == line {
                return true;
            }
            if content.contains('*') && (self.mode == "auto" && runs_anything(content)) {
                return false;
            }
            forms.iter().any(|words| {
                command_matches(content, words)
                    && (!content.contains('*') || !hides_a_command(words))
            })
        })
    }

    // ---- commands that only read ----------------------------------------

    /// Where `path` is, unless the rules refuse or ask about it.
    fn spared(&self, path: &str, folder: &Path) -> Option<Places> {
        let places = self.places(path, folder)?;
        let refused = [&self.rules.deny, &self.rules.ask]
            .into_iter()
            .any(|rules| self.file_rule(rules, &["Read"], &places, false).is_some());
        (!refused).then_some(places)
    }

    /// The command, when it only reads, with the words that keep it from
    /// showing what the rules refuse or ask about. None: it is another, or
    /// it cannot be kept from that.
    fn plan(&self, words: &[Word], folder: &Path) -> Option<Plan> {
        let texts: Vec<&str> = words.iter().map(|word| word.text.as_str()).collect();
        // Behind `timeout 30` and the like.
        let inner = argv::allowed_as(words).last()?.len();
        let (before, command) = texts.split_at(texts.len() - inner);
        let mut reading = reads::reading(command)?;
        let narrowed;
        let command = if let Some(git) = reading.git.clone() {
            let (argv, shown, only_these) = self.git_plan(&git, folder)?;
            reading.names.extend(shown);
            for path in &reading.names {
                self.places(path, folder)?;
            }
            narrowed = only_these;
            argv
        } else {
            for path in reading.names.iter().chain(&reading.files) {
                self.spared(path, folder)?;
            }
            // Of two folders it compares what they hold, and of a folder and a
            // file the file of that name, whatever it is told to leave out.
            if command[0] == "diff" {
                let holds = |file: &String| {
                    self.places(file, folder)
                        .is_none_or(|places| places[1].is_dir())
                };
                (!reading.files.iter().any(holds)).then_some(())?;
                let folders = reading.trees.iter().filter(|tree| holds(tree)).count();
                (folders == 0 || folders == 2).then_some(())?;
            }
            if let Some(most) = cost::held_whole(command[0]) {
                let size = |file: &String| {
                    let place = self.places(file, folder)?;
                    Some(place[1].metadata().map_or(0, |held| held.len()))
                };
                let sizes: Option<Vec<u64>> = reading.files.iter().map(size).collect();
                (sizes?.iter().sum::<u64>() <= most).then_some(())?;
            }
            let mut left = BTreeSet::new();
            for tree in &reading.trees {
                let places = self.spared(tree, folder)?;
                if !places[1].is_dir() {
                    continue;
                }
                (!permission::holds_a_back_way(&places[1])).then_some(())?;
                let rules = [&self.rules.deny, &self.rules.ask];
                let Under::Files(files) = self.refused_under(&places, &rules, false) else {
                    return None;
                };
                for file in files {
                    let under = file.strip_prefix(&places[1]).ok()?.to_path_buf();
                    left.extend(left_out(reading.leaves_out, &under, file.is_dir())?);
                }
            }
            let head = std::mem::take(&mut reading.head);
            let tail = std::mem::take(&mut reading.tail);
            let whole = [head, left.into_iter().collect(), tail].concat();
            // As it was written it may show a file that this did not look at.
            narrowed = whole != command && self.guards(false);
            whole
        };
        let before: Vec<String> = before.iter().map(|word| word.to_string()).collect();
        Some(Plan {
            reading,
            argv: [before, command].concat(),
            narrowed,
        })
    }

    /// The git command `git` as it runs in `folder`; the paths it speaks of,
    /// for the conversation to be allowed to read; and whether it had to
    /// change to keep a file from being shown.
    fn git_plan(
        &self,
        git: &reads::Git,
        folder: &Path,
    ) -> Option<(Vec<String>, Vec<String>, bool)> {
        let repository = git::Repository::of(folder)?;
        repository.runs_nothing(&git.sub).then_some(())?;
        let sub = git.sub.as_str();
        if matches!(sub, "status" | "diff") && repository.holds_another() {
            return None;
        }
        let top = &repository.top;
        let in_top = |path: &str| top.join(path).to_string_lossy().into_owned();
        // Its addresses are in a file like any other.
        if sub == "remote" {
            self.spared(&in_top(".git/config"), folder)?;
        }

        // What it speaks of, as paths from the folder.
        let positive = git.paths.iter().any(|path| !matches!(path, Named::Out(_)));
        let mut shown: Vec<String> = Vec::new();
        if git.whole || (!positive && git.held.is_empty() && git.shows == Shows::Contents) {
            // A search with no path goes through the folder it runs in.
            shown.push(if sub == "grep" {
                ".".into()
            } else {
                in_top("")
            });
        }
        for path in &git.paths {
            match path {
                Named::Here(path) => shown.push(path.clone()),
                Named::Top(path) => shown.push(in_top(path)),
                Named::Out(_) => {}
                Named::Pattern(pattern) => {
                    (!pattern.contains("..")).then_some(())?;
                    let fixed = pattern.split(['*', '?', '[', '\\']).next()?;
                    let parent = fixed.rfind('/').map_or(".", |at| &fixed[..at.max(1)]);
                    shown.push(parent.to_string());
                }
            }
        }
        for path in &git.held {
            // As git reads it: from the folder only when it says so.
            let here = path.starts_with("./") || path.starts_with("../");
            let path = if here { path.clone() } else { in_top(path) };
            shown.push(path);
        }

        if sub == "blame" {
            let (Named::Here(path) | Named::Pattern(path)) = git.paths.first()? else {
                return None;
            };
            let place = self.spared(path, folder)?;
            place[1].is_file().then_some(())?;
            return Some((
                git.argv(&[], std::slice::from_ref(path)),
                vec![path.clone()],
                false,
            ));
        }
        let specs = |paths: &[Named]| paths.iter().map(Named::spec).collect::<Vec<_>>();
        if !self.guards(false) {
            return Some((git.argv(&git.words, &specs(&git.paths)), shown, false));
        }

        // Some files are not to be shown: what is, is named one by one.
        for path in &shown {
            self.spared(path, folder)?;
        }
        if !git.held.is_empty() {
            let file = |path: &String| {
                self.places(path, folder)
                    .is_some_and(|places| places[1].is_file())
            };
            (git.paths.is_empty() && shown.iter().all(file)).then_some(())?;
            return Some((git.argv(&git.words, &[]), shown, false));
        }
        if git.shows == Shows::Names && sub != "show" {
            for word in &git.words {
                self.spared(word, folder)?;
            }
            return Some((git.argv(&git.words, &specs(&git.paths)), shown, false));
        }
        let mut paths = git.paths.clone();
        let mut commits = Vec::new();
        for word in &git.words {
            if folder.join(word).symlink_metadata().is_ok() {
                self.spared(word, folder)?;
                shown.push(word.clone());
                paths.push(Named::Here(word.clone()));
            } else {
                // What a file held is shown by its id as well.
                commits.push(git::as_commits(word)?);
            }
        }
        if git.shows == Shows::Names {
            return Some((git.argv(&commits, &specs(&paths)), shown, true));
        }
        if sub == "grep" {
            commits.is_empty().then_some(())?;
            let list = ["ls-files", "-z", "--"].map(String::from);
            let named = git::lists(folder, &[&list[..], &specs(&paths)].concat())?;
            let refused = |path: &&String| self.spared(path, folder).is_none();
            let left: Vec<Named> = named
                .iter()
                .filter(refused)
                .map(|path| Named::Out(path.clone()))
                .collect();
            (left.len() <= GIT_NAMED).then_some(())?;
            if !paths.iter().any(|path| !matches!(path, Named::Out(_))) {
                paths.insert(0, Named::Here(".".into()));
            }
            let narrowed = !left.is_empty();
            paths.extend(left);
            return Some((git.argv(&[], &specs(&paths)), shown, narrowed));
        }

        let selects = |option: &&String| {
            [
                "--cached",
                "--staged",
                "--first-parent",
                "--all",
                "--branches",
                "--remotes",
                "--tags",
            ]
            .contains(&option.as_str())
                || ["--diff-filter=", "--since=", "--until="]
                    .iter()
                    .any(|start| option.starts_with(start))
        };
        let mut list: Vec<String> = vec![sub.into()];
        list.extend(git.options.iter().filter(selects).cloned());
        // By both its names: a refused file would be shown as another's old self.
        list.extend(["--name-only", "-z", "--no-renames"].map(String::from));
        if sub != "diff" {
            list.push("--format=".into());
        }
        list.extend(git::forced(sub).iter().map(|option| option.to_string()));
        list.extend(commits.iter().cloned());
        list.push("--".into());
        list.extend(specs(&paths));
        if sub == "log" {
            // Of the whole past only files that are named.
            let literal = |path: &Named| matches!(path, Named::Here(_) | Named::Top(_));
            (!paths.is_empty() && paths.iter().all(literal)).then_some(())?;
        }
        let changed: BTreeSet<String> = git::lists(folder, &list)?.into_iter().collect();
        let (mut kept, mut refused) = (Vec::new(), Vec::new());
        for path in changed {
            match self.spared(&in_top(&path), folder) {
                Some(_) => kept.push(path),
                None => refused.push(path),
            }
        }
        if sub == "log" {
            refused.is_empty().then_some(())?;
            return Some((git.argv(&commits, &specs(&paths)), shown, true));
        }
        // A folder with the name that a file had would be shown whole.
        let holds = |path: &String| {
            let folder = format!("{path}/");
            refused.iter().any(|refused| refused.starts_with(&folder))
        };
        (kept.len() <= GIT_NAMED && !kept.iter().any(holds)).then_some(())?;
        if kept.is_empty() {
            // Git keeps no such path: nothing is shown.
            kept.push(".git".into());
        }
        let kept: Vec<Named> = kept.into_iter().map(Named::Top).collect();
        Some((git.argv(&commits, &specs(&kept)), shown, true))
    }

    /// Whether the conversation reads all that `plan` shows without asking.
    fn only_reads(&self, plan: &Plan, folder: &Path) -> bool {
        let reading = &plan.reading;
        let reads = |path: &String| self.file(path, folder, false).decision == Decision::Allow;
        let tool = match reading.kind {
            Kind::Search => Some("Grep"),
            Kind::List => Some("Glob"),
            Kind::Other => None,
        };
        let ruled = tool.is_some_and(|tool| {
            [&self.rules.deny, &self.rules.ask]
                .iter()
                .any(|rules| self.tool_rule(rules, tool).is_some())
        });
        let contents = |git: &reads::Git| git.shows == Shows::Contents;
        !ruled
            // A hook on what is read may refuse a file.
            && !(reading.git.as_ref().is_some_and(contents) && self.hooked("Read"))
            && [&reading.names, &reading.files, &reading.trees]
                .into_iter()
                .flatten()
                .all(reads)
    }

    fn cwd_real(&self) -> &Path {
        self.dirs.first().map_or(&self.cwd, |dir| dir)
    }
}

/// The words that tell a search to leave out `under`, a file or a folder
/// under one it goes through. None: it takes no such words, or the name
/// cannot be said.
fn left_out(how: LeavesOut, under: &Path, folder: bool) -> Option<Vec<String>> {
    // What may mean something else in a pattern stands for any character. That
    // is one byte for `rg`, and for the others under `LC_ALL=C`: of a
    // character that takes more, for any number of them.
    let said = |text: &str| -> String {
        let plain = |c: char| c.is_alphanumeric() || "/._-+=@%~".contains(c);
        text.chars()
            .map(|c| match c {
                c if plain(c) => c,
                c if c.is_ascii() => '?',
                _ => '*',
            })
            .collect()
    };
    let name = said(under.file_name()?.to_str()?);
    Some(vec![match how {
        LeavesOut::Nothing => return None,
        LeavesOut::Grep if folder => format!("--exclude-dir={name}"),
        LeavesOut::Grep | LeavesOut::Diff => format!("--exclude={name}"),
        // The last of these counts, and they come after `--glob`.
        LeavesOut::Ripgrep => format!("--iglob=!**/{}", said(under.to_str()?)),
    }])
}

/// The filter of a `jq`, which is no file (`.env` would name one, too).
fn jq_filter(words: &[Word]) -> Option<&str> {
    let (program, args) = words.split_first()?;
    let from_file = |word: &Word| {
        let short = word.text.starts_with('-') && !word.text.starts_with("--");
        word.text.starts_with("--from-file") || (short && word.text.contains('f'))
    };
    (argv::program(program) == "jq" && !args.iter().any(from_file)).then_some(())?;
    let filter = args.iter().find(|word| !word.text.starts_with('-'))?;
    let once = args.iter().filter(|word| word.text == filter.text).count() == 1;
    (once && cost::is_simple_filter(&filter.text)).then_some(filter.text.as_str())
}

/// Options of `find` that do something with what it finds.
const FIND_ACTS: [&str; 7] = [
    "-exec", "-ok", "-delete", "-rm", "-fprint", "-fls", "-files0",
];

fn acts(words: &[Word]) -> bool {
    words[1..]
        .iter()
        .any(|word| FIND_ACTS.iter().any(|act| word.text.starts_with(act)))
}

/// Programs that a wildcard rule never allows: they run what they are given,
/// or write with an option of theirs (Claude Code asks about these too).
fn hides_a_command(words: &[Word]) -> bool {
    match argv::program(&words[0]) {
        "watch" | "setsid" | "ionice" | "flock" => true,
        "find" => acts(words),
        _ => false,
    }
}

/// Whether what a command runs may run in another folder than its own.
fn goes_elsewhere(forms: &[Vec<Word>]) -> bool {
    forms.iter().any(|words| {
        let option = |starts: &[&str]| {
            words[1..]
                .iter()
                .any(|word| starts.iter().any(|start| word.text.starts_with(start)))
        };
        match argv::program(&words[0]) {
            "cd" | "pushd" | "popd" | "chroot" => true,
            "env" => option(&["-C", "--chdir", "-S", "--split"]),
            "sudo" | "doas" => option(&["-D", "--chdir", "-R", "--chroot", "-i", "--login"]),
            "find" => option(&["-execdir", "-okdir"]),
            _ => false,
        }
    })
}

/// Whether a search with no folder in its words goes through the one it runs
/// in.
fn searches_here(words: &[Word]) -> bool {
    match argv::program(&words[0]) {
        "rg" | "ag" | "ack" => true,
        "grep" | "egrep" | "fgrep" | "zgrep" => words[1..].iter().any(|word| {
            match (word.text.strip_prefix("--"), word.text.strip_prefix('-')) {
                (Some(name), _) => name.starts_with("rec") || name.starts_with("deref"),
                (None, Some(letters)) => letters.contains(['r', 'R']),
                _ => false,
            }
        }),
        _ => false,
    }
}

/// Whether a program reads all that the folders it names hold.
fn goes_through(words: &[Word]) -> bool {
    const PROGRAMS: [&str; 6] = ["cp", "diff", "rsync", "scp", "tar", "zip"];
    searches_here(words) || PROGRAMS.contains(&argv::program(&words[0]))
}

/// What may be a path in a word of a command: the word, an option's value
/// (`--file=x`, `-fx`), and what follows a `:` or a `@` (`HEAD:x`, `-d @x`).
fn paths_in(word: &str) -> Vec<String> {
    let mut out = vec![word.to_string()];
    if word.starts_with('-') && !word.starts_with("--") {
        // Any of the first letters may be the option with the value.
        out.extend(
            word.char_indices()
                .skip(2)
                .take(8)
                .map(|(at, _)| word[at..].to_string()),
        );
    }
    for (at, _) in word.match_indices(['=', ':', '@']).take(8) {
        out.push(word[at + 1..].to_string());
    }
    out.retain(|path| !path.is_empty());
    out
}

/// Whether a wildcard rule allows a program that runs anything: the auto
/// mode drops these.
fn runs_anything(content: &str) -> bool {
    const RUNNERS: [&str; 26] = [
        "python", "python3", "node", "deno", "bun", "bunx", "ruby", "perl", "php", "lua", "bash",
        "sh", "zsh", "fish", "npx", "tsx", "npm", "pnpm", "yarn", "uv", "make", "ssh", "eval",
        "sudo", "env", "xargs",
    ];
    let fixed = content.split('*').next().unwrap_or_default();
    let program = fixed.split([' ', ':']).next().unwrap_or_default();
    program.is_empty()
        || program.contains(['/', '$'])
        || fixed == program && !content.starts_with(&format!("{program} "))
        || RUNNERS.contains(&program)
        || [
            "timeout", "time", "nice", "nohup", "stdbuf", "command", "builtin",
        ]
        .contains(&program)
}

/// Whether a rule's content names the command.
fn command_matches(content: &str, words: &[Word]) -> bool {
    let text = argv::text(words);
    let pattern = match content.strip_suffix(":*") {
        Some(prefix) => format!("{prefix} *"),
        None => content.to_string(),
    };
    if !pattern.contains('*') {
        return pattern == text;
    }
    // `ls *` is `ls` too, when that is its only wildcard.
    if let Some(bare) = pattern.strip_suffix(" *")
        && !bare.contains('*')
        && bare == text
    {
        return true;
    }
    wildcard(&pattern, &text)
}

/// `Bash(run_in_background:true)`: a rule on an input of the call.
fn parameter(content: &str, input: &Value) -> bool {
    let Some((name, wanted)) = content.split_once(':') else {
        return false;
    };
    let value = match &input[name.trim()] {
        Value::String(text) => text.clone(),
        Value::Bool(yes) => yes.to_string(),
        Value::Number(number) => number.to_string(),
        _ => return false,
    };
    wildcard(wanted.trim(), &value)
}

/// Whether `text` is `pattern`, a `*` being any text.
fn wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// `name` as a disk that ignores case tells it from others, which is how a
/// Mac's comes: `.ENV` is `.env` there, and an accent the same in both ways
/// of writing it. Only what refuses compares names so; on another disk it
/// refuses a little more.
fn unfussy(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        return match name.bytes().any(|c| c.is_ascii_uppercase()) {
            true => name.to_ascii_lowercase().into(),
            false => name.into(),
        };
    }
    // By their capitals: to such a disk `ß` is `SS`, and `ſ` an `S`. And from
    // the small letters: `ẞ` is its own capital.
    let small = name.nfc().flat_map(char::to_lowercase);
    let capitals = small.flat_map(char::to_uppercase);
    capitals.flat_map(char::to_lowercase).nfc().collect()
}

/// Whether the gitignore `pattern` under `base` matches `path`, or a folder
/// it is in. `anywhere`: at any depth under it. `exactly`: by the very name,
/// and not as [`unfussy`] has it.
fn matches_from(base: &Path, pattern: &str, path: &Path, anywhere: bool, exactly: bool) -> bool {
    let Ok(under) = path.strip_prefix(base) else {
        return false;
    };
    let under = under.components();
    let parts: Vec<String> = under
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let matches = |pattern: &str, parts: &[String]| {
        let mut wanted: Vec<&str> = pattern
            .trim_matches('/')
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        if wanted.is_empty() {
            return true;
        }
        if anywhere {
            wanted.insert(0, "**");
        }
        segments(&wanted, parts)
    };
    if matches(pattern, &parts) {
        return true;
    }
    !exactly && {
        let parts: Vec<String> = parts.iter().map(|p| unfussy(p).into_owned()).collect();
        matches(&unfussy(pattern), &parts)
    }
}

fn segments(wanted: &[&str], parts: &[String]) -> bool {
    match (wanted.split_first(), parts.split_first()) {
        // The pattern ended: this is the path, or a folder it is in.
        (None, _) => true,
        (Some((&"**", rest)), _) => {
            rest.is_empty() || (0..=parts.len()).any(|at| segments(rest, &parts[at..]))
        }
        (Some(_), None) => false,
        (Some((pattern, rest)), Some((part, more))) => {
            segment(pattern, part) && segments(rest, more)
        }
    }
}

/// One path part: `*` any text, `?` one character. A class or an escape,
/// which only a refusal gets here with, is any text.
fn segment(pattern: &str, part: &str) -> bool {
    let pattern: String = match pattern.find(['[', '\\']) {
        Some(at) => format!("{}*", &pattern[..at]),
        None => pattern.to_string(),
    };
    fn go(pattern: &[char], part: &[char]) -> bool {
        match (pattern.split_first(), part.split_first()) {
            (None, None) => true,
            (Some(('*', rest)), _) => (0..=part.len()).any(|at| go(rest, &part[at..])),
            (Some(('?', rest)), Some((_, more))) => go(rest, more),
            (Some((a, rest)), Some((b, more))) => a == b && go(rest, more),
            _ => false,
        }
    }
    let (pattern, part): (Vec<char>, Vec<char>) =
        (pattern.chars().collect(), part.chars().collect());
    go(&pattern, &part)
}

/// `path` with its `.` and `..` folded.
fn fold(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

fn host_name(host: &str) -> String {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => host,
    };
    name.trim_end_matches('.').to_lowercase()
}

fn domain_matches(domain: &str, host: &str) -> bool {
    let domain = domain.trim().trim_end_matches('.').to_lowercase();
    if domain == "*" {
        return true;
    }
    if let Some(parent) = domain.strip_prefix("*.")
        && !parent.contains('*')
    {
        return host
            .strip_suffix(parent)
            .is_some_and(|sub| sub.len() > 1 && sub.ends_with('.'));
    }
    let (domain, host): (Vec<&str>, Vec<&str>) =
        (domain.split('.').collect(), host.split('.').collect());
    domain.len() == host.len() && domain.iter().zip(host).all(|(d, h)| wildcard(d, h))
}

/// `path` as an absolute rule for that file alone, unless a character of it
/// means something else in a pattern.
fn exact_path(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    (!path.contains(['*', '?', '[', ']', '!', '\\', '(', ')', '{', '}', '#', '\n'])
        && path.trim() == path)
        .then(|| format!("/{path}"))
}

/// The rule for this command alone.
fn exact_command(words: &[Word]) -> Option<String> {
    let text = argv::text(words);
    (!text.contains(['*', '\n'])).then(|| format!("Bash({text})"))
}

fn by_rule(rule: &Rule) -> String {
    format!("Denied by the conversation's rule {}.", clean(&rule.text))
}

fn asked_by(rule: &Rule) -> String {
    format!("The conversation's rule {} asks.", clean(&rule.text))
}

fn clean(text: &str) -> String {
    crate::cli::labels::sanitize(text, false)
}

// ---- what the conversation runs under -----------------------------------

/// The mode of a transcript's last prompt, read as it grows.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    path: PathBuf,
    offset: u64,
    mode: Option<String>,
}

impl Seen {
    /// Reads what `path` has since the last time; all of it when it is
    /// another file or a shorter one.
    fn follow(&mut self, path: &Path) -> std::io::Result<Option<String>> {
        use std::io::{BufRead, Seek, SeekFrom};
        let mut file = std::fs::File::open(path)?;
        if self.path != path || file.metadata()?.len() < self.offset {
            *self = Self {
                path: path.to_path_buf(),
                ..Self::default()
            };
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = std::io::BufReader::new(file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            // A line still being written is read when it is whole.
            if read == 0 || line.last() != Some(&b'\n') {
                return Ok(self.mode.clone());
            }
            self.offset += read as u64;
            if let Some(mode) = crate::cli::skip::permission_mode_in(&line) {
                self.mode = Some(mode);
            }
        }
    }
}

/// How much a mode lets run without asking.
fn freedom(mode: &str) -> u8 {
    match mode {
        "dontAsk" => 0,
        "plan" => 1,
        "acceptEdits" => 3,
        "auto" => 4,
        "bypassPermissions" => 5,
        _ => 2,
    }
}

/// The settings files of a conversation in `cwd`.
struct Sources {
    /// `(file, where its /path starts, whether its allow rules count)`.
    files: Vec<(PathBuf, PathBuf, bool)>,
    /// The organization's.
    managed: Vec<PathBuf>,
}

/// The folders whose `.claude/settings.local.json` may be a conversation's:
/// `cwd`, the root of its repository and, in a worktree, the main
/// checkout's. Claude Code reads the last.
pub(crate) fn local_folders(cwd: &Path) -> Vec<PathBuf> {
    let mut out = vec![cwd.to_path_buf()];
    let Some(root) = cwd.ancestors().find(|dir| dir.join(".git").exists()) else {
        return out;
    };
    let mut add = |dir: PathBuf| {
        if !out.contains(&dir) {
            out.push(dir);
        }
    };
    add(root.to_path_buf());
    // A worktree's `.git` is a file: `gitdir: <main>/.git/worktrees/<name>`,
    // from the worktree's root when it is relative (`worktree.useRelativePaths`).
    // A stream start also looks here. Never wait for a writer on a pipe.
    use std::os::unix::fs::OpenOptionsExt;
    if let Ok(file) = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(root.join(".git"))
        && file.metadata().is_ok_and(|meta| meta.is_file())
        && let Ok(text) = std::io::read_to_string(file)
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:").map(str::trim)
        && let Some(main) = root
            .join(gitdir)
            .ancestors()
            .find(|dir| dir.file_name().is_some_and(|name| name == ".git"))
            .and_then(Path::parent)
    {
        let whole = Path::new(gitdir).is_relative().then(|| main.canonicalize());
        add(whole
            .and_then(Result::ok)
            .unwrap_or_else(|| main.to_path_buf()));
    }
    out
}

/// A settings file: nothing when there is none, an error when it is there
/// and cannot be read.
fn settings(path: &Path) -> Result<Value, String> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map_err(|_| format!("{} cannot be read.", path.to_string_lossy())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Value::Null),
        Err(_) => Err(format!("{} cannot be read.", path.to_string_lossy())),
    }
}

/// Flags of `harness.claude_args` that change what is allowed in ways not
/// read here.
const UNREAD_FLAGS: [&str; 9] = [
    "--allowedTools",
    "--allowed-tools",
    "--disallowedTools",
    "--disallowed-tools",
    "--tools",
    "--settings",
    "--setting-sources",
    "--restricted",
    "--plugin-dir",
];

impl Standing {
    /// The rules, the hooks and the locks of `sources`, over a conversation
    /// in `cwd` with the folders `added` to it.
    fn read(sources: &Sources, cwd: &Path, added: &[String], home: Option<PathBuf>) -> Self {
        let mut out = Self {
            cwd: cwd.to_path_buf(),
            home,
            ..Self::default()
        };
        let at_home = out.home.clone();
        let resolved = |dir: &str| {
            let dir = if dir.starts_with('/') {
                PathBuf::from(dir)
            } else if let Some(rest) = dir.strip_prefix("~/") {
                at_home.as_ref()?.join(rest)
            } else {
                cwd.join(dir)
            };
            permission::resolve(&dir.to_string_lossy())
        };
        let mut dirs: Vec<PathBuf> = resolved(&cwd.to_string_lossy()).into_iter().collect();
        dirs.extend(added.iter().filter_map(|dir| resolved(dir)));
        let mut unknown = None;
        let mut only_managed = false;
        let mut take = |out: &mut Self, file: &Path, anchor: &Path, grants: bool| {
            let settings = match settings(file) {
                Ok(settings) => settings,
                Err(error) => {
                    unknown.get_or_insert(error);
                    return Value::Null;
                }
            };
            for (behavior, _, text) in crate::cli::rules::settings_rules(&settings) {
                let Some(rule) = Rule::parse(&text, anchor) else {
                    continue;
                };
                match behavior.as_str() {
                    "deny" => out.rules.deny.push(rule),
                    "ask" => out.rules.ask.push(rule),
                    _ if grants => out.rules.allow.push(rule),
                    _ => {}
                }
            }
            let permissions = &settings["permissions"];
            out.block_reads |= permissions["blockReadsOutsideWorkingDirectories"] == true;
            out.block_writes |= permissions["blockWritesOutsideWorkingDirectories"] == true;
            for event in ["PreToolUse", "PermissionRequest"] {
                for group in settings["hooks"][event].as_array().into_iter().flatten() {
                    let matcher = group["matcher"].as_str().unwrap_or_default();
                    out.hooks.push(matcher.to_string());
                }
            }
            settings
        };
        for file in &sources.managed {
            let managed = take(&mut out, file, cwd, true);
            only_managed |= managed["allowManagedPermissionRulesOnly"] == true;
        }
        let managed_allow = out.rules.allow.len();
        for (file, anchor, grants) in &sources.files {
            let settings = take(&mut out, file, anchor, *grants);
            if *grants {
                let more = settings["permissions"]["additionalDirectories"].as_array();
                let more = more.into_iter().flatten().filter_map(Value::as_str);
                dirs.extend(more.filter_map(&resolved));
            }
        }
        if only_managed {
            out.rules.allow.truncate(managed_allow);
        }
        out.unknown = unknown;
        out.dirs = dirs;
        out
    }
}

impl Worker {
    /// What the conversation `owner` runs under now.
    fn standing(&self, owner: &str) -> Standing {
        let (cwd, folder, delegated, launch) = self
            .with(owner, |s| {
                (
                    s.cwd.clone(),
                    s.config_dir.clone(),
                    s.delegated,
                    s.launch.clone(),
                )
            })
            .unwrap_or_default();
        let config = self.config.on(folder.as_deref());
        let cwd = PathBuf::from(cwd);
        // Claude Code takes a project's own yeses once the person trusted
        // the folder, which it asks before it starts there.
        let trusted = launch.is_some();
        let locals = local_folders(&cwd);
        let mut files = vec![
            (
                config.config_dir.join("settings.json"),
                config.config_dir.clone(),
                true,
            ),
            (cwd.join(".claude/settings.json"), cwd.clone(), trusted),
        ];
        for (at, dir) in locals.iter().enumerate() {
            files.push((
                dir.join(".claude/settings.local.json"),
                cwd.clone(),
                trusted && at + 1 == locals.len(),
            ));
        }
        let mut managed = crate::cli::skip::managed_files();
        managed.push(config.config_dir.join("remote-settings.json"));
        let sources = Sources { files, managed };
        let mut standing = Standing::read(
            &sources,
            &cwd,
            &self.added_dirs(owner),
            crate::cli::config::home_dir(),
        );
        standing
            .hooks
            .extend(plugin_hooks(&config.config_dir, &sources));
        for rule in self.conversation_rules(owner) {
            if let Some(rule) = Rule::parse(&rule, &cwd) {
                standing.rules.allow.push(rule);
            }
        }
        if let Some(flag) = self
            .config
            .claude_args
            .iter()
            .find(|arg| UNREAD_FLAGS.iter().any(|flag| arg.starts_with(flag)))
        {
            standing.unknown = Some(format!("Claude Code runs with {flag} here."));
        }

        let shown = if crate::cli::skip::runs_skipping(launch.as_ref(), delegated) {
            "bypassPermissions".to_string()
        } else {
            self.mode_of(owner)
        };
        let shown = crate::cli::delegated::shown_mode(delegated, shown);
        // The mode may have been changed in the terminal since: the stricter
        // of the two counts.
        let mut mode = shown;
        if let Some(path) = self.jsonl_path(owner) {
            let mut seen = self.modes_seen.lock().unwrap_or_else(|p| p.into_inner());
            match seen.entry(owner.to_string()).or_default().follow(&path) {
                Ok(Some(last)) if freedom(&last) < freedom(&mode) => mode = last,
                Ok(_) => {}
                Err(_) => {
                    standing.unknown = Some("The mode it runs in cannot be read.".into());
                }
            }
        }
        let locked = sources
            .managed
            .iter()
            .chain(sources.files.iter().map(|(file, _, _)| file))
            .filter_map(|file| settings(file).ok())
            .any(|s| s["permissions"]["disableBypassPermissionsMode"] == "disable");
        if locked && mode == "bypassPermissions" {
            mode = "default".into();
        }
        standing.mode = mode;
        standing
    }

    /// `claude-code::permissions::check`.
    pub fn permissions_check(
        &self,
        request: &crate::cli::surface::PermissionsCheckRequest,
    ) -> Result<Value, Error> {
        let owner = self
            .rules_owner(&request.session_id)
            .ok_or_else(|| crate::cli::rules::unknown_conversation(&request.session_id))?;
        let mut standing = self.standing(&owner);
        let cwd = standing.cwd.clone();
        let asked = request.allow.iter();
        standing
            .rules
            .allow
            .extend(asked.filter_map(|text| Rule::parse(text, &cwd)));
        let judged = standing.judge(&request.tool, &request.input);
        let mut input = request.input.clone();
        if let Some(runs) = &judged.runs {
            input["argv"] = json!(runs);
        }
        let mut out = json!({
            "decision": match judged.decision {
                Decision::Allow => "allow",
                Decision::Deny => "deny",
                Decision::Ask => "ask",
            },
            "reads": judged.reads,
        });
        if let Some(reason) = judged.reason {
            out["reason"] = json!(reason);
        }
        if !judged.leaves_out.is_empty() {
            // A folder ends in a slash: all that it holds.
            let said = |path: &PathBuf| match path.is_dir() {
                true => format!("{}/", path.to_string_lossy()),
                false => path.to_string_lossy().into_owned(),
            };
            out["leaves_out"] = json!(judged.leaves_out.iter().map(said).collect::<Vec<_>>());
        }
        if let Some(runs) = judged.runs {
            out["runs"] = json!(runs);
        }
        if judged.decision == Decision::Ask {
            let event = event_of(&request.tool, &input);
            let call = Request::from_event(&event, crate::cli::util::now_ms());
            out["card"] = permission::object(&call, &self.place(&owner));
            if let Some(rule) = judged.rule {
                out["rule"] = json!(rule);
            }
        }
        Ok(out)
    }
}

/// The call as Claude Code's own event would name it, for its card. A
/// command is written from the words that run.
fn event_of(tool: &str, input: &Value) -> Value {
    let mut input = input.clone();
    if let Some(fields) = input.as_object_mut() {
        let argv: Vec<String> = fields
            .remove("argv")
            .and_then(|argv| serde_json::from_value(argv).ok())
            .unwrap_or_default();
        if tool == "Bash" {
            fields.insert("command".into(), json!(argv::text(&argv::words(&argv))));
        }
        if matches!(tool, "Grep" | "Glob")
            && let Some(path) = fields.remove("file_path")
        {
            fields.insert("path".into(), path);
        }
    }
    json!({ "tool_name": tool, "tool_input": input })
}

/// The matchers of the enabled plugins' hooks.
fn plugin_hooks(config_dir: &Path, sources: &Sources) -> Vec<String> {
    let mut on: HashMap<String, bool> = HashMap::new();
    for (file, _, _) in &sources.files {
        let settings = settings(file).unwrap_or_default();
        for (name, enabled) in settings["enabledPlugins"].as_object().into_iter().flatten() {
            *on.entry(name.clone()).or_default() |= enabled != false;
        }
    }
    let mut out = Vec::new();
    for (name, _) in on.into_iter().filter(|(_, on)| *on) {
        let Some((plugin, market)) = name.split_once('@') else {
            continue;
        };
        let folder = config_dir.join("plugins/cache").join(market).join(plugin);
        for version in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            for file in ["hooks/hooks.json", ".claude-plugin/plugin.json"] {
                let hooks = settings(&version.path().join(file)).unwrap_or_default();
                for event in ["PreToolUse", "PermissionRequest"] {
                    for group in hooks["hooks"][event].as_array().into_iter().flatten() {
                        out.push(group["matcher"].as_str().unwrap_or_default().to_string());
                    }
                }
            }
        }
    }
    out
}

/// [`Worker::permissions_check`], once the worker knows its conversations.
pub(crate) async fn answer(
    worker: Arc<Worker>,
    request: crate::cli::surface::PermissionsCheckRequest,
) -> Result<Value, Error> {
    worker.wait_resumed().await;
    if let Some(owner) = worker.rules_owner(&request.session_id) {
        worker.settle_skip_seen(&owner).await;
    }
    // It reads files, a transcript among them.
    tokio::task::spawn_blocking(move || worker.permissions_check(&request))
        .await
        .map_err(|error| Error::Handler(format!("The check stopped: {error}")))?
}

#[cfg(test)]
mod tests;
