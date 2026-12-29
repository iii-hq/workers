//! Putting copied sign-ins into a profile. This is the one place where copied
//! sign-ins meet the profiles and their browsers.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::{
    browser as cdp_browser, network as cdp_network, storage as cdp_storage, target as cdp_target,
};
use iii_browser_sign_ins::{Cookie, SameSite, SiteCookies, site_of};
use tokio::sync::MutexGuard;

use super::Sessions;
use crate::config::BrowserEngine;
use crate::functions::cookies::CookieSpec;
use crate::profile::create_private_dir;
use crate::profiles::{DEFAULT_ID, Profile};

/// How long the page used for this may take to close.
const CLOSE: Duration = Duration::from_secs(5);

/// How long a browser that broke off may take to say that it is still there.
const ANSWER: Duration = Duration::from_secs(5);

/// What became of one site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub site: String,
    pub loaded: usize,
    /// How many the browser refused.
    pub refused: usize,
}

/// What became of all of them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Loading {
    pub placed: Vec<Placed>,
    /// The site at which it broke off. It may have some of the old cookies and
    /// some of the new ones, and the sites after it weren't begun.
    pub broke_off_at: Option<String>,
    /// It broke off because the browser itself ended. It writes its cookies to
    /// the disk a while after it took them, so the sites in `placed` may not
    /// have them either.
    pub browser_ended: bool,
}

/// An empty page in the profile's browser. While it lives no other browser
/// starts or closes.
struct ProfilePage<'a> {
    page: Page,
    _alone: MutexGuard<'a, ()>,
}

fn spec(cookie: &Cookie) -> CookieSpec {
    CookieSpec {
        name: cookie.name.expose().to_string(),
        value: cookie.value.expose().to_string(),
        domain: Some(cookie.host.clone()),
        host_only: Some(cookie.host_only),
        path: Some(cookie.path.clone()),
        // Whole seconds of a date: far below what an f64 can't hold.
        expires: cookie.expires.map(|at| at as f64),
        secure: Some(cookie.secure),
        http_only: Some(cookie.http_only),
        same_site: match cookie.same_site {
            SameSite::Strict => Some("Strict".to_string()),
            SameSite::Lax => Some("Lax".to_string()),
            SameSite::None => Some("None".to_string()),
            SameSite::Unspecified => None,
        },
    }
}

/// What makes two cookies the same one to a browser.
fn identity(name: &str, domain: &str, path: &str) -> (String, String, String) {
    (name.to_string(), domain.to_string(), path.to_string())
}

impl Sessions {
    /// The profile when copied sign-ins may go into it: it is there, agents
    /// can't use it, and it runs in Chromium. Asked again right before loading.
    pub fn takes_sign_ins(&self, profile: &str) -> Result<Profile, String> {
        self.may_take_sign_ins()?;
        let profile = self
            .profiles
            .get(profile)?
            .ok_or("that browser profile is gone")?;
        if profile.agents {
            return Err(format!(
                "agents may use the browser profile \"{}\", so no sign-ins are copied into it; \
                 close it to them first, or take another one",
                profile.name
            ));
        }
        Ok(profile)
    }

