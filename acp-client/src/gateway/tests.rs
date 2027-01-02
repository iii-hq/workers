use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// The three lists of CLIProxyAPI, shortened.
fn lists() -> (Value, Value, Value) {
    let codex = |slug: &str, window: u64, longest: u64, visibility: &str, reads: &[&str]| {
        json!({
            "slug": slug, "display_name": slug, "context_window": window, "max_tokens": longest,
            "visibility": visibility, "input_modalities": reads, "default_reasoning_level": "medium",
            // Made up where a model has none.
            "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "ultra" }],
        })
    };
    let grok = |id: &str, efforts: &[&str]| {
        let efforts: Vec<_> = efforts.iter().map(|e| json!({ "value": e })).collect();
        json!({ "id": id, "reasoning_efforts": efforts })
    };
    let models = json!({ "models": [
        codex("gpt-6.3-astra", 272_000, 128_000, "list", &["text", "image"]),
        codex("grok-4.7", 500_000, 500_000, "list", &["text"]),
        codex("claude-opus-5-6", 1_000_000, 128_000, "list", &["text", "image"]),
        codex("made/up", 64_000, 8_000, "list", &["text"]),
        codex("grok-imagine-video", 272_000, 1, "hide", &["text"]),
        codex("tab_preview", 16_384, 1_000, "list", &["text"]),
    ] });
    let own = json!({ "data": [
        grok("gpt-6.3-astra", &["low", "medium", "high"]),
        grok("grok-4.7", &["xhigh", "low"]),
        grok("claude-opus-5-6", &["low", "medium", "max"]),
        { "id": "made/up" },
    ] });
    let shown = json!({ "data": [
        { "id": "claude-fable-5-dd-artsa-3.6-tpg", "display_name": "GPT 6.3 Astra", "owned_by": "openai" },
        { "id": "claude-fable-5-dd-7.4-korg", "display_name": "Grok 4.7", "owned_by": "xai" },
        { "id": "claude-opus-5-6", "display_name": "Claude Opus 5.6", "owned_by": "anthropic" },
        { "id": "claude-fable-5-dd-pu/edam", "display_name": "Made up", "owned_by": "somebody" },
    ] });
    (models, own, shown)
}

pub(super) fn all() -> Vec<Model> {
    let (codex, grok, claude) = lists();
    let rows = |list: &Value, key: &str| list[key].as_array().unwrap().clone();
    read(
        &rows(&codex, "models"),
        &rows(&grok, "data"),
        &rows(&claude, "data"),
    )
}

const RELAY: &str = "http://127.0.0.1:9";

fn gateway(url: &str) -> Gateway {
    Gateway {
        url: url.into(),
        key_env: "MADE_UP".into(),
    }
}

#[test]
fn each_model_has_its_own_window_and_efforts() {
    let models = all();
    let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
    // Not the one for videos, nor one too small for an agent.
    assert_eq!(
        ids,
        ["gpt-6.3-astra", "grok-4.7", "claude-opus-5-6", "made/up"]
    );
    let [astra, grok, opus, made_up] = &models[..] else {
        panic!("four");
    };
    assert_eq!(
        (astra.name.as_str(), astra.window),
        ("GPT 6.3 Astra", 272_000)
    );
    assert_eq!(astra.efforts, ["low", "medium", "high"]);
    assert_eq!(astra.usual.as_deref(), Some("medium"));
    // In order, and with one it takes where its usual one is none of them.
    assert_eq!(grok.efforts, ["low", "xhigh"]);
    assert_eq!(grok.usual.as_deref(), Some("low"));
    assert_eq!((grok.room(), astra.room()), (Some(125_000), Some(128_000)));
    assert_eq!((made_up.efforts.len(), made_up.usual.clone()), (0, None));
    let speak = [astra, grok, opus, made_up].map(|model| model.speaks);
    assert_eq!(
        speak,
        [
            Speaks::Responses,
            Speaks::Responses,
            Speaks::Messages,
            Speaks::Chat
        ]
    );
}

#[test]
fn two_models_of_one_name_are_told_apart() {
    let row = |id: &str| json!({ "slug": id, "display_name": "Helium", "context_window": 200_000 });
    let models = read(&[row("helium-a"), row("helium-b")], &[], &[]);
    let names: Vec<&str> = models.iter().map(|model| model.name.as_str()).collect();
    assert_eq!(names, ["helium-a", "helium-b"]);
}

