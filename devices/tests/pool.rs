//! The pool's client against a stand-in that answers as Simlock 0.12.0 does.

mod support;

use std::time::Duration;

use devices::commands::Do;
use devices::models::{Model, Platform};
use devices::pool::Pool;
use devices::source::{Failure, Progress, Token};
use serde_json::json;
use support::{Asked, StandIn};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const SECRET: &str = "slk_test";

fn pool(stand_in: &StandIn) -> Pool {
    Pool::new("Mac mini", &stand_in.url, Token::new(SECRET.into())).unwrap()
}

fn iphone() -> Model {
    Model {
        platform: Platform::Ios,
        name: "iPhone 17 Pro".into(),
        version: "27.0".into(),
        id: None,
        running: false,
        phone: false,
        closed_to_us: None,
    }
}

fn lease() -> serde_json::Value {
    json!({
        "address": "6F1D2A8C-3B4E-4F7A-9C2D-8E5B1A7F3C90", "createdAt": "2026-12-25T09:12:41.000Z",
        "dataPlane": null, "device": "iPhone 17 Pro", "deviceId": "dev_8c1f",
        "expiresAt": "2026-12-25T09:42:41.000Z", "id": "w1.lse_3b9d", "mode": "full", "os": "27.0",
        "platform": "ios", "ttlMs": 1_800_000, "udid": "6F1D2A8C-3B4E-4F7A-9C2D-8E5B1A7F3C90",
        "label": "iii"
    })
}

fn request(state: &str, more: serde_json::Value) -> String {
    let mut request =
        json!({ "createdAt": "2026-12-25T09:12:00.000Z", "id": "req_7d1a", "state": state });
    let fields = request.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    json!({ "request": request }).to_string()
}

fn refusal(code: &str) -> String {
    json!({ "error": { "code": code, "message": "Requester tok_9f2c already holds lease lse_other" } })
        .to_string()
}

#[tokio::test]
async fn a_device_is_asked_for_waited_for_kept_and_given_back() {
    let stand_in = StandIn::new(|asked: &Asked| {
        let answer = match asked.line.as_str() {
            "POST /v1/lease-requests" => return (201, request("queued", json!({ "queuePosition": 2 }))),
            "GET /v1/lease-requests/req_7d1a?wait=0" => {
                request("queued", json!({ "queuePosition": 1 }))
            }
            "GET /v1/lease-requests/req_7d1a?wait=50" => {
                request("granted", json!({ "lease": lease() }))
            }
            "POST /v1/leases/w1.lse_3b9d/renew" => {
                json!({ "expiresAt": "x", "leaseId": "w1.lse_3b9d", "notices": [] }).to_string()
            }
            "GET /v1/leases" => json!({ "leases": [{ "id": "w1.lse_3b9d", "deviceId": "dev_8c1f" }] }).to_string(),
            "GET /v1/leases/w1.lse_3b9d" => json!({ "lease": lease() }).to_string(),
            "DELETE /v1/leases/w1.lse_3b9d" => {
                return (202, json!({ "device": { "id": "dev_8c1f", "state": "reclaiming" }, "released": true }).to_string());
            }
            other => panic!("nobody asks for {other}"),
        };
        (200, answer)
    })
    .await;
    let pool = pool(&stand_in);

    let wish = pool.ask(&iphone(), "wish-1").await.unwrap();
    assert_eq!(wish, "req_7d1a");
    assert_eq!(
        pool.progress(&wish, false).await.unwrap(),
        Progress::Queued(Some(1))
    );
    let Progress::Granted(lease) = pool.progress(&wish, true).await.unwrap() else {
        panic!("it is there");
    };
    assert_eq!(
        (lease.id.as_str(), lease.os.as_str()),
        ("w1.lse_3b9d", "27.0")
    );
    pool.renew(&lease.id).await.unwrap();
    assert_eq!(pool.held().await.unwrap(), std::slice::from_ref(&lease.id));
    assert_eq!(pool.lease(&lease.id).await.unwrap(), lease);
    pool.release(&lease.id).await.unwrap();

    let asked = stand_in.asked();
    assert_eq!(
        asked[0].body,
        json!({
            "platform": "ios", "device": "iPhone 17 Pro", "label": "iii",
            "leaseId": "wish-1", "ttlMs": 900_000
        })
    );
    assert!(asked[0].headers.contains("idempotency-key: wish-1"));
    for one in &asked {
        assert!(
            one.headers.contains("authorization: bearer slk_test"),
            "{one:?}"
        );
    }
}

