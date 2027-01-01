//! Whether the person trusts a chat's folder in Codex.
//!
//! A folder can have settings for Codex of its own, in `.codex`. Codex asks
//! the person once whether they trust the folder, keeps the answer in its
//! `config.toml`, and uses those settings after a yes. The ACP adapter takes
//! the answer in `CODEX_CONFIG`: so it is looked up here as Codex does it, and
//! without a yes the adapter is told "untrusted". One too old to follow that
//! opens no session in such a folder.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::builtin::names_package;
use crate::cache::AgentInfo;
use crate::process::SpawnSpec;
use crate::rules::Folders;

const ADAPTER: &str = "codex-acp";
/// The oldest adapter that opens a session in such a folder: the one whose use
/// of the answer was checked.
const OLDEST: [u32; 3] = [2, 18, 0];
const CONFIG: &str = "CODEX_CONFIG";
/// What Codex reads of a file of git's at most, in bytes.
const LONGEST_LINK: u64 = 64 * 1024;

/// What an agent was told about the folder it was started in.
#[derive(Debug, Default)]
pub(crate) struct Folder {
    /// It has settings of its own that Codex may not use.
    left_out: bool,
    /// The person said so; else they have not decided.
    decided: bool,
    /// `CODEX_CONFIG` says so too.
    told: bool,
    /// The command names the adapter.
    named: bool,
}

impl Folder {
    /// Looks the answer up for the process `spec` starts with `env`, and adds
    /// it there when the folder's own settings stay out. Every agent gets it:
    /// what a script starts shows only in the agent's answer to `initialize`.
    pub(crate) fn tell(spec: &SpawnSpec, env: &mut Vec<(String, String)>) -> Folder {
        let system = Folders::of_this_user().system;
        let mut words = std::iter::once(spec.command).chain(spec.args.iter().map(String::as_str));
        Folder {
            named: words.any(|word| names_package(word, ADAPTER)),
            ..Folder::look(spec.cwd, env, system.as_deref())
        }
    }

