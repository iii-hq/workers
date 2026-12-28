//! `iii-cloud::clone` against repositories on this machine: git's own `insteadOf` sends
//! `https://github.com/<owner>/` to a folder or to a server of the test, so nothing reaches GitHub.

mod support;

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use iii_cloud::bounded::Bounds;
use iii_cloud::error::Res;
use iii_cloud::home;
use iii_cloud::power::{Caller, persons_call};
use iii_cloud::project::{clone_for, clone_under, clone_within};
use iii_cloud::types::*;
use support::live::{COURIER, COURIER_PROJECT, Setup, setup};
use support::repo::git;
use wiremock::matchers::{any, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The git settings of this process: where each owner's repositories really are.
fn owners() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set once, before any test of this file starts git.
        unsafe { std::env::set_var("GIT_CONFIG_GLOBAL", dir.path().join("gitconfig")) };
        dir
    })
    .path()
}

fn send(owner: &str, to: &str) {
    // One at a time: git refuses to write settings that another git is writing.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    git(
        owners(),
        &[
            "config",
            "--global",
            &format!("url.{to}.insteadOf"),
            &format!("https://github.com/{owner}/"),
        ],
    );
}

fn home() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("workspaces")).unwrap();
    home
}

fn request(repository: &str, path: &str) -> CloneRequest {
    CloneRequest {
        repository: repository.into(),
        path: path.into(),
        cloud_project_id: None,
    }
}

/// acme/courier as GitHub has it.
fn courier() {
    static MADE: OnceLock<()> = OnceLock::new();
    MADE.get_or_init(|| {
        let origin = owners().join("acme/courier");
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        git(&origin, &["config", "user.email", "ana@acme.test"]);
        git(&origin, &["config", "user.name", "Ana"]);
        std::fs::write(origin.join("worker-compose.yaml"), "name: courier\n").unwrap();
        git(&origin, &["add", "."]);
        git(&origin, &["commit", "-q", "-m", "First"]);
        send("acme", &format!("file://{}/acme/", owners().display()));
    });
}

#[tokio::test]
async fn the_repository_lands_in_the_new_folder_and_in_no_other() {
    courier();
    let home = home();
    let made = clone_under(home.path(), request("acme/courier", "~/workspaces/courier"))
        .await
        .unwrap();
    let dest = home
        .path()
        .canonicalize()
        .unwrap()
        .join("workspaces/courier");
    assert_eq!(made.path, dest.to_string_lossy());
    assert!(dest.join("worker-compose.yaml").exists());

    // An empty folder outside home, reached through a link with the new folder's name.
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), home.path().join("workspaces/link")).unwrap();
    let e = clone_under(home.path(), request("acme/courier", "~/workspaces/link"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
    assert!(
        e.message.contains("link to another folder"),
        "{}",
        e.message
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    // A link to nowhere is a link all the same.
    std::os::unix::fs::symlink("/nowhere/at/all", home.path().join("workspaces/gone")).unwrap();
    let e = clone_under(home.path(), request("acme/courier", "~/workspaces/gone"))
        .await
        .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
}

#[tokio::test]
async fn a_repository_that_asks_for_a_password_fails_at_once() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(
            ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Basic realm=\"git\""),
        )
        .mount(&server)
        .await;
    send("private", &format!("{}/private/", server.uri()));
    let home = home();
    let started = Instant::now();
    let e = clone_under(home.path(), request("private/shop", "~/workspaces/shop"))
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(300));
    assert_eq!(e.code, "CLONE_FAILED");
    assert!(
        e.message
            .starts_with("git could not read private/shop from GitHub."),
        "{}",
        e.message
    );
    assert!(!home.path().join("workspaces/shop").exists());
}

