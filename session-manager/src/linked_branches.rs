//! The chats with a linked pull request that was opened from a branch. The
//! harness keeps which branch each is from, so `session::search` asks it, and
//! hands on who searches: the console, the phone, the terminal and the harness's
//! own agents have these hits. Only the whole name counts.
//!
//! Without a harness, with one that doesn't have the function, and when the
//! answer takes too long, the search answers with what this worker knows.

use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use iii_sdk::protocol::CallRequest;
use iii_sdk::{IIIClient, InvocationCtx};
use serde::Deserialize;
use serde_json::{Value, json};

const BY_BRANCH: &str = "harness::links::by-branch";
/// How long the harness has for its answer, from the start of the search.
const WAIT: Duration = Duration::from_millis(500);
/// The call metadata in which the harness names the session it calls for.
const SESSION_STAMP: &str = "__harness_session";

/// The branch as it is written, by the id of the chat.
pub type LinkedBranches = HashMap<String, String>;

/// The call to the harness, so tests need no engine.
#[async_trait]
pub trait Links: Send + Sync {
    /// What [`BY_BRANCH`] answers `payload`.
    async fn by_branch(&self, payload: Value) -> Result<Value, String>;
}

#[async_trait]
impl Links for IIIClient {
    async fn by_branch(&self, payload: Value) -> Result<Value, String> {
        self.call(CallRequest {
            function_id: BY_BRANCH.into(),
            payload,
            action: None,
            timeout_ms: Some(WAIT.as_millis() as u64),
        })
        .await
        .map_err(|error| error.to_string())
    }
}

/// Who made `call`, as the engine stamped it: the harness tells from it whose
/// search this is.
fn asked_by(call: InvocationCtx) -> Value {
    let stamped = call.metadata.as_ref().and_then(|m| m.get(SESSION_STAMP));
    // Any stamp says that it is an agent's, also one that names no session.
    let session_id = stamped.map(|id| id.as_str().unwrap_or_default());
    let caller = call.caller.unwrap_or_default();
    json!({
        "worker_id": caller.worker_id,
        "worker_name": caller.worker_name,
        "session_id": session_id,
        "observer": call.activation.is_some(),
    })
}

#[derive(Deserialize)]
struct Answer {
    sessions: Vec<Chat>,
}

#[derive(Deserialize)]
struct Chat {
    session_id: String,
    branch: String,
}

