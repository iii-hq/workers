//! The only thing a channel receives (company view §1.7): a closed list of
//! keys, built here and nowhere else. Never an activity's name, a path,
//! arguments or output: the machine name, the project's name, the kind of item,
//! the label of the kind of activity, and, by what the person allowed, the
//! function an approval asks for and the text of a question.

use iii_activity::AttentionAction;
use iii_activity::channel::{CHANNEL_CONTRACT, ChannelAction, ChannelItem, ChannelQuestion};

/// What the item is, read from the store. Titles, descriptions and the
/// arguments of an approval are not here on purpose: only `question_text`
/// may carry free text, and only the `answer` level uses it.
#[derive(Debug, Clone)]
pub struct Source {
    pub machine: String,
    pub project: Option<String>,
    pub kind: String,
    pub severity: String,
    pub who: String,
    /// The item's `subject` when it is of type `function_id`.
    pub function_id: Option<String>,
    pub question_text: String,
    pub actions: Vec<AttentionAction>,
    pub created_at: i64,
}

/// Longest question text a channel receives.
const QUESTION_LIMIT: usize = 2000;

/// The action of the item that carries the answer to a question (the one that
/// asks for an input), else `answer`.
pub fn answer_action(actions: &[AttentionAction]) -> String {
    actions
        .iter()
        .find(|a| a.input.is_some())
        .map(|a| a.id.clone())
        .unwrap_or_else(|| "answer".into())
}

fn action(id: &str, label: &str) -> ChannelAction {
    ChannelAction {
        id: id.into(),
        label: label.into(),
    }
}

/// The item a channel gets. `answer` is whether the channel's level lets
/// questions be answered there.
pub fn build(item_ref: &str, source: &Source, answer: bool) -> ChannelItem {
    let is_approval = source.kind == "approval";
    let is_question = source.kind == "question" && answer;
    let question = is_question.then(|| {
        let input = source
            .actions
            .iter()
            .find(|a| a.id == answer_action(&source.actions))
            .and_then(|a| a.input.as_ref());
        ChannelQuestion {
            text: source.question_text.chars().take(QUESTION_LIMIT).collect(),
            options: input.map(|i| i.options.clone()).unwrap_or_default(),
            multiple: input.is_some_and(|i| i.multiple),
        }
    });
    let actions = if is_approval {
        vec![action("approve", "Approve"), action("deny", "Deny")]
    } else if is_question {
        vec![action("answer", "Answer"), action("dismiss", "Dismiss")]
    } else {
        Vec::new()
    };
    ChannelItem {
        contract: CHANNEL_CONTRACT,
        item_ref: item_ref.to_owned(),
        machine: source.machine.clone(),
        project: source.project.clone(),
        kind: source.kind.clone(),
        severity: source.severity.clone(),
        who: source.who.clone(),
        function_id: if is_approval {
            source.function_id.clone()
        } else {
            None
        },
        question,
        actions,
        created_at: source.created_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::AttentionInput;

    const SENTINEL: &str = "SENTINEL-do-not-leak";

    fn source(kind: &str) -> Source {
        Source {
            machine: "Work laptop".into(),
            project: Some("my-app".into()),
            kind: kind.into(),
            severity: "warning".into(),
            who: "Agent session".into(),
            function_id: Some("github::pr::create".into()),
            question_text: format!("Which branch? {SENTINEL}"),
            actions: vec![AttentionAction {
                id: "reply".into(),
                label: SENTINEL.into(),
                style: None,
                input: Some(AttentionInput {
                    kind: "choice".into(),
                    options: vec!["main".into(), "dev".into()],
                    multiple: false,
                }),
                open: None,
            }],
            created_at: 7,
        }
    }

    fn keys(item: &ChannelItem) -> Vec<String> {
        let mut keys: Vec<String> = serde_json::to_value(item)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    #[test]
    fn an_approval_names_the_function_and_offers_approve_and_deny() {
        let item = build("r_1", &source("approval"), false);
        assert_eq!(item.function_id.as_deref(), Some("github::pr::create"));
        assert!(item.question.is_none());
        let ids: Vec<&str> = item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny"]);
        assert!(!serde_json::to_string(&item).unwrap().contains(SENTINEL));
    }

    #[test]
    fn a_question_carries_its_text_only_at_the_answer_level() {
        let notify = build("r_1", &source("question"), false);
        assert!(notify.question.is_none() && notify.actions.is_empty());
        assert!(notify.function_id.is_none());
        assert!(!serde_json::to_string(&notify).unwrap().contains(SENTINEL));
        let answer = build("r_1", &source("question"), true);
        let question = answer.question.unwrap();
        assert!(question.text.contains(SENTINEL));
        assert_eq!(question.options, ["main", "dev"]);
        let ids: Vec<&str> = answer.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["answer", "dismiss"]);
        assert_eq!(answer_action(&source("question").actions), "reply");
    }

    #[test]
    fn what_only_informs_has_no_actions_and_no_function() {
        for kind in ["action_required", "failure", "orphan", "terminal_wait"] {
            for level in [false, true] {
                let item = build("r_1", &source(kind), level);
                assert!(item.actions.is_empty(), "{kind}");
                assert!(item.function_id.is_none() && item.question.is_none());
            }
        }
    }

    #[test]
    fn the_keys_are_the_closed_list() {
        let approval = build("r_1", &source("approval"), true);
        assert_eq!(
            keys(&approval),
            [
                "actions",
                "contract",
                "created_at",
                "function_id",
                "item_ref",
                "kind",
                "machine",
                "project",
                "severity",
                "who"
            ]
        );
        let question = build("r_1", &source("question"), true);
        assert_eq!(
            keys(&question),
            [
                "actions",
                "contract",
                "created_at",
                "item_ref",
                "kind",
                "machine",
                "project",
                "question",
                "severity",
                "who"
            ]
        );
    }
}
