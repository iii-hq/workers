//! `harness::fork`: a chat copied up to a finished reply, as a chat of its own.
//!
//! `session::fork` copies the messages, and with them the whole metadata: a
//! copy of a sub-agent would pass for one more sub-agent, a copy of a side
//! chat for a side chat. This makes an ordinary chat of it in every harness,
//! and gets what runs it ready: iii's own loop goes on from the original's
//! last turn (so its first request reads the original's prompt cache), another
//! harness's worker gives the copy what it keeps for the original
//! (`capabilities.fork`). Nothing is sent, and nothing is written into the
//! original. A copy that could not be made ready is deleted.
//!
//! What stays with the original: what a running turn wrote, its queue, its
//! draft, open questions and approvals, observers, budgets. Files stay as
//! they are; both chats work in the same folder.

mod mode;

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::AskState;
use crate::clients::session::{MetaPatch, SessionClient, SessionSummary, is_person_only};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::harnesses::{III, Route, resolve_route};
use crate::functions::send::is_read_only;
use crate::side_chat::{self, Base};
use crate::stack::boxed;
use crate::titles;
use crate::types::message::AgentMessage;
use crate::types::turn::{IdemRecord, TurnRecord};

pub const ID: &str = "harness::fork";
pub const DESC: &str = "Internal control-plane: copy a chat up to a finished reply into a new chat of its own, { session_id, entry_id?, title?, draft?, idempotency_key? } -> { session_id: the copy, meta }. entry_id: the reply it ends with (default: the last finished one). draft: words left unsent in the copy's composer. It runs in the same harness, folder and project; nothing is sent, the original stays as it is. Refused with nothing_to_fork, still_answering, question_waits, cannot_fork, unsupported_by_harness, harness_unavailable or not_found.";

/// What a side chat's metadata says of it, beyond [`side_chat::SPAWN_LINK_KEYS`]
/// and [`side_chat::OWN_NAME_KEYS`]: a fork is none.
const SIDE_CHAT_KEYS: [&str; 7] = [
    side_chat::SIDE_CHAT_OF,
    side_chat::SIDE_CHAT_FROM,
    side_chat::SIDE_CHAT_LOCK,
    side_chat::SIDE_CHAT_FORK_POINT,
    side_chat::SIDE_CHAT_QUOTES,
    side_chat::SIDE_CHAT_SUMMARIES,
    side_chat::summary::SIDE_CHAT_SUMMARY_ITEMS,
];

/// What else stays with the original: the account its agent runs on, the names
/// its agent gave it, the ticket its questions go to, and the pull requests
/// whose failures it is told to fix (two chats would fix the same one, in the
/// same folder).
const ITS_OWN_KEYS: [&str; 6] = [
    crate::accounts::IN_USE_KEY,
    crate::functions::agent_named::AGENT_TITLE,
    crate::functions::agent_named::AGENT_DESCRIPTION,
    "subagent_display",
    "context_autofix",
    "kanban_ticket",
];

/// Pages of 50 blocks looked through for the reply. A chat that long and
/// longer is refused, not searched for ever.
const PAGES: usize = 400;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ForkRequest {
    /// The chat to copy.
    pub session_id: String,
    /// The reply the copy ends with (its entry id). Default: the last finished
    /// one.
    #[serde(default)]
    pub entry_id: Option<String>,
    /// The copy's title. Default: the original's with "(fork)" behind it.
    #[serde(default)]
    pub title: Option<String>,
    /// Words that wait in the copy's composer, unsent: the copy is created with
    /// them. A session-manager that can't do that is `cannot_fork`.
    #[serde(default)]
    pub draft: Option<String>,
    /// The same key again answers the copy made the first time.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ForkResponse {
    /// The copy's session id.
    pub session_id: String,
    /// The copy's session record (as `session::get` answers it in `meta`).
    pub meta: Value,
}

fn refused(code: &str, message: impl Into<String>, session_id: &str) -> HarnessError {
    HarnessError::rejected(code, message, json!({ "session_id": session_id }))
}

/// The original's title with "(fork)" behind it, the copy of a copy with a
/// number.
fn title_of_copy(title: &str) -> String {
    let title = title.trim();
    let (name, number) = match title.rsplit_once(" (fork") {
        Some((name, ")")) => (name, 2),
        Some((name, rest)) => match rest.trim_end_matches(')').trim().parse::<u32>() {
            Ok(number) if rest.ends_with(')') => (name, number.saturating_add(1)),
            _ => (title, 1),
        },
        None => (title, 1),
    };
    match (name, number) {
        ("", _) => "Fork".into(),
        (name, 1) => format!("{name} (fork)"),
        (name, number) => format!("{name} (fork {number})"),
    }
}

