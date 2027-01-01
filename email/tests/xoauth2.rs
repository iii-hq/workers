//! Logging in with an OAuth access token (`XOAUTH2`) and with a password,
//! against small fake IMAP and SMTP servers on loopback that speak the
//! exchange the way Gmail documents it: a refused token draws an error
//! continuation (`+` / `334`), then `NO` / `535` once the client answers it
//! with an empty line. On IMAP the worker answers it; on SMTP lettre gives up
//! and closes the connection instead, which the fake allows.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use email::config::SmtpConfig;
use email::handlers::send::SendReq;
use email::provider::credential::{Credential, LoginError, login_with_refresh};
use email::provider::imap::connection;
use iii_sdk::errors::Error;
use lettre::{AsyncSmtpTransport, Tokio1Executor};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const GOOD: &str = "good-token";
const ERROR_CHALLENGE: &str = "eyJzdGF0dXMiOiI0MDAiLCJzY2hlbWVzIjoiQmVhcmVyIiwic2NvcGUiOiJodHRwczovL21haWwuZ29vZ2xlLmNvbS8ifQ==";

fn oauth(token: &str) -> Credential {
    Credential::OAuth {
        username: "me@example.com".into(),
        access_token: token.into(),
        expires_at: None,
    }
}

fn code(err: &Error) -> String {
    let Error::Handler(body) = err else {
        panic!("expected a handler error, got {err:?}");
    };
    serde_json::from_str::<Value>(body).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The code of a login the server refused (as opposed to one that failed).
fn refused(err: LoginError) -> String {
    match err {
        LoginError::Refused(e) => code(&e),
        LoginError::Failed(e) => panic!("expected a refusal, got a failure: {e:?}"),
    }
}

/// A stub `auth::get_token` for `email::acct`: answers each ask with the
/// next of `tokens`, as a token store that refreshes on every ask would.
type Left = Arc<Mutex<Vec<String>>>;

fn token_store(
    tokens: &[&str],
) -> (
    impl FnMut() -> std::future::Ready<Result<Value, Error>>,
    Left,
) {
    let left = Arc::new(Mutex::new(
        tokens.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
    ));
    let store = left.clone();
    let fetch = move || {
        let token = store.lock().unwrap().remove(0);
        std::future::ready(Ok(json!({
            "type": "oauth",
            "username": "me@example.com",
            "access_token": token,
            "expires_at": 4_102_444_800i64,
        })))
    };
    (fetch, left)
}

/// What a fake server saw: one decoded SASL response per login attempt.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    fn push(&self, line: String) {
        self.0.lock().unwrap().push(line);
    }
    fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

fn decode(b64: &str) -> String {
    String::from_utf8(B64.decode(b64.trim()).unwrap()).unwrap()
}

fn token_of(xoauth2: &str) -> &str {
    xoauth2
        .split('\x01')
        .find_map(|part| part.strip_prefix("auth=Bearer "))
        .unwrap_or_default()
}

// ---- IMAP ----

/// Serves one IMAP login on `io`: `LOGIN u p`, or `AUTHENTICATE XOAUTH2`
/// accepting only [`GOOD`].
async fn fake_imap<S: AsyncRead + AsyncWrite + Unpin>(io: S, seen: Seen) {
    let mut io = BufReader::new(io);
    io.write_all(b"* OK [CAPABILITY IMAP4rev1 IDLE AUTH=XOAUTH2] fake ready\r\n")
        .await
        .unwrap();
    let mut line = String::new();
    io.read_line(&mut line).await.unwrap();
    let mut words = line.split_whitespace();
    let tag = words.next().unwrap().to_string();
    let command: Vec<&str> = words.collect();
    match command.as_slice() {
        ["LOGIN", user, pass] => {
            seen.push(format!("LOGIN {user} {pass}"));
            io.write_all(format!("{tag} OK LOGIN completed\r\n").as_bytes())
                .await
                .unwrap();
        }
        ["AUTHENTICATE", "XOAUTH2"] => {
            io.write_all(b"+ \r\n").await.unwrap();
            let mut response = String::new();
            io.read_line(&mut response).await.unwrap();
            let decoded = decode(&response);
            seen.push(decoded.clone());
            if token_of(&decoded) == "malformed" {
                io.write_all(format!("{tag} BAD invalid SASL response\r\n").as_bytes())
                    .await
                    .unwrap();
            } else if token_of(&decoded) == GOOD {
                io.write_all(format!("{tag} OK AUTHENTICATE completed\r\n").as_bytes())
                    .await
                    .unwrap();
            } else {
                io.write_all(format!("+ {ERROR_CHALLENGE}\r\n").as_bytes())
                    .await
                    .unwrap();
                let mut empty = String::new();
                io.read_line(&mut empty).await.unwrap();
                seen.push(format!("after challenge: {:?}", empty.trim_end()));
                io.write_all(
                    format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n")
                        .as_bytes(),
                )
                .await
                .unwrap();
            }
        }
        other => panic!("unexpected IMAP command {other:?}"),
    }
    io.flush().await.unwrap();
}

