//! A relay opens, for one worker, and closes.

use std::time::Instant;

use iii_sdk::InvocationCtx;

use super::door::{PACK, PROOF, REFS, proof};
use super::testing::*;
use super::*;

fn ask(text: Value) -> OpenRequest {
    serde_json::from_value(text).unwrap()
}

#[test]
fn the_ide_worker_reads_the_same_list() {
    let list: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/relay.json")).unwrap();
    let text = |key: &str| list[key].as_str().unwrap().to_string();
    assert_eq!(list["open"]["function"], OPEN_ID);
    assert_eq!(list["close"]["function"], CLOSE_ID);
    assert_eq!(text("header"), door::SECRET.as_str());
    assert_eq!((text("refs"), text("pack")), (REFS.into(), PACK.into()));
    assert_eq!(text("proof_path"), PROOF);
    let request = ask(list["open"]["request"].clone());
    let mut hash = [0; 32];
    hex::decode_to_slice(&request.secret_sha256, &mut hash).unwrap();
    use sha2::Digest as _;
    let own: [u8; 32] = sha2::Sha256::digest(text("secret")).into();
    assert_eq!(own, hash);
    let says = proof(&hash, &text("host"), &text("number"));
    assert_eq!(says, text("proof"));
    let answer = OpenResponse {
        id: "relay-1".into(),
        port: 4711,
        repository: Repository {
            id: 42,
            full_name: "acme/web".into(),
        },
        login: "octocat".into(),
    };
    assert_eq!(
        serde_json::to_value(answer).unwrap(),
        list["open"]["answer"]
    );
    let answer = serde_json::to_value(CloseResponse { closed: true }).unwrap();
    assert_eq!(answer, list["close"]["answer"]);
}

async fn is_open(port: u16) -> bool {
    tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_ok()
}

