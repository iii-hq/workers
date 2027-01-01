//! Where a repository is cloned from. Only `https` and `ssh`, which a pasted
//! address of one of its pages also leads to, and never a login in it.

use std::fmt;

use url::Url;

use crate::fs::error::FsError;
use crate::worktree::list::refuse;

const NONE: &str = "that is not the address of a repository";
const SHORT: &str = "that could be a name and a password, so it is not used. For a name from your ssh \
                     settings write git@name:path, or end the path in .git";
const FOLDER: &str = "that is a folder on this computer: open it instead of cloning it";

/// These have a repository at `<owner>/<name>`, and its pages below that.
const OWNER_AND_NAME: [&str; 3] = ["github.com", "bitbucket.org", "codeberg.org"];

/// The host as it is asked: without `www.` where that is the same.
pub fn usual(host: &str) -> &str {
    let bare = host.strip_prefix("www.").filter(|bare| is_known(bare));
    bare.unwrap_or(host)
}

/// These have the same repositories with `www.` in front, and however large the
/// letters of a path are.
fn is_known(host: &str) -> bool {
    host == "gitlab.com" || OWNER_AND_NAME.contains(&host)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Form {
    Https,
    Ssh,
    /// `git@host:path`, which `ssh` relates to the login's own folder.
    Short,
}

/// Printed as git gets it. It holds no login: what was one is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    form: Form,
    /// `ssh` as the user every service has for this.
    git_user: bool,
    host: String,
    port: Option<u16>,
    path: String,
    /// Whether the text had a login, which is not used.
    pub login_removed: bool,
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let user = if self.git_user { "git@" } else { "" };
        let port = self.port.map(|port| format!(":{port}")).unwrap_or_default();
        let (host, path) = (&self.host, &self.path);
        match self.form {
            Form::Https => write!(f, "https://{host}{port}/{path}"),
            Form::Ssh => write!(f, "ssh://{user}{host}{port}/{path}"),
            Form::Short => write!(f, "{user}{host}:{path}"),
        }
    }
}

/// Where a repository's server is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Or ssh.
    pub https: bool,
    pub host: String,
    pub port: u16,
}

/// As somebody writes it into the setting for this.
impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, usual) = if self.https {
            ("", 443)
        } else {
            ("ssh://", 22)
        };
        write!(f, "{kind}{}", self.host)?;
        match self.port == usual {
            true => Ok(()),
            false => write!(f, ":{}", self.port),
        }
    }
}

impl Address {
    /// The errors never repeat the text: it can hold a login.
    pub fn parse(text: &str) -> Result<Self, FsError> {
        let address = Self::parse_once(text)?;
        // What is cloned and stored has to be an address as well, and the same.
        let stored = address.to_string();
        if Self::parse_once(&stored)?.to_string() != stored {
            return Err(refuse(NONE));
        }
        Ok(address)
    }

