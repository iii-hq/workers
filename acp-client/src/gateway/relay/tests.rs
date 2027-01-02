use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;

use super::*;

const WAIT: Duration = Duration::from_secs(5);

/// A gateway that takes one connection.
async fn gateway() -> (Gateway, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let key_env = "MADE_UP".to_string();
    (Gateway { url, key_env }, listener)
}

/// What is asked there, up to and with `end`.
async fn read_to(socket: &mut TcpStream, end: &str) -> String {
    let mut read = Vec::new();
    while !read.ends_with(end.as_bytes()) {
        read.push(socket.read_u8().await.unwrap());
    }
    String::from_utf8(read).unwrap()
}

async fn relay(gateway: &Gateway) -> Relay {
    let relay = Relay::start().await.unwrap();
    relay.point(|| Some((gateway.clone(), "the-real-key".into())));
    relay
}

fn ask(relay: &Relay, path: &str) -> reqwest::RequestBuilder {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    client.post(format!("{}{path}", relay.url())).body("{}")
}

// Prevents: a gateway that is asked with the agent's word, or is told both.
#[tokio::test]
async fn the_gateway_gets_the_key_where_the_agent_put_its_word() {
    for (path, name, before, after) in [
        ("/chat/completions", "authorization", "Bearer ", "Bearer "),
        ("/v1/responses", "authorization", "Bearer ", "Bearer "),
        ("/v1/messages?beta=true", "x-api-key", "", ""),
    ] {
        let (gateway, listener) = gateway().await;
        let relay = relay(&gateway).await;
        let pass = relay.pass().unwrap();
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let asked = read_to(&mut socket, "{}").await;
            let said = "HTTP/1.1 429 X\r\ncontent-length: 2\r\nretry-after: 7\r\nset-cookie: a=b\r\n\r\nno";
            socket.write_all(said.as_bytes()).await.unwrap();
            asked
        });
        let said = ask(&relay, path)
            .header(name, format!("{before}{}", pass.word))
            .header("anthropic-version", "2023-06-01")
            .header("cookie", "mine=1")
            .send()
            .await
            .unwrap();
        assert_eq!(said.status(), 429);
        assert_eq!(said.headers()["retry-after"], "7");
        assert!(said.headers().get("set-cookie").is_none());
        assert_eq!(said.text().await.unwrap(), "no");
        let asked = served.await.unwrap();
        let path = if path == "/chat/completions" {
            "/v1/chat/completions"
        } else {
            path
        };
        assert!(asked.starts_with(&format!("POST {path} ")), "{asked}");
        assert!(
            asked.contains(&format!("{name}: {after}the-real-key\r\n")),
            "{asked}"
        );
        assert!(asked.contains("anthropic-version: 2023-06-01\r\n"));
        assert!(
            !asked.contains(&pass.word) && !asked.contains("cookie"),
            "{asked}"
        );
    }
}

// Prevents: an answer that shows only once it is whole.
#[tokio::test]
async fn an_answer_comes_in_its_pieces() {
    let (gateway, listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    let (seen, first_seen) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_to(&mut socket, "{}").await;
        let head = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\none\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        first_seen.await.unwrap();
        socket.write_all(b"3\r\ntwo\r\n0\r\n\r\n").await.unwrap();
    });
    let asked = ask(&relay, "/v1/responses").bearer_auth(&pass.word);
    let mut said = asked.send().await.unwrap();
    let first = tokio::time::timeout(WAIT, said.chunk()).await.unwrap();
    assert_eq!(first.unwrap().unwrap(), "one");
    seen.send(()).unwrap();
    assert_eq!(said.chunk().await.unwrap().unwrap(), "two");
}

// Prevents: a model that goes on, and is paid for, after the chat was stopped.
#[tokio::test]
async fn an_agent_that_goes_away_ends_the_gateways_answer() {
    let (gateway, listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    let served = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_to(&mut socket, "{}").await;
        let head = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\none\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        // Nothing more is said: only the other side can end this.
        socket.read_u8().await.is_err()
    });
    let asked = ask(&relay, "/v1/responses").bearer_auth(&pass.word);
    let mut said = asked.send().await.unwrap();
    said.chunk().await.unwrap();
    drop(said);
    assert!(tokio::time::timeout(WAIT, served).await.unwrap().unwrap());
}

// Prevents: any program of this computer using the gateway, and a word that
// outlives its agent.
#[tokio::test]
async fn only_a_running_agents_word_is_taken() {
    let (gateway, _listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    let word = pass.word.clone();
    let status = async |asked: reqwest::RequestBuilder| asked.send().await.unwrap().status();
    let path = "/v1/responses";
    assert_eq!(status(ask(&relay, path)).await, 401);
    assert_eq!(status(ask(&relay, path).bearer_auth("iii-")).await, 401);
    for other in ["/v1/models", "/v0/management/config", "/v1/responses/../x"] {
        assert_eq!(status(ask(&relay, other).bearer_auth(&word)).await, 404);
    }
    relay.point(|| None);
    assert_eq!(status(ask(&relay, path).bearer_auth(&word)).await, 403);
    drop(pass);
    assert_eq!(status(ask(&relay, path).bearer_auth(&word)).await, 401);
}

// Prevents: a chat that goes on sending the key to an address the person left.
#[tokio::test]
async fn a_running_agent_asks_the_gateway_that_is_set_now() {
    let (old, left) = gateway().await;
    let relay = relay(&old).await;
    let pass = relay.pass().unwrap();
    drop(left);
    let asked = ask(&relay, "/v1/responses").bearer_auth(&pass.word);
    assert_eq!(asked.send().await.unwrap().status(), 502);

    let (new, listener) = gateway().await;
    relay.point(|| Some((new, "another-key".into())));
    let served = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let asked = read_to(&mut socket, "{}").await;
        let said = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
        socket.write_all(said).await.unwrap();
        asked
    });
    let asked = ask(&relay, "/v1/responses").bearer_auth(&pass.word);
    assert_eq!(asked.send().await.unwrap().status(), 200);
    let told = served.await.unwrap();
    assert!(told.contains("Bearer another-key\r\n"), "{told}");
}

