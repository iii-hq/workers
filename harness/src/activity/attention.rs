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
    AttentionAction, AttentionInput, AttentionOption, AttentionQuestion, AttentionRecord,
    AttentionSeverity, AttentionState, AttentionSubject,
};
use serde_json::Value;

use super::context::{PROVIDER, session_activity_id};
use crate::ask::{AskOption, AskQuestion};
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

/// What an `answer` action asks for: the questions of the card, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskShape(Vec<AttentionQuestion>);

impl AskShape {
    pub fn of(entry: &Entry) -> Self {
        let option = |option: &AskOption| AttentionOption {
            label: option.label.clone(),
            description: option.description.clone(),
        };
        let question = |question: &AskQuestion| AttentionQuestion {
            header: question.header.clone(),
            question: question.question.clone(),
            options: question.options.iter().map(option).collect(),
            multiple: question.multi_select,
            free_text: question.free_text,
        };
        Self(entry.questions.iter().map(question).collect())
    }

    fn input(&self) -> AttentionInput {
        match self.0.as_slice() {
            [one] if one.options.is_empty() => AttentionInput {
                kind: "text".into(),
                ..AttentionInput::default()
            },
            [one] => AttentionInput {
                kind: "choice".into(),
                options: one.options.iter().map(|o| o.label.clone()).collect(),
                multiple: one.multiple,
                ..AttentionInput::default()
            },
            questions => AttentionInput {
                kind: "questions".into(),
                questions: questions.to_vec(),
                ..AttentionInput::default()
            },
        }
    }

    /// What the person reads before answering: the question, whole, or how
    /// many there are and their names, of four only the first two.
    fn words(&self) -> String {
        match self.0.as_slice() {
            [one] => one.question.trim().to_owned(),
            questions => {
                let names: Vec<&str> = questions.iter().map(|q| q.header.trim()).collect();
                let names = match names.as_slice() {
                    [a, b, c] => format!("{a}, {b} and {c}"),
                    [a, b, _, _, ..] => format!("{a}, {b} and {} more", names.len() - 2),
                    few => few.join(", "),
                };
                format!("{} questions: {names}", questions.len())
            }
        }
    }
}

/// The record of a needs-you item. `ask` is the shape of a question's card,
/// `None` when it could not be read; `project_id` the session's project.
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
                let input = Some(shape.input());
                actions.push(action("answer", "Answer", Some("primary"), input));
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
            .map(AskShape::words)
            .filter(|question| !question.is_empty())
            .unwrap_or_else(|| item.summary.clone()),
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

