//! iii cloud as a provider of the `identity` worker: the token of a member's machine, and its check on a team's server.
//! Against wiremock; the last two on a real engine (`III_ENGINE_BIN`), one of them
//! with the real `identity` worker (`IDENTITY_BIN`, `cargo build` in `../identity`; skipped when unset).

mod support;

use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use iii_cloud::identity::{Account, Provider, TokenRequest, VerifyRequest, only_identity};
use iii_cloud::power::Caller;
use iii_cloud::types::*;
use iii_sdk::Error;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use support::real_engine::{RealEngine, call};
use support::{Fake, Harness, harness};
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BOX: &str = "dev-box.iii.cloud";

/// What signs iii cloud's tokens.
struct Signer(EcdsaKeyPair, &'static str);

impl Signer {
    fn new(kid: &'static str) -> Self {
        let (alg, rng) = (&ECDSA_P256_SHA256_FIXED_SIGNING, SystemRandom::new());
        let key = EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
        Self(
            EcdsaKeyPair::from_pkcs8(alg, key.as_ref(), &rng).unwrap(),
            kid,
        )
    }

    fn jwk(&self) -> Value {
        let point = self.0.public_key().as_ref();
        let side = |at: std::ops::Range<usize>| URL_SAFE_NO_PAD.encode(&point[at]);
        json!({"kty": "EC", "crv": "P-256", "alg": "ES256", "use": "sig", "kid": self.1, "x": side(1..33), "y": side(33..65)})
    }

    fn sign(&self, typ: &str, claims: &Value) -> String {
        let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let header = json!({"alg": "ES256", "typ": typ, "kid": self.1});
        let input = format!("{}.{}", part(&header), part(claims));
        let signature = self.0.sign(&SystemRandom::new(), input.as_bytes()).unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

/// What iii cloud says of a member, for `BOX`.
fn claims(cloud: &str) -> Value {
    let now = Utc::now().timestamp();
    json!({
        "iss": cloud, "aud": BOX, "iat": now, "nbf": now, "exp": now + 600, "jti": "j-1",
        "sub": "0b7c1c4e-0000-4000-8000-000000000001",
        "computer": "0b7c1c4e-0000-4000-8000-0000000000c0",
        "machine": "0b7c1c4e-0000-4000-8000-0000000000d0",
        "handle": "cleo-gh", "name": "Cleo", "picture": "https://avatars.example.com/cleo", "admin": false,
    })
}

async fn publish(cloud: &MockServer, keys: &[&Signer]) {
    let keys: Vec<Value> = keys.iter().map(|key| key.jwk()).collect();
    Mock::given(method("GET"))
        .and(path("/.well-known/jwks.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "keys": keys })))
        .mount(cloud)
        .await;
}

/// A machine whose person signed in to `cloud`.
async fn signed_in(cloud: &MockServer) -> Harness {
    let fake = Arc::new(Fake::default()).with_secret("IIICLOUD_SESSION", "iiia_tok");
    let h = harness(&cloud.uri(), fake);
    let mut conn = h.ctx.conn().await;
    conn.status = ConnStatus::Connected;
    conn.method = Some(Method::Browser);
    h.ctx.store.update(|s| s.connection = Some(conn));
    h
}

/// iii cloud's answer to who asks for a token of `audience` with the session of [`signed_in`].
async fn answers(cloud: &MockServer, audience: &str, answer: ResponseTemplate, times: u64) {
    Mock::given(method("POST"))
        .and(path("/api/v1/identity-tokens"))
        .and(header("authorization", "Bearer iiia_tok"))
        .and(body_json(json!({ "audience": audience })))
        .respond_with(answer)
        .expect(times)
        .mount(cloud)
        .await;
}

fn a_token(token: &str, seconds: i64) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "token": token, "expires_in": seconds }))
}

fn of(audience: &str) -> TokenRequest {
    TokenRequest {
        audience: audience.into(),
    }
}

async fn verify(provider: &Provider, token: &str, audience: &str) -> Result<Account, String> {
    let request = VerifyRequest {
        token: token.into(),
        audience: audience.into(),
    };
    provider.verify(request).await.map_err(|error| error.code)
}

async fn requests(cloud: &MockServer, to: &str) -> usize {
    let all = cloud.received_requests().await.unwrap();
    all.iter().filter(|r| r.url.path() == to).count()
}

#[tokio::test]
async fn a_token_is_asked_for_once_per_server_until_it_is_about_to_run_out() {
    let cloud = MockServer::start().await;
    answers(&cloud, BOX, a_token("a.b.c", 600), 1).await;
    answers(&cloud, "short.iii.cloud", a_token("d.e.f", 100), 2).await;
    let h = signed_in(&cloud).await;
    let provider = Provider::new(h.ctx.clone());
    for audience in [BOX, "Dev-Box.iii.cloud", BOX] {
        let token = provider.token(of(audience)).await.unwrap();
        assert_eq!(token.token, "a.b.c");
        let left = token.expires_at.parse::<chrono::DateTime<Utc>>().unwrap() - Utc::now();
        assert!((590..=600).contains(&left.num_seconds()), "{left}");
    }
    for _ in 0..2 {
        let token = provider.token(of("short.iii.cloud")).await.unwrap();
        assert_eq!(token.token, "d.e.f");
    }
}

#[tokio::test]
async fn another_sign_in_gets_a_token_of_its_own() {
    let cloud = MockServer::start().await;
    answers(&cloud, BOX, a_token("a.b.c", 600), 1).await;
    Mock::given(method("POST"))
        .and(path("/api/v1/identity-tokens"))
        .and(header("authorization", "Bearer iiia_other"))
        .respond_with(a_token("g.h.i", 600))
        .expect(1)
        .mount(&cloud)
        .await;
    let h = signed_in(&cloud).await;
    let provider = Provider::new(h.ctx.clone());
    assert_eq!(provider.token(of(BOX)).await.unwrap().token, "a.b.c");
    *h.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::Browser,
        token: "iiia_other".into(),
    });
    assert_eq!(provider.token(of(BOX)).await.unwrap().token, "g.h.i");
}

