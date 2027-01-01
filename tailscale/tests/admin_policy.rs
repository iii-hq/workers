//! `tailscale::policy::*` against a stand-in that keeps a policy file and its
//! etag, validates like the admin API (400 for a file that does not parse, a
//! message and per-source errors for failing tests) and refuses a stale save.

mod stand_in;

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use stand_in::{Flush, World, hook_token, world};
use tailscale::api::Api;
use tailscale::config::{SharedConfig, WorkerConfig};
use tailscale::functions::policy::{
    self, GetInput, PolicyInput, PreviewInput, RollbackInput, SaveOutput, SetInput,
};
use wiremock::matchers::{body_string, method, path, query_param};
use wiremock::{Mock, Request, Respond, ResponseTemplate};

const TODAY: &str = "{\n  // everyone reaches everything\n  \"grants\": [{\"src\": [\"*\"], \"dst\": [\"*\"], \"ip\": [\"*\"]}],\n}";
const CLOSED: &str = "{\n  \"tagOwners\": {\"tag:tv\": [\"autogroup:admin\"]},\n  \"grants\": [{\"src\": [\"autogroup:member\"], \"dst\": [\"*\"], \"ip\": [\"*\"]}],\n  \"tests\": [{\"src\": \"tag:tv\", \"deny\": [\"tag:hub:49134\"]}],\n}";

#[derive(Default)]
struct Tailnet {
    policy: String,
    version: u32,
    saves: u32,
    /// The body of every validate call, as sent.
    validated: Vec<String>,
    /// What the validator answers with 200, as JSON, in place of its own reading.
    validator_says: Option<&'static str>,
    /// Save, then answer 503 (a timeout after the change landed).
    fail_after_save: bool,
    /// Answer a save with 503 and save nothing.
    fail_before_save: bool,
    /// Save, then break the answer off: 200 with a JSON type and a body that is not JSON.
    garble_after_save: bool,
    /// Refuse the save itself with this status.
    refuse_save: Option<u16>,
    /// Leave the ETag out of the answer to a save.
    no_etag_after_save: bool,
    /// The MagicDNS domain of the tailnet the credentials reach; empty lists no devices.
    domain: String,
}

fn etag(version: u32) -> String {
    format!("\"v{version}\"")
}

#[derive(Clone)]
struct PolicyApi(Arc<Mutex<Tailnet>>);

impl Respond for PolicyApi {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut tailnet = self.0.lock().unwrap();
        let body = String::from_utf8_lossy(&request.body).to_string();
        let path = request
            .url
            .path()
            .replace("/tailnet/example.com/", "/tailnet/-/");
        match (request.method.as_str(), path.as_str()) {
            ("GET", "/api/v2/tailnet/-/acl") => ResponseTemplate::new(200)
                .insert_header("ETag", etag(tailnet.version).as_str())
                .insert_header("Content-Type", "application/hujson")
                .set_body_string(tailnet.policy.clone()),
            ("POST", "/api/v2/tailnet/-/acl") => {
                let if_match = request
                    .headers
                    .get("if-match")
                    .and_then(|v| v.to_str().ok());
                if if_match != Some(etag(tailnet.version).as_str()) {
                    return ResponseTemplate::new(412)
                        .set_body_json(json!({"message": "precondition failed"}));
                }
                if tailnet.fail_before_save {
                    return ResponseTemplate::new(503);
                }
                if let Some(status) = tailnet.refuse_save {
                    return ResponseTemplate::new(status).set_body_json(json!({"message": "no"}));
                }
                tailnet.policy = body;
                tailnet.version += 1;
                tailnet.saves += 1;
                if tailnet.fail_after_save {
                    return ResponseTemplate::new(503);
                }
                let answer = ResponseTemplate::new(200);
                let answer = if tailnet.no_etag_after_save {
                    answer
                } else {
                    answer.insert_header("ETag", etag(tailnet.version).as_str())
                };
                if tailnet.garble_after_save {
                    return answer.set_body_raw("{\"grants\": [", "application/json");
                }
                answer.set_body_raw(tailnet.policy.clone(), "application/hujson")
            }
            ("POST", "/api/v2/tailnet/-/acl/validate") => {
                tailnet.validated.push(body.clone());
                if let Some(answer) = tailnet.validator_says {
                    return ResponseTemplate::new(200).set_body_raw(answer, "application/json");
                }
                if body.contains("BROKEN") {
                    ResponseTemplate::new(400)
                        .set_body_json(json!({"message": "line 2: unexpected token"}))
                } else if body.contains("tag:hub:3113") && body.contains("\"accept\"") {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "message": "test(s) failed",
                        "data": [{"user": "person@example.com", "errors": ["tag:hub:3113 should be accepted"]}],
                    }))
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({}))
                }
            }
            ("GET", "/api/v2/tailnet/-/devices") if !tailnet.domain.is_empty() => {
                ResponseTemplate::new(200).set_body_json(json!({"devices": [
                    {"name": "shared.other.ts.net", "isExternal": true},
                    {"name": format!("hub.{}", tailnet.domain), "isExternal": false},
                ]}))
            }
            ("GET", "/api/v2/tailnet/-/devices") => ResponseTemplate::new(403).set_body_json(
                json!({"message": "calling actor does not have enough permissions"}),
            ),
            _ => ResponseTemplate::new(404),
        }
    }
}

