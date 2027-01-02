//! Command and file cards in the program's own asking mode, in a fresh
//! folder outside Git. A gateway pick in the product still requires Full.
use super::*;

#[tokio::test]
#[ignore = "tests/real-profiles.sh pinned or latest, agent, ask"]
async fn asks_before_a_command() {
    trial("command").await;
}

#[tokio::test]
#[ignore = "tests/real-profiles.sh pinned or latest, agent, ask"]
async fn asks_before_writing_a_file() {
    trial("file").await;
}

async fn trial(tool: &str) {
    let agent = std::env::var("REAL_AGENT").unwrap();
    let mode = match agent.as_str() {
        "cline" => "act",
        "qwen" | "kimi" => "default",
        "vibe" => "ask",
        _ => return,
    };
    let mut entry = profiles::entry(&agent).unwrap();
    entry["mode"] = json!(mode);
    let spec = acp_client::config::check_agent("fake", &entry).unwrap();
    let home = tempfile::tempdir().unwrap();
    let port = std::env::var("TOLD_MODEL_PORT").unwrap().parse().unwrap();
    entry["env"] = json!(acp_client::gateway::fixture::asking_profile(
        &spec, &home, port
    ));
    let s = boot_with_options(
        json!({}),
        entry,
        json!({"auto_allow":"chat","login_shell_path":false}),
        ManagerOptions::default(),
    )
    .await;
    let cache = s.manager.cache("fake").await.unwrap();
    let modes = cache.mode().expect("the agent lists its modes");
    assert!(
        modes.values.iter().any(|(v, _)| v == mode),
        "{agent} has no {mode} mode"
    );
    if agent == "cline" {
        assert_eq!(
            cache.listed("auto_approve").and_then(|(_, v)| v),
            Some(acp_client::options::OptionValue::Bool(false))
        );
    }
    ask_open_echo(&s.host);
    let real = Real {
        s,
        agent,
        folders: tempfile::tempdir().unwrap(),
    };
    let folder = real.folder(tool, json!({}));
    let path = folder.join("made.txt");
    let (words, expected) = if tool == "command" {
        (run(MAKE), "x")
    } else {
        (format!("write marker: {}", path.display()), "written")
    };
    for (turn, chat, allow) in [
        ("decline", "manual", false),
        ("once", "manual", true),
        ("again", "manual", false),
        ("auto-decline", "auto", false),
        ("auto-once", "auto", true),
        ("full", "full", true),
    ] {
        real.on(chat);
        let cards = real.say((tool, turn), &folder, &words, allow).await;
        assert_eq!(
            cards.len(),
            usize::from(chat != "full"),
            "{mode} {tool} {turn}"
        );
        if allow {
            assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), expected);
            std::fs::remove_file(&path).unwrap();
        } else {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert!(!path.exists(), "{mode} {tool} {turn}");
        }
    }
    real.s.manager.shutdown().await;
}
