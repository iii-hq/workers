//! A route with a `tag` against a stand-in admin API: the worker makes a key as the route's node
//! signs in, hands it over and keeps it nowhere. The daemon and the CLI are the scripts in
//! `tests/egress_fakes`.
//!
//! Unix only, as the stand-ins are scripts.

#![cfg(unix)]

mod stand_in;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tailscale::api::EngineCall;
use tailscale::config::{SharedConfig, WorkerConfig};
use tailscale::egress::config::RouteConfig;
use tailscale::egress::{Egress, RouteState};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const VALUE: &str = "tskey-auth-kMADE-SECRET";

struct Rig {
    egress: Egress,
    config: SharedConfig,
    api: MockServer,
    engine: stand_in::Shared,
    events: Arc<Mutex<Vec<RouteState>>>,
    root: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The admin API's answer to a new key, with `tags` on it.
fn made(tags: Value) -> Value {
    json!({
        "id": "kMADE",
        "key": VALUE,
        "capabilities": { "devices": { "create": {
            "reusable": false, "ephemeral": false, "preauthorized": true, "tags": tags,
        }}},
    })
}

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// What `auth::get_token` does.
#[derive(PartialEq)]
enum Credential {
    Given,
    Missing,
    NeverAnswers,
}

/// A route `home` with `tag:egress`; the admin API answers a request for a key with `answer`.
async fn rig(answer: ResponseTemplate) -> Rig {
    rig_with(answer, Credential::Given, |_| {}).await
}

async fn rig_with(
    answer: ResponseTemplate,
    credential: Credential,
    configure: impl FnOnce(&mut WorkerConfig),
) -> Rig {
    stand_in::allow_loopback();
    let api = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v2/tailnet/-/keys"))
        .respond_with(answer)
        .mount(&api)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v2/tailnet/-/keys/kMADE"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&api)
        .await;
    static RIGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let number = RIGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("ts-key-{}-{number}", std::process::id()));
    let fakes = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/egress_fakes");
    let mut config = WorkerConfig {
        tailscale_binary: fakes.join("tailscale").display().to_string(),
        ..WorkerConfig::default()
    };
    config.api.base_url = api.uri();
    config.egress.tailscaled_binary = fakes.join("tailscaled").display().to_string();
    config.egress.state_dir = root.display().to_string();
    let route = RouteConfig {
        exit_nodes: vec!["home".into()],
        socks5_port: stand_in::route_port(),
        tag: "tag:egress".into(),
        ..RouteConfig::default()
    };
    config.egress.routes.insert("home".into(), route);
    configure(&mut config);
    config.validate().unwrap();
    let engine: stand_in::Shared = Arc::new(Mutex::new(stand_in::Engine {
        token_hook: match credential {
            Credential::Missing => None,
            _ => stand_in::hook_token(),
        },
        ..stand_in::Engine::default()
    }));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let answers = stand_in::engine(engine.clone());
    let silent = credential == Credential::NeverAnswers;
    let call: EngineCall = Arc::new(move |function: String, payload| {
        if silent && function == "auth::get_token" {
            return Box::pin(std::future::pending());
        }
        answers(function, payload)
    });
    let config = config.into_shared();
    let egress = Egress::new(
        config.clone(),
        call,
        Arc::new(move |event| sink.lock().unwrap().push(event.state)),
    );
    Rig {
        egress,
        config,
        api,
        engine,
        events,
        root,
    }
}

impl Rig {
    async fn requests(&self, verb: &str) -> Vec<Request> {
        let all = self.api.received_requests().await.unwrap();
        all.into_iter()
            .filter(|request| request.method.as_str() == verb)
            .collect()
    }

