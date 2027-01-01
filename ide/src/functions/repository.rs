//! `shell::scm::repository` — which repository a folder belongs to, and where
//! its other remotes lead, as `owner/name` and the host. The address of a remote
//! can hold a password or a token, so it stays in here: no answer, error or log
//! has it.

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
    /// Every remote that leads to a repository on a host, `origin` among them,
    /// by name: a fork has the one it comes from as `upstream`. One that is a
    /// folder, or whose name isn't made of letters, digits, `.`, `_` and `-`, is
    /// left out.
    pub remotes: Vec<Remote>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Remote {
    /// Such as `origin` or `upstream`.
    pub name: String,
    /// As `repository` of the answer.
    pub repository: String,
    /// As `host` of the answer.
    pub host: String,
}

pub async fn repository(folder: &Path) -> Result<RepositoryResponse, Error> {
    let remotes = tokio::time::timeout(TIMEOUT, remotes(folder))
        .await
        .map_err(|_| fail(CODE_GIT_FAILED, "git took too long"))??;
    let origin = remotes.iter().find(|remote| remote.name == "origin");
    Ok(RepositoryResponse {
        repository: origin.map(|remote| remote.repository.clone()),
        host: origin.map(|remote| remote.host.clone()),
        remotes,
    })
}

/// Empty when there is none, also for a folder that is in no repository.
async fn remotes(folder: &Path) -> Result<Vec<Remote>, Error> {
    // This one tells apart that there is no remote and that git failed.
    let names = ["config", "--name-only", "--get-regexp", r"^remote\."];
    if git(folder, &names, 1).await?.is_none() {
        return Ok(Vec::new());
    }
    // Git writes out a short form from `url.<base>.insteadOf` by itself.
    let listed = git(folder, &["remote", "-v"], 1).await?;
    Ok(listed
        .iter()
        .flat_map(|all| all.lines())
        .filter_map(remote_of)
        .collect())
}

/// One line of `git remote -v`: the name, a tab, the address and ` (fetch)`,
/// with the filter of a partial clone behind it. Git takes any text for a name,
/// an address too, so only a plain one leaves this worker.
fn remote_of(line: &str) -> Option<Remote> {
    let (name, rest) = line.split_once('\t')?;
    let (address, _) = rest.rsplit_once(" (fetch)")?;
    let is_plain = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    if name.is_empty() || !is_plain {
        return None;
    }
    let (host, repository) = repository_of(address)?;
    Some(Remote {
        name: name.to_string(),
        repository,
        host,
    })
}

/// What git prints, or None when it ends with the code that means "not there".
async fn git(folder: &Path, args: &[&str], absent: i32) -> Result<Option<String>, Error> {
    let out = tokio::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| {
            let why = format!("git didn't start: {}", error.kind());
            fail(CODE_GIT_FAILED, why)
        })?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim().into())),
        Some(code) if code == absent => Ok(None),
        Some(code) => Err(fail(CODE_GIT_FAILED, format!("git ended with {code}"))),
        None => Err(fail(CODE_GIT_FAILED, "git was stopped")),
    }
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
    use serde_json::json;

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

    fn git_in(dir: &Path, args: &[&str]) {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(done.success());
    }

    async fn answer(dir: &Path) -> serde_json::Value {
        serde_json::to_value(repository(dir).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn a_checkout_says_its_repository_and_never_the_address() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| git_in(dir.path(), args);
        let none = json!({ "repository": null, "host": null, "remotes": [] });
        // In no repository at all, then in one without a remote.
        assert_eq!(answer(dir.path()).await, none);
        git(&["init", "-q"]);
        assert_eq!(answer(dir.path()).await, none);
        let origin = |repository: &str| {
            json!({
                "repository": repository,
                "host": "github.com",
                "remotes": [
                    { "name": "origin", "repository": repository, "host": "github.com" },
                ],
            })
        };
        let address = "https://ada:made-up-password@github.com/ada/app.git";
        git(&["remote", "add", "origin", address]);
        assert_eq!(answer(dir.path()).await, origin("ada/app"));
        // A short form is written out, as git itself does it before it connects.
        git(&["remote", "set-url", "origin", "gh:ada/shop"]);
        let base = "url.https://ada:made-up-password@github.com/.insteadOf";
        git(&["config", base, "gh:"]);
        assert_eq!(answer(dir.path()).await, origin("ada/shop"));
        // The one it is fetched from, whatever else it is pushed to.
        let push = "https://ada:made-up-password@example.com/ada/copy";
        git(&["remote", "set-url", "--add", "--push", "origin", push]);
        git(&["config", "remote.origin.partialclonefilter", "blob:none"]);
        assert_eq!(answer(dir.path()).await, origin("ada/shop"));
    }

    #[tokio::test]
    async fn every_remote_with_a_plain_name_and_a_repository_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| git_in(dir.path(), args);
        git(&["init", "-q"]);
        let up = "https://ada:made-up-password@GitHub.com/acme/App.git";
        git(&["remote", "add", "upstream", up]);
        git(&["remote", "add", "backup", "/srv/git/made-up-password/app"]);
        git(&["remote", "add", "team_2.x", "git@work:group/team/app"]);
        // Git lists an address as a name once something is set for it, and a
        // remote without an address by its name.
        let named = "remote.https://ada:made-up-password@example.com/x/y.git";
        git(&["config", &format!("{named}.promisor"), "true"]);
        git(&["config", &format!("{named}.url"), up]);
        git(&["config", "remote.made-up/password.url", up]);
        git(&["config", "remote.empty.prune", "true"]);
        let told = answer(dir.path()).await;
        assert_eq!(
            told,
            json!({
                "repository": null,
                "host": null,
                "remotes": [
                    { "name": "team_2.x", "repository": "group/team/app", "host": "work" },
                    { "name": "upstream", "repository": "acme/App", "host": "github.com" },
                ],
            })
        );
        assert!(!told.to_string().contains("password"));
    }

    #[tokio::test]
    async fn a_folder_that_is_gone_is_a_failure_and_not_no_repository() {
        let error = repository(Path::new("/nowhere/at/all")).await.unwrap_err();
        assert!(matches!(error, Error::Remote { code, .. } if code == CODE_GIT_FAILED));
    }
}
