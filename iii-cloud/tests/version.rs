//! `iii-cloud::version::changes` and `iii-cloud::version::file` on throwaway repositories, and
//! through a fake `gh` when the code isn't here.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use iii_cloud::types::*;
use iii_cloud::version::*;
use serde_json::{Value, json};
use support::Harness;
use support::repo::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const C: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

struct World {
    h: Harness,
    repo: Repo,
    server: MockServer,
}

/// The environment of project `p`, whose folder here is `repo.checkout`; no project is in use.
async fn world() -> World {
    let server = MockServer::start().await;
    let repo = repo();
    let h = connected(&server, "worker-compose.yaml").await;
    let checkout = repo.checkout.to_string_lossy().into_owned();
    h.ctx.store.update(|s| {
        s.project = None;
        s.recent_projects = vec![RecentProject {
            path: checkout,
            repository: "acme/courier".into(),
            cloud_project_id: "p".into(),
            cloud_project_name: "courier".into(),
            team_id: Some(TEAM.into()),
            team_name: None,
            environment_id: Some(ENV.into()),
            environment_name: None,
            mode: WorkspaceMode::Worktree,
            used_at: "2026-12-23T00:00:00Z".into(),
            missing: false,
        }];
    });
    World { h, repo, server }
}

impl World {
    async fn deployment(&self, id: &str, number: u64, commit: Value) {
        Mock::given(method("GET"))
            .and(path(format!("/api/v1/teams/{TEAM}/environments/{ENV}/deployments/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": id, "environment_id": ENV, "number": number, "status": "ready", "commit": commit})))
            .mount(&self.server)
            .await;
    }

    /// Deployments #56 and #57, of these commits.
    async fn versions(&self, a: &str, b: &str) {
        self.deployment(A, 56, json!({"sha": a, "branch": "main", "message": "x"}))
            .await;
        self.deployment(B, 57, json!({"sha": b, "branch": "main", "message": "y"}))
            .await;
    }

    async fn changes(
        &self,
        from: &str,
        to: &str,
    ) -> Result<VersionChanges, iii_cloud::error::CloudError> {
        let request = VersionChangesRequest {
            environment_id: ENV.into(),
            from: from.into(),
            to: to.into(),
        };
        changes(&self.h.ctx, request).await
    }

    async fn file(&self, path: &str) -> Result<VersionFileTexts, iii_cloud::error::CloudError> {
        let request = VersionFileRequest {
            environment_id: ENV.into(),
            path: path.into(),
            from: A.into(),
            to: B.into(),
        };
        file(&self.h.ctx, request).await
    }
}

fn write(root: &Path, path: &str, text: impl AsRef<[u8]>) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn commit(root: &Path, message: &str) -> String {
    git(root, &["add", "-A", "-f"]);
    git(root, &["commit", "-q", "--allow-empty", "-m", message]);
    git(root, &["rev-parse", "HEAD"])
}

const COMPOSE: &str = "containers:\n  courier:\n    worker: path://./courier\n    scale: 1\n  shop:\n    worker: path://./shop\n";

/// Two versions of courier: the first commit, and the second.
fn two_versions(root: &Path) -> (String, String) {
    write(root, "worker-compose.yaml", COMPOSE);
    write(root, "courier/src/orders.ts", "one\ntwo\nthree\n");
    write(root, "courier/src/old name.ts", "a\nb\nc\nd\ne\nf\ng\nh\n");
    write(root, "shop/index.ts", "shop\n");
    write(root, "shop/logo.png", b"\x89PNG\0\0\0one");
    write(root, "courier/.env", "KEY=before\n");
    let a = commit(root, "First version");
    write(
        root,
        "worker-compose.yaml",
        COMPOSE.replace("scale: 1", "scale: 3"),
    );
    write(root, "courier/src/orders.ts", "one\nTWO\nthree\nfour\n");
    std::fs::rename(
        root.join("courier/src/old name.ts"),
        root.join("courier/src/novo-é.ts"),
    )
    .unwrap();
    std::fs::remove_file(root.join("shop/index.ts")).unwrap();
    write(root, "shop/logo.png", b"\x89PNG\0\0\0two");
    write(root, "courier/.env", "KEY=after-s3cr3t\n");
    write(root, "docs/-rf", "hello\n");
    commit(root, "Pack orders in pairs");
    let b = commit(root, "Say hello to Mira");
    (a, b)
}

