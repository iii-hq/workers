#![cfg(all(feature = "test-fixtures", unix))]
//! Real OpenCode, a temporary home, a local model and no account.
mod support;

use acp_client::{config::RawConfig, manager::Manager, runtime::SESSION_SCOPE};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use support::{Started, ask_open_echo, boot_with_options, eventually};

fn message(text: &str) -> Value {
    json!({"role":"user","content":[{"type":"text","text":text}],"timestamp":0})
}

async fn send(s: &Started, turn: &str, words: &str) {
    s.turn(
        "s",
        turn,
        json!({"message":message(words),"model":"told/m"}),
    )
    .await
    .unwrap();
}

async fn completed(s: &Started, turn: &str) -> String {
    let report = s.completed("s", turn).await;
    let transcript = json!(s.host.transcript("s")).to_string();
    assert_eq!(report["status"], "completed", "{report} {transcript}");
    s.host.state_value(SESSION_SCOPE, "s").unwrap()["acp_session_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Once a sub-agent in the background is done, OpenCode tells the model so in
/// a message of its own. The made-up model goes by the last message alone, so
/// the next one of the person waits until nothing more comes.
async fn quiet(s: &Started) {
    let calm = tokio::time::timeout(Duration::from_secs(60), async {
        let mut before = json!(s.host.transcript("s"));
        loop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            let now = json!(s.host.transcript("s"));
            if now == before {
                return;
            }
            before = now;
        }
    });
    calm.await.expect("the sub-agent comes to an end");
}

/// A new process alone doesn't prove the switch. Check which transport
/// answered and that the model received the previous message by history.
async fn switch(
    s: &mut Started,
    server: bool,
    session: &str,
    turn: &str,
    words: &str,
    reply: &str,
) {
    s.config["opencode_server"] = json!(server);
    s.manager
        .apply_config(RawConfig::from_value(&s.config))
        .await;
    s.turn("s", turn, json!({"message": message(words)}))
        .await
        .unwrap();
    assert_eq!(completed(s, turn).await, session);
    assert_eq!(s.manager.cache("fake").await.unwrap().direct, server);
    let transcript = json!(s.host.transcript("s")).to_string();
    assert!(transcript.contains(reply), "{transcript}");
}

async fn started(s: &Started, turn: &str, file: &str) {
    let finished = || {
        s.host
            .reports("s")
            .into_iter()
            .find(|r| r["kind"] == "completed" && r["turn_id"] == turn)
    };
    eventually("OpenCode runs the command", || async {
        s.folder.path().join(file).exists() || finished().is_some()
    })
    .await;
    assert!(
        s.folder.path().join(file).exists(),
        "{:?} {:?}",
        finished(),
        s.host.transcript("s")
    );
}

async fn permission(s: &Started, turn: &str, command: &str, choice: &str) {
    let card = || {
        s.host
            .calls()
            .into_iter()
            .find(|(id, p)| id == "harness::ask::open" && p["turn_id"] == turn)
    };
    let ended = || {
        let mut reports = s.host.reports("s").into_iter();
        reports.find(|r| r["kind"] == "completed" && r["turn_id"] == turn)
    };
    eventually("a permission card", || async {
        card().is_some() || ended().is_some()
    })
    .await;
    let Some((_, card)) = card() else {
        let transcript = s.host.transcript("s");
        let last = &transcript[transcript.len().saturating_sub(4)..];
        panic!("{turn} ended without a card: {:?} {last:#?}", ended());
    };
    assert!(card["request"].to_string().contains(command));
    let answer = json!({"session_id":"s","turn_id":turn,"question_id":card["question_id"],
        "answers":[{"header":"Permission","choice":choice}],"dismissed":false,"_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::answer", answer)
        .await
        .unwrap();
}

/// OpenCode can call the model again when a background command ends.
/// The reply belongs in the chat, and the new command needs its own answer.
async fn between_turns(s: &Started, session: &str) {
    send(s, "background", "run: sleep 4 && touch background-done").await;
    permission(s, "background", "touch background-done", "Allow once").await;
    assert_eq!(completed(s, "background").await, session);
    let marker = s.folder.path().join("background-done");
    assert!(!marker.exists(), "the command should still be running");
    let cancel = json!({"session_id":"s","turn_id":"background","_caller_worker_id":"w"});
    let stopped = s
        .host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(stopped["cancelling"], false);
    eventually("a new reply after the background command", || async {
        let log = json!(s.host.transcript("s")).to_string();
        marker.exists() && log.contains("Background report received.")
    })
    .await;
    let transcript = json!(s.host.transcript("s")).to_string();
    assert!(
        transcript.contains("permission between turns"),
        "{transcript}"
    );
    assert!(!s.folder.path().join("unexpected").exists());
    println!("background reply written and second command declined");
}

/// The launcher keeps a checksum to compare with the command's environment.
/// Neither the environment nor the generated password is printed.
fn launcher() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("opencode");
    std::fs::write(
        &file,
        r#"#!/bin/sh
set -eu
if [ "$1" = serve ]; then
    [ "${#OPENCODE_PASSWORD}" = 43 ]
    printf %s "$OPENCODE_PASSWORD" | sha256sum > "$0.check"
fi
exec opencode "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

/// What a command wrote down of its environment: the entry's own value is in
/// it, the server's password under no name.
fn has_no_password(s: &Started, cli: &tempfile::TempDir, file: &str) {
    let path = s.folder.path().join(file);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let stamp = std::fs::read_to_string(cli.path().join("opencode.check")).unwrap();
    let digest = stamp.split_whitespace().next().unwrap();
    assert_eq!(digest.len(), 64);
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("TEST_COMMAND_VALUE=made-up-open-code-sample-32918"));
    assert!(!text.contains("OPENCODE_PASSWORD"));
    assert!(
        !bytes
            .windows(43)
            .any(|part| format!("{:x}", Sha256::digest(part)) == digest)
    );
}

async fn command_environment(s: &Started, cli: &tempfile::TempDir, session: &str) {
    send(s, "env", "run: env > seen").await;
    permission(s, "env", "env > seen", "Allow once").await;
    assert_eq!(completed(s, "env").await, session);
    has_no_password(s, cli, "seen");
    println!("command environment checked");
}

/// Prevents a green run through the ACP fallback: the server must take a
/// message while a command runs, and the model must act on that message.
#[tokio::test]
#[ignore = "runner only: tests/real-opencode-server.sh"]
async fn a_real_chat_asks_stops_steers_and_resumes() {
    let port = std::env::var("TOLD_MODEL_PORT").unwrap();
    let cli = launcher();
    let entry = json!({"command":cli.path().join("opencode"),"args":["acp"],
        "env":{"OPENCODE_DISABLE_AUTOUPDATE":"1","TEST_COMMAND_VALUE":"made-up-open-code-sample-32918"}});
    let config =
        json!({"opencode_server":true,"auto_allow":null,"auto_detect":false,"iii_cli":false});
    let mut options = acp_client::manager::ManagerOptions::default();
    options.run.idle = Some(Duration::from_secs(2));
    let mut s = boot_with_options(json!({}), entry, config, options).await;
    let provider = json!({"npm":"@ai-sdk/openai-compatible","name":"Told",
        "options":{"baseURL":format!("http://127.0.0.1:{port}/v1"),"apiKey":"x"},
        "models":{"m":{"name":"m","limit":{"context":100_000,"output":4_000}}}});
    let settings = json!({"model":"told/m","small_model":"told/m","enabled_providers":["told"],"provider":{"told":provider}});
    std::fs::write(s.folder.path().join("opencode.json"), settings.to_string()).unwrap();
    ask_open_echo(&s.host);
    let mode = |value: &str| json!({"settings":{"mode":value},"source":"stored"});
    s.host.answer("approval::get-settings", mode("manual"));
    send(&s, "first", "hello").await;
    let session = completed(&s, "first").await;
    assert!(s.manager.cache("fake").await.unwrap().direct);
    assert!(json!(s.host.transcript("s")).to_string().contains("Done."));
    println!("turn completed");
    command_environment(&s, &cli, &session).await;
    send(&s, "no", "run: touch denied").await;
    permission(&s, "no", "touch denied", "Reject").await;
    assert_eq!(completed(&s, "no").await, session);
    assert!(!s.folder.path().join("denied").exists());
    println!("permission declined");
    s.host.answer("approval::get-settings", mode("full"));
    send(&s, "steer", "run: touch working && sleep 5").await;
    started(&s, "steer", "working").await;
    assert!(
        s.manager.cache("fake").await.unwrap().direct,
        "Full started ACP"
    );
    let steer = json!({"session_id":"s","turn_id":"steer","user_entry_id":"follow",
        "message":message("run: touch steered"),"_caller_worker_id":"w"});
    let reply = s
        .host
        .invoke("acp-fake::harness::steer", steer)
        .await
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    assert_eq!(completed(&s, "steer").await, session);
    assert!(s.folder.path().join("steered").exists());
    println!("steer read");
    send(
        &s,
        "stop",
        "run: touch started && sleep 30 && touch finished",
    )
    .await;
    started(&s, "stop", "started").await;
    let cancel = json!({"session_id":"s","turn_id":"stop","_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::cancel", cancel)
        .await
        .unwrap();
    assert_eq!(s.completed("s", "stop").await["status"], "cancelled");
    println!("stopped");
    eventually("idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    send(&s, "idle", "remember the server marker").await;
    assert_eq!(completed(&s, "idle").await, session);
    assert!(s.manager.cache("fake").await.unwrap().direct);
    switch(
        &mut s,
        false,
        &session,
        "acp",
        "check the earlier marker",
        "Saw the server marker.",
    )
    .await;
    switch(
        &mut s,
        true,
        &session,
        "server",
        "check the return trip",
        "Saw the ACP marker.",
    )
    .await;
    println!("same session and history through ACP and back");
    s.manager.shutdown().await;
    s.manager = Manager::new(s.host.clone(), Default::default());
    s.manager
        .apply_config(RawConfig::from_value(&s.config))
        .await;
    send(&s, "restart", "hello again").await;
    assert_eq!(completed(&s, "restart").await, session);
    assert!(!s.folder.path().join("finished").exists());
    println!("resumed after idle and restart");

    s.host.answer("approval::get-settings", mode("manual"));
    between_turns(&s, &session).await;
    s.manager.shutdown().await;
}

/// Prevents a sub-agent's command from getting the password of the server,
/// with which it could answer the questions of this chat itself. In a chat on
/// Full it runs at once, as the first thing its session does.
#[tokio::test]
#[ignore = "runner only: tests/real-opencode-server.sh"]
async fn a_real_sub_agents_commands_never_have_the_servers_password() {
    let port = std::env::var("TOLD_MODEL_PORT").unwrap();
    let cli = launcher();
    let entry = json!({"command":cli.path().join("opencode"),"args":["acp"],
        "env":{"OPENCODE_DISABLE_AUTOUPDATE":"1","TEST_COMMAND_VALUE":"made-up-open-code-sample-32918"}});
    let config =
        json!({"opencode_server":true,"auto_allow":null,"auto_detect":false,"iii_cli":false});
    let mut options = acp_client::manager::ManagerOptions::default();
    options.run.idle = Some(Duration::from_secs(2));
    let s = boot_with_options(json!({}), entry, config, options).await;
    let provider = json!({"npm":"@ai-sdk/openai-compatible","name":"Told",
        "options":{"baseURL":format!("http://127.0.0.1:{port}/v1"),"apiKey":"x"},
        "models":{"m":{"name":"m","limit":{"context":100_000,"output":4_000}}}});
    let settings = json!({"model":"told/m","small_model":"told/m","enabled_providers":["told"],
        "provider":{"told":provider},"experimental":{"subagent_depth":2}});
    std::fs::write(s.folder.path().join("opencode.json"), settings.to_string()).unwrap();
    support::sessions_echo(&s.host);
    support::messages_echo(&s.host);
    let full = json!({"settings":{"mode":"full"},"source":"stored"});
    s.host.answer("approval::get-settings", full);
    // The second round resumes the session on a new server.
    for round in ["first", "resumed"] {
        for (depth, how) in ["sub-agent", "nested sub-agent"].iter().enumerate() {
            // The made-up model goes by the word itself, so no file has it.
            let turn = format!("{round}-{depth}");
            let words = format!("as a {how}, run: env > {turn}.part && mv {turn}.part {turn}");
            send(&s, &turn, &words).await;
            completed(&s, &turn).await;
            // It works in the background: its command can come after the turn.
            let file = s.folder.path().join(&turn);
            let ran = tokio::time::timeout(Duration::from_secs(60), async {
                while !file.exists() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });
            let ran = ran.await.is_ok();
            assert!(ran, "{turn} ran nothing: {:#?}", s.host.transcript("s"));
            assert!(
                s.manager.cache("fake").await.unwrap().direct,
                "not over ACP"
            );
            has_no_password(&s, &cli, &turn);
            println!("{turn}: environment checked");
            quiet(&s).await;
        }
        eventually("idle stop", || async {
            s.manager.list().await.agents[0].live_sessions == 0
        })
        .await;
    }
    s.manager.shutdown().await;
}