#[test]
fn opencode_keeps_the_rules_it_was_given() {
    let rules = r#"{"agents":{"build":{"permissions":[{"action":"bash","resource":"*","effect":"ask"}]}},"providers":{"mine":{"name":"Mine"}}}"#;
    let text = opencode::with_models(Some(rules), RELAY, &all()).unwrap();
    let settings: Value = serde_json::from_str(&text).unwrap();
    let before: Value = serde_json::from_str(rules).unwrap();
    assert_eq!(settings["agents"], before["agents"]);
    assert_eq!(settings["providers"]["mine"], before["providers"]["mine"]);
    let ours = &settings["providers"][PROVIDER];
    assert_eq!(ours["settings"]["baseURL"], "http://127.0.0.1:9/v1");
    assert_eq!(ours["env"], json!([WORD]));
    let grok = &ours["models"]["grok-4.7"];
    assert_eq!(
        grok["limit"],
        json!({ "context": 500_000, "output": 125_000 })
    );
    assert_eq!(grok["capabilities"]["input"], json!(["text"]));
    // One is always named, but where the model has none or Claude has its own.
    let effort = |id: &str| ours["models"][id].get("settings").cloned();
    assert_eq!(
        effort("grok-4.7"),
        Some(json!({ "reasoningEffort": "low" }))
    );
    assert_eq!((effort("made/up"), effort("claude-opus-5-6")), (None, None));
    assert_eq!(
        grok["capabilities"]["reasoning"]["effort"],
        json!(["low", "xhigh"])
    );
    assert_eq!(
        ours["models"]["made/up"]["capabilities"]["reasoning"],
        json!({ "supported": false })
    );
    assert!(opencode::with_models(Some("[]"), RELAY, &[]).is_err());
}

