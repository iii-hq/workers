//! How git reads here, and in which repositories it reads at all.
//!
//! Git runs programs while it only looks: `status` and `diff` write the
//! index anew and `post-index-change` runs, out of `core.hooksPath`; reading
//! the index asks `core.fsmonitor`; showing a file runs a `textconv`, an
//! external diff or gpg; comparing one with the index runs its `filter`. Who
//! may change such a script, a file like any other, would have it run by a
//! "read". So a read of git's is not run as it was written but with
//! [`ALWAYS`] and [`forced`], which turn each of these off; what no option
//! turns off (a filter, a hook of the configuration, objects still to be
//! fetched) keeps the repository out ([`Repository::runs_nothing`]).
//!
//! What a repository is set to is asked of git itself: it alone knows its
//! includes, its conditions and its worktrees.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Options of git itself, before the subcommand of every read.
pub const ALWAYS: [&str; 30] = [
    "--no-pager",
    // The index stays as it is...
    "--no-optional-locks",
    "-c",
    "diff.autoRefreshIndex=false",
    // ...and nobody is told of it.
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "log.showSignature=false",
    // A way to write a commit may ask gpg about it (`%G?`)...
    "-c",
    "format.pretty=medium",
    // ...which is no program here, whatever asks for it.
    "-c",
    "gpg.program=/dev/null",
    "-c",
    "gpg.ssh.program=/dev/null",
    "-c",
    "gpg.x509.program=/dev/null",
    // It would show a file under the names it had.
    "-c",
    "log.follow=false",
    "-c",
    "diff.relative=false",
    "-c",
    "submodule.recurse=false",
    "-c",
    "status.submoduleSummary=false",
    // A folder made to look like a repository, with settings of its own.
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "color.ui=false",
];

/// Options after the subcommand `sub` of a read.
pub fn forced(sub: &str) -> &'static [&'static str] {
    match sub {
        "status" => &["--ignore-submodules=dirty"],
        "diff" | "log" | "show" => &[
            "--no-ext-diff",
            "--no-textconv",
            "--submodule=short",
            "--ignore-submodules=dirty",
        ],
        "blame" => &["--no-textconv"],
        "grep" => &["--no-textconv", "--no-recurse-submodules"],
        _ => &[],
    }
}

/// How long git may take to say something of a repository, and how much.
const WAIT: Duration = Duration::from_secs(2);
const SAYS: u64 = 16 * 1024 * 1024;

/// What git answers in `folder`. None: it failed, or not in time.
fn ask<S: AsRef<std::ffi::OsStr>>(folder: &Path, args: &[S]) -> Option<String> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let said = std::thread::spawn(move || {
        let mut said = Vec::new();
        out.take(SAYS).read_to_end(&mut said).map(|_| said)
    });
    let started = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(done)) => break done.success(),
            Ok(None) if started.elapsed() < WAIT => std::thread::sleep(Duration::from_millis(1)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let said = said.join().ok()?.ok()?;
    String::from_utf8(said).ok().filter(|_| done)
}

