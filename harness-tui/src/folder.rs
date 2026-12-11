//! A conversation belongs to the folder it was started in. Its session
//! metadata records `fs_scope.root` (the console's conversations do too), so
//! starting the TUI in a folder can reopen that folder's latest one.

use std::future::Future;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde_json::{Value, json};

use crate::engine::Engine;
use crate::model::{SessionList, SessionMeta, Tone};

/// How long startup waits for the lookup before it opens a new
/// conversation: the person is looking at a terminal that has not drawn yet.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// Pages of 200 read at most: a folder whose last conversation is older
/// than the newest thousand starts a new one rather than scan the store.
const LOOKUP_PAGES: usize = 5;
const LOOKUP_PAGE_SIZE: u64 = 200;

const REOPENED: &str = "Reopened the last conversation in this folder · ctrl-n starts a new one";

/// A folder path without its trailing slashes, so `/a/b/` and `/a/b` are
/// one folder. Text only: the TUI canonicalizes its own folder at startup,
/// and a recorded root is whatever the client that started it sent.
fn folder_key(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" if path.starts_with('/') => "/",
        trimmed => trimmed,
    }
}

/// The folder a session was started in, as its metadata records it. After
/// a move the console keeps the new folder in `root`.
fn folder_of(session: &SessionMeta) -> Option<&str> {
    session
        .metadata
        .pointer("/fs_scope/root")
        .and_then(Value::as_str)
}

/// A conversation a person started: a `user` session that no agent
/// spawned. A sub-agent shares its parent's folder but is reached through
/// the parent's tree, never reopened on its own.
pub(crate) fn is_user_root(session: &SessionMeta) -> bool {
    let user = session.kind.as_deref().is_none_or(|kind| kind == "user");
    user && session.side_parent().is_none()
        && session.parent_id().is_none()
        && session.metadata.get("spawned_by").is_none()
}

/// The conversation to reopen in `cwd`: the first user root session of a
/// newest-first list that was started in that exact folder. A parent or a
/// child folder is another folder.
pub fn last_in_folder<'a>(sessions: &'a [SessionMeta], cwd: &str) -> Option<&'a SessionMeta> {
    let cwd = folder_key(cwd);
    if cwd.is_empty() {
        return None;
    }
    sessions
        .iter()
        .find(|s| is_user_root(s) && folder_of(s).is_some_and(|root| folder_key(root) == cwd))
}

/// One `session::list` page of user root sessions, newest first. The folder
/// is matched here, not with the list's `metadata` filter: that compares
/// whole values, and a moved conversation's `fs_scope` also carries
/// `moved_from`.
fn page_request(cursor: Option<&str>) -> Value {
    let mut request = json!({
        "kinds": ["user"],
        "roots": true,
        "order": "updated_desc",
        "limit": LOOKUP_PAGE_SIZE,
    });
    if let Some(cursor) = cursor {
        request["cursor"] = json!(cursor);
    }
    request
}

