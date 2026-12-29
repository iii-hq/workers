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
//!
//! `fixtures/names.json` is for the person's own names, asked the same way.

mod common;

use common::Bus;
use iii_sdk::{InitOptions, register_worker};
use serde::Deserialize;
use serde_json::json;
use voice::cleanup::{Leave, polish, polish_with};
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

/// The model sees the person's names after the caller's hints, and may put one
/// where a word was misheard, nowhere else.
#[tokio::test]
async fn a_name_of_the_person_is_shown_to_the_model_and_never_added_to_the_text() {
    let (bus, url) = Bus::start(json!({})).await;
    let iii = register_worker(&url, InitOptions::default());
    let cfg = cfg("demo::scripted");
    let (hints, names) = (["Mira".to_string()], ["Tadpole".to_string()]);
    let said = "please look at the build of that pole before noon";
    for (said, reply, good) in [
        (
            said,
            "Please look at the build of Tadpole before noon.",
            true,
        ),
        (
            "please look at the login page today",
            "Please look at the Tadpole login page today.",
            false,
        ),
    ] {
        bus.answer(
            "router::complete",
            json!({ "message": { "stop_reason": "end", "content": [{ "type": "text", "text": reply }] } }),
        );
        let text = polish_with(&iii, &cfg, said, &hints, &names, &Leave::default()).await;
        assert_eq!(text.is_ok(), good, "{text:?}");
        let asked = bus.asked("router::complete").pop().unwrap();
        let system = asked["system_prompt"].as_str().unwrap();
        assert!(system.contains("\n- Mira\n- Tadpole"), "{system}");
    }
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

#[derive(Deserialize)]
struct Misheard {
    said: String,
    name: String,
}

#[derive(Deserialize)]
struct NameCases {
    names: Vec<String>,
    misheard: Vec<Misheard>,
    nobody_named_one: Vec<String>,
}

/// How often each question is asked: a model doesn't answer the same each time.
const ROUNDS: usize = 3;

/// Whether the person's names help a real model, beside the same without them.
/// Passes when it puts 8 of 10 misheard names right, more than without the
/// names, writes none that nobody said, and tidies 8 of 10 of the other texts.
/// A reply that the comparison refuses is no tidied text, and is printed: a
/// name that the model made up may be the reason.
#[tokio::test]
#[ignore = "asks a real model: set VOICE_CLEANUP_URL and VOICE_CLEANUP_MODEL"]
async fn a_real_model_puts_names_right_and_makes_none_up() {
    let url = std::env::var("VOICE_CLEANUP_URL").expect("VOICE_CLEANUP_URL");
    let model = std::env::var("VOICE_CLEANUP_MODEL").expect("VOICE_CLEANUP_MODEL");
    let iii = register_worker(&url, InitOptions::default());
    let cfg = cfg(&model);
    let cases: NameCases = serde_json::from_str(include_str!("fixtures/names.json")).unwrap();
    let mut right = [0, 0];
    let mut tidied = [0, 0];
    let mut made_up = [0, 0];
    for (with, names) in [&[][..], &cases.names[..]].into_iter().enumerate() {
        for _ in 0..ROUNDS {
            for case in &cases.misheard {
                let leave = Leave::default();
                let text = polish_with(&iii, &cfg, &case.said, &[], names, &leave).await;
                let good = text.as_ref().is_ok_and(|it| it.text.contains(&case.name));
                right[with] += usize::from(good);
                if with == 1 && !good {
                    println!("[{}] {}\n  wrote: {text:?}", case.name, case.said);
                }
            }
            for said in &cases.nobody_named_one {
                let leave = Leave::default();
                let text = polish_with(&iii, &cfg, said, &[], names, &leave).await;
                let text = match text {
                    Ok(it) => it.text,
                    Err(error) => {
                        println!("[refused] {said}\n  {error}");
                        continue;
                    }
                };
                tidied[with] += 1;
                // "Deploy it" is said by many who mean no project.
                let has = |name: &&String| {
                    let name = name.to_lowercase();
                    text.to_lowercase().contains(&name) && !said.to_lowercase().contains(&name)
                };
                if let Some(name) = cases.names.iter().find(has) {
                    made_up[with] += 1;
                    println!("[made up: {name}] {said}\n  wrote: {text}");
                }
            }
        }
    }
    let (asked, others) = (
        ROUNDS * cases.misheard.len(),
        ROUNDS * cases.nobody_named_one.len(),
    );
    println!(
        "{model}, without the names and with them: {right:?} of {asked} names right, \
         {tidied:?} of {others} other texts tidied, {made_up:?} names made up"
    );
    assert!(right[1] * 10 >= asked * 8 && right[1] > right[0]);
    assert_eq!(made_up[1], 0);
    assert!(tidied[1] * 10 >= others * 8);
}
