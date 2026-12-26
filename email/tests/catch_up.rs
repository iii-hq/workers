//! What arrives while the machine is off (D-83), against a small IMAP server
//! and a fake bus that keeps `state::*` and plays the control plane.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use email::config::{AccountConfig, ImapConfig, Provider, SmtpConfig, WorkerConfig};
use email::configuration::AppState;
use email::events::dispatcher::EngineDispatcher;
use iii_activity::channel::PairedBy;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// The mailbox: `folder -> [(uid, raw headers, text)]`. It outlives a worker.
#[derive(Default)]
struct Mailbox {
    folders: HashMap<String, Vec<(u32, String, String)>>,
    validity: u32,
}

type Mail = Arc<Mutex<Mailbox>>;

fn put(mail: &Mail, folder: &str, uid: u32, headers: &str, text: &str) {
    mail.lock()
        .unwrap()
        .folders
        .entry(folder.into())
        .or_default()
        .push((uid, headers.replace('\n', "\r\n"), text.into()));
}

fn from_bob(uid: u32) -> String {
    format!(
        "From: Bob <bob@bob.test>\nTo: ada@demo.test\nSubject: Mail {uid}\nMessage-ID: <m{uid}@bob.test>\n\n"
    )
}

/// Only what the worker asks of a server.
async fn imap(mail: Mail) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, mail.clone()));
        }
    });
    port
}

async fn serve(socket: tokio::net::TcpStream, mail: Mail) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read);
    let _ = write.write_all(b"* OK ready\r\n").await;
    let mut folder = String::new();
    loop {
        let mut line = String::new();
        if lines.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end().to_string();
        let (tag, command) = line.split_once(' ').unwrap_or((&line, ""));
        let upper = command.to_ascii_uppercase();
        let rows = |folder: &str| {
            let mail = mail.lock().unwrap();
            mail.folders.get(folder).cloned().unwrap_or_default()
        };
        let mut out: Vec<u8> = Vec::new();
        if upper.starts_with("CAPABILITY") {
            out.extend(b"* CAPABILITY IMAP4rev1 IDLE\r\n");
        } else if upper.starts_with("SELECT") {
            folder = command[7..].trim().trim_matches('"').to_string();
            let rows = rows(&folder);
            let next = rows.last().map_or(1, |row| row.0 + 1);
            let validity = mail.lock().unwrap().validity;
            out.extend(
                format!(
                    "* {} EXISTS\r\n* OK [UIDVALIDITY {validity}] ok\r\n* OK [UIDNEXT {next}] ok\r\n",
                    rows.len()
                )
                .bytes(),
            );
        } else if upper.starts_with("UID SEARCH") {
            let from: u32 = upper
                .rsplit(' ')
                .next()
                .and_then(|range| range.split(':').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(1);
            let uids: Vec<String> = rows(&folder)
                .iter()
                .filter(|row| row.0 >= from)
                .map(|row| row.0.to_string())
                .collect();
            out.extend(format!("* SEARCH {}\r\n", uids.join(" ")).bytes());
        } else if upper.starts_with("UID FETCH") {
            let uid: u32 = upper.split(' ').nth(2).unwrap().parse().unwrap();
            let rows = rows(&folder);
            if let Some(at) = rows.iter().position(|row| row.0 == uid) {
                let (_, headers, text) = &rows[at];
                out.extend(
                    format!(
                        "* {} FETCH (UID {uid} FLAGS () INTERNALDATE \"21-Dec-2026 12:00:00 +0000\" RFC822.HEADER {{{}}}\r\n{headers} BODY[TEXT]<0> {{{}}}\r\n{text})\r\n",
                        at + 1, headers.len(), text.len()
                    )
                    .bytes(),
                );
            }
        } else if upper.starts_with("IDLE") {
            let _ = write.write_all(b"+ idling\r\n").await;
            let known = rows(&folder).len();
            let mut one = [0u8; 1];
            let mut told = false;
            loop {
                tokio::select! {
                    read = lines.read(&mut one) => {
                        if read.unwrap_or(0) == 0 { return; }
                        if one[0] == b'\n' { break; }
                    }
                    _ = tokio::time::sleep(Duration::from_millis(20)), if !told => {
                        let now = rows(&folder).len();
                        if now != known {
                            told = true;
                            let _ = write.write_all(format!("* {now} EXISTS\r\n").as_bytes()).await;
                        }
                    }
                }
            }
        }
        out.extend(format!("{tag} OK done\r\n").bytes());
        if write.write_all(&out).await.is_err() || upper.starts_with("LOGOUT") {
            return;
        }
    }
}