/// The answers of an `answer` action. For one question, `input` is the chosen
/// option label (a list of them for a multiple choice), or free text for
/// anything that is not an option. For several, `{"answers": [...]}` has one of
/// those for each, in order, or null for one the person leaves to the agent,
/// who is told so, even when it is every one: all of them, or none is taken.
/// `Err` says why.
pub fn answers_from_input(
    entry: &Entry,
    input: Option<&Value>,
) -> Result<Vec<Answer>, &'static str> {
    let input = input.unwrap_or(&Value::Null);
    if let [question] = entry.questions.as_slice() {
        return answer_to(question, input)
            .map(|answer| vec![answer])
            .ok_or("missing_answer");
    }
    let Some(given) = input["answers"].as_array() else {
        return Err(match input {
            Value::Null => "missing_answer",
            _ => "answer_each",
        });
    };
    if given.len() != entry.questions.len() {
        return Err("answer_each");
    }
    let answers = entry
        .questions
        .iter()
        .zip(given)
        .map(|(question, given)| match given {
            Value::Null => Some(Answer {
                skipped: Some(true),
                ..blank(question)
            }),
            // One choice takes one answer: a second would be lost without a word.
            Value::Array(items) if !question.multi_select && items.len() > 1 => None,
            given => answer_to(question, given),
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("answer_each")?;
    // What the card would refuse is no closed card.
    match crate::ask_store::answer_text(entry, &answers) {
        Ok(_) => Ok(answers),
        Err(_) => Err("answer_each"),
    }
}

fn blank(question: &AskQuestion) -> Answer {
    Answer {
        header: question.header.clone(),
        choice: None,
        choices: None,
        other: None,
        skipped: None,
    }
}

/// The answer to one question; `None` when there is nothing in it.
fn answer_to(question: &AskQuestion, given: &Value) -> Option<Answer> {
    let labels: Vec<&str> = question.options.iter().map(|o| o.label.as_str()).collect();
    let given: Vec<String> = match given {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => return None,
    };
    let (chosen, other): (Vec<String>, Vec<String>) = given
        .into_iter()
        .filter(|text| !text.trim().is_empty())
        .partition(|text| labels.contains(&text.as_str()));
    if chosen.is_empty() && other.is_empty() {
        return None;
    }
    let mut answer = blank(question);
    answer.other = (!other.is_empty()).then(|| other.join(", "));
    if question.multi_select {
        answer.choices = (!chosen.is_empty()).then_some(chosen);
    } else {
        answer.choice = chosen.into_iter().next();
    }
    Some(answer)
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
        let mut asked = entry(false);
        asked.questions[0].question =
            "Which runner should builds use?\n\nHosted is faster; self-hosted keeps the cache."
                .into();
        let shape = AskShape::of(&asked);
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
        // Nothing of a set is told of one question.
        assert_eq!(
            json!(input),
            json!({ "type": "choice", "options": ["Hosted", "Self-hosted"] })
        );
        asked.questions[0].options.clear();
        assert_eq!(
            json!(AskShape::of(&asked).input()),
            json!({ "type": "text" })
        );
    }

    #[test]
    fn several_questions_are_one_item_answered_together() {
        let shape = AskShape::of(&several());
        let item = record("default", &question(), None, Some(&shape)).unwrap();
        assert_eq!(item.description, "3 questions: Runner, Name and Places");
        let ids: Vec<_> = item.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["answer", "dismiss"]);
        assert_eq!(
            json!(item.actions[0].input),
            json!({ "type": "questions", "questions": [
                { "header": "Runner", "question": "Which runner should builds use?",
                  "options": [{ "label": "Hosted", "description": "Faster" }, { "label": "Self-hosted" }] },
                { "header": "Name", "question": "What is it called?" },
                { "header": "Places", "question": "Where?", "multiple": true, "free_text": false,
                  "options": [{ "label": "Here" }, { "label": "There" }] },
            ] })
        );
        let two = AskShape(shape.0[..2].to_vec());
        assert_eq!(two.words(), "2 questions: Runner, Name");
        let four = AskShape([shape.0.clone(), shape.0[..1].to_vec()].concat());
        assert_eq!(four.words(), "4 questions: Runner, Name and 2 more");
    }

    #[test]
    fn a_question_whose_card_cannot_be_read_can_only_be_dismissed_from_here() {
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
    fn an_empty_answer_is_refused() {
        for empty in [None, Some(json!("  ")), Some(json!([])), Some(json!([" "]))] {
            assert_eq!(
                answers_from_input(&entry(false), empty.as_ref()),
                Err("missing_answer")
            );
        }
        // The shape of several is not one of a question alone.
        assert_eq!(
            answers_from_input(&entry(false), Some(&json!({ "answers": ["Hosted"] }))),
            Err("missing_answer")
        );
    }

    /// A choice, a free text and a multiple choice that takes only its options.
    fn several() -> Entry {
        serde_json::from_value(json!({
            "session_id": "s_1", "question_id": "q_9", "turn_id": "t_1",
            "questions": [
                { "header": "Runner", "question": "Which runner should builds use?",
                  "options": [{ "label": "Hosted", "description": "Faster" }, { "label": "Self-hosted" }] },
                { "header": "Name", "question": "What is it called?", "options": [] },
                { "header": "Places", "question": "Where?", "multi_select": true, "free_text": false,
                  "options": [{ "label": "Here" }, { "label": "There" }] },
            ],
            "about": { "kind": "scope" },
            "asked_at": 1, "on_expiry": "block", "state": "open",
        }))
        .expect("an ask entry")
    }

    #[test]
    fn several_questions_take_one_answer_each_in_order() {
        let said = |answers: Value| {
            let answers = answers_from_input(&several(), Some(&json!({ "answers": answers })));
            answers.map(|answers| crate::ask_store::answer_text(&several(), &answers).unwrap())
        };
        assert_eq!(
            said(json!(["Hosted", "carga", ["There", "Here"]])).as_deref(),
            Ok("Runner: Hosted\nName: carga\nPlaces: Here, There")
        );
        // Their own words, a list of one, and what is left to the agent.
        assert_eq!(
            said(json!(["The old one", ["carga"], null])).as_deref(),
            Ok("Runner: The old one\nName: carga\nPlaces: (skipped)")
        );
        // Every one left to the agent is an answer: it reads so, one by one.
        let left = "(skipped) I leave this one to you: go on with your own judgement.";
        assert_eq!(
            said(json!([null, null, null])),
            Ok(format!("Runner: {left}\nName: {left}\nPlaces: {left}"))
        );
    }

    #[test]
    fn several_questions_are_answered_all_at_once_or_not_at_all() {
        for (input, reason) in [
            (json!(null), "missing_answer"),
            (json!({ "answers": [null, null] }), "answer_each"),
            (json!({ "answers": [] }), "answer_each"),
            // One answer, as an older Console or channel gives it.
            (json!("Hosted"), "answer_each"),
            (json!(["Hosted", "carga", "Here"]), "answer_each"),
            (json!({ "answers": ["Hosted", "carga"] }), "answer_each"),
            (
                json!({ "answers": ["Hosted", "carga", "Here", "x"] }),
                "answer_each",
            ),
            (
                json!({ "answers": ["Hosted", "  ", "Here"] }),
                "answer_each",
            ),
            (json!({ "answers": ["Hosted", [], "Here"] }), "answer_each"),
            (json!({ "answers": ["Hosted", 3, "Here"] }), "answer_each"),
            // Two answers to a single choice, and words where only the options go.
            (
                json!({ "answers": [["Hosted", "Self-hosted"], "carga", "Here"] }),
                "answer_each",
            ),
            (
                json!({ "answers": ["Hosted", "carga", "Elsewhere"] }),
                "answer_each",
            ),
        ] {
            assert_eq!(
                answers_from_input(&several(), Some(&input)),
                Err(reason),
                "{input}"
            );
        }
    }
}
