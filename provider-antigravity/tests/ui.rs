//! The ADE page: served through iii-console-ui (a fake engine stands in for
//! the console), and rendered by tests/fixtures/render-page.mjs under node.

mod support;

use std::sync::Arc;

use provider_antigravity::antigravity::INSTALL_COMMAND;
use provider_antigravity::configuration::config_id;
use provider_antigravity::ui;
use regex::Regex;
use serde_json::{Value, json};
use support::{Engine, fixture, temp_dir};

const STYLES_CSS: &str = include_str!("../assets/styles.css");

#[tokio::test(flavor = "multi_thread")]
async fn the_content_function_serves_the_page_and_its_styles_and_the_ade_is_told_about_both() {
    let engine = Engine::start(|_, _| None).await;
    ui::register(&Arc::new(engine.worker()));
    let content =
        |path: &str| engine.invoke("provider-antigravity::ui-content", json!({ "path": path }));

    let page = content("provider-antigravity/page.js").await.unwrap();
    // iii-console-ui adds the charset to both content types.
    assert_eq!(page["content_type"], "text/javascript; charset=utf-8");
    let prelude = format!(
        "const CONFIG_ID = {};\nconst INSTALL_COMMAND = {};\n",
        json!(config_id()),
        json!(INSTALL_COMMAND)
    );
    assert!(page["content"].as_str().unwrap().starts_with(&prelude));
    assert_eq!(
        content("provider-antigravity/styles.css").await,
        Ok(json!({ "content": STYLES_CSS, "content_type": "text/css; charset=utf-8" }))
    );
    let unknown = content("provider-antigravity/other.js").await.unwrap_err();
    assert!(
        Regex::new("(?i)unknown.ui.asset")
            .unwrap()
            .is_match(&unknown.to_string()),
        "{unknown}"
    );

    let asset = |kind: &str, path: &str| {
        (
            json!({ "function_id": "ade::ui::asset", "args": { "kind": kind, "path": path } }),
            "provider-antigravity::ui-content",
        )
    };
    engine
        .wait_for(|frame| frame["type"] == "observe" && frame["source"]["args"]["kind"] == "script")
        .await;
    let observed: Vec<(Value, Value)> = engine
        .observed()
        .into_iter()
        .map(|(source, target)| {
            let source = json!({ "function_id": source["function_id"], "args": source["args"] });
            (source, target["function_id"].clone())
        })
        .collect();
    let expected = [
        asset("style", "provider-antigravity/styles.css"),
        asset("script", "provider-antigravity/page.js"),
    ];
    let expected: Vec<(Value, Value)> = expected
        .into_iter()
        .map(|(source, target)| (source, json!(target)))
        .collect();
    assert_eq!(observed, expected);
}

/// Renders the served page once per request (see render-page.mjs).
fn render(requests: Value) -> Value {
    let renderer = fixture("render-page.mjs");
    let dir = temp_dir("provider-antigravity-page");
    let page = dir.join("page.js");
    std::fs::write(&page, ui::page_js(config_id())).unwrap();
    let output = std::process::Command::new("node")
        .arg(renderer)
        .arg(&page)
        .arg(requests.to_string())
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn of_type<'a>(render: &'a Value, kind: &str) -> Vec<&'a Value> {
    render["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["type"] == kind)
        .collect()
}

fn badges(render: &Value) -> Vec<Value> {
    of_type(render, "Badge")
        .iter()
        .map(|node| node["props"]["children"][0].clone())
        .collect()
}

fn commands(render: &Value) -> Vec<Value> {
    of_type(render, "code")
        .iter()
        .map(|node| node["props"]["children"][0].clone())
        .collect()
}

fn links(render: &Value) -> Vec<&Value> {
    of_type(render, "a")
}

fn text_matches(render: &Value, pattern: &str) -> bool {
    Regex::new(pattern)
        .unwrap()
        .is_match(render["text"].as_str().unwrap())
}

fn not_installed() -> Value {
    json!({
        "host": "build-box",
        "binary": { "path": "agy", "source": "path", "version": null, "error": "agy binary not found (agy)" },
        "signed_in": null,
        "credentials": { "token_file": false, "api_key": false, "adc": false },
        "models": { "count": 1, "listed_at": 1, "error": "The Antigravity CLI is not installed on build-box", "error_kind": "permanent" },
        "registered": true,
        "last_turn_error": null,
        "login": { "command": "agy acp --login", "cwd": "/home/u" },
    })
}

