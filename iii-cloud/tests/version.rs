//! `iii-cloud::version::changes` and `iii-cloud::version::file` on throwaway repositories, and
//! through a fake `gh` when the code isn't here.

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use iii_cloud::types::*;
use iii_cloud::version::*;
use serde_json::{Value, json};
use support::Harness;
use support::keys;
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
            unasked: None,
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

/// git says how long a file is, then stops: what came of it is not the file.
#[tokio::test]
async fn a_file_that_git_reads_in_part_is_refused() {
    let w = world().await;
    let root = &w.repo.checkout;
    let a = commit(root, "First version");
    // Of a hash each, so that git can't make it small.
    let line = |n: u64| {
        use sha2::Digest;
        hex::encode(sha2::Sha256::digest(n.to_be_bytes())) + "\n"
    };
    let text: String = (0..2000).map(line).collect();
    write(root, "docs/ids.txt", &text[..64 << 10]);
    let b = commit(root, "Say which orders");
    w.versions(&a, &b).await;
    assert!(w.file("docs/ids.txt").await.unwrap().to.text.is_some());

    let sha = git(root, &["rev-parse", "HEAD:docs/ids.txt"]);
    let kept = root.join(".git/objects").join(&sha[..2]).join(&sha[2..]);
    let whole = std::fs::read(&kept).unwrap();
    // Without the last byte git gives all of this text, 4 of its 16 KB, and only then says that it isn't right.
    for left in [whole.len() / 2, whole.len() - 1] {
        std::fs::remove_file(&kept).unwrap();
        std::fs::write(&kept, &whole[..left]).unwrap();
        let e = w.file("docs/ids.txt").await.unwrap_err();
        assert_eq!(e.code, "GIT_FAILED", "{left}: {e}");
        assert!(e.message.contains("docs/ids.txt"), "{e}");
    }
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

/// A `gh` that answers from files, and writes down what it was asked. `graphql` answers what a path
/// is, and that there is no such repository until `has_repository` is there.
struct FakeGh(PathBuf);

impl FakeGh {
    /// The project's code isn't on this machine.
    async fn of(w: &World) -> FakeGh {
        let dir = w.repo.root.path().join("gh-answers");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("has_repository"), "").unwrap();
        let gh = w.repo.root.path().join("gh");
        let script = r#"#!/bin/sh
D=@dir@
echo "$*" >> "$D/asked"
for last; do case "$last" in oid=*) oid="${last#oid=}";; esac; done
name() { printf %s "$1" | tr '/?=&% ' '______'; }
if [ "$2" = graphql ]; then
  if [ ! -f "$D/has_repository" ]; then
    echo '{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","path":["repository"]}]}'
    echo "gh: Could not resolve to a Repository with the name 'acme/courier'." >&2
    exit 1
  fi
  path="${last#path=}"
  entry="$D/tree_${oid}_$(name "$path")"
  if [ ! -f "$entry" ]; then
    # As GitHub does: an answer, and an error beside it.
    echo "{\"data\":{\"repository\":{\"object\":{\"file\":null}}},\"errors\":[{\"type\":\"NOT_FOUND\",\"path\":[\"repository\",\"object\",\"file\"],\"locations\":[{\"line\":1,\"column\":9}],\"message\":\"Could not resolve file for path '$path'.\"}]}"
    echo "gh: Could not resolve file for path '$path'." >&2
    exit 1
  fi
  echo "{\"data\":{\"repository\":{\"object\":{\"file\":$(cat "$entry")}}}}"
  exit 0
fi
f="$D/$(name "$last")"
[ -f "$f" ] && exec cat "$f"
echo 'gh: Not Found (HTTP 404)' >&2
exit 1
"#;
        std::fs::write(&gh, script.replace("@dir@", &dir.display().to_string())).unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cfg = (*w.h.ctx.config().await).clone();
        cfg.gh_bin = gh.to_string_lossy().into_owned();
        *w.h.ctx.cfg.write().await = std::sync::Arc::new(cfg);
        w.h.ctx
            .store
            .update(|s| s.recent_projects[0].path = "/nowhere/courier".into());
        Mock::given(method("GET"))
            .and(path(format!("/api/v1/teams/{TEAM}/projects/p")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "p", "name": "courier", "repository": {"id": 5, "full_name": "acme/courier", "default_branch": "main"}})))
            .mount(&w.server)
            .await;
        FakeGh(dir)
    }

    fn put(&self, route: &str, text: impl AsRef<[u8]>) {
        let name = |c: char| if "/?=&% ".contains(c) { '_' } else { c };
        let name: String = route.chars().map(name).collect();
        std::fs::write(self.0.join(name), text).unwrap();
    }

    /// A file of a commit; `mode` as GitHub writes it, in decimal.
    fn file(&self, commit: &str, path: &str, mode: u32, text: impl AsRef<[u8]>) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let sha = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let sha = format!("{sha:040x}");
        let kind = if mode == 0o40_000 { "tree" } else { "blob" };
        let entry = json!({"mode": mode, "type": kind, "oid": sha});
        self.put(&format!("tree_{commit}_{path}"), entry.to_string());
        self.put(&format!("repos/acme/courier/git/blobs/{sha}"), text);
    }

    fn asked(&self) -> String {
        std::fs::read_to_string(self.0.join("asked")).unwrap_or_default()
    }
}

