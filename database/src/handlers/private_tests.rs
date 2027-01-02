//! The whole way of a password: two private forms, one server that writes
//! down what it is given, and an engine that keeps the configuration.
use std::io::{Read, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::{AddReq, CheckReq, FindResp, add, check, find, goes_to, with_typed};
use crate::config::{DatabaseConfig, WorkerConfig};
use crate::configuration::{apply_config, on_secret_changed};
use crate::handlers::connections::{self, SaveConnectionReq};
use crate::handlers::test_connection::{self, TestConnectionReq};
use crate::handlers::{AppState, query};
use crate::runtime::Runtime;
use crate::secrets::{Fetch, SecretCache, SecretError, SecretValue};

/// A PostgreSQL that asks for the password in clear, and never opens.
struct Server {
    port: u16,
    given: mpsc::Receiver<String>,
}

impl Server {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (told, given) = mpsc::channel();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let told = told.clone();
                std::thread::spawn(move || {
                    if let Some(password) = Self::asked(socket) {
                        let _ = told.send(password);
                    }
                });
            }
        });
        Self { port, given }
    }

    fn asked(mut socket: std::net::TcpStream) -> Option<String> {
        loop {
            let mut size = [0; 4];
            socket.read_exact(&mut size).ok()?;
            let mut body = vec![0; u32::from_be_bytes(size) as usize - 4];
            socket.read_exact(&mut body).ok()?;
            // It asks for TLS first, and there is none here.
            if body[..] != 80_877_103_u32.to_be_bytes() {
                break;
            }
            socket.write_all(b"N").ok()?;
        }
        // AuthenticationCleartextPassword.
        socket.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 3]).ok()?;
        let mut head = [0; 5];
        socket.read_exact(&mut head).ok()?;
        let size = u32::from_be_bytes(head[1..].try_into().unwrap()) as usize - 4;
        let mut password = vec![0; size];
        socket.read_exact(&mut password).ok()?;
        password.pop();
        String::from_utf8(password).ok()
    }

    /// The passwords it was given since the last time.
    fn given(&self) -> Vec<String> {
        let mut given = Vec::new();
        while let Ok(password) = self.given.recv_timeout(Duration::from_millis(400)) {
            given.push(password);
        }
        given.dedup();
        given
    }

    fn here(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

/// What a form was filled with, as `secrets::resolve` answers for it.
type Form = Arc<Mutex<Option<Value>>>;

fn filled(form: &Form, server: &str, password: &str) {
    *form.lock().unwrap() = Some(json!({ "value": password, "fields": { "server": server,
        "database": "shop", "user": "leo", "password": password } }));
}

fn state(form: &Form, engine: Option<Arc<iii_sdk::IIIClient>>) -> AppState {
    let form = form.clone();
    let fetch: Fetch = Arc::new(move |key| {
        let answer = form.lock().unwrap().clone();
        Box::pin(async move {
            assert_eq!(key, "secret://shop");
            answer
                .and_then(SecretValue::from_answer)
                .ok_or(SecretError::NotFound)
        })
    });
    AppState {
        pools: Default::default(),
        config: Arc::new(tokio::sync::RwLock::new(WorkerConfig::default())),
        handles: Arc::new(crate::handle::HandleRegistry::new()),
        transactions: crate::transaction::TxRegistry::new(),
        log: iii_helpers::observability::Logger::new(),
        row_changes: engine.map(|iii| Arc::new(crate::row_changes::RowChangeBus::new(iii, 2_000))),
        runtime: Arc::new(Runtime::new(Arc::new(SecretCache::new(fetch)))),
    }
}

fn connection(server: &str) -> Value {
    let (host, port) = server.split_once(':').unwrap_or((server, "5432"));
    json!({ "driver": "postgres", "host": host, "port": port.parse::<u16>().unwrap(), "user": "leo",
        "database": "shop", "password": "secret://shop", "tls": { "mode": "prefer" } })
}

fn config(databases: Value) -> WorkerConfig {
    WorkerConfig::from_json(&json!({ "databases": databases })).unwrap()
}

fn db(entry: &Value) -> DatabaseConfig {
    connections::parse_entry("shop", entry).unwrap()
}

async fn asks(state: &AppState) -> Result<query::QueryResp, String> {
    let request = json!({ "db": "shop", "sql": "select 1" });
    query::handle(state, serde_json::from_value(request).unwrap()).await
}

/// The second form says another server, so its password never reaches the
/// server of the first: the connection keeps the one it had.
#[tokio::test(flavor = "multi_thread")]
async fn a_password_goes_to_the_server_it_was_typed_for_and_to_no_other() {
    let server = Server::start();
    let form = Form::default();
    filled(&form, &server.here(), "the-first-password");
    let state = state(&form, None);
    let shop = config(json!({ "shop": connection(&server.here()) }));
    apply_config(&state, shop.clone(), None).await.unwrap();
    let _ = asks(&state).await;
    assert_eq!(server.given(), ["the-first-password"]);

    filled(&form, "db.acme.example", "the-second-password");
    on_secret_changed(&state, "secret://shop", None).await;
    let _ = asks(&state).await;
    // Again by the clock, and when the configuration is read again.
    apply_config(&state, shop.clone(), None).await.unwrap();
    let _ = asks(&state).await;
    assert_eq!(server.given(), ["the-first-password"]);
    assert!(state.runtime.error("shop").is_none(), "it still works");

    // Its entry changed, or the worker started again: what it had is gone,
    // and it says why it has none.
    let mut renamed = connection(&server.here());
    renamed["user"] = json!("ana");
    let changed = config(json!({ "shop": renamed }));
    apply_config(&state, changed, None).await.unwrap();
    let again = self::state(&form, None);
    apply_config(&again, shop.clone(), None).await.unwrap();
    for state in [&state, &again] {
        let why = state.runtime.error("shop").unwrap();
        assert!(why.elsewhere && why.message.contains("for another server"));
        assert!(!why.message.contains("db.acme") && !why.message.contains("password-"));
        let _ = asks(state).await;
    }
    // Nor does a test of a connection that is not there yet take it.
    let entry = connection(&server.here());
    let probe = TestConnectionReq {
        connection: Some(entry.clone()),
        ..TestConnectionReq::default()
    };
    let probed = test_connection::handle(&self::state(&form, None), probe).await;
    assert_eq!(
        probed.unwrap().stage,
        Some(crate::connector::Stage::Secrets)
    );
    assert_eq!(server.given(), Vec::<String>::new());

    // Typed for this server, the new one goes there.
    filled(&form, &server.here(), "the-third-password");
    on_secret_changed(&again, "secret://shop", None).await;
    let _ = asks(&again).await;
    assert_eq!(server.given(), ["the-third-password"]);
}

/// An engine that has the `configuration` worker and nothing else.
async fn engine(stored: Value) -> (Arc<iii_sdk::IIIClient>, Arc<Mutex<Value>>, Form) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let stored = Arc::new(Mutex::new(stored));
    let form = Form::default();
    let (kept, resolves) = (stored.clone(), form.clone());
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let hello =
            json!({ "type": "workerregistered", "worker_id": "w", "features": ["observe.v2"] });
        let _ = socket.send(Message::Text(hello.to_string().into())).await;
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(call) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            if call["type"] != "invokefunction" {
                continue;
            }
            let mut reply = json!({ "type": "invocationresult",
                "invocation_id": call["invocation_id"], "function_id": call["function_id"] });
            match call["function_id"].as_str().unwrap_or_default() {
                "configuration::get" => {
                    reply["result"] = json!({ "value": *kept.lock().unwrap() });
                }
                "configuration::set" => {
                    *kept.lock().unwrap() = call["data"]["value"].clone();
                    reply["result"] = json!({});
                }
                "secrets::resolve" => {
                    reply["result"] = resolves.lock().unwrap().clone().unwrap_or_default();
                }
                _ => {
                    reply["error"] = json!({ "code": "function_not_found", "message": "none" });
                }
            }
            let _ = socket.send(Message::Text(reply.to_string().into())).await;
        }
    });
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions::default(),
    ));
    (iii, stored, form)
}