    fn parse_once(text: &str) -> Result<Self, FsError> {
        let text = text.trim();
        let odd = |c: char| c.is_control() || c.is_whitespace();
        if text.is_empty() || text.starts_with('-') || text.contains(odd) {
            return Err(refuse(NONE));
        }
        let word = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-_.".contains(c))
        };
        // `ext::…` and the like would start a program.
        if text
            .split_once("::")
            .is_some_and(|(helper, _)| word(helper))
        {
            return Err(refuse(NONE));
        }
        let drive =
            text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
        if drive || text.starts_with(['/', '.', '~', '\\']) || lower(text).starts_with("file:") {
            return Err(refuse(FOLDER));
        }
        if let Some((scheme, rest)) = text.split_once("://") {
            if reads_a_login_as_a_host(rest) {
                return Err(refuse(NONE));
            }
            return match lower(scheme).as_str() {
                "https" => Self::https(rest),
                "ssh" => Self::ssh(rest),
                "http" => Err(refuse(
                    "http is not encrypted: use the https address of the repository",
                )),
                _ => Err(refuse("only https and ssh addresses can be cloned")),
            };
        }
        // Without `://` an `@` is that of `user@host:path` and nothing else: a
        // login somebody pasted would be read as a host, and shown.
        let user_at_host = |(user, rest): (&str, &str)| {
            let host = rest.split_once(':').map(|(host, _)| host);
            word(user) && host.is_some_and(word) && !rest.contains('@')
        };
        if text.contains('@') && !text.split_once('@').is_some_and(user_at_host) {
            return Err(refuse(NONE));
        }
        if text.contains(':') {
            return Self::short(text);
        }
        let parts: Vec<&str> = text.trim_end_matches('/').split('/').collect();
        match parts[..] {
            [owner, name] if !owner.contains('.') && word(owner) && word(name) => {
                Self::https(&format!("github.com/{owner}/{name}"))
            }
            // An address without its `https://`.
            [host, _, ..] if host.contains('.') => Self::https(text),
            _ => Err(refuse(NONE)),
        }
    }

    fn https(rest: &str) -> Result<Self, FsError> {
        let url = Url::parse(&format!("https://{rest}")).map_err(|_| refuse(NONE))?;
        // Clone addresses have no query: where there is one, it is a key.
        let login = !url.username().is_empty() || url.password().is_some() || url.query().is_some();
        let host = url.host_str().ok_or_else(|| refuse(NONE))?;
        let host = usual(host);
        let mut parts: Vec<&str> = url
            .path()
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        // GitLab puts all pages of a repository below `/-/`.
        if let Some(pages) = parts.iter().position(|part| *part == "-") {
            parts.truncate(pages);
        }
        if OWNER_AND_NAME.contains(&host) {
            if parts.len() < 2 {
                return Err(refuse(NONE));
            }
            parts.truncate(2);
        }
        Self::checked(
            Form::Https,
            false,
            host,
            url.port(),
            &parts.join("/"),
            login,
        )
    }

    fn ssh(rest: &str) -> Result<Self, FsError> {
        let url = Url::parse(&format!("ssh://{rest}")).map_err(|_| refuse(NONE))?;
        let host = url.host_str().ok_or_else(|| refuse(NONE))?;
        let user = url.username();
        let login =
            url.password().is_some() || !matches!(user, "" | "git") || url.query().is_some();
        let path = url.path().trim_matches('/');
        Self::checked(Form::Ssh, user == "git", host, url.port(), path, login)
    }

    fn short(text: &str) -> Result<Self, FsError> {
        let (user, rest) = text.split_once('@').unwrap_or(("", text));
        let (host, path) = rest.split_once(':').ok_or_else(|| refuse(NONE))?;
        // With a user it can only be a host. Without one it can also be
        // `https:…` with a slash missing, or `user:key` without a host.
        if user.is_empty() {
            if matches!(&*lower(host), "http" | "https" | "ssh" | "git" | "ftp") {
                return Err(refuse(NONE));
            }
            if !path.contains('/') && !path.ends_with(".git") && !host.contains('.') {
                return Err(refuse(SHORT));
            }
        }
        let login = !matches!(user, "" | "git");
        let path = path.trim_end_matches('/');
        Self::checked(Form::Short, user == "git", &lower(host), None, path, login)
    }

    fn checked(
        form: Form,
        git_user: bool,
        host: &str,
        port: Option<u16>,
        path: &str,
        login_removed: bool,
    ) -> Result<Self, FsError> {
        let name = repository_path(path).rsplit('/').next().unwrap_or_default();
        // Brackets and colons as in `[::1]`.
        let known = |c: char| c.is_ascii_alphanumeric() || ".-_[]:".contains(c);
        let hidden = ["%00", "%0a", "%0d"];
        if host.is_empty()
            || host.starts_with('-')
            || !host.chars().all(known)
            || matches!(name, "" | "." | "..")
            || path.starts_with('-')
            || hidden.iter().any(|code| lower(path).contains(code))
            // As in a login that ended up here. No path of a repository on the
            // web has an `@`.
            || (path.contains('@') && (form == Form::Https || path.contains(':')))
        {
            return Err(refuse(NONE));
        }
        Ok(Self {
            form,
            git_user,
            host: host.to_string(),
            port,
            path: path.to_string(),
            login_removed,
        })
    }

    pub fn is_https(&self) -> bool {
        self.form == Form::Https
    }

    pub fn place(&self) -> Place {
        let https = self.is_https();
        Place {
            https,
            host: lower(&self.host),
            port: self.port.unwrap_or(if https { 443 } else { 22 }),
        }
    }

    /// The same repository over ssh, at the services where every account can have
    /// a key. `None` for one that is not https there.
    pub fn over_ssh(&self) -> Option<Self> {
        let is_there = self.is_https() && self.port.is_none() && is_known(&lower(&self.host));
        is_there.then(|| Self {
            form: Form::Short,
            git_user: true,
            ..self.clone()
        })
    }

    pub fn same_host(&self, other: &Self) -> bool {
        lower(&self.host) == lower(&other.host) && self.port == other.port
    }

    /// `owner/name`, for a repository of `host`, whichever way it is reached.
    pub fn owner_and_name(&self, host: &str) -> Option<String> {
        let path = repository_path(&self.path);
        let plain = path.split('/').count() == 2 && !path.contains('%');
        let there = lower(&self.host) == host && self.port.is_none();
        (there && plain).then(|| path.to_string())
    }

    /// The same repository, whichever way it is reached.
    pub fn same_as(&self, other: &Self) -> bool {
        let host = lower(&self.host);
        let path = |address: &Self| match repository_path(&address.path) {
            path if is_known(&host) => lower(path),
            path => path.to_string(),
        };
        // Two ports are two servers, but https and ssh always have two.
        let port = |address: &Self| address.port.or((!address.is_https()).then_some(22));
        host == lower(&other.host)
            && path(self) == path(other)
            && (self.is_https() != other.is_https() || port(self) == port(other))
    }
}

