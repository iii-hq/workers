use std::path::Path;
use std::process::{Command, Output};

use super::*;

const REMOTES: &str = "origin\tgithub.com:mira/shop.git\t\n\
                       upstream\thttps://github.com/acme/shop\t\n";

fn at(host: &str, scope: &str) -> Option<(String, String)> {
    Some((host.into(), scope.into()))
}

// Each as git 2.54 has it for such a branch: where it pushes to, and the
// remote and the name of what it tracks.
#[test]
fn a_branch_is_where_it_is_pushed_and_not_where_it_was_cut_from() {
    let fork = at("github.com", "mira/shop");
    let main = at("github.com", "acme/shop");
    for (config, remotes, wants) in [
        // Nothing is set.
        ("\t\t", REMOTES, fork.clone()),
        // Cut from upstream/main, which it tracks and never pushes to.
        ("upstream\tupstream\trefs/heads/main", REMOTES, fork.clone()),
        // The same, with a remote to push to; and one that has its own there.
        ("origin\tupstream\trefs/heads/main", REMOTES, fork),
        ("upstream\tupstream\trefs/heads/fix/till", REMOTES, main),
        // Somebody's fork, as `gh pr checkout` writes it.
        (
            "https://github.com/leo/shop.git\t\t",
            REMOTES,
            at("github.com", "leo/shop"),
        ),
        // The only remote, whatever its name; none; and several without origin.
        (
            "\t\t",
            "work\thttps://gitlab.example.com:8443/group/sub/shop.git\t\n",
            at("gitlab.example.com:8443", "group/sub/shop"),
        ),
        ("\t\t", "", None),
        (
            "\t\t",
            "a\thttps://github.com/a/shop\t\nb\thttps://github.com/b/shop\t\n",
            None,
        ),
        // An address that isn't told says nothing, and not that it is origin's.
        ("?\t\t", REMOTES, None),
    ] {
        let config: Vec<&str> = config.split('\t').collect();
        let [push, tracks, tracked] = config[..] else {
            panic!("three: {config:?}")
        };
        let listed = format!("fix/till\nc0ffee\n{tracked}\npush\t{push}\ntracks\t{tracks}\n");
        let (branch, head, at) = seen("refs/heads/fix/till", &listed, remotes).unwrap();
        assert_eq!((branch.as_str(), head.as_str()), ("fix/till", "c0ffee"));
        assert_eq!(at, wants, "{config:?}");
    }
    // A branch without a commit yet, and a head that is no branch.
    let listed = "fix/till\nc0ffee\n\npush\t\ntracks\t\n";
    assert_eq!(seen("refs/heads/fix/till", "", REMOTES), None);
    assert_eq!(seen("refs/heads/fix", listed, REMOTES), None);
    assert_eq!(seen("refs/bisect/fix/till", listed, REMOTES), None);
}

#[test]
fn an_address_names_the_host_and_the_repository_of_its_pages() {
    for (remote, wants) in [
        (
            "https://github.com/acme/shop.git",
            at("github.com", "acme/shop"),
        ),
        (
            "https://mira:token@GitHub.com/acme/shop/",
            at("github.com", "acme/shop"),
        ),
        (
            "ssh://git@github.com:22/acme/shop.git",
            at("github.com", "acme/shop"),
        ),
        (
            "ssh://git@ssh.github.com:443/acme/shop.git",
            at("github.com", "acme/shop"),
        ),
        (
            "git@gitlab.com:group/sub/shop.git",
            at("gitlab.com", "group/sub/shop"),
        ),
        ("github.com:acme/shop", at("github.com", "acme/shop")),
        ("/srv/git/shop.git", None),
        ("../shop:old/x.git", None),
        ("C:/git/acme/shop.git", None),
        ("file:///srv/git/acme/shop.git", None),
        ("https://github.com/shop", None),
        // What isn't an address can have a password in it.
        ("mira:s3cret@github.com:acme/shop.git", None),
        ("ext::sh -c \"s3cret\" /a/b", None),
        ("", None),
    ] {
        assert_eq!(repository_of(remote), wants, "{remote}");
    }
}

#[test]
fn what_was_read_of_another_folder_says_nothing() {
    let git = json!({ "folder": "/work/shop", "root": "/work/shop", "branch": "fix/till",
                      "head": "c0ffee" });
    let of = |folder: Value| {
        let metadata = json!({ "git": git, "fs_scope": { "root": folder } });
        ChatGit::of(metadata.as_object().unwrap()).map(|git| git.branch)
    };
    assert_eq!(of(json!("/work/shop")).as_deref(), Some("fix/till"));
    assert_eq!(of(json!("/work/sign")), None);
    assert_eq!(of(Value::Null), None);
}

