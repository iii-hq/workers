//! Copying sign-ins over a real engine: who is refused, that a package arrives
//! in the profile and nowhere else, and that neither the code nor a cookie is in
//! what the engine recorded. A test binary of its own with one test: the SDK's
//! telemetry goes to the first engine a process meets.
//!
//! Returns early without an `iii` engine, as the other engine tests do
//! (`support/required.rs`); without a Chromium it fails. Every sign-in in here
//! is made up.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use browser::events::Emitter;
use browser::session::Sessions;
use browser::sign_ins::View;
use browser::{events, functions};
use iii_browser_sign_ins::{Code, Cookie, SameSite, Sealed, Secret, SiteCookies, seal};
use iii_sdk::{
    CallRequest, CallRequestWithMetadata, IIIClient, InitOptions, InputStream, register_worker,
};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_world::{Scratch, serve_site};

/// The name the console gives its page.
const PAGE: &str = "browser:0a1b2c3d";
/// One the program could have.
const PROGRAM: &str = "copy-sign-ins:0a1b2c3d";
const FOR_PAGES: [&str; 4] = ["offer", "status", "load", "cancel"];
const FOR_PROGRAMS: [&str; 2] = ["knows", "receive"];

struct Engine {
    process: Child,
    url: String,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// An engine of this test's own that keeps every trace.
async fn engine(dir: &Path) -> Option<Engine> {
    let iii = required::required(which::which("iii").ok(), "`iii` on PATH")?;
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|free| free.local_addr())
        .expect("a free port")
        .port();
    let config = dir.join("engine.yaml");
    std::fs::write(
        &config,
        format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        ),
    )
    .expect("write the engine's config");
    let process = Command::new(iii)
        .args(["--config", config.to_str()?, "--no-update-check"])
        .current_dir(dir)
        .envs([
            ("OTEL_ENABLED", "true"),
            ("OTEL_EXPORTER_TYPE", "memory"),
            ("OTEL_TRACES_SAMPLER_ARG", "1.0"),
            // More than there can be: it forgets the oldest first.
            ("OTEL_MEMORY_MAX_SPANS", "100000"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the engine");
    sleep(Duration::from_millis(1_000)).await;
    Some(Engine {
        process,
        url: format!("ws://127.0.0.1:{port}"),
    })
}

/// A client under a name of its own.
fn connect(url: &str, name: &str) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: name.to_string(),
                ..iii_sdk::runtime::WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    )
}

async fn call(
    from: &IIIClient,
    request: impl Into<CallRequestWithMetadata>,
) -> Result<Value, String> {
    timeout(Duration::from_secs(60), from.call(request))
        .await
        .expect("an answer in time")
        .map_err(|e| e.to_string())
}

async fn ask(from: &IIIClient, function: &str, payload: Value) -> Result<Value, String> {
    let id = format!("browser::sign-ins::{function}");
    call(from, CallRequest::new(id, payload)).await
}

/// A payload each function reads, so that a refusal is about the caller.
fn payload(function: &str) -> Value {
    match function {
        "offer" => json!({ "profile": "Private", "address": "https://iii.example.com" }),
        "knows" => json!({ "id": URL_SAFE_NO_PAD.encode([0u8; 16]) }),
        "receive" => json!({ "package": InputStream::from_bytes(vec![1u8; 80]) }),
        _ => json!({ "ticket": "made-up" }),
    }
}

fn cookie(name: &str, value: &str) -> Cookie {
    Cookie {
        host: "127.0.0.1".to_string(),
        host_only: true,
        name: Secret::new(name.to_string()),
        value: Secret::new(value.to_string()),
        path: "/".to_string(),
        secure: false,
        http_only: true,
        expires: Some(4_102_444_800),
        same_site: SameSite::Lax,
    }
}

/// What the program makes of a pasted code.
fn sealed(code: &str, cookies: Vec<Cookie>) -> (Code, Sealed) {
    let code = Code::parse(code).expect("a whole code");
    let mut sites = [SiteCookies {
        site: "127.0.0.1".to_string(),
        cookies,
        left_out: BTreeMap::new(),
        other_hosts: Default::default(),
    }];
    let sealed = seal(&code, &mut sites).expect("sealed");
    (code, sealed)
}