    async fn page_in<'a>(self: &'a Arc<Self>, profile: &str) -> Result<ProfilePage<'a>, String> {
        let alone = self.activate_lock.lock().await;
        // Under the lock: a profile that is being removed is not made again.
        self.takes_sign_ins(profile)?;
        if profile != DEFAULT_ID {
            [self.own_profiles_dir(), self.own_dir(profile)]
                .iter()
                .try_for_each(|dir| create_private_dir(dir))
                .map_err(|e| format!("the profile's folder cannot be used: {e}"))?;
        }
        let shared = self.ensure_browser(profile, None, None).await?;
        // One that was running already is used whatever the setting says now.
        if shared.engine != BrowserEngine::Chromium {
            return Err(
                "this profile still runs in another engine; close its tabs and try again"
                    .to_string(),
            );
        }
        let mut params = cdp_target::CreateTargetParams::new("about:blank");
        params.new_window = Some(true);
        match shared.open_page(params).await {
            Ok(page) => Ok(ProfilePage {
                page,
                _alone: alone,
            }),
            Err(e) => {
                self.close_browser_if_idle(profile, None).await;
                Err(format!("no page could be opened in the profile: {e}"))
            }
        }
    }

    /// Closing the browser with it, when no tab needs it, also writes the
    /// profile to the disk.
    async fn done_with(&self, used: ProfilePage<'_>, profile: &str) {
        let _ = tokio::time::timeout(CLOSE, used.page.clone().close()).await;
        self.close_browser_if_idle(profile, None).await;
    }

    /// How many cookies the profile has for each of these sites; a site
    /// without any is left out.
    pub async fn cookies_of_sites(
        self: &Arc<Self>,
        profile: &str,
        sites: &BTreeSet<String>,
    ) -> Result<BTreeMap<String, usize>, String> {
        let used = self.page_in(profile).await?;
        let found = cookies_of(&used.page, sites).await;
        self.done_with(used, profile).await;
        let mut counts = BTreeMap::new();
        for cookie in found? {
            *counts.entry(site_of(&cookie.domain)).or_default() += 1;
        }
        Ok(counts)
    }

    /// Puts the cookies into the profile. For a site that got any, they
    /// replace what the profile had. Other sites stay as they are. After an error
    /// nothing was changed.
    pub async fn put_sign_ins(
        self: &Arc<Self>,
        profile: &str,
        sites: Vec<SiteCookies>,
    ) -> Result<Loading, String> {
        let used = self.page_in(profile).await?;
        let names = sites.iter().map(|site| site.site.clone()).collect();
        let loading = match cookies_of(&used.page, &names).await {
            Ok(before) => {
                let before = before.into_iter().map(Old::from).collect();
                Ok(put(&used.page, before, &sites).await)
            }
            Err(error) => Err(error),
        };
        // The readable cookies are wiped here, before the browser is waited for.
        drop(sites);
        self.done_with(used, profile).await;
        loading
    }

    /// Whether copied sign-ins are taken at all at the moment.
    pub fn may_take_sign_ins(&self) -> Result<(), String> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err("the browser worker is ending".to_string());
        }
        let config = self.config.load();
        if !config.allow_cookie_import {
            return Err("copying sign-ins is switched off (allow_cookie_import)".to_string());
        }
        if config.engine != BrowserEngine::Chromium {
            return Err("copying sign-ins needs the chromium engine".to_string());
        }
        Ok(())
    }

    /// Removes a profile that was made for copied sign-ins and got none: only
    /// while no browser ever ran in it, so there is nothing of anybody's in it.
    pub async fn remove_unused_profile(self: &Arc<Self>, profile: &str) {
        if profile == DEFAULT_ID
            || !self.tabs_of(profile).is_empty()
            || self.own_dir(profile).exists()
        {
            return;
        }
        if let Err(error) = self.remove_profile(profile).await {
            tracing::warn!(error, "a profile that was made for sign-ins stays");
        }
    }
}

async fn cookies_of(
    page: &Page,
    sites: &BTreeSet<String>,
) -> Result<Vec<cdp_network::Cookie>, String> {
    let answer = page
        .execute(cdp_storage::GetCookiesParams::builder().build())
        .await
        // Not the browser's own words: they are about cookies.
        .map_err(|_| "the profile didn't say which cookies it has".to_string())?;
    let mut cookies = answer.result.cookies;
    cookies.retain(|cookie| sites.contains(&site_of(&cookie.domain)));
    Ok(cookies)
}

/// A cookie the profile had before, as far as it takes to remove it.
struct Old {
    name: String,
    domain: String,
    path: String,
    partition_key: Option<cdp_network::CookiePartitionKey>,
}