async fn tailnet(required: Vec<Value>) -> (World, Arc<Mutex<Tailnet>>) {
    tailnet_named("-", required).await
}

async fn tailnet_named(name: &str, required: Vec<Value>) -> (World, Arc<Mutex<Tailnet>>) {
    let w = world(hook_token(), |api| {
        api.tailnet = name.to_string();
        api.policy_required_tests = required;
    })
    .await;
    let at = |rest: &str| path(format!("/api/v2/tailnet/{name}{rest}"));
    let state = Arc::new(Mutex::new(Tailnet {
        policy: TODAY.into(),
        version: 1,
        domain: "tail-a.ts.net".into(),
        ..Tailnet::default()
    }));
    Mock::given(method("GET"))
        .and(at("/devices"))
        .respond_with(PolicyApi(state.clone()))
        .mount(&w.server)
        .await;
    Mock::given(at("/acl"))
        .respond_with(PolicyApi(state.clone()))
        .mount(&w.server)
        .await;
    Mock::given(method("POST"))
        .and(at("/acl/validate"))
        .respond_with(PolicyApi(state.clone()))
        .mount(&w.server)
        .await;
    (w, state)
}

/// An input as a worker's call delivers it: the engine adds `_caller_worker_id`.
fn input<T: DeserializeOwned>(mut payload: Value) -> T {
    payload["_caller_worker_id"] = json!("w1");
    serde_json::from_value(payload).unwrap()
}

/// The record kept for rollback, as the state worker holds it in memory.
fn kept(w: &World) -> Option<Value> {
    let key = ("tailscale-policy".to_string(), "previous".to_string());
    w.engine.lock().unwrap().state.get(&key).cloned()
}

fn plan(w: &World, flushes: &[Flush]) {
    w.engine.lock().unwrap().flushes = flushes.iter().copied().collect();
}

async fn save(w: &World, policy: &str) -> Result<SaveOutput, String> {
    let etag = policy::get(&w.api, GetInput {}).await.unwrap().etag;
    policy::set(&w.api, input(json!({"policy": policy, "etag": etag}))).await
}

async fn roll_back(w: &World, id: &str, force: bool) -> Result<SaveOutput, String> {
    policy::rollback(&w.api, input(json!({"rollback_id": id, "force": force}))).await
}

#[tokio::test]
async fn set_saves_a_valid_policy_and_rollback_restores_the_old_one() {
    let (w, tailnet) = tailnet(vec![]).await;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    assert_eq!(
        read.policy, TODAY,
        "HuJSON comes back as stored, comments included"
    );

    let saved = policy::set(
        &w.api,
        input(json!({"policy": CLOSED, "etag": read.etag.clone()})),
    )
    .await
    .unwrap();
    assert!(saved.validation.valid);
    assert_eq!(saved.previous_etag, read.etag);
    assert!(saved.recorded && saved.record_error.is_none());
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    let back = policy::rollback(
        &w.api,
        input(json!({"rollback_id": saved.rollback_id.clone(), "force": false})),
    )
    .await
    .unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
    assert_ne!(back.rollback_id, saved.rollback_id);

    // The rollback can itself be undone.
    policy::rollback(
        &w.api,
        input(json!({"rollback_id": back.rollback_id, "force": false})),
    )
    .await
    .unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
}

