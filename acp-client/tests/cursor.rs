#![cfg(all(feature = "test-fixtures", unix))]
//! Signing in to Cursor, the whole way: this worker, its adapter as it is
//! built, a stand-in for Cursor's library and a made-up `secrets` worker. It
//! needs a Node.js, as the build does. No account and no network.

mod support;

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use acp_client::agent_path::PathSources;
use acp_client::config::RawConfig;
use acp_client::manager::{AgentRow, Manager, ManagerOptions};
use acp_client::probe::ProbeTimings;
use acp_client::registry::fetch::{Fetch, Seen};
use acp_client::registry::install::{Latest, Step};
use acp_client::registry::own::OWN;
use acp_client::registry::shelf::{Place, ShowRequest};
use acp_client::runtime::RunTimings;
use acp_client::sign_in::{Phase, SignInState, SignInTimings};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use support::{FakeHost, fast_run};
use tokio::sync::mpsc;

const ID: &str = "grok-build-cursor";
const AGENT: &str = "reg-grok-build-cursor";
const HARNESS: &str = "acp-reg-grok-build-cursor";
const SECRET: &str = "ACP_CLIENT_CURSOR_KEY";
const KEY: &str = "crsr_made_up_key_0123456789";
const NEWER: &str = "crsr_made_up_newer_9876543210";
const VALID: &str = "The key stays valid at Cursor until it runs out, or until you delete it on https://grok.com/dashboard/api-keys.";
const HOW: &str = "Sign in from this harness's settings (Sign in to Cursor in your browser)";

/// What the stand-in does: `good` has the keys Cursor takes, `go` ends a
/// sign-in with a key or a refusal, `release` ends a turn that waits.
const SCRIPT: &str = r#"
import { existsSync, readFileSync } from 'node:fs'
const at = (name) => new URL(name, import.meta.url)
const read = (name) => (existsSync(at(name)) ? readFileSync(at(name), 'utf8') : '')
const until = async (name) => {
  while (!read(name)) await new Promise((done) => setTimeout(done, 20))
  return read(name)
}
const check = ({ errors, apiKey }) => {
  if (!read('good').split('\n').includes(apiKey)) throw new errors.AuthenticationError('Invalid API key')
}
export const models = (given) => {
  check(given)
  if (read('down')) throw new given.errors.NetworkError('Service unavailable')
  return [{ id: 'auto', displayName: 'Auto' }, { id: 'big-1', displayName: 'Big' }]
}
export const login = async ({ errors }) => {
  const said = await until('go')
  if (said === 'no') throw new errors.AuthenticationError('Login timed out')
  return { apiKey: said }
}
export const turn = async (given) => {
  check(given)
  if (given.message.includes('wait')) await until('release')
  await given.tell({ type: 'text-delta', text: 'Hello.' })
}
"#;

/// All this process logs, down to the last detail.
static LOGS: LazyLock<Arc<Mutex<Vec<u8>>>> = LazyLock::new(|| {
    let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
    let to = logs.clone();
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || Log(to.clone()))
        .try_init();
    logs
});

struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The public list, with nobody on it.
struct Nobody;

#[async_trait::async_trait]
impl Fetch for Nobody {
    async fn get(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        Ok(json!({"agents": []}).to_string().into_bytes())
    }

    async fn look(&self, _: &str) -> Result<Seen, String> {
        Err("nothing is there".into())
    }

    async fn save(
        &self,
        _: &str,
        _: u64,
        _: mpsc::Sender<Vec<u8>>,
        _: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<Seen, String> {
        Err("nothing is there".into())
    }
}

/// The folder of the Node on the PATH. A script in its place could need more
/// of an environment than an agent gets.
fn node() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let real = |folder: &PathBuf| {
        let program = std::fs::read(folder.join("node"));
        program.is_ok_and(|bytes| !bytes.starts_with(b"#!"))
    };
    let found = std::env::split_paths(&path).find(real);
    found.expect("a Node.js on the PATH")
}

/// `support::eventually`, for what takes a real Node or two.
async fn soon<F: Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn hash(key: &str) -> String {
    format!("{:x}", Sha256::digest(key))
}

fn refusal(code: &str) -> String {
    format!("remote error ({code}): not now")
}

