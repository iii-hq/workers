//! What two chats are to each other: may one write to the other, and is the
//! person asked first.

use serde_json::json;

use crate::clients::session::SessionSummary;
use crate::deps::Deps;
use crate::functions::harnesses::III;
use crate::skip_permissions::SkipPermissionsSource;

/// session-manager's archive mark (`metadata.archived_at`).
const ARCHIVED_AT: &str = "archived_at";
const APPROVAL_SETTINGS_TIMEOUT_MS: u64 = 3_000;

/// The longest title anybody is told, in characters.
const TITLE_MAX: usize = 200;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chat {
    pub session_id: String,
    /// What may be told of it: empty until [`told`].
    pub title: String,
    pub harness: String,
    /// None: the chat is in no project.
    pub project: Option<String>,
    /// As its title: None until [`told`].
    pub folder: Option<String>,
    pub working: bool,
    /// Claude Code checks the gate at each question in a chat it took over.
    pub handed_to_claude: bool,
    /// Why nobody writes to it, nor it to others.
    pub closed: Option<&'static str>,
    pub(super) stored: Stored,
}

/// A chat's title and folder as they are: to compare and to cut private values
/// out of ([`told`]), and for nobody to be told.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Stored {
    title: String,
    folder: Option<String>,
}

/// Fill in what the chat `to`, and its person, may be told of `chats` when the
/// agent of `by` writes to it, or asks for itself: their titles and folders
/// without private values, all of them in one question. When nobody could check
/// them in time they have neither.
pub async fn told(deps: &Deps, by: &str, to: &str, chats: &mut [Chat]) {
    // Before the cut: a value with a mark nobody sees in it is whole again
    // without the mark.
    let seen = |it: &Stored| {
        let folder = it.folder.as_deref().map(super::visible);
        json!([super::visible(&it.title), folder])
    };
    let stored: Vec<_> = chats.iter().map(|chat| seen(&chat.stored)).collect();
    let clean =
        crate::calling_chat::without_private_values(deps, by, Some(to), json!(stored)).await;
    let clean = clean.and_then(|clean| serde_json::from_value(clean).ok());
    let clean: Vec<(String, Option<String>)> = clean.unwrap_or_default();
    let mut clean = clean.into_iter();
    for chat in chats {
        let (title, folder) = clean.next().unwrap_or_default();
        // Shortened after the cut: a part of a value is not known for one.
        chat.title = crate::text::one_line(&title, TITLE_MAX);
        chat.folder = folder;
    }
}

impl Chat {
    /// Without a title and a folder until it is [`told`].
    pub fn of(summary: &SessionSummary) -> Self {
        let metadata = summary.metadata.as_ref();
        let get = |key: &str| metadata.and_then(|m| m.get(key));
        let marked = |key: &str| get(key).is_some_and(|v| !v.is_null());
        let folder = get(crate::types::turn::FS_SCOPE_KEY)
            .and_then(|scope| scope.get(crate::types::turn::FS_SCOPE_ROOT_KEY))
            .and_then(|root| root.as_str())
            .filter(|root| !root.is_empty())
            .map(|root| match root.trim_end_matches('/') {
                "" => "/".to_string(),
                root => root.to_string(),
            });
        let closed = if marked("parent_session_id") || marked("spawned_by") {
            Some("is a sub-agent's: only the agent that started it talks to it")
        } else if marked(crate::side_chat::SIDE_CHAT_OF) || marked(crate::side_chat::DECISION_KEY) {
            Some("is a side chat")
        } else if marked(ARCHIVED_AT) {
            Some("is archived")
        } else if metadata.is_some_and(crate::functions::send::is_read_only) {
            Some("is read-only")
        } else {
            None
        };
        Self {
            session_id: summary.session_id.clone(),
            title: String::new(),
            harness: summary
                .harness
                .clone()
                .filter(|harness| !harness.is_empty())
                .unwrap_or_else(|| III.to_string()),
            project: summary
                .meta_str(crate::projects::METADATA_KEY)
                .filter(|id| *id != crate::projects::NONE)
                .map(str::to_string),
            folder: None,
            working: summary.status.as_deref() == Some("working"),
            handed_to_claude: metadata.is_some_and(|metadata| {
                crate::handover::came_to(metadata, crate::skip_permissions::HARNESS)
            }),
            closed,
            stored: Stored {
                title: summary.title.clone(),
                folder,
            },
        }
    }

    pub fn name(&self) -> &str {
        if self.title.is_empty() {
            "Untitled conversation"
        } else {
            &self.title
        }
    }

    pub fn folder_name(&self) -> Option<&str> {
        let folder = self.folder.as_deref()?;
        match folder.rsplit('/').next() {
            Some("") => Some(folder),
            name => name,
        }
    }

