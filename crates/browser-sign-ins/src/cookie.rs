use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;

use crate::Secret;
use crate::wire::is_host;

/// What a cookie says about requests from other sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameSite {
    /// The cookie says nothing, or something unknown. It has to stay that way:
    /// guessing `None` would send it along with more requests.
    Unspecified,
    None,
    Lax,
    Strict,
}

/// A cookie of a picked site, as its browser holds it.
pub struct Cookie {
    /// Without a leading dot.
    pub host: String,
    /// Only for `host` itself, not for hosts below it. It has to be written
    /// without a domain: naming one would widen it.
    pub host_only: bool,
    pub name: Secret,
    pub value: Secret,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Seconds since the Unix epoch; `None` ends with the browser.
    pub expires: Option<i64>,
    pub same_site: SameSite,
}

impl Cookie {
    /// The domain to name when setting it: `None` for a host-only cookie.
    #[must_use]
    pub fn domain(&self) -> Option<String> {
        (!self.host_only).then(|| format!(".{}", self.host))
    }
}

/// Nothing of a cookie, not its host or path either: a path can carry an id.
impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cookie([hidden])")
    }
}

/// Why a cookie stays behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftOut {
    /// Counts only inside another site. Without that part it would count
    /// everywhere.
    Partitioned,
    /// Of a Firefox container or a private window, which are apart on purpose.
    Container,
    /// Encrypted with a key that isn't at hand.
    Locked,
    Expired,
    /// Not text, or with characters no cookie has.
    Damaged,
    /// Of none of the hosts that were asked for.
    OtherHost,
}

/// A site in a profile. Carries no cookie, only how many there are.
#[cfg(feature = "program")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub name: String,
    /// How many can be copied, as far as can be told without decrypting them.
    pub cookies: usize,
    /// How many can't.
    pub left_out: usize,
}

/// The cookies of one picked site, and what of it stays behind.
#[derive(Debug)]
pub struct SiteCookies {
    pub site: String,
    pub cookies: Vec<Cookie>,
    pub left_out: BTreeMap<LeftOut, usize>,
    /// The hosts of the ones left out as [`LeftOut::OtherHost`], the first
    /// [`MAX_OTHER_HOSTS`] of them.
    pub other_hosts: BTreeSet<String>,
}

/// How many hosts are named for the cookies of other hosts that stay behind.
pub const MAX_OTHER_HOSTS: usize = 16;

impl SiteCookies {
    #[cfg(any(test, feature = "program"))]
    pub(crate) fn new(site: &str) -> Self {
        Self {
            site: site.to_string(),
            cookies: Vec::new(),
            left_out: BTreeMap::new(),
            other_hosts: BTreeSet::new(),
        }
    }

    /// The entry of the site `host` belongs to, made when it is the first.
    #[cfg(feature = "program")]
    pub(crate) fn of<'a>(sites: &'a mut BTreeMap<String, Self>, host: &str) -> &'a mut Self {
        let site = site_of(host);
        sites
            .entry(site.clone())
            .or_insert_with(|| Self::new(&site))
    }

    /// Drops every cookie that is of none of these hosts, and counts it.
    pub(crate) fn keep_only(&mut self, hosts: Option<&[String]>) {
        let (kept, others) = std::mem::take(&mut self.cookies)
            .into_iter()
            .partition(|cookie| is_of(&cookie.host, hosts));
        self.cookies = kept;
        for cookie in others {
            self.leave_out_of(&cookie.host);
        }
    }

    /// Counts a cookie of another host, and notes which.
    pub(crate) fn leave_out_of(&mut self, host: &str) {
        let host = bare_host(host).to_ascii_lowercase();
        if !is_host(&host) {
            return self.leave_out(LeftOut::Damaged);
        }
        self.leave_out(LeftOut::OtherHost);
        self.other_hosts.insert(host);
        if self.other_hosts.len() > MAX_OTHER_HOSTS {
            self.other_hosts.pop_last();
        }
    }

    pub(crate) fn leave_out(&mut self, why: LeftOut) {
        *self.left_out.entry(why).or_default() += 1;
    }
}

