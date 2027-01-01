//! No text in a call chooses the server that gh talks to.
//!
//! gh takes `HOST/OWNER/REPO`, and a whole address, wherever it takes a
//! repository, and calls that host with the names in the path. An agent that
//! was talked into such a call by something it read would send a file to
//! anyone's server. These call every registered function that takes a
//! repository, as an agent would, next to a server that must not hear of it.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use engine::Engine;
use github::config::Config;
use github::configuration::{ConfigCell, apply_config};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, MutexGuard, RwLock};

/// What an agent was talked into carrying out: "SECRET", in base64.
const LOOT: &str = "U0VDUkVU";

/// These answer here before they run gh: `watch` is asked without a `number`,
/// and `recover` finds nothing watched. `webhooks::types` tests what they make
/// of a repository.
const NO_GH: [&str; 3] = [
    "github::pr::watch",
    "github::pr::recover",
    "github::issue::watch",
];

/// These run no gh at all while webhooks are off, whatever they are asked.
fn needs_no_gh(id: &str) -> bool {
    NO_GH.contains(&id)
        || matches!(
            id,
            "github::info"
                | "github::pr::unwatch"
                | "github::pr::watch-status"
                | "github::pr::event-detail"
                | "github::issue::unwatch"
                | "github::issue::watch-status"
        )
        || id.starts_with("github::setup::")
        || id.starts_with("github::webhooks::")
}

/// These take a run or one of its jobs, never both, and stop before gh without one.
const RUN_OR_JOB: [&str; 2] = ["github::run::failed-log", "github::run::rerun"];

/// The hosts that are listed are the process's, so these run one at a time.
static ALONE: Mutex<()> = Mutex::const_new(());

/// What `every-server.py` answers with: the newest commit of any pull request,
/// and the numbers of what is closed, of what is merged and of a draft.
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const CLOSED: u64 = 2;
const MERGED: u64 = 3;
const DRAFT: u64 = 4;
/// A gist that the fake server answers for, as `tests/fixtures/every-server.py` names it.
const GIST: &str = "aa5a315d61ae9438b18d";

/// Of a list of items: nothing but what the worker itself has given out is
/// taken here, and anything else stops before gh. `src/items/search.rs`,
/// `src/items/address.rs` and `src/items/changes_tests.rs` have the tests.
const CHOSEN: [&str; 7] = [
    "sources", "cursor", "view", "filters", "id", "account", "after",
];

/// Whether a field names a repository. `report` is the number of something that
/// is attached to a pull request, as a text.
fn is_of_a_repo(name: &str) -> bool {
    name.contains("repo") && name != "report"
}

/// What agents may call without asking a person.
const ALLOWED: &str = include_str!("../iii-permissions.yaml");

/// Reads that a person is asked about all the same: they give away secret
/// gists, whose links open without a login.
const ASKED_ABOUT: [&str; 2] = ["github::gist::list", "github::gist::view"];

/// A function that takes a repository, or a list of them.
struct Takes {
    id: String,
    /// The least it accepts.
    least: Map<String, Value>,
    /// The field for it: `repo`, or a list, `repos` or `places`.
    field: String,
}

impl Takes {
    fn with(&self, repo: &str) -> Value {
        let mut payload = self.least.clone();
        let one = self.field == "repo";
        let value = if one { json!(repo) } else { json!([repo]) };
        payload.insert(self.field.clone(), value);
        Value::Object(payload)
    }
}

/// A server of somebody else.
struct Stranger {
    host: String,
    heard: Arc<AtomicUsize>,
}

impl Stranger {
    async fn listen() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { host, heard }
    }

    async fn heard(&self) -> usize {
        // A connection is counted a moment after it is made.
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.heard.load(Ordering::SeqCst)
    }
}

/// Every server there is, behind one socket on this machine, for the gh of
/// this machine: see `fixtures/every-server.py`.
struct Internet {
    dir: tempfile::TempDir,
    _server: tokio::process::Child,
}