/// A process that is being started has a copy of every socket for some
/// milliseconds, and the port is open for as long, with nobody behind it.
async fn is_closed_soon(port: u16) -> bool {
    let closed = async {
        while is_open(port).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), closed)
        .await
        .is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn it_closes_when_asked_and_ends_what_is_under_way() {
    let github = GitHub::new();
    let relays = github.relays();
    let relay = opened(&relays).await;
    let (hold, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    github.answers(move |_| {
        let _ = held.lock().unwrap().recv();
        None
    });
    let port = relay.port;
    let waiting = tokio::spawn(async move {
        raw(port, request(port, &format!("GET {REFS}"), "").as_bytes()).await
    });
    while github.fetches().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!relays.close("relay-of-nobody").await && is_open(port).await);
    assert!(relays.close(&relay.id).await);
    assert!(is_closed_soon(port).await);
    assert_eq!(waiting.await.unwrap(), "");
    assert!(!relays.close(&relay.id).await);
    drop(hold);

    // The worker's end.
    github.instead.lock().unwrap().take();
    let ports = [opened(&relays).await.port, opened(&relays).await.port];
    relays.close_all().await;
    for port in ports {
        assert!(is_closed_soon(port).await);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_closes_after_a_silence_that_strangers_do_not_break() {
    let github = GitHub::new();
    let relays = github.relays_quiet_for(Duration::from_secs(3));
    let relay = opened(&relays).await;
    let port = relay.port;
    let began = Instant::now();
    // Git's own requests keep it open.
    while began.elapsed() < Duration::from_millis(4500) {
        let refs = request(port, &format!("GET {REFS}"), "");
        assert_eq!(status(&raw(port, refs.as_bytes()).await), "200");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let began = Instant::now();
    while is_open(port).await {
        assert!(began.elapsed() < Duration::from_secs(30));
        let stranger = format!("GET {REFS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        if let Ok(mut stream) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            use tokio::io::AsyncWriteExt as _;
            let _ = stream.write_all(stranger.as_bytes()).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(!relays.close(&relay.id).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_so_many_are_open_at_once() {
    let github = GitHub::new();
    let relays = github.relays();
    let mut ids = Vec::new();
    for _ in 0..8 {
        ids.push(opened(&relays).await.id);
    }
    let repo = "acme/web".parse().unwrap();
    let refused = relays.open(&repo, hash(), TOKEN).await.err().unwrap();
    assert_eq!(refused.code, "too_many_relays");
    relays.close(&ids[0]).await;
    opened(&relays).await;
}

#[test]
fn the_caller_is_who_the_engine_says() {
    let mut call = InvocationCtx {
        function_id: OPEN_ID.into(),
        invocation_id: "i-1".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    assert_eq!((caller(None), caller(Some(&call))), (None, None));
    // A name alone is what a call says of itself.
    call.caller = serde_json::from_value(json!({ "worker_name": "ide" })).unwrap();
    assert_eq!(caller(Some(&call)), None);
    call.caller = serde_json::from_value(json!({ "worker_id": "w-1" })).unwrap();
    assert_eq!(caller(Some(&call)).as_deref(), Some("w-1"));
    call.activation = Some(serde_json::from_value(json!({ "observer_id": "o-1" })).unwrap());
    assert_eq!(caller(Some(&call)), None);

    let workers = json!({ "workers": [
        { "id": "w-1", "name": "ide", "namespace": "default" },
        { "id": "w-2", "name": "harness", "namespace": "default" },
        { "id": "w-3", "namespace": "default" },
        { "id": "w-4", "name": "ide", "namespace": "shop" },
        { "id": "w-5", "name": "ide" },
    ] });
    let of = |namespace: &str| {
        let all = ["w-1", "w-2", "w-3", "w-4", "w-5", "w-6", ""];
        all.map(|id| is_ide(&workers, id, namespace))
    };
    // The one of the own namespace, and no other that has the name too.
    let only = |at: usize| std::array::from_fn(|n| n == at);
    assert_eq!((of("default"), of("shop")), (only(0), only(3)));
    assert_eq!(of("other"), [false; 7]);
    assert!(!is_ide(&json!({}), "w-1", "default"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_opens_for_a_repository_of_github_with_a_login_of_its_own() {
    let github = GitHub::new();
    let relays = github.relays();
    let good = json!({ "repository": "acme/web", "secret_sha256": hex::encode(hash()) });
    let own = Token::Value(TOKEN.into());
    let refused = async |request: Value, token: &Token, server: &str| {
        let refused = open(&relays, &ask(request), token, server).await;
        let refused = refused.err().unwrap();
        assert!(is_clean(&refused.message), "{refused:?}");
        refused.code
    };
    assert_eq!(
        refused(good.clone(), &Token::Ambient, "").await,
        "no_own_login"
    );
    let on_theirs = refused(good.clone(), &own, "ghe.example.com").await;
    assert_eq!(on_theirs, "only_github_com");
    for hash in ["", "7", &"g".repeat(64), &"7".repeat(66)] {
        let request = json!({ "repository": "acme/web", "secret_sha256": hash });
        assert_eq!(refused(request, &own, "").await, "invalid_secret");
    }
    assert_eq!(github.asked.lock().unwrap().len(), 0);
    assert_eq!(
        refused(good.clone(), &Token::Value("x".into()), "").await,
        "bad_token"
    );
    let other = Token::Value("ghs_anotherTokenOfNobody".into());
    assert_eq!(refused(good.clone(), &other, "").await, "bad_token");

    let answer = open(&relays, &ask(good), &own, "GitHub.com").await.unwrap();
    let text = serde_json::to_string(&answer).unwrap();
    assert!(
        is_clean(&text) && !text.contains(&hex::encode(hash())),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn github_is_asked_for_the_number_and_the_name_first() {
    let github = GitHub::new();
    let relays = github.relays();
    let repo: Repo = "acme/web".parse().unwrap();
    let kind = "Content-Type: application/json\r\n";
    let error = |what: &str| {
        let text = json!({
            "data": { "viewer": { "login": "octocat" }, "repository": null },
            "errors": [{ "type": what, "message": format!("no {TOKEN}") }],
        });
        response("200 OK", kind, text.to_string().as_bytes())
    };
    let secret = TOKEN.as_bytes();
    for (answer, code) in [
        (error("NOT_FOUND"), "not_found"),
        (error("FORBIDDEN"), "forbidden"),
        (error("OTHER"), "github_error"),
        (response("401 Unauthorized", "", secret), "bad_token"),
        (response("403 Forbidden", "", secret), "forbidden"),
        (
            response("429 Too Many Requests", "", secret),
            "rate_limited",
        ),
        (response("500 Oh No", "", secret), "github_error"),
        (
            response("302 Found", "Location: /other\r\n", b""),
            "github_error",
        ),
        (response("200 OK", kind, secret), "github_error"),
        (response("200 OK", kind, &[b' '; 100_000]), "github_error"),
        (about(42, "acme/web/../x"), "github_error"),
        (about(42, "evil.example/acme/web"), "github_error"),
        (about(42, &format!("acme/{TOKEN}")), "github_error"),
        (Vec::new(), "offline"),
    ] {
        github.answers(move |_| Some(answer.clone()));
        let refused = relays.open(&repo, hash(), TOKEN).await.err().unwrap();
        assert_eq!(refused.code, code);
        assert!(is_clean(&format!("{refused:?}")), "{refused:?}");
    }

    // Another name by now: that one is said, and that one is fetched.
    github.answers(|ask| {
        let api = ask.head.starts_with("post /graphql");
        api.then(|| about(43, "acme/site"))
    });
    let relay = relays.open(&repo, hash(), TOKEN).await.unwrap();
    assert_eq!((relay.about.id, &*relay.about.full_name), (43, "acme/site"));
    let refs = request(relay.port, &format!("GET {REFS}"), "");
    raw(relay.port, refs.as_bytes()).await;
    let fetch = &github.fetches()[0].head;
    assert!(
        fetch.starts_with("get /acme/site.git/info/refs?"),
        "{fetch}"
    );
}

/// What the log has, of all tests that run meanwhile.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// It listens for the whole program and looks at its own relay's lines. For one
/// thread alone it could miss some: whether anybody listens to a line is noted
/// once, by whichever test comes to it first.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_says_what_the_account_was_used_for_and_nothing_private() {
    let log = Log::default();
    let to = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || to.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let github = GitHub::new();
    let relays = github.relays();
    let relay = opened(&relays).await;
    let port = relay.port;
    let refs = |secret: &str| {
        let head = format!("GET {REFS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
        format!("{head}{}: {secret}\r\n\r\n", door::SECRET.as_str())
    };
    for _ in 0..3 {
        assert_eq!(status(&raw(port, refs("no").as_bytes()).await), "403");
    }
    assert_eq!(status(&raw(port, refs(SECRET).as_bytes()).await), "200");
    github.answers(|_| Some(response("404 Not Found", "", b"")));
    assert_eq!(status(&raw(port, refs(SECRET).as_bytes()).await), "404");
    assert!(relays.close(&relay.id).await);

    let said = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let own = format!("relay={}", relay.id);
    let ours: Vec<&str> = said.lines().filter(|line| line.contains(&own)).collect();
    let times = |what: &str| ours.iter().filter(|line| line.contains(what)).count();
    assert_eq!(times("repository_id=42"), ours.len(), "{ours:?}");
    for (what, count) in [
        ("a relay is open", 1),
        ("turned away", 1),
        ("status=200", 1),
        ("status=404", 1),
        ("it was closed", 1),
    ] {
        assert_eq!(times(what), count, "{what}: {ours:?}");
    }
    let hash = hex::encode(hash());
    for private in [TOKEN, SECRET, &*hash, &*basic(), "octocat", "acme/web"] {
        assert!(
            !ours.iter().any(|line| line.contains(private)),
            "{private}: {said}"
        );
    }
}
