//! The manager token: proof that a call acts for the person.
//!
//! Changing any secret (`secrets::set`, `access`, `import`, and `delete` of
//! one the caller does not own) takes this token. A worker's name would not
//! do: it is what a connection says it is, several programs that act for the
//! person register no name, and a list of names in the configuration could be
//! rewritten with `configuration::set`, which any worker can call.
//!
//! The token is `III_SECRETS_MANAGER_TOKEN`, else the content of
//! `manager.token` in the directory that holds the key files (0600, outside
//! the project), created on first use. Whoever can read that file can read
//! the master key next to it, so the token gives nobody new power.
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::api::{KeySourceKind, ManagerInfo};
use crate::error::{SecretsError, codes};
use crate::fsutil;
use crate::secret::{REDACTED, SecretString};

pub const TOKEN_ENV: &str = "III_SECRETS_MANAGER_TOKEN";
pub const TOKEN_FILE: &str = "manager.token";
/// Marks a generated token, and keeps `iii call manager_token=...` from
/// reading one made of digits as a number.
const TOKEN_PREFIX: &str = "iiism_";
/// The shortest token accepted from the environment or an edited file.
const MIN_LEN: usize = 32;

/// Where the token comes from. Read on every check, so deleting the file
/// replaces the token without a restart.
#[derive(Clone, Default)]
pub struct ManagerToken {
    env: Option<Zeroizing<String>>,
    file: Option<PathBuf>,
}

impl fmt::Debug for ManagerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagerToken")
            .field("env", &self.env.as_ref().map(|_| REDACTED))
            .field("file", &self.file)
            .finish()
    }
}

impl ManagerToken {
    /// `env` wins over the file in `dir`; a blank `env` counts as unset.
    pub fn new(env: Option<String>, dir: Option<&Path>) -> Self {
        Self {
            env: env
                .map(|value| Zeroizing::new(value.trim().to_owned()))
                .filter(|value| !value.is_empty()),
            file: dir.map(|dir| dir.join(TOKEN_FILE)),
        }
    }

    /// Read `III_SECRETS_MANAGER_TOKEN` and remove it from this process's
    /// environment, so no child inherits it.
    ///
    /// # Safety
    /// The entire process must be single-threaded.
    pub unsafe fn take_env() -> Option<String> {
        let value = std::env::var(TOKEN_ENV).ok();
        // SAFETY: the caller guarantees the process is single-threaded.
        unsafe { std::env::remove_var(TOKEN_ENV) };
        value
    }

    /// What `secrets::status` says about it: never the token.
    pub fn info(&self) -> ManagerInfo {
        if self.env.is_some() {
            return ManagerInfo {
                token_source: KeySourceKind::Env,
                token_file: None,
            };
        }
        ManagerInfo {
            token_source: KeySourceKind::File,
            token_file: self.file.as_ref().map(|path| path.display().to_string()),
        }
    }

    /// The token in force, created when there is none yet.
    pub fn current(&self) -> Result<Zeroizing<String>, SecretsError> {
        if let Some(token) = &self.env {
            return usable(token.clone(), TOKEN_ENV);
        }
        let Some(path) = &self.file else {
            return Err(unavailable(format!(
                "there is no directory to keep it in; set {TOKEN_ENV}"
            )));
        };
        let shown = path.display().to_string();
        let failed = |error: io::Error| unavailable(format!("{shown}: {error}"));
        let token = match read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fsutil::create_private_exclusive(path, generate()?.as_bytes()).map_err(failed)?;
                read(path).map_err(failed)?
            }
            token => token.map_err(failed)?,
        };
        usable(token, &shown)
    }

    /// Whether `presented` is the token. No token is simply not a manager; a
    /// token this worker cannot check is an error.
    pub fn proves(&self, presented: Option<&SecretString>) -> Result<bool, SecretsError> {
        match presented {
            None => Ok(false),
            Some(presented) => Ok(same(presented.expose().trim(), &self.current()?)),
        }
    }

    /// How a person proves it, for the message of a refusal.
    pub fn hint(&self) -> String {
        let source = match (&self.env, &self.file) {
            (None, Some(path)) => format!("the content of {}", path.display()),
            _ => format!("the value of {TOKEN_ENV}"),
        };
        format!(
            "from the Console, update the ade worker; from a terminal, pass manager_token with {source}"
        )
    }
}

