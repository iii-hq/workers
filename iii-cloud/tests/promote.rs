//! `iii-cloud::promote`: the pull request from dev's branch into production's, with a fake `gh` on PATH and a real
//! temp repository whose origin holds both branches.

mod support;

use std::path::PathBuf;
use std::sync::Once;

use iii_cloud::project::use_project;
use iii_cloud::promote::promote;
use iii_cloud::types::*;
use support::repo::*;
use support::{not_the_person, the_person};
use wiremock::MockServer;

static PATH_ONCE: Once = Once::new();

fn fake_gh_on_path() {
    PATH_ONCE.call_once(|| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/bin");
        let path = format!("{dir}:{}", std::env::var("PATH").unwrap());
        // SAFETY: set once, before any test thread reads PATH concurrently with a write.
        unsafe { std::env::set_var("PATH", path) };
    });
}

const DEV: &str = "55555555-5555-4555-8555-555555555555";
const BRANCH: &str = "iii-cloud/dev-line";

struct Setup {
    h: support::Harness,
    repo: Repo,
    fakegh: PathBuf,
    _server: MockServer,
}

/// A project of two environments, production on `main` and dev on `iii-cloud/dev-line`, which has two
/// commits `main` doesn't; the fake gh keeps its state in `<root>/fakegh`.
async fn setup() -> Setup {
    fake_gh_on_path();
    let server = MockServer::start().await;
    let repo = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    // The worker runs the `gh` named in its config: the fake on PATH.
    let mut cfg = (*h.ctx.config().await).clone();
    cfg.gh_bin = "gh".into();
    *h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    use_project(
        &h.ctx,
        UseRequest {
            path: repo.checkout.to_string_lossy().into(),
            environment_id: Some(ENV.into()),
            mode: WorkspaceMode::Worktree,
            cloud_project_id: None,
            from: None,
            source: None,
        },
    )
    .await
    .unwrap();
    let c = &repo.checkout;
    git(c, &["checkout", "-q", "-b", BRANCH]);
    for n in ["one", "two"] {
        std::fs::write(c.join(format!("{n}.txt")), n).unwrap();
        git(c, &["add", "."]);
        git(c, &["commit", "-m", &format!("Add {n}")]);
    }
    git(c, &["push", "-q", "origin", BRANCH]);
    git(c, &["checkout", "-q", "main"]);
    h.ctx.store.update(|s| {
        let p = s.project.as_mut().unwrap();
        p.environments = vec![
            EnvironmentBrief {
                id: ENV.into(),
                name: "production".into(),
                production: true,
                branch: "main".into(),
            },
            EnvironmentBrief {
                id: DEV.into(),
                name: "dev".into(),
                production: false,
                branch: BRANCH.into(),
            },
        ];
    });
    pushes_to_github(&repo);
    let fakegh = repo.root.path().join("fakegh");
    std::fs::create_dir_all(&fakegh).unwrap();
    Setup {
        h,
        repo,
        fakegh,
        _server: server,
    }
}

/// The folder pushes to GitHub's own address, by an `ssh` that finds the test's origin there.
fn pushes_to_github(repo: &Repo) {
    let ssh = repo.root.path().join("ssh");
    // `git-receive-pack 'ada/hello-iii.git'` comes last.
    let text = format!(
        "#!/bin/sh\nfor last; do :; done\nexec ${{last%% *}} '{}'\n",
        repo.origin.display()
    );
    std::fs::write(&ssh, text).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let c = &repo.checkout;
    git(c, &["config", "core.sshCommand", &ssh.to_string_lossy()]);
    git(c, &["config", "remote.origin.pushurl", OURS]);
}

const OURS: &str = "git@github.com:ada/hello-iii.git";

fn request(from: &str, to: &str) -> PromoteRequest {
    PromoteRequest {
        from_environment_id: from.into(),
        to_environment_id: to.into(),
        commit: None,
    }
}

fn argv(s: &Setup) -> String {
    std::fs::read_to_string(s.fakegh.join("argv.log")).unwrap_or_default()
}