impl LeftOut {
    /// The reasons that are only counted, with their names in `wire/FORMAT.md`.
    pub(crate) const COUNTED: [(Self, &'static str); 5] = [
        (Self::Partitioned, "partitioned"),
        (Self::Container, "container"),
        (Self::Locked, "locked"),
        (Self::Expired, "expired"),
        (Self::Damaged, "unreadable"),
    ];
}

/// A cookie seen while counting: its host as stored, and whether it stays
/// behind anyway.
#[cfg(feature = "program")]
pub(crate) struct Seen {
    pub host: String,
    pub left_out: Option<LeftOut>,
}

/// A name or a value as text. Never repaired: with a byte replaced it would be
/// another one, and a control character is a sign of a wrong key.
pub(crate) fn text(bytes: &[u8]) -> Option<Secret> {
    let text = std::str::from_utf8(bytes).ok()?;
    let clean = !text.chars().any(|c| c.is_control() && c != '\t');
    clean.then(|| Secret::new(text.to_string()))
}

/// The host without the dot that marks a cookie for the hosts below it too.
pub(crate) fn bare_host(host: &str) -> &str {
    host.strip_prefix('.').unwrap_or(host)
}

/// Whether a cookie with this host is of one of `hosts`; `None` stands for all.
/// Exactly that host: a cookie for all of `example.com` opens more than
/// `app.example.com`, although a browser would send it there.
pub(crate) fn is_of(host: &str, hosts: Option<&[String]>) -> bool {
    let host = bare_host(host);
    hosts.is_none_or(|hosts| hosts.iter().any(|named| named.eq_ignore_ascii_case(host)))
}

/// Whether a cookie may belong to `site`: its host is the site or below it, and
/// where there is no registrable domain, only the very host.
pub(crate) fn belongs(host: &str, host_only: bool, site: &str) -> bool {
    let registrable = site.parse::<IpAddr>().is_err()
        && !site.starts_with('[')
        && psl::domain_str(site).is_some();
    if registrable {
        site_of(host) == site
    } else {
        host == site && host_only
    }
}

/// The site a cookie's host belongs to: `accounts.example.co.uk` is part of
/// `example.co.uk`. An address, `localhost` and a public suffix stand alone.
#[must_use]
pub fn site_of(host: &str) -> String {
    let host = bare_host(host).to_ascii_lowercase();
    let address = host.trim_start_matches('[').trim_end_matches(']');
    if address.parse::<IpAddr>().is_ok() {
        return host;
    }
    match psl::domain_str(&host) {
        Some(domain) => domain.to_string(),
        None => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(host: &str, host_only: bool, secure: bool) -> Cookie {
        Cookie {
            host: host.to_string(),
            host_only,
            name: Secret::new("made-up-name".to_string()),
            value: Secret::new("made-up-value".to_string()),
            path: "/made-up-path".to_string(),
            secure,
            http_only: true,
            expires: None,
            same_site: SameSite::Lax,
        }
    }

    #[test]
    fn hosts_group_by_registrable_domain() {
        for (host, site) in [
            (".example.com", "example.com"),
            ("accounts.example.co.uk", "example.co.uk"),
            ("Shop.Example.com", "example.com"),
            ("someone.github.io", "someone.github.io"),
            ("localhost", "localhost"),
            ("192.168.1.20", "192.168.1.20"),
            ("[::1]", "[::1]"),
        ] {
            assert_eq!(site_of(host), site, "{host}");
        }
    }

    #[test]
    fn a_cookie_is_of_a_host_only_when_it_names_that_very_host() {
        let hosts = ["app.example.com".to_string()];
        assert!(is_of("app.example.com", Some(&hosts)));
        assert!(is_of(".App.example.com", Some(&hosts)));
        for other in [".example.com", "a.app.example.com", "example.com"] {
            assert!(!is_of(other, Some(&hosts)), "{other}");
            assert!(is_of(other, None), "{other}");
        }
    }

    #[test]
    fn a_host_only_cookie_names_no_domain() {
        assert_eq!(cookie("example.test", true, true).domain(), None);
        assert_eq!(
            cookie("example.test", false, true).domain().as_deref(),
            Some(".example.test")
        );
    }

    #[test]
    fn debug_shows_nothing_of_a_cookie() {
        let mut site = SiteCookies::new("example.test");
        site.cookies
            .push(cookie("secret-host.example.test", true, true));
        let printed = format!("{site:?}");
        assert!(!printed.contains("made-up"), "{printed}");
        assert!(!printed.contains("secret-host"), "{printed}");
    }
}