    fn look(cwd: &Path, env: &mut Vec<(String, String)>, system: Option<&Path>) -> Folder {
        let var = |name: &str| {
            let mut set = env.iter().filter(|(_, value)| !value.is_empty());
            set.find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let own = home.map(|home| Path::new(home).join(".codex"));
        let account = var("CODEX_HOME").map(PathBuf::from);
        // An added account's folder may lack the person's `config.toml`: their
        // answers count there too, under the account's own. Codex reads no
        // more of that file there.
        let answers = |own: Settings| Settings {
            markers: own.markers.filter(|_| account.is_none()),
            ..own
        };
        // One that can't be read may hold a no: then nothing counts.
        let settings: Option<Vec<Settings>> = [
            Settings::read(system),
            Settings::read(own.as_deref()).map(answers),
            Settings::read(account.as_deref()),
            Settings::given(var(CONFIG)),
        ]
        .into_iter()
        .collect();
        let settings = settings.into_iter().flatten();
        let settings = settings.fold(Settings::default(), Settings::under);

        let git = vec![".git".to_string()];
        let markers = settings.markers.as_ref().unwrap_or(&git);
        // As it resolves and as given: Codex knows a folder by either.
        let real = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let mut names = vec![real, cwd.to_path_buf()];
        names.dedup();
        let roots: Vec<_> = names.iter().map(|dir| root(dir, markers)).collect();
        let mains = names.iter().filter_map(|dir| root(dir, &git));
        let mains = mains.filter_map(|root| main_checkout(&root));
        let above: Vec<PathBuf> = roots.iter().flatten().cloned().chain(mains).collect();
        // The folder's own answer, its project's, its main checkout's.
        let trusted = |dirs: &[PathBuf]| {
            let mut places = dirs.iter().chain(&above);
            places.find_map(|place| settings.trusted.get(&key(place)).copied())
        };
        let answer = trusted(&names);
        if answer == Some(true) {
            return Folder::default();
        }
        // Codex looks it up for each folder from the project's root to the chat's.
        let mut out = BTreeSet::new();
        for (dir, root) in names.iter().zip(&roots) {
            let top = root.as_ref().unwrap_or(dir);
            let up = dir.ancestors().take_while(|up| up.starts_with(top));
            let up = up.map(Path::to_path_buf);
            out.extend(up.filter(|up| trusted(std::slice::from_ref(up)) != Some(true)));
        }
        // The person's own settings are no project's.
        let homes = [own, account];
        let has_settings = out.iter().map(|dir| dir.join(".codex")).any(|at| {
            let mut homes = homes.iter().flatten();
            at.is_dir() && !homes.any(|home| same(&at, home))
        });
        if !has_settings {
            return Folder::default();
        }
        Folder {
            left_out: true,
            decided: answer.is_some(),
            told: add(env, &out),
            named: false,
        }
    }

    /// Once the agent answered `initialize`: what the chat says about its
    /// folder, if anything, or why no session may open there.
    pub(crate) fn check(&self, agent: Option<&AgentInfo>) -> Result<Option<String>, String> {
        let adapter = self.named || agent.is_some_and(|agent| agent.name.contains(ADAPTER));
        if !self.left_out || !adapter {
            return Ok(None);
        }
        let version = agent.and_then(|agent| agent.version.as_deref());
        let needs = if !self.told {
            "Make `CODEX_CONFIG` in the agent's settings a JSON object, and `projects` in it too, so that `codex-acp` can be told to leave them out"
        } else if !version.is_some_and(follows) {
            "Update `codex-acp` to 2.18.0 or newer, which leaves them out (`npm install -g @agentclientprotocol/codex-acp`)"
        } else {
            return Ok((!self.decided).then(|| {
                "This folder has Codex settings of its own (`.codex`), and you have not told Codex yet whether you trust it. Codex works here without them and without the folder's `AGENTS.md`. To use them, run `codex` once in this folder, trust it there, and start a new chat.".to_string()
            }));
        };
        Err(format!(
            "This folder has Codex settings of its own (`.codex`) that you have not trusted in Codex. {needs}, or run `codex` once in this folder and trust it there. Then try again."
        ))
    }
}

/// Whether an adapter of this version follows the answer.
fn follows(version: &str) -> bool {
    let number = version.split(['-', '+']).next().unwrap_or_default();
    let parts: Result<Vec<u32>, _> = number.split('.').map(str::parse).collect();
    parts.is_ok_and(|parts| parts.as_slice() >= OLDEST.as_slice())
}

/// Adds "untrusted" for `folders` to `CODEX_CONFIG`; false when what is there
/// is no object to add it to.
fn add(env: &mut Vec<(String, String)>, folders: &BTreeSet<PathBuf>) -> bool {
    let at = env.iter().position(|(name, _)| name == CONFIG);
    // The adapter takes an empty one as none.
    let given = at.map(|at| env[at].1.as_str()).filter(|it| !it.is_empty());
    let Ok(Value::Object(mut config)) = serde_json::from_str(given.unwrap_or("{}")) else {
        return false;
    };
    let projects = config.entry("projects").or_insert_with(|| json!({}));
    let Some(projects) = projects.as_object_mut() else {
        return false;
    };
    for folder in folders {
        projects.insert(key(folder), json!({"trust_level": "untrusted"}));
    }
    let config = Value::Object(config).to_string();
    match at {
        Some(at) => env[at].1 = config,
        None => env.push((CONFIG.into(), config)),
    }
    true
}

/// What Codex's settings say about folders.
#[derive(Debug, Default)]
struct Settings {
    trusted: BTreeMap<String, bool>,
    /// What marks the root of a project; `None`: `.git`.
    markers: Option<Vec<String>>,
}

impl Settings {
    /// The `config.toml` in `folder`; `None` when it can't be read or understood.
    fn read(folder: Option<&Path>) -> Option<Settings> {
        let Some(file) = folder.map(|folder| folder.join("config.toml")) else {
            return Some(Settings::default());
        };
        let unread = |error: &dyn std::fmt::Display| tracing::warn!(file = %file.display(), %error, "could not read Codex's settings, so no folder counts as trusted");
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(Settings::default()),
            Err(error) => {
                unread(&error);
                return None;
            }
        };
        // Its message only: the whole error quotes the file.
        let read = toml::from_str(&text).inspect_err(|error| unread(&error.message()));
        read.ok().map(|settings| Settings::of(&settings))
    }

    /// The entry's own `CODEX_CONFIG`.
    fn given(config: Option<&str>) -> Option<Settings> {
        let config = serde_json::from_str(config.unwrap_or("{}")).ok()?;
        Some(Settings::of(&config))
    }