async fn imap_login(cred: &Credential, seen: &Seen) -> Result<(), LoginError> {
    let (client_io, server_io) = tokio::io::duplex(4096);
    let server = tokio::spawn(fake_imap(server_io, seen.clone()));
    let client = async_imap::Client::new(client_io);
    let result = connection::login(client, cred, "acct", Duration::from_secs(5))
        .await
        .map(drop);
    server.await.unwrap();
    result
}

#[tokio::test]
async fn imap_logs_in_with_xoauth2() {
    let seen = Seen::default();
    imap_login(&oauth(GOOD), &seen).await.unwrap();
    assert_eq!(
        seen.all(),
        vec!["user=me@example.com\x01auth=Bearer good-token\x01\x01"]
    );
}

#[tokio::test]
async fn imap_refused_token_is_e616_after_answering_the_error_challenge() {
    let seen = Seen::default();
    let err = imap_login(&oauth("stale-token"), &seen).await.unwrap_err();
    assert_eq!(refused(err), "E616");
    assert_eq!(seen.all()[1], "after challenge: \"\"");
}

#[tokio::test]
async fn imap_bad_is_a_failure_not_a_refusal() {
    let seen = Seen::default();
    match imap_login(&oauth("malformed"), &seen).await {
        Err(LoginError::Failed(e)) => assert_eq!(code(&e), "E616"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[tokio::test]
async fn imap_asks_for_a_fresh_token_once_when_one_is_refused() {
    let seen = Seen::default();
    let (fetch, left) = token_store(&["stale-token", GOOD]);
    login_with_refresh("acct", "E699", None, None, fetch, |cred| {
        let seen = seen.clone();
        async move { imap_login(&cred, &seen).await }
    })
    .await
    .unwrap();
    assert!(left.lock().unwrap().is_empty(), "asked twice");
    let seen = seen.all();
    assert_eq!(token_of(&seen[0]), "stale-token");
    assert_eq!(token_of(&seen[2]), GOOD);
}

#[tokio::test]
async fn imap_password_login_is_unchanged() {
    let seen = Seen::default();
    let cred = Credential::Password {
        username: "u".into(),
        password: "p".into(),
    };
    imap_login(&cred, &seen).await.unwrap();
    assert_eq!(seen.all(), vec!["LOGIN \"u\" \"p\""]);
}

// ---- SMTP ----

/// How the fake SMTP server refuses a token other than [`GOOD`].
#[derive(Clone, Copy)]
enum Refusal {
    /// Gmail's way: `334 <base64 error>`, then `535` after the empty line.
    Challenge,
    /// A plain `535`.
    Direct,
}

/// Accepts SMTP connections on loopback until the test ends. Records each
/// decoded `AUTH` response and each delivered message's `Subject`.
async fn fake_smtp(refusal: Refusal) -> (u16, Seen, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (auths, delivered) = (Seen::default(), Seen::default());
    let (a, d) = (auths.clone(), delivered.clone());
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::spawn(smtp_session(socket, refusal, a.clone(), d.clone()));
        }
    });
    (port, auths, delivered)
}