#[tokio::test]
async fn who_has_no_token_is_told_what_to_do() {
    let cloud = MockServer::start().await;
    let gone = json!({"code": "NOT_FOUND", "message": "You can open no computer at this address."});
    let off = json!({"code": "NOT_CONFIGURED", "message": "Not configured."});
    answers(
        &cloud,
        BOX,
        ResponseTemplate::new(404).set_body_json(gone),
        1,
    )
    .await;
    answers(
        &cloud,
        "off.iii.cloud",
        ResponseTemplate::new(503).set_body_json(off),
        1,
    )
    .await;
    // An iii cloud from before these tokens.
    let no_route = json!({"code": "NOT_FOUND", "message": "No such API endpoint."});
    answers(
        &cloud,
        "old.iii.cloud",
        ResponseTemplate::new(404).set_body_json(no_route),
        1,
    )
    .await;
    // A proxy on the way.
    answers(
        &cloud,
        "page.iii.cloud",
        ResponseTemplate::new(404).set_body_string("<html>404</html>"),
        1,
    )
    .await;
    let h = signed_in(&cloud).await;
    let provider = Provider::new(h.ctx.clone());
    let error = provider.token(of(BOX)).await.err().unwrap();
    assert_eq!(error.code, "NOT_A_MEMBER");
    assert!(error.message.contains(BOX), "{}", error.message);
    // Nobody can say now, which is no answer about the person.
    for audience in ["off.iii.cloud", "old.iii.cloud", "page.iii.cloud"] {
        let error = provider.token(of(audience)).await.err().unwrap();
        assert_eq!(error.code, "CLOUD_ERROR", "{audience}");
    }

    // Nobody signed in, and a key, which is no person: iii cloud is not asked.
    let nobody = harness(&cloud.uri(), Arc::new(Fake::default()));
    let error = Provider::new(nobody.ctx.clone()).token(of(BOX)).await;
    assert_eq!(error.err().unwrap().code, "SIGN_IN_REQUIRED");
    *nobody.ctx.cred.lock().unwrap() = Some(iii_cloud::ctx::Credential {
        method: Method::ApiKey,
        token: "iii_key".into(),
    });
    let error = Provider::new(nobody.ctx.clone()).token(of(BOX)).await;
    assert_eq!(error.err().unwrap().code, "SIGN_IN_REQUIRED");
}

