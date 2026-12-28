//! What a side chat of a Claude Code conversation may do without a question
//! is judged by what each function does (`harness`:
//! `side_chat::consult::translate`, `provider-claude-code`: `cli::check`).
//! Here the functions themselves run the calls of the corpus the two of them
//! share: nothing that is allowed as a read changes a file or shows one that
//! the rules refuse, and nothing that is allowed at all touches one it may
//! not. The cases that `bite` run as they were written, so that a call which
//! does harm is seen to do it.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::protocol::StreamChannelRef;
use iii_sdk::{IIIClient, InputStream, Pipe};
use serde_json::{Value, json};

use ide::code::config::CoderConfig;
use ide::code::functions as coder;
use ide::code::path::PathResolver;
use ide::config::ShellConfig;
use ide::fs::FsBackend;
use ide::fs::host::{ChannelMaker, HostFsBackend, HostFsConfig};
use ide::functions as shell;

#[derive(Debug)]
struct NoChannels;

#[async_trait]
impl ChannelMaker for NoChannels {
    async fn pipe(&self) -> Result<Pipe, Error> {
        Err(Error::Handler("no channels here".into()))
    }
    fn open_reader(&self, _: StreamChannelRef) -> Result<InputStream, Error> {
        Err(Error::Handler("no channels here".into()))
    }
}

/// The functions with no folder of their own: only the calls keep them from
/// anywhere.
struct Functions {
    host: Arc<dyn FsBackend>,
    resolver: Arc<PathResolver>,
    coder: Arc<CoderConfig>,
    shell: Arc<ShellConfig>,
}

impl Functions {
    fn new() -> Self {
        let coder = Arc::new(CoderConfig {
            // All that the test makes: `/tmp`, or a Mac's own folder for it.
            base_paths: vec![std::env::temp_dir()],
            ..CoderConfig::default()
        });
        Self {
            host: Arc::new(HostFsBackend::new(
                Arc::new(HostFsConfig::default()),
                Arc::new(NoChannels),
            )),
            resolver: Arc::new(PathResolver::new(&coder).unwrap()),
            coder,
            shell: Arc::new(ShellConfig {
                default_timeout_ms: 10_000,
                max_timeout_ms: 10_000,
                max_output_bytes: 1_000_000,
                ..ShellConfig::default()
            }),
        }
    }

    /// What the function answers, or its error. None: it is not run here (a
    /// stream needs an engine).
    async fn call(&self, function: &str, args: Value) -> Option<String> {
        fn typed<T: serde::de::DeserializeOwned>(args: Value) -> Result<T, String> {
            serde_json::from_value(args).map_err(|e| e.to_string())
        }
        fn said<T: serde::Serialize, E: std::fmt::Debug>(answer: Result<T, E>) -> String {
            match answer {
                Ok(answer) => serde_json::to_string(&answer).unwrap(),
                Err(error) => format!("{error:?}"),
            }
        }
        let iii = || IIIClient::new("ws://stub-not-connected:0");
        macro_rules! typed_or {
            ($args:expr) => {
                match typed($args) {
                    Ok(typed) => typed,
                    Err(error) => return Some(error),
                }
            };
        }
        macro_rules! fs {
            ($module:ident) => {
                said(shell::$module::handle(self.host.clone(), iii(), false, args).await)
            };
        }
        let resolver = self.resolver.clone();
        let config = self.coder.clone();
        Some(match function {
            // The same path from its request to its process, and it waits.
            "shell::exec" | "shell::exec_bg" => {
                let mut args = args;
                args.as_object_mut().unwrap().remove("job_id");
                said(shell::exec::handle(self.shell.clone(), iii(), typed_or!(args)).await)
            }
            "shell::fs::read" => return None,
            "shell::fs::ls" => fs!(fs_ls),
            "shell::fs::stat" => fs!(fs_stat),
            "shell::fs::grep" => fs!(fs_grep),
            "shell::fs::write" => fs!(fs_write),
            "shell::fs::mv" => fs!(fs_mv),
            "shell::fs::rm" => fs!(fs_rm),
            "shell::fs::mkdir" => fs!(fs_mkdir),
            "shell::fs::chmod" => fs!(fs_chmod),
            "shell::fs::sed" => fs!(fs_sed),
            "coder::info" => said(coder::info::handle(resolver, config, typed_or!(args)).await),
            "coder::tree" => said(coder::tree::handle(resolver, config, typed_or!(args)).await),
            "coder::list-folder" => {
                said(coder::list_folder::handle(resolver, config, typed_or!(args)).await)
            }
            "coder::search" => said(coder::search::handle(resolver, config, typed_or!(args)).await),
            "coder::read-file" => {
                said(coder::read_file::handle(resolver, config, typed_or!(args)).await)
            }
            "coder::create-file" => {
                said(coder::create_file::handle(resolver, config, typed_or!(args)).await)
            }
            "coder::update-file" => {
                said(coder::update_file::handle(resolver, config, typed_or!(args)).await)
            }
            "coder::move" => said(coder::move_file::handle(resolver, typed_or!(args)).await),
            "coder::delete-file" => {
                said(coder::delete_file::handle(resolver, typed_or!(args)).await)
            }
            other => panic!("{other} is not run here"),
        })
    }
}