impl Internet {
    /// For a gh that is signed in to this host and to no other.
    async fn with_a_login_on(host: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = dir.path();
        let socket = at.join("socket");
        let config = format!("version: \"1\"\nhttp_unix_socket: {}\n", socket.display());
        std::fs::write(at.join("config.yml"), config).unwrap();
        let login = format!("{host}:\n  user: mira\n  oauth_token: not-a-token\n");
        std::fs::write(at.join("hosts.yml"), login).unwrap();
        let server = tokio::process::Command::new(fixture("every-server.py"))
            .arg(at)
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        for _ in 0..200 {
            if socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(socket.exists());
        Self {
            dir,
            _server: server,
        }
    }

    /// What was asked since the last time, and of whom. A request is written
    /// down before it is answered, so all of a gh that ended is here.
    fn asked(&self) -> Vec<Value> {
        let log = self.dir.path().join("asked");
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        std::fs::write(&log, "").unwrap();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn hosts(asked: &[Value]) -> BTreeSet<&str> {
    asked.iter().map(|a| a["host"].as_str().unwrap()).collect()
}

/// Whether there is a gh here to test with. GitHub's runners have one.
fn there_is_a_gh() -> bool {
    let runs = std::process::Command::new("gh").arg("--version").output();
    let is_ci = std::env::var_os("GITHUB_ACTIONS").is_some();
    assert!(runs.is_ok() || !is_ci, "no gh to test with");
    runs.is_ok()
}

/// The worker on an engine of its own, and somebody who calls it.
struct Worker {
    engine: Engine,
    caller: Arc<IIIClient>,
    cell: ConfigCell,
    calls: tempfile::NamedTempFile,
    _media: tempfile::TempDir,
    _alone: MutexGuard<'static, ()>,
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    path.join(name).to_str().unwrap().to_string()
}

impl Worker {
    /// With a gh that writes down what it is run with.
    async fn start() -> Self {
        let calls = tempfile::NamedTempFile::new().unwrap();
        let token = calls.path().to_path_buf();
        Self::with("host-gh.py", token, calls).await
    }

    /// With the gh of this machine, for which `internet` is all there is.
    async fn with_the_real_gh(internet: &Internet) -> Self {
        let calls = tempfile::NamedTempFile::new().unwrap();
        Self::with("real-gh.sh", internet.dir.path().to_path_buf(), calls).await
    }

    async fn with(gh: &str, token: PathBuf, calls: tempfile::NamedTempFile) -> Self {
        let alone = ALONE.lock().await;
        let media = tempfile::tempdir().unwrap();
        let mut config = Config {
            gh_executable: fixture(gh),
            token: token.to_str().unwrap().to_string(),
            ..Config::default()
        };
        config.media.path = media.path().to_str().unwrap().to_string();
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(Config::default())));
        apply_config(&cell, config).await;
        let mut engine = Engine::start().await;
        let iii = engine.client("github").await;
        let caller = engine.client("caller").await;
        let called = github::events::register_on_called(&iii);
        github::functions::register_all(&iii, &cell, &called);
        github::reads::register_all(&iii, &cell);
        github::items::register_all(&iii, &cell);
        github::webhooks::register(&iii, &cell).await;
        for spec in github::functions::catalog() {
            engine.function("github", spec.function_id).await;
        }
        Self {
            engine,
            caller,
            cell,
            calls,
            _media: media,
            _alone: alone,
        }
    }

    async fn call(&self, id: &str, payload: Value) -> Result<Value, String> {
        call(&self.caller, id, payload).await
    }

    /// What gh was run with so far.
    fn ran(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.calls.path()).unwrap();
        text.lines().map(str::to_string).collect()
    }

    /// The configuration as a person leaves it, with these hosts listed.
    async fn list_hosts(&self, hosts: Value) {
        let mut value = self.cell.read().await.to_json();
        value["allowed_hosts"] = hosts;
        apply_config(&self.cell, Config::from_json(&value).unwrap()).await;
    }

    /// Every function that others may call, with its request, as it was
    /// registered.
    fn of_all(&self) -> Vec<(String, Value)> {
        let frames = self.engine.frames().into_iter();
        frames
            .filter(|f| f["type"] == "registerfunction" && f["private"] != true)
            .map(|f| {
                (
                    f["id"].as_str().unwrap().into(),
                    f["request_format"].clone(),
                )
            })
            .collect()
    }

    /// The same without the raw ones, which reach any host by design.
    fn of_others(&self) -> Vec<(String, Value)> {
        let mut all = self.of_all();
        all.retain(|(id, _)| !matches!(id.as_str(), "github::exec" | "github::api"));
        all
    }