#[tokio::test]
async fn opens_the_pull_request_from_dev_into_production_listing_the_commits() {
    let s = setup().await;
    std::fs::write(
        s.fakegh.join("create.out"),
        "Creating pull request\nhttps://github.com/ada/hello-iii/pull/42\n",
    )
    .unwrap();
    let out = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap();
    assert_eq!(
        out,
        Promoted {
            number: 42,
            url: "https://github.com/ada/hello-iii/pull/42".into(),
            title: "Promote dev to production: 2 commits".into(),
            head: BRANCH.into(),
            base: "main".into(),
            created: true,
        }
    );
    let log = argv(&s);
    assert!(log.contains(&format!("pr create --repo ada/hello-iii --head {BRANCH} --base main --title Promote dev to production: 2 commits --body")), "{log}");
    assert!(
        log.contains("Add one") && log.contains("Add two"),
        "the body lists the commits: {log}"
    );
    assert!(s.repo.checkout.exists());
}

#[tokio::test]
async fn a_pull_request_already_open_for_that_head_and_base_is_returned_not_made_again() {
    let s = setup().await;
    std::fs::write(
        s.fakegh.join("list.json"),
        r#"[{"number":7,"url":"https://github.com/ada/hello-iii/pull/7","title":"Promote"}]"#,
    )
    .unwrap();
    let out = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap();
    assert_eq!((out.number, out.created), (7, false));
    let log = argv(&s);
    assert!(
        log.contains(&format!(
            "pr list --repo ada/hello-iii --head {BRANCH} --base main --state open"
        )),
        "{log}"
    );
    assert!(!log.contains("pr create"), "{log}");
}

#[tokio::test]
async fn a_refusal_of_gh_is_gh_failed_and_a_bad_request_is_invalid() {
    let s = setup().await;
    let err = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap_err();
    assert_eq!(err.code, "GH_FAILED");
    assert!(
        err.message.contains("could not create the pull request"),
        "{}",
        err.message
    );
    for (from, to) in [(DEV, DEV), (DEV, "nope"), ("nope", ENV)] {
        let err = promote(&s.h.ctx, request(from, to)).await.unwrap_err();
        assert_eq!(err.code, "INVALID_REQUEST", "{from} {to}");
    }
}

// ── Up to a commit ──────────────────────────────────────────────────────────────────────────────

fn up_to(commit: &str) -> PromoteRequest {
    PromoteRequest {
        commit: Some(commit.into()),
        ..request(DEV, ENV)
    }
}

/// The commit of dev's branch whose message is `message`.
fn sha(s: &Setup, message: &str) -> String {
    let grep = format!("--grep={message}");
    git(&s.repo.checkout, &["log", "--all", "--format=%H", &grep])
}

fn at_origin(s: &Setup, branch: &str) -> String {
    let full = format!("refs/heads/{branch}");
    git(
        &s.repo.origin,
        &["for-each-ref", "--format=%(objectname)", &full],
    )
}