/// Whoever calls: a queue that an agent can write to would call as itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_to_another_server_is_not_saved_with_the_password_of_a_form() {
    let server = Server::start();
    let first = json!({ "databases": { "primary": { "url": "sqlite::memory:" } } });
    let (iii, stored, form) = engine(first.clone()).await;
    filled(&form, "db.acme.example", "the-password");
    let state = state(&form, Some(iii));
    let save = |name: &str, server: &str| SaveConnectionReq {
        name: name.into(),
        previous_name: None,
        connection: connection(server),
        credentials: None,
    };
    let refused = connections::save(&state, save("theirs", &server.here()))
        .await
        .unwrap_err();
    assert!(refused.contains("for another server"), "{refused}");
    assert_eq!(*stored.lock().unwrap(), first, "nothing was written");
    // With no TLS, somebody on the way would read it.
    let mut open = save("theirs", "db.acme.example");
    open.connection["tls"] = json!({ "mode": "disable" });
    connections::save(&state, open).await.unwrap_err();
    assert_eq!(*stored.lock().unwrap(), first);
    assert_eq!(server.given(), Vec::<String>::new());

    // The form's own server is.
    filled(&form, &server.here(), "the-password");
    let added = AddReq {
        reference: "secret://shop".into(),
        name: "shop".into(),
    };
    add(&state, added).await.unwrap();
    let saved = stored.lock().unwrap()["databases"]["shop"].clone();
    assert_eq!(saved["password"], "secret://shop");
    assert_eq!(saved["port"], server.port);
    let _ = asks(&state).await;
    assert_eq!(server.given(), ["the-password"]);
}

