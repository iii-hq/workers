use super::*;
use std::process::Command;
use std::time::Duration;

fn read(text: &str) -> Address {
    Address::read(text).unwrap_or_else(|| panic!("{text} is an address"))
}

#[test]
fn every_way_to_write_it_is_the_same_repository() {
    let web = read("acme/web");
    for text in [
        "https://github.com/acme/web",
        " https://github.com/Acme/Web.git ",
        "https://www.github.com/acme/web/tree/main/src",
        "https://github.com/acme/web/pull/7#note",
        "https://github.com/acme/web?tab=readme",
        "https://octocat:hunter2@github.com/acme/web",
        "github.com/acme/web/blob/main/a.rs",
        "git@github.com:acme/web.git",
        "ssh://git@github.com:22/acme/web/",
    ] {
        assert!(read(text).same_as(&web), "{text}");
    }
    for text in ["acme/web2", "other/web", "https://gitlab.com/acme/web"] {
        assert!(!read(text).same_as(&web), "{text}");
    }
    let deep = read("https://git.example.com:8443/group/sub/web/-/issues/3");
    assert!(deep.same_as(&read("git@git.example.com:group/sub/web")));
    assert_eq!(deep.names(), ["web", "sub/web"]);
    assert_eq!(read("host:web.git").names(), ["web"]);
}

/// The same list as for the `ide` worker, which clones what it is sent.
#[test]
fn it_is_sent_on_as_the_ide_worker_reads_it_and_without_a_login() {
    #[derive(serde::Deserialize)]
    struct Case {
        typed: String,
        cloned: Option<String>,
        #[serde(default)]
        login_removed: bool,
    }
    let list = include_str!("../../../ide/tests/fixtures/repository-addresses.json");
    let cases: Vec<Case> = serde_json::from_str(list).unwrap();
    for case in cases {
        let typed = &case.typed;
        let address = Address::read(typed);
        let sent = address.as_ref().map(Address::without_login);
        assert_eq!(sent, case.cloned.as_deref(), "{typed}");
        let Some(address) = address else { continue };
        assert_eq!(address.login_removed, case.login_removed, "{typed}");
        let again = read(address.without_login());
        assert_eq!(again.without_login(), address.without_login(), "{typed}");
        assert!(again.same_as(&address) && !again.login_removed, "{typed}");
    }
}

#[test]
fn what_follows_the_path_is_no_part_of_the_repository() {
    let web = read("ssh://git@example.com/acme/web");
    for text in [
        "ssh://git@example.com/acme/web?token=hunter2",
        "ssh://git@example.com/acme/web#hunter2",
        "ssh://git@example.com/acme/web.git?a=hunter2#hunter2",
        "https://example.com/acme/web?token=hunter2",
        "https://example.com/acme/web#hunter2",
    ] {
        let address = read(text);
        assert!(address.same_as(&web), "{text}");
        assert_eq!(address.names(), ["web", "acme/web"], "{text}");
    }
}

/// As the `ide` worker writes them in its answers.
#[test]
fn what_the_ide_worker_answers_is_the_same_repository() {
    for (typed, answered) in [
        (
            "https://example.com/acme/größe",
            "https://example.com/acme/gr%C3%B6%C3%9Fe",
        ),
        (
            "https://example.com/a/../acme/web",
            "https://example.com/acme/web",
        ),
        (
            "https://bücher.example/acme/web",
            "https://xn--bcher-kva.example/acme/web",
        ),
        (
            "ssh://git@Example.com/acme/web",
            "ssh://git@example.com/acme/web",
        ),
    ] {
        assert!(read(typed).same_as(&read(answered)), "{typed}");
    }
}

#[test]
fn a_name_is_what_people_read() {
    assert_eq!(
        read("https://example.com/acme/größe").names(),
        ["größe", "acme/größe"]
    );
    assert_eq!(read("git@example.com:acme/größe").name(), "größe");
    // Decoded, these would be another folder than one of that name.
    let odd = ["a%2Fb", "%2e%2e", "a%5Cb", "%01", "%FF"];
    // And these would look like another one.
    let unseen = [
        "web%E2%80%8B",
        "web%E2%80%AE",
        "a%E2%80%A8b",
        "%EF%BB%BFweb",
        "web%20",
        "%C2%A0web",
    ];
    for part in odd.into_iter().chain(unseen) {
        assert_eq!(read(&format!("git@example.com:acme/{part}")).name(), part);
    }
}