/// Read pages through `fetch` (given the cursor of the page to read) until
/// one holds a conversation of `cwd`. The list is newest first, so the
/// first match is the latest one and later pages are not read.
async fn find_in_pages<F, Fut>(cwd: &str, mut fetch: F) -> Result<Option<String>>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<SessionList>>,
{
    let mut cursor = None;
    for _ in 0..LOOKUP_PAGES {
        let page = fetch(cursor).await?;
        if let Some(found) = last_in_folder(&page.sessions, cwd) {
            return Ok(Some(found.session_id.clone()));
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    Ok(None)
}

/// The id of the latest conversation started in `cwd`, if any.
pub async fn last_conversation(engine: &Engine, cwd: &str) -> Result<Option<String>> {
    let timeout_ms = u64::try_from(LOOKUP_TIMEOUT.as_millis()).unwrap_or(u64::MAX);
    let lookup = find_in_pages(cwd, |cursor| async move {
        let page = engine
            .call_with_timeout("session::list", page_request(cursor.as_deref()), timeout_ms)
            .await?;
        Ok(serde_json::from_value::<SessionList>(page)?)
    });
    tokio::time::timeout(LOOKUP_TIMEOUT, lookup)
        .await
        .map_err(|_| anyhow!("no answer within {} s", LOOKUP_TIMEOUT.as_secs()))?
}

/// The session to open and the notice to show once the lookup settled. A
/// failed lookup must not keep the person out: it starts a new conversation
/// and says why the old one did not open.
pub fn after_lookup(
    result: Result<Option<String>, String>,
) -> (Option<String>, Option<(String, Tone)>) {
    match result {
        Ok(Some(id)) => (Some(id), Some((REOPENED.to_string(), Tone::Info))),
        Ok(None) => (None, None),
        Err(error) => (
            None,
            Some((
                format!("Could not look up this folder's last conversation: {error}"),
                Tone::Warn,
            )),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, metadata: Value) -> SessionMeta {
        SessionMeta {
            session_id: id.to_string(),
            metadata,
            ..SessionMeta::default()
        }
    }

    fn in_folder(id: &str, root: &str) -> SessionMeta {
        session(id, json!({ "fs_scope": { "root": root } }))
    }

    fn picked(sessions: &[SessionMeta], cwd: &str) -> Option<String> {
        last_in_folder(sessions, cwd).map(|s| s.session_id.clone())
    }

    fn page(sessions: Vec<SessionMeta>, next_cursor: Option<&str>) -> SessionList {
        SessionList {
            sessions,
            next_cursor: next_cursor.map(str::to_string),
        }
    }

    #[test]
    fn the_first_conversation_of_the_folder_is_the_latest() {
        let sessions = [
            in_folder("other", "/work/other"),
            in_folder("newer", "/work/app"),
            in_folder("older", "/work/app"),
        ];
        assert_eq!(picked(&sessions, "/work/app").as_deref(), Some("newer"));
    }

    #[test]
    fn a_trailing_slash_names_the_same_folder() {
        let sessions = [in_folder("a", "/work/app/")];
        assert_eq!(picked(&sessions, "/work/app").as_deref(), Some("a"));
    }

    #[test]
    fn the_filesystem_root_keeps_its_slash() {
        let sessions = [in_folder("a", "/")];
        assert_eq!(picked(&sessions, "//").as_deref(), Some("a"));
    }

    #[test]
    fn a_parent_or_child_folder_is_another_folder() {
        let sessions = [
            in_folder("parent", "/work"),
            in_folder("child", "/work/app/src"),
        ];
        assert_eq!(picked(&sessions, "/work/app"), None);
    }

    #[test]
    fn a_moved_conversation_belongs_to_its_new_folder() {
        let moved = session(
            "a",
            json!({ "fs_scope": { "root": "/work/new", "moved_from": "/work/old" } }),
        );
        let sessions = [moved];
        let found = (
            picked(&sessions, "/work/new"),
            picked(&sessions, "/work/old"),
        );
        assert_eq!(found, (Some("a".to_string()), None));
    }

    #[test]
    fn a_recent_side_chat_does_not_replace_its_parent_at_startup() {
        let sessions = [
            session(
                "side",
                json!({"fs_scope":{"root":"/w"},"side_chat_of":"parent"}),
            ),
            in_folder("parent", "/w"),
        ];
        assert_eq!(picked(&sessions, "/w").as_deref(), Some("parent"));
    }

    #[test]
    fn sub_agents_never_match() {
        let sessions = [
            session(
                "child",
                json!({ "fs_scope": { "root": "/w" }, "parent_session_id": "p" }),
            ),
            session(
                "spawned",
                json!({ "fs_scope": { "root": "/w" }, "spawned_by": "p" }),
            ),
        ];
        assert_eq!(picked(&sessions, "/w"), None);
    }

    #[test]
    fn other_kinds_never_match() {
        let mut automation = in_folder("automation", "/w");
        automation.kind = Some("automation".to_string());
        let mut user = in_folder("user", "/w");
        user.kind = Some("user".to_string());
        assert_eq!(picked(&[automation, user], "/w").as_deref(), Some("user"));
    }

    #[test]
    fn a_session_without_a_folder_never_matches() {
        let sessions = [
            session("a", json!({ "surface": "tui" })),
            session("b", Value::Null),
        ];
        assert_eq!(picked(&sessions, "/w"), None);
    }

    #[test]
    fn the_first_page_carries_no_cursor_and_later_ones_do() {
        let requests = (page_request(None), page_request(Some("c2")));
        assert_eq!(
            (requests.0.get("cursor"), requests.1.get("cursor")),
            (None, Some(&json!("c2")))
        );
    }

    #[tokio::test]
    async fn the_lookup_follows_the_cursor_until_a_page_matches() {
        let mut asked = Vec::new();
        let found = find_in_pages("/w", |cursor| {
            asked.push(cursor.clone());
            let reply = match cursor.as_deref() {
                None => page(vec![in_folder("x", "/other")], Some("c2")),
                Some("c2") => page(vec![in_folder("hit", "/w")], Some("c3")),
                Some(_) => page(vec![in_folder("late", "/w")], None),
            };
            async move { Ok(reply) }
        })
        .await
        .ok()
        .flatten();
        assert_eq!(
            (found, asked),
            (Some("hit".to_string()), vec![None, Some("c2".to_string())])
        );
    }

    #[tokio::test]
    async fn the_lookup_reads_at_most_five_pages() {
        let mut reads = 0;
        let found = find_in_pages("/w", |_| {
            reads += 1;
            async { Ok(page(vec![in_folder("x", "/other")], Some("more"))) }
        })
        .await
        .ok()
        .flatten();
        assert_eq!((found, reads), (None, LOOKUP_PAGES));
    }

    #[tokio::test]
    async fn a_failed_page_fails_the_lookup() {
        let found = find_in_pages("/w", |_| async { Err(anyhow!("session::list failed")) }).await;
        assert!(found.is_err());
    }

    #[test]
    fn a_reopened_conversation_says_how_to_start_a_new_one() {
        let (session, notice) = after_lookup(Ok(Some("s1".to_string())));
        assert_eq!(
            (session.as_deref(), notice.map(|(_, tone)| tone)),
            (Some("s1"), Some(Tone::Info))
        );
    }

    #[test]
    fn no_conversation_in_the_folder_starts_a_new_one_quietly() {
        let (session, notice) = after_lookup(Ok(None));
        assert!(session.is_none() && notice.is_none());
    }

    #[test]
    fn a_failed_lookup_starts_a_new_conversation_with_a_warning() {
        let (session, notice) = after_lookup(Err("timed out".to_string()));
        assert_eq!(
            (session, notice),
            (
                None,
                Some((
                    "Could not look up this folder's last conversation: timed out".to_string(),
                    Tone::Warn
                ))
            )
        );
    }
}