const PLAIN: u32 = 0o100_644;
const LINK: u32 = 0o120_000;

#[tokio::test]
async fn without_the_folder_github_tells_through_gh() {
    let w = world().await;
    let gh = FakeGh::of(&w).await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    w.versions(&a, &b).await;
    let put = |route: &str, text: &str| gh.put(route, text);
    let one = |sha: char, message: &str| json!({"sha": sha.to_string().repeat(40), "commit": {"message": format!("{message}\n\nbody"), "author": {"name": "Ana"}, "committer": {"date": "2026-12-23T10:00:00Z"}}});
    // The two went apart: `to` has two commits of its own, `from` one.
    put(
        &format!("repos/acme/courier/compare/{a}...{b}?per_page=100"),
        &json!({"status": "diverged", "ahead_by": 2, "behind_by": 1, "total_commits": 2, "commits": [one('1', "First"), one('b', "Second")], "files": [
            {"filename": "courier/a b.ts", "status": "added", "additions": 5, "deletions": 0, "patch": "@@"},
            {"filename": "shop/new.ts", "previous_filename": "shop/old.ts", "status": "renamed", "additions": 1, "deletions": 1, "patch": "@@"},
            {"filename": "shop/logo.png", "status": "modified", "additions": 0, "deletions": 0},
            {"filename": "README.md", "status": "modified", "additions": 1, "deletions": 0, "patch": "@@"}
        ]})
        .to_string(),
    );
    put(
        &format!("repos/acme/courier/compare/{b}...{a}?per_page=100"),
        &json!({"status": "diverged", "ahead_by": 1, "behind_by": 2, "total_commits": 1, "commits": [one('a', "Only before")], "files": [
            {"filename": "README.md", "status": "modified", "additions": 3, "deletions": 1, "patch": "@@"},
            {"filename": "gone.ts", "status": "added", "additions": 7, "deletions": 0, "patch": "@@"}
        ]})
        .to_string(),
    );
    gh.file(&a, "worker-compose.yaml", PLAIN, COMPOSE);
    let after = COMPOSE.replace("scale: 1", "scale: 2");
    gh.file(&b, "worker-compose.yaml", PLAIN, after);
    gh.file(&b, "courier/a b.ts", 0o100_755, "hello\n");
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
            ("README.md", FileStatus::Changed, None, None),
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
    let asked = gh.asked();
    assert!(
        asked.lines().all(|l| {
            l.starts_with("api --hostname github.com --method GET -H Accept: ")
                && l.contains(" repos/acme/courier/")
                || l.starts_with("api graphql --hostname github.com -f query=query(")
                    && l.contains(" -f owner=acme -f name=courier -f oid=")
        }),
        "{asked}"
    );

    // GitHub refuses: plain words, and gh's own in the fix.
    std::fs::remove_dir_all(&gh.0).unwrap();
    std::fs::create_dir_all(&gh.0).unwrap();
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

/// GitHub lists the oldest commits first, a hundred a page: the newest are told, whatever how many there are.
#[tokio::test]
async fn the_newest_commits_of_a_long_comparison_are_told() {
    let w = world().await;
    let gh = FakeGh::of(&w).await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    w.versions(&a, &b).await;
    let one = |n: usize| json!({"sha": format!("{n:040x}"), "commit": {"message": format!("Commit {n}"), "author": {"name": "Ana"}, "committer": {"date": "2026-12-23T10:00:00Z"}}});
    gh.file(&a, "worker-compose.yaml", PLAIN, COMPOSE);
    gh.file(&b, "worker-compose.yaml", PLAIN, COMPOSE);
    for (total, cut) in [
        (100, false),
        (101, false),
        (200, false),
        (201, true),
        (730, true),
    ] {
        let route = format!("repos/acme/courier/compare/{a}...{b}?per_page=100");
        for (n, page) in (1..=total).collect::<Vec<usize>>().chunks(100).enumerate() {
            // A page that has none of the newest isn't asked for.
            if n > 0 && page.last().unwrap() + 200 <= total {
                continue;
            }
            let commits: Vec<_> = page.iter().map(|n| one(*n)).collect();
            let files = match n {
                0 => {
                    json!([{"filename": "README.md", "status": "modified", "additions": 1, "deletions": 0, "patch": "@@"}])
                }
                _ => json!([]),
            };
            let answer =
                json!({"behind_by": 0, "total_commits": total, "commits": commits, "files": files});
            let route = match n {
                0 => route.clone(),
                _ => format!("{route}&page={}", n + 1),
            };
            gh.put(&route, answer.to_string());
        }
        let told = w.changes(A, B).await.unwrap();
        assert_eq!(told.cut, cut, "{total}");
        assert_eq!(told.files.len(), 1);
        let messages: Vec<_> = told.commits.iter().map(|c| c.message.clone()).collect();
        let newest = (1..=total).rev().take(200);
        let want: Vec<_> = newest.map(|n| format!("Commit {n}")).collect();
        assert_eq!(messages, want, "{total}");
    }
}

/// What both versions changed since they parted is told by what each has now, not by the two changes.
#[tokio::test]
async fn a_file_both_versions_changed_is_compared_as_each_has_it() {
    let w = world().await;
    let gh = FakeGh::of(&w).await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    w.versions(&a, &b).await;
    let file = |path: &str, status: &str, sha: &str, from: Option<&str>| json!({"filename": path, "status": status, "sha": sha, "previous_filename": from, "additions": 3, "deletions": 1, "patch": "@@"});
    let put = |from: &str, to: &str, files: Vec<Value>| {
        let route = format!("repos/acme/courier/compare/{from}...{to}?per_page=100");
        let answer = json!({"behind_by": 1, "total_commits": 0, "commits": [], "files": files});
        gh.put(&route, answer.to_string());
    };
    put(
        &a,
        &b,
        vec![
            file("both-the-same.ts", "modified", "1", None),
            file("both-new-the-same.ts", "added", "1", None),
            file("both-gone.ts", "removed", "1", None),
            file("both-moved.ts", "renamed", "1", Some("moved-from.ts")),
            file("apart.ts", "modified", "1", None),
            file("gone-here.ts", "removed", "1", None),
            file("gone-there.ts", "modified", "1", None),
            file("moved-here.ts", "renamed", "1", Some("changed-there.ts")),
            file("moved-over.ts", "renamed", "1", Some("only-moved-here.ts")),
            file("only-here.ts", "added", "1", None),
        ],
    );
    put(
        &b,
        &a,
        vec![
            file("both-the-same.ts", "modified", "1", None),
            file("both-new-the-same.ts", "added", "1", None),
            file("both-gone.ts", "removed", "1", None),
            file("both-moved.ts", "renamed", "1", Some("moved-from.ts")),
            file("apart.ts", "modified", "2", None),
            file("gone-here.ts", "modified", "2", None),
            file("gone-there.ts", "removed", "2", None),
            file("changed-there.ts", "modified", "2", None),
            file("moved-over.ts", "added", "2", None),
            file("only-there.ts", "added", "2", None),
        ],
    );
    gh.file(&a, "worker-compose.yaml", PLAIN, COMPOSE);
    gh.file(&b, "worker-compose.yaml", PLAIN, COMPOSE);
    let told = w.changes(A, B).await.unwrap();
    let files: Vec<_> = told
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status, f.added, f.removed))
        .collect();
    assert_eq!(
        files,
        [
            ("apart.ts", FileStatus::Changed, None, None),
            ("changed-there.ts", FileStatus::Removed, None, None),
            ("gone-here.ts", FileStatus::Removed, None, None),
            ("gone-there.ts", FileStatus::Added, None, None),
            ("moved-here.ts", FileStatus::Added, None, None),
            ("moved-over.ts", FileStatus::Changed, None, None),
            ("only-here.ts", FileStatus::Added, Some(3), Some(1)),
            ("only-moved-here.ts", FileStatus::Removed, None, None),
            ("only-there.ts", FileStatus::Removed, Some(1), Some(3)),
        ]
    );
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

