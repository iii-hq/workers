//! What a dictation becomes: `fixtures/dictations.json`, in Portuguese,
//! English and Spanish.
//!
//! In CI a model that answers as expected goes through the whole pass, so no
//! guard refuses a good text and every guard refuses a bad one. Whether a real
//! model writes these texts is asked on demand, on an engine with a provider:
//!
//! ```sh
//! VOICE_CLEANUP_URL=ws://127.0.0.1:<port> VOICE_CLEANUP_MODEL=<provider::model> \
//!   cargo test --test cleanup -- --ignored --nocapture
//! ```

mod common;

use common::Bus;
use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde::Deserialize;
use serde_json::{Value, json};
use voice::cleanup::{Leave, polish};
use voice::config::WorkerConfig;

#[derive(Deserialize)]
struct Dictation {
    about: String,
    said: String,
    /// The text, as any careful editor may write it.
    wants: Vec<String>,
    /// Replies that are not this dictation.
    #[serde(default)]
    refuse: Vec<String>,
}

fn table() -> Vec<Dictation> {
    serde_json::from_str(include_str!("fixtures/dictations.json")).unwrap()
}

fn cfg(model: &str) -> WorkerConfig {
    let mut cfg = WorkerConfig::default();
    cfg.stt.cleanup.model = model.to_string();
    cfg
}

#[test]
fn the_table_speaks_of_everything_that_was_asked() {
    let table = table();
    assert!(table.len() >= 40, "{}", table.len());
    for about in [
        "correction",
        "long false start",
        "a no that denies",
        "a quoted correction",
        "list",
        "list with an order",
        "nested list",
        "a correction inside a list",
        "one item is no list",
        "a question stays a question",
        "code and paths",
        "nothing to change",
    ] {
        assert!(table.iter().any(|it| it.about == about), "{about}");
    }
}

