use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{Code, is_host, present};
use crate::cookie::{MAX_OTHER_HOSTS, belongs, is_of, text};
use crate::{Cookie, LeftOut, SameSite, SiteCookies};

const SAME_SITE: [(SameSite, &str); 3] = [
    (SameSite::Strict, "Strict"),
    (SameSite::Lax, "Lax"),
    (SameSite::None, "None"),
];

// What goes out borrows, so no name or value is copied on the way.

#[derive(Serialize)]
struct ContentOut<'a> {
    sites: Vec<SiteOut<'a>>,
}

#[derive(Serialize)]
struct SiteOut<'a> {
    site: &'a str,
    cookies: Vec<CookieOut<'a>>,
    left_out: LeftOutOut<'a>,
}

#[derive(Serialize)]
struct LeftOutOut<'a> {
    #[serde(flatten)]
    counted: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    other_host: Option<OtherHostOut<'a>>,
}

#[derive(Serialize)]
struct OtherHostOut<'a> {
    cookies: usize,
    hosts: &'a BTreeSet<String>,
}

#[derive(Serialize)]
struct CookieOut<'a> {
    name: &'a str,
    value: &'a str,
    domain: &'a str,
    host_only: bool,
    path: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires: Option<i64>,
    secure: bool,
    http_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    same_site: Option<&'static str>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContentIn {
    sites: Vec<SiteIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SiteIn {
    site: String,
    cookies: Vec<CookieIn>,
    left_out: LeftOutIn,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CookieIn {
    name: Zeroizing<String>,
    value: Zeroizing<String>,
    domain: String,
    host_only: bool,
    path: String,
    #[serde(default, deserialize_with = "present")]
    expires: Option<i64>,
    secure: bool,
    http_only: bool,
    #[serde(default, deserialize_with = "present")]
    same_site: Option<String>,
}

/// Fields and not a map: a map would let a reason be there twice.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LeftOutIn {
    #[serde(default, deserialize_with = "present")]
    partitioned: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    container: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    locked: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    expired: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    unreadable: Option<usize>,
    #[serde(default, deserialize_with = "present")]
    other_host: Option<OtherHostIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OtherHostIn {
    cookies: usize,
    hosts: Vec<String>,
}

impl OtherHostIn {
    /// The hosts, when they are ones this site can have and `only` doesn't name.
    fn hosts(self, site: &str, only: Option<&[String]>) -> Option<BTreeSet<String>> {
        let bounded =
            (1..=MAX_OTHER_HOSTS).contains(&self.hosts.len()) && self.hosts.len() <= self.cookies;
        let in_order = self.hosts.windows(2).all(|pair| pair[0] < pair[1]);
        let others = only.is_some()
            && self
                .hosts
                .iter()
                .all(|host| is_host(host) && belongs(host, true, site) && !is_of(host, only));
        (bounded && in_order && others).then(|| self.hosts.into_iter().collect())
    }
}

impl LeftOutIn {
    /// `None` when a reason has nothing to it.
    fn counts(&self) -> Option<BTreeMap<LeftOut, usize>> {
        [
            (LeftOut::Partitioned, self.partitioned),
            (LeftOut::Container, self.container),
            (LeftOut::Locked, self.locked),
            (LeftOut::Expired, self.expired),
            (LeftOut::Damaged, self.unreadable),
            (
                LeftOut::OtherHost,
                self.other_host.as_ref().map(|other| other.cookies),
            ),
        ]
        .into_iter()
        .filter_map(|(why, count)| Some((why, count?)))
        .map(|(why, count)| (count > 0).then_some((why, count)))
        .collect()
    }
}

/// Whether the format can carry the cookie as it is.
fn fits(cookie: &Cookie, site: &str) -> bool {
    is_host(&cookie.host)
        && belongs(&cookie.host, cookie.host_only, site)
        && cookie.path.starts_with('/')
        && text(cookie.path.as_bytes()).is_some()
}

/// The content of a package. A cookie the format can't carry is left out here,
/// and counted, so that the count shown to the person is right.
pub(super) fn write(sites: &mut [SiteCookies]) -> Option<Zeroizing<Vec<u8>>> {
    let mut size = 64;
    for site in &mut *sites {
        for cookie in &mut site.cookies {
            cookie.host.make_ascii_lowercase();
        }
        let before = site.cookies.len();
        let name = &site.site;
        site.cookies.retain(|cookie| fits(cookie, name));
        for _ in site.cookies.len()..before {
            site.leave_out(LeftOut::Damaged);
        }
        let hosts: usize = site.other_hosts.iter().map(|host| host.len() + 3).sum();
        size += 256 + site.site.len() + hosts;
        for cookie in &site.cookies {
            let texts = cookie.name.expose().len()
                + cookie.value.expose().len()
                + cookie.host.len()
                + cookie.path.len();
            // Quoted, a character takes two bytes at most.
            size += 256 + 2 * texts;
        }
    }
    let content = ContentOut {
        // One whose name the format can't carry has no cookies left either, and
        // would only make the receiver refuse the others.
        sites: sites
            .iter()
            .filter(|site| is_host(&site.site))
            .map(site_out)
            .collect(),
    };
    // Large enough from the start: growing would leave copies behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(size));
    serde_json::to_writer(&mut *bytes, &content).ok()?;
    Some(bytes)
}

fn site_out(site: &SiteCookies) -> SiteOut<'_> {
    SiteOut {
        site: &site.site,
        cookies: site
            .cookies
            .iter()
            .map(|cookie| CookieOut {
                name: cookie.name.expose(),
                value: cookie.value.expose(),
                domain: &cookie.host,
                host_only: cookie.host_only,
                path: &cookie.path,
                expires: cookie.expires,
                secure: cookie.secure,
                http_only: cookie.http_only,
                same_site: SAME_SITE.iter().find_map(|(same_site, name)| {
                    (*same_site == cookie.same_site).then_some(*name)
                }),
            })
            .collect(),
        left_out: LeftOutOut {
            counted: LeftOut::COUNTED
                .iter()
                .filter_map(|(why, name)| Some((*name, *site.left_out.get(why)?)))
                .collect(),
            other_host: site
                .left_out
                .get(&LeftOut::OtherHost)
                .map(|&cookies| OtherHostOut {
                    cookies,
                    hosts: &site.other_hosts,
                }),
        },
    }
}