// Prevents: the person's rules read in another order. In OpenCode the last one
// that fits counts, so here everything would run unasked.
#[test]
fn the_persons_own_rules_stay_in_their_order() {
    let rules = r#"{"permission":{"bash":"allow","*":"ask"},"agent":{"b":{"z":1,"a":2}}}"#;
    let text = opencode::with_models(Some(rules), RELAY, &all()).unwrap();
    assert!(text.contains(r#"{"bash":"allow","*":"ask"}"#), "{text}");
    assert!(text.contains(r#"{"b":{"z":1,"a":2}}"#), "{text}");
}

// Prevents: a file of the person's in the place of a model's name.
#[test]
fn a_name_that_opencode_would_fill_in_is_not_handed_over() {
    let row = |id: &str, name: &str| json!({ "slug": id, "display_name": name, "context_window": 200_000 });
    let rows = [row("one", "{file:~/.netrc}"), row("{env:HOME}", "Two")];
    let models = read(&rows, &[], &[]);
    let names: Vec<_> = (models.iter().map(|m| (m.id.as_str(), m.name.as_str()))).collect();
    assert_eq!(names, [("one", "one")]);
}

#[test]
fn pi_offers_only_the_efforts_a_model_takes() {
    let text = pi::file(RELAY, "iii-word", &all());
    let list: Value = serde_json::from_str(&text).unwrap();
    let row = |at: usize| &list["models"][at];
    let levels = &row(1)["thinkingLevelMap"];
    assert_eq!(
        (&levels["low"], &levels["xhigh"]),
        (&json!("low"), &json!("xhigh"))
    );
    for hidden in ["off", "minimal", "medium", "high", "max"] {
        assert_eq!(levels.get(hidden), Some(&Value::Null), "{hidden}");
    }
    // Anthropic's way of asking adds `/v1` by itself.
    assert_eq!(row(2)["baseUrl"], RELAY);
    assert_eq!(row(0)["baseUrl"], "http://127.0.0.1:9/v1");
    assert_eq!(list["apiKey"], "iii-word");
    assert_eq!(
        (&row(3)["reasoning"], row(3).get("thinkingLevelMap")),
        (&json!(false), None)
    );
}

/// Answers `times` requests by who asks; what was asked.
async fn serve(status: u16, times: usize) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let (codex, grok, claude) = lists();
        let mut asked = Vec::new();
        for _ in 0..times {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            let body = if request.contains("client_version=") {
                &codex
            } else if request.contains("anthropic-version") {
                &claude
            } else {
                &grok
            };
            let body = body.to_string();
            let head = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            socket.write_all(body.as_bytes()).await.unwrap();
            asked.push(request);
        }
        asked
    });
    (url, served)
}

#[tokio::test]
async fn the_gateway_is_asked_for_its_three_lists_with_the_key() {
    let (url, served) = serve(200, 3).await;
    assert_eq!(models(&gateway(&url), "made-up").await, Ok(all()));
    let asked = served.await.unwrap();
    assert!(
        asked
            .iter()
            .all(|one| one.contains("authorization: bearer made-up"))
    );
    assert!(
        asked
            .iter()
            .any(|one| one.contains("user-agent: grok-shell"))
    );
}

#[tokio::test]
async fn a_refused_key_is_said_without_the_key_or_the_address() {
    let (url, _served) = serve(401, 3).await;
    let error = models(&gateway(&url), "made-up").await.unwrap_err();
    assert_eq!(error, "The gateway did not take the key.");
}

// Prevents: a model in pi's list that never answers it.
#[tokio::test]
async fn pi_is_not_given_the_models_that_refuse_it() {
    let row = |id: &str| json!({ "slug": id, "display_name": id, "context_window": 200_000 });
    let of = |id: &str, owner: &str| json!({ "id": id, "owned_by": owner });
    let shown = [of("one", "antigravity"), of("two", "openai")];
    let models = read(&[row("one"), row("two")], &[], &shown);
    let ids: Vec<_> = pi::takes(&models).map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["two"]);

    // And so in the file it gets.
    let offer = Offer {
        gateway: gateway("http://gw.example"),
        key: "the-real-key".into(),
        models: models.clone(),
        asked: Instant::now(),
        relay: Arc::new(Relay::start().await.unwrap()),
    };
    let mut env = BTreeMap::new();
    let _handed = offer.to_pi(&mut env).unwrap();
    let text = std::fs::read_to_string(&env["III_PI_MODELS"]).unwrap();
    let list: Value = serde_json::from_str(&text).unwrap();
    let listed = list["models"].as_array().unwrap().iter();
    let listed: Vec<_> = listed.map(|row| row["id"].clone()).collect();
    assert_eq!(listed, ["two"]);
    assert!(list["apiKey"].as_str().unwrap().starts_with("iii-"));
    assert!(!text.contains("the-real-key") && !env.values().any(|v| v == "the-real-key"));
    let opencode = opencode::with_models(None, RELAY, &models).unwrap();
    assert!(opencode.contains(r#""one":{"#), "{opencode}");
}

// Prevents: ten chats that start at once each waiting for a gateway that is gone.
#[tokio::test]
async fn a_gateway_that_failed_is_left_alone_for_a_moment() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counts = asked.clone();
    tokio::spawn(async move {
        loop {
            drop(listener.accept().await);
            counts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    // Cargo sets it for every test.
    let key_env = "CARGO_PKG_NAME".to_string();
    let set = || {
        Some(Gateway {
            url: url.clone(),
            key_env: key_env.clone(),
        })
    };
    let offers = Offers::default();
    assert!(offers.of(set).await.is_none());
    let first = asked.load(std::sync::atomic::Ordering::SeqCst);
    assert!(first > 0);
    assert!(offers.of(set).await.is_none());
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), first);
}

// Prevents: a chat that goes on with the old gateway while that one, which
// hangs, is still being read.
#[tokio::test]
async fn another_gateway_counts_at_once() {
    let hangs = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let old = gateway(&format!("http://{}", hangs.local_addr().unwrap()));
    let old = Gateway {
        // Cargo sets it for every test.
        key_env: "CARGO_PKG_NAME".into(),
        ..old
    };
    let relay = Arc::new(Relay::start().await.unwrap());
    relay.point(|| Some((old.clone(), "old-key".into())));
    let offers = Arc::new(Offers::default());
    *offers.relay.lock().unwrap() = Some(relay.clone());
    let (reads, asks_old) = (offers.clone(), old.clone());
    let reading = tokio::spawn(async move { reads.of(|| Some(asks_old.clone())).await.is_some() });
    // It has come there, and gets no answer.
    let _asked = hangs.accept().await.unwrap();
    offers.moved(|| None);
    let pass = relay.pass().unwrap();
    let client = reqwest::Client::builder().no_proxy();
    // The old one would never answer.
    let client = client.timeout(Duration::from_secs(5)).build().unwrap();
    let asked = client.post(format!("{}/v1/responses", relay.url()));
    let said = asked.bearer_auth(&pass.word).send().await.unwrap();
    assert_eq!(said.status(), 403);
    assert!(!reading.is_finished());
    reading.abort();
}

#[test]
fn kilo_uses_each_models_package_and_starts_with_its_usual_effort() {
    let own = r#"{"permission":{"bash":"allow","*":"ask"},"provider":{"mine":{"name":"Mine"}}}"#;
    let text = kilo::with_models(Some(own), RELAY, &all()).unwrap();
    assert!(text.contains(r#"{"bash":"allow","*":"ask"}"#));
    let settings: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(settings["provider"]["mine"]["name"], "Mine");
    let ours = &settings["provider"][PROVIDER];
    assert_eq!(ours["options"]["apiKey"], "{env:III_GATEWAY_WORD}");
    assert_eq!(ours["options"]["baseURL"], format!("{RELAY}/v1"));
    let rows = &ours["models"];
    let astra = &rows["gpt-6.3-astra"];
    assert_eq!(astra["provider"]["npm"], "@ai-sdk/openai");
    assert_eq!(astra["limit"], json!({"context":272000,"output":128000}));
    assert_eq!(astra["modalities"]["input"], json!(["text", "image"]));
    assert_eq!(astra["attachment"], true);
    assert_eq!(astra["variants"]["high"]["reasoningEffort"], "high");
    assert_eq!(astra["variants"].as_object().unwrap().len(), 3);
    assert!(text.contains(r#""variants":{"medium":"#));
    assert_eq!(rows["grok-4.7"]["limit"]["output"], 125000);
    let claude = &rows["claude-opus-5-6"];
    assert_eq!(claude["provider"]["npm"], "@ai-sdk/anthropic");
    assert_eq!(claude["variants"]["max"]["effort"], "max");
    assert_eq!(claude["variants"]["max"]["thinking"]["type"], "adaptive");
    assert_eq!(
        rows["made/up"]["provider"]["npm"],
        "@ai-sdk/openai-compatible"
    );
    assert_eq!(rows["made/up"]["variants"], json!({}));
    assert_eq!(rows["made/up"]["reasoning"], false);
    assert_eq!(rows["made/up"]["attachment"], false);
}

#[test]
fn kilo_needs_a_longest_answer_and_an_unused_provider_name() {
    let mut models = all();
    models[0].longest = None;
    let text = kilo::with_models(None, RELAY, &models).unwrap();
    assert!(!text.contains("gpt-6.3-astra"));
    assert!(kilo::with_models(None, RELAY, &models[..1]).is_err());
    for bad in [
        "{",
        r#"{"provider":[]}"#,
        r#"{"provider":{"iii-gateway":{}}}"#,
    ] {
        assert!(kilo::with_models(Some(bad), RELAY, &models).is_err());
    }
}

#[test]
fn cline_has_a_catalog_beside_its_settings_and_the_word_only_at_launch() {
    let dir = tempfile::tempdir().unwrap();
    let mut env = BTreeMap::from([
        (WORD.to_owned(), "process-only".to_owned()),
        ("CLINE_DATA_DIR".to_owned(), "elsewhere".to_owned()),
    ]);
    let models = (cline::PROFILE.prepare)(dir.path(), &env, RELAY, &all()).unwrap();
    assert_eq!(models.len(), 4);
    assert!(models.iter().all(|m| !m.sees && m.efforts.is_empty()));
    let read = |name: &str| {
        let text = std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(!text.contains("process-only"));
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let registry = read("models.json");
    assert_eq!(
        registry["providers"]["iii-chat"]["models"]["made/up"]["maxInputTokens"],
        56000
    );
    assert_eq!(
        read("providers.json")["providers"]["iii-messages"]["settings"]["protocol"],
        "anthropic"
    );
    (cline::PROFILE.launch)(
        &mut env,
        dir.path().to_str().unwrap().into(),
        &models[0],
        RELAY,
    );
    assert_eq!(env["CLINE_API_KEY"], "process-only");
    assert_eq!(env["CLINE_PROVIDER"], "iii-responses");
    assert!(!env.contains_key("CLINE_DATA_DIR"));
}
