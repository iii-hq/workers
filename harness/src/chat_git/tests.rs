use super::*;

const REMOTES: &str = "origin\tgit@github.com:mira/shop.git (fetch) [blob:none]\n\
                       origin\tgit@github.com:mira/shop.git (push)\n\
                       upstream\thttps://github.com/acme/shop (fetch)\n\
                       upstream\thttps://github.com/acme/shop (push)\n";

fn at(host: &str, scope: &str) -> Option<(String, String)> {
    Some((host.into(), scope.into()))
}

// Each line as git 2.54 prints it for such a branch.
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
            "work\thttps://gitlab.example.com:8443/group/sub/shop.git (push)\n",
            at("gitlab.example.com:8443", "group/sub/shop"),
        ),
        ("\t\t", "", None),
        (
            "\t\t",
            "a\thttps://github.com/a/shop (push)\nb\thttps://github.com/b/shop (push)\n",
            None,
        ),
    ] {
        let listed = format!("fix/till\tc0ffee\t{config}\n");
        let (branch, head, at) = seen("refs/heads/fix/till", &listed, remotes).unwrap();
        assert_eq!((branch.as_str(), head.as_str()), ("fix/till", "c0ffee"));
        assert_eq!(at, wants, "{config}");
    }
    // A branch without a commit yet, and a head that is no branch.
    let listed = "fix/till\tc0ffee\t\t\t\n";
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
