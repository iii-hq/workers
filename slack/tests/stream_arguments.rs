//! What a person reads, from a Slack that refuses what the real one refuses: an
//! argument a method does not take (`invalid_arguments`), text for a stream that
//! is closed, and more than 12,000 characters in one message (`msg_too_long`).

mod support;

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::deps::{Deps, StreamState};
use slack::stream::{finalize, on_assistant_message};
use slack::types::AgentMessage;
use support::standin::{self, Response};

#[derive(Default)]
struct Message {
    text: String,
    closed: bool,
}

type Thread = Arc<Mutex<Vec<Message>>>;

fn answer(thread: &Thread, streams: bool, method: &str, sent: &Value) -> Result<Value, String> {
    let known: &[&str] = match method {
        "chat.startStream" => &["channel", "thread_ts"],
        "chat.appendStream" => &["channel", "ts", "chunks"],
        "chat.stopStream" => &["channel", "ts"],
        "chat.postMessage" => &["channel", "thread_ts", "markdown_text"],
        "chat.update" => &["channel", "ts", "markdown_text"],
        _ => return Ok(json!({ "ok": true })),
    };
    let arguments = sent.as_object().unwrap();
    if arguments.len() != known.len() || !arguments.keys().all(|k| known.contains(&k.as_str())) {
        return Err("invalid_arguments".into());
    }
    if method == "chat.startStream" && !streams {
        return Err("feature_not_enabled".into());
    }
    let mut thread = thread.lock().unwrap();
    if method == "chat.startStream" || method == "chat.postMessage" {
        thread.push(Message {
            closed: method == "chat.postMessage",
            ..Message::default()
        });
    }
    let n = match sent["ts"].as_str() {
        Some(ts) => ts.parse::<usize>().unwrap(),
        None => thread.len() - 1,
    };
    let message = &mut thread[n];
    match method {
        "chat.appendStream" if message.closed => {
            return Err("message_not_in_streaming_state".into());
        }
        "chat.appendStream" => message.text += sent["chunks"][0]["text"].as_str().unwrap(),
        "chat.postMessage" | "chat.update" => {
            message.text = sent["markdown_text"].as_str().unwrap().into();
        }
        "chat.stopStream" => message.closed = true,
        _ => {}
    }
    if message.text.chars().count() > 12_000 {
        return Err("msg_too_long".into());
    }
    Ok(json!({ "ok": true, "ts": n.to_string() }))
}

/// Stream `text` in steps of `step` characters; the messages of the thread.
async fn thread(streams: bool, text: &str, step: usize) -> Vec<String> {
    let thread = Thread::default();
    let seen = thread.clone();
    let slack = standin::start(move |r| {
        let sent = serde_json::from_slice(&r.body).unwrap_or_else(|_| r.form());
        let method = r.path.trim_start_matches("/api/");
        Response::json(match answer(&seen, streams, method, &sent) {
            Ok(value) => value,
            Err(error) => json!({ "ok": false, "error": error }),
        })
    })
    .await;
    let deps = deps(&slack.origin);
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(step).collect();
    let steps = ends
        .into_iter()
        .step_by(step)
        .chain([text.len()])
        .enumerate();
    for (n, end) in steps {
        let message = message(&text[..end]);
        on_assistant_message(&deps, "s1", "e1", &message, n as u64 + 1)
            .await
            .expect("Slack takes the text");
    }
    finalize(&deps, "s1").await.unwrap();
    let mut thread = thread.lock().unwrap();
    assert!(thread.iter().all(|m| m.closed), "every message is closed");
    thread.drain(..).map(|m| m.text).collect()
}

fn deps(origin: &str) -> Deps {
    let deps = standin::deps(
        WorkerConfig {
            bot_token: "xoxb-bot".into(),
            api_base_url: format!("{origin}/api"),
            ..WorkerConfig::default()
        },
        Default::default(),
    );
    deps.runtime.streams.insert(
        "s1".into(),
        StreamState {
            channel: "D1".into(),
            thread_ts: "1.2".into(),
            is_dm: true,
            entry_id: "e1".into(),
            ..Default::default()
        },
    );
    deps
}

fn message(text: &str) -> AgentMessage {
    serde_json::from_value(json!({ "role": "assistant", "timestamp": 1,
        "content": [{ "type": "text", "text": text }] }))
    .unwrap()
}

#[tokio::test]
async fn a_short_answer_is_one_message() {
    for streams in [true, false] {
        for step in [4, 1000] {
            assert_eq!(
                thread(streams, "76 passed ✅", step).await,
                ["76 passed ✅"]
            );
        }
    }
}

#[tokio::test]
async fn a_long_answer_goes_on_in_other_messages_and_loses_nothing() {
    let text: String = (1..=900)
        .map(|n| format!("- função {n}: o que ela faz ✅\n"))
        .collect();
    for streams in [true, false] {
        for step in [97, 5_000, 100_000] {
            let sent = thread(streams, &text, step).await;
            assert!(sent.len() > 2, "{} messages", sent.len());
            assert_eq!(sent.concat(), text, "streams {streams}, step {step}");
            assert!(sent.iter().all(|m| m.ends_with('\n')), "cut between lines");
        }
    }
}

#[tokio::test]
async fn a_long_line_is_cut_between_words_or_wherever_it_must() {
    let words = "palavra ".repeat(4_000);
    let sent = thread(true, &words, 100_000).await;
    assert_eq!(sent.concat(), words);
    assert!(sent.iter().all(|m| m.ends_with(' ')));

    let solid = "é".repeat(25_000);
    assert_eq!(thread(true, &solid, 333).await.concat(), solid);
}

#[tokio::test]
async fn a_code_block_cut_in_two_is_code_in_both_messages() {
    let code: String = (1..=1_500).map(|n| format!("let x{n} = {n};\n")).collect();
    let text = format!("Here it is:\n```rust\n{code}```\nThat is all.");
    for streams in [true, false] {
        let sent = thread(streams, &text, 777).await;
        assert!(sent.len() > 1);
        for message in &sent {
            assert_eq!(message.matches("```").count() % 2, 0, "balanced");
        }
        assert!(sent[1].starts_with("```\nlet x"), "{}", &sent[1][..40]);
        let lines = |text: &str| text.matches("let x").count();
        assert_eq!(sent.iter().map(|m| lines(m)).sum::<usize>(), 1_500);
        assert!(sent.last().unwrap().ends_with("That is all."));
    }
}
