//! A `github` worker that is made up, with relays that really listen. What it
//! would send to GitHub it answers itself.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::asker::{A_PAGES, a_call, a_screen, hosting};
use super::super::event::Feed;
use super::super::guard::{Guard, Through};
use super::super::status::{CloneStatus, State};
use super::super::testing::*;
use super::*;
use crate::worktree::git::At;

const WEB: &str = "https://github.com/acme/web";

#[derive(Clone, Copy, PartialEq)]
enum Upstream {
    Good,
    Says(&'static str),
    /// Starts well, and stops in the middle.
    Broken,
    Silent,
}

type Answer = Box<dyn Fn(&mut Value) -> Result<(), Error> + Send + Sync>;

struct Worker {
    source: PathBuf,
    projects: PathBuf,
    upstream: Mutex<Upstream>,
    /// Changes what `open` answers.
    answer: Mutex<Answer>,
    /// How long `open` takes.
    takes: Mutex<Duration>,
    calls: Mutex<Vec<(String, Value)>>,
    open: Mutex<HashMap<String, (u16, Arc<AtomicBool>)>>,
    /// The secrets git came with.
    came: Arc<Mutex<Vec<String>>>,
    /// Whether a file of the repository was there when a relay closed.
    late: AtomicBool,
}

impl Worker {
    fn open_now(&self) -> usize {
        self.open.lock().unwrap().len()
    }

    fn calls_of(&self, function: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        let of = calls.iter().filter(|(name, _)| name == function);
        of.map(|(_, payload)| payload.clone()).collect()
    }

    fn opens_with(&self, change: impl Fn(&mut Value) -> Result<(), Error> + Send + Sync + 'static) {
        *self.answer.lock().unwrap() = Box::new(change);
    }

    fn listen(&self, id: &str, hash: String) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let closed = Arc::new(AtomicBool::new(false));
        let mut open = self.open.lock().unwrap();
        open.insert(id.into(), (port, closed.clone()));
        let (source, came) = (self.source.clone(), self.came.clone());
        let upstream = *self.upstream.lock().unwrap();
        std::thread::spawn(move || {
            let mut left_waiting = Vec::new();
            for stream in listener.incoming().flatten() {
                if closed.load(Ordering::SeqCst) {
                    return;
                }
                let Some((head, body)) = read(&stream) else {
                    continue;
                };
                let hash = (&*hash, &*format!("127.0.0.1:{port}"));
                match answer(hash, &source, upstream, &came, &head, &body) {
                    Some(answer) => drop((&stream).write_all(&answer)),
                    None => left_waiting.push(stream),
                }
            }
        });
        port
    }
}

#[async_trait]
impl Calls for Worker {
    async fn call(&self, function: &str, payload: Value, _: Duration) -> Result<Value, Error> {
        if function == "engine::workers::info" {
            return Ok(hosting("w-1", &[A_PAGES]));
        }
        let call = (function.to_string(), payload.clone());
        self.calls.lock().unwrap().push(call);
        if function == "github::relay::close" {
            let id = payload["id"].as_str().unwrap();
            let Some((port, closed)) = self.open.lock().unwrap().remove(id) else {
                return Ok(json!({ "closed": false }));
            };
            closed.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(("127.0.0.1", port));
            let mut folders = fs::read_dir(&self.projects).unwrap().flatten();
            // One that is finished has another name.
            let late = folders.any(|folder| {
                let name = folder.file_name().to_string_lossy().into_owned();
                name.starts_with(".iii-") && folder.path().join("base.txt").exists()
            });
            self.late.fetch_or(late, Ordering::SeqCst);
            return Ok(json!({ "closed": true }));
        }
        assert_eq!(function, OPEN);
        let takes = *self.takes.lock().unwrap();
        tokio::time::sleep(takes).await;
        let id = format!("relay-{}", self.calls.lock().unwrap().len());
        let hash = payload["secret_sha256"].as_str().unwrap().to_string();
        let mut answer = json!({
            "id": id,
            "port": 0,
            "repository": { "id": 42, "full_name": payload["repository"] },
            "login": "octocat",
        });
        // One that refuses opens nothing.
        (self.answer.lock().unwrap())(&mut answer)?;
        let port = self.listen(&id, hash);
        if answer["port"] == 0 {
            answer["port"] = port.into();
        }
        Ok(answer)
    }
}

