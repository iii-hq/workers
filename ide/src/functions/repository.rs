//! `shell::scm::repository` — which repository a folder belongs to, as
//! `owner/name`. The address of a remote can hold a password or a token, so
//! it stays in here: no answer, error or log has it.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::scm::fail;

pub const REPOSITORY_FN_ID: &str = "shell::scm::repository";
/// Git couldn't be asked. Not that there is no repository.
pub const CODE_GIT_FAILED: &str = "GIT_FAILED";
/// The page waits for 5 seconds.
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RepositoryRequest {
    /// Absolute path of a folder.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct RepositoryResponse {
    /// `owner/name` of the remote `origin`, with every group for GitLab. Null
    /// without such a remote, or when it is a folder.
    pub repository: Option<String>,
}

pub async fn repository(folder: &Path) -> Result<RepositoryResponse, Error> {
    let asked = tokio::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(["config", "--get", "remote.origin.url"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = match tokio::time::timeout(TIMEOUT, asked).await {
        Ok(Ok(out)) => out,
        Ok(Err(error)) => {
            return Err(fail(
                CODE_GIT_FAILED,
                format!("git didn't start: {}", error.kind()),
            ));
        }
        Err(_) => return Err(fail(CODE_GIT_FAILED, "git took too long")),
    };
    let repository = match out.status.code() {
        Some(0) => repository_of(String::from_utf8_lossy(&out.stdout).trim()),
        // There is no such remote.
        Some(1) => None,
        Some(code) => return Err(fail(CODE_GIT_FAILED, format!("git ended with {code}"))),
        None => return Err(fail(CODE_GIT_FAILED, "git was stopped")),
    };
    Ok(RepositoryResponse { repository })
}

/// `owner/name` of `https://host/owner/name.git` or `git@host:owner/name`.
fn repository_of(address: &str) -> Option<String> {
    let path = match address.split_once("://") {
        Some((scheme, rest)) => {
            let known = ["https", "http", "ssh", "git"];
            if !known.contains(&scheme.to_ascii_lowercase().as_str()) {
                return None;
            }
            rest.split_once('/')?.1
        }
        None => {
            let (login, path) = address.split_once(':')?;
            let host = login.rsplit('@').next().unwrap_or(login);
            // One letter is a drive of Windows.
            if login.contains('/') || host.len() < 2 || path.starts_with('\\') {
                return None;
            }
            path
        }
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let is_name = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.~-".contains(&b))
    };
    (path.contains('/') && path.split('/').all(is_name)).then(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_gives_its_owner_and_name_and_nothing_else() {
        for address in [
            "https://github.com/ada/app.git",
            "https://github.com/ada/app/",
            "https://ada:made-up-password@github.com/ada/app.git",
            "HTTPS://github.com/ada/app",
            "ssh://git@github.com:22/ada/app.git",
            "git@github.com:ada/app.git",
            "work:ada/app",
        ] {
            assert_eq!(
                repository_of(address).as_deref(),
                Some("ada/app"),
                "{address}"
            );
        }
        assert_eq!(
            repository_of("git@gitlab.com:group/team/app.git").as_deref(),
            Some("group/team/app")
        );
    }

    #[test]
    fn a_folder_or_an_odd_address_gives_nothing() {
        for address in [
            "",
            "/srv/git/ada/app.git",
            "../ada/app",
            "file:///srv/ada/app",
            "C:\\ada\\app",
            "C:/ada/app",
            "https://github.com/app",
            "https://github.com/ada/app?token=made-up",
            "https://ada:made/up@github.com/ada/app.git",
            "ada:made-up@github.com:ada/app.git",
            "ext::sh -c x",
        ] {
            assert_eq!(repository_of(address), None, "{address}");
        }
    }

    #[tokio::test]
    async fn a_checkout_says_its_repository_and_never_the_address() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(args)
                .status()
                .unwrap();
            assert!(done.success());
        };
        git(&["init", "-q"]);
        let none = repository(dir.path()).await.unwrap();
        assert_eq!(none.repository, None);
        let address = "https://ada:made-up-password@github.com/ada/app.git";
        git(&["remote", "add", "origin", address]);
        let answer = serde_json::to_string(&repository(dir.path()).await.unwrap()).unwrap();
        assert_eq!(answer, r#"{"repository":"ada/app"}"#);
    }

    #[tokio::test]
    async fn a_folder_that_is_gone_is_a_failure_and_not_no_repository() {
        let error = repository(Path::new("/nowhere/at/all")).await.unwrap_err();
        assert!(matches!(error, Error::Remote { code, .. } if code == CODE_GIT_FAILED));
    }
}
