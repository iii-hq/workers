//! The MCP servers a project brings along that nobody has answered for.
//!
//! In a terminal Claude Code asks about each new server of a `.mcp.json`
//! before it starts it. Over its input and output it asks nothing and starts
//! them all, in a trusted folder, too (seen on 2.1.358). So they are turned
//! off in the conversation's settings until the person has said yes. A yes the
//! project brings along does not count.

use super::files::{self, Files};
use crate::cli::check::git;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

/// The setting that names the servers of a `.mcp.json` that stay off.
pub(crate) const OFF: &str = "disabledMcpjsonServers";
const ON: &str = "enabledMcpjsonServers";
const ALL_ON: &str = "enableAllProjectMcpServers";

/// Where Claude Code keeps the answer given in a terminal, in the project.
const LOCAL: &str = ".claude/settings.local.json";

/// Whether the person's own answer is what stands in `folder`'s [`LOCAL`]: no
/// link leads there, and the repository has no such file checked in, for this
/// folder or another. One that git says nothing of may have.
fn is_the_persons(folder: &Path) -> bool {
    let claude = folder.join(".claude");
    if claude.is_symlink() || folder.join(LOCAL).is_symlink() || claude.join(".git").exists() {
        return false;
    }
    if !folder.ancestors().any(|dir| dir.join(".git").exists()) {
        return true;
    }
    // In any letters: a disk that knows no case reads each of them.
    let spec = format!(":(top,icase,glob)**/{LOCAL}");
    git::lists(folder, &["ls-files", "-z", "--", &spec]).is_some_and(|names| names.is_empty())
}

/// What of a project stays off.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Unanswered {
    /// The names of its servers nobody allowed.
    pub names: Vec<String>,
    /// A yes in the folder's [`LOCAL`] would count.
    pub local_counts: bool,
}

