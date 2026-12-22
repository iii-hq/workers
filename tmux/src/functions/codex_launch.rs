//! `codex` on tmux::windows::create and tmux::sessions::create (harness-hub
//! W8): Codex started on one of its accounts, as `claude` starts Claude
//! Code on one of its own. The account is the one asked for, else the one
//! the folder's project pins for Codex (the harness says, as for Claude
//! Code), else the default account; the worker that holds the Codex
//! accounts names its folder, and the window runs
//! `env CODEX_HOME=<folder> codex`. A chosen account is never swapped for
//! `~/.codex` (D308): when its folder can't be named, nothing is opened.

use std::path::PathBuf;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::Ctx;
use crate::accounts::GLOBAL;
use crate::accounts::codex_home::{self, Home, MARK_ACCOUNT, Target, Unplaced, codex_command};
use crate::accounts::launch::{MARK_FOLDER, folder_mark};
use crate::accounts::project::{self, CODEX};
use crate::accounts::tmux_env;
use crate::tmux_cli::{Tmux, arg_literal};

/// What a start of Codex says on a computer without it: a pane running
/// `codex` there would only die at once.
pub const CODEX_MISSING: &str = "Codex is not installed on this computer: no `codex` program on PATH or in ~/.local/bin. Install it with `npm install -g @openai/codex`, then try again.";

/// `codex` on tmux::windows::create and tmux::sessions::create.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CodexLaunchInput {
    /// `global` (the default) or a Codex account id. With `global`, in the folder of a project pinned to a Codex account, the window runs on that account; anywhere else on the default account, as it is when the window opens (a later change of the default moves no window).
    #[serde(default = "global_account")]
    pub account: String,
    /// With `account: global`: the default account even in the folder of a project pinned to another one (default false).
    #[serde(default)]
    pub over_project: bool,
}

fn global_account() -> String {
    GLOBAL.to_string()
}

/// A planned start of Codex: the command and the pane's marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexLaunch {
    /// What the pane runs; the `runs` the create functions return.
    pub target: Target,
    /// The account id.
    pub account: String,
    /// The folder it was asked to start in.
    pub folder: Option<String>,
    /// No worker named the default account's folder: plain `codex`, as
    /// before, on the built-in account (D479).
    pub fell_back: bool,
    /// The `codex` found on this computer, which the window runs by path.
    pub program: PathBuf,
}

impl CodexLaunch {
    /// The account and the folder; no `@iii_account_from`, which moves
    /// Claude Code panes (D475).
    pub fn marks(&self) -> Vec<(&'static str, String)> {
        let mut marks = vec![(MARK_ACCOUNT, arg_literal(&self.account))];
        if let Some(folder) = self.folder.as_deref().and_then(folder_mark) {
            marks.push((MARK_FOLDER, folder));
        }
        marks
    }
}

/// The account a call asks for.
enum Chosen {
    Account(String),
    Default,
}

/// The launch `codex` asks for in `folder` (absolute, as it was asked for);
/// never together with `command` or `claude` (`others`).
pub(super) async fn plan(
    ctx: &Ctx,
    codex: Option<&CodexLaunchInput>,
    others: bool,
    folder: Option<String>,
) -> Result<Option<CodexLaunch>, String> {
    let Some(codex) = codex else {
        return Ok(None);
    };
    if others {
        return Err("Give one of command, claude or codex, not two.".to_string());
    }
    let Some(program) = ctx.codex_homes.codex() else {
        return Err(CODEX_MISSING.to_string());
    };
    let account = codex.account.trim();
    let chosen = if account != GLOBAL {
        Chosen::Account(account.to_string())
    } else if codex.over_project {
        Chosen::Default
    } else {
        let at = folder.as_deref().unwrap_or_default();
        match ctx.projects.pin_in(CODEX, at).await {
            Ok(Some(pin)) => Chosen::Account(pin.account),
            Ok(None) => Chosen::Default,
            Err(error) => {
                tracing::warn!(%error, "{} did not say which Codex account a folder uses", project::RESOLVE);
                return Err(project::unavailable("nothing was opened"));
            }
        }
    };
    let asked = match &chosen {
        Chosen::Account(id) => Some(id.as_str()),
        Chosen::Default => None,
    };
    let (target, account, fell_back) = match ctx.codex_homes.place(asked).await {
        Ok(home) => (target_of(&home)?, home.account, false),
        // No worker holds the accounts: the default runs as before, and the
        // window names the built-in account, never the default's (D479).
        Err(Unplaced::NoOwner | Unplaced::Older) if asked.is_none() => {
            (Target::Plain, codex_home::BUILTIN.to_string(), true)
        }
        Err(unplaced) => return Err(not_placed(asked, unplaced)),
    };
    Ok(Some(CodexLaunch {
        target,
        account,
        folder,
        fell_back,
        program,
    }))
}

/// Where `home` runs Codex: its folder, which must be on this computer.
fn target_of(home: &Home) -> Result<Target, String> {
    match home.codex_home.as_deref() {
        None if home.builtin => Ok(Target::Plain),
        Some(dir) if dir.starts_with('/') && std::path::Path::new(dir).is_dir() => {
            Ok(Target::Dir(dir.to_string()))
        }
        Some(dir) => Err(format!(
            "The Codex account {} has no folder on this computer ({dir}), so nothing was opened. Sign in to it again, or choose another account.",
            home.account
        )),
        None => Err(format!(
            "The Codex account {} has no folder, so nothing was opened. Sign in to it again, or choose another account.",
            home.account
        )),
    }
}