fn opens(s: &Setup) {
    let url = "https://github.com/ada/hello-iii/pull/43";
    std::fs::write(s.fakegh.join("create.out"), format!("{url}\n")).unwrap();
    std::fs::write(
        s.fakegh.join("opened.json"),
        format!(r#"[{{"number":43,"url":"{url}","title":"Promote"}}]"#),
    )
    .unwrap();
}

#[tokio::test]
async fn up_to_a_commit_the_pull_request_has_its_own_branch_made_at_it() {
    let s = setup().await;
    opens(&s);
    // The repository's own hook doesn't run for the push.
    let hook = s.repo.checkout.join(".git/hooks/pre-push");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let one = sha(&s, "Add one");
    let out = promote(&s.h.ctx, up_to(&one[..8])).await.unwrap();
    let branch = format!("iii-cloud/promote-{}", &one[..12]);
    assert_eq!((out.number, out.created), (43, true));
    assert_eq!(
        (out.head.as_str(), out.base.as_str()),
        (branch.as_str(), "main")
    );
    assert_eq!(
        out.title,
        format!("Promote dev to production up to {}: 1 commit", &one[..7])
    );
    assert_eq!(at_origin(&s, &branch), one);
    let log = argv(&s);
    assert!(log.contains("Add one") && !log.contains("Add two"), "{log}");
    assert!(
        log.contains(&format!("--head {branch} --base main")),
        "{log}"
    );
    assert_eq!(
        at_origin(&s, BRANCH),
        sha(&s, "Add two"),
        "dev stays where it was"
    );

    // Asked again: the one that is open.
    let again = promote(&s.h.ctx, up_to(&one)).await.unwrap();
    assert_eq!((again.number, again.created), (43, false));
    assert_eq!(argv(&s).matches("pr create").count(), 1);
}

/// What is pushed to dev after the person chose must not join the pull request.
#[tokio::test]
async fn the_newest_commit_gets_its_own_branch_too() {
    let s = setup().await;
    opens(&s);
    let two = sha(&s, "Add two");
    let out = promote(&s.h.ctx, up_to(&two)).await.unwrap();
    assert_eq!(at_origin(&s, &out.head), two);
    assert_ne!(out.head, BRANCH);
    assert!(out.title.ends_with(": 2 commits"), "{}", out.title);
}

#[tokio::test]
async fn a_commit_that_is_not_in_the_branch_is_refused_and_nothing_is_made() {
    let s = setup().await;
    opens(&s);
    let c = &s.repo.checkout;
    git(c, &["checkout", "-q", "-b", "other", "main"]);
    git(c, &["commit", "-q", "--allow-empty", "-m", "Elsewhere"]);
    git(c, &["push", "-q", "origin", "other"]);
    // On dev's branch here, and never pushed.
    git(c, &["checkout", "-q", BRANCH]);
    git(c, &["commit", "-q", "--allow-empty", "-m", "Only here"]);
    let unknown = "0123456789abcdef0123456789abcdef01234567".to_string();
    for commit in [sha(&s, "Elsewhere"), sha(&s, "Only here"), unknown] {
        let e = promote(&s.h.ctx, up_to(&commit)).await.unwrap_err();
        assert_eq!(e.code, "NOT_IN_BRANCH", "{e}");
    }
    let e = promote(&s.h.ctx, up_to(&sha(&s, "first")))
        .await
        .unwrap_err();
    assert_eq!(e.code, "NOTHING_TO_PROMOTE", "{e}");
    // A tree is no commit.
    let tree = git(c, &["rev-parse", "HEAD^{tree}"]);
    assert_eq!(
        promote(&s.h.ctx, up_to(&tree)).await.unwrap_err().code,
        "NOT_IN_BRANCH"
    );
    for bad in [
        "",
        "HEAD",
        "abc123",
        "--force",
        "main~1",
        "0123456789abcdef0123456789abcdef012345678",
    ] {
        let e = promote(&s.h.ctx, up_to(bad)).await.unwrap_err();
        assert_eq!(e.code, "INVALID_REQUEST", "{bad}");
    }
    let made = git(
        &s.repo.origin,
        &["for-each-ref", "refs/heads/iii-cloud/promote-*"],
    );
    assert_eq!((made.as_str(), argv(&s).as_str()), ("", ""));
}

/// What the person committed and never sent isn't in the pull request, and the page goes on naming it.
#[tokio::test]
async fn a_commit_that_was_never_sent_is_still_the_persons_after_a_promotion() {
    let s = setup().await;
    opens(&s);
    let c = &s.repo.checkout;
    git(c, &["commit", "-q", "--allow-empty", "-m", "Only here"]);
    let page = || async {
        let project = s.h.ctx.store.read(|s| s.project.clone()).unwrap();
        let (_, unsent) = iii_cloud::status::folder_commits(&s.h.ctx, &project, true).await;
        let unsent = unsent.expect("the folder can be read");
        unsent.into_iter().map(|c| c.message).collect::<Vec<_>>()
    };
    assert_eq!(page().await, ["Only here"]);
    promote(&s.h.ctx, up_to(&sha(&s, "Add two"))).await.unwrap();
    git(c, &["fetch", "-q", "origin"]);
    assert_eq!(page().await, ["Only here"]);
    assert!(!argv(&s).contains("Only here"), "{}", argv(&s));
}

/// A branch named as a commit's first digits is not what those digits name.
#[tokio::test]
async fn a_branch_with_the_name_of_a_commit_is_not_read_for_it() {
    let s = setup().await;
    opens(&s);
    let one = sha(&s, "Add one");
    git(&s.repo.checkout, &["branch", &one[..7], BRANCH]);
    let out = promote(&s.h.ctx, up_to(&one[..7])).await.unwrap();
    assert_eq!(at_origin(&s, &out.head), one);
}

#[tokio::test]
async fn a_branch_that_somebody_moved_is_neither_used_nor_moved_back() {
    let s = setup().await;
    opens(&s);
    let (one, two) = (sha(&s, "Add one"), sha(&s, "Add two"));
    let branch = format!("iii-cloud/promote-{}", &one[..12]);
    let spec = format!("{two}:refs/heads/{branch}");
    git(&s.repo.checkout, &["push", "-q", "origin", &spec]);
    let e = promote(&s.h.ctx, up_to(&one)).await.unwrap_err();
    assert_eq!(e.code, "BRANCH_MOVED");
    assert_eq!((at_origin(&s, &branch), argv(&s)), (two, String::new()));
}

/// Somebody makes the branch after it was looked for, at an older commit: a plain push would move it forward.
#[tokio::test]
async fn a_branch_made_meanwhile_by_somebody_is_not_moved() {
    let s = setup().await;
    opens(&s);
    let (one, two) = (sha(&s, "Add one"), sha(&s, "Add two"));
    let branch = format!("iii-cloud/promote-{}", &two[..12]);
    let meanwhile = |at: &str| {
        let script = s.repo.root.path().join("receive-pack");
        let origin = s.repo.origin.display();
        let text = format!(
            "#!/bin/sh\ngit -C {origin} update-ref refs/heads/{branch} {at}\nexec git-receive-pack \"$@\"\n"
        );
        std::fs::write(&script, text).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let script = script.to_string_lossy();
        git(
            &s.repo.checkout,
            &["config", "remote.origin.receivepack", &script],
        );
    };
    meanwhile(&one);
    let e = promote(&s.h.ctx, up_to(&two)).await.unwrap_err();
    assert_eq!(e.code, "BRANCH_MOVED", "{e}");
    assert_eq!((at_origin(&s, &branch), argv(&s)), (one, String::new()));
    // Made at the same commit, by the same worker on another machine: that one.
    git(
        &s.repo.origin,
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );
    meanwhile(&two);
    let out = promote(&s.h.ctx, up_to(&two)).await.unwrap();
    assert_eq!((out.number, out.head), (43, branch));
}

/// The branch moves while the pull request is made, or after: it doesn't end at the commit that was asked for.
#[tokio::test]
async fn a_pull_request_that_goes_past_the_commit_is_told() {
    let s = setup().await;
    opens(&s);
    let (one, two) = (sha(&s, "Add one"), sha(&s, "Add two"));
    let branch = format!("iii-cloud/promote-{}", &one[..12]);
    let moves = format!(
        "git -C {} update-ref refs/heads/{branch} {two}\n",
        s.repo.origin.display()
    );
    std::fs::write(s.fakegh.join("meanwhile.sh"), moves).unwrap();
    let e = promote(&s.h.ctx, up_to(&one)).await.unwrap_err();
    assert_eq!(e.code, "BRANCH_MOVED", "{e}");
    assert!(
        e.message.contains("#43") && e.message.contains(&one[..7]),
        "{e}"
    );
    assert!(
        e.fix
            .unwrap()
            .contains("https://github.com/ada/hello-iii/pull/43")
    );
    // GitHub doesn't say where it ends: that isn't told as right. Asked again, it is the one that is open.
    let back = ["update-ref", &format!("refs/heads/{branch}"), &one];
    git(&s.repo.origin, &back);
    std::fs::rename(s.fakegh.join("head"), s.fakegh.join("head-kept")).unwrap();
    let e = promote(&s.h.ctx, up_to(&one)).await.unwrap_err();
    assert_eq!(e.code, "GH_FAILED", "{e}");
    assert!(e.message.contains("#43"), "{e}");
    std::fs::rename(s.fakegh.join("head-kept"), s.fakegh.join("head")).unwrap();
    let out = promote(&s.h.ctx, up_to(&one)).await.unwrap();
    assert_eq!((out.number, out.created), (43, false));
}

/// It pushes a branch with the person's git: a queue, a schedule or the code of an agent doesn't. Without a commit it
/// pushes nothing, and stays open to them.
#[tokio::test]
async fn only_the_person_promotes_up_to_a_commit() {
    let s = setup().await;
    opens(&s);
    let one = sha(&s, "Add one");
    let branches = || {
        git(
            &s.repo.origin,
            &["for-each-ref", "refs/heads/iii-cloud/promote-*"],
        )
    };
    for call in not_the_person() {
        let who = format!("{:?}", call.caller);
        let e = iii_sdk::scope(Some(call), promote(&s.h.ctx, up_to(&one)))
            .await
            .unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY", "{who}");
        assert_eq!((branches().as_str(), argv(&s).as_str()), ("", ""), "{who}");
    }
    for call in not_the_person() {
        let out = iii_sdk::scope(Some(call), promote(&s.h.ctx, request(DEV, ENV)));
        assert_eq!(out.await.unwrap().head, BRANCH);
    }
    assert_eq!(branches(), "");
    let s = setup().await;
    opens(&s);
    let one = sha(&s, "Add one");
    for call in the_person() {
        let out = iii_sdk::scope(call, promote(&s.h.ctx, up_to(&one)));
        assert_eq!(at_origin(&s, &out.await.unwrap().head), one);
    }
}

/// More addresses than are read: the one that isn't seen may be another repository's.
#[tokio::test]
async fn a_list_of_addresses_too_long_to_read_is_no_proof() {
    let s = setup().await;
    opens(&s);
    let c = &s.repo.checkout;
    let one = sha(&s, "Add one");
    git(c, &["config", "--unset-all", "remote.origin.pushurl"]);
    // As many bytes a line as end what is read right after one: nothing in it looks wrong.
    let (max, line) = (iii_cloud::bounded::READ.max_out, 64 << 10);
    let user = "u".repeat(line - 1 - "ssh://@github.com/ada/hello-iii.git".len());
    let ours = format!("ssh://{user}@github.com/ada/hello-iii.git");
    let mut config = std::fs::read_to_string(c.join(".git/config")).unwrap();
    config.push_str("[remote \"origin\"]\n");
    for _ in 0..max / line {
        config.push_str(&format!("\tpushurl = {ours}\n"));
    }
    config.push_str("\tpushurl = git@github.com:ada/somewhere-else.git\n");
    std::fs::write(c.join(".git/config"), config).unwrap();
    let e = promote(&s.h.ctx, up_to(&one)).await.unwrap_err();
    assert_eq!(e.code, "REPOSITORY_MISMATCH", "{e}");
    assert!(e.message.contains("pushes to can't be read"), "{e}");
    assert_eq!(argv(&s), "");
}

/// The folder's origin is another repository now: nothing is pushed there for a pull request of the project's.
#[tokio::test]
async fn nothing_is_pushed_to_another_repository_than_the_projects() {
    let s = setup().await;
    opens(&s);
    let c = &s.repo.checkout;
    let one = sha(&s, "Add one");
    let other = "https://github.com/ada/somewhere-else.git";
    let rule = format!("url.{}.insteadOf", s.repo.origin.display());
    git(c, &["config", "--add", &rule, other]);
    let ours = "https://github.com/ada/hello-iii.git";
    let pushed = || {
        git(
            &s.repo.origin,
            &["for-each-ref", "refs/heads/iii-cloud/promote-*"],
        )
    };
    let refused = async |what: &str, why: &str| {
        let e = promote(&s.h.ctx, up_to(&one)).await.unwrap_err();
        assert_eq!(e.code, "REPOSITORY_MISMATCH", "{what}: {e}");
        assert!(e.message.contains(why), "{what}: {e}");
        assert_eq!((pushed().as_str(), argv(&s).as_str()), ("", ""), "{what}");
        e.fix.unwrap()
    };
    let push = |url: &str| git(c, &["remote", "set-url", "--push", "origin", url]);
    git(c, &["remote", "set-url", "origin", other]);
    let fix = refused("origin", "`origin` is ada/somewhere-else").await;
    // The other one may be the same, renamed on GitHub: pointing `origin` back would be wrong.
    assert!(fix.contains("pick the project's folder again"), "{fix}");
    git(c, &["remote", "set-url", "origin", ours]);
    push(other);
    refused("where it is pushed to", "pushes to ada/somewhere-else").await;
    push(OURS);
    git(
        c,
        &["remote", "set-url", "--add", "--push", "origin", other],
    );
    refused("one of two", "pushes to ada/somewhere-else").await;
    git(c, &["config", "--unset-all", "remote.origin.pushurl"]);
    // A rule of the person's git that sends what is pushed to another one.
    let rule = "url.git@github.com:ada/somewhere-else.pushInsteadOf";
    git(c, &["config", rule, "https://github.com/ada/hello-iii"]);
    refused("a rule", "pushes to ada/somewhere-else").await;
    git(c, &["config", "--unset-all", rule]);
    // One that takes what is fetched from another one: a commit of that one isn't of the project.
    push(OURS);
    let from = "url.git@github.com:ada/somewhere-else.insteadOf";
    git(c, &["config", from, "https://github.com/ada/hello-iii.git"]);
    let mirror = format!("url.{}.insteadOf", s.repo.origin.display());
    git(c, &["config", "--unset-all", &mirror]);
    refused("a rule for the fetch", "`origin` is ada/somewhere-else").await;
    git(c, &["config", "--unset-all", from]);
    git(c, &["config", &mirror, ours]);
    // An address that names no repository of GitHub's: it may be any.
    for unread in ["git@work:ada/hello-iii.git", "/srv/hello-iii.git"] {
        push(unread);
        let fix = refused(unread, "pushes to can't be read").await;
        assert!(fix.contains("get-url --push"), "{fix}");
    }
    push(OURS);
    let more = [
        "remote",
        "set-url",
        "--add",
        "--push",
        "origin",
        "git@work:b",
    ];
    git(c, &more);
    refused("one of two unread", "pushes to can't be read").await;
    git(c, &["config", "--unset-all", "remote.origin.pushurl"]);
    refused("a rule to a folder", "pushes to can't be read").await;
    push(OURS);
    let origin = |url: &str| git(c, &["remote", "set-url", "origin", url]);
    origin("git@work:ada/hello-iii.git");
    refused("an origin unread", "`origin` is another place").await;
    git(c, &["remote", "remove", "origin"]);
    refused("no origin", "`origin` is no remote").await;
    std::fs::write(c.join(".git/config"), "[not a config").unwrap();
    refused("git that fails", "pushes to can't be read").await;
}

/// The project's own repository, however its address is written.
#[tokio::test]
async fn an_address_of_the_projects_repository_is_known_in_each_way_it_is_written() {
    for own in [
        "git@github.com:Ada/Hello-iii.git",
        "ssh://git@ssh.github.com:443/ada/hello-iii.git",
        "gh:ada/hello-iii.git",
    ] {
        let s = setup().await;
        opens(&s);
        let c = &s.repo.checkout;
        git(c, &["config", "url.git@github.com:.insteadOf", "gh:"]);
        git(c, &["remote", "set-url", "--push", "origin", own]);
        git(c, &["remote", "set-url", "origin", own]);
        let one = sha(&s, "Add one");
        let out = promote(&s.h.ctx, up_to(&one)).await.unwrap();
        assert_eq!((out.number, out.created), (43, true), "{own}");
        assert_eq!(at_origin(&s, &out.head), one, "{own}");
        // With no address of its own for a push.
        git(c, &["config", "--unset-all", "remote.origin.pushurl"]);
        promote(&s.h.ctx, up_to(&one)).await.unwrap();
    }
}

#[tokio::test]
async fn two_at_once_open_one_pull_request() {
    let s = setup().await;
    opens(&s);
    let one = sha(&s, "Add one");
    let (a, b) = tokio::join!(
        promote(&s.h.ctx, up_to(&one)),
        promote(&s.h.ctx, up_to(&one))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!((a.number, b.number), (43, 43));
    assert_ne!(a.created, b.created);
    assert_eq!(argv(&s).matches("pr create").count(), 1);
}

/// The screens name the environments of any project, not only the one in use.
#[tokio::test]
async fn a_project_that_is_not_in_use_is_found_by_its_environments() {
    let s = setup().await;
    opens(&s);
    use serde_json::json;
    use wiremock::matchers::{method, path};
    let route = format!("/api/v1/teams/{TEAM}/environments/{DEV}");
    wiremock::Mock::given(method("GET"))
        .and(path(route))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!({"id": DEV, "project_id": "p", "name": "dev", "production": false, "branch": BRANCH, "manifest": null})))
        .mount(&s._server)
        .await;
    s.h.ctx.store.update(|st| {
        let used = st.project.take().unwrap();
        st.recent_projects = vec![RecentProject {
            path: used.path,
            repository: used.repository,
            cloud_project_id: "p".into(),
            cloud_project_name: "hello".into(),
            team_id: Some(TEAM.into()),
            team_name: None,
            environment_id: Some(ENV.into()),
            environment_name: None,
            mode: WorkspaceMode::Worktree,
            used_at: "2026-12-23T00:00:00Z".into(),
            missing: false,
        }];
    });
    // Before, only the project in use could be promoted: another one is the person's.
    for call in not_the_person() {
        let who = format!("{:?}", call.caller);
        let out = iii_sdk::scope(Some(call), promote(&s.h.ctx, request(DEV, ENV)));
        assert_eq!(out.await.unwrap_err().code, "PERSON_ONLY", "{who}");
        assert_eq!(argv(&s), "", "{who}");
    }
    for call in the_person() {
        let out = iii_sdk::scope(call, promote(&s.h.ctx, request(DEV, ENV)));
        let out = out.await.unwrap();
        assert_eq!((out.number, out.head.as_str()), (43, BRANCH));
    }
    s.h.ctx
        .store
        .update(|st| st.recent_projects[0].missing = true);
    let e = promote(&s.h.ctx, request(DEV, ENV)).await.unwrap_err();
    assert_eq!(e.code, "NO_FOLDER");
}