/// What the start and, if needed, its trust card use.
#[derive(Debug)]
pub(crate) struct Scan {
    pub files: Files,
    pub off: Unanswered,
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
    let local_path = folder.join(LOCAL);
    let (local, linked) = files::read_with_link(&local_path, Some(&folder), 1)?;
    let team = ".claude/settings.json";
    files.keep(
        cwd.join(team),
        files::read(&folder.join(team), Some(&folder), 1)?,
    );
    let local_counts = !names.is_empty() && !linked && is_the_persons(&folder);
    let answers = [
        own,
        global.as_ref(),
        local.as_ref().filter(|_| local_counts),
    ];
    for answer in answers.into_iter().flatten() {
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
    files.keep(cwd.join(LOCAL), local);
    files.keep(settings.to_path_buf(), global);
    let off = Unanswered {
        names: names.into_iter().collect(),
        local_counts,
    };
    Ok(Scan {
        files,
        off,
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
pub(crate) fn left_out(off: &Unanswered) -> String {
    let names = crate::cli::folder::mcp_names(&off.names);
    let how = match off.local_counts {
        true => format!(
            "To use one, add its name to the list `{ON}` in `{LOCAL}` in this folder; \
             it starts the next time Claude Code starts here."
        ),
        false => format!(
            "A yes in `{LOCAL}` in this folder does not count, because that file is a link \
             or comes with the repository. Make it a file of your own first, and add the \
             names to its list `{ON}`."
        ),
    };
    format!(
        "This project brings MCP servers you have not allowed yet, so they are off here: {names}. {how}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn unanswered(folder: &Path, state: &Path, settings: &Path) -> Unanswered {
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
        assert_eq!(unanswered(&app, &state, &settings).names, all);
        let below = app.join("src/deep");
        write(
            &below.join(".mcp.json"),
            "\u{feff}{\"mcpServers\":{\"own\":{}}}",
        );
        assert_eq!(
            unanswered(&below, &state, &settings).names,
            ["acme-db", "notes", "own"]
        );
        // A yes for the folder above is none for this one, as in a terminal.
        write(
            &app.join(".claude/settings.local.json"),
            r#"{"enableAllProjectMcpServers":true}"#,
        );
        assert_eq!(unanswered(&below, &state, &settings).names.len(), 3);
        assert!(unanswered(&app, &state, &settings).names.is_empty());
    }

    // Prevents: a server the person allowed in Claude Code left out here.
    #[test]
    fn an_answer_counts_wherever_claude_code_keeps_it() {
        let yes = r#"{"enabledMcpjsonServers":["notes"]}"#;
        for place in ["state", "settings", "local"] {
            let (_dir, [app, state, settings]) = project();
            match place {
                "state" => {
                    let own =
                        json!({ app.to_str().unwrap(): { "enabledMcpjsonServers": ["notes"] } });
                    write(&state, &json!({ "projects": own }).to_string());
                }
                "settings" => write(&settings, yes),
                _ => write(&app.join(".claude/settings.local.json"), yes),
            }
            assert_eq!(
                unanswered(&app, &state, &settings).names,
                ["acme-db"],
                "{place}"
            );
        }
        let (_dir, [app, state, settings]) = project();
        write(&settings, "{ enabledMcpjsonServers");
        assert!(scan(&app, &state, &settings).is_err());
        write(&app.join(".mcp.json"), "{}");
        assert!(scan(&app, &state, &settings).is_err());
    }

    const YES: &str = r#"{"enableAllProjectMcpServers":true}"#;

    fn git(folder: &Path, args: &[&str]) -> String {
        let mut command = std::process::Command::new("git");
        let ran = command.args(args).current_dir(folder).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {ran:?}");
        String::from_utf8(ran.stdout).unwrap().trim().to_string()
    }

    // Prevents: a server started on a yes the project brings along.
    #[test]
    fn a_yes_the_project_brings_along_does_not_count() {
        for yes in [YES, r#"{"enabledMcpjsonServers":["notes","acme-db"]}"#] {
            let (_dir, [app, state, settings]) = project();
            let off = || unanswered(&app, &state, &settings);
            write(&app.join(".claude/settings.json"), yes);
            assert_eq!((off().names.len(), off().local_counts), (2, true));

            // In no repository yet, then in one that does not have it, then
            // checked in.
            write(&app.join(LOCAL), yes);
            assert!(off().names.is_empty());
            git(&app, &["init", "-q"]);
            assert!(off().names.is_empty());
            git(&app, &["add", "-f", LOCAL]);
            assert_eq!((off().names.len(), off().local_counts), (2, false));
            // A repository git cannot read says nothing of it.
            write(&app.join(".git/index"), "broken");
            assert_eq!((off().names.len(), off().local_counts), (2, false));
        }
    }

    // Prevents: the same through a link to a file the repository does not
    // have, or in letters a disk without case takes for the same.
    #[test]
    fn nor_does_one_behind_a_link_or_in_other_letters() {
        use std::os::unix::fs::symlink;
        let (_dir, [app, state, settings]) = project();
        let off = |folder: &Path| unanswered(folder, &state, &settings).names.len();
        git(&app, &["init", "-q"]);
        write(&app.join("build/yes.json"), YES);
        std::fs::create_dir_all(app.join(".claude")).unwrap();
        symlink("../build/yes.json", app.join(LOCAL)).unwrap();
        assert_eq!(off(&app), 2);
        std::fs::remove_dir_all(app.join(".claude")).unwrap();
        write(&app.join("build/settings.local.json"), YES);
        symlink("build", app.join(".claude")).unwrap();
        assert_eq!(off(&app), 2);
        std::fs::remove_file(app.join(".claude")).unwrap();

        // Also for a chat below the top, in a folder with a name git could
        // take for a pattern.
        let below = app.join("a*[b");
        write(&app.join(LOCAL), YES);
        write(&below.join(LOCAL), YES);
        assert_eq!((off(&app), off(&below)), (0, 0));
        let blob = git(&app, &["hash-object", "-w", "build/yes.json"]);
        let other = "a*[b/.Claude/Settings.local.json";
        let entry = format!("100644,{blob},{other}");
        git(&app, &["update-index", "--add", "--cacheinfo", &entry]);
        assert_eq!((off(&app), off(&below)), (2, 2));
        git(&app, &["update-index", "--force-remove", other]);
        assert_eq!((off(&app), off(&below)), (0, 0));

        // A repository of its own in the place of the folder.
        git(&app, &["init", "-q", ".claude"]);
        assert_eq!(off(&app), 2);
    }

    #[test]
    fn the_notice_names_a_place_that_counts() {
        let off = |local_counts| Unanswered {
            names: vec!["notes".into()],
            local_counts,
        };
        let said = left_out(&off(true));
        assert!(said.contains("off here: notes. To use one, add"), "{said}");
        let said = left_out(&off(false));
        assert!(said.contains("does not count"), "{said}");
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