async fn smtp_session(
    socket: tokio::net::TcpStream,
    refusal: Refusal,
    auths: Seen,
    delivered: Seen,
) {
    let mut io = BufReader::new(socket);
    reply(&mut io, "220 fake ESMTP\r\n").await;
    loop {
        let mut line = String::new();
        if io.read_line(&mut line).await.unwrap() == 0 {
            return;
        }
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("EHLO") {
            reply(&mut io, "250-fake\r\n250 AUTH PLAIN LOGIN XOAUTH2\r\n").await;
        } else if upper.starts_with("AUTH XOAUTH2 ") {
            let decoded = decode(&line["AUTH XOAUTH2 ".len()..]);
            auths.push(decoded.clone());
            if token_of(&decoded) == GOOD {
                reply(&mut io, "235 2.7.0 Accepted\r\n").await;
                continue;
            }
            if let Refusal::Challenge = refusal {
                reply(&mut io, &format!("334 {ERROR_CHALLENGE}\r\n")).await;
                let mut empty = String::new();
                if io.read_line(&mut empty).await.unwrap() == 0 {
                    return;
                }
            }
            reply(&mut io, "535 5.7.8 Username and Password not accepted\r\n").await;
        } else if upper.starts_with("AUTH PLAIN ") {
            auths.push(decode(&line["AUTH PLAIN ".len()..]));
            reply(&mut io, "235 2.7.0 Accepted\r\n").await;
        } else if upper.starts_with("DATA") {
            reply(&mut io, "354 go ahead\r\n").await;
            let mut subject = String::new();
            loop {
                let mut body = String::new();
                io.read_line(&mut body).await.unwrap();
                if let Some(s) = body.strip_prefix("Subject: ") {
                    subject = s.trim_end().to_string();
                }
                if body == ".\r\n" {
                    break;
                }
            }
            delivered.push(subject);
            reply(&mut io, "250 2.0.0 OK queued\r\n").await;
        } else if upper.starts_with("QUIT") {
            reply(&mut io, "221 bye\r\n").await;
            return;
        } else {
            reply(&mut io, "250 ok\r\n").await;
        }
    }
}

async fn reply(io: &mut BufReader<tokio::net::TcpStream>, text: &str) {
    io.write_all(text.as_bytes()).await.unwrap();
    io.flush().await.unwrap();
}

fn smtp_cfg(port: u16) -> SmtpConfig {
    SmtpConfig {
        host: "127.0.0.1".into(),
        port,
        starttls: false,
        username: None,
        password: None,
    }
}

fn message(subject: &str) -> SendReq {
    serde_json::from_value(json!({
        "account": "acct",
        "to": ["to@example.com"],
        "subject": subject,
        "text": "hello",
    }))
    .unwrap()
}

/// Logs in and sends over plain text to the loopback fake. `smtp::send`
/// refuses a token without STARTTLS (see `smtp_oauth_without_starttls_*`),
/// so the token exchange is driven through `smtp::deliver`, which takes the
/// transport as given.
async fn smtp_send(port: u16, cred: &Credential, subject: &str) -> Result<String, LoginError> {
    let message =
        email::provider::smtp::build_message("Me <me@example.com>", &message(subject)).unwrap();
    let transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1").port(port);
    email::provider::smtp::deliver(transport, cred, message, 5_000).await
}

/// `email::send`'s own path: `smtp::send` with the account's configuration.
async fn smtp_send_configured(
    port: u16,
    cred: &Credential,
    subject: &str,
) -> Result<String, LoginError> {
    email::provider::smtp::send(
        "Me <me@example.com>",
        &smtp_cfg(port),
        cred,
        &message(subject),
        5_000,
    )
    .await
    .map(|sent| sent.reply)
}

#[tokio::test]
async fn smtp_oauth_without_starttls_is_refused_before_any_credential_is_sent() {
    let (port, auths, delivered) = fake_smtp(Refusal::Direct).await;
    match smtp_send_configured(port, &oauth(GOOD), "hi").await {
        Err(LoginError::Failed(e)) => assert_eq!(code(&e), "E615"),
        other => panic!("expected E615, got {other:?}"),
    }
    assert!(auths.all().is_empty(), "the server saw no credentials");
    assert!(delivered.all().is_empty());

    // Refused before connecting at all: a bare listener gets no connection.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let err = smtp_send_configured(port, &oauth(GOOD), "hi")
        .await
        .unwrap_err();
    assert_eq!(code(&Error::from(err)), "E615");
    let accepted = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
    assert!(accepted.is_err(), "no connection was opened");
}

