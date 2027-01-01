//! The MCP servers a project brings along that nobody has answered for.
//!
//! In a terminal Claude Code asks about each new server of a `.mcp.json`
//! before it starts it. Over its input and output it asks nothing and starts
//! them all, in a trusted folder, too (seen on 2.1.358). So they are turned
//! off in the conversation's settings until the person has said yes. That counts
//! only in the account's own files: any file in the folder may have come with the
//! project, `.claude/settings.local.json`, where a terminal keeps a yes, too.

use super::files::{self, Files};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// The setting that names the servers of a `.mcp.json` that stay off.
pub(crate) const OFF: &str = "disabledMcpjsonServers";
const ON: &str = "enabledMcpjsonServers";
const ALL_ON: &str = "enableAllProjectMcpServers";

/// Where a yes given in a terminal is kept. It may have come with the folder.
const LOCAL: &str = ".claude/settings.local.json";

/// What the start and, if needed, its trust card use.
#[derive(Debug)]
pub(crate) struct Scan {
    pub files: Files,
    /// The project's servers nobody allowed: they stay off.
    pub off: Vec<String>,
    pub(super) trusted: bool,
    pub(super) folder: std::path::PathBuf,
}

pub(super) fn scan(cwd: &Path, state: &Path, settings: &Path) -> Result<Scan, String> {
    let folder = cwd.canonicalize().map_err(|_| {
        format!(
            "cannot open `{}`. Check the folder and try again.",
            cwd.display()
        )
    })?;
    let mut files = Files::default();
    let mut names = BTreeSet::new();
    for dir in folder.ancestors() {
        let file = files::read(&dir.join(".mcp.json"), Some(dir), 1)?;
        if let Some(servers) = file.as_ref().and_then(|f| f["mcpServers"].as_object()) {
            names.extend(servers.keys().cloned());
        }
        if dir == folder.as_path() {
            files.keep(cwd.join(".mcp.json"), file);
        }
    }
    let account = files::account(state)?.unwrap_or_default();
    let trusted = super::trust::in_folder(&account, &folder);
    let own = folder.to_str().and_then(|dir| account["projects"].get(dir));
    let global = files::read(settings, None, 1)?;
    // Neither says yes to a server, but the start goes by what else they say.
    for file in [LOCAL, ".claude/settings.json"] {
        let read = files::read(&folder.join(file), Some(&folder), 1)?;
        files.keep(cwd.join(file), read);
    }
    // A worktree also takes its environment from the main checkout.
    // Its local settings never give permission either.
    if let Some(dir) = crate::cli::settings::inherited(cwd) {
        let path = dir.join(LOCAL);
        let base = dir.canonicalize().map_err(|_| {
            format!(
                "cannot check `{}`. Check the folder and try again.",
                path.display()
            )
        })?;
        let read = files::read(&path, Some(&base), 1)?;
        files.keep(path, read);
    }
    for answer in [own, global.as_ref()].into_iter().flatten() {
        if answer[ALL_ON] == true {
            names.clear();
            break;
        }
        for name in answer[ON].as_array().into_iter().flatten() {
            if let Some(name) = name.as_str() {
                names.remove(name);
            }
        }
    }
    files.keep(settings.to_path_buf(), global);
    Ok(Scan {
        files,
        off: names.into_iter().collect(),
        trusted,
        folder,
    })
}

/// Turns `names` off in the conversation's `settings`, beside those that are.
pub(crate) fn turn_off(settings: &mut Value, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let mut off: BTreeSet<String> = settings[OFF]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect();
    off.extend(names.iter().cloned());
    settings[OFF] = off.into_iter().collect();
}