#[tokio::test]
async fn a_good_text_goes_through_as_it_is_and_an_answer_does_not() {
    let (bus, url) = Bus::start(json!({})).await;
    let iii = register_worker(&url, InitOptions::default());
    let cfg = cfg("demo::scripted");
    let mut wrong = Vec::new();
    for dictation in table() {
        let replies = |texts: &[String], good: bool| {
            texts
                .iter()
                .map(|text| (text.clone(), good))
                .collect::<Vec<_>>()
        };
        let all = [
            replies(&dictation.wants, true),
            replies(&dictation.refuse, false),
        ]
        .concat();
        for (reply, good) in all {
            bus.answer(
                "router::complete",
                json!({ "message": { "stop_reason": "end", "content": [{ "type": "text", "text": reply }] } }),
            );
            let text = polish(&iii, &cfg, &dictation.said, &[], &Leave::default()).await;
            if text.ok().map(|polished| polished.text) != good.then(|| reply.clone()) {
                wrong.push(format!("{} (good: {good}): {reply}", dictation.said));
            }
        }
        // The words go as the message, never into the instructions.
        let asked = bus.asked("router::complete").pop().unwrap();
        assert_eq!(asked["messages"][0]["content"][0]["text"], dictation.said);
        let said = asked["system_prompt"].as_str().unwrap();
        assert!(
            !said.contains(&dictation.said),
            "{} is an example",
            dictation.said
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Which model tidied, with Voice's own setting and what llm-router says.
async fn tidied_by(bus: &Bus, iii: &iii_sdk::IIIClient, own: &str) -> Result<Value, String> {
    let before = bus.asked("router::complete").len();
    let said = "so the order leaves at eight";
    polish(iii, &cfg(own), said, &[], &Leave::default()).await?;
    let mut asked = bus.asked("router::complete");
    assert_eq!(asked.len(), before + 1);
    Ok(asked.pop().unwrap()["model"].clone())
}

/// What the settings of the `writing` worker of before hold.
async fn writing_is_set_to(iii: &iii_sdk::IIIClient, model: &str) {
    let set = CallRequest {
        function_id: "configuration::set".into(),
        payload: json!({ "id": "writing", "value": { "model": model } }),
        action: None,
        timeout_ms: None,
    };
    iii.call(set).await.unwrap();
}

#[tokio::test]
async fn the_model_chosen_for_texts_tidies_while_voice_names_none() {
    let (bus, url) = Bus::start(json!({})).await;
    let iii = register_worker(&url, InitOptions::default());
    let text = json!([{ "type": "text", "text": "So the order leaves at eight." }]);
    bus.answer(
        "router::complete",
        json!({ "message": { "stop_reason": "end", "content": text } }),
    );
    let provider =
        json!({ "id": "demo", "configured": true, "available": true, "default_model": "large" });
    bus.answer("router::provider::list", json!({ "providers": [provider] }));
    let kinds = |chosen: Value, is: bool| {
        let answer =
            json!({ "chosen_model": chosen, "model_chosen": is, "automatic_model": "demo::mini" });
        bus.answer("router::kinds", answer);
    };

    // An older router, and nobody ever had a `writing` worker; or one that says
    // that nobody chose, whatever that worker has left behind.
    let model = tidied_by(&bus, &iii, "").await;
    assert_eq!(model.unwrap(), "demo::large");
    kinds(Value::Null, false);
    writing_is_set_to(&iii, "demo::before").await;
    let model = tidied_by(&bus, &iii, "").await;
    assert_eq!(model.unwrap(), "demo::large");

    kinds(json!("demo::small"), true);
    assert_eq!(tidied_by(&bus, &iii, "").await.unwrap(), "demo::small");
    // With its provider beside it: the router gives a model of one it doesn't
    // know to its default provider, and nobody chose that.
    let asked = bus.asked("router::complete").pop().unwrap();
    assert_eq!(asked["provider"], "demo");
    let own = tidied_by(&bus, &iii, "demo::own").await;
    assert_eq!(own.unwrap(), "demo::own");

    // One is chosen or may be, and nobody says which: the text goes to nobody.
    for state in ["can't tell", "older", "fails", "gone"] {
        match state {
            "can't tell" => kinds(Value::Null, true),
            "older" => bus.answer("router::kinds", json!({ "kinds": [] })),
            "fails" => bus.fail("router::kinds", "router/no_model: `writing` is invalid"),
            // Before the router had it, and that worker may know of a choice.
            _ => bus.is_gone("router::kinds"),
        }
        let asked = bus.asked("router::complete").len();
        let error = tidied_by(&bus, &iii, "").await.unwrap_err();
        assert!(error.contains("writing.model"), "{state}: {error}");
        assert_eq!(bus.asked("router::complete").len(), asked, "{state}");
        let own = tidied_by(&bus, &iii, "demo::own").await;
        assert_eq!(own.unwrap(), "demo::own", "{state}");
    }

    // It may take 3 s to say it, and a clean-up with less time than that ends
    // with the text as it was heard, not with another model.
    kinds(json!("demo::small"), true);
    bus.slows("router::kinds", std::time::Duration::from_millis(2_500));
    assert_eq!(tidied_by(&bus, &iii, "").await.unwrap(), "demo::small");
    let mut hasty = cfg("");
    hasty.stt.cleanup.timeout_ms = 500;
    let asked = bus.asked("router::complete").len();
    let said = "so the order leaves at eight";
    let late = polish(&iii, &hasty, said, &[], &Leave::default()).await;
    assert!(late.unwrap_err().contains("timed out"));
    assert_eq!(bus.asked("router::complete").len(), asked);
}

/// Lower case, without the marks a person would not miss. Lines and list
/// marks count.
fn same(text: &str) -> String {
    let line = |line: &str| {
        let body = line.trim_start();
        let indent = if line.len() - body.len() >= 2 {
            "  "
        } else {
            ""
        };
        let kept = body
            .chars()
            .filter(|c| !"\"“”`,;:.!?".contains(*c) || body.starts_with(*c));
        format!(
            "{indent}{}",
            kept.collect::<String>().to_lowercase().trim_end()
        )
    };
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines.map(line).collect::<Vec<_>>().join("\n")
}

#[tokio::test]
#[ignore = "asks a real model: set VOICE_CLEANUP_URL and VOICE_CLEANUP_MODEL"]
async fn a_real_model_writes_the_table() {
    let url = std::env::var("VOICE_CLEANUP_URL").expect("VOICE_CLEANUP_URL");
    let model = std::env::var("VOICE_CLEANUP_MODEL").expect("VOICE_CLEANUP_MODEL");
    let iii = register_worker(&url, InitOptions::default());
    let cfg = cfg(&model);
    let table = table();
    let mut wrong = 0;
    for dictation in &table {
        let text = polish(&iii, &cfg, &dictation.said, &[], &Leave::default()).await;
        let text = text.map_or_else(|error| format!("({error})"), |polished| polished.text);
        if !dictation
            .wants
            .iter()
            .any(|wanted| same(wanted) == same(&text))
        {
            wrong += 1;
            println!(
                "[{}] {}\n  wrote: {text:?}\n  wants: {:?}",
                dictation.about, dictation.said, dictation.wants[0]
            );
        }
    }
    println!(
        "{} of {} as expected with {model}",
        table.len() - wrong,
        table.len()
    );
    assert!(
        wrong * 10 <= table.len(),
        "{wrong} of {} differ",
        table.len()
    );
}