#[tokio::test]
async fn smtp_sends_with_xoauth2() {
    let (port, auths, delivered) = fake_smtp(Refusal::Challenge).await;
    smtp_send(port, &oauth(GOOD), "hi").await.unwrap();
    assert_eq!(
        auths.all(),
        vec!["user=me@example.com\x01auth=Bearer good-token\x01\x01"]
    );
    assert_eq!(delivered.all(), vec!["hi"]);
}

#[tokio::test]
async fn smtp_refused_token_is_e620() {
    for refusal in [Refusal::Challenge, Refusal::Direct] {
        let (port, _, delivered) = fake_smtp(refusal).await;
        let err = smtp_send(port, &oauth("stale-token"), "hi")
            .await
            .unwrap_err();
        assert_eq!(refused(err), "E620");
        assert!(delivered.all().is_empty());
    }
}

#[tokio::test]
async fn smtp_password_login_is_unchanged() {
    let (port, auths, delivered) = fake_smtp(Refusal::Direct).await;
    let cred = Credential::Password {
        username: "u".into(),
        password: "p".into(),
    };
    smtp_send_configured(port, &cred, "hi").await.unwrap();
    assert_eq!(auths.all(), vec!["\0u\0p"]);
    assert_eq!(delivered.all(), vec!["hi"]);
}

#[tokio::test]
async fn smtp_asks_for_a_fresh_token_once_and_sends_the_mail_once() {
    let (port, auths, delivered) = fake_smtp(Refusal::Challenge).await;
    let (fetch, left) = token_store(&["stale-token", GOOD]);
    login_with_refresh("acct", "E699", None, None, fetch, |cred| async move {
        smtp_send(port, &cred, "hi").await
    })
    .await
    .unwrap();
    assert!(left.lock().unwrap().is_empty(), "asked twice");
    let tokens: Vec<String> = auths
        .all()
        .iter()
        .map(|a| token_of(a).to_string())
        .collect();
    assert_eq!(tokens, vec!["stale-token", GOOD]);
    assert_eq!(delivered.all(), vec!["hi"]);
}

#[tokio::test]
async fn smtp_fails_with_e620_when_the_fresh_token_is_refused_too() {
    let (port, auths, delivered) = fake_smtp(Refusal::Direct).await;
    let (fetch, left) = token_store(&["stale-token", "also-stale", GOOD]);
    let err = login_with_refresh("acct", "E699", None, None, fetch, |cred| async move {
        smtp_send(port, &cred, "hi").await
    })
    .await
    .unwrap_err();
    assert_eq!(code(&err), "E620");
    assert_eq!(
        left.lock().unwrap().as_slice(),
        [GOOD],
        "asked exactly twice"
    );
    assert_eq!(auths.all().len(), 2);
    assert!(delivered.all().is_empty());
}

#[tokio::test]
async fn a_sent_mail_carries_the_message_id_the_caller_gets() {
    let sent_by = |from: &'static str| async move {
        let (port, _, _) = fake_smtp(Refusal::Direct).await;
        let cred = Credential::Password {
            username: "me".into(),
            password: "pass".into(),
        };
        email::provider::smtp::send(from, &smtp_cfg(port), &cred, &message("hi"), 5_000)
            .await
            .map_err(|_| "not sent")
            .unwrap()
    };
    let sent = sent_by("Me <me@example.com>").await;
    assert!(sent.reply.contains("queued"), "{}", sent.reply);
    let id = &sent.header_message_id;
    assert!(id.starts_with('<') && id.ends_with("@example.com>"), "{id}");
    assert_ne!(*id, sent_by("Me <me@example.com>").await.header_message_id);

    for (from, domain) in [
        ("Me <me@example.com>", "example.com"),
        ("me@b\u{fc}cher.example", "email.invalid"),
    ] {
        let built = email::provider::smtp::build_message(from, &message("hi")).unwrap();
        let id = built.headers().get_raw("Message-ID").unwrap();
        assert!(id.ends_with(&format!("@{domain}>")), "{id}");
        // As the caller gets it, not encoded.
        let text = String::from_utf8_lossy(&built.formatted()).into_owned();
        let line = format!("Message-ID: {id}\r\n");
        assert_eq!(text.matches(&line).count(), 1, "{text}");
    }
}