// Prevents: an agent that follows the gateway elsewhere, with the conversation.
#[tokio::test]
async fn a_gateway_that_points_elsewhere_is_not_followed() {
    let (gateway, listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_to(&mut socket, "{}").await;
        let said =
            b"HTTP/1.1 308 X\r\nlocation: http://elsewhere.example/\r\ncontent-length: 0\r\n\r\n";
        socket.write_all(said).await.unwrap();
    });
    let asked = ask(&relay, "/v1/responses").bearer_auth(&pass.word);
    let said = asked.send().await.unwrap();
    assert_eq!(said.status(), 502);
    assert!(said.headers().get("location").is_none());
}

// Prevents: "connection reset" where the reason should stand, in a long chat.
#[tokio::test]
async fn a_long_request_gets_its_refusal() {
    let relay = Relay::start().await.unwrap();
    let pass = relay.pass().unwrap();
    // By hand: a client that reads while it writes may not notice.
    let at = relay.url().strip_prefix("http://").unwrap();
    let mut socket = TcpStream::connect(at).await.unwrap();
    let body = vec![b'x'; 8 * 1024 * 1024];
    let (word, length) = (&pass.word, body.len());
    let head = format!(
        "POST /v1/responses HTTP/1.1\r\nhost: {at}\r\nauthorization: Bearer {word}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n"
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(&body).await.unwrap();
    let mut said = String::new();
    let read = socket.read_to_string(&mut said);
    tokio::time::timeout(WAIT, read).await.unwrap().unwrap();
    assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
    assert!(said.contains("no gateway any more"), "{said}");
}

// Prevents: a word beside another sign-in reaching the gateway.
#[tokio::test]
async fn of_two_sign_ins_neither_reaches_the_gateway() {
    let (gateway, listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    let served = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let asked = read_to(&mut socket, "{}").await;
        let said = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
        socket.write_all(said).await.unwrap();
        asked
    });
    let asked = ask(&relay, "/v1/messages").bearer_auth("the-persons-own");
    let said = asked.header("x-api-key", &pass.word).send().await.unwrap();
    assert_eq!(said.status(), 200);
    let told = served.await.unwrap();
    assert!(told.contains("x-api-key: the-real-key\r\n"), "{told}");
    assert!(
        !told.contains("the-persons-own") && !told.contains(&pass.word),
        "{told}"
    );
}

#[tokio::test]
async fn a_long_wait_belongs_to_one_word_and_retries_stop_here() {
    let (gateway, listener) = gateway().await;
    let relay = relay(&gateway).await;
    let pass = relay.pass().unwrap();
    let other = relay.pass().unwrap();
    let served = tokio::spawn(async move {
        for status in ["429 Too Many Requests", "200 OK"] {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_to(&mut socket, "{}").await;
            let body = r#"{"error":{"message":"Daily limit for the-real-key."}}"#;
            let said = format!(
                "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\nretry-after: 36000\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(said.as_bytes()).await.unwrap();
        }
    });
    for _ in 0..2 {
        let answer = ask(&relay, "/v1/responses")
            .bearer_auth(&pass.word)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 400);
        let body = answer.text().await.unwrap();
        assert!(body.contains("Daily limit") && body.contains("GMT"));
        assert!(!body.contains("the-real-key"));
    }
    let answer = ask(&relay, "/v1/messages")
        .header("x-api-key", &other.word)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    assert!(pass.limit.borrow().is_some());
    assert!(other.limit.borrow().is_none());
    served.await.unwrap();
}

#[tokio::test]
async fn gemini_uses_the_selected_model_and_its_own_header() {
    for action in ["generateContent", "streamGenerateContent", "countTokens"] {
        let (gateway, listener) = gateway().await;
        let relay = relay(&gateway).await;
        let pass = relay.issue(Some(Arc::from("pictures/one"))).unwrap();
        let path = format!("/v1beta/models/pictures/one:{action}");
        let served = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let bytes = read_to(&mut socket, "{}").await;
            socket
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                .await
                .unwrap();
            bytes
        });
        let answer = ask(&relay, &path)
            .header("x-goog-api-key", &pass.word)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 200);
        let request = served.await.unwrap();
        assert!(request.starts_with(&format!("POST {path} ")));
        assert!(request.contains("x-goog-api-key: the-real-key\r\n"));
        assert!(!request.contains(&pass.word));
    }
}

#[test]
fn gemini_routes_are_separate_from_other_providers() {
    let route = Route {
        limit: watch::channel(None).0,
        gemini: Some(Arc::from("chat")),
    };
    for other in [
        "/v1internal:generateContent",
        "/v1beta/models/other:generateContent",
        "/v1beta/models/chat:embedContent",
        "/v1/responses",
    ] {
        assert!(!route.accepts(&GOOGLE, other));
    }
    let path = "/v1beta/models/chat:countTokens";
    assert!(!route.accepts(&header::AUTHORIZATION, path));
    let ordinary = Route {
        gemini: None,
        ..route
    };
    assert!(!ordinary.accepts(&GOOGLE, path));
}
