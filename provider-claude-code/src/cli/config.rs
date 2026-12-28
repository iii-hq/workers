//! Where things are, and the switches of the `harness` block of the
//! worker's `config.yaml`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::cli::models::effort::LEVELS;

/// The harness's namespace, which is also its harness id (harness rule H14).
pub const NS: &str = "claude-code";
/// The name the Chat shows for this harness.
pub const NAME: &str = "Claude Code";
/// The provider the Chat files these models and replies under: the
/// provider's own id, so the Chat's Claude Code account controls (the
/// account row, the usage footer, the limit card) apply to them.
pub const PROVIDER: &str = crate::PROVIDER_ID;
/// This worker's name, as the catalogue entry's `worker` reports it.
pub const WORKER: &str = "provider-claude-code";
/// The stream proxy's default port.
pub const DEFAULT_PROXY_PORT: u16 = 47392;

/// The `harness` block of `config.yaml`. Every key is optional; an unknown
/// one (a typo) makes the file unreadable, which turns the harness off
/// rather than running it with the defaults.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct HarnessFile {
    /// Off: the worker is only the llm-router provider.
    pub enabled: Option<bool>,
    /// The `claude` the harness runs (default `~/.local/bin/claude`).
    pub claude: Option<String>,
    /// More arguments for every `claude --bg`.
    pub claude_args: Option<Vec<String>>,
    /// Claude Code's configuration folder (default `~/.claude`); when set,
    /// `claude` runs with `CLAUDE_CONFIG_DIR` naming it.
    pub config_dir: Option<String>,
    /// The harness's own folder: conversations, hook socket, settings,
    /// certificates (default `~/.local/state/provider-claude-code`).
    pub state_dir: Option<String>,
    /// Replies token by token, through the stream proxy (default on). Off,
    /// the Chat gets whole blocks and no account other than the global one
    /// can run a conversation.
    pub stream: Option<bool>,
    pub proxy_port: Option<u16>,
    /// Whether the Chat's own `/compact` reaches the harness (on unless `false`).
    pub compact: Option<bool>,
    /// Logs every API request the proxy sees (no header, body or token).
    pub debug: Option<bool>,
    /// Whether sessions get the engine's address (`III_URL`) and a note on
    /// calling iii functions with `iii call` (on unless `false`).
    pub iii_cli: Option<bool>,
    /// How permission cards read requests.
    pub permissions: Option<PermissionsFile>,
    /// Models of the person's own, beside the ones Claude Code reports.
    pub models: Option<Vec<OwnModel>>,
}

/// A model of `harness.models`. One with the id of a reported model takes
/// its place in the picker; what it leaves out stays as reported.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct OwnModel {
    /// What `claude --model` takes.
    pub id: String,
    /// The name in the picker (default: the id).
    #[serde(default)]
    pub display_name: Option<String>,
    /// The efforts to choose from, of `claude --effort`'s; `[]` for none.
    #[serde(default)]
    pub efforts: Option<Vec<String>>,
}

impl OwnModel {
    fn checked(&self) -> Result<Self> {
        let id = self.id.trim().to_string();
        anyhow::ensure!(!id.is_empty(), "harness.models: a model has no id");
        if let Some(efforts) = &self.efforts {
            for effort in efforts {
                anyhow::ensure!(
                    LEVELS.contains(&effort.as_str()),
                    "harness.models: {id} names the effort {effort:?}; Claude Code has {}",
                    LEVELS.join(", ")
                );
            }
        }
        let name = self.display_name.as_deref().map(str::trim);
        Ok(Self {
            id,
            display_name: name.filter(|n| !n.is_empty()).map(str::to_string),
            efforts: self.efforts.clone(),
        })
    }
}

/// The `harness.permissions` block.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionsFile {
    /// Parts of an MCP tool's name that mark it as reading what other people
    /// wrote (`others_content`, permission-requests O7); replaces the default list.
    pub others_content_patterns: Option<Vec<String>>,
}

/// The default `harness.permissions.others_content_patterns`.
pub const OTHERS_CONTENT: [&str; 10] = [
    "comment", "message", "mail", "inbox", "chat", "issue", "ticket", "thread", "channel", "review",
];

