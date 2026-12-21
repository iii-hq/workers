//! Which project a message is about (4.2.4, D82). The first rule that answers
//! wins: the thread (kept by the caller), a conversation the person moved, a
//! ticket named in the text, a repository named in it, exactly one project's
//! name as a whole word. The last rule, the agent's, runs with the brief.

use iii_activity::channel::InboundMessage;
use iii_sdk::CallRequest;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::ctx::Ctx;

/// A project the rules found (or the person said there is none) and how.
#[derive(Debug, Clone, PartialEq)]
pub struct Linked {
    pub project_id: Option<String>,
    /// `{by: "route"|"ticket"|"repo"|"name"|"agent", ref?}`.
    pub how: Value,
}

/// The key a conversation is remembered by once the person moves it (one per
/// channel): the Slack channel, the sender's address, the WhatsApp chat, the
/// Telegram chat.
pub fn route_key(channel: &str, thread_ref: &str, from_id: &str) -> String {
    match channel {
        // `team:channel[:thread_ts]`.
        "slack" => thread_ref
            .split(':')
            .nth(1)
            .unwrap_or(thread_ref)
            .to_owned(),
        "email" => from_id.trim().to_lowercase(),
        // `<session>:<chat JID>`.
        "whatsapp" => thread_ref
            .split_once(':')
            .map_or(thread_ref, |(_, jid)| jid)
            .to_owned(),
        _ => thread_ref.to_owned(),
    }
}

/// Ticket keys in the shape of the kanban's (`KAN-12`), upper-case, each once.
pub fn ticket_keys(text: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for token in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
        let token = token.trim_matches('-');
        let Some((prefix, number)) = token.split_once('-') else {
            continue;
        };
        let prefix_ok = (2..=10).contains(&prefix.len())
            && prefix.chars().all(|c| c.is_ascii_alphanumeric())
            && prefix.starts_with(|c: char| c.is_ascii_alphabetic());
        let number_ok =
            (1..=6).contains(&number.len()) && number.chars().all(|c| c.is_ascii_digit());
        let key = token.to_uppercase();
        if prefix_ok && number_ok && !keys.contains(&key) && keys.len() < 20 {
            keys.push(key);
        }
    }
    keys
}

/// Repositories named as `github.com/<owner>/<name>` or `<owner>/<name>`, lower-case, each once.
pub fn repo_refs(text: &str) -> Vec<String> {
    let mut refs: Vec<String> = Vec::new();
    let segment = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    for token in text
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '.' | '_' | '-' | ':'))
    {
        let token = token.trim_matches(|c| matches!(c, '.' | ':' | '/' | '-'));
        let (rest, from_github) = match token.split_once("github.com/") {
            Some((_, rest)) => (rest, true),
            None => (token, false),
        };
        let parts: Vec<&str> = rest.split('/').collect();
        let wanted = if from_github {
            parts.len() >= 2
        } else {
            parts.len() == 2
        };
        if !wanted || !segment(parts[0]) || !segment(parts[1]) {
            continue;
        }
        let name = parts[1].trim_end_matches(".git");
        let one = format!("{}/{}", parts[0], name).to_lowercase();
        if !refs.contains(&one) && refs.len() < 20 {
            refs.push(one);
        }
    }
    refs
}

