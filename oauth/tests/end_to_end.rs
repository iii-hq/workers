//! A whole sign-in through the real `secrets` and `http` on an engine, with this worker as the program it is. Only the
//! provider is made up. `support/live.rs` says what it needs.
mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction};
use oauth::api::ids;
use oauth::error::codes;
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde_json::{Value, json};
use support::live::{Live, call};
use support::{APP_SECRET, MARK, StandIn, settings};
use url::Url;

fn refused(result: Result<Value, Error>) -> String {
    match result {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused: {other:?}"),
    }
}

/// Every trace of the engine as text, once this function's call is among them.
async fn traces(iii: &IIIClient, function: &str) -> String {
    // The programs send theirs every few seconds.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let more = json!({ "limit": 500, "include_internal": true });
    let list = call(iii, "engine::traces::list", more).await.unwrap();
    let mut text = list.to_string();
    let ids: std::collections::BTreeSet<String> = text
        .split("\"trace_id\":\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect();
    for id in ids {
        let spans = call(iii, "engine::traces::spans", json!({ "trace_id": id })).await;
        text.push_str(&spans.unwrap().to_string());
    }
    assert!(text.contains(function), "{function} left no trace");
    text
}

/// Every file under `directory`, one after the other.
fn files(directory: &Path, all: &mut Vec<u8>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, all);
        } else if path.is_file() {
            all.extend(std::fs::read(&path).unwrap());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_person_signs_in_once_and_the_reader_gets_tokens() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let provider = StandIn::start().await;
    live.write("http.yaml", "host: 127.0.0.1\nport: 0\n");
    live.worker("secrets", &[]);
    live.worker("http", &["--config", "http.yaml"]);
    let own_log = live.project().join("oauth.log");
    live.run_with(env!("CARGO_BIN_EXE_oauth").as_ref(), &[], &own_log);
    let person = live.client("iii-cli:call");
    let email = live.client("email");
    live.until(&person, "secrets::list", |_| true).await;
    let is_listening = |status: &Value| status["port"].as_u64().is_some_and(|port| port > 0);
    live.until(&person, "http::status", is_listening).await;
    live.until(&person, ids::LIST, |_| true).await;

    // The app's secret and the settings, as a person puts them in.
    let manager = live.home().join(".config/iii/secrets/manager.token");
    let secret = json!({
        "name": "APP", "value": APP_SECRET, "consumers": ["oauth"],
        "manager_token": std::fs::read_to_string(manager).unwrap().trim(),
    });
    call(&person, "secrets::set", secret).await.unwrap();
    let entry = json!({ "id": "oauth", "value": settings(&provider.uri()) });
    call(&person, "configuration::set", entry).await.unwrap();
    let has_settings = |list: &Value| list["tokens"].as_array().is_some_and(|all| all.len() == 2);
    live.until(&person, ids::LIST, has_settings).await;
    let mail = json!({ "provider": "mail" });
    let early = call(&email, ids::GET_TOKEN, mail.clone()).await;
    assert_eq!(refused(early), codes::NEEDS_SIGN_IN);

    // The sign-in, in a browser: to the provider, and back with the cookie.
    let which = json!({ "token": "mail" });
    let by_worker = call(&email, ids::START, which.clone()).await;
    assert_eq!(refused(by_worker), codes::PERSON_ONLY);
    let begun = call(&person, ids::START, which.clone()).await.unwrap();
    let browser = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let since = Instant::now();
    let to_provider = loop {
        // `http` may not have the route yet.
        let page = browser.get(begun["url"].as_str().unwrap()).send().await;
        let page = page.unwrap();
        if page.status() != 404 {
            break page;
        }
        live.wait_on(since, "the sign-in's page has a route").await;
    };
    assert_eq!(to_provider.status(), 303);
    let cookie = to_provider.headers()[SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    let address = Url::parse(to_provider.headers()[LOCATION].to_str().unwrap()).unwrap();
    let mut back = Url::parse(&support::part(&address, "redirect_uri")).unwrap();
    back.query_pairs_mut()
        .append_pair("state", &support::part(&address, "state"))
        .append_pair("code", "code");
    let page = browser
        .get(back)
        .header(COOKIE, cookie.split(';').next().unwrap())
        .send()
        .await
        .unwrap();
    let page = page.text().await.unwrap();
    assert!(page.contains("Signed in"), "{page}");

    // Its reader gets the token, and nobody else does.
    let token = call(&email, ids::GET_TOKEN, mail.clone()).await.unwrap();
    assert_eq!(token["access_token"], format!("access-{MARK}-1"));
    let other = live.client("other");
    let to_other = call(&other, ids::GET_TOKEN, mail.clone()).await;
    assert_eq!(refused(to_other), codes::TOKEN_FORBIDDEN);
    let for_a_chat = CallRequest::new(ids::GET_TOKEN, mail.clone())
        .metadata(json!({ "__harness_session": "a-chat" }));
    assert_eq!(
        refused(email.call(for_a_chat).await),
        codes::TOKEN_FORBIDDEN
    );

    // A reader as they are: it asks in a function of its own, whose payloads its side records.
    let asking = email.clone();
    email.register_function(
        "email::check",
        RegisterFunction::new_async(move |question: Value| {
            let asking = asking.clone();
            async move {
                let token = call(&asking, ids::GET_TOKEN, json!({ "provider": "mail" })).await?;
                let has_token = token["access_token"].is_string();
                Ok::<Value, Error>(json!({ "has_token": has_token, "question": question }))
            }
        }),
    );
    let question = json!({ "note": "recorded-by-the-reader" });
    let since = Instant::now();
    let checked = loop {
        // The engine may not have the function yet.
        match call(&person, "email::check", question.clone()).await {
            Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("function_not_found") => {
                live.wait_on(since, "email::check is there").await;
            }
            answer => break answer.unwrap(),
        }
    };
    assert_eq!(checked["has_token"], true);

    // No value is in a trace, in what the programs wrote, or readable in a file.
    let traces = traces(&person, ids::GET_TOKEN).await;
    let shows_payloads = traces.contains("recorded-by-the-reader");
    assert!(shows_payloads, "the reader's side records no payloads here");
    let mut kept = traces.into_bytes();
    kept.extend(std::fs::read(live.log()).unwrap());
    files(&live.project(), &mut kept);
    files(&live.home(), &mut kept);
    let kept = String::from_utf8_lossy(&kept);
    let verifier = &provider.asked()[0]["code_verifier"];
    for value in [MARK, verifier.as_str()] {
        assert!(!kept.contains(value), "a value was kept in the open");
    }

    // Removing it ends it at the provider too.
    call(&person, ids::REMOVE, which).await.unwrap();
    assert_eq!(provider.revoked().len(), 1);
    let gone = call(&email, ids::GET_TOKEN, mail).await;
    assert_eq!(refused(gone), codes::NEEDS_SIGN_IN);

    // Somebody edits the settings by hand and types a key into the wrong line. `oauth` keeps the old ones, and doesn't
    // repeat it.
    let file = settings_file(&live.project());
    let text = std::fs::read_to_string(&file).unwrap();
    let line = text.lines().find(|line| line.contains("client_id: app"));
    let line = line.expect("a provider's client_id");
    let indent = &line[..line.len() - line.trim_start().len()];
    let typed = format!("{indent}grant: {TYPED}\n{line}");
    std::fs::write(&file, text.replacen(line, &typed, 1)).unwrap();
    let since = Instant::now();
    let said = loop {
        let said = std::fs::read_to_string(&own_log).unwrap();
        if said.contains("keeping the settings in use") {
            break said;
        }
        live.wait_on(since, "oauth refuses the edited settings")
            .await;
    };
    assert!(!said.contains(TYPED), "{said}");
}

const TYPED: &str = "typed-into-the-wrong-line";

/// Where the engine keeps the settings of `oauth`.
fn settings_file(directory: &Path) -> std::path::PathBuf {
    let config = directory.join("config");
    let mut files = std::fs::read_dir(&config)
        .unwrap()
        .map(|file| file.unwrap().path());
    let own = files.find(|path| path.file_stem().is_some_and(|name| name == "oauth"));
    own.expect("the engine keeps the settings in a file")
}