#[tokio::test]
async fn refusals_are_told_in_our_words_and_name_nobody() {
    for (status, code, says) in [
        (409, "REQUESTER_ALREADY_LEASED", "lease.maxPerRequester"),
        (401, "UNAUTHENTICATED", "make a new one"),
        (403, "FORBIDDEN", "doesn't allow"),
        (503, "NO_CAPACITY", "no free device"),
        (422, "RUNTIME_MISSING", "version installed"),
        (503, "STREAM_UNAVAILABLE", "capabilities.stream.enabled"),
        (500, "SOMETHING_NEW", "HTTP 500"),
    ] {
        let stand_in = StandIn::new(move |_: &Asked| (status, refusal(code))).await;
        let failure = pool(&stand_in).ask(&iphone(), "k").await.unwrap_err();
        let told = failure.to_string();
        assert!(told.contains(says), "{code}: {told}");
        for private in ["tok_9f2c", "lse_other", SECRET] {
            assert!(!told.contains(private), "{told}");
        }
    }
}

#[tokio::test]
async fn a_lease_that_is_over_is_known_as_such() {
    let stand_in = StandIn::new(|_: &Asked| (404, refusal("UNKNOWN_LEASE"))).await;
    let pool = pool(&stand_in);
    // A gateway that just started says so too: whoever asks decides.
    assert_eq!(pool.renew("lse_1").await, Err(Failure::Unknown));
    assert_eq!(pool.release("lse_1").await, Err(Failure::Unknown));

    let stand_in = StandIn::new(|_: &Asked| (409, refusal("EXEC_LEASE_ENDED"))).await;
    let pool = self::pool(&stand_in);
    let ran = pool.exec("lse_1", Platform::Ios, Do::Screenshot).await;
    assert_eq!(ran, Err(Failure::LeaseEnded));
}

#[tokio::test]
async fn a_pool_that_is_away_is_told_from_one_that_says_no() {
    for status in [500, 502, 503, 530] {
        let stand_in = StandIn::new(move |_: &Asked| (status, "Bad Gateway".into())).await;
        let failure = pool(&stand_in).models().await.unwrap_err();
        assert!(matches!(failure, Failure::Unreachable(_)), "{status}");
    }
    let stand_in = StandIn::new(|_: &Asked| (503, refusal("WORKER_UNREACHABLE"))).await;
    let failure = pool(&stand_in).renew("lse_1").await.unwrap_err();
    assert!(matches!(failure, Failure::Unreachable(_)));
    let stand_in = StandIn::new(|_: &Asked| (401, refusal("UNAUTHENTICATED"))).await;
    let failure = pool(&stand_in).renew("lse_1").await.unwrap_err();
    assert!(matches!(failure, Failure::NoToken(_)));
}

#[tokio::test]
async fn waiting_can_be_given_up_until_the_pool_has_begun() {
    for (status, stopped) in [(204, true), (404, true), (409, false)] {
        let stand_in = StandIn::new(move |_: &Asked| (status, String::new())).await;
        assert_eq!(
            pool(&stand_in).cancel("req_1").await,
            Ok(stopped),
            "{status}"
        );
    }
}

#[tokio::test]
async fn only_an_agents_token_is_taken() {
    for (role, fine) in [
        ("agent", true),
        ("operator", false),
        ("admin", false),
        ("viewer", false),
    ] {
        let identity = json!({ "name": "iii-server", "role": role }).to_string();
        let stand_in = StandIn::new(move |_: &Asked| (200, identity.clone())).await;
        assert_eq!(pool(&stand_in).check_token().await.is_ok(), fine, "{role}");
    }
}

