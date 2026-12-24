//! `iii-cloud::secret::generate` against a fake iii cloud that keeps the variables it is given.

mod support;

use std::sync::{Arc, Mutex};

use iii_cloud::error::CloudError;
use iii_cloud::generate::*;
use iii_cloud::power::{Caller, persons_call};
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::Harness;
use support::repo::*;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// A call as the engine hands it over: from the worker `name`, with the harness's mark when it is for an agent.
fn called_by(name: &str, agent: bool) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "iii-cloud::secret::generate".into(),
        invocation_id: "i-1".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: agent.then(|| json!({"__harness_session": "s-1"})),
        traceparent: None,
        baggage: None,
    }
}

/// What the fake iii cloud has, and how it answers.
#[derive(Default)]
struct Cloud {
    /// `GET …/variables` rows.
    rows: Vec<Value>,
    /// Bodies of the writes that reached it, with their names.
    writes: Vec<(String, Value)>,
    /// What a write answers in place of 200, and whether it keeps the value all the same.
    broken: Option<(u16, Value, bool)>,
    /// Reads answered before they start to fail.
    reads_left: Option<usize>,
}

#[derive(Clone)]
struct Answers(Arc<Mutex<Cloud>>);

impl Respond for Answers {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut cloud = self.0.lock().unwrap();
        if request.method.as_str() == "GET" {
            if let Some(left) = cloud.reads_left.as_mut() {
                if *left == 0 {
                    return ResponseTemplate::new(503)
                        .set_body_json(json!({"code": "UNAVAILABLE", "message": "no"}));
                }
                *left -= 1;
            }
            return ResponseTemplate::new(200).set_body_json(json!({"variables": cloud.rows}));
        }
        let name = request.url.path().rsplit('/').next().unwrap().to_string();
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        cloud.writes.push((name.clone(), body.clone()));
        let answer = cloud.broken.clone();
        if answer.as_ref().is_none_or(|(_, _, kept)| *kept) {
            let at = format!("2026-12-23T00:00:{:02}Z", cloud.writes.len());
            cloud.rows.retain(|r| r["name"] != name.as_str());
            cloud.rows.push(
                json!({"name": name, "type": body["type"], "status": "set", "updated_at": at}),
            );
        }
        match answer {
            None => ResponseTemplate::new(200).set_body_json(json!({"name": name})),
            Some((status, body, _)) => ResponseTemplate::new(status).set_body_json(body),
        }
    }
}

struct World {
    h: Harness,
    cloud: Arc<Mutex<Cloud>>,
    _server: MockServer,
}

async fn world() -> World {
    let server = MockServer::start().await;
    let h = connected(&server, "worker-compose.yaml").await;
    let cloud = Arc::new(Mutex::new(Cloud::default()));
    let base = format!("/api/v1/teams/{TEAM}/environments/{ENV}/variables");
    Mock::given(method("GET"))
        .and(path(base.clone()))
        .respond_with(Answers(cloud.clone()))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(format!("^{base}/[A-Z0-9_]+$")))
        .respond_with(Answers(cloud.clone()))
        .mount(&server)
        .await;
    World {
        h,
        cloud,
        _server: server,
    }
}

fn request(name: &str) -> SecretGenerate {
    SecretGenerate {
        environment_id: ENV.into(),
        name: name.into(),
        bytes: None,
        replace: None,
    }
}

impl World {
    async fn generate(&self, name: &str) -> Result<SecretGenerated, CloudError> {
        generate(&self.h.ctx, request(name)).await
    }

    fn row(&self, name: &str, kind: &str, status: &str, updated_at: Option<&str>) {
        self.cloud
            .lock()
            .unwrap()
            .rows
            .push(json!({"name": name, "type": kind, "status": status, "updated_at": updated_at}));
    }

