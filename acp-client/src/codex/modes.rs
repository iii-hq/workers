//! The permission modes of a chat over the app server, under the ids and
//! names Codex's ACP adapter gives them, so that a mode picked in a chat, a
//! `mode` in the settings and the chat's permission mode mean the same here.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const PROFILE: &str = "permission-profile:";

#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    pub id: String,
    name: String,
    description: String,
    /// The sandbox by the name managed requirements use, none for a profile
    /// of the person's.
    sandbox: Option<&'static str>,
    /// What `turn/start` is told: who approves, and what a command may touch.
    pub settings: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Modes {
    all: Vec<Mode>,
    /// The person's own `sandbox_mode` and `default_permissions`.
    sandbox: Option<String>,
    profile: Option<String>,
    /// Their own `approval_policy` and `approvals_reviewer`; `null` when unset.
    policy: Value,
    reviewer: Value,
}

impl Modes {
    /// From what Codex answered to `config/read` and `configRequirements/read`
    /// for the chat's folder, `null` for one it did not answer, and from the
    /// permission `profiles` it lists there.
    pub fn read(config: &Value, profiles: &[Value], requirements: &Value, folder: &str) -> Modes {
        let config = &config["config"];
        // What Codex goes by in a project the person marked so. A thread
        // opened again doesn't tell it any more (tried with 0.179.0).
        let policy = match &config["approval_policy"] {
            Value::Null if is_untrusted(&config["projects"], folder) => json!("untrusted"),
            policy => policy.clone(),
        };
        let mut all = vec![
            preset(
                "read-only",
                "Read-only",
                "Requires approval to edit files and access the internet.",
                "read-only",
                ("on-request", "user"),
                json!({"type": "readOnly", "networkAccess": false}),
            ),
            preset(
                "workspace-write",
                "Workspace access",
                "Edit workspace files; ask before writing outside the workspace or accessing the network.",
                "workspace-write",
                ("on-request", "user"),
                workspace(&config["sandbox_workspace_write"]),
            ),
            preset(
                "agent",
                "Auto review",
                "Only ask for actions detected as potentially unsafe",
                "workspace-write",
                ("on-request", "auto_review"),
                workspace(&config["sandbox_workspace_write"]),
            ),
            preset(
                "agent-full-access",
                "Full access",
                "Unrestricted access to the internet and any file on your computer",
                "danger-full-access",
                ("never", "user"),
                json!({"type": "dangerFullAccess"}),
            ),
        ];
        all.extend(profiles.iter().filter_map(profile));
        let limits = &requirements["requirements"];
        let allowed: Vec<Mode> = (all.iter())
            .filter(|mode| mode.is_allowed(limits))
            .cloned()
            .collect();
        // Codex refuses each of them then, and says why.
        if !allowed.is_empty() {
            all = allowed;
        }
        let own = |key: &str| config[key].as_str().map(str::to_string);
        Modes {
            all,
            sandbox: own("sandbox_mode"),
            profile: own("default_permissions"),
            policy,
            reviewer: config["approvals_reviewer"].clone(),
        }
    }

    /// The mode a chat starts in, from the thread Codex `opened`: the one
    /// `initial` names, which the agent's environment has, else the one that
    /// comes closest to the person's own settings. Never one that asks less
    /// than those do, nor one in which a model decides where they leave it to
    /// a person. What they set wins over what `opened` says: a thread opened
    /// again tells what its last turn ran with (tried with 0.179.0).
    pub fn start(&mut self, opened: &Value, initial: Option<&str>) -> String {
        let set = |own: &Value, told: &str| match own.is_null() {
            true => opened[told].clone(),
            false => own.clone(),
        };
        let policy = set(&self.policy, "approvalPolicy");
        let reviewer = set(&self.reviewer, "approvalsReviewer");
        if policy == "untrusted" {
            self.ask_for_the_untrusted();
        }
        let known = |id: &str| self.all.iter().any(|mode| mode.id == id);
        if let Some(named) = initial.filter(|id| known(id)) {
            return named.into();
        }
        let profile = self.profile.as_deref().unwrap_or_default();
        let sandbox = match (profile, self.sandbox.as_deref()) {
            (":read-only", _) => "read-only",
            (":workspace", _) => "workspace-write",
            (":danger-full-access", _) => "danger-full-access",
            ("", sandbox) => sandbox.unwrap_or("workspace-write"),
            // One of the person's. Without it nobody knows what it allows.
            (own, _) => {
                let own = format!("{PROFILE}{own}");
                return if known(&own) { own } else { self.strictest() };
            }
        };
        let wanted = match sandbox {
            "read-only" => return self.strictest(),
            "danger-full-access" if policy == "never" => "agent-full-access",
            "workspace-write" if policy == "on-request" && reviewer == "auto_review" => "agent",
            _ => "workspace-write",
        };
        match known(wanted) {
            true => wanted.into(),
            false if known("workspace-write") => "workspace-write".into(),
            false => self.strictest(),
        }
    }