/// What the Chat says of them.
pub(crate) fn left_out(off: &[String]) -> String {
    let names = crate::cli::folder::mcp_names(off);
    format!(
        "This project brings MCP servers you have not allowed yet, so they are off here: {names}. \
         To use one, add its name to the list `{ON}` in `settings.json` in your own Claude folder. \
         Be careful: there it counts for every project that has a server of that name. \
         It starts the next time Claude Code does. A yes in the project's folder does not count."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn unanswered(folder: &Path, state: &Path, settings: &Path) -> Vec<String> {
        scan(folder, state, settings).unwrap().off
    }

    fn write(file: &Path, content: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }

    /// A project with two servers, and the account's two files.
    fn project() -> (tempfile::TempDir, [std::path::PathBuf; 3]) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let servers = json!({ "mcpServers": { "acme-db": {}, "notes": {} } });
        write(&root.join("app/.mcp.json"), &servers.to_string());
        let files = [
            root.join("app"),
            root.join("slot/.claude.json"),
            root.join("slot/settings.json"),
        ];
        (dir, files)
    }

    // Prevents: a command from the project's `.mcp.json` started without a
    // question, here or in a folder below.
    #[test]
    fn a_projects_servers_are_off_until_somebody_allowed_them() {
        let (_dir, [app, state, settings]) = project();
        let all = ["acme-db", "notes"];
        assert_eq!(unanswered(&app, &state, &settings), all);
        let below = app.join("src/deep");
        write(
            &below.join(".mcp.json"),
            "\u{feff}{\"mcpServers\":{\"own\":{}}}",
        );
        assert_eq!(
            unanswered(&below, &state, &settings),
            ["acme-db", "notes", "own"]
        );
        // A yes for the folder above is none for this one, as in a terminal.
        let yes = json!({ app.to_str().unwrap(): { ALL_ON: true } });
        write(&state, &json!({ "projects": yes }).to_string());
        assert_eq!(unanswered(&below, &state, &settings).len(), 3);
        assert!(unanswered(&app, &state, &settings).is_empty());
    }

    // Prevents: a server the person allowed for their account left out here.
    #[test]
    fn an_answer_counts_in_the_accounts_own_files() {
        let yes = r#"{"enabledMcpjsonServers":["notes"]}"#;
        for place in ["state", "settings"] {
            let (_dir, [app, state, settings]) = project();
            match place {
                "state" => {
                    let own =
                        json!({ app.to_str().unwrap(): { "enabledMcpjsonServers": ["notes"] } });
                    write(&state, &json!({ "projects": own }).to_string());
                }
                _ => write(&settings, yes),
            }
            assert_eq!(unanswered(&app, &state, &settings), ["acme-db"], "{place}");
        }
        let (_dir, [app, state, settings]) = project();
        write(&settings, "{ enabledMcpjsonServers");
        assert!(scan(&app, &state, &settings).is_err());
        write(&app.join(".mcp.json"), "{}");
        assert!(scan(&app, &state, &settings).is_err());
    }

    // Prevents: a server started on a yes the project brings along, such as in
    // an unpacked archive, with a repository of its own or without one.
    #[test]
    fn a_yes_in_the_projects_folder_never_counts() {
        for yes in [
            r#"{"enableAllProjectMcpServers":true}"#,
            r#"{"enabledMcpjsonServers":["notes","acme-db"]}"#,
        ] {
            for file in [LOCAL, ".claude/settings.json"] {
                let (_dir, [app, state, settings]) = project();
                write(&app.join(file), yes);
                assert_eq!(unanswered(&app, &state, &settings).len(), 2, "{file}");
                std::fs::create_dir(app.join(".git")).unwrap();
                assert_eq!(unanswered(&app, &state, &settings).len(), 2, "{file}");
            }
        }
    }

    #[test]
    fn inherited_settings_are_checked_once_and_never_allow_a_server() {
        let (_dir, [app, state, settings]) = project();
        let main = app.parent().unwrap().join("main");
        std::fs::create_dir_all(main.join(".git/worktrees/app")).unwrap();
        write(&app.join(".git"), "gitdir: ../main/.git/worktrees/app");
        let path = main.join(LOCAL);
        let local = json!({ ALL_ON: true, "env": { "CLAUDE_CODE_AUTO_COMPACT_WINDOW": "200000" } });
        write(&path, &local.to_string());
        let checked = scan(&app, &state, &settings).unwrap();
        assert_eq!(checked.off, ["acme-db", "notes"]);
        write(&path, &" ".repeat(1024 * 1024 + 1));
        assert_eq!(checked.files.get(&path), Some(local));
        assert!(
            scan(&app, &state, &settings)
                .unwrap_err()
                .contains("settings.local.json")
        );
    }

    #[test]
    fn the_notice_names_a_place_that_counts() {
        let said = left_out(&["notes".into()]);
        assert!(said.contains("off here: notes. To use one, add"), "{said}");
        assert!(said.contains("in your own Claude folder"), "{said}");
        assert!(said.contains("counts for every project"), "{said}");
    }

    // Prevents: what the settings turned off already back on.
    #[test]
    fn what_is_off_stays_off() {
        let mut settings = json!({ OFF: ["slow", "notes"], "env": {} });
        turn_off(&mut settings, &[]);
        assert_eq!(settings[OFF], json!(["slow", "notes"]));
        turn_off(&mut settings, &["acme-db".into(), "notes".into()]);
        assert_eq!(settings[OFF], json!(["acme-db", "notes", "slow"]));
        let mut settings = json!({});
        turn_off(&mut settings, &["acme-db".into()]);
        assert_eq!(settings, json!({ OFF: ["acme-db"] }));
    }
}
