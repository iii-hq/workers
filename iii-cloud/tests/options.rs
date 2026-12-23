//! `iii-cloud::environments::options`: what a widget's form offers.

mod support;

use std::sync::Arc;

use iii_cloud::options::environments;
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::live::{as_person, connection, handlers};
use support::{Fake, Harness, harness};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn team(id: &str, name: &str) -> TeamRole {
    TeamRole {
        id: id.into(),
        name: name.into(),
        slug: format!("{name}-{id}"),
        role: "member".into(),
    }
}

/// Signed in, a member of these teams.
async fn signed_in(server: &MockServer, teams: Vec<TeamRole>) -> Harness {
    let h = harness(&server.uri(), Arc::new(Fake::default()));
    let kept = ("IIICLOUD_SESSION".to_string(), "iiia_tok".to_string());
    h.fake.secrets.lock().unwrap().extend([kept]);
    h.fake.on("engine::workers::info", |r| {
        let name = r["name"].as_str().unwrap();
        Ok(connection("w", name, &handlers(name)))
    });
    let mut conn = h.ctx.conn().await;
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    conn.teams = teams;
    h.ctx.set_connection(conn);
    h
}

fn env(id: &str, name: &str, status: &str) -> Value {
    json!({"id": id, "name": name, "production": name == "production", "status": status})
}

async fn has(server: &MockServer, team: &str, projects: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{team}/projects/summary")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "projects": projects })))
        .mount(server)
        .await;
}

async fn offered(h: &Harness) -> Value {
    json!(as_person(environments(&h.ctx)).await.unwrap())
}

#[tokio::test]
async fn the_active_environments_production_first_each_with_its_team() {
    let server = MockServer::start().await;
    has(
        &server,
        "t1",
        json!([
            {"name": "support", "environments": [env("s1", "production", "active")]},
            {"name": "courier", "environments": [
                env("c2", "staging", "active"),
                env("c1", "production", "active"),
                env("c3", "preview", "stopped"),
                env("c4", "old", "deleting"),
            ]},
        ]),
    )
    .await;
    has(
        &server,
        "t2",
        json!([{"name": "courier", "environments": [env("k1", "production", "active")]}]),
    )
    .await;
    let h = signed_in(&server, vec![team("t2", "acme labs"), team("t1", "acme")]).await;
    let all = json!({"options": [
        {"value": "any", "label": "The one that needs a look"},
        {"value": "c1", "label": "courier production", "detail": "acme"},
        {"value": "k1", "label": "courier production", "detail": "acme labs"},
        {"value": "s1", "label": "support production", "detail": "acme"},
        {"value": "c2", "label": "courier staging", "detail": "acme"},
    ]});
    assert_eq!(offered(&h).await, all);
    // Opened again, it is told from memory: also while iii cloud doesn't answer.
    let asked = server.received_requests().await.unwrap().len();
    assert_eq!(offered(&h).await, all);
    assert_eq!(server.received_requests().await.unwrap().len(), asked);
    // It is the memory of who was signed in then.
    let mut conn = h.ctx.conn().await;
    conn.teams = vec![team("t2", "acme"), team("t1", "acme")];
    h.ctx.set_connection(conn);
    let details = |v: &Value| -> Vec<Value> {
        let options = v["options"].as_array().unwrap();
        options.iter().map(|o| o["detail"].clone()).collect()
    };
    // Two teams of one name are told apart too.
    assert_eq!(
        details(&offered(&h).await)[1..3],
        ["acme (acme-t1)", "acme (acme-t2)"]
    );
    let conn = h.ctx.conn().await;
    h.ctx
        .set_connection(Connection::signed_out(&conn.cloud_url));
    assert_eq!(offered(&h).await, json!({"options": []}));
}