#[tokio::test]
async fn the_computers_a_person_may_open_are_of_all_their_teams() {
    let cloud = MockServer::start().await;
    let get = |of: &str, answer: ResponseTemplate| {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{of}")))
            .and(header("authorization", "Bearer iiia_tok"))
            .respond_with(answer)
            .mount(&cloud)
    };
    let ok = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    let team = |id: &str| json!({ "id": id, "name": id, "slug": id, "role": "member" });
    let computer = |name: &str, state: &str, open: bool| {
        json!({
            "id": name, "name": name, "url": format!("https://{name}.iii.cloud"),
            "engine_url": format!("wss://{name}.iii.cloud/_iii/ws"), "state": state, "can": { "open": open },
        })
    };
    let user = json!({ "id": "u-1", "email": "cleo@example.com" });
    let teams = [team("t-1"), team("t-2"), team("t-3"), team("t-4")];
    get("/me", ok(json!({ "user": user, "teams": teams }))).await;
    let first = [
        computer("team-box", "running", true),
        computer("asleep", "stopped", true),
        computer("private", "running", false),
    ];
    get("/teams/t-1/computers", ok(json!({ "computers": first }))).await;
    let error = json!({ "code": "INTERNAL", "message": "Something went wrong." });
    let down = ResponseTemplate::new(500).set_body_json(error);
    get("/teams/t-2/computers", down).await;
    let third = [computer("other-box", "running", true)];
    get("/teams/t-3/computers", ok(json!({ "computers": third }))).await;
    let slow = ok(json!({ "computers": [computer("slow-box", "running", true)] }));
    get(
        "/teams/t-4/computers",
        slow.set_delay(Duration::from_secs(20)),
    )
    .await;

    let h = signed_in(&cloud).await;
    let found = Provider::new(h.ctx.clone()).servers().await.unwrap();
    assert_eq!(
        json!(found.servers),
        json!([
            { "url": "wss://team-box.iii.cloud/_iii/ws", "name": "team-box" },
            { "url": "wss://other-box.iii.cloud/_iii/ws", "name": "other-box" },
        ])
    );
    let nobody = harness(&cloud.uri(), Arc::new(Fake::default()));
    let refused = Provider::new(nobody.ctx.clone()).servers().await;
    assert_eq!(refused.unwrap_err().code, "SIGN_IN_REQUIRED");
}

#[tokio::test]
async fn a_sign_in_that_ended_has_to_sign_in_again() {
    let cloud = MockServer::start().await;
    let out = json!({"code": "UNAUTHENTICATED", "message": "Sign in."});
    answers(
        &cloud,
        BOX,
        ResponseTemplate::new(401).set_body_json(&out),
        1,
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/me"))
        .respond_with(ResponseTemplate::new(401).set_body_json(&out))
        .mount(&cloud)
        .await;
    let h = signed_in(&cloud).await;
    let error = Provider::new(h.ctx.clone()).token(of(BOX)).await;
    assert_eq!(error.err().unwrap().code, "SIGN_IN_REQUIRED");
    assert_eq!(h.ctx.conn().await.status, ConnStatus::Expired);
}

#[tokio::test]
async fn a_server_reads_who_a_token_is_of_without_a_sign_in() {
    let cloud = MockServer::start().await;
    let signer = Signer::new("k-1");
    publish(&cloud, &[&signer]).await;
    let h = harness(&cloud.uri(), Arc::new(Fake::default()));
    let provider = Provider::new(h.ctx.clone());
    let mut said = claims(&cloud.uri());
    let account = verify(&provider, &signer.sign("computer-identity", &said), BOX)
        .await
        .unwrap();
    let ends = chrono::DateTime::from_timestamp(said["exp"].as_i64().unwrap(), 0).unwrap();
    assert_eq!(
        serde_json::to_value(&account).unwrap(),
        json!({
            "subject": said["sub"], "handle": "cleo-gh", "display_name": "Cleo",
            "avatar_url": "https://avatars.example.com/cleo", "machine": said["machine"], "admin": false,
            "expires_at": ends.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        })
    );
    // Without a GitHub login the name, and somebody with neither still gets in.
    for (handle, name, expected) in [
        (Value::Null, json!("Cleo"), "Cleo"),
        (json!(" "), Value::Null, "member"),
    ] {
        (said["handle"], said["name"]) = (handle, name);
        said["admin"] = json!(true);
        let account = verify(&provider, &signer.sign("computer-identity", &said), BOX).await;
        let account = account.unwrap();
        assert_eq!((account.handle.as_str(), account.admin), (expected, true));
    }
    assert_eq!(requests(&cloud, "/.well-known/jwks.json").await, 1);
}

#[tokio::test]
async fn a_token_that_iii_cloud_did_not_make_for_this_server_is_refused() {
    let cloud = MockServer::start().await;
    let (signer, stranger) = (Signer::new("k-1"), Signer::new("k-1"));
    publish(&cloud, &[&signer]).await;
    let h = harness(&cloud.uri(), Arc::new(Fake::default()));
    let provider = Provider::new(h.ctx.clone());
    let good = claims(&cloud.uri());
    let with = |claim: &str, value: Value| {
        let mut claims = good.clone();
        claims[claim] = value;
        signer.sign("computer-identity", &claims)
    };
    let now = Utc::now().timestamp();
    let token = signer.sign("computer-identity", &good);
    let (input, signature) = token.rsplit_once('.').unwrap();
    let (head, _) = input.split_once('.').unwrap();
    let mut admin = good.clone();
    admin["admin"] = json!(true);
    let admin = URL_SAFE_NO_PAD.encode(admin.to_string());
    let unsigned =
        URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"computer-identity","kid":"k-1"}"#);
    let wrong = [
        ("another server", with("aud", json!("other.iii.cloud"))),
        ("another cloud", with("iss", json!("https://evil.test"))),
        ("run out", with("exp", json!(now))),
        ("not yet", with("nbf", json!(now + 300))),
        ("the registry's", signer.sign("registry-service", &good)),
        ("somebody's key", stranger.sign("computer-identity", &good)),
        ("changed", format!("{head}.{admin}.{signature}")),
        ("no signature", format!("{input}.")),
        ("alg none", format!("{unsigned}.{admin}.")),
        (
            "a claim missing",
            signer.sign("computer-identity", &json!({"aud": BOX})),
        ),
        ("a long one", format!("{input}.{}", "A".repeat(9000))),
        ("an invite's", "idt_0123456789".to_string()),
        ("nothing", String::new()),
    ];
    for (what, token) in wrong {
        assert_eq!(
            verify(&provider, &token, BOX).await.unwrap_err(),
            "NOT_A_MEMBER",
            "{what}"
        );
    }
    assert!(verify(&provider, &token, BOX).await.is_ok());
}