    /// The values written, by name.
    fn values(&self) -> Vec<(String, String)> {
        let cloud = self.cloud.lock().unwrap();
        cloud
            .writes
            .iter()
            .map(|(n, b)| (n.clone(), b["value"].as_str().unwrap().to_string()))
            .collect()
    }
}

#[tokio::test]
async fn random_bytes_go_to_iii_cloud_and_only_the_name_comes_back() {
    let w = world().await;
    // Asked before by an agent, and filled by one.
    let asked: SecretRequest = serde_json::from_value(json!({
        "id": "ask", "environment_id": ENV, "name": "SESSION_KEY", "description": "Signs sessions",
        "mode": "ask", "state": "waiting", "cloud": null, "local": null,
        "asked_at": "2026-12-23T00:00:00Z", "resolved_at": null, "error": null
    }))
    .unwrap();
    w.h.ctx.store.update(|s| {
        s.secrets.push(asked);
        let marks = s.auto_filled.entry(ENV.into()).or_default();
        marks.insert("SESSION_KEY".into(), AutoHow::Placeholder);
    });
    let told = w.generate("SESSION_KEY").await.unwrap();
    assert_eq!(
        serde_json::to_value(&told).unwrap(),
        json!({"name": "SESSION_KEY"})
    );
    let first = w.values().remove(0).1;
    assert_eq!(first.len(), 64);
    assert!(first.bytes().all(|c| c.is_ascii_hexdigit()), "{first}");
    assert_eq!(w.cloud.lock().unwrap().writes[0].1["type"], "secret");
    // Whoever waited is answered, and no agent's mark stays.
    let (state, marked, saved) = w.h.ctx.store.read(|s| {
        (
            s.secrets[0].state,
            s.auto_filled[ENV].contains_key("SESSION_KEY"),
            s.values_saved_at.contains_key(ENV),
        )
    });
    assert_eq!((state, marked, saved), (SecretState::Set, false, true));
    assert_eq!(w.h.fake.kinds().last().unwrap(), "secret:true");
    // The value is in no event, and in no file of the worker.
    let events = serde_json::to_string(&*w.h.fake.events.lock().unwrap()).unwrap();
    assert!(!events.contains(&first));
    let mut folders = vec![w.h.dir.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                let text =
                    String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap()).into_owned();
                assert!(!text.contains(&first), "{:?}", entry.path());
            }
        }
    }
    // A line that prints it is hidden from now on.
    assert!(w.h.ctx.known_secrets.lock().unwrap().contains(&first));

    let other = w.generate("OTHER_KEY").await.unwrap();
    assert_ne!(w.values()[1].1, first);
    let told = other.unchecked.unwrap();
    assert!(
        told.starts_with("Its name doesn't tell whether a random value works for OTHER_KEY."),
        "{told}"
    );
    // The project isn't here to tell whether iii cloud sets these: that is said.
    for name in ["STATE_URL", "QUEUE_URL", "STORAGE_LABELS_BUCKET"] {
        let told = w.generate(name).await.unwrap().unchecked.unwrap();
        assert!(
            told.contains(&format!("whether iii cloud sets {name} itself"))
                && told.contains(&format!("whether a random value works for {name}.")),
            "{told}"
        );
    }
}