struct Desk {
    host: Arc<FakeHost>,
    worker: Arc<Manager>,
    /// The project's data.
    data: tempfile::TempDir,
    /// A made-up npm, and the stand-in with its script.
    away: tempfile::TempDir,
    /// What the `secrets` worker has.
    secret: Arc<Mutex<Option<String>>>,
}

impl Desk {
    /// A worker with the library installed, and nobody signed in.
    async fn new() -> Desk {
        Desk::with(Duration::from_secs(30)).await
    }

    async fn with(whole: Duration) -> Desk {
        LazyLock::force(&LOGS);
        let (data, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        put_library(away.path());
        let host = FakeHost::new();
        let full = json!({"settings": {"mode": "full"}, "source": "stored"});
        host.answer("approval::get-settings", full);
        let secret = has_secrets(&host);
        let node = node();
        let path = [away.path(), &node, Path::new("/usr/bin"), Path::new("/bin")];
        let path = std::env::join_paths(path).unwrap();
        let options = ManagerOptions {
            registry: Place {
                fetch: Some(Arc::new(Nobody)),
                folder: Some(data.path().to_path_buf()),
                own: OWN,
                signer: None,
                fresh: Some(Duration::ZERO),
                retry: Some(Duration::from_millis(50)),
            },
            paths: PathSources {
                worker: Some(path.into_string().unwrap()),
                ..PathSources::default()
            },
            sign_in: SignInTimings {
                whole,
                kept: Duration::from_secs(30),
                status_wait: Duration::from_millis(500),
                ready_every: Duration::from_secs(30),
            },
            // A real Node starts here, on a computer that may be busy.
            probe: ProbeTimings {
                usage_wait: Duration::from_millis(200),
                ..ProbeTimings::default()
            },
            run: RunTimings {
                rpc: Duration::from_secs(30),
                resume: Duration::from_secs(30),
                stop_grace: Duration::from_secs(3),
                turn_idle: Some(Duration::from_secs(60)),
                ..fast_run()
            },
            ..ManagerOptions::default()
        };
        let worker = Manager::new(host.clone(), options);
        worker.apply_config(RawConfig::from_value(&json!({}))).await;
        let desk = Desk {
            host,
            worker,
            data,
            away,
            secret,
        };
        desk.install().await;
        desk
    }

    async fn install(&self) {
        let show: ShowRequest = serde_json::from_value(json!({"id": ID})).unwrap();
        let page = self.worker.registry_show(show).await.unwrap();
        assert_eq!(page.refusal, None);
        let yes = json!({"id": ID, "fingerprint": page.fingerprint});
        let yes = serde_json::from_value(yes).unwrap();
        self.worker.registry_install(yes).await.unwrap();
        soon("the library is installed", || async {
            match self.worker.registry_status(ID) {
                Latest::Known(progress) => {
                    assert!(progress.step != Step::Failed, "{progress:?}");
                    progress.step == Step::Done
                }
                unknown => panic!("{unknown:?}"),
            }
        })
        .await;
        let agents = self.worker.registry_installed().await.unwrap().agents;
        let new = agents[0].new.as_ref().expect("one waits to be seen");
        let seen = json!({"id": ID, "fingerprint": new.fingerprint});
        let seen = serde_json::from_value(seen).unwrap();
        self.worker.registry_seen(seen).await.unwrap();
        self.worker.probe(AGENT).await.unwrap();
    }

    /// Writes one of the script's files.
    fn says(&self, name: &str, text: &str) {
        std::fs::write(self.away.path().join(name), text).unwrap();
    }

    /// Cursor takes these keys, and no other.
    fn takes(&self, keys: &[&str]) {
        self.says("good", &keys.join("\n"));
    }

    fn kept(&self) -> Option<String> {
        self.secret.lock().unwrap().clone()
    }

    /// What the stand-in was asked, those of `call`.
    fn asked(&self, call: &str) -> Vec<Value> {
        let file = std::fs::read_to_string(self.away.path().join("calls.ndjson"));
        let lines = file.unwrap_or_default();
        let calls = lines
            .lines()
            .map(|line| serde_json::from_str(line).unwrap());
        calls.filter(|c: &Value| c["call"] == call).collect()
    }

    async fn row(&self) -> AgentRow {
        let mut rows = self.worker.list().await.agents.into_iter();
        rows.find(|row| row.agent == AGENT).unwrap()
    }

    async fn until(&self, first: SignInState, done: fn(&SignInState) -> bool) -> SignInState {
        let deadline = Instant::now() + Duration::from_secs(40);
        let mut state = first;
        while !done(&state) {
            assert!(Instant::now() < deadline, "timed out at {state:?}");
            let status = self.worker.sign_in_status(&state.id, state.version, None);
            state = status.await.unwrap();
            assert!(!format!("{state:?}").contains("crsr_"), "{state:?}");
        }
        state
    }

    /// Begins a sign-in, up to the link.
    async fn begin(&self) -> SignInState {
        let _ = std::fs::remove_file(self.away.path().join("go"));
        let started = self.worker.sign_in_start(AGENT, None).await.unwrap();
        self.until(started, |s| s.secret.is_some()).await
    }

    /// A sign-in at whose end Cursor says `said`.
    async fn sign_in(&self, said: &str) -> SignInState {
        let waiting = self.begin().await;
        self.says("go", said);
        self.until(waiting, ended).await
    }

    async fn send(&self, turn: &str, text: &str) {
        self.send_in(turn, text, None).await;
    }

    async fn send_in(&self, turn: &str, text: &str, model: Option<&str>) {
        let mut payload = json!({
            "session_id": "s1", "turn_id": turn, "harness": HARNESS,
            "cwd": self.data.path().display().to_string(),
            "message": {"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 0},
            "user_entry_id": format!("e_{turn}_user"),
        });
        if let Some(model) = model {
            payload["model"] = json!(model);
        }
        let id = format!("{HARNESS}::harness::turn");
        self.host.invoke(&id, payload).await.unwrap();
    }

    /// The report a turn ended with.
    async fn end(&self, turn: &str) -> Value {
        let end = || {
            let mut reports = self.host.reports("s1").into_iter();
            reports.find(|r| r["turn_id"] == turn && r["kind"] == "completed")
        };
        soon(&format!("turn {turn} ended"), || async { end().is_some() }).await;
        end().unwrap()
    }

    /// `key` is in nothing iii wrote, called, told or logged; only the
    /// `secrets` worker got it.
    fn nowhere(&self, key: &str) {
        for (function, payload) in self.host.calls() {
            let has = payload.to_string().contains(key);
            assert!(!has || function == "secrets::compare-and-set", "{function}");
        }
        let logs = LOGS.lock().unwrap().clone();
        assert!(!logs.is_empty());
        assert!(!String::from_utf8_lossy(&logs).contains(key), "in the logs");
        let mut folders = vec![self.data.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let text = std::fs::read(&path).unwrap();
                let text = String::from_utf8_lossy(&text);
                assert!(!text.contains(key), "{}", path.display());
            }
        }
        for opened in self.asked("create").iter().chain(&self.asked("resume")) {
            assert_eq!(opened["keyOutside"], false, "{opened}");
        }
    }
}

impl Drop for Desk {
    /// Read-only folders would stay behind.
    fn drop(&mut self) {
        let mut open = std::process::Command::new("chmod");
        let _ = open.args(["-R", "u+rwX"]).arg(self.data.path()).status();
    }
}

fn ended(state: &SignInState) -> bool {
    matches!(state.state, Phase::Done | Phase::Failed | Phase::Cancelled)
}

fn why(state: &SignInState) -> String {
    assert_eq!(state.state, Phase::Failed, "{state:?}");
    state.secret.clone().unwrap().message.unwrap()
}

/// npm brings a library that leads to the stand-in, which stays outside what
/// was installed: it writes down what it is asked.
fn put_library(away: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("cursor/tests/stand-in");
    let stand_in = away.join("node_modules/@cursor/sdk");
    let library = away.join("library");
    std::fs::create_dir_all(&stand_in).unwrap();
    std::fs::create_dir_all(&library).unwrap();
    for file in ["index.js", "sqlite.js"] {
        std::fs::copy(from.join(file), stand_in.join(file)).unwrap();
        let leads = format!("export * from 'file://{}'\n", stand_in.join(file).display());
        std::fs::write(library.join(file), leads).unwrap();
    }
    std::fs::write(stand_in.join("package.json"), r#"{"type": "module"}"#).unwrap();
    let manifest = json!({"name": "@cursor/sdk", "version": "1.7.0", "type": "module",
        "exports": {".": "./index.js", "./sqlite": "./sqlite.js"}});
    std::fs::write(library.join("package.json"), manifest.to_string()).unwrap();
    std::fs::write(away.join("script.mjs"), SCRIPT).unwrap();

    let lock = json!({"lockfileVersion": 3, "packages": {
        "": {"dependencies": {"@cursor/sdk": "1.7.0"}},
        "node_modules/@cursor/sdk": {"version": "1.7.0",
            "integrity": format!("sha512-{}==", "A".repeat(86)),
            "resolved": "https://registry.npmjs.org/@cursor/sdk/-/sdk-1.7.0.tgz"}}});
    std::fs::write(away.join("lock"), lock.to_string()).unwrap();
    let at = away.display();
    let npm = format!(
        "#!/bin/sh\ncase \"$1\" in\ninstall) cp '{at}/lock' package-lock.json ;;\nci) mkdir -p node_modules/@cursor && cp -R '{at}/library' node_modules/@cursor/sdk ;;\nesac\n"
    );
    std::fs::write(away.join("npm"), npm).unwrap();
    let runs = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(away.join("npm"), runs).unwrap();
}

/// A `secrets` worker with nothing in it, which keeps its rules for a worker
/// that comes without the person's token.
fn has_secrets(host: &FakeHost) -> Arc<Mutex<Option<String>>> {
    let kept: Arc<Mutex<Option<String>>> = Arc::default();
    host.answer("secrets::status", json!({"key": {"ok": true}}));
    let secret = kept.clone();
    host.answer_with("secrets::get", move |asked| {
        assert_eq!(asked, &json!({"name": SECRET}));
        let there = secret.lock().unwrap().is_some();
        Ok(match there {
            true => json!({"name": SECRET, "consumers": ["acp-client"], "hint": "crsr…"}),
            false => Value::Null,
        })
    });
    let secret = kept.clone();
    host.answer_with("secrets::resolve", move |asked| {
        assert_eq!(asked, &json!({"ref": format!("secret://{SECRET}")}));
        let value = secret.lock().unwrap().clone();
        let value = value.ok_or(refusal("SECRET_NOT_FOUND"))?;
        Ok(json!({"name": SECRET, "value": value}))
    });
    let secret = kept.clone();
    host.answer_with("secrets::compare-and-set", move |asked| {
        assert_eq!(asked["name"], SECRET);
        assert_eq!(asked["consumers"], json!(["acp-client"]));
        let mut secret = secret.lock().unwrap();
        let swapped = asked["expected"].as_str() == secret.as_deref();
        if swapped {
            *secret = asked["value"].as_str().map(str::to_string);
        }
        Ok(json!({"swapped": swapped}))
    });
    let secret = kept.clone();
    host.answer_with("secrets::delete", move |asked| {
        assert_eq!(asked, &json!({"name": SECRET}));
        let gone = secret.lock().unwrap().take();
        gone.ok_or(refusal("SECRET_FORBIDDEN"))?;
        Ok(json!({"deleted": true}))
    });
    kept
}

#[tokio::test]
async fn a_sign_in_keeps_the_key_and_every_process_gets_it() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    let row = desk.row().await;
    assert_eq!((row.state.as_str(), row.can_sign_in), ("sign_in", true));
    let needs = format!("Grok Build (Cursor) needs you to sign in to Cursor. {HOW}");
    assert_eq!(row.detail, Some(needs.clone()));
    desk.send("t0", "hi").await;
    let end = desk.end("t0").await;
    assert_eq!(
        (&end["status"], &end["reason"]),
        (&json!("failed"), &json!(needs))
    );

    let waiting = desk.begin().await;
    assert_eq!(waiting.state, Phase::Waiting);
    let shown = waiting.secret.clone().unwrap();
    assert_eq!(
        shown.url.as_deref(),
        Some("https://cursor.example/login?one=time")
    );
    assert!(
        shown
            .message
            .unwrap()
            .starts_with("Sign in to Cursor with this link")
    );
    assert_eq!(desk.kept(), None);
    desk.says("go", KEY);
    let end = desk.until(waiting, ended).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert_eq!(desk.kept().as_deref(), Some(KEY));
    let row = desk.row().await;
    assert_eq!((row.state.as_str(), row.can_sign_out), ("ready", true));

    desk.send("t1", "hi").await;
    assert_eq!(desk.end("t1").await["status"], "completed");
    desk.worker.probe(AGENT).await.unwrap();
    let opened = desk.asked("create");
    // The probe after the sign-in, the chat, and the probe just now.
    assert_eq!(opened.len(), 3);
    assert!(opened.iter().all(|o| o["key"] == hash(KEY)), "{opened:?}");
    desk.nowhere(KEY);
}

#[tokio::test]
async fn after_a_new_sign_in_a_turn_ends_with_the_old_key_and_the_next_has_the_new_one() {
    let desk = Desk::new().await;
    desk.takes(&[KEY, NEWER]);
    desk.sign_in(KEY).await;
    desk.send("t1", "wait").await;
    soon("the turn runs", || async { desk.asked("send").len() == 1 }).await;
    assert_eq!(desk.sign_in(NEWER).await.state, Phase::Done);
    assert_eq!(desk.kept().as_deref(), Some(NEWER));
    desk.says("release", "now");
    assert_eq!(desk.end("t1").await["status"], "completed");
    desk.send("t2", "hi").await;
    assert_eq!(desk.end("t2").await["status"], "completed");
    // The same chat, in a process of its own.
    let again = desk.asked("resume");
    assert_eq!(again.len(), 1);
    assert_eq!(again[0]["key"], hash(NEWER));
    for key in [KEY, NEWER] {
        desk.nowhere(key);
    }
}

#[tokio::test]
async fn a_sign_in_that_is_cancelled_or_refused_keeps_nothing() {
    let desk = Desk::new().await;
    let waiting = desk.begin().await;
    let end = desk.worker.sign_in_cancel(&waiting.id).await.unwrap();
    assert_eq!(end.state, Phase::Cancelled);
    assert_eq!(desk.asked("login stopped").len(), 1);
    assert_eq!(why(&desk.sign_in("no").await), "Login timed out");
    assert_eq!(desk.kept(), None);
    assert_eq!(desk.row().await.state, "sign_in");
}

#[tokio::test]
async fn a_sign_in_nobody_finishes_ends_by_itself() {
    let desk = Desk::with(Duration::from_secs(8)).await;
    let waiting = desk.begin().await;
    let end = desk.until(waiting, ended).await;
    assert_eq!(why(&end), "The sign-in took longer than 8 seconds.");
    assert_eq!(desk.asked("login stopped").len(), 1);
    assert_eq!(desk.kept(), None);
}

#[tokio::test]
async fn without_a_place_for_the_key_no_sign_in_starts() {
    let desk = Desk::new().await;
    let ends_with = async |said: &str| {
        let started = desk.worker.sign_in_start(AGENT, None).await.unwrap();
        assert_eq!(why(&desk.until(started, ended).await), said);
    };
    let other = json!({"name": SECRET, "consumers": ["acp-client", "other"]});
    desk.host
        .answer_with("secrets::get", move |_| Ok(other.clone()));
    ends_with("iii's secrets hold a ACP_CLIENT_CURSOR_KEY that other workers may read too, or that isn't for acp-client. Delete it there, then sign in.").await;
    let locked = json!({"key": {"ok": false, "reason": "missing"}});
    desk.host.answer("secrets::status", locked);
    ends_with("iii's secrets worker can't keep a key now (missing).").await;
    let gone = |_: &Value| Err(refusal("function_not_found"));
    for function in ["status", "get", "resolve", "compare-and-set", "delete"] {
        desk.host.answer_with(&format!("secrets::{function}"), gone);
    }
    ends_with("Grok Build (Cursor) keeps its sign-in in iii's secrets worker, and that isn't running. Add the worker `secrets`, then sign in.").await;
    assert!(desk.asked("login").is_empty());
    // Nor does its row break: it says why, and has its button.
    let row = desk.worker.probe(AGENT).await.unwrap();
    assert_eq!((row.state.as_str(), row.can_sign_in), ("sign_in", true));
    assert_eq!(
        row.why.as_deref(),
        Some(
            "Grok Build (Cursor) wasn't started. iii's secrets worker, which has its key, isn't running."
        )
    );
}

#[tokio::test]
async fn a_key_that_could_not_be_kept_is_no_sign_in() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    let failed =
        "Cursor signed you in, but iii couldn't keep the key, so you aren't signed in here.";
    let refuses = |_: &Value| Err(format!("remote error (VAULT_ERROR): {KEY}"));
    desk.host.answer_with("secrets::compare-and-set", refuses);
    assert_eq!(
        why(&desk.sign_in(KEY).await),
        format!("{failed} iii's secrets worker didn't take it (VAULT_ERROR). {VALID}")
    );
    desk.host.answer_with("secrets::compare-and-set", |_| {
        Ok(json!({"swapped": false}))
    });
    assert_eq!(
        why(&desk.sign_in(KEY).await),
        format!("{failed} The key changed in iii's secrets at the same time. {VALID}")
    );
    assert_eq!(desk.kept(), None);
    assert_eq!(desk.worker.probe(AGENT).await.unwrap().state, "sign_in");
    desk.nowhere(KEY);
}