/// The form has to open.
#[tokio::test]
async fn it_offers_no_environment_when_iii_cloud_does_not_answer_and_asks_again_next_time() {
    let server = MockServer::start().await;
    let h = signed_in(&server, vec![team("t1", "acme"), team("t2", "acme labs")]).await;
    // Who chose one can still go back.
    let any = json!({"options": [{"value": "any", "label": "The one that needs a look"}]});
    assert_eq!(offered(&h).await, any);
    // One team answers: its environments are there, and the other's as soon as it does.
    let shop = |id| json!([{"name": "shop", "environments": [env(id, "production", "active")]}]);
    has(&server, "t1", shop("p1")).await;
    assert_eq!(offered(&h).await["options"].as_array().unwrap().len(), 2);
    has(&server, "t2", shop("p2")).await;
    assert_eq!(offered(&h).await["options"].as_array().unwrap().len(), 3);
}

/// More than a form takes.
#[tokio::test]
async fn it_offers_as_many_as_a_form_takes() {
    let server = MockServer::start().await;
    let many: Vec<Value> = (0..70)
        .map(|n| env(&format!("e{n}"), &format!("try-{n:02}"), "active"))
        .chain([env("p", "production", "active")])
        .collect();
    has(
        &server,
        "t1",
        json!([{"name": "docs", "environments": many}]),
    )
    .await;
    let h = signed_in(&server, vec![team("t1", "acme")]).await;
    let all = offered(&h).await;
    assert_eq!(all["options"].as_array().unwrap().len(), 64);
    assert_eq!(all["options"][0]["value"], "any");
    assert_eq!(all["options"][1]["value"], "p");
}

/// An API key reaches one environment, and iii cloud lists none to it.
#[tokio::test]
async fn with_an_api_key_it_is_the_one_the_key_reaches() {
    let s = support::live::setup().await;
    let project = s.h.ctx.store.read(|s| s.project.clone()).unwrap();
    let own = project.environment.unwrap();
    let mut conn = s.h.ctx.conn().await;
    conn.method = Some(Method::ApiKey);
    conn.api_key = Some(ApiKeyRef {
        secret: "KEY".into(),
        team_id: "t".into(),
        environment_id: own.id.clone(),
    });
    s.h.ctx.set_connection(conn.clone());
    let all = offered(&s.h).await;
    assert_eq!(all["options"].as_array().unwrap().len(), 2, "{all}");
    assert_eq!(all["options"][1]["value"], json!(own.id));
    let label = all["options"][1]["label"].as_str().unwrap();
    assert!(label.ends_with(&format!(" {}", own.name)), "{label}");
    // Of a project that is not in use here nothing is known.
    conn.api_key.as_mut().unwrap().environment_id = "another".into();
    s.h.ctx.set_connection(conn);
    let left = offered(&s.h).await;
    assert_eq!(left["options"].as_array().unwrap().len(), 1, "{left}");
}

/// An agent has no form to fill: it reads the environment of its own hand-off, and no other of the person's.
#[tokio::test]
async fn an_agent_reads_only_the_environment_of_its_own_hand_off() {
    use support::live::{COURIER, SCREEN, as_agent, as_caller, fix, setup};
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let chat = s.handoff(&id).live.chat.unwrap();
    let ctx = &s.h.ctx;
    let own = as_agent(&chat, environments(ctx)).await.unwrap();
    assert_eq!(own.options.len(), 1);
    assert_eq!(own.options[0].value, COURIER);
    assert_eq!(own.options[0].label, "courier production");
    let none = json!({"options": []});
    let another = as_agent("s-other", environments(ctx)).await.unwrap();
    assert_eq!(json!(another), none);
    for name in ["queue", "mcp-server", "orders"] {
        let told = as_caller(name, environments(ctx)).await.unwrap();
        assert_eq!(json!(told), none, "{name}");
    }
    // A screen's name, and nothing of a screen.
    for functions in [&["orders::create"][..], &[]] {
        s.hosts(functions);
        let told = as_caller(SCREEN, environments(ctx)).await.unwrap();
        assert_eq!(json!(told), none, "{functions:?}");
    }
    // For another chat iii cloud wasn't even asked for them.
    let asked = s.server.received_requests().await.unwrap();
    assert!(!asked.iter().any(|r| r.url.path().ends_with("/summary")));
}