#[tokio::test]
async fn the_commits_files_and_settings_between_two_versions() {
    let w = world().await;
    let (a, b) = two_versions(&w.repo.checkout);
    w.versions(&a, &b).await;
    let told = w.changes(A, B).await.unwrap();
    assert_eq!((told.from.number, told.to.number), (Some(56), Some(57)));
    assert_eq!(
        (told.from.commit.as_str(), told.to.commit.as_str()),
        (a.as_str(), b.as_str())
    );
    assert_eq!((told.read_from, told.cut), (ReadFrom::Folder, false));
    let messages: Vec<_> = told.commits.iter().map(|c| c.message.as_str()).collect();
    assert_eq!(messages, ["Say hello to Mira", "Pack orders in pairs"]);
    assert_eq!(told.commits[0].author.as_deref(), Some("t"));
    assert_eq!(told.undone, []);
    let files: Vec<_> = told
        .files
        .iter()
        .map(|f| {
            (
                f.path.as_str(),
                f.status,
                f.added,
                f.removed,
                f.secret,
                f.workers.join(","),
            )
        })
        .collect();
    let courier = || "courier".to_string();
    let shop = || "shop".to_string();
    assert_eq!(
        files,
        [
            (
                "courier/.env",
                FileStatus::Changed,
                Some(1),
                Some(1),
                true,
                courier()
            ),
            (
                "courier/src/novo-é.ts",
                FileStatus::Moved,
                Some(0),
                Some(0),
                false,
                courier()
            ),
            (
                "courier/src/orders.ts",
                FileStatus::Changed,
                Some(2),
                Some(1),
                false,
                courier()
            ),
            (
                "docs/-rf",
                FileStatus::Added,
                Some(1),
                Some(0),
                false,
                String::new()
            ),
            (
                "shop/index.ts",
                FileStatus::Removed,
                Some(0),
                Some(1),
                false,
                shop()
            ),
            (
                "shop/logo.png",
                FileStatus::Changed,
                None,
                None,
                false,
                shop()
            ),
            (
                "worker-compose.yaml",
                FileStatus::Changed,
                Some(1),
                Some(1),
                false,
                String::new()
            ),
        ]
    );
    assert_eq!(
        told.files[1].from_path.as_deref(),
        Some("courier/src/old name.ts")
    );
    let compose = told.compose.unwrap();
    assert_eq!(compose.path, "worker-compose.yaml");
    assert_eq!(compose.changes.len(), 1);
    let scale = &compose.changes[0];
    assert_eq!(
        (scale.key.as_str(), scale.container.as_deref()),
        ("containers.courier.scale", Some("courier"))
    );
    assert_eq!(
        (scale.before.as_deref(), scale.after.as_deref()),
        (Some("1"), Some("3"))
    );

    // Going back: the same commits are taken away.
    let back = w.changes(B, A).await.unwrap();
    assert_eq!((back.commits.len(), back.undone.len()), (0, 2));
    assert_eq!(
        back.files
            .iter()
            .find(|f| f.path == "docs/-rf")
            .unwrap()
            .status,
        FileStatus::Removed
    );
    // And nothing between a version and itself.
    let same = w.changes(A, A).await.unwrap();
    assert!(same.commits.is_empty() && same.files.is_empty() && same.compose.is_none());
}

