//! The harness's needs-you items as attention items of the local control
//! plane (ARCHITECTURE §6.3, contract C6).
//!
//! [`crate::needs_you`] is the one index of everything that waits on a
//! person in this harness: open question cards (and permission, trust and
//! terminal cards), answers a worker's agent did not take, and calls
//! approval-gate holds. Each item is one `AttentionRecord`, set when it opens
//! and cleared when it closes. The answering stays here: the harness
//! validates and executes the response (P8), the control plane only routes.
//!
//! Ids: `<ns>:harness:attention:ask:<session_id>:<question_id>` for a card
//! and `<ns>:harness:attention:needs-you:<item_id>@<since_ms>` for a held
//! call: the same call can be held again under the same item id, for something
//! else, and an answer to the first must not reach the second.

use iii_activity::{
    AttentionAction, AttentionInput, AttentionRecord, AttentionSeverity, AttentionState,
    AttentionSubject,
};
use serde_json::Value;

use super::context::{PROVIDER, session_activity_id};
use crate::ask_store::{Answer, Entry};
use crate::needs_you::{Item, ItemKind, Risk, approval_item_id};

const ASK_PREFIX: &str = "ny_q_";
const APPROVAL_PREFIX: &str = "ny_a_";

fn base(ns: &str) -> String {
    format!("{ns}:{PROVIDER}:attention:")
}

pub fn ask_attention_id(ns: &str, session_id: &str, question_id: &str) -> String {
    format!("{}ask:{session_id}:{question_id}", base(ns))
}

pub fn needs_you_attention_id(ns: &str, item_id: &str, since_ms: i64) -> String {
    format!("{}needs-you:{item_id}@{since_ms}", base(ns))
}

/// The attention id of a needs-you item: a card is an `ask`, a held call a
/// `needs-you` item. `None` for an item without the ids its kind names.
pub fn attention_id_of(ns: &str, item: &Item) -> Option<String> {
    match item.kind {
        ItemKind::Approval => Some(needs_you_attention_id(ns, &item.id, item.since_ms)),
        _ => Some(ask_attention_id(
            ns,
            &item.session_id,
            item.reference.question_id.as_deref()?,
        )),
    }
}

/// What a person answered at the gate (`approval::on-answered`): the attention
/// id of the hold they answered, and whether they allowed it.
pub fn answered_hold(ns: &str, event: &Value) -> Option<(String, bool)> {
    let text = |key: &str| event.get(key)?.as_str();
    let item = approval_item_id(text("session_id")?, text("function_call_id")?);
    let since_ms = event.get("pending_at")?.as_i64()?;
    let allowed = match text("decision")? {
        "allow" => true,
        "deny" => false,
        _ => return None,
    };
    Some((needs_you_attention_id(ns, &item, since_ms), allowed))
}

/// The session of an item known only by its id, for the clear of an item the
/// index has already dropped (`ny_q_<n>_<session_id>.<question_id>`,
/// `ny_a_<n>_<session_id>.<call_id>`; `<n>` is the session id's length in
/// bytes), and its attention id, but for a held call's, which also says since
/// when it waits: [`super::Hub`] keeps those.
pub fn clear_target(ns: &str, item_id: &str) -> Option<(Option<String>, String)> {
    let (is_ask, rest) = match item_id.strip_prefix(ASK_PREFIX) {
        Some(rest) => (true, rest),
        None => (false, item_id.strip_prefix(APPROVAL_PREFIX)?),
    };
    let (len, rest) = rest.split_once('_')?;
    let len: usize = len.parse().ok()?;
    let session_id = rest.get(..len)?;
    let reference = rest.get(len..)?.strip_prefix('.')?;
    let id = is_ask.then(|| ask_attention_id(ns, session_id, reference));
    Some((id, session_id.to_owned()))
}

/// What an attention id points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Ask {
        session_id: String,
        question_id: String,
    },
    NeedsYou {
        item_id: String,
        /// Since when the hold the person read waits; `None` in an id an
        /// older harness wrote.
        since_ms: Option<i64>,
    },
}

