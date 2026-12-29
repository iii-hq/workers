mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{ChromiumCookie, Computer, Keys, LONG_AGO, bound, chromium_database, lock};
use iii_browser_sign_ins::{KeyError, LeftOut, Os, ReadError, SameSite, SiteCookies, read, sites};

const LINUX: &str = ".config/google-chrome/Default";
const MACOS: &str = "Library/Application Support/Google/Chrome/Default";

fn picked(sites: &[&str]) -> BTreeSet<String> {
    sites.iter().map(ToString::to_string).collect()
}

fn with_cookies(os: Os, version: i64, cookies: &[ChromiumCookie<'_>]) -> (Computer, PathBuf) {
    let computer = Computer::new(os);
    let profile = computer.path(if os == Os::MacOs { MACOS } else { LINUX });
    chromium_database(&profile.join("Network/Cookies"), version, cookies);
    (computer, profile)
}

fn values(site: &SiteCookies) -> Vec<(&str, &str)> {
    let mut values: Vec<_> = site
        .cookies
        .iter()
        .map(|cookie| (cookie.name.expose(), cookie.value.expose()))
        .collect();
    values.sort_unstable();
    values
}

#[test]
fn counting_groups_by_site_and_asks_for_no_key() {
    let mut partitioned = ChromiumCookie::new("a.example.com", "p", vec![]);
    partitioned.partition = "https://other.example";
    let mut expired = ChromiumCookie::new("example.com", "e", vec![]);
    expired.expires = LONG_AGO;
    let (computer, profile) = with_cookies(
        Os::Linux,
        24,
        &[
            ChromiumCookie::new(".example.com", "one", vec![]),
            ChromiumCookie::new("a.example.com", "two", vec![]),
            partitioned,
            expired,
            ChromiumCookie::new("elsewhere.test", "three", vec![]),
        ],
    );
    let found = sites(&computer.host, "chrome", &profile, None).unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|site| (site.name.as_str(), site.cookies, site.left_out))
        .collect();
    assert_eq!(found, [("elsewhere.test", 1, 0), ("example.com", 2, 2)]);
}

#[test]
fn linux_reads_both_locks_and_nothing_of_a_site_not_picked() {
    let host = ".example.com";
    let (computer, profile) = with_cookies(
        Os::Linux,
        24,
        &[
            ChromiumCookie::new(
                host,
                "v10",
                lock("v10", "peanuts", 1, &bound(host, "fixed")),
            ),
            ChromiumCookie::new(
                host,
                "v11",
                lock("v11", "made-up", 1, &bound(host, "keyring")),
            ),
            ChromiumCookie::new(host, "empty", lock("v11", "", 1, &bound(host, "no key"))),
            ChromiumCookie::new("other.test", "other", lock("v10", "peanuts", 1, b"x")),
        ],
    );
    let keys = Keys::with(Ok("made-up"));
    let found = read(
        &computer.host,
        &keys,
        "chrome",
        &profile,
        &picked(&["example.com"]),
        None,
    )
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        values(&found[0]),
        [("empty", "no key"), ("v10", "fixed"), ("v11", "keyring")]
    );
    assert!(found[0].left_out.is_empty());
    assert_eq!(keys.asked.get(), 1);
}

#[test]
fn macos_derives_its_key_in_1003_rounds() {
    let host = "example.com";
    let (computer, profile) = with_cookies(
        Os::MacOs,
        24,
        &[ChromiumCookie::new(
            host,
            "id",
            lock("v10", "made-up", 1003, &bound(host, "value")),
        )],
    );
    let keys = Keys::with(Ok("made-up"));
    let found = read(
        &computer.host,
        &keys,
        "chrome",
        &profile,
        &picked(&["example.com"]),
        None,
    )
    .unwrap();
    assert_eq!(values(&found[0]), [("id", "value")]);
    assert!(found[0].cookies[0].host_only);
}

#[test]
fn the_key_is_asked_for_only_when_a_picked_cookie_needs_it() {
    let (computer, profile) = with_cookies(
        Os::MacOs,
        23,
        &[
            ChromiumCookie::new("locked.test", "l", lock("v10", "made-up", 1003, b"value")),
            {
                let mut open = ChromiumCookie::new("open.test", "o", vec![]);
                open.plain = "plain";
                open
            },
        ],
    );
    let keys = Keys::with(Err(KeyError::Refused));
    let found = read(
        &computer.host,
        &keys,
        "chrome",
        &profile,
        &picked(&["open.test"]),
        None,
    )
    .unwrap();
    assert_eq!(values(&found[0]), [("o", "plain")]);
    assert_eq!(keys.asked.get(), 0);

    let refused = read(
        &computer.host,
        &keys,
        "chrome",
        &profile,
        &picked(&["locked.test"]),
        None,
    );
    assert_eq!(refused.unwrap_err(), ReadError::Key(KeyError::Refused));
}