#[tokio::test]
async fn a_clone_that_never_ends_is_stopped_and_leaves_no_folder() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600)))
        .mount(&server)
        .await;
    send("slow", &format!("{}/slow/", server.uri()));
    let home = home();
    let started = Instant::now();
    let limit = Bounds {
        limit: Duration::from_millis(700),
        max_out: 1 << 10,
    };
    let e = clone_within(
        home.path(),
        request("slow/docs", "~/workspaces/docs"),
        limit,
    )
    .await
    .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(300));
    assert_eq!(e.code, "CLONE_FAILED");
    assert!(e.message.contains("took too long"), "{}", e.message);
    assert!(!home.path().join("workspaces/docs").exists());
}

// ------------------------------------------------------- the folder of a cloud project

const LIMIT: Bounds = Bounds {
    limit: Duration::from_secs(600),
    max_out: 1 << 10,
};

/// The two projects of `support::live`: `shop` in use, and `courier`, whose code is not on this machine.
async fn without_courier() -> Setup {
    courier();
    let s = setup().await;
    let used = |st: &mut iii_cloud::store::State| {
        st.recent_projects
            .retain(|r| r.cloud_project_id != COURIER_PROJECT)
    };
    s.h.ctx.store.update(used);
    s
}

fn of_courier(repository: &str, path: &str) -> CloneRequest {
    CloneRequest {
        cloud_project_id: Some(COURIER_PROJECT.into()),
        ..request(repository, path)
    }
}

async fn clone_it(s: &Setup, home: &Path, request: CloneRequest) -> Res<Cloned> {
    clone_for(&s.h.ctx, home, request, LIMIT).await
}

fn entries(s: &Setup) -> Vec<RecentProject> {
    s.h.ctx.store.read(|st| {
        let all = st.recent_projects.iter();
        all.filter(|r| r.cloud_project_id == COURIER_PROJECT)
            .cloned()
            .collect()
    })
}

/// A git folder at `home/<at>` with this `origin`.
fn folder(home: &Path, at: &str, origin: &str) -> std::path::PathBuf {
    let dir = home.canonicalize().unwrap().join(at);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["remote", "add", "origin", origin]);
    git(&dir, &["config", "user.email", "ana@acme.test"]);
    git(&dir, &["config", "user.name", "Ana"]);
    std::fs::write(dir.join("draft.txt"), "half done\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "Mine"]);
    std::fs::write(dir.join("draft.txt"), "still at it\n").unwrap();
    dir
}

/// Every file of a folder, `.git` too, with what it says.
fn all_of(dir: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            match entry.file_type().unwrap().is_dir() {
                true => dirs.push(path),
                false => drop(out.insert(path.clone(), std::fs::read(path).unwrap())),
            }
        }
    }
    out
}

/// D9: what the page has in use is the person's. The clone is known as the project's, and only that.
#[tokio::test]
async fn a_clone_for_a_project_is_its_folder_and_changes_nothing_in_use() {
    let s = without_courier().await;
    let of = async || home::of(&s.h.ctx, Some(COURIER)).await.unwrap().home;
    assert_eq!(of().await.checkout, None, "a hand-off is refused for it");
    let before =
        s.h.ctx
            .store
            .read(|st| (st.project.clone(), st.check.clone()));
    let home = home();
    let made = clone_it(
        &s,
        home.path(),
        of_courier("acme/courier", "~/workspaces/courier"),
    )
    .await
    .unwrap();
    assert!(!made.already_there);
    assert_eq!(of().await.checkout, Some(made.path.clone()));
    let after =
        s.h.ctx
            .store
            .read(|st| (st.project.clone(), st.check.clone()));
    assert_eq!(after, before);
    let known = entries(&s);
    assert_eq!(known.len(), 1);
    let r = &known[0];
    assert_eq!(
        (
            r.path.as_str(),
            r.repository.as_str(),
            r.cloud_project_name.as_str()
        ),
        (made.path.as_str(), "acme/courier", "courier")
    );
    assert_eq!(r.team_name.as_deref(), Some("acme"));
    // No environment is said to run in it: its `.env` is the person's own, and no alert is watched for it.
    assert_eq!(
        (&r.environment_id, r.mode),
        (&None, WorkspaceMode::Worktree)
    );

    // And an agent starts on it.
    let started = s.start(support::live::fix()).await;
    let ws = s.handoff(&started.id).workspace_path;
    assert!(!ws.is_empty() && ws != made.path, "{ws}");
}