/// Reads an attention id. `external_id` is the session id the control plane
/// repeats from the activity, which settles an id whose session contains `:`.
pub fn parse_attention_id(
    ns: &str,
    attention_id: &str,
    external_id: Option<&str>,
) -> Option<Target> {
    let rest = attention_id.strip_prefix(&base(ns))?;
    if let Some(item_id) = rest.strip_prefix("needs-you:") {
        let (item_id, since_ms) = item_id
            .rsplit_once('@')
            .and_then(|(item_id, since)| Some((item_id, Some(since.parse().ok()?))))
            .unwrap_or((item_id, None));
        return Some(Target::NeedsYou {
            item_id: item_id.to_owned(),
            since_ms,
        });
    }
    let rest = rest.strip_prefix("ask:")?;
    let (session_id, question_id) = match external_id {
        Some(session) => (session, rest.strip_prefix(session)?.strip_prefix(':')?),
        None => rest.rsplit_once(':')?,
    };
    Some(Target::Ask {
        session_id: session_id.to_owned(),
        question_id: question_id.to_owned(),
    })
}

/// What an `answer` action asks for, from the card's first question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskShape {
    /// The question, whole: what the person reads before answering.
    pub question: String,
    pub options: Vec<String>,
    pub multiple: bool,
}

impl AskShape {
    /// `None` when the card has more than one question: those are answered on
    /// the machine, in the session.
    pub fn of(entry: &Entry) -> Option<Self> {
        let [question] = entry.questions.as_slice() else {
            return None;
        };
        Some(Self {
            question: question.question.clone(),
            options: question.options.iter().map(|o| o.label.clone()).collect(),
            multiple: question.multi_select,
        })
    }
}

/// The record of a needs-you item. `ask` is the card's shape when it is a
/// question the control plane may answer; `project_id` the session's project.
pub fn record(
    ns: &str,
    item: &Item,
    project_id: Option<String>,
    ask: Option<&AskShape>,
) -> Option<AttentionRecord> {
    let (kind, severity, actions) = match item.kind {
        ItemKind::Approval => (
            "approval",
            risky(item.risk),
            vec![
                action("approve", "Approve", Some("primary"), None),
                action("deny", "Deny", Some("danger"), None),
            ],
        ),
        ItemKind::Question => {
            let mut actions = Vec::new();
            if let Some(shape) = ask {
                let input = if shape.options.is_empty() {
                    AttentionInput {
                        kind: "text".into(),
                        options: Vec::new(),
                        multiple: false,
                    }
                } else {
                    AttentionInput {
                        kind: "choice".into(),
                        options: shape.options.clone(),
                        multiple: shape.multiple,
                    }
                };
                actions.push(action("answer", "Answer", Some("primary"), Some(input)));
            }
            actions.push(action("dismiss", "Dismiss", None, None));
            ("question", AttentionSeverity::Info, actions)
        }
        // The person opens the session: nothing here answers these.
        ItemKind::Permission | ItemKind::Trust | ItemKind::Message => {
            ("action_required", risky(item.risk), Vec::new())
        }
        ItemKind::Terminal | ItemKind::RelayFailed => {
            ("failure", AttentionSeverity::Warning, Vec::new())
        }
    };
    // A question's detail is the question, whole (its title is the first
    // line); the conversation's title says nothing of what is asked.
    let description = match item.kind {
        ItemKind::Question => ask
            .map(|shape| shape.question.trim())
            .filter(|question| !question.is_empty())
            .unwrap_or(&item.summary)
            .to_owned(),
        _ => item.title.clone().unwrap_or_default(),
    };
    // A message another session sent is read whole before it is let through,
    // and only the conversation has it: the item says so, and nothing of it.
    let title = match item.kind {
        ItemKind::Message => format!(
            "{}: read it in the conversation to deliver or decline it",
            item.summary
        ),
        _ => item.summary.clone(),
    };
    let subject = item
        .reference
        .function_id
        .clone()
        .map(|value| AttentionSubject {
            kind: "function_id".into(),
            value,
            words: item.words.clone(),
            words_cut: item.words_cut,
        });
    Some(AttentionRecord {
        id: attention_id_of(ns, item)?,
        activity_id: Some(session_activity_id(&item.session_id)),
        project_id,
        source: PROVIDER.to_owned(),
        kind: kind.to_owned(),
        severity,
        title,
        description,
        subject,
        actions,
        state: AttentionState::Open,
        created_at: item.since_ms,
        resolved_at: None,
        resolved_by: None,
    })
}