/// Before anybody types, and once more with what they typed.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_in_use_has_the_server_of_its_connection() {
    let server = Server::start();
    let state = state(&Form::default(), None);
    *state.config.write().await = config(json!({ "shop": connection(&server.here()) }));
    let typed = |server: &str| -> Map<String, Value> {
        let typed = json!({ "server": server, "database": "shop", "user": "leo",
            "password": "the-password" });
        typed.as_object().unwrap().clone()
    };
    let tried = async |name: &str, to: &str| {
        let req = CheckReq {
            name: Some(name.into()),
            values: typed(to),
        };
        check(&state, req).await
    };
    let refused = tried("shop", "127.0.0.1:1").await;
    assert_eq!(refused.field.as_deref(), Some("server"));
    let message = refused.message.unwrap();
    assert_eq!(
        message,
        format!("shop already uses this name, at {}.", server.here())
    );
    assert_eq!(server.given(), Vec::<String>::new());
    // At its own server it is tried, and so is one nobody uses anywhere.
    for name in ["shop", "other"] {
        tried(name, &server.here()).await;
        assert_eq!(server.given(), ["the-password"], "{name}");
    }
}

#[test]
fn what_already_uses_a_name_is_said_with_its_server() {
    let of = |entries: Value| find(&config(entries), "shop");
    let at = |by: &str, server: &str| FindResp {
        by: Some(by.into()),
        fields: Map::from_iter([("server".to_owned(), json!(server))]),
        refused: None,
    };
    let with = |field: &str, value: Value| {
        let mut entry = connection("db.acme.example");
        entry["tls"] = json!({ "mode": "require" });
        entry[field] = value;
        entry
    };
    let plain = with("user", json!("leo"));
    let mut other = plain.clone();
    other["password"] = json!("secret://other");
    assert_eq!(of(json!({ "one": other })), FindResp::default());
    assert_eq!(
        of(json!({ "one": plain, "other": other })),
        at("one", "db.acme.example")
    );
    let port = with("port", json!(5433));
    assert_eq!(
        of(json!({ "one": port })),
        at("one", "db.acme.example:5433")
    );
    let mut mysql = with("driver", json!("mysql"));
    mysql["port"] = json!(3306);
    assert_eq!(
        of(json!({ "one": mysql })),
        at("one", "mysql://db.acme.example")
    );
    let v6 = with("host", json!("2001:db8::1"));
    assert_eq!(of(json!({ "one": v6 })), at("one", "[2001:db8::1]"));
    let strict = with("tls", json!({ "mode": "verify-full" }));
    assert_eq!(
        of(json!({ "two": plain, "one": strict })),
        at("one and two", "db.acme.example")
    );
    assert_eq!(
        of(json!({ "one": plain, "two": plain, "three": plain })),
        at("one and 2 more", "db.acme.example")
    );
    // What a form cannot say, it does not take the name of.
    let tunnel = with(
        "ssh",
        json!({ "host": "bastion.acme.example", "user": "leo", "password": "p" }),
    );
    let open = with("tls", json!({ "mode": "disable" }));
    let certificate = with(
        "tls",
        json!({ "mode": "verify-full", "ca_cert": "secret://shop" }),
    );
    for entries in [
        json!({ "one": tunnel }),
        json!({ "one": open }),
        json!({ "one": certificate }),
        json!({ "one": plain, "two": port }),
    ] {
        let found = of(entries.clone());
        assert!(found.refused.is_some(), "{entries}");
        assert_eq!((found.by, found.fields.len()), (None, 0));
    }
}