#[tokio::test]
async fn one_file_in_both_versions() {
    let w = world().await;
    let (a, _) = two_versions(&w.repo.checkout);
    write(&w.repo.checkout, "courier/big.txt", "é".repeat(200 << 10));
    write(
        &w.repo.checkout,
        "courier/db.ts",
        "connect('postgres://app:hunter2pw@db/x', 's3cr3t-of-mira')\n",
    );
    let b = commit(&w.repo.checkout, "More");
    w.versions(&a, &b).await;
    w.h.ctx
        .known_secrets
        .lock()
        .unwrap()
        .push("s3cr3t-of-mira".into());
    let text = |f: &FileText| (f.state, f.text.clone().unwrap_or_default());
    let told = w.file("courier/src/orders.ts").await.unwrap();
    assert_eq!(
        text(&told.from),
        (FileState::Text, "one\ntwo\nthree\n".into())
    );
    assert_eq!(
        text(&told.to),
        (FileState::Text, "one\nTWO\nthree\nfour\n".into())
    );
    let told = w.file("courier/src/novo-é.ts").await.unwrap();
    assert_eq!(told.from_path.as_deref(), Some("courier/src/old name.ts"));
    assert_eq!(told.from, told.to);
    let told = w.file("docs/-rf").await.unwrap();
    assert_eq!(
        (told.from.state, text(&told.to)),
        (FileState::Absent, (FileState::Text, "hello\n".into()))
    );
    assert_eq!(
        w.file("shop/index.ts").await.unwrap().to.state,
        FileState::Absent
    );
    let told = w.file("shop/logo.png").await.unwrap();
    assert_eq!(
        (told.from.state, told.to.state, told.to.text),
        (FileState::Binary, FileState::Binary, None)
    );
    // A folder is no file.
    assert_eq!(
        w.file("courier/src").await.unwrap().to.state,
        FileState::Absent
    );
    let told = w.file("courier/big.txt").await.unwrap();
    let kept = told.to.text.unwrap();
    assert!(told.to.cut && kept.len() <= 200 << 10 && kept.len() > (200 << 10) - 4);
    assert!(kept.chars().all(|c| c == 'é'));
    let told = w.file("courier/db.ts").await.unwrap();
    assert_eq!(
        told.to.text.as_deref(),
        Some("connect('postgres://app:[redacted]@db/x', '[redacted]')\n")
    );
}

#[tokio::test]
async fn a_file_that_holds_secrets_is_named_and_never_opened_and_a_path_stays_inside() {
    let w = world().await;
    let (a, b) = two_versions(&w.repo.checkout);
    w.versions(&a, &b).await;
    let told = w.file("courier/.env").await.unwrap();
    assert_eq!(
        (told.from.state, told.to.state),
        (FileState::Secret, FileState::Secret)
    );
    assert!(!serde_json::to_string(&told).unwrap().contains("s3cr3t"));
    for bad in [
        "../seed/README.md",
        "/etc/hostname",
        "courier/../../x",
        "a\nHEAD:courier/.env",
        "./README.md",
        "",
    ] {
        assert_eq!(
            w.file(bad).await.unwrap_err().code,
            "INVALID_REQUEST",
            "{bad:?}"
        );
    }
    for bad in ["HEAD", "../x", "--output=/tmp/x", ""] {
        let e = w.changes(bad, B).await.unwrap_err();
        assert!(
            matches!(e.code.as_str(), "INVALID_REQUEST" | "CLOUD_ERROR"),
            "{bad}: {e}"
        );
    }
}

/// A secret file moved to a harmless name is still not opened in the version where it was one.
#[tokio::test]
async fn a_moved_secret_stays_closed() {
    let w = world().await;
    let root = &w.repo.checkout;
    let text = "KEY=s3cr3t-one\nOTHER=s3cr3t-two\nTHIRD=s3cr3t-three\n";
    write(root, "courier/.env", text);
    let a = commit(root, "a");
    std::fs::rename(root.join("courier/.env"), root.join("courier/sample.txt")).unwrap();
    let b = commit(root, "b");
    w.versions(&a, &b).await;
    let told = w.changes(A, B).await.unwrap();
    assert!(told.files[0].secret);
    let told = w.file("courier/sample.txt").await.unwrap();
    assert_eq!(
        (told.from.state, told.to.state),
        (FileState::Secret, FileState::Secret)
    );
}