/// Whether `name` is in `text` as a whole word (what is next to it is not a letter or a digit), ignoring case.
pub fn contains_word(text: &str, name: &str) -> bool {
    let (text, name) = (text.to_lowercase(), name.trim().to_lowercase());
    if name.chars().count() < 2 {
        return false;
    }
    let mut from = 0;
    while let Some(at) = text[from..].find(&name) {
        let start = from + at;
        let end = start + name.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric) {
            return true;
        }
        from = start + text[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// The one project whose name is in the text; two or none is no answer.
pub fn by_name(projects: &[(String, String)], text: &str) -> Option<String> {
    let mut named = projects
        .iter()
        .filter(|(_, name)| contains_word(text, name));
    let first = named.next()?;
    named.next().is_none().then(|| first.0.clone())
}

fn harness_project_named(projects: &[(String, String)], name: &str) -> Option<String> {
    projects
        .iter()
        .find(|(_, known)| known.trim().eq_ignore_ascii_case(name.trim()))
        .map(|(id, _)| id.clone())
}

/// A call whose failure (the worker is not installed, it is slow) only means "no answer".
pub(crate) async fn ask(ctx: &Ctx, function_id: &str, payload: Value) -> Option<Value> {
    ctx.iii
        .call(CallRequest {
            function_id: function_id.to_owned(),
            payload,
            action: None,
            timeout_ms: Some(3_000),
        })
        .await
        .ok()
}

pub(crate) async fn kanban_projects(ctx: &Ctx) -> Option<Vec<Value>> {
    ask(ctx, "kanban::project::list", json!({}))
        .await
        .and_then(|a| a["projects"].as_array().cloned())
}

/// The rules of 4.2.4 after the thread's own project, for `message`.
pub async fn find(ctx: &Ctx, message: &InboundMessage) -> Option<Linked> {
    // 2. A conversation the person moved before.
    let key = route_key(&message.channel, &message.thread_ref, &message.from.id);
    let route: Option<Option<String>> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT project_id FROM message_routes WHERE channel = ?1 AND key = ?2",
                params![message.channel, key],
                |r| r.get(0),
            )
            .optional()
        })
        .ok()
        .flatten();
    if let Some(project_id) = route {
        return Some(Linked {
            project_id,
            how: json!({ "by": "route" }),
        });
    }
    let projects = crate::federation::known_projects(ctx).await;
    if projects.is_empty() {
        return None;
    }
    let mut text = message.text.clone();
    if let Some(label) = message.place.as_ref().and_then(|p| p.label.as_deref()) {
        text.push('\n');
        text.push_str(label);
    }
    // 3. A ticket the text names: its project, by name.
    let keys = ticket_keys(&text);
    if !keys.is_empty() {
        let found = ask(ctx, "kanban::ticket::lookup", json!({ "keys": keys })).await;
        let tickets = found
            .as_ref()
            .and_then(|f| f["tickets"].as_array().cloned())
            .unwrap_or_default();
        let kanban = kanban_projects(ctx).await.unwrap_or_default();
        for ticket in tickets {
            let Some(key) = ticket["key"].as_str() else {
                continue;
            };
            let full = ask(ctx, "kanban::ticket::get", json!({ "id": key })).await;
            let Some(kanban_id) = full.as_ref().and_then(|t| t["project_id"].as_str()) else {
                continue;
            };
            let name = kanban
                .iter()
                .find(|p| p["id"].as_str() == Some(kanban_id))
                .and_then(|p| p["name"].as_str());
            if let Some(id) = name.and_then(|n| harness_project_named(&projects, n)) {
                return Some(Linked {
                    project_id: Some(id),
                    how: json!({ "by": "ticket", "ref": key }),
                });
            }
        }
    }
    // 4. A repository the text names: the kanban project that lists it, then a project named like it.
    let repos = repo_refs(&text);
    if !repos.is_empty() {
        let kanban = kanban_projects(ctx).await.unwrap_or_default();
        for repo in &repos {
            let owner_project = kanban.iter().find(|p| {
                p["repos"].as_array().is_some_and(|list| {
                    list.iter()
                        .any(|r| r.as_str().is_some_and(|r| r.eq_ignore_ascii_case(repo)))
                })
            });
            let by_kanban = owner_project
                .and_then(|p| p["name"].as_str())
                .and_then(|n| harness_project_named(&projects, n));
            let by_repo_name = repo
                .split_once('/')
                .and_then(|(_, name)| harness_project_named(&projects, name));
            if let Some(id) = by_kanban.or(by_repo_name) {
                return Some(Linked {
                    project_id: Some(id),
                    how: json!({ "by": "repo", "ref": repo }),
                });
            }
        }
    }
    // 5. Exactly one project's name as a whole word.
    by_name(&projects, &text).map(|id| Linked {
        project_id: Some(id),
        how: json!({ "by": "name" }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects() -> Vec<(String, String)> {
        vec![
            ("p1".into(), "My-App".into()),
            ("p2".into(), "Docs".into()),
            ("p3".into(), "docs-site".into()),
        ]
    }

    #[test]
    fn ticket_keys_are_the_kanbans_shape_upper_cased_and_once() {
        assert_eq!(
            ticket_keys("did MOT-12 and mot-12 break KAN-3, or e-mail ABC-1234567?"),
            vec!["MOT-12", "KAN-3"]
        );
        assert!(ticket_keys("COVID- 19 and x-1").is_empty());
    }

    #[test]
    fn repositories_are_found_with_or_without_github() {
        assert_eq!(
            repo_refs(
                "see https://github.com/Acme/Store/issues/4 and acme/api, or and/or. Acme/store.git"
            ),
            vec!["acme/store", "acme/api", "and/or"]
        );
        assert!(repo_refs("no repo here, 1/2 either way").contains(&"1/2".to_owned()));
        assert!(repo_refs("a/b/c is a path").is_empty());
    }

    #[test]
    fn a_name_counts_as_a_whole_word_and_only_when_one_project_has_it() {
        assert!(contains_word("did the my-app deploy break?", "My-App"));
        assert!(!contains_word("my-apple", "My-App"));
        assert!(!contains_word("xdocs", "docs"));
        assert!(contains_word("(docs)", "docs"));
        assert_eq!(
            by_name(&projects(), "is the my-app deploy ok"),
            Some("p1".into())
        );
        // "docs" is a whole word of "docs-site" too, but both names are in play: not one.
        assert_eq!(by_name(&projects(), "the docs-site and docs"), None);
        assert_eq!(by_name(&projects(), "nothing"), None);
    }

    #[test]
    fn a_conversation_is_remembered_by_what_the_channel_calls_it() {
        assert_eq!(route_key("slack", "T1:C9:171.1", "U1"), "C9");
        assert_eq!(route_key("slack", "-:D2", "U1"), "D2");
        assert_eq!(route_key("email", "<a@x>", " Bob@X.com "), "bob@x.com");
        assert_eq!(
            route_key("whatsapp", "s1:123@s.whatsapp.net", "x"),
            "123@s.whatsapp.net"
        );
        assert_eq!(route_key("telegram", "4242", "x"), "4242");
    }
}