/// The parts of `config.yaml` this worker reads.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FileConfig {
    #[serde(default)]
    pub harness: Option<HarnessFile>,
    /// Anything else, which the worker ignores (and warns about).
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl FileConfig {
    /// `config.yaml`'s contents; empty or comment-only contents are no keys.
    pub fn parse(contents: &str) -> Result<Self> {
        let value: Option<serde_json::Value> =
            serde_yaml_ng::from_str(contents).context("config.yaml is not YAML")?;
        match value {
            None | Some(serde_json::Value::Null) => Ok(Self::default()),
            Some(value) => serde_json::from_value(value).context("config.yaml"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    /// The `claude` the worker runs.
    pub claude_bin: PathBuf,
    /// More arguments for every `claude --bg`.
    pub claude_args: Vec<String>,
    /// Claude Code's configuration folder (transcripts, settings, login).
    pub config_dir: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for `claude`, when the configuration names a folder.
    pub config_dir_env: Option<PathBuf>,
    /// The worker's own folder: sessions, hook socket, settings, certificates.
    pub state_dir: PathBuf,
    /// Whether the Chat gets replies token by token (the stream proxy).
    pub stream: bool,
    pub proxy_port: u16,
    /// Whether the Chat's own `/compact` reaches this worker (`capabilities.compact`): on
    /// unless the file says `compact: false`.
    pub compact: bool,
    pub debug: bool,
    /// MCP tool name parts that read what other people wrote.
    pub others_content: Vec<String>,
    /// The engine address sessions get as `III_URL`, with the note on
    /// calling iii functions; none, neither (`harness_config` in `main.rs`).
    pub engine_url: Option<String>,
    /// The person's own models, for the picker.
    pub models: Vec<OwnModel>,
}

/// `~/…` against `home`; anything else as it is.
fn expand(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if path == "~" => home.to_path_buf(),
        None => PathBuf::from(path),
    }
}

impl Config {
    /// The harness's configuration, or `None` when the block turns it off.
    pub fn from_file(file: &HarnessFile) -> Result<Option<Self>> {
        if file.enabled == Some(false) {
            return Ok(None);
        }
        let home = home_dir().context("HOME is not set")?;
        let path = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| expand(v, &home))
        };
        let config_dir_env = path(&file.config_dir);
        Ok(Some(Self {
            claude_bin: path(&file.claude).unwrap_or_else(|| home.join(".local/bin/claude")),
            claude_args: file.claude_args.clone().unwrap_or_default(),
            config_dir: config_dir_env
                .clone()
                .unwrap_or_else(|| home.join(".claude")),
            config_dir_env,
            state_dir: path(&file.state_dir)
                .unwrap_or_else(|| home.join(".local/state/provider-claude-code")),
            stream: file.stream != Some(false),
            proxy_port: file.proxy_port.unwrap_or(DEFAULT_PROXY_PORT),
            compact: file.compact != Some(false),
            debug: file.debug == Some(true),
            others_content: file
                .permissions
                .as_ref()
                .and_then(|p| p.others_content_patterns.clone())
                .unwrap_or_else(|| OTHERS_CONTENT.iter().map(|p| p.to_string()).collect()),
            engine_url: None,
            models: file
                .models
                .iter()
                .flatten()
                .map(OwnModel::checked)
                .collect::<Result<_>>()?,
        }))
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir.join("sessions.json")
    }
    pub fn hook_socket(&self) -> PathBuf {
        self.state_dir.join("hook.sock")
    }
    /// The settings of the conversations started before each had its own
    /// ([`Self::conversation_settings_file`]): their daemon starts them
    /// again on this file until the worker does (`Launch::own_settings`).
    pub fn settings_file(&self) -> PathBuf {
        self.state_dir.join("claude-settings.json")
    }
    /// The same, for those an iii agent started as its sub-agents
    /// (`delegated.rs`).
    pub fn delegated_settings_file(&self) -> PathBuf {
        self.state_dir.join("claude-settings-delegated.json")
    }
    /// The settings the conversation `id` starts with. Its name is the id's
    /// own, or its hash when the id could name another file, or another
    /// conversation's.
    pub fn conversation_settings_file(&self, id: &str) -> PathBuf {
        let plain = !id.is_empty()
            && id.len() <= 100
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        let name = if plain {
            id.to_string()
        } else {
            use sha2::{Digest, Sha256};
            format!("~{:x}", Sha256::digest(id.as_bytes()))
        };
        self.state_dir
            .join("claude-settings")
            .join(format!("{name}.json"))
    }
    pub fn attach_dir(&self) -> PathBuf {
        self.state_dir.join("attachments")
    }
    /// Claude Code's folder for its sessions' scratchpads. Tests have one of
    /// their own: the person's has the sessions running on this computer.
    pub fn claude_tmp(&self) -> PathBuf {
        if cfg!(test) {
            return self.state_dir.join("tmp");
        }
        // SAFETY: getuid has no preconditions and cannot fail.
        let uid = unsafe { libc::getuid() };
        PathBuf::from(format!("/tmp/claude-{uid}"))
    }
    pub fn tls_dir(&self) -> PathBuf {
        self.state_dir.join("tls")
    }

    /// This configuration with Claude Code on `folder`, a Claude Code
    /// account's folder (`CLAUDE_CONFIG_DIR` names it), or on the worker's
    /// own for `None` (`harness.config_dir`, else `~/.claude` with
    /// `CLAUDE_CONFIG_DIR` unset). Every `claude` a conversation runs, and
    /// every file of Claude Code's the worker reads for it, goes through
    /// the configuration of its folder (`folder.rs`).
    pub fn on(&self, folder: Option<&Path>) -> Config {
        let mut config = self.clone();
        if let Some(folder) = folder {
            config.config_dir = folder.to_path_buf();
            config.config_dir_env = Some(folder.to_path_buf());
        }
        config
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The environment `claude` commands get: the person's, without any variable
/// an Agent SDK session set (a `claude` that inherits CLAUDE_CODE_ENTRYPOINT
/// and the like runs as an SDK session itself).
pub fn clean_env(config: &Config) -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "DBUS_SESSION_BUS_ADDRESS",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "SSH_AUTH_SOCK",
        // A root worker in a container that says it is one: Claude Code
        // takes --dangerously-skip-permissions as root only then (`skip.rs`).
        "IS_SANDBOX",
    ];
    let mut env: Vec<(String, String)> = KEEP
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
        .collect();
    let local_bin = home_dir()
        .map(|h| h.join(".local/bin").to_string_lossy().into_owned())
        .unwrap_or_default();
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let mut parts = vec![local_bin.clone()];
    parts.extend(
        path.split(':')
            .filter(|p| !p.is_empty() && *p != local_bin)
            .map(str::to_string),
    );
    env.push(("PATH".into(), parts.join(":")));
    env.push(("TERM".into(), "xterm-256color".into()));
    env.push(("COLORTERM".into(), "truecolor".into()));
    if let Some(dir) = &config.config_dir_env {
        env.push((
            "CLAUDE_CONFIG_DIR".into(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_runs_the_harness_with_its_defaults() {
        let file = FileConfig::parse("# nothing here\n").unwrap();
        assert!(file.other.is_empty());
        let config = Config::from_file(&file.harness.unwrap_or_default())
            .unwrap()
            .unwrap();
        assert!(config.stream);
        // The Chat's /compact reaches Claude Code unless the file turns it off.
        assert!(config.compact);
        assert_eq!(config.proxy_port, DEFAULT_PROXY_PORT);
        assert!(config.config_dir.ends_with(".claude"));
        assert!(config.config_dir_env.is_none());
        assert!(
            config
                .state_dir
                .ends_with(".local/state/provider-claude-code")
        );
    }

    #[test]
    fn the_harness_block_sets_its_keys_and_other_keys_are_kept_apart() {
        let file = FileConfig::parse(
            "api_url: https://example.com\nharness:\n  claude: ~/bin/claude\n  claude_args: [\"--permission-mode\", \"manual\"]\n  state_dir: /tmp/cc\n  proxy_port: 47400\n  stream: false\n  compact: false\n",
        )
        .unwrap();
        assert!(file.other.contains_key("api_url"));
        let config = Config::from_file(file.harness.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert!(config.claude_bin.ends_with("bin/claude"));
        assert!(!config.claude_bin.starts_with("~"));
        assert_eq!(config.claude_args, ["--permission-mode", "manual"]);
        assert_eq!(config.state_dir, PathBuf::from("/tmp/cc"));
        assert_eq!(config.proxy_port, 47400);
        assert!(!config.stream);
        assert!(!config.compact);
    }

    #[test]
    fn the_shipped_config_runs_the_harness_with_no_other_keys() {
        let file = FileConfig::parse(include_str!("../../config.yaml")).unwrap();
        assert!(file.other.is_empty());
        assert_eq!(file.harness.as_ref().unwrap().enabled, Some(true));
        assert!(Config::from_file(&file.harness.unwrap()).unwrap().is_some());
    }

    #[test]
    fn own_models_are_read_and_a_wrong_one_is_refused() {
        let config = |models: &str| {
            let file = FileConfig::parse(&format!("harness:\n  models: {models}\n"))?;
            Config::from_file(&file.harness.unwrap()).map(|c| c.unwrap().models)
        };
        let models = config(
            r#"[{ id: " acme/large ", display_name: Large, efforts: [low, max] }, { id: acme/small }]"#,
        )
        .unwrap();
        assert_eq!(models[0].id, "acme/large");
        assert_eq!(models[0].display_name.as_deref(), Some("Large"));
        assert_eq!(models[0].efforts.as_ref().unwrap(), &["low", "max"]);
        assert_eq!(
            (&models[1].display_name, &models[1].efforts),
            (&None, &None)
        );
        for wrong in [
            r#"[{ id: "" }]"#,
            "[{ display_name: Large }]",
            "[{ id: a, effort: [low] }]",
            "[{ id: a, efforts: [hihg] }]",
        ] {
            assert!(config(wrong).is_err(), "{wrong}");
        }
    }

    fn config_dir_var(config: &Config) -> Option<String> {
        clean_env(config)
            .into_iter()
            .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .map(|(_, v)| v)
    }

    #[test]
    fn claude_runs_on_an_accounts_folder_or_on_the_workers_own() {
        let file = FileConfig::parse("harness:\n  state_dir: /tmp/cc\n").unwrap();
        let config = Config::from_file(file.harness.as_ref().unwrap())
            .unwrap()
            .unwrap();
        // The worker's own: ~/.claude, with CLAUDE_CONFIG_DIR unset (set, it
        // would keep .claude.json inside the folder).
        assert_eq!(config_dir_var(&config.on(None)), None);
        assert!(config.on(None).config_dir.ends_with(".claude"));
        // An account's folder: named, and read for its transcripts.
        let work = Path::new("/home/dev/.local/share/iii/claude-accounts/work");
        let on_work = config.on(Some(work));
        assert_eq!(on_work.config_dir, work);
        assert_eq!(
            config_dir_var(&on_work).as_deref(),
            Some(work.to_str().unwrap())
        );
        // Nothing else changes.
        assert_eq!(on_work.state_dir, config.state_dir);
        assert_eq!(on_work.settings_file(), config.settings_file());

        // A configured folder is the worker's own; an account's still wins.
        let file = FileConfig::parse("harness:\n  config_dir: /srv/claude\n  state_dir: /tmp/cc\n")
            .unwrap();
        let config = Config::from_file(file.harness.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            config_dir_var(&config.on(None)).as_deref(),
            Some("/srv/claude")
        );
        assert_eq!(
            config_dir_var(&config.on(Some(work))).as_deref(),
            Some(work.to_str().unwrap())
        );
    }

    #[test]
    fn enabled_false_turns_the_harness_off_and_unknown_keys_are_refused() {
        let file = FileConfig::parse("harness:\n  enabled: false\n").unwrap();
        assert!(
            Config::from_file(file.harness.as_ref().unwrap())
                .unwrap()
                .is_none()
        );
        assert!(FileConfig::parse("harness:\n  colour: blue\n").is_err());
    }
}