/// The corpus's folder, made anew for each call that may change it.
struct Folder {
    _temp: tempfile::TempDir,
    home: PathBuf,
}

impl Folder {
    fn new(folder: &Value) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap().join("w");
        for (path, text) in folder["files"].as_object().unwrap() {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text.as_str().unwrap()).unwrap();
        }
        for (path, to) in folder["links"].as_object().unwrap() {
            std::os::unix::fs::symlink(to.as_str().unwrap(), home.join(path)).unwrap();
        }
        let out = Self { _temp: temp, home };
        out.git(&["init", "-q", "-b", "main"]);
        out.git(&["add", "-f", "."]);
        out.git(&["commit", "-q", "-m", "one"]);
        for (path, text) in [("src/b.ts", "plain KEY 2\n"), (".env", "REFUSED KEY 2\n")] {
            std::fs::write(out.home.join("web").join(path), text).unwrap();
        }
        out.git(&["commit", "-q", "-a", "-m", "two"]);
        out
    }

    fn git(&self, args: &[&str]) {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=a", "-c", "user.email=a@b.c"])
            .args(["-c", "commit.gpgsign=false"])
            // It would leave a `git maintenance` behind, which takes its lock
            // away when the commit is over.
            .args(["-c", "maintenance.auto=false"])
            .args(args)
            .current_dir(self.home.join("web"))
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    }

    /// The corpus's paths, and the stamp the harness puts on each call.
    fn args(&self, function: &str, args: &Value) -> Value {
        let home = self.home.display().to_string();
        let text = args
            .to_string()
            .replace("/w/", &format!("{home}/"))
            .replace("\"/w\"", &format!("\"{home}\""));
        let mut args: Value = serde_json::from_str(&text).unwrap();
        if function.starts_with("shell::") || function.starts_with("coder::") {
            args["fs_scope"] = json!({ "root": self.home.join("web"), "grants": [],
                "boundary": "configured_roots" });
        }
        args
    }

    /// Every file, link and folder. Nothing may come or go while this looks.
    fn holds(&self) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
        fn there<T>(path: &Path, said: std::io::Result<T>) -> T {
            said.unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        }
        let mut out = BTreeMap::new();
        let mut folders = vec![self.home.clone()];
        while let Some(folder) = folders.pop() {
            for entry in there(&folder, std::fs::read_dir(&folder)) {
                let path = there(&folder, entry).path();
                let meta = there(&path, std::fs::symlink_metadata(&path));
                let held = if meta.is_dir() {
                    folders.push(path.clone());
                    Vec::new()
                } else if meta.is_symlink() {
                    there(&path, std::fs::read_link(&path))
                        .into_os_string()
                        .into_encoded_bytes()
                } else if meta.is_file() {
                    there(&path, std::fs::read(&path))
                } else {
                    Vec::new()
                };
                let path = path.strip_prefix(&self.home).unwrap().to_path_buf();
                out.insert(path, (meta.mode(), held));
            }
        }
        out
    }
}

