use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use iii_browser_sign_ins::Secret;

use super::*;
use crate::functions::cookies::{Place, place};

fn cookie(host_only: bool, same_site: SameSite) -> Cookie {
    Cookie {
        host: "example.com".to_string(),
        host_only,
        name: Secret::new("made-up-name".to_string()),
        value: Secret::new("made-up-value".to_string()),
        path: "/app".to_string(),
        secure: true,
        http_only: true,
        expires: Some(4_102_444_800),
        same_site,
    }
}

/// Name, domain, path, partition and value.
type Held = (String, String, String, Option<String>, String);

/// A browser's cookies that stops answering at one of the calls, or for good
/// from there on.
struct Stand {
    held: Mutex<Vec<Held>>,
    calls: AtomicUsize,
    fails_at: usize,
    for_good: bool,
    refuses: &'static str,
}

impl Stand {
    fn new(held: &[(&str, &str, Option<&str>)], fails_at: usize) -> (Self, Vec<Old>) {
        let key = |site: &str| cdp_network::CookiePartitionKey {
            top_level_site: site.to_string(),
            has_cross_site_ancestor: false,
        };
        let before = held.iter().map(|(name, domain, partition)| Old {
            name: name.to_string(),
            domain: domain.to_string(),
            path: "/app".to_string(),
            partition_key: partition.map(key),
        });
        let before = before.collect();
        let held = held.iter().map(|(name, domain, partition)| {
            let partition = partition.map(str::to_string);
            let path = "/app".to_string();
            (
                name.to_string(),
                domain.to_string(),
                path,
                partition,
                "old".to_string(),
            )
        });
        let stand = Self {
            held: Mutex::new(held.collect()),
            calls: AtomicUsize::new(0),
            fails_at,
            for_good: false,
            refuses: "",
        };
        (stand, before)
    }

    fn answers(&self) -> Result<(), NoAnswer> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call == self.fails_at || (self.for_good && call > self.fails_at) {
            Err(NoAnswer)
        } else {
            Ok(())
        }
    }

    /// `name@domain=value`, with `|site` for one that is partitioned.
    fn all(&self) -> Vec<String> {
        let held = self.held.lock().unwrap();
        let line = |(name, domain, _, partition, value): &Held| {
            let partition = partition.as_ref().map(|site| format!("|{site}"));
            format!("{name}@{domain}{}={value}", partition.unwrap_or_default())
        };
        let mut all: Vec<_> = held.iter().map(line).collect();
        all.sort();
        all
    }
}

impl Jar for Stand {
    async fn set(&self, cookies: Vec<CookieSpec>) -> Result<Vec<usize>, NoAnswer> {
        self.answers()?;
        let mut held = self.held.lock().unwrap();
        let mut refused = Vec::new();
        for (at, cookie) in cookies.into_iter().enumerate() {
            if cookie.name == self.refuses {
                refused.push(at);
                continue;
            }
            let host = cookie.domain.unwrap();
            let wide = cookie.host_only == Some(false);
            let domain = if wide { format!(".{host}") } else { host };
            let path = cookie.path.unwrap();
            held.retain(|(name, of, at, partition, _)| {
                (name, of, at, partition) != (&cookie.name, &domain, &path, &None)
            });
            held.push((cookie.name, domain, path, None, "new".to_string()));
        }
        Ok(refused)
    }

    async fn remove(&self, old: Old) -> Result<(), NoAnswer> {
        self.answers()?;
        let partition = old.partition_key.map(|key| key.top_level_site);
        self.held
            .lock()
            .unwrap()
            .retain(|(name, domain, path, of, _)| {
                (name, domain, path, of) != (&old.name, &old.domain, &old.path, &partition)
            });
        Ok(())
    }

    async fn is_there(&self) -> bool {
        self.answers().is_ok()
    }
}

fn site(name: &str, cookies: &[&str]) -> SiteCookies {
    let cookies = cookies.iter().map(|cookie_name| Cookie {
        host: name.to_string(),
        name: Secret::new(cookie_name.to_string()),
        ..cookie(true, SameSite::Lax)
    });
    SiteCookies {
        site: name.to_string(),
        cookies: cookies.collect(),
        left_out: BTreeMap::new(),
        other_hosts: BTreeSet::new(),
    }
}

const BEFORE: [(&str, &str, Option<&str>); 6] = [
    ("who", "a.test", None),
    ("who", "a.test", Some("https://top.test")),
    ("wide", ".a.test", None),
    ("who", "b.test", None),
    ("rest", "www.b.test", None),
    ("who", "other.test", None),
];

#[tokio::test]
async fn new_ones_replace_all_of_their_site_and_nothing_of_another() {
    let (stand, before) = Stand::new(&BEFORE, 0);
    let sites = [site("a.test", &["who"]), site("b.test", &["who", "more"])];
    let loading = put(&stand, before, &sites).await;
    assert_eq!(loading.broke_off_at, None);
    assert_eq!(loading.placed.len(), 2);
    assert_eq!(
        stand.all(),
        [
            "more@b.test=new",
            "who@a.test=new",
            "who@b.test=new",
            "who@other.test=old"
        ]
    );
}

#[tokio::test]
async fn an_error_leaves_one_site_mixed_at_most() {
    let sites = [
        site("a.test", &["who"]),
        site("b.test", &["who"]),
        site("other.test", &["who"]),
    ];
    // a.test takes a call to set and two to remove.
    for (fails_at, at_b) in [
        (4, ["rest@www.b.test=old", "who@b.test=old"]),
        (5, ["rest@www.b.test=old", "who@b.test=new"]),
    ] {
        let (stand, before) = Stand::new(&BEFORE, fails_at);
        let loading = put(&stand, before, &sites).await;
        assert_eq!(loading.broke_off_at.as_deref(), Some("b.test"));
        assert!(!loading.browser_ended);
        assert_eq!(loading.placed.len(), 1);
        assert_eq!(
            (loading.placed[0].site.as_str(), loading.placed[0].loaded),
            ("a.test", 1)
        );
        let all = stand.all();
        assert_eq!(
            all,
            [at_b[0], "who@a.test=new", at_b[1], "who@other.test=old"]
        );
    }
}

#[tokio::test]
async fn a_browser_that_ended_is_told_from_one_that_gave_no_answer() {
    let sites = [site("a.test", &["who"]), site("b.test", &["who"])];
    let (mut stand, before) = Stand::new(&BEFORE, 4);
    stand.for_good = true;
    let loading = put(&stand, before, &sites).await;
    assert_eq!(loading.broke_off_at.as_deref(), Some("b.test"));
    assert!(loading.browser_ended);
}

#[tokio::test]
async fn a_site_of_which_none_took_keeps_what_it_had() {
    let (mut stand, before) = Stand::new(&BEFORE, 0);
    stand.refuses = "who";
    let loading = put(&stand, before, &[site("b.test", &["who"])]).await;
    assert_eq!(
        (loading.placed[0].loaded, loading.placed[0].refused),
        (0, 1)
    );
    assert_eq!(stand.all().len(), BEFORE.len());
}

#[test]
fn a_cookie_is_placed_as_it_was() {
    let own = spec(&cookie(true, SameSite::Unspecified));
    assert_eq!(place(&own), Some(Place::Url("https://example.com/".into())));
    // Said by nobody, so not said here either.
    assert_eq!(own.same_site, None);
    assert_eq!(own.expires, Some(4_102_444_800.0));
    let wide = spec(&cookie(false, SameSite::None));
    assert_eq!(place(&wide), Some(Place::Domain(".example.com".into())));
    assert_eq!(wide.same_site.as_deref(), Some("None"));
}
