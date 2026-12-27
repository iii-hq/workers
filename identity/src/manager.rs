//! The manager token: proof that a call acts for whoever runs this computer.
//!
//! Turning a person off or on takes it. A worker's name would not do, since a
//! connection chooses its own. The token is `III_IDENTITY_MANAGER_TOKEN`, or
//! the content of `~/.config/iii/identity/manager.token`, readable by the
//! owner alone and created on first use. The `secrets` worker guards its
//! changes the same way.
use std::io;
use std::path::PathBuf;

use subtle::ConstantTimeEq;

use crate::error::{IdentityError, codes};
use crate::files;

pub const TOKEN_ENV: &str = "III_IDENTITY_MANAGER_TOKEN";
/// The shortest token accepted from the environment or an edited file.
const MIN_LEN: usize = 32;

#[derive(Clone, Default)]
pub struct ManagerToken {
    env: Option<String>,
    file: Option<PathBuf>,
}

impl ManagerToken {
    /// `env` wins over the file; a blank `env` counts as unset.
    pub fn new(env: Option<String>, file: Option<PathBuf>) -> Self {
        let env = env
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        Self { env, file }
    }

    /// `~/.config/iii/identity/manager.token`, outside every project.
    pub fn default_file() -> Option<PathBuf> {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let config = set("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| {
            set("HOME")
                .or_else(|| set("USERPROFILE"))
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
        Some(config.join("iii/identity/manager.token"))
    }

    /// Read `III_IDENTITY_MANAGER_TOKEN` and take it out of this process's
    /// environment.
    ///
    /// # Safety
    /// The entire process must be single-threaded.
    pub unsafe fn take_env() -> Option<String> {
        let value = std::env::var(TOKEN_ENV).ok();
        // SAFETY: the caller guarantees the process is single-threaded.
        unsafe { std::env::remove_var(TOKEN_ENV) };
        value
    }

    /// Where the token is, never the token.
    pub fn location(&self) -> String {
        match (&self.env, &self.file) {
            (None, Some(path)) => path.display().to_string(),
            _ => TOKEN_ENV.to_owned(),
        }
    }

    /// The token in force, created when there is none yet.
    fn current(&self) -> Result<String, IdentityError> {
        let token = match (&self.env, &self.file) {
            (Some(token), _) => token.clone(),
            (None, Some(path)) => {
                let failed = |error: io::Error| self.unusable(&error.to_string());
                if !path.exists() {
                    files::create_private(path, generate().map_err(failed)?.as_bytes())
                        .map_err(failed)?;
                }
                files::tighten(path, 0o600).map_err(failed)?;
                let text = std::fs::read_to_string(path).map_err(failed)?;
                text.trim().to_owned()
            }
            (None, None) => return Err(self.unusable("it is not set")),
        };
        if token.len() < MIN_LEN {
            return Err(self.unusable(&format!("it has fewer than {MIN_LEN} characters")));
        }
        Ok(token)
    }

    /// Creates the token's file when it is not there, so that its place can
    /// be named.
    pub fn prepare(&self) -> Result<(), IdentityError> {
        self.current().map(drop)
    }

    /// Refuses everybody who doesn't present the token.
    pub fn check(&self, presented: Option<&str>) -> Result<(), IdentityError> {
        let current = self.current()?;
        let presented = presented.unwrap_or_default().trim();
        if bool::from(presented.as_bytes().ct_eq(current.as_bytes())) {
            return Ok(());
        }
        Err(IdentityError::new(
            codes::FORBIDDEN,
            format!("this takes manager_token, the value of {}", self.location()),
        ))
    }

    fn unusable(&self, why: &str) -> IdentityError {
        IdentityError::new(
            codes::FORBIDDEN,
            format!(
                "the manager token ({}) cannot be used: {why}",
                self.location()
            ),
        )
    }
}

fn generate() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    // The prefix keeps `iii call manager_token=…` from reading one made of
    // digits as a number.
    Ok(format!("iiiidm_{hex}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_token_passes() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("identity/manager.token");
        let manager = ManagerToken::new(Some("  ".into()), Some(file.clone()));
        let refused = manager.check(None).unwrap_err();
        assert_eq!(refused.code, codes::FORBIDDEN);
        let token = std::fs::read_to_string(&file).unwrap();
        assert!(!refused.message.contains(&token));
        assert!(refused.message.contains(&file.display().to_string()));
        manager.check(Some(&token)).unwrap();
        manager.check(Some(&format!("{token}\n"))).unwrap();
        for wrong in ["", "iiiidm_", &token[1..]] {
            assert!(manager.check(Some(wrong)).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_short_or_missing_token_passes_nobody() {
        for manager in [
            ManagerToken::new(Some("short".into()), None),
            ManagerToken::new(None, None),
        ] {
            for presented in [None, Some(""), Some("short")] {
                assert!(manager.check(presented).is_err());
            }
        }
    }
}
