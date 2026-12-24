//! Which branch a chat works on, and the pull requests of it that are linked.

use std::time::Instant;

use super::*;
use crate::chat_git::{ChatGit, GIT_KEY, renew};
use crate::linked_items::branch::{AFTER_TURN, find};

const HEAD: &str = "shell::exec symbolic-ref";
const BRANCH: &str = "shell::exec for-each-ref";
const ROOT: &str = "shell::exec rev-parse";
const REMOTES: &str = "shell::exec remote";
const GITHUB: &str = "github::linked-items::find";
const GITLAB: &str = "gitlab::linked-items::find";
const COMMIT: &str = "c0ffee";

fn printed(stdout: &str) -> Reply {
    Reply::Answer(json!({ "exit_code": 0, "stdout": stdout, "stdout_truncated": false }))
}

/// The branch in the folder, at [`COMMIT`].
fn on(branch: &str) -> [(&'static str, Reply); 2] {
    [
        (HEAD, printed(&format!("refs/heads/{branch}\n"))),
        (BRANCH, printed(&format!("{branch}\t{COMMIT}\t\t\t\n"))),
    ]
}

fn found(n: u64, category: &str, head: &str) -> Value {
    json!({ "url": format!("https://github.com/acme/shop/pull/{n}"),
            "title": format!("Pull request {n}"), "state": { "category": category },
            "head": head })
}

fn at(folder: &str) -> Value {
    json!({ "fs_scope": { "root": folder } })
}

/// The chat `s` with a sub-agent `child`, both in a folder on `fix/till`.
async fn chat(answer: Vec<Value>) -> Fixture {
    let mut child = at("/work/shop");
    child["parent_session_id"] = json!("s");
    let fixture = fixture(&[("s", at("/work/shop")), ("child", child)]).await;
    let remotes = "origin\tgit@github.com:acme/shop.git (push)\n";
    let mut replies = vec![
        (ROOT, printed("/work/shop\n")),
        (REMOTES, printed(remotes)),
        (GITHUB, Reply::Answer(json!({ "items": answer }))),
        // Its service is another, and its answer none.
        (GITLAB, Reply::Fails),
    ];
    replies.extend(on("fix/till"));
    refreshing::register(&fixture, replies).await;
    fixture
}

impl Fixture {
    async fn turn_ends(&self, session: &str) {
        renew(&self.deps, session).await.unwrap();
        find(&self.deps, session, Instant::now(), AFTER_TURN).await;
    }

    fn git(&self, session: &str) -> Option<ChatGit> {
        ChatGit::of(self.metadata(session).as_object().unwrap())
    }

    fn linked(&self) -> Vec<(String, LinkSource)> {
        let metadata = self.metadata("s");
        let items = Links::read(metadata.as_object().unwrap()).items;
        let named = items.into_iter().map(|item| (item.key, item.source));
        named.collect()
    }

    fn says<const N: usize>(&self, replies: [(&str, Reply); N]) {
        let mut readers = self.readers.lock().unwrap();
        for (function, reply) in replies {
            readers.replies.insert(function.into(), reply);
        }
    }

    /// Another chat somebody has written in.
    fn has_another(&self, metadata: Value) {
        let other = json!({ "session_id": "other", "message_count": 2, "metadata": metadata });
        self.sessions.lock().unwrap().insert("other".into(), other);
    }

    fn calls_of(&self, function: &str) -> Vec<Value> {
        let readers = self.readers.lock().unwrap();
        let calls = readers.calls.iter().filter(|(id, _)| id == function);
        calls.map(|(_, request)| request.clone()).collect()
    }
}

#[tokio::test]
async fn the_pull_requests_of_the_branch_are_linked_to_the_chat() {
    let mut open = found(1, "open", "C0FFEE");
    open["checks"] = json!({ "total": 2, "passed": 1, "failed": 1, "running": 0 });
    open["stack"] = json!({ "id": "acme/shop#1", "size": 2, "position": 1 });
    let mut issue = found(9, "open", COMMIT);
    issue["url"] = json!("https://github.com/acme/shop/issues/9");
    let mut elsewhere = found(9, "open", COMMIT);
    elsewhere["url"] = json!("https://gitlab.com/acme/shop/-/merge_requests/9");
    let mut unsaid = found(4, "open", COMMIT);
    unsaid.as_object_mut().unwrap().remove("head");
    let fixture = chat(vec![
        open,
        found(2, "draft", COMMIT),
        // It may have ended before this chat.
        found(5, "merged", COMMIT),
        // The name was used before, or it is somebody else's; and nobody says.
        found(3, "open", "0ddba11"),
        unsaid,
        issue,
        elsewhere,
        json!("no item"),
    ])
    .await;
    fixture.turn_ends("s").await;
    let git = fixture.git("s").unwrap();
    assert_eq!(
        json!(git),
        json!({ "folder": "/work/shop", "root": "/work/shop", "branch": "fix/till",
                "head": COMMIT, "host": "github.com", "scope": "acme/shop" })
    );
    let request = json!({ "host": "github.com", "scope": "acme/shop", "branch": "fix/till" });
    assert_eq!(fixture.calls_of(GITHUB), [request]);
    let branch = |key: &str| (key.to_string(), LinkSource::Branch);
    assert_eq!(fixture.linked(), [branch("1"), branch("2")]);
    let first = &fixture.metadata("s")[LINKED_ITEMS_KEY][0];
    assert_eq!(first["title"], "Pull request 1");
    assert_eq!(first["checks"]["failed"], 1);
    assert_eq!(first["stack"]["size"], 2);
    // Both writes are quiet, and the next turn's end has nothing to write and
    // asks nobody again so soon.
    let patches = fixture.patches.lock().unwrap().clone();
    assert!(patches.iter().all(|patch| patch["touch"] == false));
    assert_eq!(patches.len(), 2);
    fixture.turn_ends("s").await;
    assert_eq!(fixture.patches.lock().unwrap().len(), 2);
    assert_eq!(fixture.calls_of(GITHUB).len(), 1);
    // Git is only asked for names, in the chat's folder.
    for call in fixture
        .calls_of(HEAD)
        .iter()
        .chain(&fixture.calls_of(BRANCH))
    {
        assert_eq!(call["cwd"], "/work/shop");
        assert_eq!(call["fs_scope"]["root"], "/work/shop");
        assert!(!call.to_string().contains("--points-at"), "{call}");
    }
}

#[tokio::test]
async fn one_that_was_unlinked_or_linked_by_somebody_stays_so() {
    let fixture = chat(vec![found(1, "open", COMMIT), found(2, "open", COMMIT)]).await;
    fixture.link("s", &[PR], LinkSource::Manual).await;
    let request = UnlinkRequest {
        session_id: "s".into(),
        items: vec!["https://github.com/acme/shop/pull/2".into()],
    };
    unlink(&fixture.deps, request).await.unwrap();
    fixture.turn_ends("s").await;
    assert_eq!(fixture.linked(), [("1".to_string(), LinkSource::Manual)]);
}

/// Whose work a branch is can't be told in a checkout that chats share.
#[tokio::test]
async fn nothing_is_linked_where_another_chat_works_too() {
    let read = |folder: &str, root: &str| {
        let mut metadata = at(folder);
        metadata[GIT_KEY] = json!({ "folder": folder, "root": root, "branch": "fix/till",
                                    "head": COMMIT });
        metadata
    };
    let with = |mut metadata: Value, key: &str| {
        metadata[key] = json!("x");
        metadata
    };
    for (other, linked) in [
        (at("/work/shop"), false),
        (at("/work/shop/"), false),
        (at("/work/shop/till"), false),
        (read("/work/shop/till", "/work/shop"), false),
        // A worktree below it, folders beside and above it, and one put away.
        (read("/work/shop/trees/sign", "/work/shop/trees/sign"), true),
        (at("/work/shop-2"), true),
        (at("/work"), true),
        (with(at("/work/shop"), "archived_at"), true),
        // The chat's own side chat and sub-agent.
        (with(at("/work/shop"), "side_chat_of"), true),
        (with(at("/work/shop"), "parent_session_id"), true),
        (json!({}), true),
    ] {
        let fixture = chat(vec![found(1, "open", COMMIT)]).await;
        fixture.has_another(other.clone());
        fixture.turn_ends("s").await;
        assert_eq!(!fixture.linked().is_empty(), linked, "{other}");
    }
}

#[tokio::test]
async fn a_sub_agent_has_its_own_branch_and_its_root_the_link() {
    let fixture = chat(vec![found(1, "open", COMMIT)]).await;
    fixture.says(on("fix/sign"));
    fixture.turn_ends("child").await;
    assert_eq!(fixture.git("child").unwrap().branch, "fix/sign");
    assert_eq!(fixture.git("s"), None);
    assert_eq!(fixture.linked(), [("1".to_string(), LinkSource::Branch)]);
    // The root is on another one, which is asked for by itself.
    fixture.says(on("fix/till"));
    fixture.turn_ends("s").await;
    assert_eq!(fixture.calls_of(GITHUB).len(), 2);
}

#[tokio::test]
async fn the_branch_is_kept_until_git_says_another_or_none() {
    let fixture = chat(Vec::new()).await;
    renew(&fixture.deps, "s").await.unwrap();
    let first = fixture.git("s");
    assert!(first.is_some());
    // Nobody can say.
    let late = json!({ "exit_code": null, "stdout": "", "timed_out": true });
    let refused = |code: u8, said: &str| {
        Reply::Answer(json!({ "exit_code": code, "stdout": "", "stderr": said }))
    };
    let not_ours = "fatal: detected dubious ownership in repository at '/work/shop'";
    for (function, unknown) in [
        (HEAD, Reply::Fails),
        (HEAD, refused(128, not_ours)),
        (ROOT, refused(128, not_ours)),
        (BRANCH, Reply::Answer(late)),
        (REMOTES, Reply::Fails),
    ] {
        fixture.says(on("fix/sign"));
        fixture.says([(function, unknown)]);
        renew(&fixture.deps, "s").await.unwrap();
        assert_eq!(fixture.git("s"), first, "{function}");
        fixture.says([(ROOT, printed("/work/shop\n"))]);
    }
    // The chat moved to another folder while git was asked.
    fixture.says(on("fix/sign"));
    fixture.says([(REMOTES, printed(""))]);
    fixture.readers.lock().unwrap().meanwhile = Some(Box::new(|sessions: &mut Sessions| {
        sessions.get_mut("s").unwrap()["metadata"]["fs_scope"]["root"] = json!("/work/sign");
    }));
    let written = |fixture: &Fixture| fixture.patches.lock().unwrap().len();
    let before = written(&fixture);
    renew(&fixture.deps, "s").await.unwrap();
    assert_eq!(written(&fixture), before);
    renew(&fixture.deps, "s").await.unwrap();
    let second = fixture.git("s").unwrap();
    assert_eq!((second.branch.as_str(), second.host), ("fix/sign", None));
    // No branch is checked out, or it is no repository.
    for (code, said) in [(1, ""), (128, "fatal: not a git repository: .git")] {
        fixture.says(on("fix/sign"));
        renew(&fixture.deps, "s").await.unwrap();
        assert!(fixture.git("s").is_some());
        fixture.says([(HEAD, refused(code, said))]);
        renew(&fixture.deps, "s").await.unwrap();
        assert!(fixture.metadata("s").get(GIT_KEY).is_none());
    }
    let before = written(&fixture);
    renew(&fixture.deps, "s").await.unwrap();
    assert_eq!(written(&fixture), before);
}

#[tokio::test]
async fn a_chat_without_a_folder_asks_nobody_and_has_no_branch() {
    let fixture = chat(vec![found(1, "open", COMMIT)]).await;
    let set = |metadata: Value| {
        fixture.sessions.lock().unwrap().get_mut("s").unwrap()["metadata"] = metadata;
    };
    set(
        json!({ "git": { "folder": "/work/shop", "root": "/work/shop", "branch": "fix/till",
                         "head": COMMIT } }),
    );
    fixture.turn_ends("s").await;
    assert!(fixture.readers.lock().unwrap().calls.is_empty());
    assert_eq!(fixture.metadata("s"), json!({}));
}
