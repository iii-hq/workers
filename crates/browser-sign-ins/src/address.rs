//! The computer sign-ins are sent to. The person types its address: the
//! program never takes one from a code, a link or a file.

use std::fmt;
use std::net::IpAddr;

use url::Url;

/// Where iii is open, such as `https://iii.example.com`: a computer, and nothing
/// after its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    /// `scheme://host:port`, a foreign letter in the name written out (`xn--`).
    origin: String,
    host: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressError {
    NotAnAddress,
    /// Something comes after the computer's name.
    MoreThanAnAddress,
    /// `http` to another computer.
    NotEncrypted,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAnAddress => {
                "That isn't an address. It looks like https://iii.example.com, as in your browser."
            }
            Self::MoreThanAnAddress => {
                "Only the part up to the end of the computer's name, please, without what follows it."
            }
            Self::NotEncrypted => {
                "That connection isn't encrypted. Sign-ins go only to an address with https, or to \
                 this computer itself."
            }
        })
    }
}

impl std::error::Error for AddressError {}

impl Address {
    pub fn parse(typed: &str) -> Result<Self, AddressError> {
        let url = Url::parse(typed.trim()).map_err(|_| AddressError::NotAnAddress)?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err(AddressError::NotAnAddress);
        }
        let host = url.host_str().ok_or(AddressError::NotAnAddress)?;
        let bare = url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none();
        if !bare {
            return Err(AddressError::MoreThanAnAddress);
        }
        if url.scheme() == "http" && !is_this_computer(host) {
            return Err(AddressError::NotEncrypted);
        }
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            host: host.to_string(),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.origin
    }

    /// The computer's name.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The name somebody registered, which says whose computer it is: `evil.net`
    /// for `iii.example.com.evil.net`. `None` for an address of numbers,
    /// `localhost` and a name without an owner.
    #[must_use]
    pub fn belongs_to(&self) -> Option<&str> {
        if bare_ip(&self.host).is_some() {
            return None;
        }
        psl::domain_str(&self.host)
    }

    /// Whether the person named whose computer this is. What stands before the
    /// registered name can be anything, so it doesn't count: it takes the whole
    /// name of the computer, the registered name, or what is before its ending
    /// (`evil`). A part of it isn't enough: a part of `example-login` is `example`.
    #[must_use]
    pub fn is_called(&self, typed: &str) -> bool {
        let typed = typed.trim().to_ascii_lowercase();
        if typed == self.host {
            return true;
        }
        let Some(registered) = self.belongs_to() else {
            return false;
        };
        let own = registered
            .split_once('.')
            .map_or(registered, |(own, _)| own);
        typed == registered || typed == own
    }
}

fn bare_ip(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

fn is_this_computer(host: &str) -> bool {
    match bare_ip(host) {
        Some(ip) => ip.is_loopback(),
        None => host == "localhost" || host.ends_with(".localhost"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_this_computer() {
        for good in [
            "https://iii.example.com",
            " https://iii.example.com/ ",
            "https://iii.example.com:8443",
            "https://192.0.2.7",
            "http://localhost:3113",
            "http://iii.localhost",
            "http://127.0.0.1:3113",
            "http://[::1]:3113",
        ] {
            assert!(Address::parse(good).is_ok(), "{good}");
        }
        for (bad, why) in [
            ("http://iii.example.com", AddressError::NotEncrypted),
            ("http://192.168.1.2", AddressError::NotEncrypted),
            ("http://localhost.example.com", AddressError::NotEncrypted),
            ("ws://localhost", AddressError::NotAnAddress),
            ("iii.example.com", AddressError::NotAnAddress),
            ("", AddressError::NotAnAddress),
            (
                "https://iii.example.com/chat",
                AddressError::MoreThanAnAddress,
            ),
            (
                "https://iii.example.com/#code",
                AddressError::MoreThanAnAddress,
            ),
            (
                "https://iii.example.com/?to=x",
                AddressError::MoreThanAnAddress,
            ),
            (
                "https://bank.example@evil.example",
                AddressError::MoreThanAnAddress,
            ),
        ] {
            assert_eq!(Address::parse(bad), Err(why), "{bad}");
        }
    }

    #[test]
    fn a_foreign_letter_in_the_name_is_written_out() {
        // The first letter is a Cyrillic one.
        let address = Address::parse("https://\u{430}pple.example").unwrap();
        assert!(address.host().starts_with("xn--"), "{}", address.host());
    }

    #[test]
    fn only_the_registered_name_says_whose_computer_it_is() {
        let address = Address::parse("https://iii.example.com.evilcorp.co.uk").unwrap();
        assert_eq!(address.belongs_to(), Some("evilcorp.co.uk"));
        for good in [
            "evilcorp",
            " EvilCorp ",
            "evilcorp.co.uk",
            "iii.example.com.evilcorp.co.uk",
        ] {
            assert!(address.is_called(good), "{good}");
        }
        for bad in [
            "",
            "iii",
            "example",
            "example.com",
            "iii.example.com",
            "evi",
            "evil",
            "corp",
            "co.uk",
            ".co.uk",
            "https",
            "yes",
            "copy",
        ] {
            assert!(!address.is_called(bad), "{bad}");
        }
    }

    #[test]
    fn a_name_that_only_looks_like_the_persons_is_no_yes() {
        let address = Address::parse("https://iii.mycompany-login.net").unwrap();
        for bad in ["mycompany", "mycompany.net", "login", "iii.mycompany.net"] {
            assert!(!address.is_called(bad), "{bad}");
        }
        assert!(address.is_called("mycompany-login"));
    }

    #[test]
    fn a_short_name_and_one_without_an_owner_are_typed_whole() {
        let short = Address::parse("https://iii.x1.io").unwrap();
        assert!(short.is_called("x1") && short.is_called("x1.io") && !short.is_called("x"));
        for (address, name) in [
            ("https://192.0.2.7", "192.0.2.7"),
            ("http://localhost:3113", "localhost"),
            ("https://wiki", "wiki"),
        ] {
            let address = Address::parse(address).unwrap();
            assert_eq!(address.belongs_to(), None);
            assert!(address.is_called(name) && !address.is_called(&name[..name.len() - 1]));
        }
    }
}
