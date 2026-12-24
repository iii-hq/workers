//! `iii-cloud::clone` against repositories on this machine: git's own `insteadOf` sends
//! `https://github.com/<owner>/` to a folder or to a server of the test, so nothing reaches GitHub.

mod support;

use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use iii_cloud::bounded::Bounds;
use iii_cloud::project::{clone_under, clone_within};
use iii_cloud::types::CloneRequest;
use support::repo::git;
use wiremock::matchers::any;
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
    }
}

#[tokio::test]
async fn the_repository_lands_in_the_new_folder_and_in_no_other() {
    let origin = owners().join("acme/courier");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    git(&origin, &["config", "user.email", "ana@acme.test"]);
    git(&origin, &["config", "user.name", "Ana"]);
    std::fs::write(origin.join("worker-compose.yaml"), "name: courier\n").unwrap();
    git(&origin, &["add", "."]);
    git(&origin, &["commit", "-q", "-m", "First"]);
    send("acme", &format!("file://{}/acme/", owners().display()));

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
    assert!(started.elapsed() < Duration::from_secs(20));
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
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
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
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(e.code, "CLONE_FAILED");
    assert!(e.message.contains("took too long"), "{}", e.message);
    assert!(!home.path().join("workspaces/docs").exists());
}
