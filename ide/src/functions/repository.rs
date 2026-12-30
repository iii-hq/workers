//! `shell::scm::repository` — which repository a folder belongs to, as
//! `owner/name` and the host it is on. The address of a remote can hold a
//! password or a token, so it stays in here: no answer, error or log has it.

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
    /// Where it is, in small letters and without a port, like `github.com`. An
    /// alias from the ssh settings stays the alias. Null when `repository` is.
    pub host: Option<String>,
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
    let found = match out.status.code() {
        Some(0) => repository_of(String::from_utf8_lossy(&out.stdout).trim()),
        // There is no such remote.
        Some(1) => None,
        Some(code) => return Err(fail(CODE_GIT_FAILED, format!("git ended with {code}"))),
        None => return Err(fail(CODE_GIT_FAILED, "git was stopped")),
    };
    let (host, repository) = found.unzip();
    Ok(RepositoryResponse { repository, host })
}

/// The host and `owner/name` of `https://host/owner/name.git` or
/// `git@host:owner/name`. Both or neither: the front of an address that can't
/// be read to its end may be a part of the login.
fn repository_of(address: &str) -> Option<(String, String)> {
    let (host, path) = match address.split_once("://") {
        Some((scheme, rest)) => {
            let known = ["https", "http", "ssh", "git"];
            if !known.contains(&scheme.to_ascii_lowercase().as_str()) {
                return None;
            }
            let (server, path) = rest.split_once('/')?;
            let server = behind_login(server);
            let host = match server.split_once(':') {
                Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
                Some(_) => return None,
                None => server,
            };
            (host, path)
        }
        None => {
            let (login, path) = address.split_once(':')?;
            let host = behind_login(login);
            // One letter is a drive of Windows.
            if login.contains('/') || host.len() < 2 || path.starts_with('\\') {
                return None;
            }
            (host, path)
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
    let is_host = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    (is_host && path.contains('/') && path.split('/').all(is_name))
        .then(|| (host.to_ascii_lowercase(), path.to_string()))
}

fn behind_login(server: &str) -> &str {
    server.rsplit('@').next().unwrap_or(server)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_gives_its_host_owner_and_name_and_nothing_else() {
        for (address, host, repository) in [
            ("https://github.com/ada/app.git", "github.com", "ada/app"),
            ("https://github.com/ada/app/", "github.com", "ada/app"),
            (
                "https://ada:made-up-password@github.com/ada/app.git",
                "github.com",
                "ada/app",
            ),
            (
                "https://ada:pw@github.com:8443/ada/app",
                "github.com",
                "ada/app",
            ),
            ("HTTPS://GitHub.com/ada/app", "github.com", "ada/app"),
            (
                "ssh://git@github.com:22/ada/app.git",
                "github.com",
                "ada/app",
            ),
            ("git@github.com:ada/app.git", "github.com", "ada/app"),
            ("work:ada/app", "work", "ada/app"),
            ("git@my_work:ada/app", "my_work", "ada/app"),
            (
                "git@gitlab.com:group/team/app.git",
                "gitlab.com",
                "group/team/app",
            ),
            // Not GitHub, though its name is in there.
            (
                "https://github.com@example.com/ada/app",
                "example.com",
                "ada/app",
            ),
            (
                "https://github.com.example.com/ada/app",
                "github.com.example.com",
                "ada/app",
            ),
        ] {
            assert_eq!(
                repository_of(address),
                Some((host.to_string(), repository.to_string())),
                "{address}"
            );
        }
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
            "https://a-token/x@github.com/ada/app",
            "https://ada:made-up/ada/app",
            "https:///ada/app",
            "https://[::1]/ada/app",
            "https://[::1]:8443/ada/app",
            "git@[::1]:ada/app",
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
        assert_eq!((none.repository, none.host), (None, None));
        let address = "https://ada:made-up-password@github.com/ada/app.git";
        git(&["remote", "add", "origin", address]);
        let answer = serde_json::to_string(&repository(dir.path()).await.unwrap()).unwrap();
        assert_eq!(answer, r#"{"repository":"ada/app","host":"github.com"}"#);
    }

    #[tokio::test]
    async fn a_folder_that_is_gone_is_a_failure_and_not_no_repository() {
        let error = repository(Path::new("/nowhere/at/all")).await.unwrap_err();
        assert!(matches!(error, Error::Remote { code, .. } if code == CODE_GIT_FAILED));
    }
}