/// Whose bill it is, and in which chats it runs, before anything is sent.
#[tokio::test]
async fn it_says_whose_account_pays_and_where_it_runs() {
    let desk = Desk::new().await;
    let said = desk.worker.describe(AGENT).await.unwrap();
    let text = said["notice"]["text"].as_str().unwrap();
    assert!(text.starts_with("Grok Build (Cursor) runs on your Cursor account."));
    // The harness leaves out a longer one.
    assert!(text.chars().count() <= 400, "{text}");
    assert!(
        text.ends_with("The project's Cursor settings are left out. No plugins are loaded."),
        "{text}"
    );
    assert_eq!(said["notice"]["url"], "https://cursor.com/pricing");
    assert_eq!(said["full_only"], true);
    assert!(desk.row().await.kept_key);

    // Where requests are asked for whatever the chat says, Full doesn't help.
    let never = RawConfig::from_value(&json!({"auto_allow": false}));
    desk.worker.apply_config(never).await;
    let said = desk.worker.describe(AGENT).await.unwrap();
    assert_eq!(said.get("full_only"), None);
    desk.send("t1", "hi").await;
    let end = desk.end("t1").await;
    let reason = end["reason"].as_str().unwrap();
    assert!(reason.contains("“Permission requests”"), "{reason}");
    assert!(reason.ends_with("Nothing was started."), "{reason}");

    // With every request allowed it runs in any chat.
    let all = RawConfig::from_value(&json!({"auto_allow": true}));
    desk.worker.apply_config(all).await;
    let said = desk.worker.describe(AGENT).await.unwrap();
    assert!(said["notice"].is_object());
    assert_eq!(said.get("full_only"), None);
}