    /// Who is asked for each command Codex doesn't trust, by their settings or
    /// for this project, stays so in every mode that asks a person.
    fn ask_for_the_untrusted(&mut self) {
        for mode in &mut self.all {
            let asks_a_person = mode.settings["approvalsReviewer"] == "user"
                && mode.settings["approvalPolicy"] == "on-request";
            if asks_a_person {
                mode.settings["approvalPolicy"] = json!("untrusted");
            }
        }
    }

    /// Read-only, else the first there is: they are listed by strictness.
    fn strictest(&self) -> String {
        self.all[0].id.clone()
    }

    pub fn find(&self, id: &str) -> Option<&Mode> {
        self.all.iter().find(|mode| mode.id == id)
    }

    /// The `mode` option of the session, `current` picked.
    pub fn option(&self, current: &str) -> Value {
        let options: Vec<Value> = (self.all.iter())
            .map(|m| json!({"value": m.id, "name": m.name, "description": m.description}))
            .collect();
        json!({
            "configId": "mode",
            "name": "Mode",
            "description": "Approval and sandboxing preset for the session",
            "category": "mode",
            "type": "select",
            "currentValue": current,
            "options": options,
        })
    }
}

impl Mode {
    /// Whether an organisation's requirements let Codex run it.
    fn is_allowed(&self, limits: &Value) -> bool {
        let allows = |key: &str, value: &Value| match limits[key].as_array() {
            Some(allowed) => value.is_null() || allowed.contains(value),
            None => true,
        };
        allows("allowedApprovalPolicies", &self.settings["approvalPolicy"])
            && allows(
                "allowedApprovalsReviewers",
                &self.settings["approvalsReviewer"],
            )
            && allows("allowedSandboxModes", &json!(self.sandbox))
    }
}

fn preset(
    id: &str,
    name: &str,
    description: &str,
    sandbox: &'static str,
    (policy, reviewer): (&str, &str),
    access: Value,
) -> Mode {
    Mode {
        id: id.into(),
        name: name.into(),
        description: description.into(),
        sandbox: Some(sandbox),
        settings: json!({
            "approvalPolicy": policy,
            "approvalsReviewer": reviewer,
            "sandboxPolicy": access,
        }),
    }
}

/// A permission profile the person wrote; Codex's own begin with `:` and are
/// the presets.
fn profile(row: &Value) -> Option<Mode> {
    let id = row["id"].as_str().filter(|id| !id.starts_with(':'))?;
    let described = row["description"].as_str().map(str::to_string);
    (row["allowed"] != false).then(|| Mode {
        id: format!("{PROFILE}{id}"),
        name: id.into(),
        description: described.unwrap_or_else(|| format!("Use the {id} Codex permission profile.")),
        sandbox: None,
        settings: json!({
            "approvalPolicy": "on-request",
            "approvalsReviewer": "user",
            "permissions": id,
        }),
    })
}

/// Whether the person marked `folder` as untrusted. What is said of the folder
/// itself counts; else it is when its Git project is, or the one that is a
/// worktree of. A folder further up says nothing about it.
fn is_untrusted(projects: &Value, folder: &str) -> bool {
    let folder = Path::new(folder);
    // Codex lists them by their real paths.
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.into());
    if let Some(own) = trust(projects, &real).or_else(|| trust(projects, folder)) {
        return own == "untrusted";
    }
    let top = git_top(&real);
    let main = top.and_then(main_project);
    // By the path as given too, for one the person wrote down themselves.
    let around = [top, git_top(folder), main.as_deref()];
    let around = around.into_iter().flatten();
    around
        .filter_map(|at| trust(projects, at))
        .any(|level| level == "untrusted")
}

fn trust<'a>(projects: &'a Value, place: &Path) -> Option<&'a str> {
    projects.get(place.to_str()?)?["trust_level"].as_str()
}

fn git_top(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|at| at.join(".git").exists())
}