#[test]
fn it_is_known_whether_there_was_a_login() {
    for text in [
        "https://octocat:hunter2@github.com/acme/web",
        "https://github.com/acme/web?access_token=hunter2",
        "ssh://hunter2@github.com/acme/web",
        "hunter2@github.com:acme/web",
    ] {
        assert!(read(text).login_removed, "{text}");
    }
    for text in [
        "acme/web",
        "git@github.com:acme/web",
        "ssh://git@github.com/acme/web",
    ] {
        assert!(!read(text).login_removed, "{text}");
    }
}

#[test]
fn what_has_no_name_of_a_repository_is_none() {
    for text in [
        "",
        "web",
        "-u",
        "/srv/web",
        "~/web",
        "./web",
        "file:///srv/web",
        "http://github.com/acme/web",
        "https://github.com/acme",
        "https://example.com/",
        "https://example.com/a b",
        "octocat:hunter2",
        "octocat:hunter2@github.com/acme/web",
        "ext::sh",
        "git@host:.git",
        "git@host:acme/..",
    ] {
        assert!(Address::read(text).is_none(), "{text}");
    }
}

#[test]
fn a_folder_says_where_its_repository_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let run = Command::new("git")
            .current_dir(dir.path())
            .args(args)
            .output();
        assert!(run.unwrap().status.success(), "{args:?}");
    };
    assert!(origin_of(dir.path()).is_none());
    git(&["init", "-q"]);
    assert!(origin_of(dir.path()).is_none());
    git(&["remote", "add", "fork", "git@github.com:me/web.git"]);
    assert!(origin_of(dir.path()).is_none(), "only `origin` counts");
    git(&["remote", "add", "origin", "git@github.com:acme/web.git"]);
    git(&["config", "branch.main.remote", "fork"]);
    assert!(origin_of(dir.path()).unwrap().same_as(&read("acme/web")));
}

const CONFIG: &str = "[remote \"origin\"]\n\turl = git@github.com:acme/web.git\n";

#[test]
fn settings_that_are_too_long_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(".git/config");
    fs::create_dir(dir.path().join(".git")).unwrap();
    let room = MOST_CONFIG as usize - CONFIG.len();
    fs::write(&file, format!("{CONFIG}{}", "\n".repeat(room))).unwrap();
    assert!(origin_of(dir.path()).is_some());
    fs::write(&file, format!("{CONFIG}{}", "\n".repeat(room + 1))).unwrap();
    assert!(origin_of(dir.path()).is_none());
}

#[cfg(unix)]
#[test]
fn only_a_plain_file_is_read_and_nothing_is_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other");
    fs::write(&other, CONFIG).unwrap();
    let linked = dir.path().join("linked");
    fs::create_dir_all(linked.join(".git")).unwrap();
    std::os::unix::fs::symlink(&other, linked.join(".git/config")).unwrap();
    assert!(origin_of(&linked).is_none(), "a link");

    let piped = dir.path().join("piped");
    fs::create_dir_all(piped.join(".git")).unwrap();
    let pipe = Command::new("mkfifo")
        .arg(piped.join(".git/config"))
        .status();
    assert!(pipe.unwrap().success());
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(origin_of(&piped).is_none());
    });
    let none = answer.recv_timeout(Duration::from_secs(5));
    assert!(none.expect("a pipe is not waited for"));
}

#[test]
fn what_nobody_sees_is_written_out_also_when_it_was_typed() {
    let typed = read("git@example.com:acme/web\u{200b}");
    assert_eq!(typed.names(), ["web%E2%80%8B", "acme/web%E2%80%8B"]);
    let spaced = read("https://example.com/acme/my%20web");
    assert_eq!(spaced.name(), "my web", "a space inside is seen");
}

/// The digits read like a port, and the rest like a path.
#[test]
fn half_a_login_is_no_address() {
    for text in [
        "https://octocat:123/hunter2@github.com/acme/web",
        "https://octocat:123/a/hunter2@github.com/acme/web",
        "https://octocat:123/ab#hunter2@github.com/acme/web",
        "https://octocat:123?hunter2@github.com/acme/web",
        "https://octocat/hunter2@github.com/acme/web",
        "https://example.com/hunter2@github.com",
        "ssh://octocat:123/hunter2@github.com/acme/web",
        "ssh://octocat:123/ab#hunter2@github.com/acme/web",
    ] {
        assert!(Address::read(text).is_none(), "{text}");
    }
    let web = read("acme/web");
    for text in [
        "https://github.com/acme/web/blob/main/@types/a.ts",
        "https://github.com/acme/web#me@example.com",
        "https://octocat:123@github.com/acme/web",
        "ssh://git@github.com:22/acme/web",
    ] {
        assert!(read(text).same_as(&web), "{text}");
    }
    assert_eq!(read("ssh://git@example.com/acme/a@b").name(), "a@b");
}