/// The error of a start whose account's folder wasn't named.
fn not_placed(asked: Option<&str>, unplaced: Unplaced) -> String {
    let which = match asked {
        Some(id) => format!("the Codex account {id}"),
        None => "the default Codex account".to_string(),
    };
    match unplaced {
        Unplaced::NoOwner => format!(
            "Codex's accounts need provider-openai-codex, which isn't on this engine, so nothing was opened on {which}. Start it, or start Codex on the default account."
        ),
        Unplaced::Older => format!(
            "The worker that holds the Codex accounts (provider-openai-codex) doesn't name the folder of {which}, so nothing was opened. Update it, or start Codex on the default account."
        ),
        Unplaced::Refused(said) => {
            format!("Codex can't start on {which}, so nothing was opened. {said}")
        }
        // The default's too: a slow owner is no reason for the built-in one.
        Unplaced::Silent => json!({
            "code": "accounts_unavailable",
            "message": "Codex's accounts didn't answer in time, so nothing was opened. Try again.",
            "retry": true,
        })
        .to_string(),
    }
}

/// Make a pane with `args` (tmux's command that starts `HOLD` in it and
/// prints its line, the pane's id read by `pane_of`), then start Codex in
/// it, in a task of its own: a call that goes away meanwhile leaves no pane
/// holding. Returns what tmux printed and the command Codex runs.
pub(super) async fn create_with_codex(
    tmux: &Tmux,
    args: Vec<String>,
    launch: CodexLaunch,
    remain_on_exit: bool,
    pane_of: fn(&str) -> Result<String, String>,
) -> Result<(String, String), String> {
    let tmux = tmux.clone();
    tokio::spawn(async move {
        let output = tmux.run(&args).await.map_err(|error| error.sentence())?;
        let pane = match pane_of(&output) {
            Ok(pane) => pane,
            Err(error) => {
                tmux.drop_held(&output).await;
                return Err(error);
            }
        };
        let runs = start_codex(&tmux, &pane, &launch, remain_on_exit).await?;
        Ok((output, runs))
    })
    .await
    .map_err(|error| format!("The worker failed to finish ({error})."))?
}

/// Start `launch` in new pane `pane` (running `HOLD`): its marks and
/// remain-on-exit, then Codex. Codex's own folder unsets `CODEX_HOME`
/// outright when the pane's session or tmux's global environment sets it.
async fn start_codex(
    tmux: &Tmux,
    pane: &str,
    launch: &CodexLaunch,
    remain_on_exit: bool,
) -> Result<String, String> {
    let mut target = launch.target.clone();
    let mut launch = launch.clone();
    if target == Target::Plain && launch.account != GLOBAL {
        let sets = match tmux_env::pane_sets(tmux, pane, codex_home::VAR).await {
            Ok(sets) => sets,
            Err(error) => {
                tracing::debug!(%error, "tmux environment not looked at");
                true
            }
        };
        match (sets, launch.fell_back) {
            (false, _) => {}
            // Plain `codex` as before, on the folder tmux's environment
            // names: no account to mark (D479).
            (true, true) => launch.account = GLOBAL.to_string(),
            (true, false) => target = Target::Own,
        }
    }
    let command = codex_command(&target, &launch.program);
    let marks = launch.marks();
    let mut options: Vec<(&str, &str)> = marks
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    options.push(("remain-on-exit", if remain_on_exit { "on" } else { "off" }));
    tmux.start_with_options(pane, &options, Some(&command))
        .await?;
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_elsewhere_or_none_opens_nothing() {
        let home = |dir: Option<&str>, builtin| Home {
            account: "studio".into(),
            builtin,
            codex_home: dir.map(str::to_string),
        };
        let here = std::env::temp_dir();
        let dir = here.to_str().unwrap();
        assert_eq!(
            target_of(&home(Some(dir), false)),
            Ok(Target::Dir(dir.into()))
        );
        assert_eq!(target_of(&home(None, true)), Ok(Target::Plain));
        let gone = target_of(&home(Some("/nowhere/codex/studio"), false)).unwrap_err();
        assert!(
            gone.contains("no folder on this computer (/nowhere/codex/studio)"),
            "{gone}"
        );
        assert!(
            target_of(&home(None, false))
                .unwrap_err()
                .contains("has no folder,")
        );
        assert!(target_of(&home(Some("relative"), false)).is_err());
    }

    #[test]
    fn a_start_that_can_t_be_placed_says_why_and_only_silence_may_pass() {
        let no_owner = not_placed(Some("studio"), Unplaced::NoOwner);
        assert!(no_owner.contains("isn't on this engine"), "{no_owner}");
        assert!(no_owner.contains("the Codex account studio"), "{no_owner}");
        let older = not_placed(Some("studio"), Unplaced::Older);
        assert!(older.contains("Update it"), "{older}");
        let refused = not_placed(None, Unplaced::Refused("Sign in to it first.".into()));
        assert_eq!(
            refused,
            "Codex can't start on the default Codex account, so nothing was opened. Sign in to it first."
        );
        let silent: serde_json::Value =
            serde_json::from_str(&not_placed(Some("studio"), Unplaced::Silent)).unwrap();
        assert_eq!(silent["code"], "accounts_unavailable");
        assert_eq!(silent["retry"], true);
        assert_eq!(
            silent["message"],
            "Codex's accounts didn't answer in time, so nothing was opened. Try again."
        );
    }

    #[test]
    fn the_marks_name_the_account_and_the_folder() {
        let launch = CodexLaunch {
            target: Target::Dir("/c/studio".into()),
            account: "studio".into(),
            folder: Some("/home/dev/acme web".into()),
            fell_back: false,
            program: PathBuf::from("/usr/bin/codex"),
        };
        let marks = launch.marks();
        assert_eq!(marks[0], (MARK_ACCOUNT, "studio".to_string()));
        assert_eq!(marks[1].0, MARK_FOLDER);
    }
}
