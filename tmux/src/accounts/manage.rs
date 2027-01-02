//! Adding, changing and removing accounts, and what signs one in
//! (agent-accounts §3.4, D1, D2, D17, G2, G10).

use std::path::Path;
use std::time::{Duration, Instant};

use super::credentials::known_credentials_of;
use super::launch::Target;
use super::paths::ClaudePaths;
use super::registry::{self, Entry, Registry};
use super::slot::Place;
use super::{Accounts, DEFAULT, shared};
use crate::model::now_ms;

/// An account a swap involves is not removed until the swap is over.
pub const SWAP_UNDER_WAY: &str =
    "A switch of the default account involving it is under way; try again once it is over.";

/// `remove` with `delete_files` while the account signs in.
pub const SIGNING_IN_THERE: &str = "A sign-in runs on it: cancel it (tmux::accounts::login_cancel) and let Claude Code stop, or remove the account and keep its folder.";

/// `remove_if_signed_out`'s refusals ([`Accounts::remove_if_signed_out`]).
pub const SIGNED_IN: &str = "It is signed in, so it was not removed.";
pub const SIGNING_IN: &str = "A sign-in that may be for it is under way, so it was not removed.";
pub const MAY_HOLD_A_SIGN_IN: &str =
    "Its sign-in can't be read, so nothing tells whether it holds one: it was not removed.";

/// How long `remove_if_signed_out` waits for a Claude Code saving a sign-in
/// in the account's folder: it holds the locks there for moments.
const SIGN_IN_LOCK_WAIT: Duration = Duration::from_secs(2);

pub fn no_account(id: &str) -> String {
    format!("There is no Claude Code account \"{id}\".")
}

fn name_taken(registry: &Registry, name: &str, except: Option<&str>) -> bool {
    registry
        .accounts
        .iter()
        .filter(|entry| Some(entry.id.as_str()) != except)
        .any(|entry| entry.name.to_lowercase() == name.to_lowercase())
}

impl Accounts {
    fn paths_or_err(&self) -> Result<ClaudePaths, String> {
        self.paths.clone().ok_or_else(|| {
            "This computer's user has no home folder for Claude Code accounts.".into()
        })
    }