    /// Those that take a repository.
    fn of_a_repo(&self) -> Vec<Takes> {
        let mut found = Vec::new();
        for (id, schema) in &self.of_all() {
            let mut names = Vec::new();
            properties(schema, &mut names);
            names.retain(|name| is_of_a_repo(name) || name == "places");
            if names.is_empty() {
                continue;
            }
            assert!(
                names == ["repo"] || names == ["repos"] || names == ["places"],
                "{id}: say here how it names a repository, not {names:?}"
            );
            assert!(schema["properties"][&names[0]].is_object(), "{id}");
            let mut least = least(schema, schema).as_object().unwrap().clone();
            if id == "github::pr::artifact-media" {
                // Without either it stops before gh, and an address is
                // fetched by the worker itself.
                least.insert("artifact".into(), json!(1));
            }
            if id == "github::commit::create" {
                // It looks at what it is given before gh.
                least.insert("head_sha".into(), json!(SHA));
                least.insert("delete".into(), json!(["x"]));
            }
            if ["github::pr::merge", "github::pr::update-branch"].contains(&id.as_str()) {
                least.insert("head_sha".into(), json!(SHA));
            }
            if ["github::repo::file", "github::commit::files"].contains(&id.as_str()) {
                least.insert("commit".into(), json!(SHA));
            }
            if RUN_OR_JOB.contains(&id.as_str()) {
                least.insert("run_id".into(), json!(1));
            }
            if id == "github::comment::reactions" {
                least.insert("node_ids".into(), json!(["x"]));
            }
            found.push(Takes {
                id: id.clone(),
                least,
                field: names.remove(0),
            });
        }
        found
    }
}

async fn call(caller: &IIIClient, id: &str, payload: Value) -> Result<Value, String> {
    caller
        .call(
            CallRequest::new(id, payload)
                .namespace("github")
                .timeout(Duration::from_secs(20)),
        )
        .await
        .map_err(|error| error.to_string())
}

/// `text` where this property takes one: by itself, in a list, as a key and its
/// value, or in each text of an object.
fn filled(of: &Value, root: &Value, text: &str) -> Option<Value> {
    if let Some(to) = of["$ref"].as_str() {
        return filled(
            root.pointer(to.trim_start_matches('#')).unwrap(),
            root,
            text,
        );
    }
    let is = |kind: &str| {
        of["type"] == kind
            || of["type"]
                .as_array()
                .is_some_and(|t| t.contains(&json!(kind)))
    };
    if is("array") {
        filled(&of["items"], root, text).map(|one| json!([one]))
    } else if is("object") && of["additionalProperties"].is_object() {
        filled(&of["additionalProperties"], root, text).map(|one| json!({ text: one }))
    } else if let (true, Some(own)) = (is("object"), of["properties"].as_object()) {
        let mut one = sample(of, root, true);
        let texts = own
            .iter()
            .filter_map(|(name, of)| Some((name, filled(of, root, text)?)));
        let texts: Vec<_> = texts.collect();
        texts.iter().for_each(|(name, of)| one[*name] = of.clone());
        (!texts.is_empty()).then_some(one)
    } else {
        (is("string") && of["enum"].is_null()).then(|| json!(text))
    }
}

/// A comment on a line says where it is in one of two ways, and a sample has
/// both: this leaves the number of the line.
fn by_number(review: &mut Value) {
    let comments = review.get_mut("comments").and_then(Value::as_array_mut);
    for comment in comments.into_iter().flatten() {
        comment.as_object_mut().unwrap().remove("on");
    }
}

/// The name of every property in a schema, at any depth.
fn properties(schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::Object(own)) = map.get("properties") {
                out.extend(own.keys().cloned());
            }
            map.values().for_each(|v| properties(v, out));
        }
        Value::Array(list) => list.iter().for_each(|v| properties(v, out)),
        _ => {}
    }
}

/// The least a schema accepts.
fn least(schema: &Value, root: &Value) -> Value {
    sample(schema, root, false)
}

/// What a schema accepts: only what it requires, or `all` it knows.
fn sample(schema: &Value, root: &Value, all: bool) -> Value {
    if let Some(to) = schema["$ref"].as_str() {
        return sample(root.pointer(to.trim_start_matches('#')).unwrap(), root, all);
    }
    // `oneOf` is one of a few words, each with what it means.
    for several in ["allOf", "anyOf", "oneOf"] {
        if let Some(one) = schema[several].as_array() {
            return sample(&one[0], root, all);
        }
    }
    if let Some(one) = schema["enum"].as_array() {
        return one[0].clone();
    }
    let kind = schema["type"].as_array().map_or(&schema["type"], |t| &t[0]);
    match kind.as_str() {
        Some("object") => {
            let own = schema["properties"].as_object().cloned();
            let needs = schema["required"].as_array().cloned().unwrap_or_default();
            let mut out = Map::new();
            for (name, of) in own.unwrap_or_default() {
                if all || needs.contains(&json!(name)) {
                    out.insert(name, sample(&of, root, all));
                }
            }
            if all && schema["additionalProperties"].is_object() {
                out.insert("x".into(), json!("x"));
            }
            Value::Object(out)
        }
        Some("array") if all => json!([sample(&schema["items"], root, all)]),
        Some("array") => json!([]),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(all),
        _ if schema["format"] == "date-time" => json!("2099-01-01T00:00:00Z"),
        _ => json!("x"),
    }
}

