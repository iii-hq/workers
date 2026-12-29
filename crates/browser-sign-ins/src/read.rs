// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc. MIT License, see NOTICE.

//! What can be asked about a profile: its sites, and the cookies of some.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::cookie::{LeftOut, Seen, Site, SiteCookies, is_of, site_of};
use crate::database::with_copy;
use crate::host::Host;
use crate::keys::{KeyError, KeyRequest, KeyStore};
use crate::sources::{self, Blocked, Browser, Engine};
use crate::{chromium, firefox, running, safari, unix_now};

/// Why a profile couldn't be read. Never quotes what was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// That browser isn't here.
    UnknownBrowser,
    /// That profile isn't one of the browser's.
    UnknownProfile,
    Blocked(Blocked),
    /// The browser runs, or something else holds its file.
    InUse,
    Key(KeyError),
    Unreadable,
    /// The browser left something in it that only the browser can finish.
    LeftUnfinished,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownBrowser => f.write_str("That browser isn't here any more."),
            Self::UnknownProfile => f.write_str("That profile isn't there any more."),
            Self::Blocked(why) => why.fmt(f),
            Self::InUse => f.write_str("The browser is running and holds its file."),
            Self::Key(why) => why.fmt(f),
            Self::Unreadable => f.write_str("Its cookies can't be read."),
            Self::LeftUnfinished => {
                f.write_str("The browser left its cookies in a state that only it can tidy up.")
            }
        }
    }
}

impl std::error::Error for ReadError {}

/// The sites of a profile, by name, with how many cookies each has. Asks for
/// no key and decrypts nothing. With `only`, the sites these hosts are in, and
/// only their own cookies count as ones that can be copied.
pub fn sites(
    host: &Host,
    browser: &str,
    profile: &Path,
    only: Option<&[String]>,
) -> Result<Vec<Site>, ReadError> {
    let found = Found::new(host, browser, profile)?;
    let wanted: Option<BTreeSet<String>> =
        only.map(|hosts| hosts.iter().map(|host| site_of(host)).collect());
    let mut sites: BTreeMap<String, Site> = BTreeMap::new();
    for cookie in found.seen(now())? {
        let name = site_of(&cookie.host);
        if wanted.as_ref().is_some_and(|sites| !sites.contains(&name)) {
            continue;
        }
        let site = sites.entry(name.clone()).or_insert(Site {
            name,
            cookies: 0,
            left_out: 0,
        });
        match stays_behind(&cookie, only) {
            None => site.cookies += 1,
            Some(_) => site.left_out += 1,
        }
    }
    Ok(sites.into_values().collect())
}

/// The cookies of the `picked` sites, one entry for each of them, also for one
/// without cookies. Nothing of another site is read beyond its host, and the
/// key is asked for only when a picked cookie needs it, after the copy of the
/// database is closed. With `only`, the same holds for a cookie that is of none
/// of these hosts.
pub fn read(
    host: &Host,
    keys: &dyn KeyStore,
    browser: &str,
    profile: &Path,
    picked: &BTreeSet<String>,
    only: Option<&[String]>,
) -> Result<Vec<SiteCookies>, ReadError> {
    let found = Found::new(host, browser, profile)?;
    let now = now();
    let mut sites: BTreeMap<String, SiteCookies> = picked
        .iter()
        .map(|site| (site.clone(), SiteCookies::new(site)))
        .collect();

    // From one state of the database: what is counted is what is read.
    match found.browser.engine {
        Engine::Chromium => {
            let (seen, rows) = with_copy(&found.file, |copy| {
                let seen = chromium::seen(copy, now)?;
                let rows = chromium::rows(copy, &hosts_of(&seen, picked, only), now)?;
                Ok((seen, rows))
            })?;
            count_left_out(&mut sites, &seen, only);
            let request = KeyRequest {
                os: host.os,
                browser: found.browser.name,
                keychain: found.browser.keychain,
                application: found.browser.keyring_application,
            };
            chromium::decrypt_into(&mut sites, rows, keys, &request)?;
        }
        Engine::Firefox => {
            let seen = with_copy(&found.file, |copy| {
                let seen = firefox::seen(copy, now)?;
                firefox::read_into(&mut sites, copy, &hosts_of(&seen, picked, only), now)?;
                Ok(seen)
            })?;
            count_left_out(&mut sites, &seen, only);
        }
        Engine::Safari => {
            let file = safari::load(&found.file)?;
            let seen = safari::seen(&file, now)?;
            safari::read_into(&mut sites, &file, &hosts_of(&seen, picked, only), now)?;
            count_left_out(&mut sites, &seen, only);
        }
    }
    Ok(sites.into_values().collect())
}

/// The hosts, as stored, whose cookies are read.
fn hosts_of(seen: &[Seen], picked: &BTreeSet<String>, only: Option<&[String]>) -> Vec<String> {
    let hosts: BTreeSet<&String> = seen.iter().map(|cookie| &cookie.host).collect();
    hosts
        .into_iter()
        .filter(|host| picked.contains(&site_of(host)) && is_of(host, only))
        .cloned()
        .collect()
}

fn stays_behind(cookie: &Seen, only: Option<&[String]>) -> Option<LeftOut> {
    if is_of(&cookie.host, only) {
        cookie.left_out
    } else {
        Some(LeftOut::OtherHost)
    }
}

fn count_left_out(
    sites: &mut BTreeMap<String, SiteCookies>,
    seen: &[Seen],
    only: Option<&[String]>,
) {
    for cookie in seen {
        if let Some(why) = stays_behind(cookie, only)
            && let Some(site) = sites.get_mut(&site_of(&cookie.host))
        {
            match why {
                LeftOut::OtherHost => site.leave_out_of(&cookie.host),
                _ => site.leave_out(why),
            }
        }
    }
}

/// A profile that was looked up just now, and the file with its cookies.
struct Found {
    browser: &'static Browser,
    file: PathBuf,
}

impl Found {
    /// The path has to be one the browser lists at this moment, so a caller
    /// can't lead this to a file elsewhere.
    fn new(host: &Host, browser: &str, profile: &Path) -> Result<Self, ReadError> {
        let source = Browser::by_id(browser)
            .and_then(|browser| sources::source(host, browser))
            .ok_or(ReadError::UnknownBrowser)?;
        if let Some(why) = source.blocked {
            return Err(ReadError::Blocked(why));
        }
        let profile = source
            .profiles
            .iter()
            .find(|listed| listed.directory == profile)
            .ok_or(ReadError::UnknownProfile)?;
        if running::is_running(host, source.browser, &profile.directory) {
            return Err(ReadError::InUse);
        }
        let file = source
            .browser
            .cookie_file(&profile.directory)
            .ok_or(ReadError::UnknownProfile)?;
        Ok(Self {
            browser: source.browser,
            file,
        })
    }

    fn seen(&self, now: i64) -> Result<Vec<Seen>, ReadError> {
        match self.browser.engine {
            Engine::Chromium => with_copy(&self.file, |copy| chromium::seen(copy, now)),
            Engine::Firefox => with_copy(&self.file, |copy| firefox::seen(copy, now)),
            Engine::Safari => safari::seen(&safari::load(&self.file)?, now),
        }
    }
}

fn now() -> i64 {
    i64::try_from(unix_now()).unwrap_or(0)
}
