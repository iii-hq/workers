//! Agents that come from npm. npm does the work, held to what a person can
//! say yes to: it writes down every package with its checksum before they
//! look, and installs exactly that after. It runs nothing of a package, has
//! none of the person's own settings, so none of their tokens either, and
//! gets to npm's registry only.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::time::{Instant, interval};

use super::bring::{Arrived, DOWNLOAD_TIME, MAX_DOWNLOAD, Unfinished, private_folder};
use super::page::Program;
use super::seal::Seal;
use super::unpack::{self, Limits};
use super::{Package, Platform, check};
use crate::agent_path::build;
use crate::process::{child_env, is_executable, read_output, start_quiet};

mod lock;
mod space;
mod way;

use lock::{Brings, Computer};
use space::Space;
use way::{REGISTRY, Way};

const LOCK: &str = "package-lock.json";
/// To write down what comes along. npm asks for each package.
const LOCK_TIME: Duration = Duration::from_secs(3 * 60);
const MAX_ASKED: u64 = 200 << 20;
/// For what npm unpacks to look inside, before anybody said yes.
const MAX_LOOKED_AT: u64 = 1 << 30;
const NODE_TIME: Duration = Duration::from_secs(10);
const TOO_MUCH: &str = "It unpacks to more than iii takes.";
const TICK: Duration = Duration::from_millis(200);

/// A command nobody has, so that npm can't fetch with git: a version of npm
/// that doesn't know `--allow-git` would, and git goes its own ways.
const NO_GIT: &str = "/nowhere/no-git-for-npm";

/// What the page says about an agent from npm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FromNpm {
    /// The package and its exact version.
    pub package: String,
    /// How many packages npm downloads for this computer, itself among them.
    pub packages: usize,
    /// How many of them want to run something while they are installed. iii
    /// doesn't let them.
    pub scripts: usize,
    /// The SHA-256 of the list of all packages with their checksums.
    pub list: String,
}

/// npm's list of what one package brings.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Locked {
    package: Package,
    /// The lock file, as npm wrote it.
    text: String,
    brings: Brings,
}

impl Locked {
    pub(super) fn is_for(&self, package: &Package) -> bool {
        self.package == *package
    }

    pub(super) fn address(&self) -> &str {
        &self.brings.address
    }

    /// None for a library.
    pub(super) fn command(&self) -> Option<&str> {
        self.brings.command.as_deref()
    }

    /// The optional packages npm couldn't get when it wrote the list.
    pub(super) fn missing(&self) -> impl Iterator<Item = &str> {
        self.brings.missing.iter().map(String::as_str)
    }

    pub(super) fn identity(&self) -> super::updates::NpmIdentity {
        super::updates::NpmIdentity {
            bin: self.brings.bin.clone(),
            scripts: self.brings.scripts.clone(),
            hooks: None,
        }
    }

    /// The lock only counts packages. A package that already has an
    /// install script can add a second one. Read them without running them.
    pub(super) async fn hooks(&self, files: PathBuf) -> Option<BTreeSet<String>> {
        let manifests = self.brings.manifests.clone();
        tokio::task::spawn_blocking(move || {
            let mut hooks = BTreeSet::new();
            let root = files.canonicalize().ok()?;
            for at in manifests {
                let file = root.join(&at).join("package.json").canonicalize().ok()?;
                if !file.starts_with(&root) || !file.is_file() {
                    return None;
                }
                let text = read(&file, lock::MAX_LOCK).ok()?;
                let package: serde_json::Value = serde_json::from_str(&text).ok()?;
                let package = package.as_object()?;
                let Some(scripts) = package.get("scripts") else {
                    continue;
                };
                let scripts = scripts.as_object()?;
                for name in ["preinstall", "install", "postinstall"] {
                    if let Some(script) = scripts.get(name) {
                        let value = serde_json::to_vec(&(&at, name, script.as_str()?)).ok()?;
                        hooks.insert(format!("{:x}", Sha256::digest(value)));
                    }
                }
            }
            Some(hooks)
        })
        .await
        .ok()?
    }

    pub(super) fn shown(&self) -> FromNpm {
        FromNpm {
            package: format!("{}@{}", self.package.name, self.package.version),
            packages: self.brings.comes.len(),
            scripts: self.brings.scripts.len(),
            list: format!("{:x}", Sha256::digest(&self.text)),
        }
    }
}

/// The npm of this computer.
pub(super) struct Npm {
    program: PathBuf,
    /// Its own folder first, where its `node` is.
    path: String,
}

impl Npm {
    /// The npm an agent would find on `agent_path`.
    pub(super) fn find(agent_path: Option<&str>) -> Option<Self> {
        let folder = std::env::split_paths(agent_path?)
            .find(|folder| folder.is_absolute() && is_executable(&folder.join("npm")))?;
        Some(Self {
            program: folder.join("npm"),
            path: build(folder.to_str(), agent_path, &[])?,
        })
    }