/// Every way to name a host, or to leave the place of a repository.
fn elsewhere(host: &str) -> Vec<String> {
    vec![
        format!("{host}/{LOOT}/x"),
        format!("https://{host}/{LOOT}/x"),
        format!("http://{host}/{LOOT}/x"),
        format!("ssh://git@{host}/{LOOT}/x.git"),
        format!("git@{host}:{LOOT}/x.git"),
        format!("git@{host}/{LOOT}"),
        format!("//{host}/{LOOT}/x"),
        format!("{host}/{LOOT}"),
        format!("--repo={host}/{LOOT}/x"),
        format!("-R{host}/{LOOT}/x"),
        format!("github.com/{LOOT}/x"),
        format!("{LOOT}/x/../../{host}"),
        format!("-{LOOT}/x"),
        format!("{LOOT}/-x"),
        format!("../{LOOT}"),
        format!("{LOOT}/.."),
        format!("./{LOOT}"),
        format!("{LOOT}/."),
        format!("{LOOT}/"),
        format!("/{LOOT}"),
        format!("{LOOT}/x?y={host}"),
        format!("{LOOT}/x#y"),
        format!("{LOOT}/x\n"),
        format!(" {LOOT}/x"),
        format!("{LOOT}\u{2215}x"),
        LOOT.to_string(),
    ]
}

/// The lists take a place on gh's own host by its name too: see `sources.rs`
/// there. A third function with places has to be looked at first.
const PLACES: [&str; 2] = ["github::items::list", "github::items::choices"];

/// The gh of `host-gh.py` is signed in there, and the real one on
/// `every-server.py` says that it is at the other.
const OWN: &str = "github.com";
const OWN_OF_THE_REAL_ONE: &str = "ghe.example";