#[test]
fn a_password_goes_nowhere_but_to_the_forms_server() {
    let mut there = connection("db.acme.example");
    there["tls"] = json!({ "mode": "require" });
    for server in [
        "db.acme.example",
        " DB.acme.example:5432 ",
        "postgres://db.acme.example",
    ] {
        assert!(goes_to(server, &db(&there), "password"), "{server}");
    }
    for server in [
        "",
        "db.acme.example:5433",
        "mysql://db.acme.example:5432",
        "db.acme.example.evil.example",
        "evil.example",
        "db.acme.example/shop",
    ] {
        assert!(!goes_to(server, &db(&there), "password"), "{server}");
    }
    for field in ["tls.client_key", "tls.ca_cert", "ssh.password"] {
        assert!(!goes_to("db.acme.example", &db(&there), field), "{field}");
    }
    // On this machine nobody is on the way.
    let mut here = connection("localhost");
    here["tls"] = json!({ "mode": "disable" });
    assert!(goes_to("localhost", &db(&here), "password"));
    // A form's answer without its server says nothing of where it goes.
    let answer = json!({ "value": "the-password", "fields": { "key": "the-password" } });
    let value = SecretValue::from_answer(answer).unwrap();
    assert_eq!(value.typed_for(), Some(""));
    let plain = SecretValue::from_answer(json!({ "value": "the-password" })).unwrap();
    assert_eq!(plain.typed_for(), None);
}

/// The password given again changes the password, and not how the server's
/// certificate is checked.
#[test]
fn a_connection_asked_again_keeps_what_a_person_set_in_it() {
    let typed = json!({ "driver": "postgres", "host": "db.acme.example", "user": "ana",
        "database": "shop" });
    let mut stored = connection("db.acme.example");
    stored["tls"] = json!({ "mode": "verify-full", "client_cert": "/c.pem", "client_key": "KEY" });
    stored["display"] = json!({ "color": "blue" });
    let (same, saved) = with_typed(Some(stored.clone()), typed.clone(), "secret://shop");
    assert!(same);
    assert_eq!(saved["user"], "ana");
    assert_eq!(saved["display"], stored["display"]);
    assert_eq!(
        saved["tls"],
        json!({ "mode": "verify-full", "client_cert": "/c.pem", "client_key": "__redacted__" })
    );
    // One of the same name with another password is another connection.
    let (same, saved) = with_typed(Some(stored), typed.clone(), "secret://shop-2");
    assert!(!same && saved["tls"].is_null());
    let (same, _) = with_typed(None, typed, "secret://shop");
    assert!(!same);
}