    fn of(settings: &Value) -> Settings {
        let projects = settings["projects"].as_object().into_iter().flatten();
        // Only a clear yes is one.
        let trusted = projects.filter_map(|(folder, project)| {
            let level = project["trust_level"].as_str()?;
            Some((key(Path::new(folder)), level == "trusted"))
        });
        let markers = settings["project_root_markers"].as_array().and_then(|all| {
            let all = all.iter().map(|marker| marker.as_str().map(str::to_string));
            all.collect()
        });
        Settings {
            trusted: trusted.collect(),
            markers,
        }
    }

    /// Both, `over` where they differ.
    fn under(mut self, over: Settings) -> Settings {
        self.trusted.extend(over.trusted);
        self.markers = over.markers.or(self.markers);
        self
    }
}

/// A folder's name in the settings; on Windows Codex takes any case.
fn key(folder: &Path) -> String {
    let text = folder.display().to_string();
    match cfg!(windows) {
        true => windows_key(&text),
        false => text,
    }
}

/// Folds A to Z alone, as Codex does: it finds no name spelled another way.
fn windows_key(folder: &str) -> String {
    folder.trim_start_matches(r"\\?\").to_ascii_lowercase()
}

/// The nearest folder at or above `dir` with one of `markers` in it.
fn root(dir: &Path, markers: &[String]) -> Option<PathBuf> {
    let marked = |dir: &&Path| {
        markers.iter().any(|marker| {
            let at = dir.join(marker);
            // As for Codex, a `.git` folder without a `HEAD` is no repository.
            at.exists() && (marker != ".git" || !at.is_dir() || at.join("HEAD").exists())
        })
    };
    dir.ancestors().find(marked).map(Path::to_path_buf)
}

/// The main checkout of the repository at `root`: `root` itself, or for a
/// folder of `git worktree` the one it belongs to, when each names the other.
fn main_checkout(root: &Path) -> Option<PathBuf> {
    if root.join(".git").is_dir() {
        return Some(root.to_path_buf());
    }
    let git = git_dir(root)?.canonicalize().ok()?;
    let back = git.join(link(&git.join("gitdir"))?);
    let common = git.parent().filter(|it| it.ends_with("worktrees"))?;
    let common = common.parent()?;
    let main = common.parent()?;
    let known = same(back.parent()?, root) && same(&git_dir(main)?, common);
    known.then(|| main.to_path_buf())
}

/// The folder of git's that `.git` in `checkout` is, or names in a file.
fn git_dir(checkout: &Path) -> Option<PathBuf> {
    let git = checkout.join(".git");
    if git.is_dir() {
        return Some(git);
    }
    Some(checkout.join(link(&git)?.strip_prefix("gitdir:")?.trim()))
}

/// The path in a small file of git's. Anything else that lies there, as a
/// pipe or a link, is not read.
fn link(file: &Path) -> Option<String> {
    if !file.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(LONGEST_LINK).read_to_string(&mut text).ok()?;
    Some(text.trim().to_string())
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository with a `.codex` and folders in it, and a home folder.
    struct Lab {
        dir: tempfile::TempDir,
        env: Vec<(String, String)>,
    }

    impl Lab {
        fn new() -> Lab {
            let dir = tempfile::tempdir().unwrap();
            let mut lab = Lab { dir, env: vec![] };
            for dir in ["home/.codex", "repo/.git", "repo/.codex", "repo/a/b"] {
                std::fs::create_dir_all(lab.at(dir)).unwrap();
            }
            std::fs::write(lab.at("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
            let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            lab.set(home, lab.at("home").display().to_string());
            lab
        }

        fn at(&self, path: &str) -> PathBuf {
            self.dir.path().canonicalize().unwrap().join(path)
        }

        fn set(&mut self, name: &str, value: String) {
            self.env.push((name.to_string(), value));
        }

        /// Writes `config.toml` in `folder` with an answer for each path.
        fn answers(&self, folder: &str, answers: &[(&str, &str)]) {
            let mut text = "model = \"m\"\nsince = 2026-01-01\n".to_string();
            for (path, level) in answers {
                let path = self.at(path);
                text += &format!("[projects.'{}']\n", path.display());
                text += &format!("trust_level = \"{level}\"\n");
            }
            self.config(folder, &text);
        }

        fn config(&self, folder: &str, text: &str) {
            std::fs::write(self.at(folder).join("config.toml"), text).unwrap();
        }

        /// The folder at `path`, and the `CODEX_CONFIG` its agent gets.
        fn look(&self, path: &str) -> (Folder, Value) {
            let mut env = self.env.clone();
            let folder = Folder::look(&self.at(path), &mut env, Some(&self.at("etc")));
            let config = env.iter().find(|(name, _)| name == CONFIG);
            let config = config.and_then(|(_, config)| serde_json::from_str(config).ok());
            (folder, config.unwrap_or_default())
        }

        /// The folders at `path` that its agent is told are untrusted.
        fn out(&self, path: &str) -> Vec<String> {
            let (_, config) = self.look(path);
            let projects = config["projects"].as_object().into_iter().flatten();
            let untrusted = projects.filter(|(_, it)| it["trust_level"] == "untrusted");
            untrusted.map(|(folder, _)| folder.clone()).collect()
        }

        fn keys(&self, paths: &[&str]) -> Vec<String> {
            paths.iter().map(|path| key(&self.at(path))).collect()
        }
    }

    fn agent(name: &str, version: Option<&str>) -> AgentInfo {
        AgentInfo {
            name: name.into(),
            title: None,
            version: version.map(str::to_string),
        }
    }

    #[test]
    fn the_nearest_answer_counts_as_for_codex() {
        let lab = Lab::new();
        let all = ["repo", "repo/a", "repo/a/b"];
        let (yes, no) = ("trusted", "untrusted");
        for (answers, out) in [
            (&[][..], &all[..]),
            (&[("repo", yes)], &[]),
            (&[("repo/a/b", yes)], &[]),
            (&[("repo", no)], &all),
            (&[("repo", no), ("repo/a/b", yes)], &[]),
            // Another word is no yes.
            (&[("repo", "maybe")], &all),
            // A folder above the project says nothing about it, and one in
            // between speaks for itself alone.
            (&[("", yes)], &all),
            (&[("repo/a", yes)], &["repo", "repo/a/b"]),
            // The root's settings are trusted; the chat's folder has none.
            (&[("repo", yes), ("repo/a/b", no)], &[]),
        ] {
            lab.answers("home/.codex", answers);
            assert_eq!(lab.out("repo/a/b"), lab.keys(out), "{answers:?}");
        }
        // Only what is not trusted stays out.
        std::fs::create_dir_all(lab.at("repo/a/b/.codex")).unwrap();
        lab.answers("home/.codex", &[("repo", yes), ("repo/a/b", no)]);
        assert_eq!(lab.out("repo/a/b"), lab.keys(&["repo/a/b"]));
        std::fs::remove_dir(lab.at("repo/a/b/.codex")).unwrap();
        // Another root marker, and none: then the folder stands alone.
        std::fs::create_dir_all(lab.at("repo/a/.codex")).unwrap();
        std::fs::write(lab.at("repo/a/top"), "").unwrap();
        for (markers, out) in [("['top']", &all[1..]), ("[]", &[])] {
            let text = format!("project_root_markers = {markers}\n");
            lab.config("home/.codex", &text);
            assert_eq!(lab.out("repo/a/b"), lab.keys(out), "{markers}");
        }
    }

    #[test]
    fn the_persons_answers_count_on_an_added_account_under_its_own() {
        let mut lab = Lab::new();
        std::fs::create_dir_all(lab.at("account")).unwrap();
        lab.set("CODEX_HOME", lab.at("account").display().to_string());
        assert_eq!(lab.out("repo"), lab.keys(&["repo"]));
        lab.answers("home/.codex", &[("repo", "trusted")]);
        assert_eq!(lab.out("repo"), Vec::<String>::new());
        lab.answers("account", &[("repo", "untrusted")]);
        assert_eq!(lab.out("repo"), lab.keys(&["repo"]));
        // Codex does not read the markers of that file there.
        lab.config("home/.codex", "project_root_markers = []\n");
        assert_eq!(lab.out("repo/a"), lab.keys(&["repo", "repo/a"]));
        // Its folder is the person's on either account.
        assert_eq!(lab.out("home"), Vec::<String>::new());
        lab.env.pop();
        assert_eq!(lab.out("home"), Vec::<String>::new());
    }

    #[test]
    fn settings_that_cannot_be_read_decide_nothing() {
        let lab = Lab::new();
        lab.answers("home/.codex", &[("repo", "trusted")]);
        let file = lab.at("home/.codex/config.toml");
        let good = std::fs::read_to_string(&file).unwrap();
        // The yes stands in both, in the last one inside a text.
        for broken in [
            format!("{good}\nbroken ="),
            format!("note = \"\"\"\n{good}\"\"\"\n"),
        ] {
            lab.config("home/.codex", &broken);
            assert_eq!(lab.out("repo"), lab.keys(&["repo"]), "{broken}");
        }
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(lab.out("repo"), lab.keys(&["repo"]));
    }

    #[test]
    fn a_worktree_takes_its_main_checkouts_answer_only_when_that_one_knows_it() {
        let lab = Lab::new();
        lab.answers("home/.codex", &[("repo", "trusted")]);
        let kept = lab.at("repo/.git/worktrees/tree");
        std::fs::create_dir_all(&kept).unwrap();
        for tree in ["tree", "other"] {
            std::fs::create_dir_all(lab.at(tree).join(".codex")).unwrap();
            let link = format!("gitdir: {}\n", kept.display());
            std::fs::write(lab.at(tree).join(".git"), link).unwrap();
        }
        assert_eq!(lab.out("tree"), lab.keys(&["tree"]));
        // As git writes it, and with `worktree.useRelativePaths`.
        let back = lab.at("tree/.git").display().to_string();
        for back in [back.as_str(), "../../../../tree/.git"] {
            std::fs::write(kept.join("gitdir"), format!("{back}\n")).unwrap();
            assert_eq!(lab.out("tree"), Vec::<String>::new(), "{back}");
            assert_eq!(lab.out("other"), lab.keys(&["other"]), "{back}");
        }
        // A folder that has the shape of one inside the trusted repository.
        let shape = lab.at("repo/in/worktrees/x");
        std::fs::create_dir_all(&shape).unwrap();
        std::fs::create_dir_all(lab.at("repo/in/sub/.codex")).unwrap();
        std::fs::write(lab.at("repo/in/sub/.git"), "gitdir: ../worktrees/x\n").unwrap();
        std::fs::write(shape.join("gitdir"), "../../sub/.git\n").unwrap();
        assert_eq!(lab.out("repo/in/sub"), lab.keys(&["repo/in/sub"]));
    }

    #[test]
    fn a_worktree_takes_the_answer_of_a_folder_whose_git_file_names_the_repository() {
        let lab = Lab::new();
        // `git clone --bare <url> clone/.bare`, and a worktree beside it.
        let kept = lab.at("clone/.bare/worktrees/tree");
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::create_dir_all(lab.at("clone/tree/.codex")).unwrap();
        let link = format!("gitdir: {}\n", kept.display());
        std::fs::write(lab.at("clone/tree/.git"), link).unwrap();
        let back = format!("{}\n", lab.at("clone/tree/.git").display());
        std::fs::write(kept.join("gitdir"), back).unwrap();
        lab.answers("home/.codex", &[("clone", "trusted")]);
        let out = lab.keys(&["clone/tree"]);
        // Without that file, or with one that names another repository.
        assert_eq!(lab.out("clone/tree"), out);
        let git = lab.at("clone/.git");
        std::fs::write(&git, "gitdir: ../repo/.git\n").unwrap();
        assert_eq!(lab.out("clone/tree"), out);
        for bare in ["./.bare", lab.at("clone/.bare").to_str().unwrap()] {
            std::fs::write(&git, format!("gitdir: {bare}\n")).unwrap();
            assert_eq!(lab.out("clone/tree"), Vec::<String>::new(), "{bare}");
        }
    }

    #[test]
    fn a_windows_folder_keeps_the_case_of_letters_other_than_a_to_z() {
        for (folder, name) in [
            (r"\\?\C:\Users\Émile\Repo", r"c:\users\Émile\repo"),
            (r"C:\Users\Иван\repo", r"c:\users\Иван\repo"),
        ] {
            assert_eq!(windows_key(folder), name);
        }
    }

    #[test]
    fn settings_in_toml_1_1_are_read_as_codex_reads_them() {
        let lab = Lab::new();
        lab.answers("home/.codex", &[("repo", "trusted")]);
        let file = lab.at("home/.codex/config.toml");
        let good = std::fs::read_to_string(&file).unwrap();
        for newer in [r#"x = "\e[0m""#, "x = { a = 1,\n  b = 2 }"] {
            lab.config("home/.codex", &format!("{newer}\n{good}"));
            assert_eq!(lab.out("repo"), Vec::<String>::new(), "{newer}");
        }
    }

    /// Prevents: a start that waits for ever, or fills the memory.
    #[cfg(unix)]
    #[test]
    fn a_git_pipe_or_endless_file_is_not_read() {
        for kind in ["pipe", "endless"] {
            let lab = Lab::new();
            std::fs::create_dir_all(lab.at("odd/.codex")).unwrap();
            let git = lab.at("odd/.git");
            if kind == "pipe" {
                let git = std::ffi::CString::new(git.to_str().unwrap()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(git.as_ptr(), 0o600) }, 0);
            } else {
                std::os::unix::fs::symlink("/dev/zero", git).unwrap();
            }
            let (done, ended) = std::sync::mpsc::channel();
            let expected = lab.keys(&["odd"]);
            std::thread::spawn(move || done.send(lab.out("odd")));
            let out = ended.recv_timeout(std::time::Duration::from_secs(10));
            assert_eq!(out.as_ref(), Ok(&expected), "{kind}");
        }
    }

    #[test]
    fn what_the_entry_sets_in_codex_config_stays() {
        let mut lab = Lab::new();
        let repo = key(&lab.at("repo"));
        lab.set(CONFIG, String::new());
        let last = lab.env.len() - 1;
        let untrusted = json!({"trust_level": "untrusted"});
        for (given, projects) in [
            // The adapter takes an empty one as none.
            (json!(""), json!({&repo: untrusted})),
            (json!({"model": "x"}), json!({&repo: untrusted})),
            (
                json!({"projects": {"/x": {"trust_level": "trusted"}}}),
                json!({"/x": {"trust_level": "trusted"}, &repo: untrusted}),
            ),
            (
                json!({"projects": {&repo: {"trust_level": "trusted"}}}),
                json!({&repo: {"trust_level": "trusted"}}),
            ),
        ] {
            lab.env[last].1 = match given.as_str() {
                Some(text) => text.to_string(),
                None => given.to_string(),
            };
            let (_, config) = lab.look("repo");
            assert_eq!(config["projects"], projects, "{given}");
            assert_eq!(config["model"], given["model"], "{given}");
        }
        // One it can't be added to: no adapter is new enough.
        for odd in ["no json", "[]", r#"{"projects": []}"#] {
            lab.env[last].1 = odd.to_string();
            let refused = lab
                .look("repo")
                .0
                .check(Some(&agent(ADAPTER, Some("9.0.0"))));
            assert!(refused.unwrap_err().contains("`CODEX_CONFIG`"), "{odd}");
        }
    }

    #[test]
    fn only_an_adapter_from_2_18_0_on_opens_a_session_there() {
        let lab = Lab::new();
        let (mut folder, _) = lab.look("repo");
        let adapter = "@agentclientprotocol/codex-acp";
        for version in ["2.18.0", "2.18.1", "2.20.0-preview.1", "3.0.0"] {
            let said = folder.check(Some(&agent(adapter, Some(version))));
            assert!(said.unwrap().is_some(), "{version}");
        }
        for version in ["2.13.0", "2.17.1-preview.12", "2.18", "", "x.y.z"] {
            let said = folder.check(Some(&agent(adapter, Some(version))));
            assert!(said.is_err(), "{version}");
        }
        assert!(folder.check(Some(&agent(adapter, None))).is_err());
        // Another agent, and one that says nothing of itself.
        assert_eq!(
            folder.check(Some(&agent("OpenCode", Some("1.0")))),
            Ok(None)
        );
        assert_eq!(folder.check(None), Ok(None));
        folder.named = true;
        assert!(folder.check(None).is_err());
        lab.answers("home/.codex", &[("repo", "trusted")]);
        let (trusted, _) = lab.look("repo");
        assert_eq!(trusted.check(Some(&agent(adapter, None))), Ok(None));
    }

    #[test]
    fn the_adapter_is_known_by_its_command_or_its_package() {
        let lab = Lab::new();
        for (command, arg, named) in [
            ("/opt/bin/codex-acp", None, true),
            ("npx", Some(crate::builtin::CODEX_ACP), true),
            ("npx", Some("pi-acp@0.0.36"), false),
            ("codex.sh", None, false),
        ] {
            let args: Vec<String> = arg.map(str::to_string).into_iter().collect();
            let cwd = lab.at("repo");
            let spec = SpawnSpec {
                short: false,
                command,
                args: &args,
                env: &BTreeMap::new(),
                engine_url: None,
                iii_env: &[],
                session: None,
                path: None,
                cwd: &cwd,
                also: &[],
                checked: &crate::checked::Checked::unlooked(),
            };
            let folder = Folder::tell(&spec, &mut lab.env.clone());
            assert_eq!((folder.told, folder.named), (true, named), "{command}");
        }
    }
}
