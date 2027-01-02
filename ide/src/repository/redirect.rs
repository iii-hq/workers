//! Where a server says that the repository is now. Git follows none of it by
//! itself: each address is looked at here first, and only one on the same host
//! is asked next.

use url::Url;

use super::address::Address;
use super::failure::{Failure, Reason};
use super::guard::Goal;
use super::lines::ADDRESS;
use super::text::shown;

/// So often a server may lead on.
pub const HOPS: usize = 5;
/// What git asks for first, below the address of a repository.
const FIRST: &str = "/info/refs?service=git-upload-pack";
/// How git answers when it was led to another address.
const MOVED: [&str; 5] = ["301", "302", "303", "307", "308"];
/// So much is read of git's own look at the server's answers.
const LOOKED: usize = 256 * 1024;
const LINE: usize = 8 * 1024;

pub fn refused(message: impl Into<String>) -> Failure {
    Failure::new(Reason::AddressRefused, message)
}

/// Whether git ended because the server leads elsewhere. Only for `https`: what
/// `ssh` prints can be the server's own words.
pub fn is_moved(printed: &str) -> bool {
    printed.lines().any(|line| {
        let code = line.rsplit_once("returned error: ").map(|(_, code)| code);
        line.starts_with("fatal: unable to access '") && code.is_some_and(|c| MOVED.contains(&c))
    })
}

/// Reads what git prints of the server's answers (`GIT_TRACE_CURL`), and keeps
/// where the last one leads. That can hold a secret, so nobody gets to see it.
#[derive(Default)]
pub struct Location {
    line: Vec<u8>,
    read: usize,
    moved: bool,
    pub to: Option<String>,
}

impl Location {
    /// `false` when it is more than is read.
    pub fn feed(&mut self, bytes: &[u8]) -> bool {
        self.read += bytes.len();
        for byte in bytes {
            if *byte == b'\n' {
                self.line_ends();
            } else if self.line.len() <= LINE {
                self.line.push(*byte);
            }
        }
        self.read <= LOOKED
    }

    fn line_ends(&mut self) {
        let line = std::mem::take(&mut self.line);
        let whole = line.len() <= LINE;
        let line = String::from_utf8_lossy(&line);
        let Some((_, header)) = line.split_once("<= Recv header: ") else {
            return;
        };
        // The server's own words, as git passes them on.
        if line.starts_with("remote: ") {
            return;
        }
        if header.starts_with("HTTP/") {
            let code = header.split_whitespace().nth(1);
            self.moved = code.is_some_and(|code| MOVED.contains(&code));
            self.to = None;
        } else if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("location")
        {
            self.to = (self.moved && whole).then(|| value.trim().to_string());
        }
    }
}