    /// Runs passes until `done`, for up to ten seconds; the route's state then.
    async fn pass_until(&self, done: impl AsyncFn(&Self) -> bool) -> RouteState {
        for _ in 0..100 {
            self.egress.tick().await;
            if done(self).await {
                return self.egress.state("home").unwrap();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never got there: {:?}", self.egress.state("home"));
    }

    /// Runs passes until the route is down for a reason with `text` in it.
    async fn down_because(&self, text: &str) -> String {
        let state = self
            .pass_until(async |rig| {
                let state = rig.egress.state("home");
                state.is_some_and(|s| s.reason.is_some_and(|reason| reason.contains(text)))
            })
            .await;
        assert!(!state.up);
        state.reason.unwrap()
    }

    /// Requests for a key so far, after a pass `later` than the last one.
    async fn asked_after(&self, later: Duration) -> usize {
        self.egress.backdate_sign_ins(later).await;
        self.egress.tick().await;
        self.requests("POST").await.len()
    }

    async fn deleted(&self) -> usize {
        self.requests("DELETE").await.len()
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.join("home").join(name)
    }
}

#[tokio::test]
async fn a_route_with_a_tag_signs_in_with_a_key_of_its_own_kept_nowhere() {
    let rig = rig(ok(made(json!(["tag:egress"])))).await;
    rig.pass_until(async |rig| rig.file("up.key").exists())
        .await;

    let asked = rig.requests("POST").await;
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].body_json::<Value>().unwrap(),
        json!({
            "keyType": "auth",
            "description": "iii egress route home",
            "expirySeconds": 600,
            "capabilities": { "devices": { "create": {
                "reusable": false, "ephemeral": false, "preauthorized": true,
                "tags": ["tag:egress"],
            }}},
        })
    );
    assert_eq!(std::fs::read_to_string(rig.file("up.key")).unwrap(), VALUE);
    let args = std::fs::read_to_string(rig.file("up.args")).unwrap();
    assert!(!args.contains("SECRET"), "{args}");
    assert!(!rig.file("auth-key").exists(), "the key file is removed");

    // The node is still signing in: no second key, and the first one is not deleted.
    rig.egress.tick().await;
    assert_eq!(rig.requests("POST").await.len(), 1);
    assert!(rig.requests("DELETE").await.is_empty());

    let calls = format!("{:?}", rig.engine.lock().unwrap().calls);
    assert!(!calls.contains("secrets::") && !calls.contains("SECRET"));
    let events = format!("{:?}", rig.events.lock().unwrap());
    assert!(!events.is_empty() && !events.contains("SECRET"));
}

const MINUTE: Duration = Duration::from_secs(61);
const TEN_MINUTES: Duration = Duration::from_secs(10 * 60);

#[tokio::test]
async fn a_key_with_other_tags_is_deleted_and_never_used() {
    let rig = rig(ok(made(json!(["tag:egress", "tag:server"])))).await;
    let reason = rig.down_because("only tag:egress").await;
    rig.pass_until(async |rig| rig.deleted().await == 1).await;
    assert!(!rig.file("up.args").exists(), "the node was not signed in");

    // Until ten minutes have passed it says the same and makes no other key.
    assert_eq!(rig.asked_after(MINUTE).await, 1);
    assert_eq!(rig.egress.state("home").unwrap().reason, Some(reason));
    assert_eq!(rig.asked_after(TEN_MINUTES).await, 2);
}

#[tokio::test]
async fn a_key_the_node_was_refused_with_is_deleted() {
    let rig = rig(ok(made(json!(["tag:egress"])))).await;
    std::fs::create_dir_all(rig.root.join("home")).unwrap();
    std::fs::write(rig.file("up.refuse"), "").unwrap();
    rig.down_because("could not sign in").await;
    rig.pass_until(async |rig| rig.deleted().await == 1).await;
    assert_eq!(rig.asked_after(MINUTE).await, 1);

    // Changed settings start over.
    let mut changed = (*rig.config.load_full()).clone();
    changed.egress.routes.get_mut("home").unwrap().hostname = "other".into();
    rig.config.store(Arc::new(changed));
    rig.pass_until(async |rig| rig.requests("POST").await.len() == 2)
        .await;

    // So does another daemon binary.
    let mut changed = (*rig.config.load_full()).clone();
    let other = rig.root.join("tailscaled");
    std::os::unix::fs::symlink(&changed.egress.tailscaled_binary, &other).unwrap();
    changed.egress.tailscaled_binary = other.display().to_string();
    rig.config.store(Arc::new(changed));
    rig.pass_until(async |rig| rig.requests("POST").await.len() == 3)
        .await;
}