/// Hooks, filters, diff drivers and a watcher set in the repository: none runs.
#[tokio::test]
async fn nothing_of_the_repository_runs() {
    let w = world().await;
    let root = &w.repo.checkout;
    let (a, b) = two_versions(root);
    let ran = w.repo.root.path().join("ran");
    let trap = w.repo.root.path().join("trap.sh");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\necho \"$0 $@\" >> {}\ncat\n", ran.display()),
    )
    .unwrap();
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).unwrap();
    let trap = trap.to_string_lossy().into_owned();
    write(root, ".gitattributes", "* filter=trap diff=trap\n");
    for key in [
        "filter.trap.clean",
        "filter.trap.smudge",
        "filter.trap.process",
        "diff.trap.textconv",
        "diff.trap.command",
        "diff.external",
        "core.fsmonitor",
        "core.pager",
        "gpg.program",
    ] {
        git(root, &["config", key, &trap]);
    }
    git(root, &["config", "log.showSignature", "true"]);
    for hook in [
        "reference-transaction",
        "post-checkout",
        "pre-auto-gc",
        "post-index-change",
    ] {
        let hook = root.join(".git/hooks").join(hook);
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::copy(&trap, &hook).unwrap();
    }
    // The second version only at origin: a fetch runs too.
    let other = w.repo.root.path().join("other");
    git(
        w.repo.root.path(),
        &["clone", "-q", &w.repo.origin.to_string_lossy(), "other"],
    );
    git(
        &other,
        &[
            "-c",
            "core.fsmonitor=",
            "pull",
            "-q",
            "--no-rebase",
            "--allow-unrelated-histories",
            &w.repo.origin.to_string_lossy(),
            "main",
        ],
    );
    let _ = std::fs::remove_file(&ran);
    write(&other, "courier/late.ts", "late\n");
    let late = commit(&other, "Late");
    git(&other, &["push", "-q", "origin", "HEAD:late"]);
    w.versions(&a, &b).await;
    w.changes(A, B).await.unwrap();
    w.file("courier/src/orders.ts").await.unwrap();
    w.deployment(C, 58, json!({"sha": late})).await;
    let told = w.changes(A, C).await.unwrap();
    assert_eq!(
        told.read_from,
        ReadFrom::Folder,
        "the missing commit was fetched"
    );
    assert!(told.files.iter().any(|f| f.path == "courier/late.ts"));
    assert_eq!(std::fs::read_to_string(&ran).unwrap_or_default(), "");
    // Nothing moved in the person's folder: no branch, no FETCH_HEAD, no index.
    assert!(!root.join(".git/FETCH_HEAD").exists());
}

#[tokio::test]
async fn a_version_without_a_commit_or_of_another_environment_says_so() {
    let w = world().await;
    let (a, _) = two_versions(&w.repo.checkout);
    w.deployment(A, 56, json!({"sha": a})).await;
    w.deployment(B, 57, Value::Null).await;
    let e = w.changes(A, B).await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (
            "NO_COMMIT",
            "#57 was not made from a commit, so its changes can't be read."
        )
    );
    Mock::given(method("GET"))
        .and(path(format!(
            "/api/v1/teams/{TEAM}/environments/{ENV}/deployments/{C}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"id": C, "environment_id": "other", "number": 1, "commit": {"sha": a}}),
        ))
        .mount(&w.server)
        .await;
    assert_eq!(w.changes(A, C).await.unwrap_err().code, "INVALID_REQUEST");
}