#[tokio::test]
async fn the_token_is_not_carried_to_where_a_redirect_leads() {
    let stand_in = StandIn::new(|_: &Asked| (302, String::new())).await;
    let failure = pool(&stand_in).check_token().await.unwrap_err();
    assert!(failure.to_string().contains("HTTP 302"), "{failure}");
    assert_eq!(stand_in.asked().len(), 1);
}

#[tokio::test]
async fn another_program_at_that_address_is_no_pool() {
    let stand_in = StandIn::new(|_: &Asked| (200, "<html>Sign in</html>".into())).await;
    let failure = pool(&stand_in).models().await.unwrap_err();
    assert!(failure.to_string().contains("0.11.0"), "{failure}");
    let nobody = Pool::new("Mac mini", "http://127.0.0.1:1", Token::new(SECRET.into())).unwrap();
    let failure = nobody.models().await.unwrap_err();
    assert!(
        failure.to_string().contains("can't be reached"),
        "{failure}"
    );
}

#[tokio::test]
async fn a_wish_the_pool_took_is_not_over_because_its_answer_can_not_be_read() {
    for answer in ["{}", "<html>Sign in</html>"] {
        let stand_in = StandIn::new(move |_: &Asked| (201, answer.into())).await;
        let pool = pool(&stand_in);
        let asked = pool.ask(&iphone(), "k").await.unwrap_err();
        assert!(matches!(&asked, Failure::Unreachable(why) if why.contains("0.11.0")));
        let so_far = pool.progress("req_1", false).await.unwrap_err();
        assert!(matches!(so_far, Failure::Unreachable(_)), "{so_far:?}");
    }
}

#[tokio::test]
async fn a_picture_that_never_begins_is_given_up() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let pool = Pool::new("Mac mini", &url, Token::new(SECRET.into())).unwrap();
    let asking = tokio::spawn(async move { pool.stream("lse_1").await.map(|_| ()) });
    // It takes the question, and says nothing.
    let (mut line, _) = listener.accept().await.unwrap();
    assert!(line.read(&mut [0; 1024]).await.unwrap() > 0);
    tokio::time::pause();
    let ended = tokio::time::timeout(Duration::from_secs(60), asking).await;
    let ended = ended.expect("somebody waits for ever").unwrap();
    assert!(matches!(ended, Err(Failure::Unreachable(_))), "{ended:?}");
}

#[tokio::test]
async fn a_command_is_one_of_the_fixed_ones_and_its_picture_arrives() {
    let stand_in = StandIn::new(|asked: &Asked| {
        assert_eq!(asked.line, "POST /v1/leases/lse_1/exec");
        let said = match asked.body["args"][0].as_str() {
            Some("io") => {
                "event: output\ndata: {\"chunk\":\"iVBORw==\",\"stream\":\"stdout\",\"encoding\":\"base64\"}\n\n\
                 event: exit\ndata: {\"exitCode\":0}\n\n"
            }
            Some("launch") => {
                "event: output\ndata: {\"chunk\":\"/Users/somebody\",\"stream\":\"stderr\"}\n\n\
                 event: exit\ndata: {\"exitCode\":4}\n\n"
            }
            _ => "event: error\ndata: {\"error\":{\"code\":\"EXEC_LEASE_ENDED\",\"message\":\"\"}}\n\n",
        };
        (200, said.to_string())
    })
    .await;
    let pool = pool(&stand_in);
    let run = |what| pool.exec("lse_1", Platform::Ios, what);
    assert_eq!(run(Do::Screenshot).await.unwrap(), b"\x89PNG");
    let failed = run(Do::Launch("com.example.App")).await.unwrap_err();
    assert!(failed.to_string().contains("no such app"), "{failed}");
    assert!(!failed.to_string().contains("somebody"), "{failed}");
    assert_eq!(run(Do::Copy("x")).await, Err(Failure::LeaseEnded));
    assert!(run(Do::Launch("--help")).await.is_err());
    assert_eq!(stand_in.asked().len(), 3, "refused before it was sent");
}