/// GitHub answers what a path is before its text is asked: a link's text would be the other file's.
#[tokio::test]
async fn through_github_a_link_is_named_and_a_refusal_is_no_absence() {
    let w = world().await;
    let gh = FakeGh::of(&w).await;
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    w.versions(&a, &b).await;
    gh.put(
        &format!("repos/acme/courier/compare/{a}...{b}?per_page=100"),
        json!({"behind_by": 0, "total_commits": 0, "commits": [], "files": []}).to_string(),
    );
    for commit in [&a, &b] {
        gh.file(commit, "notes.txt", LINK, "KEY=hunter2\n");
        gh.file(commit, "src", 0o40_000, "");
        gh.file(
            commit,
            "deploy/shop.txt",
            PLAIN,
            "-----BEGIN PRIVATE KEY-----\nMIIE\n",
        );
    }
    gh.file(&b, "@a&b=c.ts", PLAIN, "hello\n");
    let state = |f: VersionFileTexts| (f.from.state, f.to.state);
    let told = w.file("notes.txt").await.unwrap();
    assert_eq!((told.to.state, told.to.text), (FileState::Link, None));
    let told = w.file("deploy/shop.txt").await.unwrap().to;
    assert_eq!(
        (told.state, told.text.as_deref(), told.hidden),
        (
            FileState::Text,
            Some("-----BEGIN PRIVATE KEY-----\n[redacted]\n"),
            1
        )
    );
    for (path, states) in [
        ("src", (FileState::Absent, FileState::Absent)),
        ("nothing.ts", (FileState::Absent, FileState::Absent)),
        ("@a&b=c.ts", (FileState::Absent, FileState::Text)),
    ] {
        assert_eq!(state(w.file(path).await.unwrap()), states, "{path}");
    }
    // A key by its name isn't asked for at all.
    let told = w.file("deploy/shop.key").await.unwrap();
    assert_eq!(told.to.state, FileState::Secret);
    assert!(!gh.asked().contains("shop.key"));
    // The text of a link was never asked for.
    assert_eq!(gh.asked().matches("/git/blobs/").count(), 3);
    // This `gh` may not read the repository: that isn't a file that is in neither version.
    std::fs::remove_file(gh.0.join("has_repository")).unwrap();
    let e = w.file("src/orders.ts").await.unwrap_err();
    assert_eq!(e.code, "GITHUB_UNREADABLE");
    assert!(e.fix.unwrap().contains("Could not resolve"));
}

