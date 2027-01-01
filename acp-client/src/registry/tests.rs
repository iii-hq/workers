use serde_json::{Value, json};

use super::*;

const SUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn read(agents: Value) -> Registry {
    let list = json!({"version": "1.0.0", "agents": agents, "extensions": []});
    Registry::read(list.to_string().as_bytes()).unwrap()
}

/// An agent that downloads a file, with `change` laid over its download.
fn file_agent(id: &str, change: Value) -> Value {
    let mut download = json!({
        "archive": format!("https://example.com/{id}.tar.gz"),
        "cmd": format!("./{id}"),
        "sha256": SUM,
    });
    let over = change.as_object().unwrap().clone();
    download.as_object_mut().unwrap().extend(over);
    json!({
        "id": id,
        "name": id,
        "version": "1.2.3",
        "description": "A made-up agent",
        "authors": ["Somebody"],
        "distribution": {"binary": {"linux-x86_64": download}},
    })
}

fn npm_agent(id: &str, package: &str) -> Value {
    json!({
        "id": id,
        "name": id,
        "version": "1.2.3",
        "distribution": {"npx": {"package": package, "args": ["--acp"]}},
    })
}

fn ids(registry: &Registry) -> Vec<&str> {
    registry.agents.iter().map(|a| a.id.as_str()).collect()
}

/// `change` alone drops the agent, and its neighbour stays.
fn drops(change: Value) {
    let registry = read(json!([
        file_agent("bad", change.clone()),
        file_agent("good", json!({}))
    ]));
    assert_eq!(ids(&registry), ["good"], "{change}");
    assert_eq!(registry.left_out[0].entry, "bad", "{change}");
}

#[test]
fn an_agent_is_read_whole() {
    let mut raw = file_agent("made-up", json!({"args": ["acp"], "env": {"MADE_UP": "1"}}));
    raw["website"] = json!("https://example.com");
    let registry = read(json!([raw]));
    let agent = registry.agent("made-up").unwrap();
    let download = agent
        .download(Platform::parse("linux-x86_64").unwrap())
        .unwrap();
    assert_eq!(download.address, "https://example.com/made-up.tar.gz");
    assert_eq!(download.command, "made-up");
    assert_eq!(download.sha256.as_deref(), Some(SUM));
    assert_eq!(download.launch.args, ["acp"]);
    assert_eq!(download.launch.env["MADE_UP"], "1");
    assert_eq!(agent.website.as_deref(), Some("https://example.com"));
    assert_eq!((agent.harness, registry.left_out.len()), (None, 0));
}

#[test]
fn what_would_run_differently_than_it_reads_drops_its_agent() {
    for archive in [
        "http://example.com/a.zip",
        "https://user@example.com/a.zip",
        "https://example.com:8443/a.zip",
        "https://127.0.0.1/a.zip",
        "https://localhost/a.zip",
        "https://example.com/a\\b.zip",
        "https://example.com/a b.zip",
        "https://exämple.com/a.zip",
        "file:///etc/passwd",
    ] {
        drops(json!({"archive": archive}));
    }
    for cmd in [
        "../agent",
        "a/../../agent",
        "/bin/sh",
        "a\\..\\agent",
        "C:\\agent.exe",
        "a.exe:b",
        "",
        "./",
        "a//b",
    ] {
        drops(json!({"cmd": cmd}));
    }
    for sum in ["", "abc", &SUM[1..], SUM.replace('0', "g").as_str()] {
        drops(json!({"sha256": sum}));
    }
    drops(json!({"args": ["--safe\u{202e}"]}));
    drops(json!({"args": ["a\nb"]}));
    drops(json!({"env": {"MADE_UP": "a\u{200b}"}}));
}

#[test]
fn a_variable_that_decides_what_runs_drops_its_agent() {
    for name in [
        "PATH",
        "Path",
        "HOME",
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "III_URL",
        "npm_config_registry",
        "PYTHONPATH",
        "A=B",
        "",
        "1A",
    ] {
        drops(json!({"env": {name: "x"}}));
    }
}

#[test]
fn a_package_names_one_exact_version() {
    for package in ["made-up@1.2.3", "@some/made-up@1.2.3-beta.1"] {
        let registry = read(json!([npm_agent("a", package)]));
        let npm = registry.agents[0].npm.as_ref().unwrap();
        assert_eq!(format!("{}@{}", npm.name, npm.version), package);
    }
    for package in [
        "made-up",
        "made-up@latest",
        "made-up@^1.2.3",
        "made-up@1",
        "made-up@https://example.com/a.tgz",
        "github:some/made-up",
        "x@npm:made-up@1.2.3",
        "--registry@1.2.3",
    ] {
        let registry = read(json!([npm_agent("a", package)]));
        assert_eq!(
            (ids(&registry).len(), registry.left_out.len()),
            (0, 1),
            "{package}"
        );
    }
    for package in ["made-up==1.2.3", "made-up@1.2.3"] {
        let registry = read(json!([{
            "id": "a", "name": "a", "version": "1.2.3",
            "distribution": {"uvx": {"package": package}},
        }]));
        assert_eq!(registry.agents[0].python.as_ref().unwrap().version, "1.2.3");
    }
}