#[tokio::test]
async fn a_key_whose_sign_in_took_too_long_is_left_to_expire() {
    let answer = ok(made(json!(["tag:egress"])));
    let rig = rig_with(answer, Credential::Given, |config| {
        // A CLI that hangs over `up`, in the process the worker kills.
        let root = PathBuf::from(&config.egress.state_dir);
        std::fs::create_dir_all(&root).unwrap();
        let slow = root.join("slow");
        let script = format!(
            "#!/bin/sh\ncase \" $* \" in *\" up \"*) exec sleep 30 ;; esac\nexec '{}' \"$@\"\n",
            config.tailscale_binary
        );
        std::fs::write(&slow, script).unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o700)).unwrap();
        config.tailscale_binary = slow.display().to_string();
        config.command_timeout_ms = 2_000;
    })
    .await;
    rig.down_because("could not sign in: the Tailscale CLI timed out")
        .await;
    assert_eq!(rig.asked_after(MINUTE).await, 1);
    assert_eq!(rig.deleted().await, 0, "the node may still be using it");
}

#[tokio::test]
async fn an_unclear_answer_waits_as_long_as_a_key_would_last() {
    let rig = rig(ResponseTemplate::new(503)).await;
    rig.down_because("if a key was made").await;
    assert_eq!(rig.asked_after(MINUTE).await, 1);
    assert_eq!(rig.asked_after(TEN_MINUTES).await, 2);
}

#[tokio::test]
async fn a_refused_request_is_tried_again_after_a_minute() {
    let refusal = json!({ "message": "requested tags are invalid or not permitted" });
    let rig = rig(ResponseTemplate::new(400).set_body_json(refusal)).await;
    let reason = rig.down_because("not permitted").await;
    assert!(!reason.contains("if a key was made"), "{reason}");
    assert_eq!(rig.asked_after(MINUTE).await, 2);
}

#[tokio::test]
async fn a_key_answered_without_its_value_is_deleted() {
    let mut answer = made(json!(["tag:egress"]));
    answer.as_object_mut().unwrap().remove("key");
    let rig = rig(ok(answer)).await;
    rig.down_because("did not answer its value").await;
    rig.pass_until(async |rig| rig.deleted().await == 1).await;
    assert_eq!(rig.asked_after(MINUTE).await, 1);
}

/// Takes fifteen seconds: the limit itself.
#[tokio::test]
async fn a_slow_admin_api_holds_a_pass_up_for_fifteen_seconds_at_most() {
    let answer = ok(made(json!(["tag:egress"]))).set_delay(Duration::from_secs(60));
    let rig = rig(answer).await;
    rig.down_because("no key within 15 s").await;
    assert_eq!(rig.asked_after(MINUTE).await, 1);
}

/// Takes fifteen seconds as well.
#[tokio::test]
async fn a_slow_credential_holds_a_pass_up_no_longer() {
    let answer = ok(made(json!(["tag:egress"])));
    let rig = rig_with(answer, Credential::NeverAnswers, |_| {}).await;
    rig.down_because("no credential within 15 s; no key was asked for")
        .await;
    assert!(rig.requests("POST").await.is_empty());
}

#[tokio::test]
async fn without_a_credential_nothing_starts() {
    let rig = rig_with(ok(made(json!(["tag:egress"]))), Credential::Missing, |_| {}).await;
    rig.down_because("no_credentials:").await;
    let state = rig.egress.state("home").unwrap();
    assert!(!state.daemon && !rig.root.join("home").exists());
    assert!(rig.requests("POST").await.is_empty());
}
