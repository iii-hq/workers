//! Logging in with an OAuth access token (`XOAUTH2`) and with a password,
//! against small fake IMAP and SMTP servers on loopback that speak the
//! exchange the way Gmail documents it: a refused token draws an error
//! continuation (`+` / `334`) that the client answers with an empty line,
//! then `NO` / `535`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use email::config::SmtpConfig;
use email::handlers::send::SendReq;
use email::provider::credential::Credential;
use email::provider::imap::connection;
use iii_sdk::errors::Error;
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
            if token_of(&decoded) == GOOD {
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

async fn imap_login(cred: &Credential, seen: &Seen) -> Result<(), Error> {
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
    assert_eq!(code(&err), "E616");
    assert_eq!(seen.all()[1], "after challenge: \"\"");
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

async fn smtp_send(port: u16, cred: &Credential, subject: &str) -> Result<String, Error> {
    email::provider::smtp::send(
        "Me <me@example.com>",
        &smtp_cfg(port),
        cred,
        message(subject),
        5_000,
    )
    .await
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
        assert_eq!(code(&err), "E620");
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
    smtp_send(port, &cred, "hi").await.unwrap();
    assert_eq!(auths.all(), vec!["\0u\0p"]);
    assert_eq!(delivered.all(), vec!["hi"]);
}