/// An error beside the answer is an absence only when it is GitHub's for that path.
#[tokio::test]
async fn an_error_of_github_is_an_absence_only_for_the_path() {
    let w = world().await;
    let _gh = FakeGh::of(&w).await;
    w.versions(&"a".repeat(40), &"b".repeat(40)).await;
    let gh = w.repo.root.path().join("gh");
    let file = r#""path":["repository","object","file"]"#;
    let absent = format!(r#"{{"type":"NOT_FOUND",{file}}}"#);
    for (object, errors, told) in [
        (r#"{"file":null}"#, absent.clone(), true),
        (
            r#"{"file":null}"#,
            format!(r#"{{"type":"FORBIDDEN",{file}}}"#),
            false,
        ),
        (
            r#"{"file":null}"#,
            r#"{"type":"NOT_FOUND","path":["repository"]}"#.into(),
            false,
        ),
        (
            r#"{"file":null}"#,
            format!(r#"{absent},{{"type":"RATE_LIMITED"}}"#),
            false,
        ),
        (r#"{"file":null}"#, String::new(), false),
        ("null", absent, false),
    ] {
        let answer =
            format!(r#"{{"data":{{"repository":{{"object":{object}}}}},"errors":[{errors}]}}"#);
        std::fs::write(&gh, format!("#!/bin/sh\necho '{answer}'\nexit 1\n")).unwrap();
        let got = w.file("src/orders.ts").await;
        match got {
            Ok(got) => assert!(told && got.to.state == FileState::Absent, "{answer}"),
            Err(e) => assert!(!told && e.code == "GITHUB_UNREADABLE", "{answer}: {e}"),
        }
    }
}

/// A private key is hidden however it is written: in a file, in a log, and in what an agent reads of a version.
#[tokio::test]
async fn a_private_key_is_shown_nowhere_however_it_is_written() {
    let w = world().await;
    let root = &w.repo.checkout;
    write(root, "x", "x");
    let a = commit(root, "a");
    let ways = keys::ways();
    let mut wrong = String::new();
    let mut look = |name: &str, place: &str, told: &str| {
        if keys::shown(told).is_some() || keys::coded_shown(told) {
            wrong += &format!("── {name}, {place}:\n{told}\n");
        }
    };
    for (n, (name, path, text)) in ways.iter().enumerate() {
        look(name, "a file", &iii_cloud::veil::veil(path, text));
        let spans = iii_cloud::veil::logged(text);
        let told = iii_cloud::veil::masked(text, (0, text.len()), &spans);
        look(name, "a log", &told);
        write(root, &format!("k{n}/{path}"), text);
    }
    let b = commit(root, "b");
    w.versions(&a, &b).await;
    for (n, (name, path, _)) in ways.iter().enumerate() {
        let told = w.file(&format!("k{n}/{path}")).await.unwrap().to;
        assert_eq!(told.state, FileState::Text, "{name}");
        assert!(told.hidden > 0, "{name}: {told:?}");
        look(name, "a version", &told.text.unwrap());
    }
    assert!(ways.len() > 50 && wrong.is_empty(), "{wrong}");
}

/// What a person opens after a bad deploy: shown as it is when it only names a secret, and with each
/// secret hidden in its line when it holds one.
#[tokio::test]
async fn a_file_a_person_needs_is_shown_and_its_secrets_are_hidden_in_their_lines() {
    let w = world().await;
    let root = &w.repo.checkout;
    write(root, "x", "x");
    let a = commit(root, "a");
    let plain = "hello: courier\n";
    let whole = [
        (
            "charts/courier/templates/serviceaccount.yaml",
            "kind: ServiceAccount\n",
        ),
        ("locales/en/auth.json", "{\"title\": \"Sign in\"}\n"),
        (
            "migrations/0057_add_password_hash.sql",
            "ALTER TABLE people ADD COLUMN h text;\n",
        ),
        ("templates/password-reset.txt", "Reset it here\n"),
        ("templates/password_reset.hbs", "Reset it here\n"),
        ("app/views/passwords/edit.html.erb", plain),
        ("src/secrets/index.ts", "export const a = 1;\n"),
        ("src/api/credentials.ts", "export const a = 1;\n"),
        ("internal/secret.go", "package internal\n"),
        ("theme/color.token.json", "{\"a\": 1}\n"),
        ("config/apikey-limits.yaml", plain),
        ("docs/serviceaccount.adoc", plain),
        ("schema/credential.graphql", plain),
        ("proto/credentials.proto", plain),
        (".env.example", "PORT=\nAPI_KEY=\n"),
        (
            "shop/settings.py",
            "import os\nSECRET_KEY = os.environ[\"SECRET_KEY\"]\nDEBUG = False\n",
        ),
        (
            "shop/config.py",
            "SESSION_COOKIE_NAME = \"courier_session\"\n",
        ),
        ("shop/django.py", "AUTH_USER_MODEL = \"shop.Person\"\n"),
        ("shop/hash.py", "HASH_ALGORITHM=\"pbkdf2_sha256\"\n"),
        (
            "Makefile",
            "AUTH_IMAGE = acme/auth-service:1.2\nall:\n\ttrue\n",
        ),
        (
            "deploy/run.sh",
            "export AUTH_URL=http://auth:3000/login\nSESSION_DIR=/var/lib/courier\n",
        ),
        (
            "README.md",
            "Run it:\n\n    export API_KEY=your-api-key-here\n",
        ),
        (
            "docs/tokens.md",
            "A key looks like `sk-0000000000000000000000`.\n",
        ),
        (
            "locales/en/all.json",
            "{\"refresh_token\": \"Refresh the token\"}\n",
        ),
        (
            "src/theme.css",
            ".sk-loading-spinner-size-24 { color: red }\n",
        ),
        ("src/told.ts", "const HIDDEN = \"[redacted]\";\n"),
    ];
    let held = [
        (
            "config/production.yaml",
            "database:\n  user: shop\n  password: correct-horse-battery\n",
        ),
        (
            "src/main/resources/application.properties",
            "spring.datasource.password=correct-horse-battery\nserver.port=80\n",
        ),
        (
            "appsettings.json",
            "{\"ConnectionStrings\": {\"Shop\": \"Server=db;User=shop;Password=correct-horse-battery\"}}\n",
        ),
        (
            "config.toml",
            "api_key = \"correct-horse-battery\"\ncity = \"Natal\"\n",
        ),
        (
            "config/database.yml",
            "production:\n  password: correct-horse-battery\n",
        ),
        (
            "src/client.ts",
            "const apiKey = \"correct-horse-battery\";\n",
        ),
        (
            "k8s/shop.yaml",
            "kind: Secret\ndata:\n  DB_PASSWORD: correct-horse-battery\n",
        ),
        (
            "Dockerfile",
            "FROM scratch\nENV DB_PASSWORD=correct-horse-battery\n",
        ),
        (
            "tests/oauth.json",
            "{\"client_secret\": \"correct-horse-battery\"}\n",
        ),
        (
            "docker/auth.json",
            "{\"auth_token\": \"correct-horse-battery\"}\n",
        ),
    ];
    for (path, text) in whole.iter().chain(&held) {
        write(root, path, text);
    }
    write(
        root,
        "two.yaml",
        "password: natal-57\nurl: postgres://ana:natal@db/x\ncity: Natal\n",
    );
    let b = commit(root, "b");
    w.versions(&a, &b).await;
    for (path, text) in whole {
        let told = w.file(path).await.unwrap().to;
        assert_eq!(
            (told.text.as_deref(), told.hidden),
            (Some(text), 0),
            "{path}"
        );
    }
    for (path, text) in held {
        let told = w.file(path).await.unwrap().to;
        let want = text.replace("correct-horse-battery", "[redacted]");
        assert_eq!((told.text, told.hidden), (Some(want), 1), "{path}");
    }
    let told = w.file("two.yaml").await.unwrap();
    assert_eq!(
        (told.to.text.as_deref(), told.to.hidden),
        (
            Some("password: [redacted]\nurl: postgres://ana:[redacted]@db/x\ncity: Natal\n"),
            2
        )
    );
    assert_eq!((told.from.state, told.from.hidden), (FileState::Absent, 0));
    assert_eq!(told.unhidden, None);
}

/// The page of a version reads it by itself: no pipe is opened for that, and what may not be hidden is said.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_page_that_reads_what_changed_by_itself_opens_no_pipe() {
    use support::live::{as_agent, as_person, each_is_a_screen};
    let w = world().await;
    let (a, b) = two_versions(&w.repo.checkout);
    w.versions(&a, &b).await;
    each_is_a_screen(&w.h.fake);
    let pipe =
        support::pipe::Pipe::giving(&w.repo.checkout.join(".env"), "PAY_KEY=tide-lamp-9431\n");
    let read = || {
        let request = VersionChangesRequest {
            environment_id: ENV.into(),
            from: A.into(),
            to: B.into(),
            unasked: Some(true),
        };
        changes(&w.h.ctx, request)
    };
    let told = as_person(read()).await.unwrap();
    assert!(
        told.unhidden
            .is_some_and(|w| w.starts_with("`.env` wasn't opened, "))
    );
    assert_eq!(pipe.asked(), 0);
    // An agent's reading is one that was asked for, whatever it says.
    assert_eq!(as_agent("a-chat", read()).await.unwrap().unhidden, None);
    assert_eq!(pipe.asked(), 1);
}

/// What the `.env` hides in a file, a commit's message and a setting: its secrets, not its words.
/// And when it can't be read, the answers say so.
#[tokio::test]
async fn an_ordinary_value_of_the_env_file_hides_no_word() {
    let w = world().await;
    let root = &w.repo.checkout;
    let code = "export const ready = true;\nconst cache = connect(\"redis\", \"n4t4l-57\");\n";
    write(root, "src/orders.ts", code);
    let compose = |cache: &str, note: &str| {
        format!(
            "containers:\n  courier:\n    environment:\n      CACHE: {cache}\n      NOTE: {note}\n"
        )
    };
    write(root, "worker-compose.yaml", compose("redis", "one"));
    let a = commit(root, "a");
    write(root, "worker-compose.yaml", compose("memory", "n4t4l-57"));
    let b = commit(root, "use redis from github, true, n4t4l-57");
    w.versions(&a, &b).await;
    let env =
        "AUTH_ENABLED=true\nSESSION_DRIVER=redis\nAUTH_PROVIDER=github\nDB_PASSWORD=n4t4l-57\n";
    std::fs::write(root.join(".env"), env).unwrap();
    let told = w.file("src/orders.ts").await.unwrap();
    let want = code.replace("n4t4l-57", "[redacted]");
    assert_eq!((told.to.text, told.to.hidden), (Some(want), 1));
    let told = w.changes(A, B).await.unwrap();
    assert_eq!(
        told.commits[0].message,
        "use redis from github, true, [redacted]"
    );
    assert_eq!(told.unhidden, None);
    let settings = told.compose.unwrap().changes;
    let settings: Vec<_> = settings
        .iter()
        .map(|c| (c.before.as_deref(), c.after.as_deref(), c.hidden))
        .collect();
    assert_eq!(
        settings,
        [(Some("redis"), Some("memory"), false), (None, None, true)]
    );
    std::fs::remove_file(root.join(".env")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", root.join(".env")).unwrap();
    let why = "`.env` couldn't be read whole, so a value kept there may be shown here.";
    let told = w.file("src/orders.ts").await.unwrap();
    assert_eq!(told.unhidden.as_deref(), Some(why));
    let told = w.changes(A, B).await.unwrap();
    assert_eq!(told.unhidden.as_deref(), Some(why));
}

/// What somebody wrote in a commit: a secret in it is one, whether the project knows it or not, also where it is cut.
#[tokio::test]
async fn a_secret_in_a_commit_is_hidden_by_its_look() {
    let w = world().await;
    let root = &w.repo.checkout;
    let a = commit(root, "a");
    let token = "ghp_aB3xK9mQ2vL7aB3xK9mQ2vL7aB3xK9mQ2vL7";
    let long = format!("{}{token} and so on", "it was so. ".repeat(26));
    commit(
        root,
        &format!("rotate {token} and API_KEY=Zx81qmLeRcPa57Vb"),
    );
    commit(
        root,
        "Print labels, set the password field to 8 letters (#57)",
    );
    let b = commit(root, &long);
    w.versions(&a, &b).await;
    // Once as it goes on, once as it is undone.
    for (from, to) in [(A, B), (B, A)] {
        let told = w.changes(from, to).await.unwrap();
        let commits = if from == A {
            &told.commits
        } else {
            &told.undone
        };
        assert_eq!(commits.len(), 3);
        assert_eq!(
            commits[2].message,
            "rotate [redacted] and API_KEY=[redacted]"
        );
        assert_eq!(
            commits[1].message,
            "Print labels, set the password field to 8 letters (#57)"
        );
        assert!(
            !commits[0].message.contains("ghp"),
            "{}",
            commits[0].message
        );
    }
}

/// How many were hidden is told of what is answered: not of what is after it, nor of what the file says already.
#[tokio::test]
async fn what_is_hidden_is_counted_where_it_is_shown() {
    let w = world().await;
    let root = &w.repo.checkout;
    let secret = "const apiKey = \"Zx81qmLeRcPa57Vb\";\n";
    let own = "// api_key=[redacted] here\n";
    let fill = |to: usize| "// the van\n".repeat(to / 11);
    let key = "const k = `-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n-----END PRIVATE KEY-----`;\n";
    let files = [
        (
            "after.ts",
            format!("{secret}{}{}", fill(200 << 10), own.repeat(9)),
            1,
        ),
        (
            "own.ts",
            format!("{own}{secret}{own}{secret}{}", fill(100)),
            2,
        ),
        (
            "both.ts",
            format!("{own}{key}{own}{}{}", fill(200 << 10), secret.repeat(9)),
            1,
        ),
        ("none.ts", format!("{own}{own}{}{own}", fill(200 << 10)), 0),
    ];
    files
        .iter()
        .for_each(|(name, ..)| write(root, name, "one\n"));
    let a = commit(root, "a");
    files
        .iter()
        .for_each(|(name, text, _)| write(root, name, text));
    let b = commit(root, "b");
    w.versions(&a, &b).await;
    for (name, text, hidden) in &files {
        let told = w.file(name).await.unwrap().to;
        assert_eq!(
            told.hidden,
            *hidden,
            "{name}: {}",
            &told.text.unwrap()[..80]
        );
        assert_eq!(told.cut, text.len() > 200 << 10, "{name}");
    }
}

/// A file that is a secret by its name, one whose cut falls in a secret, one with a key far in it,
/// and a link.
#[tokio::test]
async fn a_secret_file_is_named_and_no_piece_of_a_secret_is_shown() {
    let w = world().await;
    let root = &w.repo.checkout;
    write(root, "README.md", "x\n");
    let a = commit(root, "a");
    let key = "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\n";
    let long = |text: &str| format!("{}\n{text}", "x y\n".repeat(20_000));
    let secret = [
        ("infra/terraform.tfstate.backup", "{}".to_string()),
        ("app.env.production", "CITY=Natal\n".into()),
        ("config/client_secret_57.json", "{}".into()),
        ("firebase-adminsdk-x1.json", "{}".into()),
        ("keys/server.key.old", "x".into()),
        ("deploy_rsa", "x".into()),
        ("db-password.txt", "natal".into()),
    ];
    write(root, "notes/shop.txt", long(key));
    write(root, "run.txt", "export SHOP_API_KEY=\"natal-57-natal\"\n");
    for (path, text) in &secret {
        write(root, path, text);
    }
    let shown = [
        ("rc.md", "//registry.test/:_authToken=${NPM_TOKEN}"),
        (
            "run.sh",
            "API_KEY=$(cat key)\nAPI_KEY=\nTOKEN=<yours here>\nCITY=Natal-57-natal\n",
        ),
        ("src/kinds.ts", "const kinds = ['ghp_', 'sk-', 'AKIA'];"),
        (
            "src/password.ts",
            "export const password = (v) => v.length > 8;",
        ),
        ("machine.md", "machine learning\nwith no password\n"),
        ("next-env.d.ts", "/// <reference types=\"next\" />"),
    ];
    for (path, text) in shown {
        write(root, path, text);
    }
    std::os::unix::fs::symlink("run.txt", root.join("notes.txt")).unwrap();
    std::os::unix::fs::symlink("notes", root.join("linked")).unwrap();
    write(root, ":(glob)*.md", "its own name\n");
    // A secret of the project where the text is cut, and one that is nearly whole at the end.
    let at = 200 << 10;
    for (name, before) in [
        ("cut-a.txt", at - 12),
        ("cut-b.txt", at - 1),
        ("cut-c.txt", at),
    ] {
        let rest = " and so on".repeat(3_000);
        write(
            root,
            name,
            format!("{}s3cr3t-of-mira-whole{rest}", "x".repeat(before)),
        );
    }
    write(
        root,
        "cut-d.txt",
        format!(
            "{}s3cr3t-of-mira-whole",
            "s3cr3t-of-mira-whole ".repeat(20_000)
        ),
    );
    let b = commit(root, "b");
    w.versions(&a, &b).await;
    w.h.ctx
        .known_secrets
        .lock()
        .unwrap()
        .push("s3cr3t-of-mira-whole".into());
    for (path, _) in &secret {
        let told = w.file(path).await.unwrap().to;
        assert_eq!(
            (told.state, &told.text),
            (FileState::Secret, &None),
            "{path}"
        );
    }
    for (path, text) in shown.into_iter().chain([(":(glob)*.md", "its own name\n")]) {
        let told = w.file(path).await.unwrap().to;
        assert_eq!(told.text.as_deref(), Some(text), "{path}");
    }
    for path in ["notes.txt", "linked"] {
        let told = w.file(path).await.unwrap().to;
        assert_eq!((told.state, told.text), (FileState::Link, None), "{path}");
    }
    // The key is after what is shown: whole or not at all.
    let told = w.file("notes/shop.txt").await.unwrap().to;
    assert!(told.text.is_some_and(|t| !t.contains("MIIE")));
    // What is behind a link isn't there.
    let told = w.file("linked/shop.txt").await.unwrap().to;
    assert_eq!(told.state, FileState::Absent);
    for name in ["cut-a.txt", "cut-b.txt", "cut-c.txt", "cut-d.txt"] {
        let told = w.file(name).await.unwrap().to;
        let text = told.text.unwrap();
        assert!(
            told.cut && text.len() <= at && text.len() > at / 3,
            "{name}"
        );
        let end = &text[text.len() - 30..];
        assert!(!text.contains("s3c"), "{name}: {end}");
        assert!(!end.contains("of-mira"), "{name}: {end}");
    }
}

/// A small compose file that stands for a huge one, or that can't be read: that is said, and it is
/// not a file with all its settings new, nor the same as before.
#[tokio::test]
async fn a_compose_file_that_grows_or_is_broken_is_told_unread() {
    // What the second version has in place of the first's compose file.
    let changed = async |make: &dyn Fn(&Path)| {
        let w = world().await;
        let root = &w.repo.checkout;
        write(root, "worker-compose.yaml", COMPOSE);
        let a = commit(root, "a");
        std::fs::remove_file(root.join("worker-compose.yaml")).unwrap();
        make(root);
        let b = commit(root, "b");
        w.versions(&a, &b).await;
        w.changes(A, B).await.unwrap()
    };
    let text = async |text: &str| changed(&|root| write(root, "worker-compose.yaml", text)).await;
    let names = |n: usize| vec!["*a"; n].join(",");
    let deep: String = (1..12)
        .map(|n| {
            format!(
                "a{n}: &a{n} [{}]\n",
                vec![format!("*a{}", n - 1); 10].join(",")
            )
        })
        .collect();
    for (what, file, why) in [
        (
            "a long text named again",
            format!(
                "x: &a \"{}\"\ny: [{}]\n",
                "A".repeat(400_000),
                names(20_000)
            ),
            "too large",
        ),
        ("lists of lists", format!("a0: &a0 x\n{deep}"), "too large"),
        (
            "a list in a list, and so on",
            format!("a: {}{}\n", "[".repeat(9_000), "]".repeat(9_000)),
            "one inside the other",
        ),
        (
            "more of them",
            format!("a: {}{}\n", "[".repeat(60_000), "]".repeat(60_000)),
            "too many lists",
        ),
        (
            "a long name over many settings",
            format!(
                "? {}\n: k: 1\n{}",
                "K".repeat(200_000),
                (0..9_000)
                    .map(|n| format!("  k{n}: 1\n"))
                    .collect::<String>()
            ),
            "too large",
        ),
        ("too long", "# x\n".repeat(200_000), "too large"),
        ("broken", "containers: [".into(), "can read"),
        ("no text", "containers: \u{1}".into(), "can read"),
    ] {
        let started = std::time::Instant::now();
        let told = text(&file).await;
        assert!(started.elapsed().as_secs() < 60, "{what}");
        let compose = told.compose.as_ref().unwrap_or_else(|| panic!("{what}"));
        // Nothing that is listed was left out: the file is told by itself.
        assert!(compose.changes.is_empty() && !told.cut, "{what}");
        let said = compose.unread.as_deref().unwrap();
        assert!(
            said.starts_with("worker-compose.yaml ") && said.contains(why),
            "{what}: {said}"
        );
    }
    // Settings that say little and take long to look through: they are told, and none of what they say is.
    let nested = |deep: usize| "${CITY:-".repeat(deep) + "Natal" + &"}".repeat(deep);
    let city = |n: usize, text: &str| format!("      CITY{n}: \"{text}\"\n");
    let settings = |all: String| format!("containers:\n  courier:\n    environment:\n{all}");
    for (what, file, count) in [
        ("forty in each other", settings(city(0, &nested(40))), 1),
        ("a long chain", settings(city(0, &nested(40_000))), 1),
        (
            "many chains",
            settings((0..150).map(|n| city(n, &nested(90))).collect()),
            150,
        ),
    ] {
        let started = std::time::Instant::now();
        let told = text(&file).await;
        assert!(started.elapsed().as_secs() < 60, "{what}");
        let mut changes = told.compose.unwrap().changes;
        changes.retain(|c| c.key.contains(".CITY"));
        assert_eq!((changes.len(), told.cut), (count, false), "{what}");
        assert!(
            changes.iter().all(|c| c.hidden && c.after.is_none()),
            "{what}"
        );
    }
    // More of them than an answer has.
    let told = text(&settings((0..300).map(|n| city(n, "Natal")).collect())).await;
    let changes = told.compose.unwrap().changes;
    assert_eq!((changes.len(), told.cut), (200, true));
    // A link in its place, and none at all: the first can't be told, the second has no settings.
    let link = |root: &Path| {
        std::os::unix::fs::symlink("other.yaml", root.join("worker-compose.yaml")).unwrap()
    };
    let told = changed(&link).await.compose.unwrap();
    assert!(told.unread.unwrap().contains("a link"));
    let none = |root: &Path| write(root, "README.md", "none");
    let told = changed(&none).await.compose.unwrap();
    assert!(told.unread.is_none() && told.changes.iter().all(|c| c.after.is_none()));
    // One with nothing in it yet is a file without settings, as before the first.
    for empty in ["", "# nothing yet\n"] {
        let told = text(empty).await.compose.unwrap();
        assert!(told.unread.is_none() && told.changes.iter().all(|c| c.after.is_none()));
    }
    // Anchors are ordinary in a small one.
    let small = "x: &a {scale: 2}\ncontainers:\n  courier: *a\n  shop: *a\n";
    let told = text(small).await.compose.unwrap();
    let shop = |c: &&ComposeChange| c.key == "containers.shop.scale";
    assert_eq!(told.changes.iter().filter(shop).count(), 1);
}

/// The author of a commit writes its name, and nothing else of it.
#[tokio::test]
async fn a_name_with_separators_in_it_moves_nothing() {
    let w = world().await;
    let root = &w.repo.checkout;
    write(root, "a.txt", "a");
    let a = commit(root, "a");
    write(root, "a.txt", "b");
    git(root, &["add", "-A"]);
    let name = "Ana\u{1f}1999-01-01T00:00:00Z\u{1f}Nothing changed";
    let author = format!("--author={name} <ana@acme.test>");
    git(root, &["commit", "-q", "-m", "Pack by weight", &author]);
    let b = git(root, &["rev-parse", "HEAD"]).trim().to_string();
    w.versions(&a, &b).await;
    let told = &w.changes(A, B).await.unwrap().commits[0];
    assert_eq!(told.message, "Pack by weight");
    assert_eq!(told.author.as_deref(), Some(name));
    assert!(!told.at.as_deref().unwrap().starts_with("1999"));
    // One of ninety thousand letters is cut, and a secret in it is hidden.
    w.h.ctx
        .known_secrets
        .lock()
        .unwrap()
        .push("n4t4l-57".into());
    let author = format!(
        "--author=Ana n4t4l-57 ghp_0123456789abcdefghij {} <ana@acme.test>",
        "a".repeat(90_000)
    );
    git(
        root,
        &["commit", "-q", "--allow-empty", "-m", "Pack", &author],
    );
    let c = git(root, &["rev-parse", "HEAD"]).trim().to_string();
    w.deployment(C, 58, json!({"sha": c, "branch": "main", "message": "z"}))
        .await;
    let told = w.changes(A, C).await.unwrap();
    let author = told.commits[0].author.clone().unwrap();
    assert!(
        author.starts_with("Ana [redacted] [redacted] a"),
        "{author}"
    );
    assert!(author.chars().count() <= 103, "{}", author.len());
}