#[test]
fn codex_s_adapter_never_comes_from_the_list() {
    let registry = read(json!([
        npm_agent("codex-acp", "something@1.2.3"),
        npm_agent("other", "@agentclientprotocol/codex-acp@9.9.9"),
        npm_agent("older", "@zed-industries/codex-acp@0.1.2"),
        file_agent("third", json!({"cmd": "./bin/Codex-ACP-x64.exe"})),
        file_agent(
            "fourth",
            json!({"archive": "https://example.com/some/codex-acp/releases/a.zip"})
        ),
        npm_agent("codex-like", "codex-like@1.2.3"),
    ]));
    assert_eq!(ids(&registry), ["codex-like"]);
    // Nothing is wrong with them: they aren't reported as broken.
    assert!(registry.left_out.is_empty());
}

#[test]
fn claude_s_adapter_leads_to_claude_code() {
    let registry = read(json!([
        npm_agent(
            "claude-acp",
            "@agentclientprotocol/claude-agent-acp@0.119.2"
        ),
        file_agent("hidden", json!({"env": {"CLAUDE_CODE_EXECUTABLE": "x"}})),
        file_agent("made-up", json!({})),
    ]));
    let harnesses: Vec<_> = registry.agents.iter().map(|a| a.harness).collect();
    assert_eq!(harnesses, [Some("claude-code"), Some("claude-code"), None]);
}

#[test]
fn an_id_in_the_list_twice_is_neither_of_them() {
    let registry = read(json!([
        file_agent("twice", json!({})),
        file_agent("once", json!({})),
        file_agent("twice", json!({"archive": "https://example.org/other.zip"})),
        file_agent("twice", json!({})),
    ]));
    assert_eq!(ids(&registry), ["once"]);
    assert_eq!(registry.left_out.len(), 2);
}

#[test]
fn a_broken_entry_leaves_the_rest() {
    let mut nameless = file_agent("nameless", json!({}));
    nameless["name"] = json!("\u{200b} \n");
    let mut folder = file_agent("folder", json!({}));
    folder["version"] = json!("../1");
    let registry =
        read(json!([5, {"id": "Up/../there"}, nameless, folder, file_agent("good", json!({}))]));
    assert_eq!(ids(&registry), ["good"]);
    let left_out: Vec<_> = registry.left_out.iter().map(|l| l.entry.as_str()).collect();
    assert_eq!(left_out, ["entry 1", "entry 2", "nameless", "folder"]);
}

#[test]
fn text_for_reading_loses_what_can_t_be_seen() {
    let mut raw = file_agent("a", json!({}));
    raw["name"] = json!("Good\u{202e} \n Agent");
    raw["description"] = json!("x".repeat(3_000));
    raw["website"] = json!("javascript:alert(1)");
    let registry = read(json!([raw]));
    let agent = &registry.agents[0];
    assert_eq!(agent.name, "Good Agent");
    assert_eq!(agent.description.chars().count(), 1_025);
    assert_eq!(agent.website, None);
}

#[test]
fn what_is_no_list_is_refused() {
    let endless = vec![b' '; MAX_LIST + 1];
    let texts: [&[u8]; 4] = [b"<html>", b"{}", b"[]", &endless];
    for text in texts {
        assert!(Registry::read(text).is_err());
    }
}

#[test]
fn a_computer_gets_only_what_runs_on_it() {
    let mut raw = file_agent("a", json!({}));
    let binary = &mut raw["distribution"]["binary"];
    let download = binary["linux-x86_64"].take();
    *binary =
        json!({"windows-x86_64": download, "linux-x86_64-musl": download, "plan9-mips": download});
    let registry = read(json!([raw]));
    let runs = |name| {
        let here = Platform::parse(name).unwrap();
        registry.agents[0].download(here).is_some()
    };
    assert!(runs("windows-x86_64") && runs("windows-aarch64") && runs("linux-x86_64-musl"));
    assert!(!runs("linux-x86_64") && !runs("darwin-aarch64") && !runs("darwin-x86_64"));
}

#[test]
fn the_best_fit_comes_first_and_the_rest_is_counted() {
    let named = |id: &str, name: &str, author: &str, description: &str| {
        let mut raw = file_agent(id, json!({}));
        raw["name"] = json!(name);
        raw["authors"] = json!([author]);
        raw["description"] = json!(description);
        raw
    };
    let registry = read(json!([
        named("f", "Zed", "x", "Works with pine"),
        named("e", "Yak", "Pine Labs", ""),
        named("d", "Alpine", "x", ""),
        named("c", "Tall Pine", "x", ""),
        named("b", "Pinecone", "x", ""),
        named("pine", "Quiet", "x", ""),
        named("g", "Oak", "x", ""),
    ]));
    let found = registry.search(" PINE ", 4);
    let order: Vec<_> = found.agents.iter().map(|a| a.id.as_str()).collect();
    assert_eq!((order, found.more), (vec!["pine", "b", "c", "d"], 2));
    assert_eq!(registry.search("nothing like it", 9).agents.len(), 0);
    let all = registry.search("", 99);
    assert_eq!(
        (all.agents[0].name.as_str(), all.agents.len()),
        ("Alpine", 7)
    );
}
