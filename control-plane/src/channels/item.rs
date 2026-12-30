//! The only thing a channel receives (company view §1.7): a closed list of
//! keys, built here and nowhere else. Never an activity's name, a path,
//! arguments or output: the machine name, the project's name, the kind of item,
//! the label of the kind of activity, and, by what the person allowed, the
//! function an approval asks for and the text of a question. A fix that asks to be
//! sent to GitHub says so in the words the other screens have (`asks`).

use iii_activity::AttentionAction;
use iii_activity::channel::{
    CHANNEL_CONTRACT, ChannelAction, ChannelAsks, ChannelItem, ChannelQuestion,
};

/// What the item is, read from the store. Titles, descriptions and the
/// arguments of an approval are not here on purpose: only `question_text`
/// may carry free text, and only a question sends it.
#[derive(Debug, Clone)]
pub struct Source {
    pub machine: String,
    pub project: Option<String>,
    pub kind: String,
    pub severity: String,
    pub who: String,
    /// The item's `subject` when it is of type `function_id`.
    pub function_id: Option<String>,
    pub asks: Option<ChannelAsks>,
    pub question_text: String,
    /// Whether iii cloud takes the answers to several questions of this item.
    pub in_cloud: bool,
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

/// Whether a channel can take the answer to a question. Several asked at once are answered together, which a
/// channel's one answer is not, and an older harness gives them no action that answers.
pub fn answers_here(actions: &[AttentionAction]) -> bool {
    let id = answer_action(actions);
    actions.iter().find(|a| a.id == id).is_some_and(|a| {
        a.input
            .as_ref()
            .is_none_or(|input| input.kind != crate::attention::asked::SEVERAL)
    })
}

fn action(id: &str, label: &str) -> ChannelAction {
    ChannelAction {
        id: id.into(),
        label: label.into(),
    }
}

/// The item a channel gets.
pub fn build(item_ref: &str, source: &Source) -> ChannelItem {
    let is_approval = source.kind == "approval";
    let is_question = source.kind == "question";
    let answers_here = answers_here(&source.actions);
    let question = is_question.then(|| {
        let mut text: String = source.question_text.chars().take(QUESTION_LIMIT).collect();
        if !answers_here {
            text.push_str("\n\n");
            let several = source.actions.iter().any(|a| a.input.is_some());
            text.push_str(match (several, source.in_cloud) {
                (true, true) => "Answer them in the Console or in iii cloud.",
                (true, false) => "Answer them in the Console.",
                // An older harness: only its card in the chat takes them.
                (false, _) => "Answer in the Console, in the conversation that asked.",
            });
        }
        let input = source
            .actions
            .iter()
            .find(|a| a.id == answer_action(&source.actions))
            .and_then(|a| a.input.as_ref());
        ChannelQuestion {
            text,
            options: input.map(|i| i.options.clone()).unwrap_or_default(),
            multiple: input.is_some_and(|i| i.multiple),
        }
    });
    let actions = if is_approval {
        vec![action("approve", "Approve"), action("deny", "Deny")]
    } else if is_question && answers_here {
        vec![action("answer", "Answer"), action("dismiss", "Dismiss")]
    } else if is_question {
        vec![action("dismiss", "Dismiss")]
    } else if source.kind == "terminal_wait" {
        // What the terminal agent's item offers that a channel can do: opening
        // its pane needs this machine's screen, so it stays behind.
        [
            ("approve", "Approve"),
            ("deny", "Deny"),
            ("answer", "Answer"),
        ]
        .into_iter()
        .filter(|(id, _)| source.actions.iter().any(|a| a.id == *id))
        .map(|(id, label)| action(id, label))
        .collect()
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
        asks: source.asks.clone().filter(|_| is_approval),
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
            asks: None,
            question_text: format!("Which branch? {SENTINEL}"),
            in_cloud: true,
            actions: vec![AttentionAction {
                id: "reply".into(),
                label: SENTINEL.into(),
                style: None,
                input: Some(AttentionInput {
                    kind: "choice".into(),
                    options: vec!["main".into(), "dev".into()],
                    ..AttentionInput::default()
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
        let item = build("r_1", &source("approval"));
        assert_eq!(item.function_id.as_deref(), Some("github::pr::create"));
        assert!(item.question.is_none());
        let ids: Vec<&str> = item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny"]);
        assert!(!serde_json::to_string(&item).unwrap().contains(SENTINEL));
    }

    #[test]
    fn a_question_carries_its_text_and_options() {
        let answer = build("r_1", &source("question"));
        assert!(answer.function_id.is_none());
        let question = answer.question.unwrap();
        assert!(question.text.contains(SENTINEL));
        assert_eq!(question.options, ["main", "dev"]);
        let ids: Vec<&str> = answer.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["answer", "dismiss"]);
        assert_eq!(answer_action(&source("question").actions), "reply");
    }

    #[test]
    fn several_questions_say_where_they_are_answered_and_offer_no_answer() {
        let mut several = source("question");
        several.question_text = "2 questions: Runner, Name".into();
        several.actions[0].id = "answer".into();
        several.actions[0].input = Some(AttentionInput {
            kind: "questions".into(),
            ..AttentionInput::default()
        });
        let ids = |item: &ChannelItem| -> Vec<String> {
            item.actions.iter().map(|a| a.id.clone()).collect()
        };
        let item = build("r_1", &several);
        assert_eq!(ids(&item), ["dismiss"]);
        let question = item.question.unwrap();
        assert_eq!(
            question.text,
            "2 questions: Runner, Name\n\nAnswer them in the Console or in iii cloud."
        );
        assert!(question.options.is_empty() && !question.multiple);
        several.in_cloud = false;
        let question = build("r_1", &several).question.unwrap();
        assert!(question.text.ends_with("Answer them in the Console."));
        // An older harness gives them no action that answers.
        several.actions[0].id = "dismiss".into();
        several.actions[0].input = None;
        let older = build("r_1", &several);
        assert_eq!(ids(&older), ["dismiss"]);
        let text = older.question.unwrap().text;
        assert!(text.ends_with("Answer in the Console, in the conversation that asked."));
        // One that takes any text, with no input declared, is answered as before.
        several.actions[0].id = "answer".into();
        assert_eq!(ids(&build("r_1", &several)), ["answer", "dismiss"]);
    }

    #[test]
    fn what_only_informs_has_no_actions_and_no_function() {
        for kind in ["action_required", "failure", "orphan"] {
            let item = build("r_1", &source(kind));
            assert!(item.actions.is_empty(), "{kind}");
            assert!(item.function_id.is_none() && item.question.is_none());
        }
    }

    #[test]
    fn a_terminal_wait_offers_what_a_channel_can_do_and_no_text() {
        let mut wait = source("terminal_wait");
        wait.actions = ["approve", "deny", "answer", "open_pane"]
            .into_iter()
            .map(|id| AttentionAction {
                id: id.into(),
                label: SENTINEL.into(),
                style: None,
                input: None,
                open: None,
            })
            .collect();
        let item = build("r_1", &wait);
        let ids: Vec<&str> = item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny", "answer"]);
        assert!(item.question.is_none() && item.function_id.is_none());
        assert!(!serde_json::to_string(&item).unwrap().contains(SENTINEL));
        // An item that offers only its pane gives a channel nothing to press.
        wait.actions.retain(|a| a.id == "open_pane");
        assert!(build("r_1", &wait).actions.is_empty());
    }

    #[test]
    fn the_keys_are_the_closed_list() {
        let approval = build("r_1", &source("approval"));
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
        let question = build("r_1", &source("question"));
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
