//! What the page's mini chat needs of the agent's session: the newest lines of its chat, its open questions,
//! the person's text into that chat, and the person's answer to a question. The session is the selected
//! environment's hand-off's; an environment with no agent has no feed and takes nothing. The lines are
//! read when the page asks and never stored; a secret value the project holds is redacted from them.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::handoff::{
    blocks, call_label, env_values, first_text, function_missing, is_call, is_sent,
};
use crate::redact::redact;
use crate::types::*;

/// How many lines the feed keeps.
const LINES: usize = 4;
/// A chat line's most characters.
const LINE_MAX: usize = 400;

/// The environment's journey: its hand-off, when it has a chat. `env`: the one a screen names, else the
/// selected one. `page` is the hand-off the page shows: one that is not of the environment (the selection moved
/// since it drew) is `WRONG_CHAT`, so the person's words never reach another environment's agent.
fn journey(ctx: &Ctx, env: Option<&str>, page: Option<&str>) -> Res<Option<Handoff>> {
    let h = ctx.store.read(|s| {
        let env = env.or_else(|| s.environment_id())?;
        let named = |h: &&Handoff| h.environment_id == env && page.is_some_and(|id| h.is(id));
        let named = s.handoffs.iter().find(named);
        named.or_else(|| s.shown(env)).cloned()
    });
    if let Some(id) = page
        && !h.as_ref().is_some_and(|h| h.is(id))
    {
        return Err(CloudError::new(
            "WRONG_CHAT",
            "This chat is not the selected environment's any more. Look again before you send.",
        ));
    }
    Ok(h.filter(|h| h.agent.session_id.is_some()))
}

