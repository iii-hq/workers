//! What git prints while it works: its counters, where it is led, and the
//! words it ends with.

use super::address::Address;
use super::failure::{Failure, Reason};
use super::guard::Goal;
use super::progress::{Progress, progress_of};
use super::text::shown;

/// So much of what git prints is kept for the reason it failed.
const PRINTED: usize = 16 * 1024;
/// So much of an address a server names.
pub const ADDRESS: usize = 200;

/// Another host than the one git was to go to is for the person to name. A
/// server can put this line into its own words, so it is what the server says.
pub fn led_away(to: &str, goal: &Goal) -> Option<Failure> {
    let https = to.starts_with("https://");
    let new = Address::parse(to).ok().filter(|_| https);
    let message = match new {
        Some(new) if new.same_host(&goal.address) => return None,
        // The server can repeat what a rule of the person's told it.
        Some(_) if goal.rewritten => {
            "The server your git settings lead to says that the repository is on another one now. \
             That is not followed."
                .into()
        }
        Some(new) => format!(
            "The server says that the repository is at {} now. If that is right, clone it from \
             there.",
            shown(&new.to_string(), ADDRESS)
        ),
        None => "The server says that the repository is somewhere else now, and not at an https \
                 address."
            .into(),
    };
    Some(Failure::new(Reason::AddressRefused, message))
}

/// Git draws a counter again and again in one line, with `\r` in between.
pub struct Lines {
    line: Vec<u8>,
    pub printed: String,
    /// Whether what git says of a redirect is git's: `ssh` passes on what the
    /// server itself says.
    redirects: bool,
    pub led_to: Option<String>,
}

impl Lines {
    pub fn new(redirects: bool) -> Self {
        Self {
            line: Vec::new(),
            printed: String::new(),
            redirects,
            led_to: None,
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Progress> {
        let mut heard = Vec::new();
        for byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                heard.extend(self.line_ends());
            } else if self.line.len() < PRINTED {
                self.line.push(*byte);
            }
        }
        heard
    }

    pub fn line_ends(&mut self) -> Option<Progress> {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        let progress = progress_of(&line);
        if progress.is_none() {
            if self.redirects
                && let Some(to) = line.strip_prefix("warning: redirecting to ")
            {
                self.led_to = Some(to.trim().to_string());
            }
            self.printed.push_str(&line);
            self.printed.push('\n');
            // The reason comes last, and a server can say a lot before it.
            while self.printed.len() > PRINTED {
                let end = self.printed.find('\n').map(|end| end + 1);
                self.printed.drain(..end.unwrap_or(self.printed.len()));
            }
        }
        progress
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_heard_and_the_last_words_are_kept() {
        let mut lines = Lines::new(true);
        assert!(lines.feed(b"Receiving objects:  10% (1/1").is_empty());
        let heard = lines.feed(b"0)\rReceiving objects:  20% (2/10)\rremote: hi\n");
        let percent: Vec<_> = heard.iter().map(|p| p.percent).collect();
        assert_eq!(percent, [Some(10), Some(20)]);
        for _ in 0..2000 {
            lines.feed(b"remote: a server can say a lot\n");
        }
        lines.feed(b"fatal: the reason\n");
        assert!(lines.printed.len() <= PRINTED);
        assert!(lines.printed.ends_with("fatal: the reason\n"));
    }

    #[test]
    fn only_git_itself_says_where_it_is_led() {
        let said = b"remote: warning: redirecting to https://a.b/c\n\
                     warning: redirecting to https://git.test/acme/site/\n";
        let mut https = Lines::new(true);
        https.feed(said);
        assert_eq!(https.led_to.as_deref(), Some("https://git.test/acme/site/"));
        let mut ssh = Lines::new(false);
        ssh.feed(said);
        assert_eq!(ssh.led_to, None);

        let goal = |rewritten| Goal {
            address: Address::parse("https://git.test/acme/web").unwrap(),
            rewritten,
        };
        assert!(led_away("https://GIT.test/acme/site/", &goal(false)).is_none());
        let away = |to: &str, rewritten| {
            let away = led_away(to, &goal(rewritten)).unwrap();
            assert_eq!(away.reason, Reason::AddressRefused);
            assert!(!away.message.contains("hunter2"), "{}", away.message);
            away.message
        };
        let told = away("https://octocat:hunter2@other.test/x/y", false);
        assert!(told.starts_with("The server says"), "{told}");
        assert!(told.contains("https://other.test/x/y now"), "{told}");
        let long = away(&format!("https://other.test/{}", "x".repeat(5000)), false);
        assert!(long.chars().count() < 400, "{long}");
        away("https://git.test:8443/acme/web", false);
        // Not at an address of the kind git was to go to.
        for to in [
            "http://git.test/x",
            "ssh://git@git.test/x",
            "acme/hunter2",
            "hunter2",
        ] {
            let told = away(to, false);
            assert!(told.contains("not at an https address"), "{told}");
        }
        // A rule of the person's led there, and what it holds stays theirs.
        let told = away("https://other.test/hunter2/acme/web", true);
        assert!(!told.contains("other.test"), "{told}");
    }
}