/// The address to ask next, looked at like one that somebody typed: over https,
/// at the same host and port, and without a login.
pub fn next(said: Option<&str>, goal: &Goal) -> Result<Address, Failure> {
    let home = Url::parse(&format!("{}{FIRST}", goal.address)).ok();
    let (Some(said), Some(home)) = (said, home) else {
        return Err(refused(
            "The server says that the repository is somewhere else now, but not where.",
        ));
    };
    let to = home.join(said).ok().filter(|to| to.scheme() == "https");
    let Some(to) = to else {
        return Err(refused(
            "The server says that the repository is somewhere else now, and not at an https \
             address.",
        ));
    };
    if (to.host_str(), to.port()) != (home.host_str(), home.port()) {
        // The server can repeat what a rule of the person's told it.
        if goal.rewritten {
            return Err(refused(
                "The server your git settings lead to says that the repository is on another one \
                 now. That is not followed.",
            ));
        }
        // Not the whole address: a path can be a secret too.
        let host = to.host_str().unwrap_or_default();
        let port = to.port().map(|port| format!(":{port}")).unwrap_or_default();
        return Err(refused(format!(
            "The server says that the repository is on {} now. If that is right, clone it from \
             there.",
            shown(&format!("{host}{port}"), ADDRESS)
        )));
    }
    let login = !to.username().is_empty() || to.password().is_some();
    let new = to.as_str().strip_suffix(FIRST).filter(|_| !login);
    let new = new.and_then(|new| Address::parse(new).ok());
    // GitHub's names are cut to an owner and a name, so it is asked once more.
    let new = new.filter(|new| new.is_https() && new.same_host(&goal.address));
    new.ok_or_else(|| {
        refused(
            "The server leads to a page of its own that is no repository. Look at the address in \
             a browser.",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACE: &str = "\
12:30:42.984203 http.c:941              <= Recv header, 0000000027 bytes (0x0000001b)
12:30:42.984271 http.c:953              <= Recv header: HTTP/1.1 301 Moved Permanently
12:30:42.984271 http.c:953              <= Recv header: Location: https://git.test/first
12:30:42.984271 http.c:953              <= Recv header: HTTP/2 302
12:30:42.984298 http.c:953              <= Recv header: x-a: <= Recv header: location: https://no.test/1
remote: <= Recv header: location: https://no.test/2
12:30:43.018407 http.c:953              <= Recv header: location: /acme/site/info/refs?service=git-upload-pack
fatal: unable to access 'https://git.test/acme/web/': The requested URL returned error: 302
";

    fn read(text: &str) -> Option<String> {
        let mut location = Location::default();
        // In pieces, as a pipe gives it.
        assert!(text.as_bytes().chunks(7).all(|piece| location.feed(piece)));
        location.to
    }

    #[test]
    fn the_last_answer_says_where_it_leads() {
        let to = read(TRACE);
        assert_eq!(to.as_deref(), Some(&*format!("/acme/site{FIRST}")));
        assert!(is_moved(TRACE));
        // An answer that leads nowhere can name an address all the same.
        assert_eq!(read(&TRACE.replace("HTTP/2 302", "HTTP/2 200")), None);
        let long = format!("/acme/{}", "x".repeat(LINE));
        assert_eq!(read(&TRACE.replace("/acme/site", &long)), None);
        assert!(!Location::default().feed(&vec![b'x'; LOOKED + 1]));

        for other in [
            "fatal: unable to access 'https://git.test/x/': The requested URL returned error: 404",
            "remote: fatal: unable to access 'x': The requested URL returned error: 301",
        ] {
            assert!(!is_moved(other), "{other}");
        }
    }

    #[test]
    fn only_a_repository_on_the_same_host_is_asked_next() {
        let goal = |rewritten| Goal {
            address: Address::parse("https://git.test:8443/acme/web").unwrap(),
            rewritten,
        };
        let there = "https://git.test:8443/acme/site";
        for to in [
            format!("{there}{FIRST}"),
            format!("https://GIT.test:8443/acme/site{FIRST}"),
            format!("//git.test:8443/acme/site{FIRST}"),
            format!("/acme/site{FIRST}"),
        ] {
            assert_eq!(next(Some(&to), &goal(true)).unwrap().to_string(), there);
        }

        let told = |to: &str, rewritten| {
            let refused = next(Some(to), &goal(rewritten)).unwrap_err();
            assert_eq!(refused.reason, Reason::AddressRefused);
            let told = refused.message;
            assert!(!told.contains("hunter2") && told.len() < 400, "{told}");
            told
        };
        let other = format!("https://ada:hunter2@other.test/hunter2/web{FIRST}&key=hunter2");
        assert!(told(&other, false).contains("on other.test now"));
        assert!(!told(&other, true).contains("other.test"));
        for to in ["https://git.test/acme/web", "https://git.test.:8443/x"] {
            assert!(told(to, false).contains("If that is right"), "{to}");
        }
        for to in [
            "http://git.test:8443/x",
            "ssh://git@git.test/x",
            "file:///x",
            "git.test:x",
        ] {
            assert!(told(to, false).contains("not at an https"), "{to}");
        }
        for to in [
            "https://git.test:8443/login",
            &format!("https://git.test:8443/acme/site{FIRST}&key=hunter2"),
            &format!("https://ada:hunter2@git.test:8443/acme/site{FIRST}"),
            FIRST,
        ] {
            assert!(told(to, false).contains("no repository"), "{to}");
        }
        assert!(next(None, &goal(false)).is_err());
    }
}