fn read(path: &Path) -> io::Result<Zeroizing<String>> {
    let text = Zeroizing::new(std::fs::read_to_string(path)?);
    fsutil::tighten(path, fsutil::FILE_MODE)?;
    Ok(Zeroizing::new(text.trim().to_owned()))
}

fn usable(token: Zeroizing<String>, origin: &str) -> Result<Zeroizing<String>, SecretsError> {
    if token.len() < MIN_LEN {
        return Err(unavailable(format!(
            "{origin} holds fewer than {MIN_LEN} characters"
        )));
    }
    Ok(token)
}

fn generate() -> Result<Zeroizing<String>, SecretsError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(&mut *bytes).map_err(|error| unavailable(error.to_string()))?;
    let mut token = Zeroizing::new(String::with_capacity(TOKEN_PREFIX.len() + 64));
    token.push_str(TOKEN_PREFIX);
    for byte in bytes.iter() {
        token.push_str(&format!("{byte:02x}"));
    }
    Ok(token)
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

fn unavailable(why: String) -> SecretsError {
    SecretsError::new(
        codes::SECRET_FORBIDDEN,
        format!("the manager token cannot be checked: {why}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM_ENV: &str = "a-token-from-the-environment-0123456789";

    fn token(text: &str) -> SecretString {
        SecretString::from(text)
    }

    #[test]
    fn the_file_is_created_once_private_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("iii/secrets");
        let manager = ManagerToken::new(None, Some(&home));
        assert!(!manager.proves(None).unwrap());
        assert!(
            !home.join(TOKEN_FILE).exists(),
            "no token presented, none created"
        );

        let created = manager.current().unwrap();
        assert!(created.starts_with(TOKEN_PREFIX));
        // Another worker of the same user shares it.
        let other = ManagerToken::new(None, Some(&home));
        assert_eq!(*created, *other.current().unwrap());
        #[cfg(unix)]
        assert_eq!(fsutil::mode_of(&home.join(TOKEN_FILE)).unwrap(), 0o600);

        assert!(manager.proves(Some(&token(&created))).unwrap());
        assert!(
            manager
                .proves(Some(&token(&format!("{}\n", *created))))
                .unwrap()
        );
        for wrong in ["", TOKEN_PREFIX, "ade", &created[..created.len() - 1]] {
            assert!(!manager.proves(Some(&token(wrong))).unwrap(), "{wrong:?}");
        }
    }

    #[test]
    fn deleting_the_file_replaces_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ManagerToken::new(None, Some(dir.path()));
        let first = manager.current().unwrap();
        std::fs::remove_file(dir.path().join(TOKEN_FILE)).unwrap();
        assert!(!manager.proves(Some(&token(&first))).unwrap());
        assert_ne!(*first, *manager.current().unwrap());
    }

    #[test]
    fn the_environment_wins_over_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ManagerToken::new(Some(format!(" {FROM_ENV} ")), Some(dir.path()));
        assert!(manager.proves(Some(&token(FROM_ENV))).unwrap());
        assert!(!dir.path().join(TOKEN_FILE).exists());
        assert_eq!(manager.info().token_file, None);
        // A blank variable is an unset one.
        let manager = ManagerToken::new(Some("  ".into()), Some(dir.path()));
        assert!(manager.info().token_file.is_some());
    }

    #[test]
    fn a_token_that_cannot_be_checked_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(TOKEN_FILE), "\n").unwrap();
        for manager in [
            ManagerToken::new(Some("short".into()), None),
            ManagerToken::new(None, None),
            ManagerToken::new(None, Some(dir.path())),
        ] {
            for presented in ["short", ""] {
                let error = manager.proves(Some(&token(presented))).unwrap_err();
                assert_eq!(error.code, codes::SECRET_FORBIDDEN);
            }
        }
    }

    #[test]
    fn debug_info_and_hint_never_show_the_token() {
        let manager = ManagerToken::new(Some(FROM_ENV.into()), None);
        let info = serde_json::to_string(&manager.info()).unwrap();
        let shown = format!("{manager:?} {info} {}", manager.hint());
        assert!(!shown.contains(FROM_ENV), "{shown}");
    }
}