#[tokio::test]
async fn a_sign_out_deletes_the_key_and_says_that_it_stays_valid() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.sign_in(KEY).await;
    desk.send("t1", "hi").await;
    desk.end("t1").await;

    let row = desk.worker.sign_out(AGENT).await.unwrap();
    assert_eq!(row.state, "sign_in");
    assert_eq!(row.note.as_deref(), Some(VALID));
    assert_eq!(desk.kept(), None);
    // The chat's process still has the key, and gets no message any more.
    desk.send("t2", "hi").await;
    let end = desk.end("t2").await;
    assert_eq!(end["status"], "failed", "{end}");
    assert_eq!(end["error_kind"], "auth_required");
    assert_eq!(desk.asked("send").len(), 1);
}

#[tokio::test]
async fn removing_the_agent_says_that_its_key_stays() {
    for signed_in in [true, false] {
        let desk = Desk::new().await;
        desk.takes(&[KEY]);
        if signed_in {
            desk.sign_in(KEY).await;
        }
        let agent = serde_json::from_value(json!({"id": ID})).unwrap();
        let note = desk.worker.registry_remove(agent).await.unwrap();
        let says = "Its key stays in iii's secrets, as ACP_CLIENT_CURSOR_KEY. Delete it there if you don't want to use the agent again.";
        assert_eq!(note.as_deref(), signed_in.then_some(says));
        assert_eq!(desk.kept().is_some(), signed_in);
    }
}