/// Whether `title` is the name that the chat called `copy` was forked from.
pub(crate) fn is_the_originals(copy: &str, title: &str) -> bool {
    copy != title && title_of_copy(title) == copy
}

pub async fn handle(deps: &Deps, req: ForkRequest) -> Result<ForkResponse, HarnessError> {
    let from = req.session_id.trim();
    if from.is_empty() {
        return Err(HarnessError::InvalidRequest(
            "session_id must not be empty".into(),
        ));
    }
    side_chat::until_ready(deps, from).await?;
    let given = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
    let session = deps.session().await;
    let timeout = deps.cfg().await.session_timeout_ms;
    // Both may hold any character: with the length, no two pairs are one key.
    let key = given(req.idempotency_key).map(|key| format!("fork:{}:{from}:{key}", from.len()));
    // Two calls with one key at once: the second waits and gets the first's.
    // Not the chat's own lock, which a running turn holds.
    let _one_at_a_time = match &key {
        Some(_) => Some(deps.locks.guard(&format!("fork:{from}")).await),
        None => None,
    };
    // The record is written before the copy is let go, so it alone doesn't say that
    // the copy can go on.
    if let Some(key) = &key
        && let Some(made) = crate::state::get_idem(&deps.iii, key, timeout).await?
        && let Some(meta) = record_of(&session, &made.session_id).await?
        && meta["forked_from"] == from
        && crate::functions::delete_session_tree::is_free(deps, &made.session_id).await?
    {
        return Ok(ForkResponse {
            session_id: made.session_id,
            meta,
        });
    }

    crate::functions::delete_session_tree::ensure_live(deps, from).await?;
    let original = session
        .summary(from)
        .await?
        .ok_or_else(|| side_chat::not_found(&format!("session {from}")))?;
    if let Some(metadata) = &original.metadata {
        if is_read_only(metadata) {
            return Err(refused(
                "cannot_fork",
                "This chat can only be read, so a copy could not go on.",
                from,
            ));
        }
        // It runs under a ceiling of its own, which goes by this mark.
        if metadata.contains_key(side_chat::DECISION_KEY) {
            return Err(refused(
                "cannot_fork",
                "This side chat is about one decision and can't be forked. Fork its chat instead.",
                from,
            ));
        }
    }
    // It may do what the conversation it consults may; a copy on its own would
    // be judged by nothing. Its record says so even without the mark.
    let marked = original.metadata.as_ref();
    if marked.is_some_and(|m| m.contains_key(side_chat::consult::SIDE_CHAT_CONSULTS))
        || side_chat::consult::record(deps, from).await?.is_some()
    {
        return Err(refused(
            "cannot_fork",
            "This side chat looks things up in its conversation and can't be forked. Fork the conversation instead.",
            from,
        ));
    }
    let wanted = given(req.entry_id);
    let named = given(req.title);
    let draft = given(req.draft);
    let (base, end) = cut(deps, &session, from, wanted.as_deref()).await?;
    let provisional = named.is_none();
    let title = named.unwrap_or_else(|| title_of_copy(&original.title));
    let base = base.as_ref();
    let harness = base.map_or(III, Base::harness);
    if !deps
        .engine()
        .await
        .takes("session::fork", "new_session_id")
        .await?
    {
        // Nothing would hold back what is sent into the copy as it shows up.
        return Err(refused(
            "cannot_fork",
            "This session-manager is too old to fork a chat. Update it.",
            from,
        ));
    }
    let (copy, _, _unready) =
        side_chat::copy_session(deps, from, harness, &end.entry_id, &title, draft.as_deref())
            .await?;
    let made = async {
        let meta = ready(deps, &session, &original, base, &copy, &end, provisional).await?;
        boxed(|| mode::keep(deps, from, &copy)).await?;
        // A copy its key doesn't lead to would be made twice.
        if let Some(key) = &key {
            let made = IdemRecord {
                session_id: copy.clone(),
                turn_id: String::new(),
                entry_id: end.entry_id.clone(),
                ts: AgentMessage::now_ms(),
                person: false,
            };
            crate::state::put_idem(&deps.iii, key, &made, timeout).await?;
        }
        crate::functions::delete_session_tree::release(deps, &copy).await?;
        Ok::<_, HarnessError>(meta)
    };
    match made.await {
        Ok(meta) => Ok(ForkResponse {
            session_id: copy,
            meta,
        }),
        Err(error) => {
            side_chat::discard_untagged(deps, &session, &copy).await;
            Err(error)
        }
    }
}