    /// A new account: its folder (`0700`) under the accounts root, the links
    /// of `shared` (every group when `None`), the MCP servers copied with
    /// `plugins`, and its entry. Returns its id.
    pub fn add(
        &self,
        name: &str,
        color: &str,
        shared: Option<Vec<String>>,
    ) -> Result<String, String> {
        let paths = self.paths_or_err()?;
        let name = registry::validate_name(name)?;
        let color = registry::validate_color(color)?;
        let groups = match shared {
            Some(groups) => shared::validate_groups(&groups)?,
            None => shared::GROUPS.iter().map(|g| g.to_string()).collect(),
        };
        self.update_registry(|registry| {
            if name_taken(registry, &name, None) {
                return Err(format!("There is already an account named \"{name}\"."));
            }
            let id = registry.new_id(&name, |id| {
                std::fs::symlink_metadata(paths.account_dir(id)).is_ok()
            });
            let dir = paths.account_dir(&id);
            registry::make_private_dir(&paths.root)?;
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&dir)
                    .map_err(|error| format!("Could not make {} ({error}).", dir.display()))?;
            }
            if let Err(error) = shared::link(&dir, &paths.claude_home, &groups) {
                let _ = shared::delete_account_dir(&paths.root, &dir);
                return Err(error);
            }
            if groups.iter().any(|g| g == "plugins")
                && let Err(error) =
                    shared::seed_mcp_servers(&paths.default_json, &paths.account_json(&id))
            {
                tracing::warn!(account = %id, %error, "MCP servers not copied");
            }
            registry.accounts.push(Entry {
                id: id.clone(),
                name,
                color,
                shared: groups,
                created_at_ms: now_ms(),
            });
            Ok(id)
        })
    }

    /// Rename, recolour or change what account `id` shares (links made for
    /// the groups added, the worker's links removed for those dropped).
    pub fn update(
        &self,
        id: &str,
        name: Option<&str>,
        color: Option<&str>,
        shared: Option<Vec<String>>,
    ) -> Result<(), String> {
        let paths = self.paths_or_err()?;
        let name = name.map(registry::validate_name).transpose()?;
        let color = color.map(registry::validate_color).transpose()?;
        let groups = shared
            .map(|groups| shared::validate_groups(&groups))
            .transpose()?;
        self.update_registry(|registry| {
            if !registry.has(id) {
                return Err(no_account(id));
            }
            if let Some(name) = name.as_deref()
                && name_taken(registry, name, Some(id))
            {
                return Err(format!("There is already an account named \"{name}\"."));
            }
            let entry = registry.get_mut(id).expect("checked above");
            if let Some(groups) = groups {
                let dir = paths.account_dir(id);
                let dropped: Vec<String> = entry
                    .shared
                    .iter()
                    .filter(|g| !groups.contains(g))
                    .cloned()
                    .collect();
                shared::unlink(&dir, &paths.claude_home, &dropped)?;
                if dir.is_dir() {
                    shared::link(&dir, &paths.claude_home, &groups)?;
                }
                entry.shared = groups;
            }
            if let Some(name) = name {
                entry.name = name;
            }
            if let Some(color) = color {
                entry.color = color;
            }
            Ok(())
        })
    }

    /// Take account `id` off the list. Never `default`, the global one, the
    /// one a switch waits to make global, nor one a swap running or left
    /// half-way involves ([`SWAP_UNDER_WAY`]).
    /// Its panes keep running; a sign-in of it from the app stops. With
    /// `delete_files` its folder goes too (only inside the accounts root,
    /// never what its links point at), refused while a sign-in runs on it, or
    /// `in_use` (asked of the folder last) says why it is still needed.
    pub fn remove(
        &self,
        id: &str,
        delete_files: bool,
        in_use: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.remove_unless(id, delete_files, in_use, || Ok(()))
    }

    /// [`Accounts::remove`], only when account `id` holds no sign-in: what
    /// a caller that cleans up by itself asks for. Decided with what a
    /// sign-in takes held: the swap gate (the caller's) a sign-in from the
    /// app starts under, and the locks of its folder Claude Code saves one
    /// under. What can't be told counts as a sign-in. The refusal is one
    /// JSON object: `signing_in`, `signed_in` or `unreadable`.
    pub fn remove_if_signed_out(
        &self,
        id: &str,
        delete_files: bool,
        in_use: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let stays = |code: &str, message: &str| {
            super::login::to_wire(&crate::model::LoginError {
                code: code.into(),
                message: message.into(),
            })
        };
        let unreadable = |why: String| {
            tracing::info!(account = %id, %why, "an account not removed: it may hold a sign-in");
            stays("unreadable", MAY_HOLD_A_SIGN_IN)
        };
        let stores = self
            .stores()
            .ok_or_else(|| unreadable("no home folder".into()))?;
        let place = Place::Folder(id.to_string());
        // A folder that is gone has nothing to lock, and none is made.
        let known = self.registry().has(id);
        let _locks = (known && self.paths_or_err()?.account_dir(id).is_dir())
            .then(|| stores.lock_place(&place, Instant::now() + SIGN_IN_LOCK_WAIT))
            .transpose()
            .map_err(|error| unreadable(error.sentence()))?;
        self.remove_unless(id, delete_files, in_use, || {
            // One on ~/.claude is for whoever signs in there.
            if self.logins.under_way_on(&[id]).is_some() {
                return Err(stays("signing_in", SIGNING_IN));
            }
            let Some(raw) = stores.read(&place).map_err(unreadable)? else {
                return Ok(());
            };
            match known_credentials_of(&raw) {
                Some(credentials) if !credentials.signed_in() => Ok(()),
                Some(_) => Err(stays("signed_in", SIGNED_IN)),
                None => Err(unreadable("a sign-in of a shape it doesn't know".into())),
            }
        })
    }

    /// `check` runs once the account may go, with the registry held; then,
    /// right before its folder is deleted, `in_use` of that folder.
    fn remove_unless(
        &self,
        id: &str,
        delete_files: bool,
        in_use: impl FnOnce(&Path) -> Result<(), String>,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let paths = self.paths_or_err()?;
        if id == DEFAULT {
            return Err("The built-in account can't be removed.".into());
        }
        // A swap that involves it, running or left half-way (its journal):
        // its sign-in may be on its way into or out of its folder.
        if self
            .stores()
            .and_then(|stores| stores.read_journal())
            .is_some_and(|journal| journal.from == id || journal.to == id)
        {
            return Err(SWAP_UNDER_WAY.into());
        }
        self.update_registry(|registry| {
            if !registry.has(id) {
                return Err(no_account(id));
            }
            if registry.global == id {
                return Err(
                    "It is the default account: make another account the default first.".into(),
                );
            }
            if registry
                .pending_global
                .as_ref()
                .is_some_and(|pending| pending.account == id)
            {
                return Err("A switch waits to make it the default: cancel it first.".into());
            }
            check()?;
            // Claude Code would save that sign-in in the folder deleted.
            if delete_files && self.logins.signing_in(id) {
                return Err(SIGNING_IN_THERE.into());
            }
            if delete_files {
                let dir = paths.account_dir(id);
                in_use(&dir)?;
                shared::delete_account_dir(&paths.root, &dir)?;
            }
            registry.accounts.retain(|entry| entry.id != id);
            registry.dismissed.retain(|dismissal| dismissal.from != id);
            Ok(())
        })?;
        self.forget(id);
        // A sign-in of the account removed has nowhere to land.
        self.logins.cancel_account(id);
        Ok(())
    }

    /// Where account `id` signs in (G10) and the email its sign-in page is
    /// filled with: on the slot for the global account (a sign-in to
    /// another account there is taken in, G6), on its folder otherwise.
    /// Makes its folder again if it went missing, and checks its links.
    pub fn login_plan(
        &self,
        id: &str,
        browser: crate::model::LoginBrowser,
    ) -> Result<super::login::Plan, String> {
        let paths = self.paths_or_err()?;
        let registry = self.registry();
        let entry = registry.get(id).ok_or_else(|| no_account(id))?;
        let dir = paths.account_dir(id);
        registry::make_private_dir(&dir)?;
        if let Err(error) = shared::link(&dir, &paths.claude_home, &entry.shared) {
            tracing::warn!(account = %id, %error, "shared items not linked");
        }
        self.reread_credentials(id);
        let config_dir = match self.login_target(id)? {
            Target::Dir(dir) => Some(std::path::PathBuf::from(dir)),
            Target::Slot | Target::Plain => None,
        };
        let before = self.place_mark(&if config_dir.is_some() {
            Place::Folder(id.to_string())
        } else {
            Place::Slot
        });
        Ok(super::login::Plan {
            account: id.to_string(),
            config_dir,
            home: paths.home.clone(),
            email: self.email_of(id),
            browser,
            before,
        })
    }

    /// "Not now" on suggestion `id`: no suggestion from that account for
    /// that reason (or a lower one) until its window resets (D14).
    pub fn dismiss(&self, id: &str) -> Result<(), String> {
        let now = now_ms();
        let accounts = self.snapshot(&super::PaneCounts::default()).claude.accounts;
        let dismissal = super::rules::dismissal(id, &accounts, now)?;
        self.update_registry(|registry| {
            registry
                .dismissed
                .retain(|d| d.until_ms > now && d.from != dismissal.from);
            registry.dismissed.push(dismissal);
            Ok(())
        })
    }

    /// Change the rules; what `change` leaves out stays.
    pub fn set_rules(
        &self,
        change: impl FnOnce(&mut crate::model::SwitchRules),
    ) -> Result<crate::model::SwitchRules, String> {
        self.update_registry(|registry| {
            change(&mut registry.rules);
            if let Some(unknown) = registry.rules.order.iter().find(|id| !registry.has(id)) {
                return Err(no_account(unknown));
            }
            Ok(())
        })?;
        Ok(self.registry().rules)
    }

    /// Link what each account shares and `~/.claude` has gained since
    /// (worker start).
    pub fn relink_all(&self) {
        let Some(paths) = self.paths.clone() else {
            return;
        };
        if !self.managed() {
            return;
        }
        for entry in self.registry().accounts {
            let dir = paths.account_dir(&entry.id);
            if entry.shared.is_empty() || !dir.is_dir() {
                continue;
            }
            match shared::link(&dir, &paths.claude_home, &entry.shared) {
                Ok(linked) if !linked.made.is_empty() => {
                    tracing::info!(account = %entry.id, made = ?linked.made, "shared items linked");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(account = %entry.id, %error, "shared items not linked")
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::Home;
    use super::*;

    #[test]
    fn adding_makes_a_private_folder_with_links() {
        let home = Home::new("add");
        let claude = &home.paths.claude_home;
        std::fs::create_dir_all(claude.join("projects")).unwrap();
        std::fs::write(claude.join("settings.json"), "{}").unwrap();
        std::fs::write(
            &home.paths.default_json,
            r#"{"mcpServers":{"docs":{"command":"docs-mcp"}}}"#,
        )
        .unwrap();
        let accounts = home.accounts();
        let id = accounts.add(" Side project ", "violet", None).unwrap();
        assert_eq!(id, "side-project");
        let dir = home.paths.account_dir(&id);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::read_link(dir.join("projects")).unwrap(),
            claude.join("projects")
        );
        assert!(
            std::fs::read_to_string(dir.join(".claude.json"))
                .unwrap()
                .contains("docs-mcp")
        );
        let registry = accounts.registry();
        assert!(accounts.managed());
        let entry = registry.get(&id).unwrap();
        assert_eq!(entry.name, "Side project");
        assert_eq!(entry.shared.len(), 4);
        assert!(entry.created_at_ms > 0);
        assert!(accounts.add("side project", "green", None).is_err());
        assert!(accounts.add("Other", "red", None).is_err());
        assert!(
            accounts
                .add("Other", "green", Some(vec!["keys".into()]))
                .is_err()
        );
        // Nothing shared: no links, no servers copied.
        let bare = accounts.add("Bare", "orange", Some(vec![])).unwrap();
        let bare_dir = home.paths.account_dir(&bare);
        assert!(std::fs::read_dir(&bare_dir).unwrap().next().is_none());
    }

    #[test]
    fn a_folder_left_behind_is_never_reused() {
        let home = Home::new("leftover");
        std::fs::create_dir_all(home.paths.root.join("personal")).unwrap();
        let accounts = home.accounts();
        assert_eq!(
            accounts.add("Personal", "green", Some(vec![])).unwrap(),
            "personal-2"
        );
    }

    #[test]
    fn updating_changes_links_and_names() {
        let home = Home::new("update");
        let claude = &home.paths.claude_home;
        std::fs::create_dir_all(claude.join("projects")).unwrap();
        std::fs::create_dir_all(claude.join("skills")).unwrap();
        let accounts = home.accounts();
        let id = accounts.add("Personal", "green", None).unwrap();
        let dir = home.paths.account_dir(&id);
        accounts
            .update(
                &id,
                Some("Home"),
                Some("pink"),
                Some(vec!["extensions".into()]),
            )
            .unwrap();
        assert!(std::fs::symlink_metadata(dir.join("projects")).is_err());
        assert!(std::fs::symlink_metadata(dir.join("skills")).is_ok());
        let registry = accounts.registry();
        let entry = registry.get(&id).unwrap();
        assert_eq!(
            (entry.name.as_str(), entry.color.as_str()),
            ("Home", "pink")
        );
        assert_eq!(entry.shared, vec!["extensions"]);
        accounts
            .update("default", Some("Work"), Some("blue"), None)
            .unwrap();
        assert_eq!(accounts.registry().accounts[0].name, "Work");
        // default has a folder of its own now (G2): what it shares changes.
        accounts
            .update("default", None, None, Some(vec!["settings".into()]))
            .unwrap();
        assert_eq!(accounts.registry().accounts[0].shared, vec!["settings"]);
        assert!(
            accounts
                .update("default", Some("home"), None, None)
                .is_err()
        );
        assert!(accounts.update("nobody", Some("x"), None, None).is_err());
    }

    #[test]
    fn removing_refuses_default_the_global_and_busy_folders() {
        let home = Home::new("remove");
        std::fs::create_dir_all(home.paths.claude_home.join("projects")).unwrap();
        std::fs::write(home.paths.claude_home.join("projects/keep"), "").unwrap();
        let accounts = home.accounts();
        let id = accounts.add("Personal", "green", None).unwrap();
        let dir = home.paths.account_dir(&id);
        assert!(accounts.remove("default", false, |_| Ok(())).is_err());
        accounts
            .update_registry(|registry| {
                registry.global = id.clone();
                Ok(())
            })
            .unwrap();
        assert_eq!(
            accounts.remove(&id, false, |_| Ok(())),
            Err("It is the default account: make another account the default first.".into())
        );
        accounts
            .update_registry(|registry| {
                registry.global = DEFAULT.into();
                Ok(())
            })
            .unwrap();
        let busy = |folder: &Path| Err(format!("{} is in use", folder.display()));
        assert_eq!(
            accounts.remove(&id, true, busy),
            Err(format!("{} is in use", dir.display()))
        );
        assert!(dir.is_dir());
        accounts.remove(&id, true, |_| Ok(())).unwrap();
        assert!(!dir.exists());
        assert!(home.paths.claude_home.join("projects/keep").exists());
        assert!(!accounts.registry().has(&id));
        assert!(accounts.remove(&id, false, |_| Ok(())).is_err());
        // Without delete_files the folder stays.
        let other = accounts.add("Other", "pink", None).unwrap();
        accounts.remove(&other, false, busy).unwrap();
        assert!(home.paths.account_dir(&other).is_dir());
    }

    #[test]
    fn logins_run_on_the_slot_or_the_account_folder() {
        use crate::model::LoginBrowser;
        let home = Home::new("login");
        let accounts = home.accounts();
        // The global account signs in on the slot (G10).
        let plan = accounts.login_plan("default", LoginBrowser::None).unwrap();
        assert_eq!(plan.config_dir, None);
        assert_eq!(plan.home, home.paths.home);
        assert_eq!(plan.account, "default");
        let id = accounts.add("Personal", "green", Some(vec![])).unwrap();
        let dir = home.paths.account_dir(&id);
        std::fs::remove_dir(&dir).unwrap();
        let plan = accounts.login_plan(&id, LoginBrowser::Host).unwrap();
        assert_eq!(plan.config_dir.as_deref(), Some(dir.as_path()));
        assert_eq!(plan.browser, LoginBrowser::Host);
        assert_eq!(plan.email, None, "signed out: no email yet");
        assert!(dir.is_dir(), "made again");
        assert!(accounts.login_plan("nobody", LoginBrowser::None).is_err());
    }

    #[test]
    fn relinking_picks_up_new_items() {
        let home = Home::new("relink");
        let accounts = home.accounts();
        let id = accounts.add("Personal", "green", None).unwrap();
        let dir = home.paths.account_dir(&id);
        assert!(std::fs::symlink_metadata(dir.join("plans")).is_err());
        std::fs::create_dir_all(home.paths.claude_home.join("plans")).unwrap();
        accounts.relink_all();
        assert!(std::fs::symlink_metadata(dir.join("plans")).is_ok());
    }

    #[test]
    fn an_account_that_may_hold_a_sign_in_stays_when_asked_so() {
        let home = Home::new("signed-out");
        let accounts = home.accounts();
        let id = accounts.add("Personal", "green", Some(vec![])).unwrap();
        let dir = home.paths.account_dir(&id);
        let store = dir.join(".credentials.json");
        let code = |refused: Result<(), String>| {
            let error: serde_json::Value = serde_json::from_str(&refused.unwrap_err()).unwrap();
            assert!(error["message"].as_str().is_some_and(|m| !m.is_empty()));
            error["code"].as_str().unwrap().to_string()
        };
        for delete_files in [false, true] {
            let refused = |why: &str| {
                let refused = accounts.remove_if_signed_out(&id, delete_files, |_| Ok(()));
                assert_eq!(code(refused), why);
                assert!(accounts.registry().has(&id) && dir.is_dir());
            };
            // Read as it is now, not as it was last loaded.
            home.sign_in(&dir, "at-personal", u64::MAX);
            refused("signed_in");
            for odd in [
                "{",
                "[]",
                r#"{"claudeAiOauth":"at-personal"}"#,
                // Kept in a way of some other version.
                r#"{"claudeAiOauth":{"vault":"at-personal"}}"#,
                r#"{"claudeAiOauth":null,"signIn":{"tokens":["at-personal"]}}"#,
                r#"{"claudeAiOauthV2":{"accessToken":"at-personal"},"mcpOAuth":{}}"#,
            ] {
                std::fs::write(&store, odd).unwrap();
                refused("unreadable");
            }
            std::fs::remove_file(&store).unwrap();
            // A sign-in from the app, starting.
            let starting = accounts.logins.reserve("l1", &id, false);
            refused("signing_in");
            drop(starting);
            // One on ~/.claude may turn out to be for any account.
            let on_slot = accounts.logins.reserve("l2", "default", true);
            refused("signing_in");
            drop(on_slot);
        }
        // A Claude Code saving its sign-in there: waited for, then seen.
        let saving = accounts
            .stores()
            .unwrap()
            .lock_place(&Place::Folder(id.clone()), Instant::now())
            .unwrap();
        let refused = std::thread::scope(|scope| {
            let removing = scope.spawn(|| accounts.remove_if_signed_out(&id, true, |_| Ok(())));
            std::thread::sleep(Duration::from_millis(100));
            home.sign_in(&dir, "at-personal", u64::MAX);
            drop(saving);
            removing.join().unwrap()
        });
        assert_eq!(code(refused), "signed_in");
        assert!(store.is_file());
        // What the caller of `remove` decides stays its own to decide, and
        // the other refusals stay as they are.
        assert_eq!(
            accounts.remove_if_signed_out("nobody", true, |_| Ok(())),
            Err(no_account("nobody"))
        );
        accounts.remove(&id, false, |_| Ok(())).unwrap();

        // Signed out: never signed in, cleared by Claude Code after a
        // refusal, or its folder gone.
        let other = accounts.add("Studio", "blue", Some(vec![])).unwrap();
        accounts
            .remove_if_signed_out(&other, true, |_| Ok(()))
            .unwrap();
        assert!(!accounts.registry().has(&other));
        assert!(!home.paths.account_dir(&other).exists());
        for cleared in [
            r#"{"claudeAiOauth":{"accessToken":"","refreshToken":"","expiresAt":0},"mcpOAuth":{}}"#,
            r#"{"claudeAiOauth":{"accessToken":"","scopes":["user:inference"],"subscriptionType":"max"}}"#,
            "{}",
            r#"{"claudeAiOauth":{},"mcpOAuth":{}}"#,
            r#"{"claudeAiOauth":null,"version":2}"#,
        ] {
            let id = accounts.add("Team", "blue", Some(vec![])).unwrap();
            let store = home.paths.account_dir(&id).join(".credentials.json");
            std::fs::write(store, cleared).unwrap();
            accounts
                .remove_if_signed_out(&id, true, |_| Ok(()))
                .unwrap();
        }
        // A sign-in in another account's own folder is that one's.
        let elsewhere = accounts.add("Acme", "blue", Some(vec![])).unwrap();
        let signing = accounts.logins.reserve("l3", "someone", false);
        accounts
            .remove_if_signed_out(&elsewhere, true, |_| Ok(()))
            .unwrap();
        drop(signing);
        let gone = accounts.add("Client", "blue", Some(vec![])).unwrap();
        std::fs::remove_dir_all(home.paths.account_dir(&gone)).unwrap();
        accounts
            .remove_if_signed_out(&gone, true, |_| Ok(()))
            .unwrap();
        assert!(!home.paths.account_dir(&gone).exists());
    }
}