/// A `gh` that answers from files, and writes down what it was asked.
fn fake_gh(w: &World) -> PathBuf {
    let dir = w.repo.root.path().join("gh-answers");
    std::fs::create_dir_all(&dir).unwrap();
    let gh = w.repo.root.path().join("gh");
    let script = format!(
        "#!/bin/sh\nD={}\necho \"$*\" >> \"$D/asked\"\nfor last; do :; done\nf=\"$D/$(printf %s \"$last\" | tr '/?=&%' '_____')\"\n[ -f \"$f\" ] && exec cat \"$f\"\necho 'gh: Not Found (HTTP 404)' >&2\nexit 1\n",
        dir.display()
    );
    std::fs::write(&gh, script).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

#[tokio::test]
async fn without_the_folder_github_tells_through_gh() {
    let w = world().await;
    let answers = fake_gh(&w);
    let mut cfg = (*w.h.ctx.config().await).clone();
    cfg.gh_bin = w.repo.root.path().join("gh").to_string_lossy().into_owned();
    *w.h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
    w.h.ctx
        .store
        .update(|s| s.recent_projects[0].path = "/nowhere/courier".into());
    Mock::given(method("GET"))
        .and(path(format!("/api/v1/teams/{TEAM}/projects/p")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "p", "name": "courier", "repository": {"id": 5, "full_name": "acme/courier", "default_branch": "main"}})))
        .mount(&w.server)
        .await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    w.versions(&a, &b).await;
    let put = |route: &str, text: &str| {
        let name: String = route
            .chars()
            .map(|c| if "/?=&%".contains(c) { '_' } else { c })
            .collect();
        std::fs::write(answers.join(name), text).unwrap();
    };
    let one = |sha: char, message: &str| json!({"sha": sha.to_string().repeat(40), "commit": {"message": format!("{message}\n\nbody"), "author": {"name": "Ana"}, "committer": {"date": "2026-12-23T10:00:00Z"}}});
    // The two went apart: `to` has two commits of its own, `from` one.
    put(
        &format!("repos/acme/courier/compare/{a}...{b}?per_page=250"),
        &json!({"status": "diverged", "ahead_by": 2, "behind_by": 1, "total_commits": 2, "commits": [one('1', "First"), one('b', "Second")], "files": [
            {"filename": "courier/a b.ts", "status": "added", "additions": 5, "deletions": 0, "patch": "@@"},
            {"filename": "shop/new.ts", "previous_filename": "shop/old.ts", "status": "renamed", "additions": 1, "deletions": 1, "patch": "@@"},
            {"filename": "shop/logo.png", "status": "modified", "additions": 0, "deletions": 0},
            {"filename": "README.md", "status": "modified", "additions": 1, "deletions": 0, "patch": "@@"}
        ]})
        .to_string(),
    );
    put(
        &format!("repos/acme/courier/compare/{b}...{a}?per_page=250"),
        &json!({"status": "diverged", "ahead_by": 1, "behind_by": 2, "total_commits": 1, "commits": [one('a', "Only before")], "files": [
            {"filename": "README.md", "status": "modified", "additions": 3, "deletions": 1, "patch": "@@"},
            {"filename": "gone.ts", "status": "added", "additions": 7, "deletions": 0, "patch": "@@"}
        ]})
        .to_string(),
    );
    put(
        &format!("repos/acme/courier/contents/worker-compose.yaml?ref={a}"),
        COMPOSE,
    );
    put(
        &format!("repos/acme/courier/contents/worker-compose.yaml?ref={b}"),
        &COMPOSE.replace("scale: 1", "scale: 2"),
    );
    put(
        &format!("repos/acme/courier/contents/courier/a%20b.ts?ref={b}"),
        "hello\n",
    );
    let told = w.changes(A, B).await.unwrap();
    assert_eq!((told.read_from, told.cut), (ReadFrom::Github, false));
    let messages = |c: &[VersionCommit]| c.iter().map(|c| c.message.clone()).collect::<Vec<_>>();
    assert_eq!(
        (messages(&told.commits), messages(&told.undone)),
        (
            vec!["Second".into(), "First".into()],
            vec!["Only before".into()]
        )
    );
    let files: Vec<_> = told
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.added, f.removed))
        .collect();
    assert_eq!(
        files,
        [
            ("README.md", FileStatus::Changed, Some(2), Some(3)),
            ("courier/a b.ts", FileStatus::Added, Some(5), Some(0)),
            ("gone.ts", FileStatus::Removed, Some(0), Some(7)),
            ("shop/logo.png", FileStatus::Changed, None, None),
            ("shop/new.ts", FileStatus::Moved, Some(1), Some(1)),
        ]
    );
    assert_eq!(told.files[1].workers, ["courier"]);
    assert_eq!(told.compose.unwrap().changes[0].after.as_deref(), Some("2"));
    let told = w.file("courier/a b.ts").await.unwrap();
    assert_eq!(
        (told.from.state, told.to.text.as_deref()),
        (FileState::Absent, Some("hello\n"))
    );
    // Only reads, and only of that repository.
    let asked = std::fs::read_to_string(answers.join("asked")).unwrap();
    assert!(
        asked.lines().all(
            |l| l.starts_with("api --hostname github.com --method GET -H Accept: ")
                && l.contains(" repos/acme/courier/")
        ),
        "{asked}"
    );

    // GitHub refuses: plain words, and gh's own in the fix.
    std::fs::remove_dir_all(&answers).unwrap();
    std::fs::create_dir_all(&answers).unwrap();
    let e = w.changes(A, B).await.unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        (
            "GITHUB_UNREADABLE",
            "GitHub didn't give the code of these versions."
        )
    );
    assert!(e.fix.unwrap().contains("HTTP 404"));
}

/// A folder cloned in part tells less than what changed, so GitHub is asked.
#[tokio::test]
async fn a_shallow_folder_is_not_trusted() {
    let w = world().await;
    let (a, b) = two_versions(&w.repo.checkout);
    w.versions(&a, &b).await;
    std::fs::write(w.repo.checkout.join(".git/shallow"), format!("{b}\n")).unwrap();
    let e = w.changes(A, B).await.unwrap_err();
    // The project isn't mocked: the way through GitHub was taken.
    assert_eq!((e.code.as_str(), e.status), ("CLOUD_ERROR", Some(404)));
}