/// Whether the turn `running` wrote `entry_id`: iii's and acp-client's entries
/// of a turn are named after it.
pub(crate) fn wrote(running: Option<&str>, entry_id: &str) -> bool {
    running.is_some_and(|turn_id| entry_id.starts_with(&format!("e_{turn_id}_")))
}

/// Whether `entry` is of the turn `turn_id`: what it says of itself counts, and
/// only for an entry that names none the turn that its id is named after.
fn is_of(turn_id: &str, entry: &Value) -> bool {
    let named = entry["origin"]["turn_id"].as_str();
    match named.filter(|of| !of.is_empty()) {
        Some(of) => of == turn_id,
        None => wrote(
            Some(turn_id),
            entry["entry_id"].as_str().unwrap_or_default(),
        ),
    }
}

/// What of the chat isn't finished, so that no copy may hold it.
#[derive(Debug, PartialEq)]
struct Unfinished {
    /// The chat's last turn: another one began and maybe ended since.
    last: Option<String>,
    /// The turn running now. Nothing but its own entries, and what the person
    /// sent into it, comes after its start.
    running: Option<String>,
    /// The turns whose question cards wait. In iii's own loop a question ends
    /// its turn, so others may have run since.
    asking: BTreeSet<String>,
}

impl Unfinished {
    async fn of(deps: &Deps, id: &str, base: Option<&Base>) -> Result<Self, HarnessError> {
        let cards = crate::ask_store::all(deps).await?.into_iter();
        let waiting = cards.filter(|card| {
            let waits = card.is_open() || card.state == AskState::Answering;
            card.session_id == id && waits
        });
        Ok(Self {
            last: base.and_then(Base::last_turn).map(str::to_string),
            running: base.and_then(Base::running).map(str::to_string),
            asking: waiting.map(|card| card.turn_id).collect(),
        })
    }
}

/// The last entry of a copy.
struct End {
    entry_id: String,
    /// It is written to its end and nothing comes after it, so an agent's own
    /// session holds the same.
    whole: bool,
}

/// Where the copy is cut, with the turn it goes on from. Read again when a
/// turn began or ended meanwhile: its first words would pass for a reply.
async fn cut(
    deps: &Deps,
    session: &SessionClient,
    id: &str,
    wanted: Option<&str>,
) -> Result<(Option<Base>, End), HarnessError> {
    let (_, mut unfinished) = state_of(deps, id).await?;
    for _ in 0..3 {
        let reply = reply(session, id, wanted, &unfinished).await?;
        let end = end_of(session, id, &reply).await?;
        let (base, now) = state_of(deps, id).await?;
        if now == unfinished {
            let whole = end.whole && now.running.is_none();
            return Ok((base, End { whole, ..end }));
        }
        unfinished = now;
    }
    Err(still_answering(id))
}

async fn state_of(deps: &Deps, id: &str) -> Result<(Option<Base>, Unfinished), HarnessError> {
    let (route, stored) = resolve_route(deps, None, Some(id)).await?;
    if let Route::Foreign(target) = &route
        && !target.fork
    {
        return Err(HarnessError::rejected(
            "unsupported_by_harness",
            format!(
                "{} can't go on from an earlier message, so its chats can't be forked yet.",
                target.name
            ),
            json!({ "harness": target.harness, "what": "fork" }),
        ));
    }
    let base = Base::of(deps, id, route, stored).await?;
    let unfinished = Unfinished::of(deps, id, base.as_ref()).await?;
    Ok((base, unfinished))
}

fn still_answering(id: &str) -> HarnessError {
    refused(
        "still_answering",
        "This reply isn't finished yet. Fork from an earlier one, or wait for it.",
        id,
    )
}

async fn record_of(session: &SessionClient, id: &str) -> Result<Option<Value>, HarnessError> {
    let mut answer = session
        .call_raw("session::get", json!({ "session_id": id }))
        .await?;
    Ok(Some(answer["meta"].take()).filter(|meta| !meta.is_null()))
}

