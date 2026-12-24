//! The servers found in the agents' own files, from made-up files in a
//! temporary home folder.

use std::fs;
use std::path::Path;

use mcp_client::config::check_entry;
use mcp_client::found::{self, FileState, FoundServer, FoundServers, Homes};
use serde_json::{Value, json};
use tempfile::TempDir;

/// In every place a value can be: none of the answer may hold it.
const FAKE: &str = "fake-value";

fn home() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn write(at: &Path, text: &str) {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

fn find(homes: Homes) -> FoundServers {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(found::look(homes)).unwrap()
}

fn look(home: &TempDir) -> FoundServers {
    find(Homes {
        home: Some(home.path().into()),
        ..Homes::default()
    })
}

fn claude(value: Value) -> FoundServers {
    let home = home();
    write(&home.path().join(".claude.json"), &value.to_string());
    look(&home)
}

fn codex(text: &str) -> FoundServers {
    let home = home();
    write(&home.path().join(".codex/config.toml"), text);
    look(&home)
}

fn named<'a>(found: &'a FoundServers, name: &str) -> &'a FoundServer {
    let server = found.servers.iter().find(|s| s.name == name);
    server.unwrap_or_else(|| panic!("{name} missing"))
}

fn paths(server: &FoundServer) -> Vec<&str> {
    server.needs.iter().map(|n| n.path.as_str()).collect()
}

fn no_value_in(found: &FoundServers) {
    let answer = serde_json::to_string(found).unwrap();
    assert!(!answer.contains(FAKE), "{answer}");
}

#[test]
fn a_literal_anywhere_stays_in_the_file() {
    let found = claude(json!({
        "oauthAccount": {"token": FAKE},
        "mcpServers": {
            "local": {
                "command": "npx",
                "args": ["-y", "@acme/files", FAKE, "--token", FAKE, format!("--key={FAKE}"),
                    format!("-p{FAKE}"), format!("Authorization: Bearer {FAKE}"), {"x": FAKE}],
                "env": {"API_TOKEN": FAKE, "LOG_LEVEL": FAKE, "PORT": 8080, "MIXED": format!("${{A}}{FAKE}"),
                    "DEFAULTED": format!("${{B:-{FAKE}}}"), format!("not a name {FAKE}"): "x"},
                "cwd": format!("/no/such/{FAKE}"),
                "headersHelper": FAKE,
                format!("odd {FAKE}"): FAKE
            },
            "shell": {"command": format!("acme --token {FAKE}")},
            "remote": {
                "type": "http",
                "url": format!("https://user:{FAKE}@mcp.example.com/{FAKE}/mcp?key={FAKE}#{FAKE}"),
                "headers": {"Authorization": format!("Bearer {FAKE}"), "X-Team": FAKE, "Host": FAKE,
                    format!("X {FAKE}"): FAKE},
                "oauth": {"clientId": FAKE, "clientSecret": FAKE, "callbackPort": FAKE}
            },
            "client": {
                "url": format!("https://{FAKE}1.mcp.example.com/mcp"),
                "oauth": {"clientId": FAKE, "clientSecret": FAKE, FAKE: FAKE}
            },
            "old": {"type": "sse", "url": format!("https://example.com/{FAKE}")},
            "typed": {"type": FAKE, "url": FAKE},
            format!("odd\n{FAKE}"): {"command": "acme"},
            "text": FAKE
        }
    }));
    no_value_in(&found);
    assert_eq!(found.servers.len(), 8);

    let local = named(&found, "local");
    assert_eq!(local.target, "npx -y @acme/files … --token … … … … …");
    assert_eq!(
        paths(local),
        [
            "/args/2",
            "/args/4",
            "/args/5",
            "/args/6",
            "/args/7",
            "/args/8",
            "/env/API_TOKEN",
            "/env/LOG_LEVEL",
            "/env/MIXED",
            "/env/PORT",
            "/cwd"
        ]
    );
    assert_eq!(local.entry["env"]["DEFAULTED"], "env://B");
    assert_eq!(local.entry["env"]["API_TOKEN"], "");
    let fields: Vec<_> = local.left_out.iter().map(|l| l.field.as_str()).collect();
    assert_eq!(fields, ["headersHelper", "another field"]);
    assert_eq!(
        local.notes,
        [
            "default for `B` dropped",
            "1 variable left out: the name is unusual"
        ]
    );

    let remote = named(&found, "remote");
    assert_eq!(remote.target, "https://mcp.example.com/…");
    assert_eq!(paths(remote), ["/url", "/headers/X-Team", "/auth/token"]);
    assert_eq!(remote.entry["auth"]["type"], "bearer");
    assert_eq!(remote.entry["headers"], json!({"X-Team": ""}));

    let client = named(&found, "client");
    assert_eq!(
        paths(client),
        ["/url", "/auth/client_id", "/auth/client_secret"]
    );
    assert!(!client.needs[1].secret && client.needs[2].secret);

    let old = named(&found, "old");
    assert_eq!(old.skipped.as_deref(), Some("SSE is not supported"));
    assert!(old.entry.is_empty() && old.target.is_empty());
}