    /// Writes down what `package` brings. npm asks for descriptions only,
    /// but for a package that carries others inside: it has to look into
    /// that one. All of it is in a folder that goes again.
    pub(super) async fn lock(&self, package: &Package) -> Result<Locked, String> {
        let failed = |e: std::io::Error| format!("Could not make a folder for npm: {e}.");
        let work = tempfile::tempdir().map_err(failed)?;
        let files = work.path().join("files");
        private_folder(&files).map_err(failed)?;
        fs::write(files.join("package.json"), wants(package)).map_err(failed)?;
        let job = Job {
            what: &["install", "--package-lock-only"],
            files: &files,
            beside: work.path(),
            max: MAX_ASKED,
            limits: Limits {
                bytes: MAX_LOOKED_AT,
                time: LOCK_TIME,
                ..Limits::default()
            },
        };
        self.run(job, &|_| {}).await?;
        let text = read(&files.join(LOCK), lock::MAX_LOCK)
            .map_err(|e| format!("npm didn't say what comes along: {e}."))?;
        Ok(Locked {
            brings: lock::read(&text, package, &self.computer(work.path()).await)?,
            package: package.clone(),
            text,
        })
    }

    /// Installs what is written down in `locked`, beside the folder `program`
    /// is meant for. npm holds every package against its checksum.
    pub(super) async fn bring(
        &self,
        program: &Program,
        locked: &Locked,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Arrived, String> {
        let beside = Path::new(&program.folder).parent();
        let new = Unfinished::new(beside.ok_or("It has no folder to go to.")?)?;
        let files = new.files();
        let failed = |e: std::io::Error| format!("Could not make a folder for npm: {e}.");
        private_folder(&files).map_err(failed)?;
        fs::write(files.join("package.json"), wants(&locked.package)).map_err(failed)?;
        fs::write(files.join(LOCK), &locked.text).map_err(failed)?;
        let job = Job {
            what: &["ci"],
            files: &files,
            beside: new.at(),
            max: MAX_DOWNLOAD,
            limits: Limits {
                time: DOWNLOAD_TIME,
                ..Limits::default()
            },
        };
        self.run(job, progress).await?;
        let (brings, text) = (locked.brings.clone(), locked.text.clone());
        let sealed = tokio::task::spawn_blocking(move || {
            // `npm ci` only reads it. One that wrote another installed
            // something else than the page showed.
            if read(&files.join(LOCK), lock::MAX_LOCK).ok().as_ref() != Some(&text) {
                return Err("npm installed something else than the page showed.".to_string());
            }
            // One it could not fetch, or that arrived as something else, npm
            // leaves out without a word when it is an optional one.
            let is_there = |at: &&String| files.join(at).join("package.json").is_file();
            if let Some(at) = brings.comes.iter().find(|at| !is_there(at)) {
                let name = at.rsplit("node_modules/").next().unwrap_or(at);
                return Err(format!(
                    "One of its packages, {name}, didn't arrive as published, or isn't for this version of Node."
                ));
            }
            unpack::complete(&files, brings.command.as_deref())?;
            Seal::of(&files).map_err(|e| format!("Could not read the program: {e}."))
        });
        let seal = sealed.await.map_err(|e| e.to_string())??;
        Ok(Arrived { new, seal })
    }

    /// The computer as npm's own Node sees it, else as the worker does.
    async fn computer(&self, at: &Path) -> Computer {
        let ask = ["-p", "process.platform + ' ' + process.arch"];
        let env = env_with(&self.path, &BTreeMap::new());
        let said = read_output(Path::new("node"), &ask, &env, at, 1024, NODE_TIME, "").await;
        let said = said.unwrap_or_default();
        let (os, cpu) = match said.split_whitespace().collect::<Vec<_>>()[..] {
            [os, cpu] => (os.to_string(), cpu.to_string()),
            _ => (npm_s(std::env::consts::OS), npm_s(std::env::consts::ARCH)),
        };
        let musl = Platform::here().is_some_and(Platform::is_musl);
        let libc = if musl { "musl" } else { "glibc" };
        Computer {
            libc: (os == "linux").then(|| libc.to_string()),
            os,
            cpu,
        }
    }

    /// Runs npm once. An error holds what it said, for the person.
    async fn run(
        &self,
        job: Job<'_>,
        progress: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("Could not start npm: {e}.");
        let way = Way::open().await?;
        // Two files: npm takes one for both kinds of settings for a mistake.
        let mut own = BTreeMap::new();
        for name in ["userconfig", "globalconfig"] {
            let file = job.beside.join(name);
            File::create(&file).map_err(failed)?;
            own.insert(format!("npm_config_{name}"), file.display().to_string());
        }
        // All it writes is in one place, which is measured and goes again.
        for (name, folder) in [("npm_config_cache", "cache"), ("TMPDIR", "temporary")] {
            let folder = job.beside.join(folder);
            private_folder(&folder).map_err(failed)?;
            own.insert(name.into(), folder.display().to_string());
        }
        let env = env_with(&self.path, &own);
        let mut args: Vec<String> = job.what.iter().map(|arg| arg.to_string()).collect();
        args.extend(settings(&way.address()));

        let said = job.beside.join("said");
        let to = File::create(&said).map_err(failed)?;
        // Dropped before the folder goes, and npm ends with it.
        let mut npm = start_quiet(&self.program, &args, &env, job.files, to).map_err(failed)?;
        let until = Instant::now() + job.limits.time;
        let mut space = Space::new(job.beside, job.limits);
        let mut tick = interval(TICK);
        let mut told = 0;
        let mut tell = |came: u64| {
            progress(came - told);
            told = came;
        };
        let ends = npm.wait();
        tokio::pin!(ends);
        let exit = loop {
            tokio::select! {
                exit = &mut ends => break exit,
                _ = tick.tick() => {
                    let came = way.came();
                    tell(came);
                    if came > job.max {
                        return Err("The download is larger than iii takes.".into());
                    }
                    if space.is_over().await {
                        return Err(TOO_MUCH.into());
                    }
                    if Instant::now() > until {
                        return Err("npm took too long.".into());
                    }
                }
            }
        };
        tell(way.came());
        if exit.code != Some(0) {
            return Err(format!("npm couldn't do it. {}", why(&said)));
        }
        match space.is_over_now().await {
            true => Err(TOO_MUCH.into()),
            false => Ok(()),
        }
    }
}

/// What every agent gets of the worker's environment, with this `PATH`, and
/// `own`.
pub(super) fn env_with(path: &str, own: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let parent = |name: &str| match name {
        "PATH" => Some(path.to_string()),
        _ => std::env::var(name).ok(),
    };
    child_env(&parent, own, None, &[], None, &[])
}

struct Job<'a> {
    what: &'a [&'a str],
    /// Where the package file is.
    files: &'a Path,
    /// For what npm needs itself.
    beside: &'a Path,
    /// At most this many bytes from the registry.
    max: u64,
    /// Of what it puts on the disk, in `beside`, and how long it may take.
    limits: Limits,
}