#[tokio::test]
async fn a_key_that_is_still_there_is_no_sign_out() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.sign_in(KEY).await;
    desk.host
        .answer_with("secrets::delete", |_| Err(refusal("VAULT_ERROR")));
    let failed = desk.worker.sign_out(AGENT).await.unwrap_err();
    assert_eq!(
        failed,
        "Grok Build (Cursor) did not sign out. iii's secrets worker didn't delete its key (VAULT_ERROR)."
    );
    assert_eq!(desk.row().await.state, "ready");
}

#[tokio::test]
async fn a_key_cursor_no_longer_takes_asks_for_a_new_sign_in() {
    let says = format!("Invalid API key. {HOW}");
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.sign_in(KEY).await;
    desk.send("t1", "hi").await;
    desk.end("t1").await;
    // In a chat whose process runs since before.
    desk.takes(&[]);
    desk.send("t2", "hi").await;
    let end = desk.end("t2").await;
    assert_eq!(
        (&end["status"], &end["reason"]),
        (&json!("failed"), &json!(says))
    );
    let row = desk.row().await;
    assert_eq!(
        (row.state.as_str(), row.detail),
        ("sign_in", Some(says.clone()))
    );

    desk.takes(&[KEY]);
    assert_eq!(desk.worker.probe(AGENT).await.unwrap().state, "ready");
    // And in a probe.
    desk.takes(&[]);
    let row = desk.worker.probe(AGENT).await.unwrap();
    assert_eq!((row.state.as_str(), row.detail), ("sign_in", Some(says)));
    assert_eq!(row.why.as_deref(), Some("Invalid API key."));
}

