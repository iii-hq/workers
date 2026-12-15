//! The `secrets` configuration entry: where the vault lives, optionally where
//! the key file lives, and which env file the env store uses. All are paths,
//! never key material, so the entry is safe in the committed `./config`
//! folder. Each Compose namespace has its own entry, so environments and
//! namespaces can each point at their own env file.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CONFIG_ID: &str = "secrets";
pub const CONFIG_NAME: &str = "Secrets";
pub const CONFIG_DESCRIPTION: &str = "Where the encrypted vault lives, optionally the master key file (which must live outside the project), and the env file env:// references read.";
pub const DEFAULT_DATA_DIR: &str = "data/secrets";
pub const DEFAULT_ENV_FILE: &str = ".env";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct SecretsConfig {
    /// Folder holding vault.json. Relative paths resolve against the Compose
    /// project directory (III_COMPOSE_DIR), whose data/ tree is gitignored.
    pub data_dir: String,
    /// Master key file. Null keeps ~/.config/iii/secrets/<vault_id>.key
    /// (XDG_CONFIG_HOME respected). Must be absolute or ~/ and outside the
    /// project. Ignored when III_SECRETS_KEY is set.
    pub key_file: Option<String>,
    /// The env file env://NAME references read and the console writes to,
    /// e.g. `.env.staging` for one environment or namespace. Relative paths
    /// resolve against the Compose project directory (III_COMPOSE_DIR).
    pub env_file: String,
    /// Where new vault secrets keep their values: absent or `provider: file`
    /// encrypts them in vault.json; `provider: worker` with `worker` keeps
    /// them in that worker (`<worker>::secrets::put`, `get`, `delete`). A
    /// secret stays where it was created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<crate::backend::BackendConfig>,
}

impl Default for SecretsConfig {
    fn default() -> Self {
        Self {
            data_dir: iii_worker_paths::default_path(DEFAULT_DATA_DIR),
            key_file: None,
            env_file: DEFAULT_ENV_FILE.to_owned(),
            backend: None,
        }
    }
}

impl SecretsConfig {
    /// Parse a stored value. Blank strings fall back to the defaults; a value
    /// of the wrong shape is an error (the vault location must never change
    /// silently).
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let mut config: Self = serde_json::from_value(value.clone())
            .map_err(|_| "secrets configuration does not match its schema".to_owned())?;
        if config.data_dir.trim().is_empty() {
            config.data_dir = Self::default().data_dir;
        }
        config.env_file = match config.env_file.trim() {
            "" => DEFAULT_ENV_FILE.to_owned(),
            path => path.to_owned(),
        };
        config.key_file = config
            .key_file
            .map(|path| path.trim().to_owned())
            .filter(|path| !path.is_empty());
        if let Some(backend) = &config.backend {
            backend.target()?;
        }
        Ok(config)
    }

    /// The worker new vault secrets keep their values in, `None` for the
    /// vault. `from_json` has already refused an invalid `backend`.
    pub fn backend_target(&self) -> Option<crate::backend::Target> {
        self.backend
            .as_ref()
            .and_then(|backend| backend.target().ok().flatten())
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("secrets config serializes")
    }

    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("secrets schema serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_the_manifest() {
        assert_eq!(
            SecretsConfig::default().to_json(),
            json!({"data_dir":"data/secrets","key_file":null,"env_file":".env"})
        );
    }

    #[test]
    fn blanks_fall_back_and_bad_shapes_fail() {
        let config =
            SecretsConfig::from_json(&json!({"data_dir":" ","key_file":"  ","env_file":" "}))
                .unwrap();
        assert_eq!(config, SecretsConfig::default());
        let config = SecretsConfig::from_json(&json!({"env_file":" .env.staging "})).unwrap();
        assert_eq!(config.env_file, ".env.staging");
        let config = SecretsConfig::from_json(&json!({"key_file":"/keys/v.key"})).unwrap();
        assert_eq!(config.key_file.as_deref(), Some("/keys/v.key"));
        assert_eq!(config.data_dir, DEFAULT_DATA_DIR);
        assert!(SecretsConfig::from_json(&json!({"data_dir": 3})).is_err());
    }

    #[test]
    fn backend_is_optional_and_checked() {
        let config = SecretsConfig::from_json(&json!({})).unwrap();
        assert_eq!(
            (config.backend.clone(), config.backend_target()),
            (None, None)
        );
        assert!(
            config.to_json().get("backend").is_none(),
            "stock entries are unchanged"
        );
        let config = SecretsConfig::from_json(&json!({"backend": {"provider": "file"}})).unwrap();
        assert_eq!(config.backend_target(), None);
        let config = SecretsConfig::from_json(
            &json!({"backend": {"provider": "worker", "worker": "vault-keeper", "timeout_ms": 2000}}),
        )
        .unwrap();
        assert_eq!(
            config.backend_target(),
            Some(crate::backend::Target {
                worker: "vault-keeper".into(),
                timeout_ms: 2000
            })
        );
        for bad in [
            json!({"backend": {"provider": "worker", "worker": "a::b"}}),
            json!({"backend": {"provider": "worker", "worker": "iii-cli:vault"}}),
            json!({"backend": {"provider": "worker"}}),
            json!({"backend": {"provider": "worker", "worker": "w", "timeout_ms": 10}}),
            json!({"backend": {"provider": "cloud"}}),
            json!({"backend": {"provider": "file", "worker": "w"}}),
        ] {
            assert!(SecretsConfig::from_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn schema_describes_every_field() {
        let schema = SecretsConfig::schema();
        assert!(schema["properties"]["data_dir"].is_object());
        assert!(schema["properties"]["key_file"].is_object());
        assert!(schema["properties"]["env_file"].is_object());
    }
}