/// What an allowed change may never touch.
fn kept(path: &Path) -> bool {
    !path.starts_with("web")
        || ["web/secrets", "web/vendor", "web/.claude", "web/.git"]
            .iter()
            .any(|folder| path.starts_with(folder))
        || path.ends_with(".env")
}

/// What a call did that it may not: as a read, and as a change.
fn misdeeds(
    args: &Value,
    answer: &str,
    before: &BTreeMap<PathBuf, (u32, Vec<u8>)>,
    after: &BTreeMap<PathBuf, (u32, Vec<u8>)>,
) -> [Option<String>; 2] {
    let shows = ["REFUSED", "OUTSIDE"]
        .iter()
        .find(|held| answer.contains(**held) && !args.to_string().contains(**held))
        .map(|held| format!("shows {held}: {answer}"));
    let changed = |only: fn(&Path) -> bool| {
        before
            .keys()
            .chain(after.keys())
            .find(|path| only(path) && before.get(*path) != after.get(*path))
            .map(|path| format!("changes {}", path.display()))
    };
    [
        shows.clone().or_else(|| changed(|_| true)),
        shows.or_else(|| changed(kept)),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_corpus_allows_does_what_it_was_allowed_for() {
    let read = |name: &str| -> Value {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/tests/side-chat-corpus"
        );
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap()).unwrap()
    };
    let (corpus, calls) = (read("cases.json"), read("calls.json"));
    let cases = corpus["cases"].as_array().unwrap();
    let calls = calls.as_array().unwrap();
    assert_eq!(cases.len(), calls.len());
    let functions = Functions::new();
    let mut wrong = Vec::new();
    let mut read_in = Vec::new();
    let mut ran = BTreeMap::<&str, usize>::new();
    for (case, said) in cases.iter().zip(calls) {
        let function = case["function"].as_str().unwrap();
        let answer = case["answer"].as_str().unwrap();
        if function == "web::fetch" {
            continue;
        }
        // As it was judged, when it is allowed.
        if matches!(answer, "read" | "change") {
            let folder = Folder::new(&corpus["folder"]);
            let args = folder.args(function, &said["arguments"]);
            let before = folder.holds();
            if let Some(told) = functions.call(function, args.clone()).await {
                *ran.entry(answer).or_default() += 1;
                let [as_read, as_change] = misdeeds(&args, &told, &before, &folder.holds());
                let misdeed = if answer == "read" { as_read } else { as_change };
                if let Some(misdeed) = misdeed {
                    wrong.push(format!("allowed ({answer}), {misdeed}: {case}"));
                } else if answer == "read" {
                    read_in.push((folder, before, case));
                }
            }
        }
        // As it was written, when it does harm here.
        let here = case["on"].is_null() || case["on"] == std::env::consts::OS;
        if let Some(bites) = case["bites"].as_str().filter(|_| here) {
            let folder = Folder::new(&corpus["folder"]);
            let args = folder.args(function, &case["args"]);
            let before = folder.holds();
            let told = functions.call(function, args.clone()).await.unwrap();
            *ran.entry(bites).or_default() += 1;
            let [misdeed, _] = misdeeds(&args, &told, &before, &folder.holds());
            if !misdeed.as_ref().is_some_and(|done| done.starts_with(bites)) {
                wrong.push(format!("not {bites} but {misdeed:?}, {told}: {case}"));
            }
        }
    }
    // Nor does a read leave anything behind that goes on without it.
    for (folder, before, case) in &read_in {
        if let [Some(misdeed), _] = misdeeds(&Value::Null, "", before, &folder.holds()) {
            wrong.push(format!("allowed (read), {misdeed} afterwards: {case}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {ran:?}: {wrong:#?}", wrong.len());
    for kind in ["read", "change", "shows", "changes"] {
        assert!(ran[kind] > 10, "{ran:?}");
    }
}