/// The worker's own lines at the top of a message (the marker, the mode, where the person is, the
/// pointer to the brief) are not the person's words.
pub(crate) fn person_text(text: &str) -> String {
    text.lines()
        .filter(|l| {
            !l.starts_with("iii-cloud hand-off ")
                && !l.starts_with("iii-cloud mode: ")
                && !l.starts_with("iii-cloud context: ")
                && !l.starts_with("iii-cloud news: ")
                && !l.starts_with("Log lines the person selected ")
                && !l.starts_with("> ")
                && !l.starts_with("Details: iii-cloud::handoff::brief")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn lines_of(items: &[Value], secrets: &[String]) -> Vec<FeedLine> {
    let mut out = Vec::new();
    for item in items {
        let (Some(id), Some(message)) = (
            item.get("entry_id").and_then(Value::as_str),
            item.get("message"),
        ) else {
            continue;
        };
        let line = |id: String, role: FeedRole, text: String| FeedLine {
            id,
            role,
            text: cut(redact(&text, secrets).trim(), LINE_MAX),
            path: None,
        };
        if let Some(says) = iii_activity::said_by_a_worker(item.get("origin")) {
            out.push(line(id.to_string(), FeedRole::Worker, says.to_owned()));
            continue;
        }
        match message.get("role").and_then(Value::as_str) {
            // What the harness put in the chat (an event, a list of skills) is not the person's words.
            Some("user") if is_sent(item) => {
                let typed = iii_activity::words_of_the_person(item.get("origin"));
                let text = match typed {
                    Some(words) => words.to_owned(),
                    None => person_text(&first_text(message)),
                };
                if !text.is_empty() {
                    out.push(line(id.to_string(), FeedRole::Person, text));
                }
            }
            Some("assistant") => {
                let text = iii_activity::spoken(&first_text(message)).into_owned();
                if !text.trim().is_empty() {
                    out.push(line(id.to_string(), FeedRole::Agent, text));
                }
                for (n, call) in blocks(message).iter().filter(|b| is_call(b)).enumerate() {
                    if let Some(label) = call_label(call) {
                        let path = ["/arguments/path", "/arguments/file_path"]
                            .iter()
                            .find_map(|p| call.pointer(p).and_then(Value::as_str))
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .map(str::to_owned);
                        out.push(FeedLine {
                            path,
                            ..line(format!("{id}.{n}"), FeedRole::Tool, label)
                        });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The words a message begins with when it says to fix something.
pub(crate) const FIX: &[&str] = &[
    "fix",
    "apply",
    "corrija",
    "corrige",
    "conserte",
    "arrume",
    "aplique",
    "pode corrigir",
    "pode aplicar",
    "faça a correção",
];

/// The words a message begins with when it says to put a fix live. Some begin other requests too: see
/// [`asks_to_go_live`].
pub(crate) const LIVE: &[&str] = &[
    "deploy",
    "please deploy",
    "publish",
    "ship",
    "release",
    "go live",
    "put the",
    "put it",
    "put both",
    "publique",
    "publica",
    "coloque",
    "coloca",
    "ponha",
    "põe",
    "bote",
    "bota",
    "suba",
    "sobe",
    "implante",
    "implanta",
    "faça o deploy",
    "faz o deploy",
    "pode publicar",
    "pode colocar",
    "pode pôr",
    "pode subir",
    "pode implantar",
    "pode fazer o deploy",
];

/// Whether a text begins with one of the words, whole.
pub(crate) fn begins_with(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| {
        text.strip_prefix(w)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()))
    })
}

/// Only an explicit instruction starts a fix. A plain continuation keeps the current mode.
/// Everything else is a question, including an ambiguous follow-up to an earlier fix.
pub fn intent_of(text: &str, current: Intent) -> Intent {
    let t = text.trim().to_lowercase();
    let first = t.lines().next().unwrap_or_default().trim();
    let whole = t.trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    let starts = |words: &[&str]| begins_with(first, words);
    const LOOK: &[&str] = &[
        "investigate",
        "look into",
        "dig into",
        "find out",
        "check the logs",
        "read the",
        "investigue",
        "verifique",
        "descubra",
        "olhe",
    ];
    if t.contains('?') {
        Intent::Ask
    } else if starts(FIX) || matches!(whole, "go ahead" | "do it" | "proceed") {
        Intent::Fix
    } else if starts(LOOK) {
        Intent::Investigate
    } else if matches!(whole, "continue" | "continue the fix" | "siga" | "prossiga")
        || (current == Intent::Investigate && starts(&["continue", "siga"]))
    {
        current
    } else {
        Intent::Ask
    }
}

/// The numbers a text names as "#8": not a pull request's or an issue's, nor a colour.
pub(crate) fn numbers(text: &str) -> Vec<u64> {
    let word = |c: char| c.is_alphanumeric();
    let number = |(at, _): (usize, &str)| {
        let (before, after) = (&text[..at], &text[at + 1..]);
        let end = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        let last = before.trim_end().rsplit(|c| !word(c)).next();
        let other = ["pr", "prs", "request", "issue"];
        if before.ends_with(word)
            || after[end..].starts_with(word)
            || last.is_some_and(|w| other.contains(&w.to_lowercase().as_str()))
        {
            return None;
        }
        after[..end].parse().ok()
    };
    text.match_indices('#').filter_map(number).collect()
}

/// Whether the words ask for the fix of what they number: the message begins by asking for it, or the
/// sentence with the number does ("It is in iii cloud. Fix #9 of the shop.").
pub(crate) fn asks_to_fix(text: &str) -> bool {
    let fix = |words: &str| intent_of(words, Intent::Ask) == Intent::Fix;
    let sentences = || text.split_inclusive(['.', '!', ';', '\n']);
    fix(text) || (!text.contains('?') && sentences().any(|s| !numbers(s).is_empty() && fix(s)))
}

/// Whether a sentence asks to put a fix live, or something: "Put a button on the page" does not.
pub(crate) fn asks_to_go_live(text: &str) -> bool {
    const LIVE_OR_A_FIX: &[&str] = &[
        "deploy", "publi", "ship", "release", "implant", "live", "no ar", "ao ar", "pro ar",
        "produ", "fix", "consert", "corre",
    ];
    let asks = |sentence: &str| {
        let sentence = sentence.trim().to_lowercase();
        begins_with(&sentence, LIVE) && LIVE_OR_A_FIX.iter().any(|w| sentence.contains(w))
    };
    text.split_inclusive(['.', '!', '?', ';', '\n']).any(asks)
}

fn choices_of(q: &Value) -> Vec<FeedChoice> {
    q["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| FeedChoice {
            label: o["label"].as_str().unwrap_or_default().to_string(),
            description: o["description"].as_str().map(str::to_string),
            recommended: o["recommended"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// `iii-cloud::agent::feed`.
pub async fn feed(ctx: &Arc<Ctx>, request: AgentFeedRequest) -> Res<AgentFeed> {
    let Some(session) = journey(
        ctx,
        request.environment_id.as_deref(),
        request.handoff_id.as_deref(),
    )?
    .and_then(|h| h.agent.session_id) else {
        return Ok(AgentFeed::default());
    };
    let secrets = env_values(ctx);
    // The lines failing to read must not hide the questions: the person can still answer them.
    let items = match ctx
        .plat
        .call(
            "session::messages-tail",
            json!({ "session_id": session, "limit": LINES * 2 }),
        )
        .await
    {
        Ok(tail) => tail
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut lines = lines_of(&items, &secrets);
    lines.drain(..lines.len().saturating_sub(LINES));
    // The ask card shows the whole question (the page clamps it); only a secret value is redacted.
    let text = |q: &Value| redact(q["question"].as_str().unwrap_or_default().trim(), &secrets);
    Ok(AgentFeed {
        asks: open_asks(ctx, &session)
            .await?
            .iter()
            .filter(|(_, qs)| !qs.is_empty())
            .map(|(id, qs)| FeedAsk {
                question_id: id.clone(),
                header: qs[0]["header"].as_str().unwrap_or_default().to_string(),
                question: text(&qs[0]),
                choices: choices_of(&qs[0]),
                multi_select: qs[0]["multi_select"] == json!(true),
                more: qs[1..]
                    .iter()
                    .map(|q| FeedQuestion {
                        header: q["header"].as_str().unwrap_or_default().to_string(),
                        question: text(q),
                        choices: choices_of(q),
                        multi_select: q["multi_select"] == json!(true),
                    })
                    .collect(),
            })
            .collect(),
        session_id: Some(session),
        lines,
    })
}

/// The session's open questions as (question id, its questions).
pub(crate) async fn open_asks(ctx: &Ctx, session: &str) -> Res<Vec<(String, Vec<Value>)>> {
    let list = ctx
        .plat
        .call(
            "harness::ask::list",
            json!({ "session_id": session, "state": "open", "limit": 3 }),
        )
        .await
        .map_err(|e| {
            if function_missing(&e) {
                chat_unsupported()
            } else {
                e
            }
        })?;
    Ok(list
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let qs = e.get("questions")?.as_array()?;
            Some((e.get("question_id")?.as_str()?.to_string(), qs.clone()))
        })
        .collect())
}

fn chat_unsupported() -> CloudError {
    CloudError::new(
        "CHAT_UNSUPPORTED",
        "This machine's harness can't read the agent's chat. Update the harness worker.",
    )
}

fn no_agent() -> CloudError {
    CloudError::new("NO_AGENT", "No agent has a chat for this environment.")
}

/// `iii-cloud::agent::send`: the person's text into the journey's chat, as one turn of an intent: the
/// button's, else what the words say (`intent_of`), never wider by doubt. A fix authorizes the item
/// the person is on; a question pauses the worker's checks and continues until they say to go on.
pub async fn send(ctx: &Arc<Ctx>, request: AgentSendRequest) -> Res<AgentSent> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err(CloudError::invalid("Write something to send."));
    }
    let h = journey(
        ctx,
        request.environment_id.as_deref(),
        request.handoff_id.as_deref(),
    )?
    .ok_or_else(no_agent)?;
    // "Deploy the fix" is the press of its button, wherever they write it, and no work for its agent.
    let intent = match crate::heard::on_the_page(ctx, &h, text).await {
        Some(intent) => intent,
        None => request
            .intent
            .unwrap_or_else(|| intent_of(text, h.agent.intent)),
    };
    // The chat of a question holds no fix yet: one of a deployment begins there as every fix does.
    // So does the one of another deployment than the chat's, when they name it, and the one of a check that came
    // after what this chat put up. All that is of the environment in use: in another, the one below starts it.
    let context = request.context.as_ref();
    let in_use = |s: &crate::store::State| s.environment_id() == Some(h.environment_id.as_str());
    if intent == Intent::Fix
        && ctx.store.read(in_use)
        && (crate::handoff::is_of_a_deployment(ctx, &h, text, context).await
            || crate::handoff::is_of_a_later_check(ctx, &h, context).await)
    {
        let fix = HandoffRequest {
            kind: HandoffKind::Ask,
            text: Some(text.to_owned()),
            intent: Some(intent),
            context: request.context,
            ..Default::default()
        };
        let made = crate::handoff::create(ctx, fix).await?;
        return Ok(AgentSent {
            session_id: made.session_id.ok_or_else(no_agent)?,
            intent: Some(intent),
            note: None,
            confirm: None,
        });
    }
    if intent == Intent::Fix
        && let Some(fix) = crate::handoff::fix_anew(ctx, &h, text, request.context.as_ref())?
    {
        let session_id = crate::handoff::create(ctx, fix)
            .await?
            .session_id
            .ok_or_else(|| {
                CloudError::new(
                    "NOT_SENT",
                    "The agent's chat did not start. Try again from what you want fixed.",
                )
            })?;
        return Ok(AgentSent {
            session_id,
            intent: Some(intent),
            note: None,
            confirm: None,
        });
    }
    let h = match intent {
        Intent::Fix => crate::handoff::authorize_fix(
            ctx,
            &h,
            request.context.as_ref(),
            intent_of(text, Intent::Ask) == Intent::Fix,
        )?,
        _ => h,
    };
    let session = h.agent.session_id.clone().ok_or_else(no_agent)?;
    if !crate::handoff::say(ctx, &h, text, intent, request.context.as_ref()).await {
        return Err(CloudError::new(
            "NOT_SENT",
            "The agent's chat did not take the message. Try again, or open the full chat.",
        ));
    }
    Ok(AgentSent {
        session_id: session,
        intent: Some(intent),
        note: None,
        confirm: None,
    })
}

/// `iii-cloud::agent::answer`: the person's pick, or own words, for an open question of the agent's. The harness
/// delivers the answer to the agent the way its own chat card does.
pub async fn answer(ctx: &Arc<Ctx>, request: AgentAnswerRequest) -> Res<AgentSent> {
    let h = journey(
        ctx,
        request.environment_id.as_deref(),
        request.handoff_id.as_deref(),
    )?
    .ok_or_else(no_agent)?;
    let session = h.agent.session_id.clone().ok_or_else(no_agent)?;
    let asks = open_asks(ctx, &session).await?;
    let (_, questions) = asks
        .iter()
        .find(|(id, _)| *id == request.question_id)
        .ok_or_else(|| {
            CloudError::new(
                "NOT_OPEN",
                "The agent is not waiting for that answer any more.",
            )
        })?;
    let answers = answers_for(questions, &request)?;
    ctx.plat
        .call(
            "harness::ask::answer",
            json!({
                "session_id": session,
                "question_id": request.question_id,
                "answers": answers,
                "by": { "channel": "chat" },
            }),
        )
        .await?;
    crate::history::keep_answer(
        ctx,
        &h.id,
        &request.question_id,
        crate::ctx::now(),
        questions,
        &answers,
        &env_values(ctx),
    );
    Ok(AgentSent {
        session_id: session,
        intent: None,
        note: None,
        confirm: None,
    })
}

/// The answers `harness::ask::answer` takes, one per question in its order, checked against the
/// questions so the harness never gets one it refuses: a pick that is not an option, several picks
/// of a one-pick question. A one-question ask also takes `choice` or `text` alone.
fn answers_for(questions: &[Value], request: &AgentAnswerRequest) -> Res<Vec<AskAnswer>> {
    let own = request
        .text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let given = match (&request.answers, &request.choice, own, questions) {
        (Some(a), None, None, _) => a.clone(),
        (None, Some(c), None, [q]) => vec![AskAnswer {
            header: q["header"].as_str().unwrap_or_default().into(),
            choice: Some(c.clone()),
            ..Default::default()
        }],
        (None, None, Some(t), [q]) => vec![AskAnswer {
            header: q["header"].as_str().unwrap_or_default().into(),
            other: Some(t.into()),
            ..Default::default()
        }],
        _ => {
            return Err(CloudError::invalid(
                "Answer each question: a choice, several choices where it takes several, or your own words.",
            ));
        }
    };
    if given.len() != questions.len() {
        return Err(CloudError::invalid("Answer every question, or skip it."));
    }
    let wrong = |q: &Value| {
        CloudError::invalid(format!(
            "That is not an answer \"{}\" takes.",
            q["header"].as_str().unwrap_or_default()
        ))
    };
    given
        .into_iter()
        .zip(questions)
        .map(|(mut a, q)| {
            let labels: Vec<&str> = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["label"].as_str())
                .collect();
            let many = q["multi_select"] == json!(true);
            a.header = q["header"].as_str().unwrap_or_default().into();
            a.other = a
                .other
                .map(|o| o.trim().to_string())
                .filter(|o| !o.is_empty());
            let mut seen = vec![];
            a.choices.retain(|c| {
                !seen.contains(c) && {
                    seen.push(c.clone());
                    true
                }
            });
            let picks_known = a
                .choice
                .iter()
                .chain(&a.choices)
                .all(|c| labels.contains(&c.as_str()));
            let shape = match (a.skipped, many) {
                (true, _) => a.choice.is_none() && a.choices.is_empty() && a.other.is_none(),
                (false, false) => a.choices.is_empty() && (a.choice.is_some() != a.other.is_some()),
                (false, true) => a.choice.is_none() && (!a.choices.is_empty() || a.other.is_some()),
            };
            if picks_known && shape {
                Ok(a)
            } else {
                Err(wrong(q))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deployments_the_words_name_are_read_by_their_number() {
        assert_eq!(numbers("Conserte também o deploy #8, por favor."), [8]);
        assert_eq!(numbers("fix #8 and #12"), [8, 12]);
        for none in [
            "Fix it.",
            "Fix it as PR #8 did",
            "Look at the pull request #8 and fix it",
            "Fix acme/shop#8",
            "Fix the colour #8a8a8a",
            "Fix the # 8",
        ] {
            assert!(numbers(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn the_words_that_ask_to_put_a_fix_live_are_told_from_the_ones_that_ask_for_it() {
        for text in [
            "Deploy the fix",
            "deploy the fix da pipeline-dados",
            "Please deploy fix #10.",
            "Put it live now",
            "It works here. Deploy the fix!",
            "Coloque no ar o conserto pronto da loja-api.",
            "Publique o conserto",
            "Pode colocar no ar",
            "P\u{f5}e o conserto no ar, por favor",
        ] {
            assert!(asks_to_go_live(text) && !asks_to_fix(text), "{text}");
        }
        for text in [
            "Don't deploy the fix",
            "What does the fix deploy?",
            "Put the button on the page",
            "Coloque um bot\u{e3}o na p\u{e1}gina",
            "Deployment #9 broke",
            "Fix deploy #9",
            "",
        ] {
            assert!(!asks_to_go_live(text), "{text}");
        }
        // Both at once: the fix begins, and going live is still theirs to say.
        assert!(asks_to_fix(
            "Conserte o deploy #9 e ponha no ar quando ficar pronto."
        ));
    }
}