    /// The same project; for two chats of no project, the same folder.
    pub fn same_project(&self, other: &Chat) -> bool {
        match (&self.project, &other.project) {
            (Some(mine), Some(theirs)) => mine == theirs,
            (None, None) => {
                self.stored.folder.is_some() && self.stored.folder == other.stored.folder
            }
            _ => false,
        }
    }
}

/// Why the person is asked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    OtherProject,
    RunsWithoutAsking,
}

impl Ask {
    pub fn id(self) -> &'static str {
        match self {
            Ask::OtherProject => "other_project",
            Ask::RunsWithoutAsking => "runs_without_asking",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Ask::OtherProject => {
                "It comes from another project or folder. If you deliver it, these two conversations can write to each other from now on."
            }
            Ask::RunsWithoutAsking => {
                "This conversation runs without asking you, and the one that wrote asks. If you deliver it, these two can write to each other from now on."
            }
        }
    }
}

/// Whether `from` asks the person before it writes to `to`, by what is known
/// of each: `Some(true)` runs everything without asking them.
pub fn asks(from: &Chat, to: &Chat, from_free: Option<bool>, to_free: Option<bool>) -> Option<Ask> {
    if !from.same_project(to) {
        return Some(Ask::OtherProject);
    }
    (to_free == Some(true) && from_free != Some(true)).then_some(Ask::RunsWithoutAsking)
}

/// Whether the agent of `chat` runs everything without asking the person.
/// None: this harness does not know. `unread` when it could not be read: the
/// answer that asks the person.
pub async fn runs_without_asking(deps: &Deps, chat: &Chat, unread: bool) -> Option<bool> {
    let id = chat.session_id.as_str();
    if chat.harness == III {
        if !deps.hooks.approval_gate_bound() {
            return Some(true);
        }
        return Some(on_full(deps, id, unread).await);
    }
    if chat.harness != crate::skip_permissions::HARNESS {
        return None;
    }
    // A running turn keeps what it started with.
    let running = match crate::functions::ext_turn::get_record(deps, id).await {
        Ok(record) => record.filter(|r| !r.status.is_terminal()),
        Err(error) => {
            tracing::warn!(session_id = id, %error, "could not read whether a chat asks before it runs");
            return Some(unread);
        }
    };
    let skip = running.and_then(|r| r.skip_permissions);
    if chat.handed_to_claude {
        // The project can require prompts on Full. The global switch has no
        // say here, and a change of mode counts during a running turn too.
        let setting = match skip {
            Some(setting) => setting,
            None => crate::skip_permissions::beside_the_mode(deps, id, None).await,
        };
        if setting.source == SkipPermissionsSource::Unresolved {
            return Some(unread);
        }
        if setting.source == SkipPermissionsSource::Project && !setting.on {
            return Some(false);
        }
        return Some(on_full(deps, id, unread).await);
    }
    if let Some(skip) = skip {
        return Some(skip.on);
    }
    let next = crate::skip_permissions::resolve(deps, id, None).await;
    // Its next turn reads it again, and may get another answer.
    Some(match next.source {
        SkipPermissionsSource::Unresolved => unread,
        _ => next.on,
    })
}