#[tokio::test]
async fn a_key_that_cannot_be_read_is_not_a_missing_one() {
    let desk = Desk::new().await;
    desk.host
        .answer_with("secrets::resolve", |_| Err(refusal("KEY_MISMATCH")));
    let row = desk.worker.probe(AGENT).await.unwrap();
    // A new sign-in says what to do about it, so its button is there.
    assert_eq!((row.state.as_str(), row.can_sign_in), ("sign_in", true));
    assert_eq!(
        row.why.as_deref(),
        Some(
            "Grok Build (Cursor) wasn't started. iii's secrets worker didn't give its key (KEY_MISMATCH)."
        )
    );
}

/// `secrets` can start after this worker: a key that is there isn't taken for
/// a sign-out.
#[tokio::test]
async fn a_secrets_worker_that_starts_later_is_waited_for() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.sign_in(KEY).await;
    let asked = Mutex::new(0);
    desk.host.answer_with("secrets::resolve", move |_| {
        let mut asked = asked.lock().unwrap();
        *asked += 1;
        match *asked {
            1 | 2 => Err(refusal("function_not_found")),
            _ => Ok(json!({"name": SECRET, "value": KEY})),
        }
    });
    desk.send("t1", "hi").await;
    assert_eq!(desk.end("t1").await["status"], "completed");
}