fn question_waits(id: &str) -> HarnessError {
    refused(
        "question_waits",
        "A question before this reply still waits for an answer. Answer it first, or fork from an earlier reply.",
        id,
    )
}

/// The reply a copy ends with: `wanted`, else the last one with nothing
/// unfinished before it.
async fn reply(
    session: &SessionClient,
    id: &str,
    wanted: Option<&str>,
    unfinished: &Unfinished,
) -> Result<String, HarnessError> {
    // The cards not passed yet on the way up.
    let mut cards: Vec<&str> = unfinished.asking.iter().map(String::as_str).collect();
    let mut found: Option<String> = None;
    let mut before: Option<String> = None;
    let mut at_the_top = false;
    for _ in 0..PAGES {
        let mut page = json!({ "session_id": id, "limit": 50, "include_custom": false,
                               "include_image_data": false });
        if let Some(before) = &before {
            page["before_entry_id"] = json!(before);
        }
        let page = session.call_raw("session::messages-tail", page).await?;
        let entries: Vec<&Value> = page["messages"].as_array().into_iter().flatten().collect();
        for entry in entries.iter().rev() {
            let entry_id = entry["entry_id"].as_str().unwrap_or_default();
            let named = wanted == Some(entry_id);
            cards.retain(|turn| !is_of(turn, entry));
            let asks = unfinished.asking.iter().any(|turn| is_of(turn, entry));
            let runs = unfinished
                .running
                .as_ref()
                .is_some_and(|turn| is_of(turn, entry));
            if asks || runs {
                // Nothing after it can be the end of a copy.
                if named || (wanted.is_some() && found.is_some()) {
                    return Err(if asks {
                        question_waits(id)
                    } else {
                        still_answering(id)
                    });
                }
                found = None;
                continue;
            }
            // A card for the person alone is no reply: no agent knows of it.
            let is_reply = entry["message"]["role"] == "assistant" && !is_person_only(entry);
            if named && !is_reply {
                return Err(refused(
                    "cannot_fork",
                    "A fork ends with a reply, and this is none.",
                    id,
                ));
            }
            if named || (wanted.is_none() && is_reply && found.is_none()) {
                found = Some(entry_id.to_string());
            }
        }
        // A card further up would still wait in the copy.
        if cards.is_empty()
            && let Some(found) = found
        {
            return Ok(found);
        }
        let oldest = entries.first().and_then(|entry| entry["entry_id"].as_str());
        match oldest {
            Some(oldest) if before.as_deref() != Some(oldest) => before = Some(oldest.to_string()),
            _ => {
                at_the_top = true;
                break;
            }
        }
    }
    match (found, wanted) {
        // The card isn't in the chat as it is now, so it can't come along.
        (Some(found), _) if at_the_top => Ok(found),
        (Some(_), _) => Err(question_waits(id)),
        (None, Some(_)) => Err(side_chat::not_found(&format!("that reply in session {id}"))),
        (None, None) => Err(refused(
            "nothing_to_fork",
            "There is no reply to fork from yet.",
            id,
        )),
    }
}

/// The last result of the calls `reply` made, else `reply`: a turn that was
/// stopped or failed ends with them, and without them the copy would hold
/// calls nothing answered.
async fn end_of(session: &SessionClient, id: &str, reply: &str) -> Result<End, HarnessError> {
    // An agent can speak after its turn, with nothing running: what it still writes
    // is longer there than in the copy.
    let written = session
        .call_raw(
            "session::get-message",
            json!({ "session_id": id, "entry_id": reply, "include_image_data": false }),
        )
        .await?;
    let written = written["entry"]["message"]["streaming"] != true;
    let (mut last, mut seen) = (reply.to_string(), reply.to_string());
    for _ in 0..PAGES {
        // Whole entries: the short form leaves out whom an entry is for.
        let page = session
            .call_raw(
                "session::messages",
                json!({ "session_id": id, "after_entry_id": seen, "limit": 20,
                        "include_custom": false, "include_image_data": false }),
            )
            .await?;
        let entries: Vec<&Value> = page["messages"].as_array().into_iter().flatten().collect();
        // A session-manager that predates it may list records too.
        let counts = |entry: &&&Value| !entry["message"].is_null() && !is_person_only(entry);
        for entry in entries.iter().filter(counts) {
            if entry["message"]["role"] != "function_result" {
                let whole = false;
                return Ok(End {
                    entry_id: last,
                    whole,
                });
            }
            last = entry["entry_id"].as_str().unwrap_or(&last).to_string();
        }
        match entries.last().and_then(|entry| entry["entry_id"].as_str()) {
            Some(newest) if newest != seen => seen = newest.to_string(),
            _ => break,
        }
    }
    Ok(End {
        entry_id: last,
        whole: written,
    })
}