/// One copying up to the moment before "Load". Its ticket and last status.
async fn copy(page: &IIIClient, program: &IIIClient, cookies: Vec<Cookie>) -> (String, Value) {
    let offer = ask(page, "offer", payload("offer")).await.expect("a code");
    let ticket = offer["ticket"].as_str().expect("a ticket").to_string();
    let code = offer["secret_code"].as_str().expect("a code");
    let (code, sealed) = sealed(code, cookies);
    let id = json!({ "id": URL_SAFE_NO_PAD.encode(code.id()) });
    let known = ask(program, "knows", id.clone()).await;
    assert_eq!(known, Ok(json!({ "answer": "yes" })));
    let status = ask(page, "status", json!({ "ticket": ticket }))
        .await
        .unwrap();
    assert_eq!(status["step"], "waiting", "{status}");

    let package = json!({ "package": InputStream::from_bytes(sealed.package) });
    let taken = ask(program, "receive", package).await;
    assert_eq!(taken, Ok(json!({ "answer": "yes" })));
    let again = ask(program, "knows", id).await;
    assert_eq!(again, Ok(json!({ "answer": "code_over" })));

    let status = timeout(Duration::from_secs(60), async {
        loop {
            // The page the profile is looked at with is nobody's tab.
            let tabs = CallRequest::new("browser::sessions::list", json!({}));
            let tabs = call(page, tabs).await.expect("the tabs");
            assert_eq!(tabs["sessions"], json!([]), "{tabs}");
            let status = ask(page, "status", json!({ "ticket": ticket }))
                .await
                .unwrap();
            if status["replaces_known"].is_boolean() {
                return status;
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the profile was looked at");
    assert_eq!(status["step"], "arrived", "{status}");
    assert_eq!(status["words"], sealed.words.to_string());
    assert_eq!(status["replaces_known"], true, "{status}");
    (ticket, status)
}

/// Everything the engine recorded, once it has recorded the cancelling.
async fn traces(probe: &IIIClient) -> String {
    fn ids(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(fields) => {
                if let Some(id) = fields.get("trace_id").and_then(Value::as_str) {
                    found.push(id.to_string());
                }
                fields.values().for_each(|value| ids(value, found));
            }
            Value::Array(all) => all.iter().for_each(|value| ids(value, found)),
            _ => {}
        }
    }
    // More than there can be: without a limit it is the first hundred.
    let read = || async {
        let all = json!({ "limit": 10_000 });
        let list = call(probe, CallRequest::new("engine::traces::list", all))
            .await
            .expect("the list of traces");
        let mut found = Vec::new();
        ids(&list, &mut found);
        found.sort();
        found.dedup();
        let mut text = list.to_string();
        for id in found {
            let spans = CallRequest::new(
                "engine::traces::spans",
                json!({ "trace_id": id, "limit": 10_000 }),
            );
            text.push_str(
                &call(probe, spans)
                    .await
                    .expect("a trace's spans")
                    .to_string(),
            );
        }
        text
    };
    timeout(Duration::from_secs(30), async {
        loop {
            // What the last of the calls answered: the ones before it are there
            // too, with what they were called with and answered.
            if read()
                .await
                .replace('\\', "")
                .contains(r#""cancelled":true"#)
            {
                sleep(Duration::from_millis(500)).await;
                return read().await;
            }
            sleep(Duration::from_millis(250)).await;
        }
    })
    .await
    .expect("the engine recorded the calls")
}

/// A wrong address makes no profile, and one that got nothing doesn't stay.
async fn a_profile_made_for_a_code_goes_with_it(page: &IIIClient) {
    let names = async || {
        let list = CallRequest::new("browser::profiles::list", json!({}));
        let list = call(page, list).await.expect("the profiles");
        let of = |profile: &Value| (profile["name"].clone(), profile["agents"].clone());
        let list = list["profiles"].as_array().expect("a list");
        list.iter().map(of).collect::<Vec<_>>()
    };
    let before = names().await;
    let new = |address: &str| json!({ "profile": "Made", "new_profile": true, "address": address });
    let refused = ask(page, "offer", new("http://iii.example.com")).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(names().await, before);

    let offer = ask(page, "offer", new("https://iii.example.com")).await;
    let offer = offer.expect("a code");
    assert!(names().await.contains(&(json!("Made"), json!(false))));
    let ticket = json!({ "ticket": offer["ticket"] });
    let cancelled = ask(page, "cancel", ticket).await;
    assert_eq!(cancelled, Ok(json!({ "cancelled": true })));
    assert_eq!(names().await, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sign_ins_arrive_in_the_profile_and_nowhere_else() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let Some(engine) = engine(&scratch.0).await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let worker = Arc::new(connect(&engine.url, "browser"));
    events::register_event_functions(&worker);
    let emitter = Arc::new(Emitter::for_iii(worker.clone()));
    let config = scratch.config().into_shared();
    let sessions = Sessions::new(config.clone(), emitter, worker.clone());
    functions::register_all(&worker, &sessions);
    let page = connect(&engine.url, PAGE);
    let program = connect(&engine.url, PROGRAM);

    timeout(Duration::from_secs(30), async {
        let made = json!({ "name": "Private", "agents": false });
        while call(
            &page,
            CallRequest::new("browser::profiles::create", made.clone()),
        )
        .await
        .is_err()
        {
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("the worker registered nothing");

    // Who is refused.
    for name in ["code-runner", "queue", "mcp-server", "harness", "mesh-1"] {
        let relay = connect(&engine.url, name);
        for function in FOR_PAGES.iter().chain(&FOR_PROGRAMS) {
            let refused = ask(&relay, function, payload(function)).await;
            assert!(refused.is_err(), "{name} may call {function}: {refused:?}");
        }
        let open = json!({ "profile": "Private", "agents": true });
        let opened = call(
            &relay,
            CallRequest::new("browser::profiles::set-agents", open),
        )
        .await;
        assert!(
            opened.is_err(),
            "what is for people is refused to {name} too"
        );
        relay.shutdown_async().await;
    }
    for function in FOR_PAGES {
        let refused = ask(&program, function, payload(function)).await;
        assert!(refused.is_err(), "a program may call {function}");
    }
    for function in FOR_PROGRAMS {
        let refused = ask(&page, function, payload(function)).await;
        assert!(refused.is_err(), "a page may call {function}");
    }
    for name in ["copy-sign-ins", "copy-sign-ins:0a1b2c3d4", "laptop:4711"] {
        let other = connect(&engine.url, name);
        for function in FOR_PAGES.iter().chain(&FOR_PROGRAMS) {
            let refused = ask(&other, function, payload(function)).await;
            assert!(refused.is_err(), "{name} may call {function}: {refused:?}");
        }
        other.shutdown_async().await;
    }
    for function in FOR_PAGES.iter().chain(&FOR_PROGRAMS) {
        let stamp = json!({ "__harness_session": "s-1" });
        let id = format!("browser::sign-ins::{function}");
        let request = CallRequest::new(id, payload(function)).metadata(stamp);
        let from = if FOR_PAGES.contains(function) {
            &page
        } else {
            &program
        };
        assert!(
            call(from, request).await.is_err(),
            "an agent may call {function}"
        );
    }
    // Agents may use the default profile.
    let default = json!({ "profile": "default", "address": "https://iii.example.com" });
    let refused = ask(&page, "offer", default).await.unwrap_err();
    assert!(refused.contains("agents may use"), "{refused}");

    a_profile_made_for_a_code_goes_with_it(&page).await;
    // Another site, signed in to before.
    let start = json!({ "url": serve_site(), "profile": "Private" });
    let start = CallRequest::new("browser::sessions::start", start);
    let tab = call(&page, start).await.expect("a tab")["session_id"].clone();
    let other = json!({ "session_id": tab, "cookies": [{
        "name": "other", "value": "made-up-other", "domain": "other.test",
        "path": "/", "expires": 4_102_444_800u64
    }] });
    let set = call(&page, CallRequest::new("browser::cookies::set", other)).await;
    assert_eq!(set.expect("set")["count"], 1);
    let stop = CallRequest::new("browser::sessions::stop", json!({ "session_id": tab }));
    call(&page, stop).await.expect("the tab closes");

    // A first sign-in, and another that replaces it.
    let first = vec![
        cookie("who", "made-up-first"),
        cookie("made-up-old", "made-up-1"),
    ];
    let (ticket, status) = copy(&page, &program, first).await;
    assert_eq!(status["sites"][0]["cookies"], 2, "{status}");
    assert_eq!(status["sites"][0]["replaces"], 0, "{status}");
    let loaded = ask(&page, "load", json!({ "ticket": ticket }))
        .await
        .unwrap();
    assert_eq!(loaded["profile"], "Private");
    assert_eq!(loaded["sites"][0]["loaded"], 2, "{loaded}");
    let again = ask(&page, "load", json!({ "ticket": ticket })).await;
    assert!(again.is_err(), "loaded twice");

    let (ticket, status) = copy(&page, &program, vec![cookie("who", "made-up-second")]).await;
    assert_eq!(status["sites"][0]["replaces"], 2, "{status}");
    let loaded = ask(&page, "load", json!({ "ticket": ticket }))
        .await
        .unwrap();
    assert_eq!(loaded["sites"][0]["loaded"], 1, "{loaded}");

    // One that is cancelled is gone.
    let (ticket, _) = copy(&page, &program, vec![cookie("who", "made-up-third")]).await;
    let cancelled = ask(&page, "cancel", json!({ "ticket": ticket })).await;
    assert_eq!(cancelled, Ok(json!({ "cancelled": true })));
    let gone = ask(&page, "status", json!({ "ticket": ticket }))
        .await
        .unwrap();
    assert_eq!(gone["ended"], "cancelled", "{gone}");

    // Before a page shows any of it.
    let recorded = traces(&page).await;
    assert!(recorded.contains("browser::sign-ins::offer"));
    // The code's own place is recorded, once for each code: so the traces have
    // the answers in them, and what is missing below is missing because of that.
    let places = recorded
        .replace('\\', "")
        .matches(r#""secret_code":"[REDACTED]""#)
        .count();
    assert!(places >= 3, "{places} codes are recorded");
    for secret in [
        "made-up-first",
        "made-up-second",
        "made-up-third",
        "made-up-old",
        "iii-sign-ins-1.",
    ] {
        assert!(!recorded.contains(secret), "{secret} is in a trace");
    }

    // The profile is signed in as the second, and has nothing of the first.
    let start = json!({ "url": serve_site(), "profile": "Private" });
    let opened = call(&page, CallRequest::new("browser::sessions::start", start))
        .await
        .expect("a tab in the profile");
    let list = json!({ "session_id": opened["session_id"] });
    let list = call(&page, CallRequest::new("browser::cookies::list", list))
        .await
        .expect("its cookies");
    let cookies = list["cookies"].as_array().expect("a list");
    assert_eq!(cookies.len(), 1, "{list}");
    assert_eq!(cookies[0]["value"], "made-up-second", "{list}");
    let list = json!({ "session_id": opened["session_id"], "urls": ["http://other.test/"] });
    let list = call(&page, CallRequest::new("browser::cookies::list", list))
        .await
        .expect("the other site's cookies");
    assert_eq!(list["cookies"][0]["value"], "made-up-other", "{list}");

    // Switched off, a code that was made before is over.
    let offer = ask(&page, "offer", payload("offer")).await.expect("a code");
    let code = offer["secret_code"].as_str().expect("a code");
    let (code, sealed) = sealed(code, vec![cookie("who", "made-up-fourth")]);
    let mut off = (**config.load()).clone();
    off.allow_cookie_import = false;
    let on = config.swap(Arc::new(off));
    let over = Ok(json!({ "answer": "code_over" }));
    let id = json!({ "id": URL_SAFE_NO_PAD.encode(code.id()) });
    assert_eq!(ask(&program, "knows", id.clone()).await, over);
    let package = json!({ "package": InputStream::from_bytes(sealed.package) });
    assert_eq!(ask(&program, "receive", package).await, over);
    config.store(on);
    let yes = Ok(json!({ "answer": "yes" }));
    assert_eq!(ask(&program, "knows", id).await, yes);

    // The end of the worker wipes what waits.
    let ticket = offer["ticket"].as_str().expect("a ticket");
    let view = || sessions.sign_ins.view(ticket, Instant::now());
    assert!(matches!(view(), Some(View::Waiting { .. })));

    sessions.stop_all().await;
    assert_eq!(view(), None);
    program.shutdown_async().await;
    page.shutdown_async().await;
    worker.shutdown_async().await;
}