#[tokio::test]
async fn a_folder_of_one_project_is_never_anothers() {
    let s = without_courier().await;
    let home = home();
    // Built from another repository, as iii cloud has it.
    let e = clone_it(
        &s,
        home.path(),
        of_courier("acme/support", "~/workspaces/x"),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "REPOSITORY_MISMATCH");
    assert_eq!(
        e.message,
        "courier is built from acme/courier, not from acme/support."
    );
    s.cloud.lock().unwrap().project["repository"] = serde_json::Value::Null;
    let asked = || of_courier("acme/courier", "~/workspaces/x");
    let e = clone_it(&s, home.path(), asked()).await.unwrap_err();
    assert_eq!(e.code, "REPOSITORY_MISMATCH");
    // Of nobody the person knows, and one that is gone.
    let other = CloneRequest {
        cloud_project_id: Some("99999999-0000-4000-8000-000000000000".into()),
        ..asked()
    };
    let e = clone_it(&s, home.path(), other).await.unwrap_err();
    assert_eq!(e.code, "NO_ACCESS");
    s.cloud.lock().unwrap().project["delete_after"] = serde_json::json!("2026-12-30T00:00:00Z");
    let e = clone_it(&s, home.path(), asked()).await.unwrap_err();
    assert_eq!(e.code, "PROJECT_DELETED");
    assert!(
        !home.path().join("workspaces/x").exists(),
        "nothing was cloned"
    );
    assert_eq!(entries(&s), []);
}

#[tokio::test]
async fn the_repository_that_is_there_is_taken_as_it_is() {
    for origin in [
        "https://github.com/acme/courier",
        "https://github.com/Acme/Courier.git",
        "git@github.com:acme/courier.git",
        "ssh://git@github.com/acme/courier",
        "https://ana:ghp_s3cr3t@github.com/acme/courier.git",
    ] {
        let s = without_courier().await;
        let home = home();
        let dir = folder(home.path(), "workspaces/mine", origin);
        let before = all_of(&dir);
        let made = clone_it(
            &s,
            home.path(),
            of_courier("acme/courier", "~/workspaces/mine/"),
        )
        .await
        .unwrap();
        assert_eq!(
            (made.path.as_str(), made.already_there),
            (dir.to_str().unwrap(), true),
            "{origin}"
        );
        assert_eq!(all_of(&dir), before, "{origin}");
        assert_eq!(entries(&s)[0].path, made.path);
        assert!(
            !serde_json::to_string(&entries(&s))
                .unwrap()
                .contains("s3cr3t")
        );
    }
}

