mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::{Computer, FirefoxCookie, Keys, LATER, LONG_AGO, firefox_database};
use iii_browser_sign_ins::{LeftOut, Os, SameSite, SiteCookies, read, sites};

fn with_cookies(version: i64, cookies: &[FirefoxCookie<'_>]) -> (Computer, PathBuf) {
    let computer = Computer::new(Os::Linux);
    computer.write(
        ".mozilla/firefox/profiles.ini",
        "[Profile0]\nName=default\nIsRelative=1\nPath=a.default\n",
    );
    let profile = computer.path(".mozilla/firefox/a.default");
    firefox_database(&profile.join("cookies.sqlite"), version, cookies);
    (computer, profile)
}

fn read_example(computer: &Computer, profile: &std::path::Path) -> SiteCookies {
    let picked = BTreeSet::from(["example.com".to_string()]);
    let keys = Keys::none();
    let mut found = read(&computer.host, &keys, "firefox", profile, &picked, None).unwrap();
    assert_eq!(keys.asked.get(), 0);
    found.remove(0)
}

#[test]
fn a_cookie_arrives_as_it_is() {
    let (computer, profile) = with_cookies(
        16,
        &[
            FirefoxCookie::new(".example.com", "wide", "one"),
            FirefoxCookie::new("example.com", "narrow", "two"),
            FirefoxCookie::new("other.test", "other", "three"),
        ],
    );
    let site = read_example(&computer, &profile);
    assert_eq!(site.cookies.len(), 2);
    for cookie in &site.cookies {
        let narrow = cookie.name.expose() == "narrow";
        assert_eq!(cookie.value.expose(), if narrow { "two" } else { "one" });
        assert_eq!(cookie.host_only, narrow);
        assert_eq!(cookie.host, "example.com");
        assert_eq!(cookie.expires, Some(LATER));
        assert!(cookie.secure);
        assert!(!cookie.http_only);
    }
}

#[test]
fn the_end_is_in_seconds_before_version_16() {
    let mut cookie = FirefoxCookie::new("example.com", "id", "value");
    cookie.expiry = LATER;
    let (computer, profile) = with_cookies(15, &[cookie]);
    let site = read_example(&computer, &profile);
    assert_eq!(site.cookies[0].expires, Some(LATER));
}

#[test]
fn containers_partitions_and_expired_cookies_stay_behind() {
    let with = |attributes: &'static str| {
        let mut cookie = FirefoxCookie::new("example.com", "id", "value");
        cookie.attributes = attributes;
        cookie
    };
    let mut expired = FirefoxCookie::new("example.com", "old", "value");
    expired.expiry = LONG_AGO * 1000;
    let (computer, profile) = with_cookies(
        16,
        &[
            with(""),
            with("^userContextId=2"),
            with("^privateBrowsingId=1"),
            with("^partitionKey=%28https%2Cother.example%29"),
            expired,
        ],
    );
    let counted = sites(&computer.host, "firefox", &profile, None).unwrap();
    assert_eq!((counted[0].cookies, counted[0].left_out), (1, 4));

    let site = read_example(&computer, &profile);
    assert_eq!(site.cookies.len(), 1);
    let left_out: Vec<_> = site.left_out.iter().map(|(&why, &n)| (why, n)).collect();
    assert_eq!(
        left_out,
        [
            (LeftOut::Partitioned, 1),
            (LeftOut::Container, 2),
            (LeftOut::Expired, 1)
        ]
    );
}

#[test]
fn same_site_is_never_widened() {
    for (version, column, raw, expected) in [
        (9, None, None, SameSite::Unspecified),
        // Written as "lax" though the cookie said nothing.
        (12, Some(1), Some(0), SameSite::Unspecified),
        (12, Some(1), Some(1), SameSite::Lax),
        // The second column counts only in versions 10 to 14.
        (16, Some(1), Some(0), SameSite::Lax),
        (16, Some(0), Some(0), SameSite::None),
        (16, Some(2), Some(2), SameSite::Strict),
        (16, Some(256), Some(256), SameSite::Unspecified),
    ] {
        let mut cookie = FirefoxCookie::new("example.com", "id", "value");
        cookie.same_site = column;
        cookie.raw_same_site = raw;
        let (computer, profile) = with_cookies(version, &[cookie]);
        let site = read_example(&computer, &profile);
        assert_eq!(
            site.cookies[0].same_site, expected,
            "{version} {column:?} {raw:?}"
        );
    }
}

#[test]
fn one_unreadable_cookie_does_not_keep_the_others() {
    let (computer, profile) = with_cookies(
        16,
        &[
            FirefoxCookie::new("example.com", "good", "value"),
            FirefoxCookie::new("example.com", "bad", "line\nbreak"),
        ],
    );
    let database = rusqlite::Connection::open(profile.join("cookies.sqlite")).unwrap();
    database
        .execute_batch(
            "insert into moz_cookies select originAttributes, 'latin', cast(x'e4' as text), host, \
             path, expiry, isSecure, isHttpOnly, sameSite, rawSameSite from moz_cookies \
             where name = 'good'",
        )
        .unwrap();
    drop(database);
    let site = read_example(&computer, &profile);
    assert_eq!(site.cookies.len(), 1);
    assert_eq!(site.left_out.get(&LeftOut::Damaged), Some(&2));
}
