use serde_json::json;

use super::*;
use crate::functions::send::{MessageInput, normalize_message};

fn message(text: &str) -> AgentMessage {
    normalize_message(MessageInput::Text(text.into())).unwrap()
}

fn config(root: &Path) -> WorkerConfig {
    WorkerConfig {
        default_filesystem_root: Some(root.to_string_lossy().into_owned()),
        ..Default::default()
    }
}

fn wants(metadata: Value) -> bool {
    wants_one(metadata.as_object().unwrap())
}

/// The folder a first message gets.
async fn made(cfg: &WorkerConfig, session_id: Option<&str>, text: &str) -> Option<String> {
    find_or_make(cfg, session_id, Some(name_start(&message(text)))).await
}

#[test]
fn only_a_chat_under_no_project_wants_one() {
    assert!(wants(json!({ "project_id": "none" })));
    assert!(!wants(json!({})), "a schedule's or a workflow's chat");
    assert!(!wants(json!({ "project_id": "prj_a" })));
    for key in ["parent_session_id", "side_chat_of", "side_chat_question"] {
        assert!(!wants(json!({ "project_id": "none", key: "s_1" })), "{key}");
    }
}

#[test]
fn a_folder_made_here_is_known_by_its_name() {
    for own in [
        "/srv/chats/scratch/2026-12-27-regex-for-logs-0a1b2c3d",
        "/elsewhere/scratch/2026-12-27-0a1b2c3d",
    ] {
        assert!(is_own(&WorkerConfig::default(), own), "{own}");
    }
    for other in [
        "",
        "/",
        "/srv/chats",
        "/srv/chats/scratch",
        "/srv/chats/scratch/regex",
        "/srv/chats/scratch/2026-12-27-regex",
        "/srv/chats/scratch/regex-0a1b2c3d",
        "/srv/chats/scratch/2026-12-27-regex-0a1b2c3d/deeper",
        "/srv/chats/2026-12-27-regex-0a1b2c3d",
    ] {
        assert!(!is_own(&WorkerConfig::default(), other), "{other}");
    }
}

#[test]
fn a_chats_own_folder_says_what_it_shares() {
    let default = "/srv/scratch/2026-12-27-old-0a1b2c3d";
    let cfg = config(Path::new(default));
    let own = format!("{default}/scratch/2026-12-27-regex-1a2b3c4d");
    let full = json!({ "root": own, "own": true, "shared_root": default });
    let of = |metadata: Value, root: &str| scope(&cfg, metadata.as_object(), root);
    let none = json!({ "project_id": "none" });
    assert_eq!(of(none.clone(), &own), Some(full.clone()));
    assert_eq!(of(none.clone(), default), None, "the default, by any name");
    assert_eq!(of(none, "/srv/repo"), None);
    assert_eq!(of(json!({}), &own), None, "no chat for such a folder");
    assert_eq!(scope(&cfg, None, &own), None);

    // What the metadata says holds, also after the chat went into a project.
    let moved = json!({ "project_id": "prj_a", "fs_scope": full });
    assert_eq!(of(moved.clone(), &own), Some(full.clone()));
    assert_eq!(of(moved, "/srv/repo"), None, "of that folder only");

    // A client created the chat with the folder alone.
    let sent =
        json!({ "project_id": "none", "fs_scope": { "root": own, "boundary": "workspace" } });
    let marked = mark_metadata(&cfg, Some(sent)).unwrap();
    assert_eq!(marked["fs_scope"]["shared_root"], default);
    assert_eq!(marked["fs_scope"]["own"], true);
    assert_eq!(marked["fs_scope"]["boundary"], "workspace");
    let other = Some(json!({ "project_id": "none", "fs_scope": { "root": "/srv/repo" } }));
    assert_eq!(mark_metadata(&cfg, other.clone()), other);
    assert_eq!(mark_metadata(&cfg, None), None);
}

/// A disk that fails for one message settles it for the next: both have the
/// folder that is there, or both go without.
#[tokio::test]
async fn an_error_settles_it_for_every_message_of_the_chat() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    // Ids of their own: what is agreed is kept by id, for all tests at once.
    let broken = config(&root.join("missing"));

    let next = Wait::of(&short_id("s_fails"));
    assert_eq!(made(&broken, Some("s_fails"), "hi").await, None);
    assert!(make(&root, "day", &short_id("s_fails"), &next).is_err());
    assert!(!root.join(FOLDER).exists());

    let next = Wait::of(&short_id("s_has_one"));
    let folder = make(&root, "day", &short_id("s_has_one"), &next)
        .unwrap()
        .unwrap();
    let found = made(&broken, Some("s_has_one"), "hi").await;
    assert_eq!(found.as_deref(), folder.to_str());
}

/// Finding a folder follows the rules of making one.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_is_not_found_where_none_may_be_made() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let cfg = config(&root);
    let own = made(&cfg, Some("s_1"), "hi").await;
    assert!(own.is_some());
    assert_eq!(find_or_make(&cfg, Some("s_1"), None).await, own);

    // Through somebody's link.
    let linked = root.join("linked");
    std::fs::create_dir(&linked).unwrap();
    std::os::unix::fs::symlink(root.join(FOLDER), linked.join(FOLDER)).unwrap();
    let found = find_or_make(&config(&linked), Some("s_1"), None).await;
    assert_eq!(found, None);

    // In what became a repository; one in the folder itself is the chat's.
    std::fs::create_dir(Path::new(own.as_ref().unwrap()).join(".git")).unwrap();
    assert_eq!(find_or_make(&cfg, Some("s_1"), None).await, own);
    std::fs::create_dir(root.join(".git")).unwrap();
    assert_eq!(find_or_make(&cfg, Some("s_1"), None).await, None);
}