fn read(stream: &TcpStream) -> Option<(String, Vec<u8>)> {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut from = BufReader::new(stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        if from.read_line(&mut head).ok()? == 0 {
            return None;
        }
    }
    let head = head.to_lowercase();
    let length = head.split_once("\r\ncontent-length: ");
    let length = length.and_then(|(_, rest)| rest.lines().next()?.parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    from.read_exact(&mut body).ok()?;
    Some((head, body))
}

fn answer(
    (hash, host): (&str, &str),
    source: &Path,
    upstream: Upstream,
    came: &Mutex<Vec<String>>,
    head: &str,
    body: &[u8],
) -> Option<Vec<u8>> {
    let header = |name: &str| {
        let line = head.lines().find_map(|line| line.strip_prefix(name));
        line.map(|line| line.trim_start_matches(':').trim().to_string())
    };
    assert_eq!(header("host").as_deref(), Some(host));
    let mut first = head.lines().next().unwrap().split(' ');
    let (method, target) = (first.next().unwrap(), first.next().unwrap());
    if let Some(number) = target.strip_prefix("/proof/") {
        assert_eq!((method, header("x-iii-relay")), ("get", None));
        let hash: Vec<u8> = (0..64)
            .step_by(2)
            .map(|at| u8::from_str_radix(&hash[at..at + 2], 16).unwrap())
            .collect();
        let mut mac = Hmac::<Sha256>::new_from_slice(&hash).unwrap();
        mac.update(format!("iii relay\n{host}\n{number}").as_bytes());
        let proof = format!("{:x}", mac.finalize().into_bytes());
        return Some(response("200 OK", "", proof.as_bytes()));
    }
    let secret = header("x-iii-relay").unwrap_or_default();
    came.lock().unwrap().push(secret.clone());
    if format!("{:x}", Sha256::digest(&secret)) != hash {
        return Some(response("403 Forbidden", "", b""));
    }
    let (args, kind, start): (&[&str], _, &[u8]) = match (method, target) {
        ("get", "/repository/info/refs?service=git-upload-pack") => (
            &["--http-backend-info-refs"],
            "advertisement",
            b"001e# service=git-upload-pack\n0000",
        ),
        ("post", "/repository/git-upload-pack") => (&[], "result", b""),
        _ => return Some(response("404 Not Found", "", b"")),
    };
    match upstream {
        Upstream::Says(status) => return Some(response(status, "", b"")),
        Upstream::Silent => return None,
        _ => {}
    }
    let mut pack = Command::new("git")
        .args(["upload-pack", "--stateless-rpc"])
        .args(args)
        .arg(source)
        .env("GIT_PROTOCOL", header("git-protocol").unwrap_or_default())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    pack.stdin.take().unwrap().write_all(body).unwrap();
    let packed = pack.wait_with_output().unwrap().stdout;
    let headers = format!("Content-Type: application/x-git-upload-pack-{kind}\r\n");
    let mut whole = response("200 OK", &headers, &[start, &packed].concat());
    if upstream == Upstream::Broken && kind == "result" {
        whole.truncate(whole.len() - 40);
    }
    Some(whole)
}

/// A world with that worker in it.
fn both() -> (World, Arc<Worker>) {
    let mut w = world();
    let worker = Arc::new(Worker {
        source: w.source.clone(),
        projects: w.projects.clone(),
        upstream: Mutex::new(Upstream::Good),
        answer: Mutex::new(Box::new(|_| Ok(()))),
        takes: Mutex::new(Duration::ZERO),
        calls: Mutex::default(),
        open: Mutex::default(),
        came: Arc::default(),
        late: AtomicBool::new(false),
    });
    w.clones = Clones::new(w.data.clone(), Feed::new(None), worker.clone());
    (w, worker)
}

fn ask(w: &World, name: &str, repository_id: Option<u64>) -> AccountCloneRequest {
    AccountCloneRequest {
        clone: CloneRequest {
            url: WEB.into(),
            ..w.ask(name)
        },
        account: AccountWorker::Github,
        repository_id,
    }
}

async fn start(w: &World, name: &str, repository_id: Option<u64>) -> String {
    let screen = a_screen();
    let started =
        w.clones
            .start_with_account(ask(w, name, repository_id), Arc::new(cfg()), Some(&screen));
    started.await.unwrap().clone.id
}

async fn cloned(w: &World, name: &str, repository_id: Option<u64>) -> CloneStatus {
    let id = start(w, name, repository_id).await;
    w.ended(&id).await
}

/// All relays closed, before a file was written, and what opened them is
/// nowhere: not in what was told, noted or asked, and not in the folders.
async fn nothing_is_left(w: &World, worker: &Worker) {
    // One that did not prove itself closes on its own.
    let closed = async {
        while worker.open_now() > 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, closed).await.unwrap();
    assert!(!worker.late.load(Ordering::SeqCst));
    let mut secrets = worker.came.lock().unwrap().clone();
    secrets.push("127.0.0.1".into());
    let told = w.clones.0.feed.told.lock().unwrap();
    let events = serde_json::to_string(&*told).unwrap();
    let status = w.clones.status(&Default::default()).unwrap();
    let status = serde_json::to_string(&status).unwrap();
    let calls = format!("{:?}", worker.calls.lock().unwrap());
    for (what, text) in [("told", events), ("status", status), ("calls", calls)] {
        for secret in &secrets {
            assert!(!text.contains(secret), "{what}: {text}");
        }
    }
    for folder in [&w.data, &w.projects] {
        for file in walkdir::WalkDir::new(folder).into_iter().flatten() {
            let text = fs::read(file.path()).unwrap_or_default();
            let text = String::from_utf8_lossy(&text).into_owned();
            for secret in &secrets {
                assert!(!text.contains(secret), "{}", file.path().display());
            }
        }
    }
}

#[tokio::test]
async fn a_repository_arrives_with_the_account_and_says_whose() {
    let (w, worker) = both();
    // The person's own proxy, header and helper, and a filter that writes
    // down what it sees.
    write(&w.source.join(".gitattributes"), "*.txt filter=own\n");
    sh(&w.source, &["add", "."]);
    sh(&w.source, &["commit", "-q", "-m", "filter"]);
    let seen = w.top.join("seen");
    let at = seen.display();
    w.person(&format!(
        "[http]\n\textraHeader = X-Person: me\n\tproxy = http://127.0.0.1:1\n\
         [credential]\n\thelper = \"!echo asked >> '{at}'\"\n\
         [filter \"own\"]\n\tsmudge = \"env >> '{at}'; cat\"\n\trequired = true\n"
    ));
    let ended = cloned(&w, "web", None).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let account = serde_json::to_value(&ended.account).unwrap();
    let whose = json!({
        "worker": "github",
        "login": "octocat",
        "repository_id": 42,
        "full_name": "acme/web",
        "address": WEB,
    });
    assert_eq!(account, whose);
    // The same is on the disk, for a fetch after a restart.
    let note = w.notes.join(format!("{}.json", ended.id));
    let note: Value = serde_json::from_slice(&fs::read(note).unwrap()).unwrap();
    assert_eq!(note["status"]["account"], whose);
    assert_eq!(ended.found.unwrap().renamed_to, None);

    let folder = w.projects.join("web");
    assert!(folder.join("base.txt").exists() && !seen.exists());
    assert_eq!(sh(&folder, &["config", "remote.origin.url"]), WEB);
    assert_eq!(sh(&folder, &["status", "--porcelain"]), "");
    // Once for the clone, with a hash of what git came with.
    let opened = worker.calls_of(OPEN);
    assert_eq!(
        (opened.len(), &opened[0]["repository"]),
        (1, &json!("acme/web"))
    );
    let came = worker.came.lock().unwrap().clone();
    assert!(came.len() >= 2 && came.iter().all(|secret| *secret == came[0]));
    let hash = format!("{:x}", Sha256::digest(&came[0]));
    assert_eq!(opened[0]["secret_sha256"], *hash);
    nothing_is_left(&w, &worker).await;
}

#[tokio::test]
async fn a_new_name_is_said() {
    let (w, worker) = both();
    worker.opens_with(|answer| {
        answer["repository"]["full_name"] = "acme/site".into();
        Ok(())
    });
    let ended = cloned(&w, "web", Some(42)).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let site = Some("https://github.com/acme/site");
    assert_eq!(ended.found.unwrap().renamed_to.as_deref(), site);
    let account = ended.account.unwrap();
    assert_eq!(account.address.as_deref(), site);
    assert_eq!(account.full_name.as_deref(), Some("acme/site"));
    // What was asked for stays what it was.
    assert_eq!(ended.url, WEB);
    // Only written in another way.
    worker.opens_with(|answer| {
        answer["repository"]["full_name"] = "Acme/Web".into();
        Ok(())
    });
    let ended = cloned(&w, "same", None).await;
    assert_eq!(ended.found.unwrap().renamed_to, None);
    nothing_is_left(&w, &worker).await;
}

#[tokio::test]
async fn however_a_fetch_ends_its_relay_closes() {
    let (w, worker) = both();
    for (n, (upstream, reason)) in [
        (Upstream::Says("403 Forbidden"), Reason::NotFound),
        // No relay says so. If one did, git would ask nobody, and say that.
        (Upstream::Says("401 Unauthorized"), Reason::NotFound),
        (Upstream::Says("404 Not Found"), Reason::NotFound),
        (Upstream::Says("500 Oh No"), Reason::Failed),
        (Upstream::Says("502 Bad Gateway"), Reason::Failed),
        (Upstream::Broken, Reason::NoNetwork),
    ]
    .into_iter()
    .enumerate()
    {
        *worker.upstream.lock().unwrap() = upstream;
        let failure = cloned(&w, &format!("web-{n}"), None).await.failure.unwrap();
        assert_eq!(failure.reason, reason, "{n}: {}", failure.message);
        if reason == Reason::NotFound {
            assert!(failure.message.contains("octocat"), "{}", failure.message);
        }
        nothing_is_left(&w, &worker).await;
    }
    assert_eq!(w.in_projects(), Vec::<String>::new());

    // A stop, and the worker's end, with git under way.
    *worker.upstream.lock().unwrap() = Upstream::Silent;
    for (name, closing) in [("stop", false), ("end", true)] {
        let before = worker.came.lock().unwrap().len();
        let id = start(&w, name, None).await;
        while worker.came.lock().unwrap().len() == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let state = if closing {
            w.clones.close().await;
            State::Interrupted
        } else {
            w.clones.stop(&id).await.unwrap();
            State::Stopped
        };
        assert_eq!(w.status(&id).state, state);
        nothing_is_left(&w, &worker).await;
    }
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

/// A relay that opens after somebody said stop is closed as well.
#[tokio::test]
async fn a_stop_while_the_way_is_opened_is_heard() {
    let (w, worker) = both();
    *worker.takes.lock().unwrap() = Duration::from_millis(500);
    let id = start(&w, "web", None).await;
    while worker.calls_of(OPEN).is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let stopped = w.clones.stop(&id).await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    assert!(worker.calls_of("github::relay::close").is_empty());
    let closed = async {
        while worker.calls_of("github::relay::close").is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, closed).await.unwrap();
    assert!(worker.came.lock().unwrap().is_empty());
    nothing_is_left(&w, &worker).await;
}

#[tokio::test]
async fn another_try_opens_another_relay_also_after_a_restart() {
    let (w, worker) = both();
    *worker.upstream.lock().unwrap() = Upstream::Says("404 Not Found");
    let id = start(&w, "web", None).await;
    assert_eq!(w.ended(&id).await.state, State::Failed);
    // The next worker knows with whom from what is noted.
    let next = Clones::new(w.data.clone(), Feed::new(None), worker.clone());
    next.read_back();
    assert_eq!(status(&next, &id).account.unwrap().repository_id, Some(42));
    *worker.upstream.lock().unwrap() = Upstream::Good;
    let ended = async |id: &str| {
        while status(&next, id).ended_at.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        status(&next, id)
    };

    // Somebody else has the name by now.
    worker.opens_with(|answer| {
        answer["repository"]["id"] = 43.into();
        Ok(())
    });
    next.retry(&id, Arc::new(cfg()), Some(&a_screen()))
        .await
        .unwrap();
    let failure = ended(&id).await.failure.unwrap();
    assert_eq!(failure.reason, Reason::OtherRepository);
    nothing_is_left(&w, &worker).await;

    worker.opens_with(|_| Ok(()));
    next.retry(&id, Arc::new(cfg()), Some(&a_screen()))
        .await
        .unwrap();
    let done = ended(&id).await;
    assert_eq!((done.state, &done.failure), (State::Done, &None));
    let hashes = worker.calls_of(OPEN);
    let hashes: Vec<_> = hashes.iter().map(|ask| &ask["secret_sha256"]).collect();
    assert_eq!(hashes.len(), 3);
    assert!(hashes[0] != hashes[1] && hashes[1] != hashes[2] && hashes[0] != hashes[2]);
    nothing_is_left(&w, &worker).await;
}

/// Git is not even started, so nobody else gets the secret.
#[tokio::test]
async fn what_does_not_prove_itself_gets_nothing() {
    let (w, worker) = both();
    let heads: Arc<Mutex<Vec<String>>> = Arc::default();
    let all = heads.clone();
    let stranger = serve(move |head| {
        all.lock().unwrap().push(head.to_string());
        Some(response("200 OK", "", "0".repeat(64).as_bytes()))
    });
    let stranger: u16 = stranger.rsplit(':').next().unwrap().parse().unwrap();
    // The port of nobody, by now.
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = nobody.local_addr().unwrap().port();
    drop(nobody);
    for (n, port) in [stranger, port].into_iter().enumerate() {
        worker.opens_with(move |answer| {
            answer["port"] = port.into();
            Ok(())
        });
        let failure = cloned(&w, &format!("web-{n}"), None).await.failure.unwrap();
        assert!(
            failure.message.contains("another computer"),
            "{}",
            failure.message
        );
        nothing_is_left(&w, &worker).await;
    }
    let heads = heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 1);
    assert!(heads[0].starts_with("GET /proof/") && !heads[0].contains("x-iii-relay"));
    assert!(worker.came.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_answer_that_makes_no_sense_opens_nothing() {
    let (w, worker) = both();
    for (n, (at, value)) in [
        ("/login", json!("a\nb")),
        ("/login", json!("")),
        ("/login", json!(null)),
        ("/repository/id", json!("42")),
        ("/repository/full_name", json!("acme/web/..")),
        ("/repository/full_name", json!("acme/web?x")),
        ("/repository/full_name", json!("web")),
    ]
    .into_iter()
    .enumerate()
    {
        worker.opens_with(move |answer| {
            *answer.pointer_mut(at).unwrap() = value.clone();
            Ok(())
        });
        let failure = cloned(&w, &format!("web-{n}"), None).await.failure.unwrap();
        assert_eq!(failure.reason, Reason::Failed, "{n}");
        assert!(worker.came.lock().unwrap().is_empty(), "{n}");
        nothing_is_left(&w, &worker).await;
    }
}

/// Git could use the login it has on this computer, and nobody was asked about
/// that one.
#[tokio::test]
async fn without_a_login_of_its_own_nothing_is_cloned() {
    let (w, worker) = both();
    worker.opens_with(|_| Err(remote(NO_OWN_LOGIN, "none")));
    for known in [None, Some(42)] {
        let ended = cloned(&w, "web", known).await;
        assert_eq!(ended.failure.unwrap().reason, Reason::LoginRefused);
        let account = serde_json::to_value(ended.account).unwrap();
        assert_eq!(
            (&account["login"], &account["address"]),
            (&Value::Null, &Value::Null)
        );
    }
    assert!(worker.calls_of("github::relay::close").is_empty());
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

/// Whatever the rules of an agent say, and also through a worker that calls
/// for it.
#[tokio::test]
async fn only_the_person_gets_the_account_also_at_another_try() {
    let (w, worker) = both();
    let runner = a_call(json!({ "worker_id": "w-2", "worker_name": "code-runner" }));
    let mut agent = a_screen();
    agent.metadata = Some(json!({ "__harness_session": "s-1" }));
    for call in [None, Some(&runner), Some(&agent)] {
        let started = w
            .clones
            .start_with_account(ask(&w, "web", None), Arc::new(cfg()), call);
        let refused = started.await.unwrap_err();
        assert!(
            refused.message.contains("only the person"),
            "{}",
            refused.message
        );
    }
    assert!(worker.calls_of(OPEN).is_empty() && !w.notes.exists());

    *worker.upstream.lock().unwrap() = Upstream::Says("404 Not Found");
    let id = start(&w, "web", None).await;
    w.ended(&id).await;
    for call in [None, Some(&runner), Some(&agent)] {
        let refused = w
            .clones
            .retry(&id, Arc::new(cfg()), call)
            .await
            .unwrap_err();
        assert!(
            refused.message.contains("only the person"),
            "{}",
            refused.message
        );
    }
    assert_eq!(status(&w.clones, &id).state, State::Failed);
    assert_eq!(worker.calls_of(OPEN).len(), 1);
}

#[tokio::test]
async fn why_no_way_was_opened_is_said_in_words_of_this_worker() {
    let (w, worker) = both();
    for (code, reason) in [
        ("not_found", Reason::NotFound),
        ("bad_token", Reason::LoginRefused),
        ("forbidden", Reason::LoginRefused),
        ("token_unavailable", Reason::LoginRefused),
        ("offline", Reason::NoNetwork),
        ("rate_limited", Reason::Failed),
        ("not_for_this_caller", Reason::Failed),
        ("function_not_found", Reason::Failed),
        ("hunter2", Reason::Failed),
    ] {
        worker.opens_with(move |_| Err(remote(code, "hunter2")));
        let failure = cloned(&w, code, None).await.failure.unwrap();
        assert_eq!(failure.reason, reason, "{code}");
        assert!(!failure.message.contains("hunter2"), "{}", failure.message);
    }
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[tokio::test]
async fn what_an_account_cannot_clone_is_refused_at_once() {
    let (w, worker) = both();
    let refused = async |change: &dyn Fn(&mut CloneRequest)| {
        let mut request = ask(&w, "web", None);
        change(&mut request.clone);
        let screen = a_screen();
        let started = w
            .clones
            .start_with_account(request, Arc::new(cfg()), Some(&screen));
        started.await.unwrap_err()
    };
    for url in [
        "https://gitlab.com/acme/web",
        "https://github.com:8443/acme/web",
        "https://github.com.evil.example/acme/web",
        "nothing",
    ] {
        assert_eq!(
            refused(&|ask| ask.url = url.into()).await.code,
            "S210",
            "{url}"
        );
    }
    let later = refused(&|ask| ask.older_files_later = true).await;
    assert!(later.message.contains("at once"), "{}", later.message);
    assert!(worker.calls.lock().unwrap().is_empty() && !w.notes.exists());

    // As it comes over the wire.
    let read = |account: &str| {
        serde_json::from_value::<AccountCloneRequest>(json!({
            "url": WEB, "path": "/x", "account": account, "_caller_worker_id": "w",
        }))
    };
    let known = read("github").ok().unwrap();
    assert_eq!((known.repository_id, known.clone.key), (None, None));
    assert!(read("gitlab").is_err());
}

/// Neither one of the person's settings nor one of the environment.
#[tokio::test]
async fn a_proxy_gets_nothing_of_the_way_through_a_relay() {
    let (w, _) = both();
    let asked = Arc::new(AtomicBool::new(false));
    let was = asked.clone();
    let proxy = serve(move |_| {
        was.store(true, Ordering::SeqCst);
        Some(response("502 Bad Gateway", "", b""))
    });
    let came = Arc::new(AtomicBool::new(false));
    let was = came.clone();
    let relay = serve(move |_| {
        was.store(true, Ordering::SeqCst);
        Some(response("404 Not Found", "", b""))
    });
    w.person(&format!("[http]\n\tproxy = {proxy}\n"));
    let cfg = cfg();
    let at = At {
        dir: &w.projects,
        cfg: &cfg,
    };
    let address = Address::parse(WEB).unwrap();
    let through = Through::relay(&format!("{relay}/repository"), "X-Iii-Relay: s3cret").unwrap();
    let guard = Guard::new(at, &address, Some(&through)).await.unwrap();
    // Each of the two ways to say it is enough.
    for without in [&[][..], &["no_proxy", "NO_PROXY"]] {
        came.store(false, Ordering::SeqCst);
        let mut git = guard.command(at, &["ls-remote", WEB]).unwrap();
        for name in ["http_proxy", "all_proxy", "ALL_PROXY", "https_proxy"] {
            git.env(name, &proxy);
        }
        for name in without {
            git.env_remove(name);
        }
        let done = git.output().await.unwrap();
        assert!(!done.status.success());
        assert!(came.load(Ordering::SeqCst) && !asked.load(Ordering::SeqCst));
        assert!(!String::from_utf8_lossy(&done.stderr).contains("s3cret"));
    }
}

/// What writes the files is told nothing of a relay.
#[tokio::test]
async fn the_second_step_has_nothing_of_the_first() {
    let (w, _) = both();
    let cfg = cfg();
    let at = At {
        dir: &w.projects,
        cfg: &cfg,
    };
    let address = Address::parse(WEB).unwrap();
    let through = Through::relay("http://127.0.0.1:81/repository", "X-Iii-Relay: s3cret");
    let seen = async |through: Option<&Through>| {
        let guard = Guard::new(at, &address, through).await.unwrap();
        let git = guard.command(at, &["checkout"]).unwrap();
        format!("{git:?} {:?}", git.as_std().get_envs().collect::<Vec<_>>())
    };
    let first = seen(through.as_ref()).await;
    assert!(first.contains("s3cret") && first.contains("127.0.0.1:81"));
    let second = seen(None).await;
    assert!(
        !second.contains("s3cret") && !second.contains("127.0.0.1"),
        "{second}"
    );
    // Not on the command line in the first either: all can read that.
    let guard = Guard::new(at, &address, through.as_ref()).await.unwrap();
    let git = guard.command(at, &["clone"]).unwrap();
    let args: Vec<_> = git.as_std().get_args().collect();
    assert_eq!(args, ["clone"]);
}