/// The paths git lists for `args`, which ask for them with `-z`.
pub fn lists<S: AsRef<std::ffi::OsStr>>(folder: &Path, args: &[S]) -> Option<Vec<String>> {
    let always = ALWAYS.iter().map(std::ffi::OsStr::new);
    let args: Vec<_> = always.chain(args.iter().map(|arg| arg.as_ref())).collect();
    let said = ask(folder, &args)?;
    let names = said.split('\0').map(|name| name.trim_start_matches('\n'));
    Some(
        names
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// All that git is set to in `folder`, `section.name` in small letters.
fn settings(folder: &Path) -> Option<Vec<(String, String)>> {
    // Without ALWAYS, which would be among them.
    let bare = "safe.bareRepository=explicit";
    let said = ask(folder, &["-c", bare, "config", "--list", "-z"])?;
    let entries = said.split('\0').filter(|entry| !entry.is_empty());
    Some(
        entries
            .map(|entry| entry.split_once('\n').unwrap_or((entry, "true")))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    )
}

/// A repository, by its folder and all that it is set to.
#[derive(Debug, Clone)]
pub struct Repository {
    /// Its first folder, with no link in its path.
    pub top: PathBuf,
    settings: Vec<(String, String)>,
}

impl Repository {
    /// The one `folder` is in.
    pub fn of(folder: &Path) -> Option<Self> {
        let bare = "safe.bareRepository=explicit";
        let top = ask(folder, &["-c", bare, "rev-parse", "--show-toplevel"])?;
        let top = PathBuf::from(top.strip_suffix('\n')?);
        // `core.worktree` may name any other folder.
        folder.starts_with(&top).then_some(())?;
        Some(Self {
            settings: settings(&top)?,
            top,
        })
    }

    fn any(&self, is: impl Fn(&str, &str) -> bool) -> bool {
        self.settings.iter().any(|(name, value)| is(name, value))
    }

    /// Whether git's `sub`, with [`ALWAYS`] and [`forced`], runs no program
    /// of this repository's and fetches nothing.
    pub fn runs_nothing(&self, sub: &str) -> bool {
        // Objects that are still to be fetched.
        let fetches = self.any(|name, _| {
            name == "extensions.partialclone"
                || (name.starts_with("remote.")
                    && (name.ends_with(".promisor") || name.ends_with(".partialclonefilter")))
        });
        // Hooks that no folder holds.
        let hooks = self.any(|name, _| name.starts_with("hook."));
        // Gpg puts branches in order by their signatures.
        let signs = sub == "branch"
            && self.any(|name, value| name == "branch.sort" && value.contains("signature"));
        let compares = matches!(sub, "status" | "diff" | "blame" | "ls-files");
        !fetches && !hooks && !signs && !(compares && self.filters())
    }

    /// Whether files pass through a program on their way to the index. Git
    /// LFS's own, as it installs itself, is known: it runs nothing else.
    fn filters(&self) -> bool {
        const LFS: [&str; 5] = [
            "git-lfs clean -- %f",
            "git-lfs clean %f",
            "git-lfs filter-process",
            "git-lfs filter-process --skip",
            "",
        ];
        self.any(|name, value| {
            let filter = name
                .strip_prefix("filter.")
                .and_then(|f| f.rsplit_once('.'));
            match filter {
                Some((filter, "clean" | "process")) => {
                    !value.is_empty() && !(filter == "lfs" && LFS.contains(&value))
                }
                _ => name.starts_with("lfs.extension."),
            }
        })
    }

    /// Whether another repository is inside it: git looks into it, under
    /// settings of its own.
    pub fn holds_another(&self) -> bool {
        self.top.join(".gitmodules").symlink_metadata().is_ok()
            || lists(&self.top, &["ls-files", "--stage", "-z"])
                .is_none_or(|files| files.iter().any(|file| file.starts_with("160000 ")))
    }
}

/// The folder whose files git runs as hooks for a file at `place`, when a
/// setting names one: `.git/hooks` is known.
pub fn hooks_folder(place: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let folder = place.ancestors().skip(1).find(|dir| dir.is_dir())?;
    let settings = settings(folder)?;
    let (_, set) = settings
        .iter()
        .rfind(|(name, _)| name == "core.hookspath")?;
    if let Some(rest) = set.strip_prefix("~/") {
        return Some(home?.join(rest));
    }
    let set = Path::new(set);
    if set.is_absolute() {
        return Some(set.to_path_buf());
    }
    Some(Repository::of(folder)?.top.join(set))
}

/// `word`, a revision, so that git takes it for a commit or not at all: an
/// id or a tag may be a file's, and git would print the file. None: a form
/// this does not follow.
pub fn as_commits(word: &str) -> Option<String> {
    let one = |side: &str| -> Option<String> {
        if side.is_empty() {
            return Some(String::new());
        }
        let plain = |c: char| c.is_alphanumeric() || "_-./@~^{}+".contains(c);
        let known = side.chars().all(plain) && !side.starts_with(['-', '^']);
        // `HEAD^{tree}` is no commit; `HEAD@{2}` and `@{u}` are.
        let braces = side.replace("@{", "").contains('{') && !side.ends_with("^{commit}");
        (known && !braces).then(|| match side.ends_with("^{commit}") {
            true => side.to_string(),
            false => format!("{side}^{{commit}}"),
        })
    };
    for dots in ["...", ".."] {
        if let Some((from, to)) = word.split_once(dots) {
            (!to.contains("..") && word != dots).then_some(())?;
            return Some(format!("{}{dots}{}", one(from)?, one(to)?));
        }
    }
    one(word).filter(|word| !word.is_empty())
}

/// A path of a git command: as a word, or as [`Named::spec`] writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// From the folder it runs in.
    Here(String),
    /// From the top of the repository.
    Top(String),
    /// Left out of what the others name.
    Out(String),
    /// A pattern, from the folder it runs in.
    Pattern(String),
}

impl Named {
    /// None: a form this does not follow (`:/x`, `:(icase)x`, `:!x`).
    pub fn of(word: &str) -> Option<Self> {
        for (start, named) in [
            (":(literal)", Self::Here as fn(String) -> Self),
            (":(top,literal)", Self::Top),
            (":(exclude,literal)", Self::Out),
        ] {
            if let Some(path) = word.strip_prefix(start) {
                return Some(named(path.to_string()));
            }
        }
        (!word.starts_with(':') && !word.is_empty()).then(|| {
            if word.contains(['*', '?', '[', '\\']) {
                Self::Pattern(word.to_string())
            } else {
                Self::Here(word.to_string())
            }
        })
    }

    /// The word that names this and nothing else.
    pub fn spec(&self) -> String {
        match self {
            Self::Here(path) => format!(":(literal){path}"),
            Self::Top(path) => format!(":(top,literal){path}"),
            Self::Out(path) => format!(":(exclude,literal){path}"),
            Self::Pattern(pattern) => pattern.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a file's id taken for a commit, whose contents git prints.
    #[test]
    fn a_revision_is_a_commit_or_nothing() {
        for (word, commits) in [
            ("HEAD", "HEAD^{commit}"),
            ("main~2", "main~2^{commit}"),
            ("v1.2", "v1.2^{commit}"),
            ("HEAD@{2}", "HEAD@{2}^{commit}"),
            ("@{u}", "@{u}^{commit}"),
            ("feat/a-b", "feat/a-b^{commit}"),
            ("main..HEAD", "main^{commit}..HEAD^{commit}"),
            ("main...", "main^{commit}..."),
            ("HEAD^{commit}", "HEAD^{commit}"),
        ] {
            assert_eq!(as_commits(word).as_deref(), Some(commits));
            assert_eq!(as_commits(commits).as_deref(), Some(commits), "twice");
        }
        for word in [
            "",
            "..",
            "HEAD:a",
            ":a",
            ":/x",
            "HEAD^{tree}",
            "HEAD^{/x}",
            "HEAD^{}",
            "^main",
            "-p",
            "a..b..c",
            "a b",
            "*",
        ] {
            assert_eq!(as_commits(word), None, "{word}");
        }
    }

    #[test]
    fn a_path_names_itself_alone() {
        for word in [":/a", ":!a", ":^a", ":(icase)a", ":(top)a", ":(glob)*", ""] {
            assert_eq!(Named::of(word), None, "{word}");
        }
        assert_eq!(Named::of("a.ts").unwrap().spec(), ":(literal)a.ts");
        assert_eq!(Named::of("[.]env"), Some(Named::Pattern("[.]env".into())));
        for spec in [
            ":(literal)[.]env",
            ":(top,literal)a",
            ":(exclude,literal)a",
            "*.ts",
        ] {
            assert_eq!(Named::of(spec).unwrap().spec(), spec);
        }
    }
}
