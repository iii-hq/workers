mod common;

use std::collections::BTreeSet;
use std::path::Path;

use common::{Computer, Keys, SafariCookie, safari_file, safari_page, safari_record};
use iii_browser_sign_ins::{Os, ReadError, SameSite, SiteCookies, read, sites, sources};

const COOKIES: &str = "Library/Containers/com.apple.Safari/Data/Library/Cookies";
const STORES: &str = "Library/Containers/com.apple.Safari/Data/Library/WebKit/WebsiteDataStore";
const TABS: &str = "Library/Containers/com.apple.Safari/Data/Library/Safari/SafariTabs.db";
const LATER: f64 = 3_000_000_000.0;

fn record(host: &str, value: &str) -> Vec<u8> {
    safari_record(&SafariCookie {
        host,
        name: "id",
        value,
        flags: 0x1 | 0x4,
        expiry: LATER,
    })
}

fn with_file(file: &[u8]) -> Computer {
    let computer = Computer::new(Os::MacOs);
    computer.write(&format!("{COOKIES}/Cookies.binarycookies"), file);
    computer
}

fn read_all(computer: &Computer, profile: &Path) -> Result<Vec<SiteCookies>, ReadError> {
    let found = sites(&computer.host, "safari", profile, None)?;
    let picked: BTreeSet<String> = found.into_iter().map(|site| site.name).collect();
    read(
        &computer.host,
        &Keys::none(),
        "safari",
        profile,
        &picked,
        None,
    )
}

#[test]
fn every_page_is_read_and_time_counts_from_2001() {
    let session = safari_record(&SafariCookie {
        host: "plain.test",
        name: "s",
        value: "v",
        flags: 0,
        expiry: 0.0,
    });
    let computer = with_file(&safari_file(&[
        safari_page(&[record(".example.com", "one")], None),
        safari_page(&[session], None),
    ]));
    let found = read_all(&computer, &computer.path(COOKIES)).unwrap();
    assert_eq!(found.len(), 2);

    let cookie = &found[0].cookies[0];
    assert_eq!(cookie.host, "example.com");
    assert!(!cookie.host_only && cookie.secure && cookie.http_only);
    assert_eq!(cookie.value.expose(), "one");
    assert_eq!(cookie.expires, Some(3_978_307_200));
    assert_eq!(cookie.same_site, SameSite::Lax);

    let cookie = &found[1].cookies[0];
    assert!(cookie.host_only && !cookie.secure && !cookie.http_only);
    assert_eq!(cookie.expires, None);
}

#[test]
fn the_ending_safari_writes_is_accepted_and_another_is_not() {
    let file = safari_file(&[safari_page(&[record("example.com", "v")], None)]);
    let list = [[0u8; 8].as_slice(), &5u32.to_be_bytes(), b"plist"].concat();
    for (ending, good) in [
        (vec![0u8; 8], true),
        (list, true),
        (vec![0u8; 5], false),
        (vec![9u8; 20], false),
    ] {
        let computer = with_file(&[file.clone(), ending].concat());
        let found = read_all(&computer, &computer.path(COOKIES));
        assert_eq!(found.is_ok(), good);
    }
}

#[test]
fn records_may_be_in_any_order_but_not_overlap() {
    let records = [record("a.example", "one"), record("b.example", "two")];
    let first = 12 + 8;
    let second = first + u32::try_from(records[0].len()).unwrap();
    for (offsets, good) in [([second, first], true), ([first, first], false)] {
        let computer = with_file(&safari_file(&[safari_page(&records, Some(&offsets))]));
        let found = read_all(&computer, &computer.path(COOKIES));
        assert_eq!(found.is_ok(), good, "{offsets:?}");
    }
}

#[test]
fn a_file_cut_anywhere_fails_and_never_panics() {
    let file = safari_file(&[safari_page(&[record("example.com", "value")], None)]);
    for length in 0..file.len() {
        let computer = with_file(&file[..length]);
        let error = sites(&computer.host, "safari", &computer.path(COOKIES), None).unwrap_err();
        assert_eq!(error, ReadError::Unreadable, "cut at {length}");
    }
}

#[test]
fn named_profiles_have_cookies_of_their_own() {
    let computer = with_file(&safari_file(&[safari_page(
        &[record("personal.example", "v")],
        None,
    )]));
    let work = "0F0E0D0C-1111-2222-3333-444455556666";
    let removed = "aaaaaaaa-1111-2222-3333-444455556666";
    for uuid in [work.to_lowercase(), removed.to_string()] {
        let page = safari_page(&[record("work.example", "v")], None);
        computer.write(
            &format!("{STORES}/{uuid}/Cookies/Cookies.binarycookies"),
            safari_file(&[page]),
        );
    }
    let tabs = computer.write(TABS, "");
    rusqlite::Connection::open(tabs)
        .unwrap()
        .execute_batch(&format!(
            "create table bookmarks (title text, external_uuid text, parent integer, \
             type integer, subtype integer, deleted integer, order_index integer);
             insert into bookmarks values ('', 'DefaultProfile', 0, 1, 2, 0, 0),
               ('Work', '{work}', 0, 1, 2, 0, 1), ('Gone', '{removed}', 0, 1, 2, 1, 2);"
        ))
        .unwrap();

    let found = sources(&computer.host);
    let profiles = &found[0].profiles;
    let names: Vec<_> = profiles
        .iter()
        .map(|profile| profile.name.as_str())
        .collect();
    assert_eq!(names, ["Personal", "Work"]);
    let sites = sites(&computer.host, "safari", &profiles[1].directory, None).unwrap();
    assert_eq!(sites[0].name, "work.example");
}