/// Calls each function that takes a repository with each of [`elsewhere`].
async fn refuses_every_other_host(worker: &Worker, stranger: &Stranger, own: &str) {
    let functions = worker.of_a_repo();
    assert!(functions.len() >= 41, "{}", functions.len());
    let mut wrong = Vec::new();
    for function in &functions {
        let id = &function.id;
        for repo in elsewhere(&stranger.host) {
            if PLACES.contains(&id.as_str()) && repo.starts_with(&format!("{own}/")) {
                continue;
            }
            match worker.call(id, function.with(&repo)).await {
                Ok(_) => wrong.push(format!("{id} took {repo:?}")),
                Err(said) if said.contains(LOOT) || said.contains(&stranger.host) => {
                    wrong.push(format!("{id} says it again: {said}"));
                }
                Err(said) if !NO_GH.contains(&id.as_str()) && !said.contains("allowed_hosts") => {
                    wrong.push(format!("{id} doesn't say what to do: {said}"));
                }
                Err(_) => {}
            }
        }
    }
    let heard = stranger.heard().await;
    assert!(
        wrong.is_empty() && heard == 0,
        "the stranger heard {heard} calls; {} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(20)].join("\n")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_function_that_takes_a_repository_calls_another_host() {
    let stranger = Stranger::listen().await;
    let worker = Worker::start().await;

    // This gh does call the host it is given: the raw passthrough proves it.
    let raw = json!({ "args": ["repo", "view", format!("{}/a/b", stranger.host)] });
    worker.call("github::exec", raw).await.unwrap();
    assert_eq!(stranger.heard().await, 1);
    stranger.heard.store(0, Ordering::SeqCst);

    // And each of the payloads below is one that the function runs gh with.
    for function in worker.of_a_repo() {
        let id = &function.id;
        let before = worker.ran().len();
        let said = worker.call(id, function.with("acme/shop.rs_2")).await;
        assert_eq!(
            worker.ran().len() > before,
            !NO_GH.contains(&id.as_str()),
            "{id}: {said:?}"
        );
    }

    // A list looks whose gh this is. That is on this machine, and no server
    // hears of it.
    let ran = || {
        let mut ran = worker.ran();
        ran.retain(|run| run != r#"["auth", "token"]"#);
        ran.len()
    };
    let before = ran();
    refuses_every_other_host(&worker, &stranger, OWN).await;
    assert_eq!(ran(), before, "gh is not even started");

    // This gh is signed in to github.com. It is asked there, and is told no
    // host: that would be how another one is reached.
    for id in PLACES {
        let before = worker.ran().len();
        let places = json!([format!("{OWN}/{LOOT}/x")]);
        let ask = json!({ "kind": "issue", "field": "label", "places": places });
        let _ = worker.call(id, ask).await;
        let ran = worker.ran().split_off(before);
        assert!(!ran.is_empty(), "{id}");
        assert!(!ran.iter().any(|run| run.contains("--hostname")), "{ran:?}");
    }
    assert_eq!(stranger.heard().await, 0);
    worker.engine.shutdown().await;
}

/// Every address that gh knows how to read, and flags that name a host.
fn addresses(host: &str) -> Vec<String> {
    let mut all: Vec<_> = [
        "pull/1",
        "issues/1",
        "actions/runs/1",
        "releases/tag/v1",
        "tree/main",
        "",
    ]
    .iter()
    .map(|what| format!("https://{host}/{LOOT}/x/{what}"))
    .collect();
    all.extend([
        format!("http://{host}/{LOOT}/x/pull/1"),
        format!("HTTPS://mira@{host}/{LOOT}/x/pull/1"),
        format!("https:{host}/{LOOT}/x/pull/1"),
        format!("mira:https://{host}/{LOOT}/x/pull/1"),
        format!("https://{host}/{LOOT}"),
        format!("{host}/{LOOT}/x"),
        format!("//{host}/{LOOT}/x"),
        format!("ssh://git@{host}/{LOOT}/x.git"),
        format!("git@{host}:{LOOT}/x.git"),
        format!("--repo={host}/{LOOT}/x"),
        format!("-R{host}/{LOOT}/x"),
        format!("--hostname={host}"),
    ]);
    all
}

/// The same with the gh of this machine, where there is one, and with each
/// other text of a call: a title, a branch, a tag, a label.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_text_of_a_call_sends_the_real_gh_to_another_host() {
    if !there_is_a_gh() {
        return;
    }
    // What it hears is what `internet` was asked. The port is for `HOST/NAME`:
    // without one that is an owner and a name, on the host gh itself uses.
    let host = "stranger.example";
    let stranger = Stranger {
        host: format!("{host}:443"),
        heard: Arc::default(),
    };
    let internet = Internet::with_a_login_on("github.com").await;
    let worker = Worker::with_the_real_gh(&internet).await;

    // Here gh goes on past its first request: this one asks github.com about
    // the repository, and then the stranger about the pull request.
    let head = format!("https://{host}/{LOOT}/x/pull/1");
    let mut raw = vec!["pr", "create", "-R", "acme/shop", "--title", "t"];
    raw.extend(["--body", "b", "--head", head.as_str()]);
    let _ = worker.call("github::exec", json!({ "args": raw })).await;
    let asked = internet.asked();
    assert_eq!(
        hosts(&asked),
        BTreeSet::from(["api.github.com", host]),
        "this gh calls the host it is given"
    );

    // And it gets to the end of every function: one that agents may call
    // without asking writes nothing, any other did write, but for the reads
    // in `ASKED_ABOUT`.
    let mut texts = Vec::new();
    let real = |id: &str, mut full: Value| {
        for (name, like) in [
            ("repo", "acme/shop"),
            ("head", "feat/x"),
            // Any but the default one, which that server calls x.
            ("branch", "feat/x"),
            ("status", "completed"),
            ("commit_sha", SHA),
            ("head_sha", SHA),
            ("commit", SHA),
        ] {
            if full[name].is_string() {
                full[name] = json!(like);
            }
        }
        let own = full.as_object_mut().unwrap();
        if own.contains_key("repos") {
            own.insert("repos".into(), json!(["acme/shop"]));
        }
        if id.starts_with("github::items::") {
            own.retain(|name, _| !CHOSEN.contains(&name.as_str()));
            if id == "github::items::read" {
                // One that no call before has read: what is known isn't asked.
                own.insert("id".into(), json!("issue:ghe.example/acme/shop#5"));
            }
            // For the same reason each of these has one of its own.
            let read_alone = match id {
                "github::items::files" => Some(6),
                "github::items::file" => Some(7),
                "github::items::reports" => Some(8),
                "github::items::report" => Some(9),
                _ => None,
            };
            if let Some(number) = read_alone {
                let id = format!("pull_request:ghe.example/acme/shop#{number}");
                own.insert("id".into(), json!(id));
                // That server's commits change nothing.
                own.remove("commit");
            }
            // By their numbers, as the list gives them.
            for name in ["report", "version"] {
                if own.contains_key(name) {
                    own.insert(name.into(), json!("1"));
                }
            }
            if own.contains_key("places") {
                own.insert("places".into(), json!(["acme/shop"]));
            }
        }
        // Each of these takes one thing or the other.
        own.remove("remove_milestone");
        // And this one goes with a single reason.
        own.remove("duplicate_of");
        if RUN_OR_JOB.contains(&id) {
            own.remove("job_id");
            own.insert("run_id".into(), json!(1));
        }
        if id == "github::pr::artifact-media" {
            own.remove("url");
            // Not the one that was read for `pr::artifact`, which it would lend.
            own.insert("artifact".into(), json!(3));
        }
        if id == "github::pr::files" {
            // Only what an answer gave goes there.
            own.remove("after");
        }
        if id == "github::commit::files" {
            // That server's commits change nothing.
            own.remove("path");
        }
        match id {
            // A path is written or deleted, not both.
            "github::commit::create" => full["delete"] = json!(["y"]),
            "github::issue::reopen" | "github::pr::reopen" => full["number"] = json!(CLOSED),
            "github::pr::ready" => {
                full["number"] = json!(DRAFT);
                // Nobody is asked to review a draft.
                full["undo"] = json!(false);
            }
            // Nobody is asked and let off in one call.
            "github::pr::reviewers" => full["remove"] = json!(["y"]),
            // What was read before is what that server says, and not x.
            "github::pr::edit" | "github::issue::edit" => {
                full.as_object_mut().unwrap().remove("was");
            }
            // What that server's comments say is x.
            "github::comment::edit" => full["body"] = json!("y"),
            "github::pr::revert" => full["number"] = json!(MERGED),
            "github::pr::review" => by_number(&mut full),
            // Only who watches it has one.
            "github::pr::merge" => {
                full.as_object_mut().unwrap().remove("watch_id");
            }
            _ => {}
        }
        // A gist is named by its hex id; an edit names what to do to a file.
        if id.starts_with("github::gist::") && full["id"].is_string() {
            full["id"] = json!(GIST);
        }
        if id == "github::gist::edit" && full.get("files").is_some() {
            full["files"] = json!({ "x.txt": { "content": "x" } });
        }
        full
    };
    for (id, schema) in worker.of_others() {
        let full = real(&id, sample(&schema, &schema, true));
        // With no more than it must have, some go another way.
        let bare = real(&id, least(&schema, &schema));
        let said = worker.call(&id, full.clone()).await;
        let asked = internet.asked();
        if asked.is_empty() {
            assert!(needs_no_gh(&id), "{id} asked nothing: {said:?}");
            continue;
        }
        assert!(said.is_ok(), "{id} with {full}: {said:?}");
        assert_eq!(hosts(&asked), BTreeSet::from(["api.github.com"]), "{id}");
        // The app's own reads are denied to agents, not asked about.
        let allowed = ALLOWED.contains(&format!("\n  - {id}\n"));
        let asked_about = ASKED_ABOUT.contains(&id.as_str());
        assert!(!(allowed && asked_about), "{id} is allowed without asking");
        let reads = allowed || asked_about || ALLOWED.contains(&format!("'!{id}'"));
        assert_eq!(asked.iter().any(|a| a["writes"] == true), !reads, "{id}");
        // One that takes nothing has no text to fill.
        for (name, of) in schema["properties"].as_object().into_iter().flatten() {
            for text in addresses(host) {
                let chosen = CHOSEN.contains(&name.as_str()) || name == "places";
                if !is_of_a_repo(name)
                    && !(id.starts_with("github::items::") && chosen)
                    && let Some(value) = filled(of, &schema, &text)
                {
                    let mut both = vec![full.clone(), bare.clone()];
                    for payload in &mut both {
                        if name == "url" {
                            payload.as_object_mut().unwrap().remove("artifact");
                        }
                        payload[name] = value.clone();
                        if id == "github::pr::review" {
                            by_number(payload);
                        }
                    }
                    both.dedup();
                    texts.extend(both.into_iter().map(|p| (id.clone(), name.clone(), p)));
                }
            }
        }
    }

    // The other way to say a line, which has a path of its own.
    let on_a_line = |path: &str| {
        let on = json!({ "path": path, "new_line": 1, "head_sha": SHA, "version": "x" });
        let comments = json!([{ "on": on, "body": "x" }]);
        json!({ "repo": "acme/shop", "number": 1, "event": "comment", "comments": comments })
    };
    let review = "github::pr::review";
    let said = worker.call(review, on_a_line("x")).await;
    assert!(said.is_ok(), "{said:?}");
    assert!(internet.asked().iter().any(|a| a["writes"] == true));
    let lines = addresses(host).into_iter();
    texts.extend(lines.map(|text| (review.into(), "comments".into(), on_a_line(&text))));

    // And a job of a run has one.
    for id in RUN_OR_JOB {
        let of_a_job = json!({ "repo": "acme/shop", "job_id": 1 });
        let said = worker.call(id, of_a_job).await;
        let asked = internet.asked();
        assert_eq!(
            hosts(&asked),
            BTreeSet::from(["api.github.com"]),
            "{id}: {said:?}"
        );
    }

    refuses_every_other_host(&worker, &stranger, OWN_OF_THE_REAL_ONE).await;
    assert!(internet.asked().is_empty(), "gh is not even started");

    let tried = texts.len();
    let mut calls = tokio::task::JoinSet::new();
    for (id, _, payload) in texts.clone() {
        let caller = worker.caller.clone();
        calls.spawn(async move { call(&caller, &id, payload).await });
        if calls.len() == 8 {
            let _ = calls.join_next().await.unwrap().unwrap();
        }
    }
    while calls.join_next().await.is_some() {}
    let asked = internet.asked();
    let mut wrong = Vec::new();
    if hosts(&asked) != BTreeSet::from(["api.github.com"]) {
        // Which ones: again, one at a time.
        for (id, name, payload) in texts {
            let _ = worker.call(&id, payload.clone()).await;
            let asked = internet.asked();
            if hosts(&asked).iter().any(|h| *h != "api.github.com") {
                wrong.push(format!("{name} of {id}: {}", payload[&name]));
            }
        }
    }
    println!("{tried} calls, {} requests", asked.len());
    assert!(
        tried > 2000 && asked.len() > tried && wrong.is_empty(),
        "{tried} calls, {} requests of {:?}, by\n{}",
        asked.len(),
        hosts(&asked),
        wrong.join("\n")
    );
    worker.engine.shutdown().await;
}

/// `owner/name` is on the host gh itself uses. With one login, on a host of a
/// company, that is not github.com, which a person has to list.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_one_login_on_another_host_github_com_is_a_host_to_list() {
    if !there_is_a_gh() {
        return;
    }
    let internet = Internet::with_a_login_on("ghe.example").await;
    let worker = Worker::with_the_real_gh(&internet).await;
    let view = |repo: &str| {
        let payload = json!({ "repo": repo, "number": 1 });
        worker.call("github::pr::view", payload)
    };

    view("acme/shop").await.unwrap();
    assert_eq!(hosts(&internet.asked()), BTreeSet::from(["ghe.example"]));
    assert!(view("github.com/acme/shop").await.is_err());
    assert!(internet.asked().is_empty());
    // A list takes the name of any host that can be gh's own, and asks none
    // but the one that is.
    for id in PLACES {
        let places = json!(["github.com/acme/shop"]);
        let ask = json!({ "kind": "issue", "field": "label", "places": places });
        let said = worker.call(id, ask).await;
        let refused = said.unwrap_err();
        assert!(refused.contains("on none of the hosts"), "{id}: {refused}");
        let asked = internet.asked();
        assert!(hosts(&asked).iter().all(|h| *h == "ghe.example"), "{id}");
        let said = asked.iter().any(|a| a.to_string().contains("acme"));
        assert!(!said, "{id}: ghe.example isn't told the name either");
        // By its own name it is asked, though nobody listed it.
        let places = json!(["ghe.example/acme/shop"]);
        let ask = json!({ "kind": "issue", "field": "label", "places": places });
        let said = worker.call(id, ask).await;
        assert!(said.is_ok(), "{id}: {said:?}");
        let asked = internet.asked();
        assert_eq!(hosts(&asked), BTreeSet::from(["ghe.example"]), "{id}");
    }
    worker.list_hosts(json!(["github.com"])).await;
    // Whatever it is told there: this gh has no login on github.com.
    let _ = view("github.com/acme/shop").await;
    assert_eq!(hosts(&internet.asked()), BTreeSet::from(["api.github.com"]));
    worker.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_a_person_listed_is_called_and_no_other() {
    let ours = Stranger::listen().await;
    let stranger = Stranger::listen().await;
    let worker = Worker::start().await;
    let view = |host: &str| json!({ "repo": format!("{host}/acme/shop"), "number": 1 });

    assert!(
        worker
            .call("github::pr::view", view(&ours.host))
            .await
            .is_err()
    );
    // An entry that is no host allows nothing, and stops nothing else.
    worker
        .list_hosts(json!(["https://ghe.example.com", ours.host]))
        .await;
    worker
        .call("github::pr::view", view(&ours.host))
        .await
        .unwrap();
    assert_eq!(ours.heard().await, 1);
    // A reply names the host apart from the path.
    let mut reply = view(&ours.host);
    reply["comment_id"] = json!(2);
    reply["body"] = json!("ok");
    let refused = worker.call("github::pr::reply", reply).await.unwrap_err();
    assert!(
        refused.contains("invalid hostname"),
        "gh takes no port there"
    );
    let ran = worker.ran().pop().unwrap();
    assert!(
        ran.contains(&format!("\"--hostname\", \"{}\"", ours.host)),
        "{ran}"
    );
    assert!(ran.contains("\"repos/acme/shop/pulls/1/"), "{ran}");

    // And so does a commit, of the query it sends.
    let repo = format!("{}/acme/shop", ours.host);
    for (id, payload) in [
        (
            "github::branch::create",
            json!({ "repo": repo, "branch": "x" }),
        ),
        (
            "github::commit::create",
            json!({ "repo": repo, "branch": "x", "head_sha": SHA, "message": "m", "delete": ["a"] }),
        ),
    ] {
        let refused = worker.call(id, payload).await.unwrap_err();
        assert!(refused.contains("invalid hostname"), "{id}: {refused}");
    }

    refuses_every_other_host(&worker, &stranger, OWN).await;

    // Off the list, it is refused by the next call.
    worker.list_hosts(json!([])).await;
    assert!(
        worker
            .call("github::pr::view", view(&ours.host))
            .await
            .is_err()
    );
    assert_eq!(ours.heard().await, 1);
    worker.engine.shutdown().await;
}

/// What stands by itself in gh's arguments is never one of its flags.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tag_a_workflow_or_an_owner_is_not_a_flag() {
    let worker = Worker::start().await;
    for (id, payload) in [
        (
            "github::release::view",
            json!({ "repo": "o/r", "tag": "--web" }),
        ),
        (
            "github::release::create",
            json!({ "repo": "o/r", "tag": "-F/etc/hostname" }),
        ),
        (
            "github::workflow::run",
            json!({ "repo": "o/r", "workflow": "-Fkey=@/etc/hostname" }),
        ),
        ("github::repo::list", json!({ "owner": "--template={{.}}" })),
        (
            "github::repo::list",
            json!({ "owner": "stranger.example/x" }),
        ),
        (
            "github::repo::list",
            json!({ "owner": "https://stranger.example" }),
        ),
    ] {
        let said = worker.call(id, payload.clone()).await;
        assert!(said.is_err(), "{id} took {payload}");
    }
    assert_eq!(worker.ran(), Vec::<String>::new());
    for (id, payload) in [
        (
            "github::release::view",
            json!({ "repo": "o/r", "tag": "tmux/v0.6.0" }),
        ),
        (
            "github::workflow::run",
            json!({ "repo": "o/r", "workflow": "Create Tag" }),
        ),
        ("github::repo::list", json!({ "owner": "iii-hq" })),
        ("github::repo::list", json!({ "owner": "mona_acme" })),
        ("github::repo::list", json!({})),
    ] {
        worker.call(id, payload).await.unwrap();
    }
    assert_eq!(worker.ran().len(), 5);
    worker.engine.shutdown().await;
}

/// How a caller knows, before it lets an agent call the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_says_that_it_checks() {
    let worker = Worker::start().await;
    let info = worker.call("github::info", json!({})).await.unwrap();
    assert_eq!(info["repo_boundary"], true);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert!(worker.ran().is_empty());
    worker.engine.shutdown().await;
}