#[tokio::test]
async fn an_invalid_policy_saves_nothing() {
    let (w, tailnet) = tailnet(vec![]).await;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let error = policy::set(&w.api, input(json!({"policy": BROKEN, "etag": read.etag})))
        .await
        .unwrap_err();
    assert!(error.starts_with("policy_invalid:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
    assert!(
        w.engine.lock().unwrap().state.is_empty(),
        "nothing kept for an unsaved policy"
    );
}

#[tokio::test]
async fn required_tests_guard_against_a_lockout() {
    // "My own devices must keep reaching the console": a policy that drops them fails.
    let required = vec![json!({"src": "person@example.com", "accept": ["tag:hub:3113"]})];
    let (w, tailnet) = tailnet(required).await;

    let checked = policy::validate(&w.api, input(json!({"policy": CLOSED})))
        .await
        .unwrap();
    assert!(!checked.valid);
    assert_eq!(checked.required_tests, 1);
    assert_eq!(
        checked.failures[0].errors,
        vec!["tag:hub:3113 should be accepted"]
    );
    // The required test was sent inside a copy of the policy, beside its own test.
    let sent: Value =
        serde_json::from_str(tailnet.lock().unwrap().validated.last().unwrap()).unwrap();
    assert_eq!(sent["tests"].as_array().unwrap().len(), 2);

    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let error = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": read.etag})))
        .await
        .unwrap_err();
    assert!(error.contains("should be accepted"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn a_stale_etag_saves_nothing() {
    let (w, tailnet) = tailnet(vec![]).await;
    let error = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": "\"v0\""})))
        .await
        .unwrap_err();
    assert!(error.starts_with("conflict:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn rollback_refuses_after_someone_else_changed_the_policy() {
    let (w, tailnet) = tailnet(vec![]).await;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let saved = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": read.etag})))
        .await
        .unwrap();
    {
        // An edit in the admin console.
        let mut t = tailnet.lock().unwrap();
        t.policy = "{\"grants\": []}".into();
        t.version += 1;
    }
    let error = policy::rollback(
        &w.api,
        input(json!({"rollback_id": saved.rollback_id.clone(), "force": false})),
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("conflict:"), "{error}");
    let wrong = policy::rollback(&w.api, input(json!({"rollback_id": "0000", "force": true})))
        .await
        .unwrap_err();
    assert!(wrong.starts_with("conflict:"), "{wrong}");
    policy::rollback(
        &w.api,
        input(json!({"rollback_id": saved.rollback_id, "force": true})),
    )
    .await
    .unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn without_a_place_for_the_previous_policy_nothing_is_saved() {
    let (w, tailnet) = tailnet(vec![]).await;
    // A state worker that refuses the claim.
    let engine = w.engine.clone();
    let refusing = tailscale::api::Api::new(
        {
            let mut config = tailscale::config::WorkerConfig::default();
            config.api.base_url = w.server.uri();
            config.into_shared()
        },
        std::sync::Arc::new(move |function: String, payload: Value| {
            let inner = stand_in::engine(engine.clone());
            Box::pin(async move {
                if function == "state::claim-namespace" {
                    Err("remote error (function_not_found): state::claim-namespace".to_string())
                } else {
                    inner(function, payload).await
                }
            })
        }),
    );
    let read = policy::get(&refusing, GetInput {}).await.unwrap();
    let error = policy::set(
        &refusing,
        input(json!({"policy": CLOSED, "etag": read.etag})),
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("rollback_unavailable:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn a_save_that_may_have_landed_keeps_its_rollback_point() {
    let (w, tailnet) = tailnet(vec![]).await;
    tailnet.lock().unwrap().fail_after_save = true;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let error = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": read.etag})))
        .await
        .unwrap_err();
    assert!(error.starts_with("unavailable:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED, "it landed");
    tailnet.lock().unwrap().fail_after_save = false;

    // The version it replaced is still kept: a forced rollback restores it, by the id the
    // error names.
    let id = kept(&w).unwrap()["id"].as_str().unwrap().to_string();
    assert!(error.contains(&id), "{error}");
    assert!(
        !error.contains("still kept"),
        "none was kept before: {error}"
    );
    policy::rollback(&w.api, input(json!({"rollback_id": id, "force": true})))
        .await
        .unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn a_record_written_before_the_claim_is_dropped() {
    let (w, tailnet) = tailnet(vec![]).await;
    // Planted through the public state functions before this worker claimed the scope.
    w.engine.lock().unwrap().state.insert(
        ("tailscale-policy".into(), "previous".into()),
        json!({"id": "planted", "policy": "{\"grants\": []}", "etag": "x", "replaced_by": "\"v1\"", "kept_at": 0}),
    );
    let error = policy::rollback(
        &w.api,
        input(json!({"rollback_id": "planted", "force": false})),
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("nothing_to_roll_back:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn a_cleanup_cut_short_runs_again() {
    let (w, tailnet) = tailnet(vec![]).await;
    {
        // The scope is already claimed, but the cleanup never finished: no marker.
        let mut engine = w.engine.lock().unwrap();
        engine.claimed.push("tailscale-policy".into());
        engine.state.insert(
            ("tailscale-policy".into(), "previous".into()),
            json!({"id": "planted", "policy": "{}", "etag": "x", "replaced_by": "\"v1\"", "kept_at": 0}),
        );
    }
    let error = policy::rollback(
        &w.api,
        input(json!({"rollback_id": "planted", "force": false})),
    )
    .await
    .unwrap_err();
    assert!(error.starts_with("nothing_to_roll_back:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn without_a_way_to_tell_the_tailnet_nothing_is_saved() {
    let (w, tailnet) = tailnet(vec![]).await;
    // Credentials that may not list devices, with `tailnet: "-"`.
    tailnet.lock().unwrap().domain.clear();
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let error = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": read.etag})))
        .await
        .unwrap_err();
    assert!(
        error.starts_with("rollback_unavailable:") && error.contains("api.tailnet"),
        "{error}"
    );
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn a_version_kept_on_another_tailnet_is_never_restored() {
    let (w, tailnet) = tailnet(vec![]).await;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    let saved = policy::set(&w.api, input(json!({"policy": CLOSED, "etag": read.etag})))
        .await
        .unwrap();
    // Same settings, but the auth worker now hands out another account's token.
    tailnet.lock().unwrap().domain = "tail-b.ts.net".into();
    let rollback = || {
        policy::rollback(
            &w.api,
            input(json!({"rollback_id": saved.rollback_id.clone(), "force": true})),
        )
    };
    let error = rollback().await.unwrap_err();
    assert!(error.contains("another tailnet"), "{error}");
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED, "nothing was saved");

    tailnet.lock().unwrap().domain = "Tail-A.ts.net".into();
    rollback().await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

/// Does not parse.
const BROKEN: &str = "{ BROKEN";
const OPEN: &str = "{\"grants\": [{\"src\": [\"*\"], \"dst\": [\"*:22\"], \"ip\": [\"*\"]}]}";

#[tokio::test]
async fn nothing_is_saved_until_the_rollback_point_is_persisted() {
    for (ending, code) in [
        (Flush::Fails, "rollback_unavailable:"),
        (Flush::Unacknowledged, "rollback_unavailable:"),
        (Flush::Volatile, "rollback_unavailable:"),
        (Flush::Conflict, "conflict:"),
    ] {
        let (w, tailnet) = tailnet(vec![]).await;
        // Nothing kept before: nothing is left behind, not even in memory.
        plan(&w, &[ending]);
        let error = save(&w, CLOSED).await.unwrap_err();
        assert!(error.starts_with(code), "{error}");
        assert_eq!(tailnet.lock().unwrap().saves, 0, "{error}");
        assert!(kept(&w).is_none(), "{error}");

        // A version kept before stays the one to roll back to, for `set` and `rollback` alike.
        let first = save(&w, CLOSED).await.unwrap();
        let before = kept(&w);
        plan(&w, &[ending]);
        let error = save(&w, OPEN).await.unwrap_err();
        assert!(error.starts_with(code), "{error}");
        plan(&w, &[ending]);
        let error = roll_back(&w, &first.rollback_id, false).await.unwrap_err();
        assert!(error.starts_with(code), "{error}");
        assert_eq!(tailnet.lock().unwrap().saves, 1, "{error}");
        assert_eq!(kept(&w), before, "{error}");

        roll_back(&w, &first.rollback_id, false).await.unwrap();
        assert_eq!(tailnet.lock().unwrap().policy, TODAY);
    }
}

#[tokio::test]
async fn every_write_of_the_rollback_point_asks_to_be_persisted() {
    let (w, tailnet) = tailnet(vec![]).await;
    save(&w, CLOSED).await.unwrap();
    // A refused save puts the earlier point back, persisted too.
    tailnet.lock().unwrap().refuse_save = Some(403);
    save(&w, OPEN).await.unwrap_err();
    let engine = w.engine.lock().unwrap();
    let writes: Vec<_> = engine
        .calls
        .iter()
        .filter(|(id, payload)| {
            id == "tailscale::state::compare-and-set" && payload["key"] == "previous"
        })
        .collect();
    assert_eq!(writes.len(), 4, "keep, note, keep, put back");
    assert!(writes.iter().all(|(_, payload)| payload["durable"] == true));
}

#[tokio::test]
async fn an_error_says_when_the_earlier_rollback_point_may_be_lost() {
    let (w, tailnet) = tailnet(vec![]).await;
    save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    // The flush fails for the new point, and putting the earlier one back is not confirmed.
    for ending in [Flush::Fails, Flush::Unacknowledged, Flush::Volatile] {
        plan(&w, &[Flush::Fails, ending]);
        let error = save(&w, OPEN).await.unwrap_err();
        assert!(error.contains("the policy was not changed"), "{error}");
        assert!(error.contains("did not confirm"), "{error}");
        assert_eq!(kept(&w), before, "it is back in memory");
        assert_eq!(tailnet.lock().unwrap().saves, 1);
    }
}

#[tokio::test]
async fn a_refused_save_puts_the_earlier_rollback_point_back() {
    let (w, tailnet) = tailnet(vec![]).await;
    tailnet.lock().unwrap().refuse_save = Some(403);
    let error = save(&w, CLOSED).await.unwrap_err();
    assert!(error.starts_with("forbidden:"), "{error}");
    assert!(kept(&w).is_none(), "there was none before");

    tailnet.lock().unwrap().refuse_save = None;
    let first = save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    tailnet.lock().unwrap().refuse_save = Some(403);
    let error = save(&w, OPEN).await.unwrap_err();
    assert!(!error.contains("did not confirm"), "{error}");
    assert_eq!(kept(&w), before);

    tailnet.lock().unwrap().refuse_save = None;
    roll_back(&w, &first.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn a_saved_policy_that_could_not_be_noted_is_still_a_success() {
    // Conflict leaves the first record; the others leave the noted one in memory.
    for ending in [Flush::Fails, Flush::Unacknowledged, Flush::Conflict] {
        let (w, tailnet) = tailnet(vec![]).await;
        plan(&w, &[Flush::Persisted, ending]);
        let saved = save(&w, CLOSED).await.unwrap();
        assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
        assert!(!saved.recorded);
        assert!(saved.record_error.is_some());
        assert_eq!(saved.etag.as_deref(), Some("\"v2\""));

        if ending == Flush::Conflict {
            let error = roll_back(&w, &saved.rollback_id, false).await.unwrap_err();
            assert!(error.contains("force=true"), "{error}");
        }
        roll_back(&w, &saved.rollback_id, true).await.unwrap();
        assert_eq!(tailnet.lock().unwrap().policy, TODAY);
    }
}

#[tokio::test]
async fn a_save_stands_whatever_becomes_of_its_answer() {
    let (w, tailnet) = tailnet(vec![]).await;
    tailnet.lock().unwrap().garble_after_save = true;
    let saved = save(&w, CLOSED).await.unwrap();
    assert!(saved.recorded, "{:?}", saved.record_error);
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    // Without an ETag in the answer, the version is read back.
    tailnet.lock().unwrap().garble_after_save = false;
    tailnet.lock().unwrap().no_etag_after_save = true;
    let saved = save(&w, OPEN).await.unwrap();
    assert_eq!(saved.etag.as_deref(), Some("\"v3\""));
    assert!(saved.recorded);
    roll_back(&w, &saved.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
}

#[tokio::test]
async fn a_marker_planted_before_the_claim_protects_nothing() {
    let (w, tailnet) = tailnet(vec![]).await;
    {
        let mut engine = w.engine.lock().unwrap();
        let scope = || "tailscale-policy".to_string();
        engine.state.insert((scope(), "clean".into()), json!(true));
        engine.state.insert(
            (scope(), "previous".into()),
            json!({"id": "planted", "policy": "{}", "etag": "x", "replaced_by": "\"v1\"", "kept_at": 0, "tailnet": "tailnet:tail-a.ts.net"}),
        );
    }
    let error = roll_back(&w, "planted", true).await.unwrap_err();
    assert!(error.starts_with("nothing_to_roll_back:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
}

#[tokio::test]
async fn a_kept_version_that_names_no_tailnet_is_never_restored() {
    let (w, tailnet) = tailnet(vec![]).await;
    let saved = save(&w, CLOSED).await.unwrap();
    let mut record = kept(&w).unwrap();
    record.as_object_mut().unwrap().remove("tailnet");
    let key = ("tailscale-policy".to_string(), "previous".to_string());
    w.engine.lock().unwrap().state.insert(key, record);
    let error = roll_back(&w, &saved.rollback_id, true).await.unwrap_err();
    assert!(error.starts_with("conflict:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    // It does not stand in the way of the next save.
    save(&w, OPEN).await.unwrap();
}

/// The stand-in engine, with a look at each call before it is answered.
fn watched(
    w: &World,
    config: SharedConfig,
    look: impl Fn(&str, &Value) + Send + Sync + 'static,
) -> Api {
    let engine = stand_in::engine(w.engine.clone());
    Api::new(
        config,
        Arc::new(move |function: String, payload: Value| {
            look(&function, &payload);
            engine(function, payload)
        }),
    )
}

fn settings(w: &World, tailnet: &str) -> WorkerConfig {
    let mut config = WorkerConfig::default();
    config.api.base_url = w.server.uri();
    config.api.tailnet = tailnet.to_string();
    config
}

#[tokio::test]
async fn settings_that_change_during_a_save_do_not_move_it() {
    let (mut w, tailnet) = tailnet_named("example.com", vec![]).await;
    let shared = settings(&w, "example.com").into_shared();
    let (other, moving) = (Arc::new(settings(&w, "other.example.com")), shared.clone());
    // The settings name another tailnet once the rollback point is written, right before the save.
    w.api = watched(&w, shared.clone(), move |_, payload| {
        if payload["durable"] == true {
            moving.store(other.clone());
        }
    });
    let saved = save(&w, CLOSED).await.unwrap();
    assert!(saved.recorded);
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    // Under the other name the version is not restored, even with force.
    let error = roll_back(&w, &saved.rollback_id, true).await.unwrap_err();
    assert!(error.contains("another tailnet"), "{error}");
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    shared.store(Arc::new(settings(&w, "example.com")));
    roll_back(&w, &saved.rollback_id, true).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
    for request in w.server.received_requests().await.unwrap() {
        assert!(
            request
                .url
                .path()
                .starts_with("/api/v2/tailnet/example.com/")
        );
    }
}

#[tokio::test]
async fn a_save_uses_one_token_from_start_to_end() {
    let (mut w, tailnet) = tailnet(vec![]).await;
    let read = policy::get(&w.api, GetInput {}).await.unwrap();
    // Every answer is another token, and none lasts long enough to be kept.
    let (engine, count) = (w.engine.clone(), Mutex::new(0));
    w.api = watched(&w, settings(&w, "-").into_shared(), move |function, _| {
        if function == "auth::get_token" {
            let mut count = count.lock().unwrap();
            *count += 1;
            let soon = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 50;
            engine.lock().unwrap().token_hook =
                Some(json!({"access_token": format!("token-{count}"), "expires_at": soon}));
        }
    });
    // A token refused in the middle ends the save: another one may reach another tailnet.
    tailnet.lock().unwrap().refuse_save = Some(401);
    let set = |etag: String| policy::set(&w.api, input(json!({"policy": CLOSED, "etag": etag})));
    let error = set(read.etag.clone()).await.unwrap_err();
    assert!(error.starts_with("unauthorized:"), "{error}");
    assert!(kept(&w).is_none());
    tailnet.lock().unwrap().refuse_save = None;
    let saved = set(read.etag).await.unwrap();
    roll_back(&w, &saved.rollback_id, false).await.unwrap();

    let mut tokens: Vec<String> = Vec::new();
    for request in w.server.received_requests().await.unwrap() {
        let token = request.headers["authorization"].to_str().unwrap();
        if tokens.last().is_none_or(|last| last != token) {
            tokens.push(token.to_string());
        }
    }
    // The read before, then one for each of the two saves and the rollback.
    let expected = ["hook-token", "token-1", "token-2", "token-3"];
    assert_eq!(tokens, expected.map(|token| format!("Bearer {token}")));
}

#[tokio::test]
async fn overlapping_saves_keep_the_earlier_rollback_point() {
    let (w, tailnet) = tailnet(vec![]).await;
    save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    tailnet.lock().unwrap().refuse_save = Some(403);
    w.engine.lock().unwrap().calls.clear();
    let (one, two) = tokio::join!(save(&w, OPEN), save(&w, TODAY));
    for error in [one.unwrap_err(), two.unwrap_err()] {
        assert!(error.starts_with("forbidden:"), "{error}");
    }
    assert_eq!(kept(&w), before);

    // One after the other: each stages over the earlier point and puts it back before the next.
    let engine = w.engine.lock().unwrap();
    let writes: Vec<&Value> = engine
        .calls
        .iter()
        .filter(|(id, _)| id == "tailscale::state::compare-and-set")
        .map(|(_, payload)| payload)
        .collect();
    assert_eq!(writes.len(), 4);
    for pair in writes.chunks(2) {
        assert_eq!(pair[0].get("expected"), before.as_ref());
        assert_eq!(pair[1].get("value"), before.as_ref());
    }
}

#[tokio::test]
async fn a_named_tailnet_needs_no_access_to_devices() {
    let (w, tailnet) = tailnet_named("example.com", vec![]).await;
    tailnet.lock().unwrap().domain.clear();
    let saved = save(&w, CLOSED).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
    roll_back(&w, &saved.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn required_tests_join_the_policys_own_whatever_the_keys_capitals() {
    let required = json!({"src": "person@example.com", "accept": ["tag:hub:22"]});
    let (w, tailnet) = tailnet(vec![required.clone()]).await;
    let check = |policy: &str| {
        let policy = policy.to_string();
        policy::validate(&w.api, input(json!({"policy": policy})))
    };
    assert!(
        check(r#"{"Tests": [{"src": "tag:a"}]}"#)
            .await
            .unwrap()
            .valid
    );
    let sent = tailnet.lock().unwrap().validated.last().unwrap().clone();
    let sent: Value = serde_json::from_str(&sent).unwrap();
    assert_eq!(sent, json!({"tests": [{"src": "tag:a"}, required]}));

    // Two keys that differ only in capitals: no saying which of them would be in force.
    let answer = check(r#"{"Grants": [], "grants": []}"#).await.unwrap();
    assert!(!answer.valid);
    assert!(answer.message.unwrap().contains("differ only in capitals"));
}

#[tokio::test]
async fn preview_answers_the_rules_that_match() {
    let w = world(hook_token(), |_| {}).await;
    Mock::given(method("POST"))
        .and(path("/api/v2/tailnet/-/acl/preview"))
        .and(query_param("type", "ipport"))
        .and(query_param("previewFor", "100.64.0.1:22"))
        .and(body_string(CLOSED))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "matches": [{"users": ["*"], "ports": ["*:22"], "lineNumber": 3}],
            "type": "ipport",
            "previewFor": "100.64.0.1:22",
        })))
        .expect(1)
        .mount(&w.server)
        .await;
    let given = input(json!({"policy": CLOSED, "type": "ipport", "preview_for": "100.64.0.1:22"}));
    let out = policy::preview(&w.api, given).await.unwrap();
    assert_eq!(out.matches.len(), 1);
    assert_eq!(out.matches[0].users, ["*"]);
    assert_eq!(out.matches[0].ports, ["*:22"]);
    assert_eq!(out.matches[0].line, Some(3));
}

#[tokio::test]
async fn an_error_says_when_someone_replaced_the_staged_record() {
    let (w, tailnet) = tailnet(vec![]).await;
    save(&w, CLOSED).await.unwrap();
    tailnet.lock().unwrap().refuse_save = Some(403);
    // The new point is kept; when the save is refused, another record is there.
    plan(&w, &[Flush::Persisted, Flush::Conflict]);
    let error = save(&w, OPEN).await.unwrap_err();
    assert!(error.starts_with("forbidden:"), "{error}");
    assert!(error.contains("did not confirm"), "{error}");
}

#[tokio::test]
async fn a_rollback_is_validated_like_any_save() {
    let (mut w, tailnet) = tailnet(vec![]).await;
    let saved = save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    // A required test that came later, which the kept version fails.
    let mut config = settings(&w, "-");
    config.api.policy_required_tests =
        vec![json!({"src": "person@example.com", "accept": ["tag:hub:3113"]})];
    w.api = watched(&w, config.into_shared(), |_, _| {});
    for force in [false, true] {
        let error = roll_back(&w, &saved.rollback_id, force).await.unwrap_err();
        assert!(error.starts_with("policy_invalid:"), "{error}");
    }
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
    assert_eq!(kept(&w), before);
}

#[tokio::test]
async fn required_tests_stay_out_of_the_saved_policy() {
    let required = json!({"src": "person@example.com", "accept": ["tag:hub:22"]});
    let (w, tailnet) = tailnet(vec![required]).await;
    let saved = save(&w, CLOSED).await.unwrap();
    assert_eq!(saved.validation.required_tests, 1);
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
    // The comment in the version before comes back with it.
    roll_back(&w, &saved.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn a_list_of_tests_is_no_policy() {
    // Tailscale would run it against the policy in force and find nothing wrong.
    let required = json!({"src": "person@example.com", "accept": ["tag:hub:22"]});
    for required in [vec![], vec![required]] {
        let (w, tailnet) = tailnet(required).await;
        for policy in ["[]", r#"[{"src": "tag:a", "accept": ["tag:b:22"]}]"#] {
            let error = save(&w, policy).await.unwrap_err();
            assert!(error.starts_with("policy_invalid:"), "{error}");
        }
        assert!(tailnet.lock().unwrap().validated.is_empty(), "never sent");
        assert_eq!(tailnet.lock().unwrap().saves, 0);
        assert!(kept(&w).is_none());
    }
}

/// `known` is taken, with and without what the engine adds; `known` with `extra` is not.
fn refuses_beside<T: DeserializeOwned>(known: Value, extra: &str) {
    let from = |payload: &Value| serde_json::from_value::<T>(payload.clone());
    let mut payload = known;
    assert!(from(&payload).is_ok(), "{payload}");
    payload["_caller_worker_id"] = json!("w1");
    assert!(from(&payload).is_ok(), "{payload}");
    payload[extra] = json!(true);
    assert!(from(&payload).is_err(), "{payload}");
}

#[test]
fn an_unknown_field_is_refused_and_the_engines_own_is_not() {
    // Dropped silently, a `dry_run` would save for real, and `tests` beside the policy
    // would not run while the answer says valid.
    refuses_beside::<SetInput>(json!({"policy": "{}", "etag": "x"}), "dry_run");
    refuses_beside::<RollbackInput>(json!({"rollback_id": "x"}), "dry_run");
    refuses_beside::<PolicyInput>(json!({"policy": "{}"}), "tests");
    let preview = json!({"policy": "{}", "type": "user", "preview_for": "a@example.com"});
    refuses_beside::<PreviewInput>(preview, "etag");
}

#[tokio::test]
async fn a_rollback_that_did_not_land_can_be_tried_again() {
    let (w, tailnet) = tailnet(vec![]).await;
    let first = save(&w, CLOSED).await.unwrap();
    tailnet.lock().unwrap().fail_before_save = true;
    // Again and again: a second failure must not push the good version out either.
    for _ in 0..2 {
        let error = roll_back(&w, &first.rollback_id, false).await.unwrap_err();
        assert!(error.starts_with("unavailable:"), "{error}");
        assert!(error.contains("still kept"), "{error}");
    }
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED, "it did not land");

    tailnet.lock().unwrap().fail_before_save = false;
    let back = roll_back(&w, &first.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
    // It went through, so only the version it replaced is kept.
    let kept = kept(&w).unwrap();
    assert_eq!(kept["id"], back.rollback_id.as_str());
    assert_eq!(kept.get("earlier"), None);
}

#[tokio::test]
async fn both_versions_stay_until_a_save_is_known_to_have_landed() {
    for landed in [true, false] {
        let (w, tailnet) = tailnet(vec![]).await;
        let first = save(&w, CLOSED).await.unwrap();
        {
            let mut tailnet = tailnet.lock().unwrap();
            tailnet.fail_after_save = landed;
            tailnet.fail_before_save = !landed;
        }
        save(&w, OPEN).await.unwrap_err();
        {
            let mut tailnet = tailnet.lock().unwrap();
            tailnet.fail_after_save = false;
            tailnet.fail_before_save = false;
        }
        let kept = kept(&w).unwrap();
        assert_eq!(kept["policy"], CLOSED);
        assert_eq!(kept["earlier"][0]["policy"], TODAY);

        if landed {
            // The earlier version is two saves back: only on request.
            let error = roll_back(&w, &first.rollback_id, false).await.unwrap_err();
            assert!(error.starts_with("conflict:"), "{error}");
            let id = kept["id"].as_str().unwrap();
            roll_back(&w, id, true).await.unwrap();
            assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
        } else {
            roll_back(&w, &first.rollback_id, false).await.unwrap();
            assert_eq!(tailnet.lock().unwrap().policy, TODAY);
        }
    }
}

#[tokio::test]
async fn a_rollback_two_saves_back_keeps_its_version_until_it_lands() {
    let (w, tailnet) = tailnet(vec![]).await;
    let first = save(&w, CLOSED).await.unwrap();
    // Lands, but nobody says so.
    tailnet.lock().unwrap().fail_after_save = true;
    save(&w, OPEN).await.unwrap_err();
    {
        let mut tailnet = tailnet.lock().unwrap();
        assert_eq!(tailnet.policy, OPEN);
        tailnet.fail_after_save = false;
        tailnet.fail_before_save = true;
    }
    for _ in 0..3 {
        let error = roll_back(&w, &first.rollback_id, true).await.unwrap_err();
        assert!(error.starts_with("unavailable:"), "{error}");
        let record = kept(&w).unwrap();
        assert_eq!(record["earlier"].as_array().unwrap().len(), 2, "no longer");
    }
    tailnet.lock().unwrap().fail_before_save = false;
    roll_back(&w, &first.rollback_id, true).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn saving_the_same_text_again_keeps_the_version_before() {
    let (w, tailnet) = tailnet(vec![]).await;
    let first = save(&w, CLOSED).await.unwrap();
    tailnet.lock().unwrap().fail_before_save = true;
    roll_back(&w, &first.rollback_id, false).await.unwrap_err();
    tailnet.lock().unwrap().fail_before_save = false;
    // Undoing the rollback although it did not land saves CLOSED over CLOSED.
    let id = kept(&w).unwrap()["id"].as_str().unwrap().to_string();
    roll_back(&w, &id, true).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);

    roll_back(&w, &first.rollback_id, true).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, TODAY);
}

#[tokio::test]
async fn an_id_from_one_tailnet_never_picks_the_version_of_another() {
    let (w, tailnet) = tailnet(vec![]).await;
    save(&w, CLOSED).await.unwrap();
    let here = save(&w, OPEN).await.unwrap();
    let go_to = |domain: &str, policy: &str, version: u32, fail: bool| {
        let mut tailnet = tailnet.lock().unwrap();
        tailnet.domain = domain.into();
        tailnet.policy = policy.into();
        tailnet.version = version;
        tailnet.fail_before_save = fail;
    };
    // Another tailnet has the same policy with the same etag. Its version has an id of its own.
    go_to("tail-b.ts.net", CLOSED, 2, true);
    save(&w, TODAY).await.unwrap_err();
    let record = kept(&w).unwrap();
    assert_ne!(record["id"], here.rollback_id.as_str());
    assert_eq!(record["earlier"][0]["id"], here.rollback_id.as_str());

    // So the first tailnet's id changes nothing there.
    go_to("tail-b.ts.net", OPEN, 3, false);
    let error = roll_back(&w, &here.rollback_id, true).await.unwrap_err();
    assert!(error.contains("another tailnet"), "{error}");
    assert_eq!(tailnet.lock().unwrap().policy, OPEN);

    go_to("tail-a.ts.net", OPEN, 3, false);
    roll_back(&w, &here.rollback_id, false).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
}

#[tokio::test]
async fn a_state_worker_without_a_saved_claim_is_refused() {
    let (w, tailnet) = tailnet(vec![]).await;
    let first = save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    for (old_state, why) in [(true, "0.24.7 or newer"), (false, "in memory")] {
        {
            let mut engine = w.engine.lock().unwrap();
            engine.old_state = old_state;
            engine.state_in_memory = !old_state;
        }
        for error in [
            save(&w, OPEN).await.unwrap_err(),
            roll_back(&w, &first.rollback_id, true).await.unwrap_err(),
        ] {
            assert!(error.starts_with("rollback_unavailable:"), "{error}");
            assert!(error.contains(why), "{error}");
        }
        assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
        assert_eq!(kept(&w), before);
    }
}

#[tokio::test]
async fn an_answer_of_the_validator_nobody_knows_saves_nothing() {
    let (w, tailnet) = tailnet(vec![]).await;
    let first = save(&w, CLOSED).await.unwrap();
    let before = kept(&w);
    for answer in [
        "\"ok\"",
        "[]",
        "true",
        "{\"message\": 5}",
        "{\"message\": ",
        "{\"error\": \"no\"}",
    ] {
        tailnet.lock().unwrap().validator_says = Some(answer);
        let checked = policy::validate(&w.api, input(json!({"policy": OPEN}))).await;
        for error in [
            checked.unwrap_err(),
            save(&w, OPEN).await.unwrap_err(),
            roll_back(&w, &first.rollback_id, true).await.unwrap_err(),
        ] {
            assert!(error.starts_with("api_error:"), "{answer}: {error}");
        }
    }
    assert_eq!(tailnet.lock().unwrap().policy, CLOSED);
    assert_eq!(kept(&w), before);

    // An empty body is how Tailscale says yes.
    tailnet.lock().unwrap().validator_says = Some("");
    save(&w, OPEN).await.unwrap();
    assert_eq!(tailnet.lock().unwrap().policy, OPEN);
}

#[tokio::test]
async fn a_preview_nobody_can_read_is_not_no_match() {
    for (answer, matches) in [
        ("{\"matches\": []}", Some(0)),
        // How Tailscale can write an empty list.
        ("{\"matches\": null}", Some(0)),
        (
            "{\"matches\": [{\"users\": [\"*\"], \"ports\": null, \"lineNumber\": -1}]}",
            Some(1),
        ),
        ("", None),
        ("{}", None),
        ("[]", None),
        ("{\"matches\": \"none\"}", None),
        ("{\"matches\": [5]}", None),
        ("{\"matches\": [{\"who\": [\"*\"]}]}", None),
        ("{\"matches\": [{\"users\": \"*\"}]}", None),
    ] {
        let w = world(hook_token(), |_| {}).await;
        Mock::given(method("POST"))
            .and(path("/api/v2/tailnet/-/acl/preview"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(answer, "application/json"))
            .mount(&w.server)
            .await;
        let given = json!({"policy": CLOSED, "type": "user", "preview_for": "a@example.com"});
        let read = policy::preview(&w.api, input(given)).await;
        match matches {
            Some(count) => assert_eq!(read.unwrap().matches.len(), count, "{answer}"),
            None => {
                let error = read.unwrap_err();
                assert!(error.starts_with("api_error:"), "{answer}: {error}");
            }
        }
    }
}

#[tokio::test]
async fn an_empty_policy_is_not_kept_to_roll_back_to() {
    let (w, tailnet) = tailnet(vec![]).await;
    tailnet.lock().unwrap().policy = String::new();
    let read = policy::get(&w.api, GetInput {}).await.unwrap_err();
    assert!(read.starts_with("api_error:"), "{read}");
    let given = json!({"policy": CLOSED, "etag": "\"v1\""});
    let error = policy::set(&w.api, input(given)).await.unwrap_err();
    assert!(error.starts_with("api_error:"), "{error}");
    assert_eq!(tailnet.lock().unwrap().saves, 0);
    assert!(kept(&w).is_none());
}
