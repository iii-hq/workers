//! Which repository an address leads to, for names and to find one that is
//! here already. It is read as the `ide` worker reads it
//! (`ide/src/repository/address.rs`), so that both mean the same repository.
//! Both are tested with `ide/tests/fixtures/repository-addresses.json`. It is
//! read here too as a login in it must not leave the harness.

use std::fs;
use std::io::Read;
use std::path::Path;

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use url::Url;

/// These have a repository at `<owner>/<name>`, and its pages below that.
const OWNER_AND_NAME: [&str; 3] = ["github.com", "bitbucket.org", "codeberg.org"];
/// Settings of a repository longer than this are not read.
const MOST_CONFIG: u64 = 1024 * 1024;
/// What is written as `%…` in a part that is not decoded.
const NOT_PLAIN: &AsciiSet = &CONTROLS.add(b'\\');

/// A repository, whichever way it is reached. Not `Debug`: nobody checked its
/// path yet.
#[derive(Clone, PartialEq, Eq)]
pub struct Address {
    host: String,
    path: String,
    /// As it is cloned, without a login.
    clean: String,
    /// The text had a login, which is not used.
    pub login_removed: bool,
}

impl Address {
    /// `None` for what the `ide` worker refuses, and for a path without a name
    /// at its end.
    pub fn read(text: &str) -> Option<Self> {
        let address = Self::read_once(text)?;
        // What is cloned has to be an address as well, and the same one.
        let again = Self::read_once(&address.clean)?;
        (again.clean == address.clean).then_some(address)
    }

    fn read_once(text: &str) -> Option<Self> {
        let text = text.trim();
        let odd = |c: char| c.is_control() || c.is_whitespace();
        if text.is_empty() || text.starts_with('-') || text.contains(odd) {
            return None;
        }
        let word = |s: &str| {
            s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-_.".contains(c))
        };
        if text
            .split_once("::")
            .is_some_and(|(helper, _)| word(helper))
        {
            return None;
        }
        let drive =
            text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
        if drive || text.starts_with(['/', '.', '~', '\\']) || lower(text).starts_with("file:") {
            return None;
        }
        if let Some((scheme, rest)) = text.split_once("://") {
            if is_half_a_login(rest) {
                return None;
            }
            return match lower(scheme).as_str() {
                "https" => Self::https(rest),
                "ssh" => Self::ssh(rest),
                _ => None,
            };
        }
        let user_at_host = |(user, rest): (&str, &str)| {
            let host = rest.split_once(':').map(|(host, _)| host);
            word(user) && host.is_some_and(word) && !rest.contains('@')
        };
        if text.contains('@') && !text.split_once('@').is_some_and(user_at_host) {
            return None;
        }
        if text.contains(':') {
            return Self::short(text);
        }
        let parts: Vec<&str> = text.trim_end_matches('/').split('/').collect();
        match parts[..] {
            [owner, name] if !owner.contains('.') && word(owner) && word(name) => {
                Self::https(&format!("github.com/{owner}/{name}"))
            }
            [host, _, ..] if host.contains('.') => Self::https(text),
            _ => None,
        }
    }