#[test]
fn a_value_of_another_host_is_left_out() {
    let value = || lock("v10", "peanuts", 1, &bound("other.test", "moved"));
    for version in [23, 24] {
        let (computer, profile) = with_cookies(
            Os::Linux,
            version,
            &[ChromiumCookie::new("example.com", "id", value())],
        );
        let found = read(
            &computer.host,
            &Keys::none(),
            "chrome",
            &profile,
            &picked(&["example.com"]),
            None,
        )
        .unwrap();
        // Before 24 the hash would be a part of the value, and it isn't text.
        assert!(found[0].cookies.is_empty(), "version {version}");
        assert_eq!(found[0].left_out.get(&LeftOut::Locked), Some(&1));
    }
}

#[test]
fn what_cannot_be_carried_over_is_counted_with_its_reason() {
    let host = "example.com";
    let good = || lock("v10", "peanuts", 1, &bound(host, "value"));
    let mut partitioned = ChromiumCookie::new(host, "partitioned", good());
    partitioned.partition = "https://other.example";
    let mut expired = ChromiumCookie::new(host, "expired", good());
    expired.expires = LONG_AGO;
    let (computer, profile) = with_cookies(
        Os::Linux,
        24,
        &[
            ChromiumCookie::new(host, "good", good()),
            partitioned,
            expired,
            ChromiumCookie::new(host, "app-bound", b"v20 made up".to_vec()),
            ChromiumCookie::new(host, "damaged", b"no lock, no hash".to_vec()),
        ],
    );
    let found = read(
        &computer.host,
        &Keys::none(),
        "chrome",
        &profile,
        &picked(&["example.com"]),
        None,
    )
    .unwrap();
    assert_eq!(values(&found[0]), [("good", "value")]);
    let left_out: Vec<_> = found[0]
        .left_out
        .iter()
        .map(|(&why, &n)| (why, n))
        .collect();
    assert_eq!(
        left_out,
        [
            (LeftOut::Partitioned, 1),
            (LeftOut::Locked, 1),
            (LeftOut::Expired, 1),
            (LeftOut::Damaged, 1)
        ]
    );
}

#[test]
fn a_missing_keyring_fails_only_when_nothing_else_is_readable() {
    let v11 = || ChromiumCookie::new("example.com", "v11", lock("v11", "made-up", 1, b"value"));
    let v10 = ChromiumCookie::new("example.com", "v10", lock("v10", "peanuts", 1, b"value"));
    let sites = picked(&["example.com"]);
    let keys = Keys::with(Err(KeyError::Missing));

    let (computer, profile) = with_cookies(Os::Linux, 23, &[v11(), v10]);
    let found = read(&computer.host, &keys, "chrome", &profile, &sites, None).unwrap();
    assert_eq!(values(&found[0]), [("v10", "value")]);
    assert_eq!(found[0].left_out.get(&LeftOut::Locked), Some(&1));

    let (computer, profile) = with_cookies(Os::Linux, 23, &[v11()]);
    let error = read(&computer.host, &keys, "chrome", &profile, &sites, None).unwrap_err();
    assert_eq!(error, ReadError::Key(KeyError::Missing));
}

#[test]
fn old_tables_and_unknown_same_site_values_are_understood() {
    let mut cookie = ChromiumCookie::new("example.com", "id", lock("v10", "peanuts", 1, b"value"));
    cookie.same_site = -1;
    cookie.expires = 0;
    let (computer, profile) = with_cookies(Os::Linux, 12, &[cookie]);
    let found = read(
        &computer.host,
        &Keys::none(),
        "chrome",
        &profile,
        &picked(&["example.com"]),
        None,
    )
    .unwrap();
    assert_eq!(found[0].cookies[0].same_site, SameSite::Unspecified);
    assert_eq!(found[0].cookies[0].expires, None);
}

#[test]
fn a_file_without_tables_has_no_sites_and_one_that_is_no_database_fails() {
    let computer = Computer::new(Os::Linux);
    let file = computer.write(&format!("{LINUX}/Network/Cookies"), "");
    let profile = computer.path(LINUX);
    assert_eq!(sites(&computer.host, "chrome", &profile, None).unwrap(), []);
    std::fs::write(file, "this is not a database, and says so at some length").unwrap();
    let error = sites(&computer.host, "chrome", &profile, None).unwrap_err();
    assert_eq!(error, ReadError::Unreadable);
}