fn signed_out() -> Value {
    let mut status = not_installed();
    status["binary"] = json!({ "path": "/home/u/.local/bin/agy", "source": "home", "version": "1.5.18", "error": null });
    status["signed_in"] = json!(false);
    status["models"] = json!({
        "count": 1,
        "listed_at": 1,
        "error": "The Antigravity CLI is not signed in on build-box. (agy: agy models exited with 1: UNAUTHENTICATED)",
        "error_kind": "auth_expired",
    });
    status["login"] = json!({ "command": "/home/u/.local/bin/agy acp --login", "cwd": "/home/u" });
    status
}

#[test]
fn the_setup_checklist_walks_through_installing_agy_then_signing_in_on_the_worker_host() {
    let mut turn_signed_out = signed_out();
    turn_signed_out["last_turn_error"] =
        json!({ "kind": "auth_expired", "message": "turn: 401", "at": 2 });
    let mut ready = signed_out();
    ready["signed_in"] = json!(true);
    ready["credentials"] = json!({ "token_file": true, "api_key": false, "adc": false });
    ready["models"] = json!({ "count": 7, "listed_at": 1, "error": null });
    let rendered = render(json!([
        { "slot": "card", "status": not_installed() },
        { "slot": "form", "form": { "value": { "agy_bin": "" } }, "status": signed_out() },
        { "slot": "card", "status": turn_signed_out },
        { "slot": "card", "status": ready },
    ]));
    let [missing, signed_out, turn_signed_out, ready] =
        [0, 1, 2, 3].map(|index| &rendered["renders"][index]);

    assert_eq!(
        badges(missing),
        [json!("To do"), json!("Waiting"), json!("Waiting")],
        "sign-in waits for the install"
    );
    assert_eq!(commands(missing), [json!(INSTALL_COMMAND)]);
    assert!(text_matches(
        missing,
        r"Run these on build-box, the machine where provider-antigravity runs\."
    ));
    assert!(text_matches(missing, "not installed on build-box"));
    assert!(text_matches(missing, r"~/\.local/bin/agy"));
    assert!(text_matches(missing, "Settings > Antigravity"));

    assert_eq!(
        badges(signed_out),
        [json!("Done"), json!("To do"), json!("Waiting")]
    );
    assert_eq!(
        commands(signed_out),
        [json!("/home/u/.local/bin/agy acp --login")]
    );
    assert!(text_matches(
        signed_out,
        r"/home/u/\.local/bin/agy · ~/\.local/bin · agy 1\.5\.18"
    ));
    assert!(text_matches(signed_out, "not signed in on build-box"));
    assert!(text_matches(
        signed_out,
        "Over SSH.*open it in your own browser.*paste the code"
    ));
    assert!(text_matches(
        signed_out,
        r#""modelProvider": "gemini".*GEMINI_API_KEY"#
    ));
    assert!(text_matches(signed_out, "AGY_ADC_AUTH=true"));
    assert!(
        text_matches(
            signed_out,
            "Last error: .*agy models exited with 1: UNAUTHENTICATED"
        ),
        "agy's own text stays visible"
    );
    assert!(
        text_matches(turn_signed_out, "Last error: turn: 401"),
        "a newer signed-out turn wins"
    );

    let hrefs = |render| {
        links(render)
            .iter()
            .map(|link| link["props"]["href"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hrefs(signed_out),
        [json!("https://antigravity.google/docs/install?tab=cli")],
        "only the sign-in docs link shows once agy is installed"
    );
    assert_eq!(
        hrefs(missing),
        [json!(
            "https://antigravity.google/docs/getting-started?tab=cli"
        )]
    );
    for link in links(signed_out).into_iter().chain(links(missing)) {
        assert_eq!(link["props"]["target"], "_blank");
        assert_eq!(link["props"]["rel"], "noopener noreferrer");
    }

    assert_eq!(badges(ready), [json!("Done"), json!("Done"), json!("Done")]);
    assert!(text_matches(
        ready,
        "Signed in · Google sign-in token.*7 models in the model picker"
    ));
}

#[test]
fn the_page_is_an_es_module_whose_setup_registers_the_settings_form_and_the_provider_card() {
    // render-page.mjs also runs setup on an older console without the provider slot: it must not throw.
    let rendered = render(json!([]));
    assert_eq!(
        rendered["registered"],
        json!([
            "configForms:provider-antigravity:function",
            "providerConfigForms:antigravity:function"
        ])
    );
}

#[test]
fn the_agy_path_field_has_the_id_the_ade_focuses_for_a_settings_search_hit_or_a_field_link() {
    let rendered = render(json!([{ "slot": "form", "form": { "value": { "agy_bin": "" } } }]));
    let fields = of_type(&rendered["renders"][0], "SettingsField");
    // pathToDomId(['agy_bin']) in the ADE's Configuration page.
    assert_eq!(fields[0]["props"]["id"], "configuration-field-agy_bin");
}