/// The adapter asks for the list once: sent again, the message has another.
#[tokio::test]
async fn a_picked_model_is_there_again_after_a_list_that_failed_once() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.sign_in(KEY).await;
    desk.says("down", "now");
    desk.send_in("t1", "hi", Some("big-1")).await;
    let end = desk.end("t1").await;
    assert_eq!(end["status"], "failed", "{end}");
    let reason = end["reason"].as_str().unwrap();
    assert!(reason.ends_with("Send it again, or pick Auto."), "{reason}");
    assert!(desk.asked("send").is_empty());
    std::fs::remove_file(desk.away.path().join("down")).unwrap();
    desk.send_in("t2", "hi", Some("big-1")).await;
    assert_eq!(desk.end("t2").await["status"], "completed");
    assert_eq!(desk.asked("send")[0]["send"]["model"]["id"], "big-1");
}

/// The write came through, and only its answer was lost.
#[tokio::test]
async fn a_key_that_is_there_after_a_failed_write_is_kept() {
    let desk = Desk::new().await;
    desk.takes(&[KEY]);
    desk.host.answer_with("secrets::compare-and-set", |_| {
        Err("invocation timed out".into())
    });
    let asked = Mutex::new(0);
    desk.host.answer_with("secrets::resolve", move |_| {
        let mut asked = asked.lock().unwrap();
        *asked += 1;
        match *asked {
            // Before the write.
            1 => Err(refusal("SECRET_NOT_FOUND")),
            _ => Ok(json!({"name": SECRET, "value": KEY})),
        }
    });
    assert_eq!(desk.sign_in(KEY).await.state, Phase::Done);
}
