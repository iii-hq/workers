//! A whole sign-in through the real `secrets` and `http` on an engine, with this worker as the program it is. Only the
//! provider is made up. `support/live.rs` says what it needs.
mod support;

use std::path::Path;
use std::time::Instant;

use iii_sdk::{CallRequest, Error, RegisterFunction};
use oauth::api::ids;
use oauth::error::codes;
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde_json::{Value, json};
use support::live::{Live, call};
use support::{APP_SECRET, MARK, StandIn, settings, traces};
use url::Url;

fn refused(result: Result<Value, Error>) -> String {
    match result {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused: {other:?}"),
    }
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
    live.run(env!("CARGO_BIN_EXE_oauth").as_ref(), &[]);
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
    let last = traces::now();
    call(&person, "email::check", question).await.unwrap();
    for id in ["secrets::list", "http::status", ids::LIST] {
        call(&person, id, json!({})).await.unwrap();
    }
    // This test's program is the reader's side.
    let programs = ["iii", "secrets", "http", "oauth", "end_to_end"];
    let traces = traces::after(&person, last, &programs).await;
    assert!(traces.contains(ids::GET_TOKEN), "its calls left no trace");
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
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_typed_into_the_wrong_line_of_the_settings_stays_out_of_the_log() {
    const TYPED: &str = "typed-into-the-wrong-line";
    let provider = json!({ "issuer": "https://login.example", "client_id": "app", "grant": TYPED });
    let settings = json!({
        "id": "oauth", "name": "OAuth", "description": "",
        "value": { "providers": { "google": provider }, "tokens": {} },
    });
    // JSON is YAML too.
    let text = settings.to_string();
    let Some(mut live) = Live::start_with(&[("config/oauth.yaml", &text)]).await else {
        return;
    };
    let own_log = live.project().join("oauth.log");
    live.run_with(env!("CARGO_BIN_EXE_oauth").as_ref(), &[], &own_log);
    let since = Instant::now();
    let said = loop {
        let said = std::fs::read_to_string(&own_log).unwrap();
        if said.contains("the oauth settings could not be read") {
            break said;
        }
        live.wait_on(since, "oauth says that it can't read its settings")
            .await;
    };
    assert!(!said.contains(TYPED), "{said}");
}

/// In a process of its own: the SDK sends all spans of a process to one engine, and the sign-in above looks for its own.
#[test]
fn with_id_tokens_only_another_worker_keeps_answering_for_access_tokens() {
    const ALONE: &str = "OAUTH_TEST_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let own = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("with_id_tokens_only_another_worker_keeps_answering_for_access_tokens")
            .args(["--exact", "--nocapture"])
            .env(ALONE, "1")
            .status()
            .unwrap();
        assert!(own.success());
        return;
    }
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(another_worker_keeps_answering_for_access_tokens());
}

/// The workers that answer `auth::get_token`, by what comes back: here only another one's words.
async fn another_worker_keeps_answering_for_access_tokens() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    let provider = StandIn::start().await;
    live.worker("secrets", &[]);
    let other = live.client("other");
    other.register_function(
        ids::GET_TOKEN,
        RegisterFunction::new(|_: Value| Ok::<Value, Error>(json!("the other worker's"))),
    );
    let person = live.client("iii-cli:call");
    live.until(&person, ids::GET_TOKEN, |_| true).await;
    live.run(
        env!("CARGO_BIN_EXE_oauth").as_ref(),
        &["--hands-out", "id-tokens"],
    );
    let has_problem = |list: &Value| list["settings_problem"].is_string();
    live.until(&person, ids::LIST, |_| true).await;
    let only_the_other = async || {
        let more = json!({ "include_internal": true });
        let all = call(&person, "engine::functions::list", more)
            .await
            .unwrap();
        let all = all["functions"].as_array().unwrap().clone();
        let of = |id: &str| all.iter().filter(|one| one["function_id"] == id).count();
        assert_eq!((of(ids::GET_TOKEN), of(ids::GET_ID_TOKEN)), (1, 1));
        let answer = call(&person, ids::GET_TOKEN, json!({ "provider": "mail" })).await;
        assert_eq!(answer.unwrap(), "the other worker's");
    };
    only_the_other().await;

    // Settings with a mailbox are refused and change nothing.
    let entry = json!({ "id": "oauth", "value": settings(&provider.uri()) });
    call(&person, "configuration::set", entry).await.unwrap();
    let list = live.until(&person, ids::LIST, has_problem).await;
    assert_eq!(list["tokens"], json!([]), "{list}");
    only_the_other().await;

    live.restart_engine();
    live.until(&person, ids::GET_TOKEN, |_| true).await;
    live.until(&person, ids::LIST, |_| true).await;
    only_the_other().await;
}

#[test]
fn a_start_option_that_is_not_understood_ends_the_start() {
    for (args, env) in [
        (&["--hands-out", "id-token"][..], None),
        (&["--hands-out", ""][..], None),
        (&[][..], Some("ID-TOKENS ")),
        (&[][..], Some("")),
    ] {
        let mut program = std::process::Command::new(env!("CARGO_BIN_EXE_oauth"));
        // Nobody is there, should it try to connect.
        program.env_clear().env("III_URL", "ws://127.0.0.1:9");
        program
            .args(args)
            .envs(env.map(|value| ("OAUTH_HANDS_OUT", value)));
        let end = program.output().unwrap();
        assert_eq!(end.status.code(), Some(2), "{args:?} {env:?}");
    }
}