/// The policy denies it to an agent, and where approvals are off nobody reads the policy: the worker says it too.
#[tokio::test]
async fn an_agent_has_no_value_replaced_whoever_calls_for_it() {
    let w = world().await;
    w.row("SESSION_KEY", "secret", "set", Some("2026-12-01T00:00:00Z"));
    let ask = |call: Option<iii_sdk::InvocationCtx>| {
        let over = SecretGenerate {
            replace: Some(true),
            ..request("SESSION_KEY")
        };
        let ctx = &w.h.ctx;
        iii_sdk::scope(call, async move {
            let caller = Caller::asking(ctx).await;
            persons_call(ctx, "iii-cloud::secret::generate", &caller).await?;
            generate(ctx, over).await
        })
    };
    let mut observed = called_by("iii-engine", false);
    observed.activation = Some(iii_sdk::Activation {
        observer_id: "o-1".into(),
        activation_id: None,
    });
    let mut calls = vec![
        called_by("harness", true),
        called_by("browser:0a1b2c3d", true),
        observed,
    ];
    let relays = [
        "queue",
        "iii-queue",
        "cron",
        "fp",
        "code-runner",
        "sandbox-code-runner:8c2f",
        "harness",
        "workflow",
        "rbac-proxy:s1:queue",
    ];
    calls.extend(relays.map(|name| called_by(name, false)));
    for call in calls {
        let who = format!("{:?}", call.caller);
        let e = ask(Some(call)).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
    }
    assert_eq!(w.values(), []);
    // The person's screens, and an engine that doesn't say who calls.
    for name in [
        "browser:0a1b2c3d",
        "ide-android-4f2a9c1e7b30-0a1b2c3d",
        "iii-desktop-0a1b2c3d",
    ] {
        ask(Some(called_by(name, false))).await.unwrap();
    }
    ask(None).await.unwrap();
    assert_eq!(w.values().len(), 4);
}

/// Nor has it a repository written under the person's home folder.
#[tokio::test]
async fn an_agent_clones_nothing_whoever_calls_for_it() {
    let w = world().await;
    // Refused for its name when it isn't for who asks: nothing is ever cloned here.
    let ask = |call: Option<iii_sdk::InvocationCtx>| {
        let request = json!({"repository": "none", "path": "~/courier"});
        let request = serde_json::from_value(request).unwrap();
        let ctx = &w.h.ctx;
        iii_sdk::scope(call, async move {
            let caller = Caller::asking(ctx).await;
            persons_call(ctx, "iii-cloud::clone", &caller).await?;
            iii_cloud::project::clone(ctx, request).await
        })
    };
    for call in [
        called_by("harness", true),
        called_by("queue", false),
        called_by("cron", false),
        called_by("code-runner", false),
    ] {
        let e = ask(Some(call)).await.unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY");
    }
    for call in [Some(called_by("browser:0a1b2c3d", false)), None] {
        assert_eq!(ask(call).await.unwrap_err().code, "INVALID_REQUEST");
    }
}

#[tokio::test]
async fn a_name_that_is_set_stays_unless_the_person_says_replace() {
    let w = world().await;
    w.row("SESSION_KEY", "secret", "set", Some("2026-12-01T00:00:00Z"));
    w.row("PORT", "variable", "set", None);
    w.row("EMPTY", "variable", "empty_default", None);
    // PORT has only its compose file's default: the app reads that one now.
    for name in ["SESSION_KEY", "PORT"] {
        let e = w.generate(name).await.unwrap_err();
        assert_eq!(e.code, "ALREADY_SET");
        assert_eq!(e.message, format!("{name} already has a value."));
    }
    let no = SecretGenerate {
        replace: Some(false),
        ..request("SESSION_KEY")
    };
    assert_eq!(
        generate(&w.h.ctx, no).await.unwrap_err().code,
        "ALREADY_SET"
    );
    assert!(w.values().is_empty());
    let yes = SecretGenerate {
        replace: Some(true),
        bytes: Some(16),
        ..request("SESSION_KEY")
    };
    generate(&w.h.ctx, yes).await.unwrap();
    assert_eq!(w.values()[0].1.len(), 32);
    let over = SecretGenerate {
        replace: Some(true),
        ..request("PORT")
    };
    generate(&w.h.ctx, over).await.unwrap();
    // One without a value has nothing to lose.
    w.generate("EMPTY").await.unwrap();
}

#[tokio::test]
async fn two_at_once_write_one_value() {
    let w = world().await;
    let (a, b) = tokio::join!(w.generate("SESSION_KEY"), w.generate("SESSION_KEY"));
    assert_eq!(w.values().len(), 1);
    let e = [a, b].into_iter().find_map(Result::err).unwrap();
    assert_eq!(e.code, "ALREADY_SET");
}