/// The bus: what it keeps outlives a worker, like the engine's state.
#[derive(Default)]
struct Bus {
    kv: HashMap<String, Value>,
    calls: Vec<(String, Value)>,
    /// Functions (or whole workers) that are not up.
    missing: Vec<&'static str>,
    observed: Vec<Value>,
}

struct Worker {
    state: AppState,
    _engine: fake_engine::FakeEngine,
}

/// The worker as `main` starts it: the watchers, the channel and the report.
async fn start(bus: &Arc<Mutex<Bus>>, port: u16, sent: Option<&str>) -> Worker {
    let shared = bus.clone();
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return vec![];
        }
        let function = message["function_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let data = message["data"].clone();
        let mut bus = shared.lock().unwrap();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let up = !bus.missing.iter().any(|name| function.starts_with(name));
        bus.calls.push((function.clone(), data.clone()));
        let answer = match function.as_str() {
            _ if !up => None,
            "state::get" => Some(bus.kv.get(&key).cloned().unwrap_or(Value::Null)),
            "state::set" => {
                bus.kv.insert(key, data["value"].clone());
                Some(Value::Null)
            }
            "control-plane::channels::pair" => {
                Some(json!({ "paired": true, "machine_name": "Work laptop" }))
            }
            "control-plane::channels::reply" => Some(json!({ "result": "applied" })),
            "control-plane::messages::received" => {
                Some(json!({ "accepted": true, "thread_id": "t" }))
            }
            "email::on-new-mail" => {
                bus.observed.push(data);
                Some(Value::Null)
            }
            _ => None,
        };
        let mut reply = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function });
        match answer {
            Some(value) => reply["result"] = value,
            None => reply["error"] = json!({ "code": "function_not_found", "message": function }),
        }
        vec![reply]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let mut cfg = WorkerConfig::default();
    cfg.accounts.insert(
        "ada".into(),
        AccountConfig {
            provider: Provider::Imap,
            from: "Ada <ada@demo.test>".into(),
            smtp: Some(SmtpConfig {
                host: "127.0.0.1".into(),
                port: 1,
                starttls: true,
                username: Some("ada".into()),
                password: Some("p".into()),
            }),
            imap: Some(ImapConfig {
                host: "127.0.0.1".into(),
                port,
                tls: false,
                folders: vec!["INBOX".into()],
                sent_folder: sent.map(str::to_string),
                username: Some("ada".into()),
                password: Some("p".into()),
            }),
        },
    );
    let dispatcher = Arc::new(EngineDispatcher::new(iii.clone()));
    let state = AppState::new(cfg, dispatcher.clone());
    let attention = email::attention::register(&iii, &state.cell);
    dispatcher.attach(attention.clone());
    dispatcher.attach_inbound(email::inbound::register(&iii, &state.cell));
    state.start_idle().await;
    tokio::spawn(async move {
        while !attention.announce(PairedBy::Config).await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    Worker {
        state,
        _engine: engine,
    }
}

impl Worker {
    async fn stop(self) {
        self.state.stop_idle().await;
    }
}

fn reported(bus: &Arc<Mutex<Bus>>) -> Vec<String> {
    let bus = bus.lock().unwrap();
    bus.calls
        .iter()
        .filter(|(function, _)| function == "control-plane::messages::received")
        .map(|(_, data)| data["message_ref"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// Waits for `check`, at most 15 s.
async fn until(what: &str, check: impl Fn() -> bool) {
    for _ in 0..300 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} did not happen in time");
}

fn missing(bus: &Arc<Mutex<Bus>>, names: &[&'static str]) {
    bus.lock().unwrap().missing = names.to_vec();
}

fn clear(bus: &Arc<Mutex<Bus>>) {
    bus.lock().unwrap().calls.clear();
}

fn marked(bus: &Arc<Mutex<Bus>>) -> bool {
    let bus = bus.lock().unwrap();
    bus.kv.keys().any(|key| key.starts_with("inbound:read:"))
}

/// A worker that was linked and read everything, then was turned off.
async fn after_a_first_run(bus: &Arc<Mutex<Bus>>, mail: &Mail, port: u16, sent: Option<&str>) {
    let worker = start(bus, port, sent).await;
    // One mail while it is on: the way it works today.
    tokio::time::sleep(Duration::from_millis(800)).await;
    put(mail, "INBOX", 2, &from_bob(2), "while on");
    until("the report of a mail", || reported(bus) == ["m2@bob.test"]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    worker.stop().await;
    clear(bus);
}

fn world() -> (Arc<Mutex<Bus>>, Mail) {
    let mail: Mail = Arc::default();
    mail.lock().unwrap().validity = 7;
    put(&mail, "INBOX", 1, &from_bob(1), "from before iii");
    (Arc::default(), mail)
}

#[tokio::test(flavor = "multi_thread")]
async fn what_arrived_while_the_machine_was_off_is_reported_once_when_it_is_back() {
    let (bus, mail) = world();
    let port = imap(mail.clone()).await;
    after_a_first_run(&bus, &mail, port, None).await;

    put(&mail, "INBOX", 3, &from_bob(3), "while off");
    put(&mail, "INBOX", 4, &from_bob(4), "while off too");
    let worker = start(&bus, port, None).await;
    until("the report of what came", || {
        reported(&bus) == ["m3@bob.test", "m4@bob.test"]
    })
    .await;
    // The events of new mail stay what they were: only what arrives while on.
    assert!(bus.lock().unwrap().observed.is_empty());
    worker.stop().await;

    // Nothing goes twice.
    clear(&bus);
    let worker = start(&bus, port, None).await;
    put(&mail, "INBOX", 5, &from_bob(5), "on again");
    until("the next mail", || !reported(&bus).is_empty()).await;
    assert_eq!(reported(&bus), ["m5@bob.test"]);
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mail_waits_for_the_control_plane_and_for_the_state() {
    let (bus, mail) = world();
    let port = imap(mail.clone()).await;
    after_a_first_run(&bus, &mail, port, None).await;

    put(&mail, "INBOX", 3, &from_bob(3), "while off");
    missing(&bus, &["control-plane::", "state::"]);
    let worker = start(&bus, port, None).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    missing(&bus, &["control-plane::"]);
    until("a report nobody took", || !reported(&bus).is_empty()).await;
    clear(&bus);
    missing(&bus, &[]);
    until("the report", || !reported(&bus).is_empty()).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(reported(&bus), ["m3@bob.test"]);
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_mailed_from_elsewhere_while_off_closes_the_mail_it_answers() {
    let (bus, mail) = world();
    let port = imap(mail.clone()).await;
    after_a_first_run(&bus, &mail, port, Some("Sent")).await;

    // Both arrived while off: the answer is only known after what it answers.
    put(&mail, "INBOX", 3, &from_bob(3), "are you there?");
    put(
        &mail,
        "Sent",
        1,
        "From: Ada <ada@demo.test>\nTo: bob@bob.test\nSubject: Re\nMessage-ID: <a1@demo.test>\nIn-Reply-To: <m3@bob.test>\nReferences: <m3@bob.test>\n\n",
        "yes",
    );
    let worker = start(&bus, port, Some("Sent")).await;
    until("both reports", || reported(&bus).len() >= 2).await;
    assert_eq!(reported(&bus), ["m3@bob.test", "a1@demo.test"]);
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_control_plane_nothing_is_kept_or_reported() {
    let (bus, mail) = world();
    let port = imap(mail.clone()).await;
    missing(&bus, &["control-plane::"]);
    let worker = start(&bus, port, None).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    put(&mail, "INBOX", 2, &from_bob(2), "hello");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!marked(&bus));
    worker.stop().await;

    // The control plane is installed later: the mail of before is not news.
    clear(&bus);
    missing(&bus, &[]);
    let worker = start(&bus, port, None).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(reported(&bus).is_empty());
    worker.stop().await;
}
