//! `claude-code::permissions::check`: what a conversation may do now, asked
//! about one call before anything makes it (chat-harnesses H38).
//!
//! The side chat of a conversation is an iii session: its calls never reach
//! Claude Code, which judges the conversation's own. This says of a call
//! what Claude Code would, in its order: the deny rules, the ask rules, the
//! allow rules, the mode. It answers `allow` only for what the rules, the
//! mode and the call's text prove; whatever it cannot tell (a hook's answer,
//! the auto mode's classifier, a settings file it cannot read, a line it
//! cannot take apart) is `ask`. `rules::covers` reads the same rules loosely,
//! to ask once too often: it must never allow.

mod shell;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::cli::permission::{self, Request};
use crate::cli::worker::Worker;
use shell::{Command, Join, Word};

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
}

impl Judged {
    fn allow(reads: bool) -> Self {
        Self {
            decision: Decision::Allow,
            reason: None,
            reads,
            rule: None,
        }
    }

    fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Deny,
            reason: Some(reason.into()),
            reads: false,
            rule: None,
        }
    }

    fn ask(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Ask,
            reason: Some(reason.into()),
            reads: false,
            rule: None,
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
}

const EDITS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

const PROTECTED_DIRS: [&str; 10] = [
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

/// Programs that read or change the files they are given.
const FILE_PROGRAMS: [&str; 24] = [
    "cat", "head", "tail", "less", "more", "grep", "rg", "sed", "awk", "sort", "uniq", "wc", "nl",
    "od", "xxd", "base64", "strings", "diff", "stat", "file", "tee", "cp", "mv", "source",
];

impl Standing {
    fn judge(&self, tool: &str, input: &Value) -> Judged {
        match tool {
            "Bash" => self.bash(input),
            "Read" => self.path(input, false),
            "Edit" => self.path(input, true),
            "WebFetch" => self.fetch(input),
            _ => Judged::ask("Claude Code's rules for it are not known here."),
        }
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

    /// `path` as named and as the file system reaches it.
    fn places(&self, path: &str, from: &Path) -> Option<[PathBuf; 2]> {
        let named = fold(&from.join(path));
        let real = permission::resolve(&named.to_string_lossy())?;
        Some([named, real])
    }

    fn inside(&self, places: &[PathBuf; 2]) -> bool {
        self.dirs.iter().any(|dir| places[1].starts_with(dir))
    }

    /// The first of `rules` for `tools` that matches the file.
    fn file_rule<'a>(
        &self,
        rules: &'a [Rule],
        tools: &[&str],
        places: &[PathBuf; 2],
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
    /// does not read of the syntax matches for a refusal, never for a yes.
    fn pattern(&self, pattern: &str, anchor: &Path, path: &Path, allows: bool) -> bool {
        if pattern.starts_with('!') || (allows && pattern.contains(['[', '\\', '{'])) {
            return false;
        }
        if let Some(rest) = pattern.strip_prefix("//") {
            return matches_from(Path::new("/"), rest, path, false);
        }
        if let Some(rest) = pattern.strip_prefix("~/") {
            return self
                .home
                .as_deref()
                .is_some_and(|home| matches_from(home, rest, path, false));
        }
        if let Some(rest) = pattern.strip_prefix('/') {
            return matches_from(anchor, rest, path, false);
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
        let from = |base: &Path| matches_from(base, rest, path, anywhere);
        from(&self.cwd) || (!allows && self.dirs.iter().any(|dir| from(dir)))
    }

    fn protected(&self, places: &[PathBuf; 2]) -> bool {
        places.iter().any(|place| {
            let parts: Vec<String> = place
                .components()
                .filter_map(|c| match c {
                    Component::Normal(part) => Some(part.to_string_lossy().to_lowercase()),
                    _ => None,
                })
                .collect();
            let Some((file, dirs)) = parts.split_last() else {
                return true;
            };
            PROTECTED_FILES.contains(&file.as_str())
                || parts.iter().any(|p| PROTECTED_DIRS.contains(&p.as_str()))
                || dirs.windows(2).any(|w| w[0] == ".config" && w[1] == "git")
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
        let Some(places) = self.places(path, from) else {
            return Judged::ask("Where its path leads cannot be told.");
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
        let names: &[&str] = if writes { &EDITS } else { &["Read"] };
        if let Some(rule) = self.file_rule(&self.rules.ask, names, &places, false) {
            return Judged::ask(asked_by(rule));
        }
        if let Some(asks) = self.always_asks(tool) {
            return asks;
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
        let rule = (places[0] == places[1])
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

    // ---- the web --------------------------------------------------------

    fn fetch(&self, input: &Value) -> Judged {
        let url = input["url"].as_str().unwrap_or_default();
        let web = url.starts_with("https://") || url.starts_with("http://");
        let host = crate::cli::labels::url::host_and_path(url)
            .filter(|_| web)
            .map(|(host, _)| host_name(&host));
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
            return Judged::allow(true);
        }
        self.by_mode(
            "No rule allows this site.",
            Some(format!("WebFetch(domain:{host})")),
        )
    }

    // ---- the shell ------------------------------------------------------

    fn bash(&self, input: &Value) -> Judged {
        let line = input["command"].as_str().unwrap_or_default().trim();
        if line.is_empty() {
            return Judged::ask("It has no command.");
        }
        let read = shell::read(line);
        let commands = read.clone().unwrap_or_else(|| shell::pieces(line));
        // Where each command runs; none when that cannot be told.
        let mut start = Some(self.cwd.clone());
        if let Some(cwd) = input["cwd"].as_str() {
            start = self.places(cwd, &self.cwd).map(|[_, real]| real);
        }
        let folders = self.folders(&commands, start.clone());

        let refusal = |rules: &[Rule]| -> Option<Rule> {
            rules
                .iter()
                .filter(|rule| rule.tool == "Bash" || wildcard(&rule.tool, "Bash"))
                .find(|rule| match rule.content.as_deref() {
                    None => true,
                    Some(content) => {
                        parameter(content, input)
                            || content == line
                            || commands.iter().any(|command| {
                                command
                                    .refused_as()
                                    .into_iter()
                                    .any(|words| command_matches(content, words))
                            })
                    }
                })
                .cloned()
        };
        if let Some(rule) = refusal(&self.rules.deny) {
            return Judged::deny(by_rule(&rule));
        }
        for (command, folder) in commands.iter().zip(&folders) {
            let folder = folder.as_deref().unwrap_or(&self.cwd);
            for (word, writes) in self.files_of(command) {
                let Some(places) = self.places(&self.expanded(word), folder) else {
                    continue;
                };
                let names: &[&str] = if writes { &["Read", "Edit"] } else { &["Read"] };
                if let Some(rule) = self.file_rule(&self.rules.deny, names, &places, false) {
                    return Judged::deny(by_rule(rule));
                }
            }
        }
        if commands
            .iter()
            .zip(&folders)
            .any(|(command, folder)| self.removes_critical(command, folder.as_deref()))
        {
            return Judged::ask("It removes a folder that Claude Code always asks about.");
        }
        if let Some(rule) = refusal(&self.rules.ask) {
            return Judged::ask(asked_by(&rule));
        }
        if let Some(asks) = self.always_asks("Bash") {
            return asks;
        }

        let mut reads = read.is_some();
        // What each command and file of the line still needs a yes for.
        let mut missing: Vec<Option<String>> = Vec::new();
        for (command, folder) in commands.iter().zip(&folders) {
            let only_reads = folder
                .as_deref()
                .is_some_and(|folder| self.only_reads(command, folder));
            reads &= only_reads;
            if !only_reads && !(folder.is_some() && self.command_allowed(command, line)) {
                missing.push(folder.as_ref().and_then(|_| exact_command(command)));
            }
            for redirect in &command.redirects {
                if redirect.target.text == "/dev/null" && !redirect.target.glob {
                    continue;
                }
                reads &= !redirect.writes;
                let plain = !redirect.target.glob && !redirect.target.tilde;
                let judged = folder
                    .as_deref()
                    .filter(|_| plain)
                    .map(|folder| self.file(&redirect.target.text, folder, redirect.writes));
                match judged {
                    Some(Judged {
                        decision: Decision::Allow,
                        ..
                    }) => {}
                    Some(refused) if refused.decision == Decision::Deny => return refused,
                    _ => missing.push(None),
                }
            }
        }
        if self.bypass() && !(self.block_reads && !reads) {
            return Judged::allow(reads);
        }
        if read.is_none() {
            // Every command is allowed, whatever this one is.
            return if self.whole_shell() && !line.contains('>') {
                Judged::allow(false)
            } else {
                self.by_mode("What it runs cannot be told from its text.", None)
            };
        }
        if missing.is_empty() {
            return Judged::allow(reads);
        }
        // One yes for one command: a rule is not offered for a longer line.
        let rule = (missing.len() == 1).then(|| missing.remove(0)).flatten();
        self.by_mode("No rule allows this command.", rule)
    }

    /// The folder each command runs in, after the `cd`s before it: `None`
    /// from where it depends on how the line goes, or is outside.
    fn folders(&self, commands: &[Command], start: Option<PathBuf>) -> Vec<Option<PathBuf>> {
        let within = |folder: &PathBuf| self.dirs.iter().any(|dir| folder.starts_with(dir));
        let mut folder = start.filter(within);
        let mut moved = false;
        let mut out = Vec::with_capacity(commands.len());
        for command in commands {
            // After a `cd` that may have failed, or ran in a pipe.
            if moved && command.join != Join::And {
                folder = None;
            }
            out.push(folder.clone());
            if command.words[0].text == "cd" {
                moved = true;
                folder = match (&command.words[1..], &folder) {
                    ([to], Some(from)) if !to.glob && !to.tilde && !to.text.starts_with('-') => {
                        self.places(&to.text, from)
                            .map(|[_, real]| real)
                            .filter(within)
                    }
                    _ => None,
                };
            } else if matches!(command.words[0].text.as_str(), "pushd" | "popd") {
                moved = true;
                folder = None;
            }
        }
        out
    }

    /// `word` as a path, `~` being the home folder.
    fn expanded(&self, word: &Word) -> String {
        match (&self.home, word.tilde) {
            (Some(home), true) if word.text == "~" || word.text.starts_with("~/") => {
                format!("{}{}", home.to_string_lossy(), &word.text[1..])
            }
            _ => word.text.clone(),
        }
    }

    /// The words of a command that name files, and whether it writes them.
    fn files_of<'a>(&self, command: &'a Command) -> Vec<(&'a Word, bool)> {
        let mut files: Vec<(&Word, bool)> = command
            .redirects
            .iter()
            .map(|redirect| (&redirect.target, redirect.writes))
            .collect();
        for words in command.refused_as() {
            let (program, rest) = (&words[0].text, &words[1..]);
            if FILE_PROGRAMS.contains(&program.as_str()) {
                let writes = matches!(program.as_str(), "tee" | "cp" | "mv")
                    || (program == "sed" && rest.iter().any(|w| w.text.starts_with("-i")));
                files.extend(
                    rest.iter()
                        .filter(|word| !word.text.starts_with('-'))
                        .map(|word| (word, writes)),
                );
            }
        }
        files
    }

    /// An `rm` or `rmdir` of the root, a folder right under it, the home
    /// folder, or a working directory, its parents or all it holds.
    fn removes_critical(&self, command: &Command, folder: Option<&Path>) -> bool {
        let words = &command.words;
        words.iter().enumerate().any(|(at, word)| {
            // Behind `sudo` or `xargs -n1` too, and by its path.
            if matches!(crate::cli::labels::basename(&word.text), "rm" | "rmdir") {
                return words[at + 1..]
                    .iter()
                    .filter(|word| !word.text.starts_with('-'))
                    .any(|word| self.critical(word, folder));
            }
            // `sh -c 'rm -rf /'`.
            word.text.contains("rm") && word.text.contains(char::is_whitespace) && {
                shell::pieces(&word.text)
                    .iter()
                    .any(|inner| self.removes_critical(inner, folder))
            }
        })
    }

    fn critical(&self, word: &Word, folder: Option<&Path>) -> bool {
        // What a variable or a substitution becomes is not known.
        if word.raw.contains(['$', '`']) || (word.tilde && !word.text.starts_with("~/")) {
            return true;
        }
        let text = self.expanded(word);
        // `dir/*` takes all that `dir` holds.
        let (text, all) = match text.strip_suffix("/*") {
            Some("") => ("/".to_string(), true),
            Some(dir) => (dir.to_string(), true),
            None if text == "*" => (".".to_string(), true),
            None => (text, false),
        };
        let Some(folder) = folder else {
            // Relative to a folder that is not known.
            return !text.starts_with('/')
                && (all || text.split('/').any(|p| p == ".." || p == "."))
                || self.critical_place(&text, Path::new("/"), all);
        };
        self.critical_place(&text, folder, all)
    }

    fn critical_place(&self, text: &str, folder: &Path, all: bool) -> bool {
        let Some(places) = self.places(text, folder) else {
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

    fn command_allowed(&self, command: &Command, line: &str) -> bool {
        if self.whole_shell() {
            return true;
        }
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
            command.allowed_as().into_iter().any(|words| {
                command_matches(content, words)
                    && (!content.contains('*') || !hides_a_command(words))
            })
        })
    }

    /// Whether the command only reads, and only in the working directories.
    fn only_reads(&self, command: &Command, folder: &Path) -> bool {
        let forms = command.allowed_as();
        // What `xargs` hands over is not in the text.
        if forms.iter().any(|words| words[0].text == "xargs") {
            return false;
        }
        let Some(words) = forms.last() else {
            return false;
        };
        let (program, args) = (words[0].text.as_str(), &words[1..]);
        let flags = || args.iter().filter(|word| word.text.starts_with('-'));
        let operands = || args.iter().filter(|word| !word.text.starts_with('-'));
        let globs = args.iter().any(|word| word.glob);
        // An option may carry a path of its own (`--file=/x`, `-f../x`).
        if flags().any(|word| word.text.contains(['/', '~'])) {
            return false;
        }
        let here = |word: &Word| {
            let expanded = self.expanded(word);
            // A glob that climbs, or one in a link, may leave the folder.
            if word.glob && expanded.split('/').any(|part| part == "..") {
                return false;
            }
            self.places(&expanded, folder)
                .is_some_and(|places| self.inside(&places))
        };
        match program {
            "echo" | "pwd" | "true" | "false" => true,
            "ls" | "cat" | "head" | "tail" | "wc" | "stat" | "du" | "grep" | "diff" | "cd"
            | "basename" | "dirname" => operands().all(here),
            "which" => flags().all(|word| word.text == "-a"),
            "cut" | "tr" => program == "tr" || operands().all(here),
            "uniq" => operands().next().is_none() && !globs,
            "sort" => {
                !globs
                    && flags().all(|word| {
                        !word.text.starts_with("--")
                            && word.text[1..]
                                .chars()
                                .all(|c| "nrubfhVgkt0123456789.,".contains(c))
                    })
                    && operands().all(here)
            }
            "find" => {
                const ACTS: [&str; 6] = ["-exec", "-ok", "-delete", "-rm", "-fprint", "-fls"];
                !globs
                    && !flags().any(|word| {
                        ACTS.iter().any(|act| word.text.starts_with(act))
                            || word.text.starts_with("-files0")
                    })
                    && operands().all(here)
            }
            "git" => {
                folder == self.cwd_real() && !globs && git_reads(args) && {
                    operands().all(|word| {
                        // `HEAD:src/a.ts` names a file after the colon.
                        let file = word.text.rsplit(':').next().unwrap_or_default();
                        here(word)
                            && here(&Word {
                                text: file.to_string(),
                                ..word.clone()
                            })
                    })
                }
            }
            _ => false,
        }
    }

    fn cwd_real(&self) -> &Path {
        self.dirs.first().map_or(&self.cwd, |dir| dir)
    }
}

/// Forms of git that only read, by their subcommand and options.
fn git_reads(args: &[Word]) -> bool {
    let words: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    let words = match words.split_first() {
        Some((&"--no-pager", rest)) => rest,
        _ => &words[..],
    };
    let Some((sub, rest)) = words.split_first() else {
        return false;
    };
    // They write a file, run a program or leave the repository.
    let acts = |word: &&&str| {
        [
            "--output",
            "--ext-diff",
            "--textconv",
            "--no-index",
            "--open-files-in-pager",
            "-O",
        ]
        .iter()
        .any(|flag| word.starts_with(flag))
    };
    if rest.iter().any(|word| acts(&word)) {
        return false;
    }
    let only = |allowed: &[&str]| rest.iter().all(|word| allowed.contains(word));
    match *sub {
        "status" | "log" | "diff" | "show" | "blame" | "rev-parse" | "ls-files" | "describe"
        | "shortlog" | "rev-list" | "merge-base" | "ls-tree" | "cat-file" => true,
        "branch" => only(&["-a", "-r", "-v", "-vv", "--all", "--list", "--show-current"]),
        "remote" => only(&["-v"]),
        "tag" => only(&["-l", "--list"]),
        "stash" => rest == ["list"],
        _ => false,
    }
}

/// Programs that a wildcard rule never allows: they run what they are given,
/// or write with an option of theirs (Claude Code asks about these too).
fn hides_a_command(words: &[Word]) -> bool {
    match words[0].text.as_str() {
        "watch" | "setsid" | "ionice" | "flock" => true,
        "find" => words[1..].iter().any(|word| {
            [
                "-exec", "-ok", "-delete", "-rm", "-fprint", "-fls", "-files0",
            ]
            .iter()
            .any(|act| word.text.starts_with(act))
                || word.glob
        }),
        _ => false,
    }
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
    let text = shell::text(words);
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
        Value::String(text) if name.trim() != "command" => text.clone(),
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

/// Whether the gitignore `pattern` under `base` matches `path`, or a folder
/// it is in. `anywhere`: at any depth under it.
fn matches_from(base: &Path, pattern: &str, path: &Path, anywhere: bool) -> bool {
    let Ok(under) = path.strip_prefix(base) else {
        return false;
    };
    let parts: Vec<String> = under
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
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
    segments(&wanted, &parts)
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
fn exact_command(command: &Command) -> Option<String> {
    let text = command.text();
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
fn local_folders(cwd: &Path) -> Vec<PathBuf> {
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
    // A worktree's `.git` is a file: `gitdir: <main>/.git/worktrees/<name>`.
    if let Ok(text) = std::fs::read_to_string(root.join(".git"))
        && let Some(gitdir) = text.trim().strip_prefix("gitdir:")
        && let Some(main) = Path::new(gitdir.trim())
            .ancestors()
            .find(|dir| dir.file_name().is_some_and(|name| name == ".git"))
            .and_then(Path::parent)
    {
        add(main.to_path_buf());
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
        if judged.decision == Decision::Ask {
            let event = json!({ "tool_name": request.tool, "tool_input": request.input });
            let call = Request::from_event(&event, crate::cli::util::now_ms());
            out["card"] = permission::object(&call, &self.place(&owner));
            if let Some(rule) = judged.rule {
                out["rule"] = json!(rule);
            }
        }
        Ok(out)
    }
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
