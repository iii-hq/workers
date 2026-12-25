//! What the agent of any conversation is told of the person's words that ask to put a fix live (`src/heard.rs`),
//! before the first step of its turn: a machine with two linked projects, and what waits for the person in it.

mod support;

use std::sync::{Arc, Mutex};

use iii_cloud::types::*;
use serde_json::{Value, json};
use support::repo::{Repo, repo};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ACME: &str = "11111111-1111-4111-8111-111111111111";

/// A machine whose folder is linked to the projects of its iii cloud, and a conversation on it.
struct Talk {
    h: Harness,
    /// What waits for the person, as the control plane lists it.
    open: Arc<Mutex<Value>>,
    _server: MockServer,
    _repo: Repo,
}

/// A project with one environment, `production`, and its newest deployment.
fn project(name: &str, latest: Value) -> Value {
    json!({
        "id": format!("p-{name}"), "name": name, "endpoint_slug": name,
        "repository": { "id": 1, "full_name": "ada/hello-iii", "default_branch": "main" },
        "environments": [{
            "id": format!("e-{name}"), "name": "production", "production": true, "branch": "main",
            "status": "active", "url": null, "current": null, "latest": latest, "needs": [],
        }],
    })
}

async fn get(server: &MockServer, route: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1{route}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// `from`: where the person opened the conversation.
async fn talk(from: &str, projects: Vec<Value>) -> Talk {
    let (server, repo) = (MockServer::start().await, repo());
    let teams = json!([{ "id": ACME, "name": "Acme", "slug": "acme" }]);
    get(&server, "/me", json!({ "id": "u1", "teams": teams })).await;
    let board = format!("/teams/{ACME}/projects/summary");
    get(&server, &board, json!({ "projects": projects })).await;
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_test");
    let h = harness(&server.uri(), fake);
    h.ctx.store.update(|s| {
        s.connection = Some(Connection {
            status: ConnStatus::Connected,
            method: Some(Method::Browser),
            ..Connection::signed_out(&server.uri())
        });
    });
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::Browser,
        token: "iiia_test".into(),
    });
    let folders = json!({ "folders": [repo.checkout.to_string_lossy()] });
    let folders = serde_json::from_value(folders).unwrap();
    iii_cloud::linked::status(&h.ctx, folders).await.unwrap();
    let reference = (from == "cloud").then_some("m1");
    let context = json!({ "started_from": from, "started_from_ref": reference });
    let chat = json!({ "meta": { "metadata": { "activity_context": context } } });
    h.fake.on("session::get", move |_| Ok(chat.clone()));
    let open = Arc::new(Mutex::new(json!([])));
    let all = open.clone();
    h.fake.on("control-plane::attention::list", move |_| {
        Ok(json!({ "items": *all.lock().unwrap() }))
    });
    Talk {
        h,
        open,
        _server: server,
        _repo: repo,
    }
}

impl Talk {
    /// These fixes wait for the person, each with what its button does.
    fn waits(&self, fixes: &[(u32, &str, &str)]) {
        let item = |(number, project, action): &(u32, &str, &str)| {
            let name = format!("Fix #{number} \u{b7} production");
            let of =
                json!({ "environment": format!("e-{project}"), "about": format!("d{number}") });
            json!({
                "id": format!("control-plane:fix:{number}"), "kind": "action_required", "state": "open",
                "title": "Fix ready \u{b7} 1 file", "name": name, "project": project,
                "subject": { "type": "fix", "value": of.to_string() },
                "actions": [{ "id": action, "label": "x" }],
            })
        };
        *self.open.lock().unwrap() = fixes.iter().map(item).collect();
    }

    /// The person writes: what the agent is told, or nothing.
    async fn hears(&self, text: &str) -> String {
        let entry = json!({ "entry_id": "e_idem_u1", "message": {
            "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1,
        } });
        self.h.fake.on("session::messages-tail", move |_| {
            Ok(json!({ "messages": [entry.clone()] }))
        });
        let step = json!({ "session_id": "talk", "turn_id": "t1", "step": 0, "depth": 0 });
        let answer = iii_cloud::heard::before_first_step(&self.h.ctx, &step).await;
        assert_eq!(answer["decision"], "continue");
        let told = answer.pointer("/mutations/append_messages/0/content");
        let told = told.and_then(Value::as_array).into_iter().flatten();
        let told: Vec<&str> = told.filter_map(|part| part["text"].as_str()).collect();
        told.join("\n")
    }
}

/// D-234: the press is answered seconds after it, with the deploy on its way for a while yet, and the chat said
/// "put live (status: completed)".
#[tokio::test]
async fn the_agent_says_that_a_fix_is_going_live_and_never_that_it_is() {
    let (here, there) = ("Activity on this machine", "My work in iii cloud");
    for (from, shows, not) in [("chat", here, there), ("cloud", there, here)] {
        let t = talk(from, vec![project("loja-api", Value::Null)]).await;
        let one = (13, "loja-api", "deploy");
        for ready in [&[one][..], &[one, (6, "site-loja", "deploy")]] {
            t.waits(ready);
            let told = t.hears("Deploy the fix").await;
            for says in [
                "attention::respond",
                "what is going live now, by its name and its project",
                "has only begun",
                "never say that it is live, done or completed",
                "quote no status",
                "If the answer is a refusal",
                shows,
            ] {
                assert!(told.contains(says), "{from} {says}: {told}");
            }
            assert!(!told.contains(not), "{from}: {told}");
        }
    }
}