/// Make the copied session a chat of its own that can go on; its record.
async fn ready(
    deps: &Deps,
    session: &SessionClient,
    original: &SessionSummary,
    base: Option<&Base>,
    copy: &str,
    end: &End,
    provisional: bool,
) -> Result<Value, HarnessError> {
    let mut patch = MetaPatch {
        description: Some(String::new()),
        ..MetaPatch::default()
    };
    match base {
        Some(Base::Iii(last)) => {
            // A chat of the person's, not one more level below a parent.
            let last = TurnRecord {
                depth: 0,
                ..TurnRecord::clone(last)
            };
            side_chat::seed_turn(deps, &last, copy, &end.entry_id).await?;
            // It says of itself that it only reads, as a side chat does.
            let said = original.meta_str(side_chat::HELD_TO_READS);
            if last.options.keeps_to_folder() && said == Some(original.session_id.as_str()) {
                patch
                    .set
                    .insert(side_chat::HELD_TO_READS.into(), json!(copy));
            }
        }
        Some(Base::Foreign { target, last }) => {
            if let Some(last) = last {
                ext_turn::seed_copy(deps, last, copy).await?;
            }
            let mut known = json!({ "entry_id": end.entry_id });
            if let Some(turn_id) = base.and_then(Base::last_turn).filter(|_| end.whole) {
                known["last_turn_id"] = json!(turn_id);
            }
            side_chat::fork_in_worker(deps, target, &original.session_id, copy, known).await?;
            // The agent may name it; iii would name it after its first
            // message, which is the original's.
            if provisional {
                patch.set.insert("title_by".into(), json!(titles::CLIENT));
            }
        }
        None => {}
    }
    patch.unset = side_chat::SPAWN_LINK_KEYS
        .iter()
        .chain(side_chat::OWN_NAME_KEYS.iter())
        .chain(SIDE_CHAT_KEYS.iter())
        .chain(ITS_OWN_KEYS.iter())
        .filter(|key| !patch.set.contains_key(**key))
        .map(|key| key.to_string())
        .collect();
    session.patch_meta(copy, &patch).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_named_after_its_original_and_counted() {
        for (title, copy) in [
            ("Webhook retries", "Webhook retries (fork)"),
            ("Webhook retries (fork)", "Webhook retries (fork 2)"),
            ("Webhook retries (fork 9)", "Webhook retries (fork 10)"),
            ("Eat (fork and knife)", "Eat (fork and knife) (fork)"),
            ("Eat (fork 2", "Eat (fork 2 (fork)"),
            ("  ", "Fork"),
        ] {
            assert_eq!(title_of_copy(title), copy);
        }
    }

    #[test]
    fn an_entry_of_the_running_turn_is_known_by_its_id() {
        assert!(wrote(Some("t_1"), "e_t_1_0_assistant"));
        assert!(!wrote(Some("t_1"), "e_t_10_0_assistant"));
        assert!(!wrote(Some("t_1"), "e_u1"));
        assert!(!wrote(None, "e_t_1_0_assistant"));
    }

    #[test]
    fn what_an_entry_says_of_its_turn_counts_before_its_id() {
        let entry = |id: &str, origin: Value| json!({ "entry_id": id, "origin": origin });
        let by_id = entry("e_t_1_0_assistant", Value::Null);
        assert!(is_of("t_1", &by_id));
        assert!(!is_of("t_2", &by_id));
        let says = entry("e_t_1_0_assistant", json!({ "turn_id": "t_2" }));
        assert!(!is_of("t_1", &says));
        assert!(is_of("t_2", &says));
        assert!(is_of("t_3", &entry("cc_1", json!({ "turn_id": "t_3" }))));
        for none in [json!({ "turn_id": "" }), json!({ "turn_id": 7 }), json!({})] {
            assert!(is_of("t_1", &entry("e_t_1_0_assistant", none)));
        }
    }
}