async fn on_full(deps: &Deps, id: &str, unread: bool) -> bool {
    let call = deps.iii.call(iii_sdk::protocol::CallRequest {
        function_id: "approval::get-settings".into(),
        payload: serde_json::json!({ "session_id": id }),
        action: None,
        timeout_ms: Some(APPROVAL_SETTINGS_TIMEOUT_MS),
    });
    match call.await {
        Ok(answer) => match answer["settings"]["mode"].as_str() {
            Some("full") => true,
            Some("auto" | "manual") => false,
            _ => unread,
        },
        Err(error) => {
            tracing::warn!(session_id = id, %error, "could not read whether a chat asks before it runs");
            unread
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::ext_turn::tests::Stack;
    use serde_json::json;

    // Prevents: a chat that never asks reached without the person's yes, when
    // whether it asks can't be read or is known.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_chat_whose_mode_can_not_be_read_counts_as_the_answer_that_asks() {
        let stack = Stack::new().await;
        let chat = Chat {
            session_id: "s1".into(),
            harness: crate::skip_permissions::HARNESS.into(),
            title: String::new(),
            project: Some("prj".into()),
            folder: None,
            working: false,
            handed_to_claude: false,
            closed: None,
            stored: Stored::default(),
        };
        let mut cfg = (*stack.deps.cfg().await).clone();
        for on in [false, true] {
            cfg.claude_code.skip_permissions = on;
            crate::configuration::apply_config(&stack.deps.config, cfg.clone()).await;
            let known = runs_without_asking(&stack.deps, &chat, true).await;
            assert_eq!(known, Some(on));
        }
        let asked = async || {
            let from = runs_without_asking(&stack.deps, &chat, false).await;
            let to = runs_without_asking(&stack.deps, &chat, true).await;
            asks(&chat, &chat, from, to)
        };
        cfg.claude_code.skip_permissions = false;
        crate::configuration::apply_config(&stack.deps.config, cfg).await;
        assert_eq!(asked().await, None);
        // Its project, then its turn.
        stack.data.lock().unwrap().fail_session_get = true;
        assert_eq!(asked().await, Some(Ask::RunsWithoutAsking));
        stack.data.lock().unwrap().fail_session_get = false;
        assert_eq!(asked().await, None);
        stack.data.lock().unwrap().fail_scope = Some(crate::functions::ext_turn::SCOPE);
        assert_eq!(asked().await, Some(Ask::RunsWithoutAsking));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_handed_over_claude_chat_uses_its_current_mode_for_peer_messages() {
        let stack = Stack::new().await;
        let summary = json!({"session_id":"s1", "harness":"claude-code",
            "metadata":{"earlier_harnesses":[{"harness":"iii","to":"claude-code","until":1}]}});
        let chat = Chat::of(&serde_json::from_value(summary).unwrap());
        for (mode, free) in [("full", true), ("manual", false), ("auto", false)] {
            stack.data.lock().unwrap().approvals = json!({"mode": mode});
            let actual = runs_without_asking(&stack.deps, &chat, !free).await;
            assert_eq!(actual, Some(free), "{mode}");
        }
    }

    fn chat(metadata: serde_json::Value) -> Chat {
        let summary = json!({ "session_id": "s", "title": "Checkout", "metadata": metadata });
        Chat::of(&serde_json::from_value(summary).unwrap())
    }

    #[test]
    fn a_project_is_the_same_project_or_with_none_the_same_folder() {
        let in_project =
            |id: &str, root: &str| chat(json!({ "project_id": id, "fs_scope": { "root": root } }));
        let shop = in_project("prj_shop", "/work/shop");
        assert!(shop.same_project(&in_project("prj_shop", "/work/shop-wt")));
        assert!(!shop.same_project(&in_project("prj_docs", "/work/shop")));
        assert!(!shop.same_project(&in_project("none", "/work/shop")));
        let loose = chat(json!({ "fs_scope": { "root": "/work/shop/" } }));
        assert!(loose.same_project(&in_project("none", "/work/shop")));
        assert!(!loose.same_project(&in_project("none", "/work")));
        let top = chat(json!({ "fs_scope": { "root": "/" } }));
        assert!(top.same_project(&in_project("none", "//")));
        assert_eq!(
            (&top.folder, top.folder_name()),
            (&None, None),
            "until told"
        );
        for (mut chat, name) in [(top, "/"), (loose, "shop")] {
            chat.folder = chat.stored.folder.clone();
            assert_eq!(chat.folder_name(), Some(name));
        }
        assert!(
            !chat(json!({})).same_project(&chat(json!({}))),
            "no folder says nothing"
        );
    }

    #[test]
    fn the_person_is_asked_for_another_project_and_for_a_chat_that_never_asks() {
        let shop = chat(json!({ "project_id": "prj_shop" }));
        let docs = chat(json!({ "project_id": "prj_docs" }));
        assert_eq!(
            asks(&shop, &docs, Some(true), Some(false)),
            Some(Ask::OtherProject)
        );
        assert_eq!(
            asks(&shop, &shop, Some(false), Some(true)),
            Some(Ask::RunsWithoutAsking)
        );
        assert_eq!(
            asks(&shop, &shop, None, Some(true)),
            Some(Ask::RunsWithoutAsking)
        );
        for (from, to) in [
            (Some(true), Some(true)),
            (Some(false), Some(false)),
            (None, None),
            (Some(true), None),
        ] {
            assert_eq!(asks(&shop, &shop, from, to), None, "{from:?} {to:?}");
        }
    }

    #[test]
    fn nobody_writes_to_a_sub_agent_a_side_chat_an_archived_or_a_read_only_chat() {
        for metadata in [
            json!({ "parent_session_id": "p" }),
            json!({ "side_chat_of": "p" }),
            json!({ "archived_at": 1 }),
            json!({ "read_only": true }),
        ] {
            assert!(chat(metadata.clone()).closed.is_some(), "{metadata}");
        }
        assert_eq!(
            chat(json!({ "archived_at": null, "project_id": "none" })).closed,
            None
        );
    }
}
