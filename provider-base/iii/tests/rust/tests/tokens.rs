//! `tokenizer` beside tiktoken: the same texts, and as many tokens in each.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient, register_worker};
use llm_router::provider_scaffold::tiktoken_count::{count_chat_tokens, encoder_for};
use llm_router::types::{messages::AgentMessage, model::AgentFunction};
use serde_json::{Value, json};

#[path = "../../../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

/// What is written in this repository, and what nobody writes.
fn texts() -> Vec<String> {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let files = [
        "AGENTS.md",
        "provider-base/iii/src/chat.iii",
        "provider-base/iii/interface.json",
        "llm-router/src/provider_scaffold/tiktoken_count.rs",
        "tokenizer/iii/vocabularies/cl100k.txt",
    ];
    let mut all: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(repo.join(f)).unwrap())
        .map(|t| t.chars().take(150_000).collect())
        .collect();
    all.extend(
        [
            "",
            " ",
            "\n",
            "hello world",
            "  two  blanks\n\n ",
            "Grüße, 世界 👋",
            "x<|endoftext|>y",
        ]
        .map(String::from),
    );
    all.push("a".repeat(3000));
    all.push("世界你好".repeat(300));
    all.push("=".repeat(700) + &" ".repeat(300) + "end");
    let parts: Vec<char> =
        "aZé ß'sS'LLtvÅ0129  \t\n\n\r/.,{}\"_-世界한कि\u{301}👋🏽\u{a0}\u{2028}\u{85}\u{0}\u{ad}ǅʰ¼"
            .chars()
            .collect();
    let mut seed = 7u64;
    let mut next = |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for _ in 0..3000 {
        let long = next(60);
        all.push((0..long).map(|_| parts[next(parts.len())]).collect());
    }
    all
}

/// Asks until the function is there.
async fn ask(iii: &IIIClient, function: &str, payload: Value) -> Value {
    loop {
        let asked = iii.trigger(CallRequest {
            function_id: function.into(),
            payload: payload.clone(),
            action: None,
            timeout_ms: Some(60_000),
        });
        match asked.await {
            Ok(n) => break n,
            Err(e) if format!("{e:?}").contains("not_found") => {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            Err(e) => panic!("{payload}: {e:?}"),
        }
    }
}

#[tokio::test]
async fn counts_the_same() {
    let Some(engine) = spawn_bare_engine().await else {
        return;
    };
    let iii = register_worker(&engine.url, test_init_options());
    provider_shim::register::start_these(&iii, &["tokenizer"]);
    let count = async |vocabulary: &str, texts: &[String]| {
        let asked = json!({"texts": texts, "vocabulary": vocabulary});
        let n = ask(&iii, "tokenizer::count", asked).await;
        serde_json::from_value::<Vec<Option<u64>>>(n).unwrap()
    };
    let texts = texts();
    for (vocabulary, model) in [("o200k", "gpt-5"), ("cl100k", "gpt-4")] {
        let began = Instant::now();
        count(vocabulary, &["x".into()]).await;
        let read = began.elapsed();
        let began = Instant::now();
        let ours = count(vocabulary, &texts).await;
        let took = began.elapsed();
        encoder_for(model).encode_ordinary("x");
        let began = Instant::now();
        let theirs: Vec<u64> = texts
            .iter()
            .map(|t| encoder_for(model).encode_ordinary(t).len() as u64)
            .collect();
        let bytes: usize = texts.iter().map(String::len).sum();
        println!(
            "{vocabulary}: read in {read:?}, {bytes} bytes in {took:?}, tiktoken {:?}",
            began.elapsed()
        );
        for ((text, a), b) in texts.iter().zip(&ours).zip(&theirs) {
            let shown: String = text.chars().take(80).collect();
            assert_eq!(a, &Some(*b), "{vocabulary}: {shown:?}");
        }
    }
}

/// What a prompt costs for a GPT, as a chat and as the Codex backend takes it.
#[tokio::test]
async fn estimates_the_same() {
    let Some(engine) = spawn_bare_engine().await else {
        return;
    };
    let iii = register_worker(&engine.url, test_init_options());
    provider_shim::register::start_these(&iii, &["tokenizer", "provider-base"]);
    let picture = include_str!("picture.b64").trim();
    let user = |content: Value| json!({"role": "user", "content": content, "timestamp": 1});
    let text = |text: &str| json!({"type": "text", "text": text});
    let image = |data: &str| json!({"type": "image", "mime": "image/png", "data": data});
    let model = |content: Value| json!({"role": "assistant", "content": content, "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 2});
    let call = |id: &str| json!({"type": "function_call", "id": id, "function_id": "docs::read", "arguments": {"segment": 3}});
    let result = |id: &str, content: Value| json!({"role": "function_result", "function_call_id": id, "function_id": "docs::read", "content": content, "details": {}, "is_error": false, "timestamp": 3});
    let sealed = json!({"type": "reasoning", "model": "gpt-5.5", "id": "rs", "summary": [], "encrypted_content": "x".repeat(333)}).to_string();
    let talks = [
        json!([user(json!([text("hi")]))]),
        json!([user(json!([
            text("What is in it?"),
            image(picture),
            image("AAAA")
        ]))]),
        json!([
            user(json!([text("Read them.")])),
            model(
                json!([{"type": "thinking", "text": "", "signature": sealed}, text("I read both."), call("a"), call("b")])
            ),
            result("a", json!([text("The first one.\nIt is long.")])),
            result("b", json!([text("A picture"), image(picture)])),
            model(json!([text("Done: 世界.")])),
            user(json!([text("Thanks")])),
        ]),
    ];
    let tools = json!([
        {"name": "docs::read", "description": "Read one segment.", "parameters": {"properties": {"segment": {"type": "integer"}}, "required": ["segment"], "type": "object"}},
        {"name": "state::get", "description": "", "parameters": {"type": "object"}},
    ]);
    let mut different = vec![];
    for name in [
        "gpt-4",
        "gpt-4o",
        "gpt-5",
        "codex/gpt-5.5",
        "gpt-5-nano",
        "gpt-6-sol",
    ] {
        for talk in &talks {
            for (prompt, tools) in [("", json!([])), ("Be brief.", tools.clone())] {
                let asked = json!({"model": name, "messages": talk, "system_prompt": prompt, "tools": tools});
                let messages: Vec<AgentMessage> = serde_json::from_value(talk.clone()).unwrap();
                let functions: Vec<AgentFunction> = serde_json::from_value(tools).unwrap();
                let chat = count_chat_tokens(name, Some(prompt), &functions, &messages);
                let request = serde_json::from_value(asked.clone()).unwrap();
                let items = real_openai_codex::count_tokens::handle(request).unwrap();
                for (codex, theirs) in [(false, chat), (true, items.tokens)] {
                    let mut asked = asked.clone();
                    asked["codex"] = codex.into();
                    let ours = ask(&iii, "provider-base::gpt_tokens", asked.clone()).await;
                    if ours != json!(theirs) {
                        different.push(format!("{ours} and not {theirs}: {}", &asked.to_string()));
                    }
                }
            }
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n"));
}