/// One message gives up while the next still waits: both go without.
#[test]
fn messages_of_one_chat_agree() {
    let first = Wait::of("agree");
    let second = Wait::of("agree");
    assert_eq!(first.give_up(), None);
    drop(first);
    let root = tempfile::tempdir().unwrap();
    assert!(make(root.path(), "day", "agree", &second).is_err());
    assert_eq!(second.give_up(), None);
    drop(second);
    // Nobody waits any more. What one of them has, the other gets, even when
    // the disk hangs from then on: made, or found.
    for _ in 0..2 {
        let (one, other) = (Wait::of("agree"), Wait::of("agree"));
        let folder = make(root.path(), "day", "agree", &one).unwrap();
        assert!(folder.is_some());
        assert_eq!(other.give_up(), folder);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn through_a_link_the_folder_has_its_real_name() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let cfg = config(&link);
    let own = made(&cfg, Some("s_1"), "hi").await.unwrap();
    assert_eq!(Path::new(&own).parent().unwrap(), real.join(FOLDER));
    assert!(is_own(&cfg, &own));
    assert_eq!(find_or_make(&cfg, Some("s_1"), None).await, Some(own));

    // `scratch` itself is somebody's link.
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(&real, other.join(FOLDER)).unwrap();
    assert_eq!(made(&config(&other), Some("s_1"), "hi").await, None);
}

/// A chat that started in the default folder is not to find one of its own
/// with its second message.
#[test]
fn a_folder_nobody_waits_for_is_not_left_there() {
    let root = tempfile::tempdir().unwrap();
    let late = Wait::default();
    assert_eq!(late.give_up(), None);
    assert!(make(root.path(), "day", "id", &late).is_err());
    assert!(!root.path().join(FOLDER).exists());

    // Given up while it was being made.
    let folder = root.path().join("made");
    std::fs::create_dir(&folder).unwrap();
    assert!(late.made(folder.clone()).is_err());
    assert!(!folder.exists());

    let in_time = Wait::default();
    assert!(make(root.path(), "day", "id", &in_time).unwrap().is_some());
    assert!(
        in_time.give_up().is_some(),
        "it is there, so the chat takes it"
    );
}

#[tokio::test]
async fn each_chat_gets_its_own_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let cfg = config(&root);
    assert_eq!(find_or_make(&cfg, Some("s_1"), None).await, None);
    assert!(!root.join(FOLDER).exists(), "looking makes nothing");

    let first = made(&cfg, Some("s_1"), "Regex for log lines")
        .await
        .unwrap();
    let path = Path::new(&first);
    assert!(path.is_dir());
    assert_eq!(path.parent().unwrap(), root.join(FOLDER));
    assert!(first.contains("-regex-for-log-lines-"), "{first}");

    // Sent once more, in other words, and with the switch off by now.
    let again = made(&cfg, Some("s_1"), "Something else").await;
    assert_eq!(again.as_deref(), Some(first.as_str()));
    let off = WorkerConfig {
        scratch_folders: false,
        ..config(&root)
    };
    for start in [None, Some("later".to_string())] {
        let found = find_or_make(&off, Some("s_1"), start).await;
        assert_eq!(found.as_deref(), Some(first.as_str()));
    }

    let other = made(&cfg, Some("s_2"), "Regex for log lines").await;
    assert_ne!(other.as_deref(), Some(first.as_str()));
    let unnamed = made(&cfg, None, "hi").await.unwrap();
    assert_ne!(Some(unnamed), made(&cfg, None, "hi").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_first_messages_at_once_get_the_same_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let cfg = config(&root);
    let (one, two) = tokio::join!(
        made(&cfg, Some("s_1"), "one"),
        made(&cfg, Some("s_1"), "two")
    );
    assert!(one.is_some());
    assert_eq!(one, two);
}

#[tokio::test]
async fn no_folder_where_none_belongs() {
    let root = tempfile::tempdir().unwrap();
    // Not set, off, switched off, or not there.
    assert_eq!(made(&WorkerConfig::default(), None, "hi").await, None);
    assert_eq!(made(&config(Path::new("off")), None, "hi").await, None);
    let without = WorkerConfig {
        scratch_folders: false,
        ..config(root.path())
    };
    assert_eq!(made(&without, None, "hi").await, None);
    let missing = root.path().join("missing");
    assert_eq!(made(&config(&missing), None, "hi").await, None);
    assert!(!missing.exists(), "the default folder is the person's");

    // In a repository, at its top or further down.
    std::fs::create_dir(root.path().join(".git")).unwrap();
    let below = root.path().join("src");
    std::fs::create_dir(&below).unwrap();
    for inside in [root.path(), below.as_path()] {
        assert_eq!(made(&config(inside), None, "hi").await, None);
        assert!(!inside.join(FOLDER).exists());
    }
}

#[test]
fn a_name_any_program_can_take() {
    assert_eq!(
        words("Überprüfe bitte: ../../etc & 'x'"),
        "uberprufe-bitte-etc-x"
    );
    assert_eq!(
        words("one two three four five six"),
        "one-two-three-four-five"
    );
    assert_eq!(
        words("What's wrong? It doesn’t work"),
        "whats-wrong-it-doesnt-work"
    );
    assert_eq!(words("修复登录"), "");
    let long = words(&"abcdefghij ".repeat(5));
    assert!(
        long.len() <= MAX_WORDS_CHARS && !long.ends_with('-'),
        "{long}"
    );
    assert_eq!(day(0), "1970-01-01");
    assert_eq!(day(951_782_400_000), "2000-02-29");
    assert_eq!(day(1_798_329_600_000), "2026-12-27");
}