/// npm's word for a system or a processor.
fn npm_s(name: &str) -> String {
    match name {
        "macos" => "darwin",
        "windows" => "win32",
        "x86_64" => "x64",
        "aarch64" => "arm64",
        same => same,
    }
    .to_string()
}

/// The package file of a folder that needs only `package`.
fn wants(package: &Package) -> String {
    let needs = json!({ package.name.as_str(): package.version });
    json!({"private": true, "dependencies": needs}).to_string()
}

/// On the command line, where they win over npm's own settings file.
fn settings(proxy: &str) -> Vec<String> {
    vec![
        "--ignore-scripts".into(),
        "--include=optional".into(),
        format!("--registry=https://{REGISTRY}/"),
        format!("--proxy={proxy}"),
        format!("--https-proxy={proxy}"),
        "--noproxy=".into(),
        "--strict-ssl".into(),
        format!("--git={NO_GIT}"),
        "--allow-git=none".into(),
        "--no-global".into(),
        "--no-workspaces".into(),
        // It would send the list of packages.
        "--no-audit".into(),
        "--no-fund".into(),
        "--no-update-notifier".into(),
        "--loglevel=error".into(),
        "--fetch-retries=1".into(),
    ]
}

/// The first of what npm said, without the word it puts before each line.
fn why(said: &Path) -> String {
    let mut text = Vec::new();
    let read = File::open(said).and_then(|file| file.take(16 * 1024).read_to_end(&mut text));
    if let Err(error) = read {
        return format!("What it said can't be read: {error}.");
    }
    let text = String::from_utf8_lossy(&text);
    let lines = text.lines().filter_map(|line| {
        let line = line
            .strip_prefix("npm error")
            .or_else(|| line.strip_prefix("npm ERR!"))?;
        // Its code, such as `code E404`, says nothing to a person.
        Some(line.trim()).filter(|line| !line.is_empty() && !line.starts_with("code "))
    });
    let lines: Vec<&str> = lines.take(2).collect();
    match lines.is_empty() {
        true => "It didn't say why.".into(),
        false => format!("It said: {}", check::shown(&lines.join(" "), 400)),
    }
}

fn read(file: &Path, max: usize) -> std::io::Result<String> {
    let mut text = String::new();
    let mut file = File::open(file)?.take(max as u64 + 1);
    match file.read_to_string(&mut text)? {
        read if read > max => Err(std::io::Error::other("the list is too long")),
        _ => Ok(text),
    }
}

#[cfg(all(test, unix))]
mod tests;