#[tokio::test]
async fn a_new_key_is_read_and_a_forged_one_does_not_make_the_server_ask_each_time() {
    let cloud = MockServer::start().await;
    let (old, new) = (Signer::new("k-1"), Signer::new("k-2"));
    let h = harness(&cloud.uri(), Arc::new(Fake::default()));
    let provider = Provider::new(h.ctx.clone());
    let said = claims(&cloud.uri());
    let [by_old, by_new] = [&old, &new].map(|key| key.sign("computer-identity", &said));
    // iii cloud does not answer: that says nothing about the person.
    for _ in 0..3 {
        let answer = verify(&provider, &by_old, BOX).await;
        assert_eq!(answer.unwrap_err(), "CLOUD_UNREACHABLE");
    }
    assert_eq!(requests(&cloud, "/.well-known/jwks.json").await, 1);
    let rest = || tokio::time::sleep(h.ctx.secs(31));
    publish(&cloud, &[&old]).await;
    rest().await;
    assert!(verify(&provider, &by_old, BOX).await.is_ok());
    for _ in 0..5 {
        let answer = verify(&provider, &by_new, BOX).await;
        assert_eq!(answer.unwrap_err(), "UNKNOWN_KEY");
    }
    assert_eq!(requests(&cloud, "/.well-known/jwks.json").await, 2);
    // The key changes: the next token of the new one is read, and none of the old one is any more. Its person was not
    // turned away: their machine asks for another soon.
    cloud.reset().await;
    publish(&cloud, &[&new]).await;
    rest().await;
    assert!(verify(&provider, &by_new, BOX).await.is_ok());
    assert_eq!(
        verify(&provider, &by_old, BOX).await.unwrap_err(),
        "UNKNOWN_KEY"
    );
}

#[test]
fn only_the_identity_worker_is_answered() {
    assert!(only_identity(&Caller::Other(Some("identity".into()))).is_ok());
    for caller in [
        Caller::Agent(Some("s-1".into())),
        Caller::Screen("browser:1".into()),
        Caller::Relay("queue".into()),
        Caller::Relay("rbac-proxy:s1:identity".into()),
        Caller::Observer("o-1".into()),
        Caller::Other(Some("kanban".into())),
        Caller::Other(None),
    ] {
        let error = only_identity(&caller).unwrap_err();
        assert_eq!(error.code, "NOT_ALLOWED", "{caller:?}");
    }
}