#[tokio::test]
async fn any_other_folder_that_is_there_is_refused() {
    let s = without_courier().await;
    let home = home();
    let mine = folder(
        home.path(),
        "workspaces/mine",
        "git@github.com:acme/courier.git",
    );
    std::fs::create_dir(mine.join("orders")).unwrap();
    std::fs::write(mine.join("orders/a.js"), "a\n").unwrap();
    folder(
        home.path(),
        "workspaces/other",
        "https://ana:ghp_s3cr3t@github.com/acme/support",
    );
    folder(
        home.path(),
        "workspaces/lab",
        "https://gitlab.com/acme/courier.git",
    );
    let bare = home.path().join("workspaces/bare");
    std::fs::create_dir(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare"]);
    git(
        &bare,
        &["remote", "add", "origin", "https://github.com/acme/courier"],
    );
    std::fs::create_dir(home.path().join("workspaces/files")).unwrap();
    std::fs::write(home.path().join("workspaces/files/a.txt"), "a\n").unwrap();
    // Inside the repository, of another one, not of GitHub, without a work tree, and no repository at all.
    for at in ["mine/orders", "other", "lab", "bare", "files"] {
        let path = format!("~/workspaces/{at}");
        let e = clone_it(&s, home.path(), of_courier("acme/courier", &path))
            .await
            .unwrap_err();
        assert_eq!(e.code, "CLONE_FAILED", "{at}");
        assert!(
            e.message.starts_with("There is already a folder at "),
            "{}",
            e.message
        );
        assert!(!format!("{e:?}").contains("s3cr3t"), "{e:?}");
    }
    // The copy an agent works in, and a link to the repository.
    git(
        &mine,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "iii-cloud/ready-production",
            "../copy",
        ],
    );
    let e = clone_it(
        &s,
        home.path(),
        of_courier("acme/courier", "~/workspaces/copy"),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "AGENT_COPY");
    std::os::unix::fs::symlink(&mine, home.path().join("workspaces/link")).unwrap();
    let e = clone_it(
        &s,
        home.path(),
        of_courier("acme/courier", "~/workspaces/link"),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "INVALID_REQUEST");
    assert_eq!(entries(&s), []);
    // Without the project, the repository itself is refused, as it always was.
    let e = clone_it(
        &s,
        home.path(),
        request("acme/courier", "~/workspaces/mine"),
    )
    .await
    .unwrap_err();
    assert_eq!(e.code, "CLONE_FAILED");
}

/// What the person chose for a folder they used stays when they give it again.
#[tokio::test]
async fn a_folder_used_before_keeps_its_environment() {
    let s = without_courier().await;
    let home = home();
    let dir = folder(
        home.path(),
        "workspaces/mine",
        "git@github.com:acme/courier.git",
    );
    let used = RecentProject {
        mode: WorkspaceMode::Checkout,
        ..support::live::recent(&dir)
    };
    s.h.ctx
        .store
        .update(|st| st.recent_projects.push(used.clone()));
    clone_it(
        &s,
        home.path(),
        of_courier("acme/courier", "~/workspaces/mine"),
    )
    .await
    .unwrap();
    let known = entries(&s);
    assert_eq!(known.len(), 1);
    assert_eq!(
        (&known[0].environment_id, known[0].mode),
        (&used.environment_id, WorkspaceMode::Checkout)
    );
}

#[tokio::test]
async fn a_clone_that_did_not_end_well_is_remembered_nowhere() {
    let s = without_courier().await;
    let home = home();
    let server = MockServer::start().await;
    // One is refused by GitHub, the other never ends.
    Mock::given(path_regex("^/broken/"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(3_600)))
        .mount(&server)
        .await;
    let port = server.address().port();
    let token = format!("http://ghp_s3cr3t@127.0.0.1:{port}");
    for owner in ["broken", "endless"] {
        send(owner, &format!("{token}/{owner}/"));
        let repository = format!("{owner}/courier");
        s.cloud.lock().unwrap().project["repository"]["full_name"] = repository.clone().into();
        let limit = Bounds {
            limit: Duration::from_millis(900),
            max_out: 1 << 10,
        };
        let request = of_courier(&repository, "~/workspaces/courier");
        let e = clone_for(&s.h.ctx, home.path(), request, limit)
            .await
            .unwrap_err();
        assert_eq!(e.code, "CLONE_FAILED", "{owner}");
        assert!(!format!("{e:?}").contains("s3cr3t"), "{e:?}");
        assert_eq!(entries(&s), [], "{owner}");
        assert!(!home.path().join("workspaces/courier").exists());
    }
}

#[tokio::test]
async fn an_agent_never_clones() {
    let s = without_courier().await;
    for chat in [Some("s-1".to_string()), None] {
        let e = persons_call(&s.h.ctx, "iii-cloud::clone", &Caller::Agent(chat))
            .await
            .unwrap_err();
        assert_eq!(e.code, "PERSON_ONLY");
    }
}