#[tokio::test]
async fn a_name_that_is_not_the_persons_to_set_is_refused_and_nothing_is_sent() {
    let w = world().await;
    let repo = repo();
    std::fs::write(
        repo.checkout.join("worker-compose.yaml"),
        "containers:\n  state: {worker: 'package://state'}\n",
    )
    .unwrap();
    let recent = RecentProject {
        path: repo.checkout.to_string_lossy().into_owned(),
        repository: "acme/courier".into(),
        cloud_project_id: "p".into(),
        cloud_project_name: "courier".into(),
        team_id: Some(TEAM.into()),
        team_name: None,
        environment_id: Some(ENV.into()),
        environment_name: None,
        mode: WorkspaceMode::Worktree,
        used_at: "2026-12-23T00:00:00Z".into(),
        missing: false,
    };
    w.h.ctx.store.update(|s| s.recent_projects = vec![recent]);
    w.row("PUBLIC_URL", "builtin", "set", None);
    for (name, code) in [
        ("session_key", "NAME_NOT_ALLOWED"),
        ("III_KEY", "NAME_NOT_ALLOWED"),
        ("A/../B", "NAME_NOT_ALLOWED"),
        ("", "NAME_NOT_ALLOWED"),
        ("DATABASE_URL", "DATABASE_FROM_CLOUD"),
        ("STATE_URL", "BOUND_BY_CLOUD"),
        ("PUBLIC_URL", "BOUND_BY_CLOUD"),
    ] {
        let forced = SecretGenerate {
            replace: Some(true),
            ..request(name)
        };
        let e = generate(&w.h.ctx, forced).await.unwrap_err();
        assert_eq!(e.code, code, "{name}: {e}");
    }
    for bytes in [0, 15, 129, u32::MAX] {
        let odd = SecretGenerate {
            bytes: Some(bytes),
            ..request("SESSION_KEY")
        };
        assert_eq!(
            generate(&w.h.ctx, odd).await.unwrap_err().code,
            "INVALID_REQUEST"
        );
    }
    let elsewhere = SecretGenerate {
        environment_id: "../../teams".into(),
        ..request("SESSION_KEY")
    };
    assert_eq!(
        generate(&w.h.ctx, elsewhere).await.unwrap_err().code,
        "INVALID_REQUEST"
    );
    assert!(w.values().is_empty());
    // The compose file is here and has no queue: the name is the person's, and it's known.
    let told = w.generate("QUEUE_URL").await.unwrap().unchecked.unwrap();
    assert!(!told.contains("iii cloud sets"), "{told}");
}

/// The same table is the native screens' (`anyTextWorks`, which is true for `works` alone): what one of them learns, the
/// other has to know.
#[test]
fn what_a_name_says_of_a_random_value() {
    let table: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/random-names.json")).unwrap();
    assert!(table.len() > 100);
    for row in table {
        let name = row["name"].as_str().unwrap();
        let told = match random_for(name) {
            Random::Works => "works",
            Random::Doubt => "doubt",
            Random::Given(_) => "given",
        };
        assert_eq!(json!(told), row["random"], "{name}");
    }
}

/// It would be saved, deployed, and fail when somebody uses it.
#[tokio::test]
async fn what_another_service_gives_is_refused_and_says_where_it_comes_from() {
    let w = world().await;
    for (name, says) in [
        (
            "RESEND_API_KEY",
            "RESEND_API_KEY comes from Resend: copy it from your account there. A random value would be saved, and fail when it is used.",
        ),
        (
            "PAYMENTS_CLIENT_SECRET",
            "PAYMENTS_CLIENT_SECRET comes from the service it is for: copy it from there. A random value would be saved, and fail when it is used.",
        ),
    ] {
        let forced = SecretGenerate {
            replace: Some(true),
            ..request(name)
        };
        let e = generate(&w.h.ctx, forced).await.unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("GIVEN_ELSEWHERE", says)
        );
    }
    assert!(w.values().is_empty());
}

