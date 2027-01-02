//! Which branch a chat works on, and the pull requests of it that are linked.

use std::time::{Duration, Instant};

use super::*;
use crate::chat_git::{ChatGit, GIT_KEY, renew};
use crate::clients::session::OPEN_PAGES;
use crate::linked_items::branch::{AFTER_TURN, find, taken, told};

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
        (
            BRANCH,
            printed(&format!("{branch}\n{COMMIT}\n\npush\t\ntracks\t\n")),
        ),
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
    let remotes = "origin\tgithub.com:acme/shop.git\t\n";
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

/// The requests and answers that a worker's own tests can run too.
#[tokio::test]
async fn a_worker_is_asked_and_answers_as_the_shared_cases_say() {
    let file: Value =
        serde_json::from_str(include_str!("../../../tests/golden/linked-items-find.json")).unwrap();
    let head = file["head"].as_str().unwrap();
    let at_head = |branch: &str| {
        let of_branch = format!("{branch}\n{head}\n\npush\t\ntracks\t\n");
        [(BRANCH, printed(&of_branch))]
    };
    for case in file["asked"].as_array().unwrap() {
        let name = &case["name"];
        let branch = case["branch"].as_str().unwrap();
        let fixture = chat(Vec::new()).await;
        fixture.says(on(branch));
        let remote = case["remote"].as_str();
        let remotes = remote.map_or(String::new(), |at| format!("origin\t{at}\t\n"));
        fixture.says([(REMOTES, printed(&remotes))]);
        fixture.turn_ends("s").await;
        let asked = fixture.calls_of(GITHUB);
        assert_eq!(
            asked.first().unwrap_or(&Value::Null),
            &case["request"],
            "{name}"
        );
    }
    let branch = file["asked"][0]["branch"].as_str().unwrap();
    for case in file["cases"].as_array().unwrap() {
        let name = &case["name"];
        let fixture = chat(Vec::new()).await;
        fixture.says(at_head(branch));
        let answer = case.get("response").cloned();
        fixture.says([(GITHUB, answer.map_or(Reply::Fails, Reply::Answer))]);
        fixture.turn_ends("s").await;
        let request = &file["asked"][0]["request"];
        assert_eq!(&fixture.calls_of(GITHUB)[0], request, "{name}");
        let linked: Vec<Value> = fixture.items().iter().map(|item| json!(item)).collect();
        let mut faults = Vec::new();
        taken(
            case.get("response").unwrap_or(&json!({ "items": [] })),
            "github",
            head,
            &mut faults,
        );
        let log = case["log"].as_array().cloned().unwrap_or_default();
        let said = log.iter().map(|part| part.as_str().unwrap());
        assert_eq!(faults.len(), log.len(), "{name}: {faults:?}");
        for (fault, part) in faults.iter().zip(said) {
            assert!(fault.contains(part), "{name}: {fault}");
        }
        let wanted = case["linked"].as_array().unwrap();
        assert_eq!(linked.len(), wanted.len(), "{name}: {linked:?}");
        for (item, wanted) in linked.iter().zip(wanted) {
            for (field, wanted) in wanted.as_object().unwrap() {
                let is = item.get(field).unwrap_or(&Value::Null);
                assert_eq!(is, wanted, "{name}: {field}");
            }
        }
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
    let first = &json!(fixture.items())[0];
    assert_eq!(first["title"], "Pull request 1");
    assert_eq!(first["checks"]["failed"], 1);
    assert_eq!(first["stack"]["size"], 2);
    // How it stands is in the record alone.
    let metadata = fixture.metadata("s").to_string();
    assert!(!metadata.contains("Pull request 1"), "{metadata}");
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
    // What can print an address goes through what takes a sign-in off.
    for function in [BRANCH, REMOTES] {
        let calls = fixture.calls_of(function);
        assert!(!calls.is_empty());
        let through = |call: &Value| call["args"][2] == "iii-without-sign-in";
        assert!(calls.iter().all(through), "{calls:?}");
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

/// The other chat is found on whatever page it is, and with too many of them
/// nobody can tell.
#[tokio::test]
async fn every_open_chat_is_looked_at_for_the_checkout() {
    // `other` is the last of them.
    let among = |chats: usize, other: Value| async move {
        let fixture = chat(vec![found(1, "open", COMMIT)]).await;
        fixture.has_another(other);
        let mut sessions = fixture.sessions.lock().unwrap().clone();
        let before = chats - sessions.len();
        for at in 0..before {
            let id = format!("a{at:03}");
            let one =
                json!({ "session_id": id, "message_count": 2, "metadata": at_work_elsewhere() });
            sessions.insert(id, one);
        }
        let last = sessions.remove("other").unwrap();
        sessions.insert("z".into(), last);
        *fixture.sessions.lock().unwrap() = sessions;
        fixture.readers.lock().unwrap().page = 1;
        fixture.turn_ends("s").await;
        !fixture.linked().is_empty()
    };
    assert!(!among(OPEN_PAGES, at("/work/shop")).await);
    assert!(among(OPEN_PAGES, at_work_elsewhere()).await);
    assert!(!among(OPEN_PAGES + 1, at_work_elsewhere()).await);
}

fn at_work_elsewhere() -> Value {
    at("/work/other")
}

#[tokio::test]
async fn an_answer_that_is_not_as_agreed_is_told_once_an_hour() {
    let fixture = chat(Vec::new()).await;
    let readings = &fixture.deps.linked_readings;
    let key = told("s", "github");
    let later = |minutes: u64| Instant::now() + Duration::from_secs(60 * minutes);
    fixture.turn_ends("s").await;
    assert!(!readings.tells(&key, later(0)), "nothing was wrong");
    fixture.says([(GITHUB, Reply::Answer(json!({})))]);
    // Another commit is asked for by itself, and the hour is the chat's.
    for commit in ["0ddba11", "5ca1ab1e"] {
        let listed = format!("fix/till\n{commit}\n\npush\t\ntracks\t\n");
        fixture.says([(BRANCH, printed(&listed))]);
        fixture.turn_ends("s").await;
        assert!(!readings.tells(&key, later(1)), "this one did");
    }
    assert_eq!(fixture.calls_of(GITHUB).len(), 3);
    assert!(readings.tells(&key, later(61)), "an hour later");
}

#[test]
fn what_is_wrong_in_an_answer_is_told_without_what_it_was() {
    let secret = "https://mira:token@host/a/b";
    let with = |field: &str| {
        let mut item = found(1, "open", COMMIT);
        item[field] = json!(secret);
        item
    };
    let answers = [
        json!({ "items": secret }),
        json!({ "items": [secret, with("url"), with("state"), with("checks"), with("stack")] }),
    ];
    let mut faults = Vec::new();
    for answer in &answers {
        taken(answer, "github", COMMIT, &mut faults);
    }
    assert_eq!(faults.len(), 6, "{faults:?}");
    assert!(
        !faults.iter().any(|fault| fault.contains("token")),
        "{faults:?}"
    );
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
    fixture.readers.lock().unwrap().meanwhile =
        Some(Box::new(|sessions: &mut Sessions, _: &mut Sessions| {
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

#[tokio::test]
async fn an_older_session_worker_gets_no_branch_and_no_link() {
    let fixture = chat(vec![found(1, "open", COMMIT)]).await;
    let before = fixture.metadata("s");
    fixture.readers.lock().unwrap().old_sessions = true;
    let error = renew(&fixture.deps, "s").await.unwrap_err();
    assert!(
        error.to_string().contains("session-manager 1.3.0"),
        "{error}"
    );
    find(&fixture.deps, "s", Instant::now(), AFTER_TURN).await;
    assert_eq!(fixture.metadata("s"), before);
    // Once the engine's list says so, git isn't asked either.
    refreshing::list(&fixture, [HEAD].into_iter()).await;
    let asked = |fixture: &Fixture| fixture.readers.lock().unwrap().calls.len();
    let calls = asked(&fixture);
    renew(&fixture.deps, "s").await.unwrap();
    assert_eq!(asked(&fixture), calls);
}