fn risky(risk: Risk) -> AttentionSeverity {
    match risk {
        Risk::High => AttentionSeverity::Critical,
        Risk::Normal => AttentionSeverity::Warning,
    }
}

fn action(
    id: &str,
    label: &str,
    style: Option<&str>,
    input: Option<AttentionInput>,
) -> AttentionAction {
    AttentionAction {
        id: id.to_owned(),
        label: label.to_owned(),
        style: style.map(str::to_owned),
        input,
        open: None,
    }
}

/// The answers of an `answer` action: `input` is the chosen option label (a
/// list of them for a multiple choice), or free text for anything that is
/// not an option. `Err` says why the card cannot be answered from here.
pub fn answers_from_input(
    entry: &Entry,
    input: Option<&Value>,
) -> Result<Vec<Answer>, &'static str> {
    let [question] = entry.questions.as_slice() else {
        return Err("answer_on_machine");
    };
    let labels: Vec<&str> = question.options.iter().map(|o| o.label.as_str()).collect();
    let given: Vec<String> = match input {
        Some(Value::String(text)) if !text.trim().is_empty() => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .collect(),
        _ => return Err("missing_answer"),
    };
    if given.is_empty() {
        return Err("missing_answer");
    }
    let (chosen, other): (Vec<String>, Vec<String>) = given
        .into_iter()
        .partition(|text| labels.contains(&text.as_str()));
    let other = (!other.is_empty()).then(|| other.join(", "));
    let mut answer = Answer {
        header: question.header.clone(),
        choice: None,
        choices: None,
        other,
        skipped: None,
    };
    if question.multi_select {
        answer.choices = (!chosen.is_empty()).then_some(chosen);
    } else {
        answer.choice = chosen.into_iter().next();
    }
    Ok(vec![answer])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::needs_you::{ItemRef, Subagent};
    use serde_json::json;

    fn item(kind: ItemKind, id: &str, reference: ItemRef) -> Item {
        Item {
            id: id.into(),
            revision: 3,
            kind,
            session_id: "s_1".into(),
            root_session_id: "s_0".into(),
            parent_session_id: Some("s_0".into()),
            reference,
            since_ms: 1_700_000_000_000,
            harness: "iii".into(),
            title: Some("Release notes".into()),
            summary: "Which runner should builds use?".into(),
            words: None,
            words_cut: false,
            risk: Risk::Normal,
            subagent: Some(Subagent {
                session_id: "s_1".into(),
                name: "builder".into(),
            }),
            quick: None,
        }
    }

    fn question() -> Item {
        item(
            ItemKind::Question,
            "ny_q_3_s_1.q_9",
            ItemRef {
                question_id: Some("q_9".into()),
                function_call_id: None,
                function_id: None,
            },
        )
    }

    fn approval() -> Item {
        let mut held = item(
            ItemKind::Approval,
            "ny_a_3_s_1.call_7",
            ItemRef {
                question_id: None,
                function_call_id: Some("call_7".into()),
                function_id: Some("github::pr::create".into()),
            },
        );
        held.risk = Risk::High;
        held.summary = "Call github::pr::create".into();
        held.words = Some("Open the pull request “Fix” in ana/loja, from fix".into());
        held.words_cut = true;
        held
    }

    #[test]
    fn a_question_becomes_an_ask_item_with_answer_and_dismiss() {
        let shape = AskShape {
            question:
                "Which runner should builds use?\n\nHosted is faster; self-hosted keeps the cache."
                    .into(),
            options: vec!["Hosted".into(), "Self-hosted".into()],
            multiple: false,
        };
        let record = record("default", &question(), Some("prj_1".into()), Some(&shape)).unwrap();
        assert_eq!(record.id, "default:harness:attention:ask:s_1:q_9");
        assert_eq!(record.kind, "question");
        assert_eq!(record.source, "harness");
        assert_eq!(
            record.activity_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(record.project_id.as_deref(), Some("prj_1"));
        assert_eq!(record.title, "Which runner should builds use?");
        // The detail is the question, never the conversation's title.
        assert_eq!(
            record.description,
            "Which runner should builds use?\n\nHosted is faster; self-hosted keeps the cache."
        );
        assert_eq!(record.state, AttentionState::Open);
        let ids: Vec<_> = record.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["answer", "dismiss"]);
        let input = record.actions[0].input.as_ref().unwrap();
        assert_eq!(input.kind, "choice");
        assert_eq!(input.options, ["Hosted", "Self-hosted"]);
        assert!(record.subject.is_none());
    }

    #[test]
    fn a_question_with_several_questions_can_only_be_dismissed_from_here() {
        let record = record("default", &question(), None, None).unwrap();
        let ids: Vec<_> = record.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["dismiss"]);
        assert_eq!(record.description, "Which runner should builds use?");
    }

    #[test]
    fn a_held_call_is_an_approval_with_the_function_as_its_only_subject() {
        let record = record("default", &approval(), None, None).unwrap();
        assert_eq!(
            record.id,
            "default:harness:attention:needs-you:ny_a_3_s_1.call_7@1700000000000"
        );
        assert_eq!(record.kind, "approval");
        assert_eq!(record.severity, AttentionSeverity::Critical);
        let ids: Vec<_> = record.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["approve", "deny"]);
        let subject = record.subject.unwrap();
        assert_eq!(
            (subject.kind.as_str(), subject.value.as_str()),
            ("function_id", "github::pr::create")
        );
        // What it does is told apart: the title is what it always was.
        assert_eq!(subject.words, approval().words);
        assert!(subject.words_cut);
        assert_eq!(record.title, "Call github::pr::create");
    }

    /// An answer given in the Chat, a terminal or a channel names the item the
    /// control plane has for that hold.
    #[test]
    fn what_was_answered_at_the_gate_names_the_item_of_that_hold() {
        let held = approval();
        let mut event = json!({
            "session_id": held.session_id, "function_call_id": "call_7",
            "pending_at": held.since_ms, "decision": "allow", "answered_at": 5,
        });
        let id = attention_id_of("default", &held).unwrap();
        assert_eq!(answered_hold("default", &event), Some((id.clone(), true)));
        event["decision"] = json!("deny");
        assert_eq!(answered_hold("default", &event), Some((id, false)));
        // Nothing is made up for an event it does not know.
        event["decision"] = json!("aborted");
        assert_eq!(answered_hold("default", &event), None);
        event["decision"] = json!("allow");
        event["pending_at"].take();
        assert_eq!(answered_hold("default", &event), None);
    }

    /// The same call held again (it needs a folder, after it was allowed) is
    /// another item: an answer to the first finds it closed.
    #[test]
    fn a_call_held_again_is_another_item() {
        let first = approval();
        let mut again = first.clone();
        again.since_ms += 1;
        let id = |item: &Item| attention_id_of("default", item).unwrap();
        assert_ne!(id(&first), id(&again));
        assert_eq!(
            parse_attention_id("default", &id(&again), None),
            Some(Target::NeedsYou {
                item_id: again.id.clone(),
                since_ms: Some(again.since_ms)
            })
        );
    }

    #[test]
    fn permission_and_trust_need_an_action_and_terminal_and_relay_failed_are_failures() {
        for (kind, expected) in [
            (ItemKind::Permission, "action_required"),
            (ItemKind::Trust, "action_required"),
            (ItemKind::Message, "action_required"),
            (ItemKind::Terminal, "failure"),
            (ItemKind::RelayFailed, "failure"),
        ] {
            let mut card = question();
            card.kind = kind;
            let record = record("default", &card, None, None).unwrap();
            assert_eq!(record.kind, expected, "{kind:?}");
            assert!(record.actions.is_empty(), "{kind:?}");
            assert_eq!(record.id, "default:harness:attention:ask:s_1:q_9");
        }
    }

    /// A message another session sent, held until the person lets it through,
    /// is no message of a channel (`message` is the control plane's own kind)
    /// and no question to answer from a list: it says who sent it and where
    /// it is answered.
    #[test]
    fn a_held_message_says_who_sent_it_and_that_it_is_answered_in_the_conversation() {
        let mut held = question();
        held.kind = ItemKind::Message;
        held.risk = Risk::High;
        held.summary = "Message from Release checklist".into();
        let record = record("default", &held, None, None).unwrap();
        assert_eq!(record.kind, "action_required");
        assert_eq!(
            record.title,
            "Message from Release checklist: read it in the conversation to deliver or decline it"
        );
        assert_eq!(record.description, "Release notes");
        assert!(record.actions.is_empty());
    }

    #[test]
    fn the_id_of_a_dropped_item_gives_back_its_attention_id_and_session() {
        assert_eq!(
            clear_target("default", "ny_q_3_s_1.q_9"),
            Some((
                Some("default:harness:attention:ask:s_1:q_9".into()),
                "s_1".into()
            ))
        );
        assert_eq!(
            clear_target("default", "ny_a_3_s_1.call_7"),
            Some((None, "s_1".into()))
        );
        // The length of the session id settles ids with dots and colons.
        assert_eq!(
            clear_target("default", "ny_q_7_s:a.b:c.q_9").map(|(_, s)| s),
            Some("s:a.b:c".into())
        );
        assert_eq!(clear_target("default", "something_else"), None);
    }

    #[test]
    fn an_attention_id_points_back_at_its_card_or_held_call() {
        assert_eq!(
            parse_attention_id(
                "default",
                "default:harness:attention:ask:s_1:q_9",
                Some("s_1")
            ),
            Some(Target::Ask {
                session_id: "s_1".into(),
                question_id: "q_9".into()
            })
        );
        assert_eq!(
            parse_attention_id(
                "default",
                "default:harness:attention:ask:s:1:q_9",
                Some("s:1")
            ),
            Some(Target::Ask {
                session_id: "s:1".into(),
                question_id: "q_9".into()
            })
        );
        assert_eq!(
            parse_attention_id("default", "default:harness:attention:ask:s_1:q_9", None),
            Some(Target::Ask {
                session_id: "s_1".into(),
                question_id: "q_9".into()
            })
        );
        assert_eq!(
            parse_attention_id(
                "default",
                "default:harness:attention:needs-you:ny_a_3_s_1.call_7",
                None
            ),
            Some(Target::NeedsYou {
                item_id: "ny_a_3_s_1.call_7".into(),
                since_ms: None
            })
        );
        assert_eq!(
            parse_attention_id("team", "default:harness:attention:ask:s_1:q_9", None),
            None
        );
        assert_eq!(
            parse_attention_id("default", "default:other:attention:ask:s_1:q_9", None),
            None
        );
    }

    fn entry(multi: bool) -> Entry {
        serde_json::from_value(json!({
            "session_id": "s_1", "question_id": "q_9", "turn_id": "t_1",
            "questions": [{
                "header": "Runner", "question": "Which runner should builds use?",
                "multi_select": multi,
                "options": [{ "label": "Hosted" }, { "label": "Self-hosted" }],
            }],
            "about": { "kind": "scope" },
            "asked_at": 1, "on_expiry": "block", "state": "open",
        }))
        .expect("an ask entry")
    }

    #[test]
    fn an_answer_names_an_option_or_is_free_text() {
        let answers = answers_from_input(&entry(false), Some(&json!("Hosted"))).unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].header, "Runner");
        assert_eq!(answers[0].choice.as_deref(), Some("Hosted"));
        assert_eq!(answers[0].other, None);

        let answers = answers_from_input(&entry(false), Some(&json!("A third one"))).unwrap();
        assert_eq!(answers[0].choice, None);
        assert_eq!(answers[0].other.as_deref(), Some("A third one"));

        let answers = answers_from_input(
            &entry(true),
            Some(&json!(["Hosted", "Self-hosted", "Other"])),
        )
        .unwrap();
        assert_eq!(
            answers[0].choices.as_deref(),
            Some(&["Hosted".to_string(), "Self-hosted".to_string()][..])
        );
        assert_eq!(answers[0].other.as_deref(), Some("Other"));
    }

    #[test]
    fn an_empty_answer_and_a_card_of_several_questions_are_refused() {
        assert_eq!(
            answers_from_input(&entry(false), None),
            Err("missing_answer")
        );
        assert_eq!(
            answers_from_input(&entry(false), Some(&json!("  "))),
            Err("missing_answer")
        );
        let mut two = entry(false);
        two.questions.push(two.questions[0].clone());
        assert_eq!(
            answers_from_input(&two, Some(&json!("Hosted"))),
            Err("answer_on_machine")
        );
        assert!(AskShape::of(&two).is_none());
        assert!(AskShape::of(&entry(true)).unwrap().multiple);
    }
}
