mod common;

use std::path::Path;

use common::{ChromiumCookie, Computer, Keys, chromium_database, firefox_database};
use iii_browser_sign_ins::{Blocked, Host, Os, ReadError, read, sites, sources};

fn listed(host: &Host) -> Vec<(&'static str, Vec<String>, Option<Blocked>)> {
    sources(host)
        .into_iter()
        .map(|source| {
            let names = source.profiles.into_iter().map(|p| p.name).collect();
            (source.browser.id, names, source.blocked)
        })
        .collect()
}

fn chrome_profile(path: &Path) {
    let cookie = ChromiumCookie::new("example.com", "id", vec![]);
    chromium_database(&path.join("Network/Cookies"), 24, &[cookie]);
}

#[test]
fn an_empty_computer_has_no_browser() {
    for os in [Os::MacOs, Os::Linux, Os::Windows] {
        assert_eq!(listed(&Computer::new(os).host), []);
    }
}

#[test]
fn a_folder_without_cookies_is_not_a_browser() {
    let computer = Computer::new(Os::Linux);
    computer.write(".config/google-chrome/Local State", "{}");
    std::fs::create_dir_all(computer.path(".config/google-chrome/Default")).unwrap();
    assert_eq!(listed(&computer.host), []);
}

#[test]
fn chromium_profiles_come_with_their_names() {
    for (os, root) in [
        (Os::Linux, ".config/google-chrome"),
        (Os::MacOs, "Library/Application Support/Google/Chrome"),
    ] {
        let computer = Computer::new(os);
        computer.write(
            &format!("{root}/Local State"),
            r#"{"profile":{"info_cache":{
                "Default":{"name":"Private"},"Profile 1":{"name":" "},
                "Profile 2":{"name":"Never used"},"../elsewhere":{"name":"Trick"}}}}"#,
        );
        chrome_profile(&computer.path(&format!("{root}/Default")));
        chrome_profile(&computer.path(&format!("{root}/Profile 1")));
        chrome_profile(&computer.path(&format!("{root}/../elsewhere")));
        let names = vec!["Private".to_string(), "Profile 1".to_string()];
        assert_eq!(listed(&computer.host), [("chrome", names, None)]);
    }
}

#[test]
fn without_a_list_the_folders_with_cookies_count() {
    let computer = Computer::new(Os::Linux);
    chrome_profile(&computer.path(".config/chromium/Default"));
    std::fs::create_dir_all(computer.path(".config/chromium/Crashpad")).unwrap();
    let names = vec!["Default".to_string()];
    assert_eq!(listed(&computer.host), [("chromium", names, None)]);
}

#[test]
fn firefox_is_found_in_every_place_it_installs_to() {
    let computer = Computer::new(Os::Linux);
    for root in [
        ".mozilla/firefox",
        "snap/firefox/common/.mozilla/firefox",
        ".var/app/org.mozilla.firefox/.mozilla/firefox",
    ] {
        let name = root.split('/').next().unwrap();
        computer.write(
            &format!("{root}/profiles.ini"),
            format!("[Profile0]\nName={name}\nIsRelative=1\nPath=x.default\n"),
        );
        let profile = computer.path(&format!("{root}/x.default"));
        firefox_database(&profile.join("cookies.sqlite"), 16, &[]);
    }
    let names = [".mozilla", "snap", ".var"].map(String::from).to_vec();
    assert_eq!(listed(&computer.host), [("firefox", names, None)]);
}

#[test]
fn windows_shows_chrome_as_locked_and_firefox_as_readable() {
    let computer = Computer::new(Os::Windows);
    let chrome = "AppData/Local/Google/Chrome/User Data";
    computer.write(&format!("{chrome}/Local State"), "{}");
    chrome_profile(&computer.path(&format!("{chrome}/Default")));
    let firefox = computer.path("AppData/Roaming/Mozilla/Firefox/Profiles/x.default");
    firefox_database(&firefox.join("cookies.sqlite"), 16, &[]);

    let locked = Some(Blocked::LockedToTheBrowser);
    let names = vec!["x.default".to_string()];
    assert_eq!(
        listed(&computer.host),
        [("chrome", vec![], locked), ("firefox", names, None)]
    );
    let profile = computer.path(&format!("{chrome}/Default"));
    assert_eq!(
        sites(&computer.host, "chrome", &profile, None).unwrap_err(),
        ReadError::Blocked(Blocked::LockedToTheBrowser)
    );
}

#[test]
fn only_a_listed_profile_is_opened() {
    let computer = Computer::new(Os::Linux);
    let root = computer.path(".config/google-chrome");
    chrome_profile(&root.join("Default"));
    let elsewhere = computer.path("elsewhere");
    chrome_profile(&elsewhere);
    for path in [
        elsewhere,
        root.join("Default/../../../elsewhere"),
        root.join("Missing"),
        root.clone(),
    ] {
        let found = sites(&computer.host, "chrome", &path, None);
        assert_eq!(found.unwrap_err(), ReadError::UnknownProfile, "{path:?}");
        let found = read(
            &computer.host,
            &Keys::none(),
            "chrome",
            &path,
            &[].into(),
            None,
        );
        assert_eq!(found.unwrap_err(), ReadError::UnknownProfile, "{path:?}");
    }
    let found = sites(&computer.host, "nonsense", &root.join("Default"), None);
    assert_eq!(found.unwrap_err(), ReadError::UnknownBrowser);
}

#[cfg(unix)]
#[test]
fn a_running_browser_is_left_alone() {
    let computer = Computer::new(Os::Linux);
    let root = computer.path(".config/google-chrome");
    chrome_profile(&root.join("Default"));
    std::os::unix::fs::symlink("made-up-computer-1", root.join("SingletonLock")).unwrap();
    let found = sites(&computer.host, "chrome", &root.join("Default"), None);
    assert_eq!(found.unwrap_err(), ReadError::InUse);
}