#[test]
fn a_file_that_cannot_be_read_is_named_without_a_word_of_it() {
    let home = home();
    write(
        &home.path().join(".claude.json"),
        &format!("{{\"mcpServers\": {{\"a\": {FAKE}"),
    );
    write(
        &home.path().join(".codex/config.toml"),
        &format!("[mcp_servers.a]\ncommand = {FAKE}"),
    );
    let found = look(&home);
    no_value_in(&found);
    assert!(found.servers.is_empty());
    let files: Vec<_> = found
        .files
        .iter()
        .map(|f| (f.agent.as_str(), f.file.as_str(), f.state))
        .collect();
    assert_eq!(
        files,
        [
            ("Claude Code", "~/.claude.json", FileState::Invalid),
            ("Codex", "~/.codex/config.toml", FileState::Invalid),
        ]
    );
}

#[test]
fn nothing_there_is_said_and_a_folder_in_its_place_is_not_opened() {
    let home = home();
    fs::create_dir_all(home.path().join(".codex/config.toml")).unwrap();
    let states: Vec<_> = look(&home).files.iter().map(|f| f.state).collect();
    assert_eq!(states, [FileState::Absent, FileState::Unreadable]);
    assert!(find(Homes::default()).files.is_empty());
}

#[test]
fn the_same_server_is_listed_once_with_every_place() {
    let home = home();
    let shop = home.path().join("shop");
    let blog = home.path().join("blog");
    let files = json!({"command": "npx", "args": ["-y", "@acme/files"]});
    write(
        &shop.join(".mcp.json"),
        &json!({"mcpServers": {"files": files, "shared": {"url": "https://mcp.example.com/mcp"}}})
            .to_string(),
    );
    write(
        &home.path().join(".claude.json"),
        &json!({
            "mcpServers": {"files": files},
            "projects": {
                (shop.to_str().unwrap()): {"mcpServers": {"files": {"command": "acme"}}, "history": []},
                (blog.to_str().unwrap()): {},
                "relative": {"mcpServers": {}}
            }
        })
        .to_string(),
    );
    let found = look(&home);
    let listed: Vec<_> = found
        .servers
        .iter()
        .map(|s| {
            let places = s
                .places
                .iter()
                .map(|p| (p.file.as_str(), p.project.as_deref()));
            (s.name.as_str(), places.collect::<Vec<_>>())
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                "files",
                vec![
                    ("~/.claude.json", None),
                    ("~/shop/.mcp.json", Some("~/shop"))
                ]
            ),
            ("files", vec![("~/.claude.json", Some("~/shop"))]),
            ("shared", vec![("~/shop/.mcp.json", Some("~/shop"))]),
        ]
    );
    let looked: Vec<_> = found.files.iter().map(|f| f.file.as_str()).collect();
    assert_eq!(
        looked,
        ["~/.claude.json", "~/.codex/config.toml", "~/shop/.mcp.json"]
    );
}

#[test]
fn codex_names_variables_and_keeps_its_own_fields() {
    let found = codex(&format!(
        r#"
        model = "acme"
        [mcp_servers.docs]
        url = "https://mcp.example.com/mcp"
        bearer_token_env_var = "DOCS_TOKEN"
        env_http_headers = {{ "X-Team" = "TEAM_ID" }}
        startup_timeout_sec = 20
        [mcp_servers.pasted]
        url = "https://mcp.example.com/mcp"
        bearer_token_env_var = "{FAKE}"
        http_headers = {{ "x-team" = "{FAKE}", "X-Region" = "{FAKE}" }}
        env_http_headers = {{ "X-Team" = "TEAM_ID" }}
        [mcp_servers.local]
        command = "acme"
        enabled = false
        env_vars = ["HTTPS_PROXY", {{ name = "REGION", source = "local" }}, {{ name = "FAR", source = "remote" }}, "{FAKE}"]
        since = 2026-12-24T10:00:00Z
        [mcp_servers.local.env]
        SECRET_KEY = "{FAKE}"
        "#
    ));
    no_value_in(&found);
    let docs = named(&found, "docs");
    assert!(docs.needs.is_empty());
    assert_eq!(
        Value::Object(docs.entry.clone()),
        json!({
            "type": "http", "url": "https://mcp.example.com/mcp",
            "headers": {"X-Team": "env://TEAM_ID"},
            "auth": {"type": "bearer", "token": "env://DOCS_TOKEN"}
        })
    );
    assert_eq!(docs.left_out[0].field, "startup_timeout_sec");
    let pasted = named(&found, "pasted");
    assert_eq!(paths(pasted), ["/headers/X-Region", "/auth/token"]);
    assert_eq!(
        pasted.entry["headers"],
        json!({"X-Team": "env://TEAM_ID", "X-Region": ""})
    );
    let local = named(&found, "local");
    assert_eq!(local.entry["disabled"], true);
    assert_eq!(
        local.entry["env"],
        json!({"HTTPS_PROXY": "env://HTTPS_PROXY", "REGION": "env://REGION", "SECRET_KEY": ""})
    );
    assert_eq!(local.notes, ["1 variable left out: the name is unusual"]);
    assert_eq!(
        local.left_out[0].note.as_deref(),
        Some("read on another computer")
    );
}