/// The chats with a linked pull request from `branch`, for the search that
/// `call` made.
pub async fn find(links: &dyn Links, branch: &str, call: InvocationCtx) -> LinkedBranches {
    let asked = links.by_branch(json!({ "branch": branch, "asked_by": asked_by(call) }));
    let answer = match tokio::time::timeout(WAIT, asked).await {
        Ok(answer) => answer,
        Err(_) => Err("no answer in time".into()),
    };
    let chats = answer.and_then(|answer| {
        serde_json::from_value::<Answer>(answer).map_err(|error| error.to_string())
    });
    match chats {
        Ok(chats) => {
            let chats = chats.sessions.into_iter();
            chats.map(|chat| (chat.session_id, chat.branch)).collect()
        }
        Err(error) => {
            tracing::debug!(%error, "searched without the branches of linked pull requests");
            LinkedBranches::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use iii_sdk::protocol::{Activation, Caller};

    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::{EmittableEvent, EventKind, EventSink};
    use crate::functions::Deps;
    use crate::functions::search::{self, SearchHit};
    use crate::service::SessionService;

    enum Harness {
        Answers(Value),
        /// There is none, or one without the function.
        Fails,
        Hangs,
    }

    struct Fake {
        harness: Harness,
        /// The payload of each call.
        asked: Mutex<Vec<Value>>,
    }

    impl Fake {
        fn new(harness: Harness) -> Self {
            Self {
                harness,
                asked: Mutex::default(),
            }
        }
    }

    #[async_trait]
    impl Links for Fake {
        async fn by_branch(&self, payload: Value) -> Result<Value, String> {
            self.asked.lock().unwrap().push(payload);
            match &self.harness {
                Harness::Answers(answer) => Ok(answer.clone()),
                Harness::Fails => Err("remote error (function_not_found)".into()),
                Harness::Hangs => std::future::pending().await,
            }
        }
    }

    struct NoSink;

    #[async_trait]
    impl EventSink for NoSink {
        fn wants(&self, _kind: EventKind) -> bool {
            false
        }
        async fn publish_all(&self, _events: &[EmittableEvent]) {}
    }

    fn call_of(worker: &str, metadata: Option<Value>) -> InvocationCtx {
        InvocationCtx {
            function_id: search::FUNCTION_ID.into(),
            invocation_id: "i_1".into(),
            caller: Some(Caller {
                worker_id: Some("c-1".into()),
                worker_name: Some(worker.into()),
                ..Caller::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: None,
        }
    }

    fn console() -> InvocationCtx {
        call_of("browser:1a2b", None)
    }

    fn agent() -> InvocationCtx {
        call_of("harness", Some(json!({ SESSION_STAMP: "s_1", "other": 1 })))
    }

    #[test]
    fn the_harness_is_told_who_searches_as_the_engine_stamped_it() {
        assert_eq!(
            asked_by(console()),
            json!({ "worker_id": "c-1", "worker_name": "browser:1a2b", "session_id": null,
                    "observer": false })
        );
        for (stamp, session) in [(json!("s_1"), "s_1"), (json!(true), "")] {
            let mut call = call_of("harness", Some(json!({ SESSION_STAMP: stamp })));
            call.activation = Some(Activation {
                observer_id: "o".into(),
                activation_id: None,
            });
            assert_eq!(
                asked_by(call),
                json!({ "worker_id": "c-1", "worker_name": "harness", "session_id": session,
                        "observer": true })
            );
        }
        let mut unknown = console();
        unknown.caller = None;
        assert_eq!(asked_by(unknown)["worker_name"], Value::Null);
    }

    /// Two chats without a word of the query, and one with it in the title.
    async fn chats(dir: &tempfile::TempDir) -> (Deps, [String; 3]) {
        let store = Arc::new(crate::store::FsStore::new(dir.path()).expect("store"));
        let deps = Deps {
            service: Arc::new(SessionService::new(store, &WorkerConfig::default())),
            sink: Arc::new(NoSink),
        };
        let mut ids = Vec::new();
        for title in ["till", "notes", "about feat/login-fix"] {
            let request = serde_json::from_value(json!({ "title": title })).unwrap();
            let (created, _) = deps.service.create(request).await.expect("create");
            ids.push(created.session_id);
        }
        (deps, ids.try_into().expect("three"))
    }

    async fn searched(
        deps: &Deps,
        links: &Fake,
        call: Option<InvocationCtx>,
        request: Value,
    ) -> Vec<SearchHit> {
        let request = serde_json::from_value(request).unwrap();
        let search = search::handle(deps, links, request);
        iii_sdk::scope(call, search).await.expect("search").results
    }

    fn linked_to(chats: &[&String]) -> Value {
        let chat = |id: &&String| json!({ "session_id": id, "branch": "Feat/Login-Fix" });
        json!({ "sessions": chats.iter().map(chat).collect::<Vec<_>>() })
    }

    #[tokio::test]
    async fn every_chat_with_a_linked_pull_request_from_the_branch_is_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (deps, [till, notes, titled]) = chats(&dir).await;
        let gone = "gone".to_string();
        let links = Fake::new(Harness::Answers(linked_to(&[&till, &notes, &gone])));
        let query = json!({ "query": " feat/Login-Fix " });
        for call in [console(), agent()] {
            let hits = searched(&deps, &links, Some(call), query.clone()).await;
            let (first, last) = hits.split_at(2);
            for id in [&till, &notes] {
                let hit = first.iter().find(|hit| hit.session_id == *id);
                let hit = json!(hit.expect("found"));
                assert_eq!(hit["branch"], "Feat/Login-Fix");
                assert_eq!(hit["matched_in"], "branch");
            }
            assert_eq!(last.len(), 1);
            assert_eq!(last[0].session_id, titled, "a title comes after them");
        }
        let asked = |call| json!({ "branch": "feat/Login-Fix", "asked_by": asked_by(call) });
        assert_eq!(
            *links.asked.lock().unwrap(),
            [asked(console()), asked(agent())]
        );
    }

    /// Prevents: no search where there is no harness, or a slow one.
    #[tokio::test]
    async fn without_an_answer_the_search_finds_what_it_finds_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (deps, [.., titled]) = chats(&dir).await;
        for harness in [
            Harness::Fails,
            Harness::Hangs,
            Harness::Answers(Value::Null),
            Harness::Answers(json!({ "sessions": [{ "session_id": "s" }] })),
        ] {
            let links = Fake::new(harness);
            let query = json!({ "query": "feat/login-fix" });
            let search = searched(&deps, &links, Some(console()), query);
            let hits = tokio::time::timeout(WAIT * 10, search);
            let hits = hits.await.expect("in time");
            let ids: Vec<&String> = hits.iter().map(|hit| &hit.session_id).collect();
            assert_eq!(ids, [&titled]);
            assert_eq!(links.asked.lock().unwrap().len(), 1);
        }
    }

    /// Prevents: a search that first waits for the harness and then begins.
    #[tokio::test]
    async fn the_harness_is_waited_for_beside_the_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = crate::store::FsStore::new(dir.path()).expect("store");
        let store = Arc::new(crate::store::counting::CountingStore::new(inner));
        let service = SessionService::new(store.clone(), &WorkerConfig::default());
        let request = serde_json::from_value(json!({ "title": "till" })).unwrap();
        let till = service.create(request).await.expect("create").0.session_id;
        let before = store.reads().0;
        // Answers once the chats were read.
        let linked = async {
            while store.reads().0 == before {
                tokio::task::yield_now().await;
            }
            LinkedBranches::from([(till, "feat/login-fix".to_string())])
        };
        let request = serde_json::from_value(json!({ "query": "feat/login-fix" })).unwrap();
        let search = tokio::time::timeout(WAIT * 10, service.search_with(request, linked));
        let answer = search.await.expect("both go on").expect("search");
        assert_eq!(answer.results.len(), 1);
    }

    #[tokio::test]
    async fn the_harness_is_asked_only_for_what_can_be_a_whole_branch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (deps, [till, ..]) = chats(&dir).await;
        let links = Fake::new(Harness::Answers(linked_to(&[&till])));
        let branch = json!({ "query": "feat/login-fix" });
        for (call, request) in [
            (Some(console()), json!({ "query": "the login fix" })),
            (Some(console()), json!({ "query": "main" })),
            (Some(console()), json!({ "query": "acme/shop#12" })),
            (Some(console()), json!({ "query": " " })),
            (
                Some(console()),
                json!({ "query": "feat/login-fix", "origin": { "memory_bank": "a" } }),
            ),
            (None, branch),
        ] {
            let hits = searched(&deps, &links, call, request.clone()).await;
            assert!(hits.iter().all(|hit| hit.session_id != till), "{request}");
        }
        assert!(links.asked.lock().unwrap().is_empty());
    }
}