/// What the code's receiver keeps of a package: with a service, only the cookies
/// of its hosts. The others are dropped here and counted, whatever the sender
/// was told. `None` when anything breaks a rule. It doesn't say what: the reason
/// could quote the content.
pub(super) fn read(content: &[u8], code: &Code) -> Option<Vec<SiteCookies>> {
    let content: ContentIn = serde_json::from_slice(content).ok()?;
    let mut names = BTreeSet::new();
    let mut sites = Vec::with_capacity(content.sites.len());
    for site in content.sites {
        let once = names.insert(site.site.clone());
        if !once || !is_host(&site.site) {
            return None;
        }
        let only = code.purpose().sites.hosts();
        let left_out = site.left_out.counts()?;
        let other_hosts = match site.left_out.other_host {
            Some(other) => other.hosts(&site.site, only)?,
            None => BTreeSet::new(),
        };
        let cookies: Vec<Cookie> = site
            .cookies
            .into_iter()
            .map(|cookie| cookie_in(cookie).filter(|cookie| fits(cookie, &site.site)))
            .collect::<Option<_>>()?;
        let mut site = SiteCookies {
            site: site.site,
            cookies,
            left_out,
            other_hosts,
        };
        site.keep_only(only);
        sites.push(site);
    }
    Some(sites)
}

fn cookie_in(cookie: CookieIn) -> Option<Cookie> {
    let same_site = match cookie.same_site.as_deref() {
        None => SameSite::Unspecified,
        Some(said) => SAME_SITE
            .iter()
            .find_map(|(same_site, name)| (*name == said).then_some(*same_site))?,
    };
    Some(Cookie {
        name: text(cookie.name.as_bytes())?,
        value: text(cookie.value.as_bytes())?,
        host: cookie.domain,
        host_only: cookie.host_only,
        path: cookie.path,
        secure: cookie.secure,
        http_only: cookie.http_only,
        expires: cookie.expires,
        same_site,
    })
}