impl From<cdp_network::Cookie> for Old {
    fn from(cookie: cdp_network::Cookie) -> Self {
        Self {
            name: cookie.name,
            domain: cookie.domain,
            path: cookie.path,
            partition_key: cookie.partition_key,
        }
    }
}

/// The browser gave no answer, or not a good one.
struct NoAnswer;

/// What holds a profile's cookies: its browser, or a stand-in in the tests.
trait Jar {
    /// Which of them it refused, by their place in the list.
    fn set(
        &self,
        cookies: Vec<CookieSpec>,
    ) -> impl Future<Output = Result<Vec<usize>, NoAnswer>> + Send;
    fn remove(&self, cookie: Old) -> impl Future<Output = Result<(), NoAnswer>> + Send;
    /// Whether it still answers anything.
    fn is_there(&self) -> impl Future<Output = bool> + Send;
}

impl Jar for Page {
    async fn set(&self, cookies: Vec<CookieSpec>) -> Result<Vec<usize>, NoAnswer> {
        crate::functions::place_cookies(self, cookies)
            .await
            .map_err(|_| NoAnswer)
    }

    async fn remove(&self, cookie: Old) -> Result<(), NoAnswer> {
        let mut params = cdp_network::DeleteCookiesParams::new(cookie.name);
        params.domain = Some(cookie.domain);
        params.path = Some(cookie.path);
        params.partition_key = cookie.partition_key;
        self.execute(params).await.map(|_| ()).map_err(|_| NoAnswer)
    }

    async fn is_there(&self) -> bool {
        // It is the browser that answers this one, not the page.
        let asked = self.execute(cdp_browser::GetVersionParams::default());
        matches!(tokio::time::timeout(ANSWER, asked).await, Ok(Ok(_)))
    }
}

/// One site after the other, each with its old cookies removed before the next
/// one begins. So when it breaks off, one site at most has some of both: those
/// before it are done, unless the browser itself ended, and those after it are as
/// they were.
async fn put<J: Jar + Sync>(jar: &J, before: Vec<Old>, sites: &[SiteCookies]) -> Loading {
    let mut before: Vec<Option<Old>> = before.into_iter().map(Some).collect();
    let mut loading = Loading::default();
    for site in sites {
        match put_site(jar, &mut before, site).await {
            Ok(placed) => loading.placed.push(placed),
            Err(NoAnswer) => {
                loading.broke_off_at = Some(site.site.clone());
                loading.browser_ended = !jar.is_there().await;
                break;
            }
        }
    }
    loading
}

async fn put_site<J: Jar + Sync>(
    jar: &J,
    before: &mut [Option<Old>],
    site: &SiteCookies,
) -> Result<Placed, NoAnswer> {
    let refused = jar.set(site.cookies.iter().map(spec).collect()).await?;
    let new: HashSet<_> = site
        .cookies
        .iter()
        .enumerate()
        .filter(|(at, _)| !refused.contains(at))
        .map(|(_, cookie)| {
            let domain = cookie.domain().unwrap_or_else(|| cookie.host.clone());
            identity(cookie.name.expose(), &domain, &cookie.path)
        })
        .collect();
    let placed = Placed {
        site: site.site.clone(),
        loaded: site.cookies.len() - refused.len(),
        refused: refused.len(),
    };
    // Without any that took, the old sign-in stays.
    if placed.loaded == 0 {
        return Ok(placed);
    }
    for slot in before.iter_mut() {
        let of_site = |old: &mut Old| site_of(&old.domain) == site.site;
        let Some(old) = slot.take_if(of_site) else {
            continue;
        };
        let same = old.partition_key.is_none()
            && new.contains(&identity(&old.name, &old.domain, &old.path));
        if !same {
            jar.remove(old).await?;
        }
    }
    Ok(placed)
}

#[cfg(test)]
mod tests;