/// The project `top` is a Git worktree of.
fn main_project(top: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(top.join(".git")).ok()?;
    let record = std::fs::canonicalize(top.join(link.strip_prefix("gitdir:")?.trim())).ok()?;
    // A bare repository's own folder can have any name.
    let is_worktree = record.parent()?.ends_with("worktrees");
    let main = record.ancestors().nth(3).filter(|_| is_worktree)?;
    Some(main.into())
}

/// The workspace sandbox, narrowed as far as the person's own settings do.
/// Their `network_access` and `writable_roots` would widen it, and the mode
/// asks for both. The roots are taken out as the thread is opened.
fn workspace(own: &Value) -> Value {
    let on = |key: &str| own[key].as_bool().unwrap_or(false);
    json!({
        "type": "workspaceWrite",
        "writableRoots": [],
        "networkAccess": false,
        "excludeTmpdirEnvVar": on("exclude_tmpdir_env_var"),
        "excludeSlashTmp": on("exclude_slash_tmp"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(config: Value, profiles: Vec<Value>, requirements: Value) -> Modes {
        Modes::read(
            &json!({ "config": config }),
            &profiles,
            &json!({ "requirements": requirements }),
            "/work/project",
        )
    }

    /// A thread Codex opened, with who approves and when.
    fn opened(policy: &str, reviewer: &str) -> Value {
        json!({"approvalPolicy": policy, "approvalsReviewer": reviewer})
    }

    fn ids(modes: &Modes) -> Vec<&str> {
        modes.all.iter().map(|mode| mode.id.as_str()).collect()
    }

    /// Prevents: a chat that starts looser than the person set Codex up.
    #[test]
    fn a_chat_starts_as_the_persons_settings_have_it_and_never_looser() {
        let auto = || opened("on-request", "auto_review");
        let person = || opened("on-request", "user");
        let never = || opened("never", "user");
        for (config, opened, start) in [
            (json!({}), auto(), "agent"),
            (json!({}), person(), "workspace-write"),
            (json!({"sandbox_mode": "workspace-write"}), auto(), "agent"),
            // Codex would ask nobody there and do without.
            (json!({}), never(), "workspace-write"),
            (
                json!({}),
                opened("untrusted", "auto_review"),
                "workspace-write",
            ),
            // A granular policy is no text.
            (
                json!({}),
                json!({"approvalPolicy": {}, "approvalsReviewer": "auto_review"}),
                "workspace-write",
            ),
            (json!({}), Value::Null, "workspace-write"),
            (json!({"sandbox_mode": "read-only"}), auto(), "read-only"),
            (
                json!({"sandbox_mode": "danger-full-access"}),
                never(),
                "agent-full-access",
            ),
            // It asks for some things there, which Full access never does.
            (
                json!({"sandbox_mode": "danger-full-access"}),
                auto(),
                "workspace-write",
            ),
            (
                json!({"default_permissions": ":danger-full-access"}),
                never(),
                "agent-full-access",
            ),
            (
                json!({"default_permissions": ":read-only"}),
                auto(),
                "read-only",
            ),
            (
                json!({"default_permissions": ":workspace"}),
                auto(),
                "agent",
            ),
            (
                json!({"default_permissions": "locked"}),
                auto(),
                "permission-profile:locked",
            ),
            // Codex doesn't list it: it may have been a strict one.
            (json!({"default_permissions": "gone"}), auto(), "read-only"),
        ] {
            let profiles = vec![
                json!({"id": ":workspace", "allowed": true}),
                json!({"id": "locked", "allowed": true, "description": null}),
                json!({"id": "forbidden", "allowed": false}),
            ];
            let mut modes = read(config.clone(), profiles, Value::Null);
            assert_eq!(modes.start(&opened, None), start, "{config} {opened}");
            assert_eq!(ids(&modes).len(), 5);
        }
        let mut modes = read(json!({}), vec![], Value::Null);
        assert_eq!(modes.start(&auto(), Some("read-only")), "read-only");
        assert_eq!(modes.start(&auto(), Some("no-such-mode")), "agent");
    }

    /// By their own settings, or for a project they marked so.
    #[test]
    fn who_is_asked_for_every_untrusted_command_stays_so() {
        for (config, opened) in [
            (
                json!({"approval_policy": "untrusted"}),
                opened("on-request", "user"),
            ),
            (json!({}), opened("untrusted", "user")),
            // Opened again, it tells only what its last turn ran with.
            (
                json!({"projects": {
                    "/work": {"trust_level": "trusted"},
                    "/work/project": {"trust_level": "untrusted"},
                }}),
                opened("on-request", "auto_review"),
            ),
        ] {
            let mut modes = read(config, vec![json!({"id": "locked"})], Value::Null);
            assert_eq!(modes.start(&opened, None), "workspace-write");
            let policy = |id: &str| modes.find(id).unwrap().settings["approvalPolicy"].clone();
            for id in ["read-only", "workspace-write", "permission-profile:locked"] {
                assert_eq!(policy(id), "untrusted", "{id}");
            }
            assert_eq!(policy("agent"), "on-request");
            assert_eq!(policy("agent-full-access"), "never");
        }
    }

    /// One marked by the path of a link is found from that path.
    #[cfg(unix)]
    #[test]
    fn a_project_marked_by_the_path_of_a_link_is_found() {
        let root = tempfile::tempdir().unwrap();
        let link = root.path().join("link");
        std::fs::create_dir_all(root.path().join("real/.git")).unwrap();
        std::fs::create_dir(root.path().join("real/deep")).unwrap();
        std::os::unix::fs::symlink("real", &link).unwrap();
        let mut projects = json!({});
        projects[link.to_str().unwrap()] = json!({"trust_level": "untrusted"});
        assert!(is_untrusted(&projects, link.join("deep").to_str().unwrap()));
        let real = root.path().join("real/deep");
        assert!(!is_untrusted(&projects, real.to_str().unwrap()));
    }

    /// Prevents: an old thread that goes on looser than the person's settings,
    /// because its last turn ran so.
    #[test]
    fn what_a_person_set_wins_over_what_an_old_thread_ran_with() {
        let last = opened("on-request", "auto_review");
        for (config, start) in [
            (json!({"approvals_reviewer": "user"}), "workspace-write"),
            (json!({"approval_policy": "never"}), "workspace-write"),
            (
                json!({"approval_policy": {"granular": {}}}),
                "workspace-write",
            ),
            (json!({}), "agent"),
            (
                json!({"projects": {
                    "/work": {"trust_level": "untrusted"},
                    "/work/proj": {"trust_level": "untrusted"},
                }}),
                "agent",
            ),
        ] {
            let mut modes = read(config.clone(), vec![], Value::Null);
            assert_eq!(modes.start(&last, None), start, "{config}");
        }
        let full = json!({"sandbox_mode": "danger-full-access", "approval_policy": "on-request"});
        let mut modes = read(full, vec![], Value::Null);
        assert_eq!(
            modes.start(&opened("never", "user"), None),
            "workspace-write"
        );
    }

    #[test]
    fn requirements_take_modes_away_but_never_all() {
        let mut modes = read(
            json!({}),
            vec![],
            json!({"allowedApprovalsReviewers": ["user"],
                "allowedSandboxModes": ["read-only", "workspace-write"]}),
        );
        assert_eq!(ids(&modes), ["read-only", "workspace-write"]);
        let auto = opened("on-request", "auto_review");
        assert_eq!(modes.start(&auto, None), "workspace-write");
        let none = read(json!({}), vec![], json!({"allowedApprovalPolicies": []}));
        assert_eq!(ids(&none).len(), 4);
    }

    /// Prevents: a chat that asks first uses the network, or writes outside
    /// its folder, with no card.
    #[test]
    fn a_persons_settings_narrow_the_workspace_and_never_widen_it() {
        let own = json!({"sandbox_workspace_write": {
            "writable_roots": ["/more"],
            "network_access": true,
            "exclude_tmpdir_env_var": true,
            "exclude_slash_tmp": true,
        }});
        let modes = read(own, vec![], Value::Null);
        for id in ["workspace-write", "agent"] {
            assert_eq!(
                modes.find(id).unwrap().settings["sandboxPolicy"],
                json!({
                    "type": "workspaceWrite",
                    "writableRoots": [],
                    "networkAccess": false,
                    "excludeTmpdirEnvVar": true,
                    "excludeSlashTmp": true,
                }),
                "{id}"
            );
        }
        assert_eq!(
            modes.find("read-only").unwrap().settings["sandboxPolicy"],
            json!({"type": "readOnly", "networkAccess": false})
        );
    }

    #[test]
    fn a_profile_is_told_by_its_name_and_no_sandbox_beside_it() {
        let modes = read(json!({}), vec![json!({"id": "locked"})], Value::Null);
        let settings = &modes.find("permission-profile:locked").unwrap().settings;
        assert_eq!(settings["permissions"], "locked");
        assert!(settings.get("sandboxPolicy").is_none());
        let option = modes.option("agent");
        assert_eq!(option["currentValue"], "agent");
        assert_eq!(option["options"][4]["name"], "locked");
    }
}