    fn https(rest: &str) -> Option<Self> {
        let url = Url::parse(&format!("https://{rest}")).ok()?;
        // Clone addresses have no query: where there is one, it is a key.
        let login = !url.username().is_empty() || url.password().is_some() || url.query().is_some();
        let host = url.host_str()?;
        let host = host.strip_prefix("www.").unwrap_or(host);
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
                return None;
            }
            parts.truncate(2);
        }
        let path = parts.join("/");
        // No path of a repository on the web has an `@`.
        if path.contains('@') {
            return None;
        }
        let clean = format!("https://{host}{}/{path}", port(&url));
        Self::checked(host, &path, clean, login)
    }

    fn ssh(rest: &str) -> Option<Self> {
        let url = Url::parse(&format!("ssh://{rest}")).ok()?;
        let login = url.password().is_some()
            || !matches!(url.username(), "" | "git")
            || url.query().is_some();
        let host = url.host_str()?;
        // Without what follows a `?` or `#`.
        let path = url.path().trim_matches('/');
        let user = git_user(url.username());
        let clean = format!("ssh://{user}{host}{}/{path}", port(&url));
        Self::checked(host, path, clean, login)
    }

    fn short(text: &str) -> Option<Self> {
        let (user, rest) = text.split_once('@').unwrap_or(("", text));
        let (host, path) = rest.split_once(':')?;
        if user.is_empty() {
            if matches!(&*lower(host), "http" | "https" | "ssh" | "git" | "ftp") {
                return None;
            }
            if !path.contains('/') && !path.ends_with(".git") && !host.contains('.') {
                return None;
            }
        }
        // A `/` in front is not the login's own folder.
        let to = path.trim_end_matches('/');
        let clean = format!("{}{}:{to}", git_user(user), lower(host));
        Self::checked(host, path, clean, !matches!(user, "" | "git"))
    }

    fn checked(host: &str, path: &str, clean: String, login_removed: bool) -> Option<Self> {
        if path.starts_with('-') {
            return None;
        }
        let path = path.trim_matches('/');
        // Brackets and colons as in `[::1]`.
        let known = |c: char| c.is_ascii_alphanumeric() || ".-_[]:".contains(c);
        let hidden = ["%00", "%0a", "%0d"];
        if host.is_empty()
            || host.starts_with('-')
            || !host.chars().all(known)
            || path.is_empty()
            || hidden.iter().any(|code| lower(path).contains(code))
            || (path.contains('@') && path.contains(':'))
        {
            return None;
        }
        let end = path.len() - ".git".len().min(path.len());
        let path = match path.get(end..) {
            Some(last) if last.eq_ignore_ascii_case(".git") => &path[..end],
            _ => path,
        };
        let address = Self {
            host: lower(host),
            // Of `web/.git` as well.
            path: path.trim_end_matches('/').to_string(),
            clean,
            login_removed,
        };
        (!matches!(address.name().as_str(), "" | "." | "..")).then_some(address)
    }

    pub fn same_as(&self, other: &Self) -> bool {
        self.host == other.host && lower(&self.path) == lower(&other.path)
    }

    /// What to clone, for others: it never has the login the text had.
    pub fn without_login(&self) -> &str {
        &self.clean
    }

    /// The repository's own name, as people read it.
    pub fn name(&self) -> String {
        readable(self.path.rsplit('/').next().unwrap_or_default())
    }

    /// What a project of it can be called, the best first: `web`, then
    /// `acme/web`.
    pub fn names(&self) -> Vec<String> {
        let name = self.name();
        let owner = self
            .path
            .rsplit('/')
            .nth(1)
            .filter(|owner| !owner.is_empty());
        let owner = owner.map(readable);
        let owner = owner.map(|owner| format!("{owner}/{name}"));
        [Some(name), owner].into_iter().flatten().collect()
    }
}

fn port(url: &Url) -> String {
    url.port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default()
}

/// The user every service has for this is no login.
fn git_user(user: &str) -> &'static str {
    if user == "git" { "git@" } else { "" }
}

/// `octocat:123/ab#c@host`: a login that reads like a host with a port, as it
/// has a `/`, `\`, `?` or `#` in it. `rest` is what follows `://`, as it was typed.
fn is_half_a_login(rest: &str) -> bool {
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (front, after) = rest.split_at(end);
    let is_a_host = front.contains('.') && !front.contains(':');
    !front.contains('@') && after.contains('@') && !is_a_host
}

/// Characters nobody sees, or that turn the text around them the other way.
/// As in the `ide` worker (`ide/src/repository/text.rs`).
fn is_unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

fn lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

/// `part` of an address without its `%C3%BC`. It keeps them when it would be
/// more than one part then, or none, or not what it looks like.
fn readable(part: &str) -> String {
    let odd = |c: char| c.is_control() || is_unseen(c) || matches!(c, '/' | '\\');
    let plain = |text: &str| !text.contains(odd) && text.trim() == text;
    percent_decode_str(part)
        .decode_utf8()
        .ok()
        .filter(|text| plain(text) && !matches!(&**text, "" | "." | ".."))
        .map_or_else(
            || utf8_percent_encode(part, NOT_PLAIN).to_string(),
            |text| text.into_owned(),
        )
}

/// Where the repository in `folder` came from, by its own settings. Only the
/// file is read; git is not started.
pub fn origin_of(folder: &Path) -> Option<Address> {
    let config = plain_text(&folder.join(".git/config"), MOST_CONFIG)?;
    Address::read(&origin_in(&config)?)
}

/// The text of the plain file at `path`, when it is no longer than `most`
/// bytes. Nothing else is read, on Unix also not through a link at `path`; a
/// folder above it can be one.
fn plain_text(path: &Path, most: u64) -> Option<String> {
    let mut how = fs::OpenOptions::new();
    how.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A pipe is not waited for.
        how.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = how.open(path).ok()?;
    // Of what was opened: another file can have the name by now.
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(most + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= most).then_some(text)
}

fn origin_in(config: &str) -> Option<String> {
    let mut in_origin = false;
    let mut origin = None;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            let section = line.trim_start_matches('[').split(']').next()?;
            let (kind, name) = section.split_once(char::is_whitespace).unwrap_or_default();
            in_origin = kind.eq_ignore_ascii_case("remote") && name.trim() == "\"origin\"";
        } else if in_origin
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
        {
            origin = Some(value.trim().trim_matches('"').to_string());
        }
    }
    origin
}

#[cfg(test)]
#[path = "address_tests.rs"]
mod tests;