fn code(answer: Result<Value, Error>) -> String {
    match answer {
        Ok(_) => "yes".into(),
        Err(Error::Remote { code, .. }) => code,
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn through_the_engine_only_the_worker_called_identity_gets_a_token() {
    let Some(engine) = RealEngine::start().await else {
        return;
    };
    let cloud = MockServer::start().await;
    answers(&cloud, BOX, a_token("a.b.c", 600), 1).await;
    let h = signed_in(&cloud).await;
    let worker = engine.client("iii-cloud").await;
    iii_cloud::identity::register(&worker, &h.ctx);
    // The worker asks its engine who calls.
    *h.fake.engine.lock().unwrap() = Some(worker.clone());
    let asked = json!({ "audience": BOX });
    let kanban = engine.client("kanban").await;
    let refused = call(&kanban, "identity-iii-cloud::token", asked.clone()).await;
    assert_eq!(code(refused), "NOT_ALLOWED");
    let identity = engine.client("identity").await;
    let answer = call(&identity, "identity-iii-cloud::token", asked).await;
    assert_eq!(answer.unwrap()["token"], "a.b.c");
}

/// A worker of ours, killed when the test ends.
struct Worker(Child, #[allow(dead_code)] tempfile::TempDir);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The real `identity` worker of this engine, with iii cloud as its provider, and this worker's side of it.
async fn machine(engine: &RealEngine, binary: &std::path::Path, h: &Harness) -> Worker {
    let ours = engine.client("iii-cloud").await;
    iii_cloud::identity::register(&ours, &h.ctx);
    *h.fake.engine.lock().unwrap() = Some(ours);
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::write(
        dir.path().join("identity.yaml"),
        format!("data_path: {}\nprovider: iii-cloud\n", data.display()),
    )
    .unwrap();
    let child = Command::new(binary)
        .args(["--url", &engine.url, "--config", "identity.yaml"])
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let probe = engine.client("probe").await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while call(&probe, "identity::servers::list", json!({}))
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("identity answers");
    Worker(child, dir)
}

/// The team's server on one machine, a member's on another: the member joins with the address alone, and a worker of
/// theirs is known on the server by their account.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_joins_a_team_with_their_iii_cloud_account() {
    let Some(binary) = std::env::var_os("IDENTITY_BIN").map(std::path::PathBuf::from) else {
        return;
    };
    let (Some(server), Some(theirs)) = (RealEngine::start().await, RealEngine::start().await)
    else {
        return;
    };
    let cloud = MockServer::start().await;
    let signer = Signer::new("k-1");
    publish(&cloud, &[&signer]).await;
    let issuer = cloud.uri();
    Mock::given(method("POST"))
        .and(path("/api/v1/identity-tokens"))
        .and(header("authorization", "Bearer iiia_tok"))
        .respond_with(move |request: &wiremock::Request| {
            let mut said = claims(&issuer);
            said["aud"] = request.body_json::<Value>().unwrap()["audience"].clone();
            a_token(&signer.sign("computer-identity", &said), 600)
        })
        .mount(&cloud)
        .await;
    let get = |of: &str, body: Value| {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1{of}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&cloud)
    };
    get("/me", json!({ "teams": [{ "id": "t-1" }] })).await;
    let computer = json!({ "name": "team-box", "engine_url": server.url, "state": "running", "can": { "open": true } });
    get("/teams/t-1/computers", json!({ "computers": [computer] })).await;
    // Nobody is signed in on the server.
    let on_server = harness(&cloud.uri(), Arc::new(Fake::default()));
    let on_theirs = signed_in(&cloud).await;
    let _running = (
        machine(&server, &binary, &on_server).await,
        machine(&theirs, &binary, &on_theirs).await,
    );
    let (admin, cleo) = (server.client("person").await, theirs.client("person").await);
    let setup = json!({ "name": "clara", "url": server.url });
    call(&admin, "identity::team::setup", setup).await.unwrap();

    let found = call(&cleo, "identity::servers::find", json!({})).await;
    let found = &found.unwrap()["teams"][0];
    assert_eq!(
        (&found["computer"], &found["url"], &found["name"]),
        (&json!("team-box"), &json!(server.url), &Value::Null)
    );
    let joined = call(&cleo, "identity::join", json!({ "url": found["url"] })).await;
    let joined = joined.unwrap();
    assert_eq!(
        (joined["name"].as_str(), joined["provider"].as_str()),
        (Some("cleo-gh"), Some("iii-cloud"))
    );
    let host = server.url.trim_start_matches("ws://");
    let kanban = theirs.client("kanban").await;
    let token = call(&kanban, "identity::token", json!({ "server": host })).await;
    let token = json!({ "token": token.unwrap()["token"] });
    let person = call(&admin, "identity::verify", token.clone())
        .await
        .unwrap();
    assert_eq!(person["display_name"], "Cleo");
    assert_eq!(person["machine"], claims("")["machine"]);
    // One token for the look, the join and the worker.
    assert_eq!(requests(&cloud, "/api/v1/identity-tokens").await, 1);

    call(
        &admin,
        "identity::member::remove",
        json!({ "who": "cleo-gh" }),
    )
    .await
    .unwrap();
    let refused = call(&admin, "identity::verify", token).await;
    assert_eq!(code(refused), "NOT_A_MEMBER", "whatever iii cloud says");
}
