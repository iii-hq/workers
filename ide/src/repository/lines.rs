//! What git prints while it works: its counters, where it is led, and the
//! words it ends with.

use super::address::Address;
use super::failure::{Failure, Reason};
use super::progress::{Progress, progress_of};

/// So much of what git prints is kept for the reason it failed.
const PRINTED: usize = 16 * 1024;

/// Another host than the one that was named is for the person to name.
pub fn led_away(to: &str, address: &Address) -> Option<Failure> {
    let message = match Address::parse(to) {
        Ok(new) if new.same_host(address) => return None,
        Ok(new) => format!(
            "The server leads to another one: {new}. If that is right, clone it from that \
             address."
        ),
        Err(_) => "The server leads to something that is not a repository's address.".into(),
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

        let address = Address::parse("https://git.test/acme/web").unwrap();
        assert!(led_away("https://GIT.test/acme/site/", &address).is_none());
        let away = led_away("https://octocat:hunter2@other.test/x/y", &address).unwrap();
        assert_eq!(away.reason, Reason::AddressRefused);
        assert!(
            away.message.contains("https://other.test/x/y."),
            "{}",
            away.message
        );
        assert!(!away.message.contains("hunter2"), "{}", away.message);
        for to in [
            "https://git.test:8443/acme/web",
            "http://git.test/x",
            "hunter2",
        ] {
            let away = led_away(to, &address).unwrap();
            assert!(!away.message.contains("hunter2"), "{}", away.message);
        }
    }
}