#[tokio::test]
async fn an_answer_that_never_came_is_told_as_what_iii_cloud_has() {
    let down = |kept| Some((503, json!({"code": "UNAVAILABLE", "message": "no"}), kept));
    // The answer was lost and the name has changed: by this, or by somebody else in the meantime. Nobody can tell, so
    // who waits for the value still waits, and an agent's placeholder is still marked as one.
    let w = world().await;
    let asked: SecretRequest = serde_json::from_value(json!({
        "id": "ask", "environment_id": ENV, "name": "SESSION_KEY", "description": "Signs sessions",
        "mode": "ask", "state": "waiting", "cloud": null, "local": null,
        "asked_at": "2026-12-23T00:00:00Z", "resolved_at": null, "error": null
    }))
    .unwrap();
    w.h.ctx.store.update(|s| {
        s.secrets.push(asked.clone());
        let marks = s.auto_filled.entry(ENV.into()).or_default();
        marks.insert("SESSION_KEY".into(), AutoHow::Placeholder);
    });
    w.cloud.lock().unwrap().broken = down(true);
    let e = w.generate("SESSION_KEY").await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (
            "MAY_BE_SET",
            "iii cloud didn't answer. SESSION_KEY changed meanwhile, by this or by somebody else. Look at it before you try again."
        )
    );
    w.h.ctx.store.read(|s| {
        assert_eq!(s.secrets, [asked]);
        assert!(s.auto_filled[ENV].contains_key("SESSION_KEY"));
        assert!(
            s.values_saved_at.contains_key(ENV),
            "a check before it is old"
        );
    });
    // It took nothing.
    w.cloud.lock().unwrap().broken = down(false);
    let e = w.generate("OTHER_KEY").await.unwrap_err();
    assert_eq!(e.code, "NOT_SAVED", "{e}");
    // The one that was there is still there: not taken for the new one.
    let again = SecretGenerate {
        replace: Some(true),
        ..request("SESSION_KEY")
    };
    assert_eq!(
        generate(&w.h.ctx, again).await.unwrap_err().code,
        "NOT_SAVED"
    );
    // And it can't be asked.
    w.cloud.lock().unwrap().reads_left = Some(1);
    let e = w.generate("OTHER_KEY").await.unwrap_err();
    assert_eq!(e.code, "MAY_BE_SET", "{e}");
    // Down from the start: nothing is sent.
    let sent = w.values().len();
    assert!(w.generate("THIRD_KEY").await.is_err());
    assert_eq!(w.values().len(), sent);
    for (_, value) in w.values() {
        assert!(!e.message.contains(&value));
    }
}

#[tokio::test]
async fn a_refusal_of_iii_cloud_says_what_to_do_and_never_the_value() {
    let w = world().await;
    let no = |status, code: &str, message: &str| {
        Some((status, json!({"code": code, "message": message}), false))
    };
    w.cloud.lock().unwrap().broken = no(403, "FORBIDDEN", "no");
    let e = w.generate("SESSION_KEY").await.unwrap_err();
    assert_eq!(e.code, "NEEDS_BROWSER_SIGN_IN");
    w.cloud.lock().unwrap().broken = no(409, "PLAN_LIMIT_REACHED", "No.");
    let e = w.generate("SESSION_KEY").await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("ASK_AN_OWNER", "Ask an owner of the team.")
    );
    w.cloud.lock().unwrap().broken = no(422, "BAD_NAME", "That name can't be used.");
    let e = w.generate("SESSION_KEY").await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("NOT_SAVED", "That name can't be used.")
    );
    // Not saved, so the checks before it still stand.
    assert!(w.h.ctx.store.read(|s| s.values_saved_at.is_empty()));
}