/// `path` without what git does not need: `acme/web` of `/acme/web/.git`.
fn repository_path(path: &str) -> &str {
    let path = path.trim_matches('/');
    let end = path.len().saturating_sub(".git".len());
    match path.split_at_checked(end) {
        Some((name, last)) if last.eq_ignore_ascii_case(".git") => name.trim_end_matches('/'),
        _ => path,
    }
}

/// In `user:12/34@host/…` the name and the digits would be a host and its port,
/// and the rest of the login a path that is shown.
fn reads_a_login_as_a_host(rest: &str) -> bool {
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (host, after) = rest.split_at(end);
    let is_plain = host.contains('.') && !host.contains(':');
    !is_plain && !host.contains('@') && after.contains('@')
}

fn lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_write_it_leads_to_the_repository() {
        for (text, address) in [
            ("https://github.com/acme/web", "https://github.com/acme/web"),
            (
                " https://github.com/acme/web.git ",
                "https://github.com/acme/web.git",
            ),
            (
                "https://www.github.com/acme/web/tree/main/src",
                "https://github.com/acme/web",
            ),
            (
                "https://github.com/acme/web/pull/7#note",
                "https://github.com/acme/web",
            ),
            (
                "https://github.com/acme/web/blob/main/@types/a.ts",
                "https://github.com/acme/web",
            ),
            (
                "github.com/acme/web/blob/main/a.rs",
                "https://github.com/acme/web",
            ),
            ("acme/web", "https://github.com/acme/web"),
            (
                "https://gitlab.example.com/group/sub/web/-/merge_requests/3",
                "https://gitlab.example.com/group/sub/web",
            ),
            (
                "https://git.example.com:8443/web.git",
                "https://git.example.com:8443/web.git",
            ),
            ("git@github.com:acme/web.git", "git@github.com:acme/web.git"),
            ("host:web.git", "host:web.git"),
            // Hosts and ssh names can be called like a scheme.
            ("git@git:team/repo.git", "git@git:team/repo.git"),
            ("git@ssh:team/repo", "git@ssh:team/repo"),
            ("git@work:web", "git@work:web"),
            (
                "ssh://git@example.com:2222/acme/web",
                "ssh://git@example.com:2222/acme/web",
            ),
        ] {
            let parsed = Address::parse(text).unwrap();
            assert_eq!(parsed.to_string(), address, "{text}");
            assert!(!parsed.login_removed, "{text}");
            // What was stored is read again the same.
            assert_eq!(Address::parse(address).unwrap(), parsed);
        }
    }

    /// The harness reads an address too, and tests that with the same list.
    #[test]
    fn it_reads_the_list_that_the_harness_reads() {
        #[derive(serde::Deserialize)]
        struct Case {
            typed: String,
            cloned: Option<String>,
            #[serde(default)]
            login_removed: bool,
        }
        let list = include_str!("../../tests/fixtures/repository-addresses.json");
        let cases: Vec<Case> = serde_json::from_str(list).unwrap();
        for case in cases {
            let read = Address::parse(&case.typed).ok();
            let cloned = read.as_ref().map(ToString::to_string);
            assert_eq!(cloned, case.cloned, "{}", case.typed);
            let login = read.is_some_and(|address| address.login_removed);
            assert_eq!(login, case.login_removed, "{}", case.typed);
        }
    }

    #[test]
    fn a_login_is_taken_out_and_never_shown() {
        for text in [
            "https://octocat:hunter2@github.com/acme/web",
            "https://hunter2@github.com/acme/web",
            "https://me%40example.com:hunter2@github.com/acme/web",
            "https://github.com/acme/web?access_token=hunter2",
            "ssh://hunter2@github.com/acme/web",
            "ssh://git:hunter2@github.com/acme/web",
            "hunter2@github.com:acme/web",
        ] {
            let parsed = Address::parse(text).unwrap();
            assert!(parsed.login_removed, "{text}");
            let shown = format!("{parsed} {parsed:?}");
            assert!(
                !shown.contains("hunter2") && !shown.contains("octocat"),
                "{shown}"
            );
        }
        // Or it is refused, and not repeated.
        for text in [
            "octocat:hunter2@github.com/acme/web",
            // The digits read like a port.
            "https://octocat:123/hunter2@github.com/acme/web",
            "https://octocat:123/a/hunter2@github.com/acme/web",
            "https://octocat:123/a#hunter2@github.com/acme/web",
            "https://octocat:123?hunter2@github.com/acme/web",
            "https://octocat:443\\hunter2@github.com/acme/web",
            "https://hunter2/a#b@github.com/acme/web",
            "ssh://octocat:123/hunter2@github.com/acme/web",
            "octocat:hunter2@github.com:acme/web",
            "octocat@github.com/acme/hunter2",
            "https:octocat:hunter2@github.com/acme/web",
            "https:/octocat:hunter2@github.com/acme/web",
            "https:hunter2/acme/web",
            "octocat:hunter2",
            "me@example.com:hunter2@github.com:acme/web",
            "https://a:hunter2@",
            "https://git.test/octocat:hunter2@github.com/acme/web",
        ] {
            let err = Address::parse(text).unwrap_err();
            assert_eq!(err.code, "S210", "{text}");
            assert!(!err.message.contains("hunter2"), "{}", err.message);
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for text in [
            "",
            "-u",
            "--upload-pack=touch x",
            "ext::sh -c x",
            "ext::sh%20-c%20x",
            "fd::7/x",
            "http://github.com/acme/web",
            "git://github.com/acme/web",
            "ftp://example.com/web",
            "https://",
            "https://github.com/acme",
            "https://example.com/",
            "https://example.com/a%0ab",
            "ssh://-oProxyCommand=x/web",
            "-oProxyCommand=x:web",
            "git@host:-x",
            "https://example.com/a b",
            "https://example.com/a\nb",
            "web",
        ] {
            let err = Address::parse(text).unwrap_err();
            assert_eq!(err.code, "S210", "{text}");
        }
        for text in [
            "/srv/web",
            "~/web",
            "./web",
            "../web",
            "file:///srv/web",
            "FILE:/x",
            "C:\\web",
        ] {
            let err = Address::parse(text).unwrap_err();
            assert!(err.message.contains("folder on this computer"), "{text}");
        }
    }

    /// It could be a login, and the person can tell which it is.
    #[test]
    fn a_short_name_that_is_refused_says_what_to_write() {
        for text in ["work:web", "octocat:hunter2"] {
            let err = Address::parse(text).unwrap_err();
            assert!(err.message.contains("git@name:path"), "{}", err.message);
            assert!(!err.message.contains("hunter2"), "{}", err.message);
        }
        assert!(Address::parse("work:web.git").is_ok() && Address::parse("work:team/web").is_ok());
    }

    #[test]
    fn a_repository_of_github_has_an_owner_and_a_name() {
        let of = |text: &str| Address::parse(text).unwrap().owner_and_name("github.com");
        for text in [
            "acme/web",
            "https://GitHub.com/acme/web.git",
            "https://www.github.com/acme/web/pull/7",
            "git@github.com:acme/web.git",
            "ssh://git@github.com/acme/web",
        ] {
            assert_eq!(of(text).as_deref(), Some("acme/web"), "{text}");
        }
        for text in [
            "https://github.com:8443/acme/web",
            "https://github.com.evil.example/acme/web",
            "https://gist.github.com/acme/web",
            "https://gitlab.com/acme/web",
            "https://github.com/acme/web%2e",
            "git@github.com:web",
            "git@github.com:a/b/c",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
    }

    #[test]
    fn one_repository_has_several_addresses() {
        let same = |a: &str, b: &str| {
            let (a, b) = (Address::parse(a).unwrap(), Address::parse(b).unwrap());
            a.same_as(&b)
        };
        assert!(same(
            "https://github.com/Acme/web",
            "git@github.com:acme/web.git"
        ));
        assert!(same("ssh://git@github.com/acme/web/", "acme/web"));
        assert!(!same(
            "https://github.com/acme/web",
            "https://github.com/acme/web2"
        ));
        assert!(!same(
            "https://github.com/acme/web",
            "https://gitlab.com/acme/web"
        ));
        let ssh = |text: &str| Address::parse(text).unwrap().over_ssh();
        let there = ssh("https://gitlab.com/acme/team/web").unwrap();
        assert_eq!(there.to_string(), "git@gitlab.com:acme/team/web");
        for text in [
            "https://git.test/a/b",
            "https://github.com:8443/a/b",
            "git@github.com:a/b",
        ] {
            assert_eq!(ssh(text), None, "{text}");
        }
        // A server of one's own can tell more of them apart.
        assert!(same(
            "https://git.test/team/app",
            "ssh://git@git.test:2222/team/app.git"
        ));
        assert!(same(
            "ssh://git@git.test:22/team/app",
            "git@git.test:team/app"
        ));
        for other in [
            "https://git.test/Team/app",
            "https://git.test:8443/team/app",
            "https://www.git.test/team/app",
        ] {
            assert!(!same("https://git.test/team/app", other), "{other}");
        }
    }
}