/// The machine's git, with the configuration of the repository alone.
fn run(folder: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(folder)
        .envs([
            ("LC_ALL", "C"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ])
        .output()
        .unwrap()
}

/// A repository on `fix/till`, with a commit, and `config`.
fn repository(config: &[(&str, &str)]) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let author = ["-c", "user.name=Mira", "-c", "user.email=mira@example.com"];
    let commit = [&author[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat();
    let mut commands = vec![vec!["init", "-q", "-b", "fix/till"], commit];
    commands.extend(config.iter().map(|pair| vec!["config", pair.0, pair.1]));
    for args in commands {
        let done = run(folder.path(), &args);
        assert!(done.status.success(), "{args:?}: {done:?}");
    }
    folder
}

#[test]
fn an_address_is_printed_without_a_sign_in() {
    let addresses = [
        (
            "origin",
            "https://user:token@host/a/b.git",
            "https://host/a/b.git",
        ),
        (
            "port",
            "https://token@host:8443/a/b",
            "https://host:8443/a/b",
        ),
        ("at", "https://mira:to@ken@host/a/b", "https://host/a/b"),
        ("ssh", "ssh://git@host/a/b", "ssh://host/a/b"),
        ("scp", "git@host:a/b", "host:a/b"),
        // `insteadOf` and `pushInsteadOf` put one in.
        ("short", "gh:a/b", "https://github.com/a/b"),
        ("push", "https://gitlab.com/a/b", "https://gitlab.com/a/b"),
        // What isn't of the usual form can have it anywhere.
        ("slash", "https://mira:to/token@host/a/b", "?"),
        ("odd", "mira:token@host:a/b", "?"),
        ("query", "https://host/a/b?private=token", "?"),
        ("helper", "ext::sh -c token /a/b", "?"),
        ("tab", "https://host/a/b\ttoken", ""),
    ];
    let folder = repository(&[
        ("url.https://mira:token@github.com/.insteadOf", "gh:"),
        (
            "url.https://oauth2:token@gitlab.com/.pushInsteadOf",
            "https://gitlab.com/",
        ),
        // A name that is an address, and one that says more of its remote.
        ("remote.https://mira:token@host/c.url", "https://host/c"),
        ("remote.ssh.promisor", "true"),
        ("remote.ssh.partialCloneFilter", "blob:none"),
        (
            "branch.fix/till.pushRemote",
            "https://leo:token@github.com/leo/shop.git",
        ),
        (
            "branch.fix/till.remote",
            "https://mira:token@github.com/acme/shop.git",
        ),
        ("branch.fix/till.merge", "refs/heads/main"),
        // The repository's own program of that name is never run.
        ("alias.iii-without-sign-in", "!touch run; echo token"),
    ]);
    let folder = folder.path();
    for (name, url, _) in addresses {
        run(folder, &["config", &format!("remote.{name}.url"), url]);
    }
    let below = folder.join("below");
    std::fs::create_dir(&below).unwrap();
    let tree = folder.join("tree");
    run(folder, &["worktree", "add", "-q", "-b", "other", "tree"]);

    let remotes = without_sign_in(&["remote", "-v"]);
    let head = "refs/heads/fix/till";
    let branch = without_sign_in(&["for-each-ref", BRANCH_FORMAT, head]);
    for folder in [folder, &below, &tree] {
        let said = run(folder, &remotes);
        let printed = String::from_utf8(said.stdout).unwrap();
        let mut lines: Vec<&str> = printed.lines().collect();
        lines.sort_unstable();
        let shown = addresses.iter().filter(|(_, _, shown)| !shown.is_empty());
        let mut wants: Vec<String> = shown
            .map(|(name, _, url)| format!("{name}\t{url}\t"))
            .collect();
        wants.sort_unstable();
        assert_eq!(lines, wants);
        let said = run(folder, &branch);
        let listed = String::from_utf8(said.stdout).unwrap();
        assert!(!listed.contains("token"), "{listed}");
        let (_, _, at_leos) = seen(head, &listed, &printed).unwrap();
        assert_eq!(at_leos, at("github.com", "leo/shop"));
    }
    assert!(!folder.join("run").exists() && !tree.join("run").exists());
}

#[test]
fn a_git_that_fails_says_so_and_quotes_nothing() {
    let folder = repository(&[]);
    let broken = "[remote \"origin\"]\n url = https://host/a/b\n[url \"https://mira:token@host/\"]\n insteadOf\n";
    std::fs::write(folder.path().join(".git/config"), broken).unwrap();
    let plain = run(folder.path(), &["remote", "-v"]);
    assert!(!plain.status.success(), "git takes this now: {plain:?}");
    let done = run(folder.path(), &without_sign_in(&["remote", "-v"]));
    assert!(!done.status.success(), "{done:?}");
    assert!(!format!("{done:?}").contains("mira"), "{done:?}");
}