#[test]
fn an_agent_with_a_folder_of_its_own_is_read_there() {
    let home = home();
    let own = home.path().join("own");
    let entry = json!({"mcpServers": {"a": {"command": "acme"}}});
    write(&own.join(".claude.json"), &entry.to_string());
    write(
        &own.join("config.toml"),
        "[mcp_servers.b]\ncommand = 'acme'",
    );
    let found = find(Homes {
        home: Some(home.path().into()),
        claude: Some(own.clone()),
        codex: Some(own),
    });
    let names: Vec<_> = found.servers.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(found.files[0].file, "~/own/.claude.json");
}

/// Without a need for it, the page has no field for the token, and the entry
/// can never be saved.
#[test]
fn a_bearer_header_without_a_token_asks_for_it() {
    for header in ["Bearer ", "Bearer", "bearer   "] {
        let found = claude(json!({"mcpServers": {"docs": {
            "url": "https://mcp.example.com/mcp", "headers": {"Authorization": header}}}}));
        let server = named(&found, "docs");
        assert_eq!(paths(server), ["/auth/token"], "{header:?}");
        assert!(server.needs[0].secret, "{header:?}");
        let auth = json!({"type": "bearer", "token": ""});
        assert_eq!(server.entry["auth"], auth, "{header:?}");
        assert!(!server.entry.contains_key("headers"), "{header:?}");
    }
}

/// Filled in as the page does it, every entry is one this worker takes.
#[test]
fn a_filled_in_entry_is_valid() {
    let found = claude(json!({"mcpServers": {
        "local": {"command": "npx", "args": ["-y", "acme", "--token", FAKE],
            "env": {"API_TOKEN": FAKE, "EMPTY": "", "MY_KEY": ""}, "cwd": FAKE},
        "remote": {"url": format!("https://mcp.example.com/{FAKE}"),
            "headers": {"authorization": format!("bearer {FAKE}"), "X-API-Key": FAKE}},
        "empty": {"url": "https://mcp.example.com/mcp", "headers": {"Authorization": "Bearer "}},
        "client": {"url": "https://mcp.example.com/mcp", "oauth": {"clientId": FAKE, "clientSecret": FAKE}}
    }}));
    for server in &found.servers {
        let mut entry = Value::Object(server.entry.clone());
        for need in &server.needs {
            let typed = match need.secret {
                true => "secret://TYPED",
                false => "/typed",
            };
            *entry.pointer_mut(&need.path).expect(&need.path) = typed.into();
        }
        let checked = check_entry(&server.name, &entry, true);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        assert!(checked.warnings.is_empty(), "{:?}", checked.warnings);
    }
}

#[test]
fn only_projects_that_exist_count_and_the_rest_is_said() {
    let home = home();
    let mut projects = serde_json::Map::new();
    // Gone, and first in the alphabet.
    for i in 0..300 {
        let gone = home.path().join(format!("a{i:03}"));
        projects.insert(gone.to_str().unwrap().into(), json!({}));
    }
    for i in 0..203 {
        let folder = home.path().join(format!("b{i:03}"));
        write(
            &folder.join(".mcp.json"),
            &json!({"mcpServers": {(format!("s{i:03}")): {"command": "acme"}}}).to_string(),
        );
        projects.insert(folder.to_str().unwrap().into(), json!({}));
    }
    // Past the limit, and gone.
    let gone = home.path().join("c");
    projects.insert(gone.to_str().unwrap().into(), json!({}));
    write(
        &home.path().join(".claude.json"),
        &json!({"projects": projects}).to_string(),
    );
    let found = look(&home);
    assert_eq!(found.servers.len(), 200);
    assert_eq!(found.servers[199].name, "s199");
    assert_eq!(found.projects_skipped, 3);
    assert_eq!(found.files.len(), 202);
    assert_eq!(found.files[201].file, "~/b199/.mcp.json");
    assert!(found.files[2..].iter().all(|f| f.state == FileState::Read));
}

#[test]
fn a_file_gives_two_hundred_servers_and_the_rest_is_said() {
    let servers = |from: usize, to: usize| {
        let named = (from..to).map(|i| (format!("s{i:03}"), json!({"command": "acme"})));
        Value::Object(named.collect())
    };
    let found = claude(json!({
        "mcpServers": servers(0, 150),
        "projects": {"/no/such/shop": {"mcpServers": servers(150, 210)}}
    }));
    assert_eq!(found.servers.len(), 200);
    assert_eq!(found.servers[199].name, "s199");
    assert_eq!(found.servers_skipped, 10);
}

#[cfg(unix)]
#[test]
fn a_project_that_gives_an_error_is_not_taken_for_deleted() {
    let home = home();
    write(&home.path().join("file"), "");
    let project = home.path().join("file/shop");
    write(
        &home.path().join(".claude.json"),
        &json!({"projects": {(project.to_str().unwrap()): {}}}).to_string(),
    );
    let found = look(&home);
    assert_eq!(found.files[2].file, "~/file/shop/.mcp.json");
    assert_eq!(found.files[2].state, FileState::Unreadable);
}
