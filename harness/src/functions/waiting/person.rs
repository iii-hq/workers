//! `harness::waiting::needs-person`: an agent says that what its chat waits for needs the
//! person, and what for. The chat is then one that needs them, and not one at work.
//!
//! The mark is a line of text on something the chat already waits for. It goes with that,
//! and when the person writes. It carries nothing to press or to type into: a call that
//! needs a yes goes to the approval gate, a question is `harness::ask`'s, and a secret has
//! its private card.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

use super::{End, Entry, Kind, Part, State, last_turn, read_list};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::needs_you::{self, Need};
use crate::types::message::AgentMessage;

pub const NEEDS_PERSON_ID: &str = "harness::waiting::needs-person";
pub const NEEDS_PERSON_DESC: &str = "Say that what this conversation waits for can only go on \
     once the person does something: wake their computer, plug in a phone, approve a sign-in in \
     their browser. Call it before you end your turn. `what` is what they have to do, in a few \
     words, as they read it in their chat list: \"Wake the Mac\". It needs something you already \
     wait for (an observer, a timer, a background command), named in `ids` or, without `ids`, all \
     of it, and goes away with that, and when the person writes. `waiting: false` takes it back. \
     Not for a yes to a call (make the call), a question (harness::ask) or a secret. Outside a \
     turn, pass `session_id`.";

pub(crate) const SCOPE: &str = "harness_needs_person";
const MAX_CHARS: usize = 80;
const MAX_IDS: usize = 20;
/// What ended may be what wakes the agent: its turn has begun by then, and can say it again.
const WAKES_WITHIN: Duration = Duration::from_secs(3);
/// A mark whose entries nobody could look at for this long is taken for over: better a chat
/// that says only "Waiting" than one that calls the person for good.
const UNREAD_AT_MOST: Duration = Duration::from_secs(10 * 60);
/// How long until the stored marks are read again when they could not be.
const RESTORE_AGAIN: Duration = Duration::from_secs(60);

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct NeedsPersonRequest {
    /// The conversation it is said in. A turn supplies its own.
    #[serde(default)]
    pub session_id: Option<String>,
    /// What the person has to do: one line, at most 80 characters, no link.
    #[serde(default)]
    #[schemars(length(max = 80))]
    pub what: Option<String>,
    /// What waits for it: the id of an observer, a job, or a background command. Omitted:
    /// everything this conversation waits for now.
    #[serde(default)]
    #[schemars(length(max = 20))]
    pub ids: Vec<String>,
    /// `false`: nobody has to do anything any more.
    #[serde(default)]
    pub waiting: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NeedsPersonResponse {
    /// Whether the conversation is shown as one that needs the person.
    pub waiting: bool,
    /// The ids it hangs on.
    pub matched: Vec<String>,
    /// The ids this conversation doesn't wait for.
    pub unmatched: Vec<String>,
}

/// The mark as it is stored, one per conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    pub session_id: String,
    pub what: String,
    /// The entries of the waiting list it hangs on.
    pub entries: Vec<String>,
    /// Those of them that go on after they woke the agent.
    #[serde(default)]
    pub standing: Vec<String>,
    /// The same entries by what wakes the agent.
    #[serde(default)]
    pub hooks: Vec<Hook>,
    #[serde(default)]
    pub need: Need,
    /// Since when it has been said in these words, and when it was last said.
    pub since_ms: i64,
    #[serde(default)]
    pub said_at_ms: i64,
}

/// What an entry wakes the agent by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Hook {
    /// The entry of its observer; without one, its own.
    pub by: String,
    pub wakes: Wakes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Wakes {
    Once,
    /// A timer or a schedule: that the time has come says nothing about the person.
    Clock,
    Again,
}

pub async fn needs_person(
    deps: &Deps,
    req: NeedsPersonRequest,
) -> Result<NeedsPersonResponse, HarnessError> {
    let Some(session_id) = req.session_id.filter(|id| !id.is_empty()) else {
        return Err(HarnessError::InvalidRequest(format!(
            "{NEEDS_PERSON_ID} outside a turn needs `session_id`: pass the conversation it is \
             said in"
        )));
    };
    if deps.session().await.stored(&session_id).await?.is_none() {
        return Err(HarnessError::InvalidRequest(format!(
            "session `{session_id}` does not exist"
        )));
    }
    if req.waiting == Some(false) {
        clear(deps, &session_id, None).await?;
        return Ok(NeedsPersonResponse {
            waiting: false,
            matched: Vec::new(),
            unmatched: Vec::new(),
        });
    }
    let what = words(req.what.as_deref().unwrap_or_default())?;
    if req.ids.len() > MAX_IDS {
        return Err(HarnessError::InvalidRequest(format!(
            "at most {MAX_IDS} ids"
        )));
    }
    // From here on: what the person writes while the list is read takes the mark away.
    let id = needs_you::person_item_id(&session_id);
    let _guard = deps.needs_you.guard(&id).await;
    let listed = Box::pin(read_list(deps, &session_id, false)).await?;
    let Hung {
        entries,
        standing,
        hooks,
        matched,
        unmatched,
    } = hangs_on(&listed.items, &req.ids);
    if entries.is_empty() {
        let unread = !listed.unknown.is_empty();
        let (code, message) = if unread {
            (
                "unread",
                "Not all of what this conversation waits for could be read. Try once more; if it \
                 stays so, say in your message what the person has to do.",
            )
        } else {
            (
                "nothing_waits",
                "This conversation doesn't wait for anything of that, so nothing would bring you \
                 back. Observe what tells you that it's done and call this again, end your turn \
                 with a message instead, or ask with harness::ask.",
            )
        };
        return Err(HarnessError::rejected(
            code,
            message,
            json!({ "unmatched": unmatched, "unknown": listed.unknown }),
        ));
    }
    let before = read(deps, &session_id).await?;
    let now = AgentMessage::now_ms();
    let (since_ms, need) = match before {
        Some(before) if before.what == what => (before.since_ms, before.need),
        Some(before) => {
            // Unread, nobody can say what fired.
            let turn = last_turn(deps, &session_id).await.ok().flatten();
            let fired = turn.map(|turn| turn.fired).unwrap_or_default();
            (now, need_after(&before, &hooks, &fired, now))
        }
        None => (now, Need::new(now)),
    };
    let mark = Mark {
        since_ms,
        need,
        said_at_ms: now,
        session_id: session_id.clone(),
        what,
        entries,
        standing,
        hooks,
    };
    let value = serde_json::to_value(&mark).map_err(|e| HarnessError::State(e.to_string()))?;
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_set(&deps.iii, SCOPE, &session_id, value, timeout).await?;
    needs_you::set_person(deps, &session_id, Some(&mark)).await;
    Ok(NeedsPersonResponse {
        waiting: true,
        matched,
        unmatched,
    })
}

/// `what` as the person will read it, or why it can't be said here.
fn words(what: &str) -> Result<String, HarnessError> {
    let refused = |code: &str, message: &str| Err(HarnessError::rejected(code, message, json!({})));
    let what = what.trim();
    if what.is_empty() || what.chars().count() > MAX_CHARS || what.chars().any(char::is_control) {
        return refused(
            "invalid_what",
            "`what` is one line of 1 to 80 characters: what the person has to do.",
        );
    }
    let lower = what.to_lowercase();
    if lower.contains("://") || lower.contains("www.") {
        return refused(
            "invalid_what",
            "Put the link in your message. `what` only says what to do.",
        );
    }
    const SECRETS: [&str; 10] = [
        "password",
        "passphrase",
        "passcode",
        "api key",
        "api-key",
        "apikey",
        "private key",
        "credential",
        "secret",
        "token",
    ];
    if SECRETS.iter().any(|secret| lower.contains(secret)) {
        return refused(
            "use_secret_card",
            "This can't ask for a secret, and none belongs in a chat. Ask for it with the private \
             card, or say what the person has to do without naming it.",
        );
    }
    const ALLOWS: [&str; 6] = [
        "approve",
        "allow",
        "permit",
        "authorize",
        "authorise",
        "grant",
    ];
    let first = lower.split_whitespace().next().unwrap_or_default();
    let elsewhere = [" in ", " on ", " at "].iter().any(|at| lower.contains(at));
    if ALLOWS.contains(&first) && !elsewhere {
        return refused(
            "use_approval",
            "This can't ask for a yes. Make the call, and the person is asked if it needs one, or \
             ask with harness::ask. If they have to allow something in another program, say \
             where: \"Approve the sign-in in your browser\".",
        );
    }
    Ok(what.to_string())
}

/// What a mark hangs on, and which of the agent's ids named it.
#[derive(Debug, Default, PartialEq)]
struct Hung {
    entries: Vec<String>,
    standing: Vec<String>,
    hooks: Vec<Hook>,
    matched: Vec<String>,
    unmatched: Vec<String>,
}

/// Whether the agent hears of it when `entry` ends or fires.
fn wakes(entry: &Entry) -> bool {
    match entry.kind {
        Kind::Observer | Kind::Timer | Kind::Monitor => true,
        // A sign-in listens on a port too. iii's own job that nobody waits for would end
        // without a word to the agent; another harness tells its agent of each.
        Kind::Command | Kind::Server => {
            entry.state != State::Running || matches!(entry.end, Some(End::Background { .. }))
        }
        _ => false,
    }
}

/// The entries of `items` that wake the agent: those `ids` name, or without any all that is
/// waited for, else what goes on waking it.
fn hangs_on(items: &[Entry], ids: &[String]) -> Hung {
    let named = |entry: &Entry, id: &str| {
        let is = |own: &str| {
            let short = own.split_once(':').map_or(own, |(_, short)| short);
            own == id || short == id || short.rsplit('/').next() == Some(id)
        };
        is(&entry.id) || entry.observer.as_deref().is_some_and(is)
    };
    let can: Vec<&Entry> = items.iter().filter(|entry| wakes(entry)).collect();
    let (matched, unmatched): (Vec<String>, Vec<String>) = ids
        .iter()
        .cloned()
        .partition(|id| can.iter().any(|entry| named(entry, id)));
    let mut on: Vec<&Entry> = can.clone();
    if ids.is_empty() {
        on.retain(|entry| entry.state != State::Running);
        if on.is_empty() {
            // Not a dev server: it would hang on that for good.
            on = can;
            on.retain(|entry| entry.kind != Kind::Server);
        }
    } else {
        on.retain(|entry| matched.iter().any(|id| named(entry, id)));
    }
    let of = |entries: &[&Entry]| entries.iter().map(|entry| entry.id.clone()).collect();
    let goes_on = |entry: &&Entry| {
        entry.state == State::Running
            && matches!(entry.kind, Kind::Observer | Kind::Timer | Kind::Monitor)
    };
    let standing: Vec<&Entry> = on.iter().copied().filter(goes_on).collect();
    let entries: Vec<String> = of(&on);
    let hook = |entry: &&Entry| Hook {
        by: entry.observer.as_ref().unwrap_or(&entry.id).clone(),
        wakes: if entry.by_clock {
            Wakes::Clock
        } else if goes_on(entry) {
            Wakes::Again
        } else {
            Wakes::Once
        },
    };
    Hung {
        standing: of(&standing),
        hooks: on.iter().map(hook).collect(),
        matched: if ids.is_empty() {
            entries.clone()
        } else {
            matched
        },
        unmatched,
        entries,
    }
}

/// Which need it is once the agent says other words than `before` and hangs them on `hooks`,
/// in a turn that took the events of `fired`. In that turn `before` still stands.
///
/// On the same as before, or on less of it, they are other words. It is the next one when
/// what the last one waited for has come. Else nobody can say: a timer ran out, an observer
/// expired or was swapped, or something else came and the last one still waits.
fn need_after(before: &Mark, hooks: &[Hook], fired: &[String], now: i64) -> Need {
    let is_in = |hooks: &[Hook], hook: &Hook| hooks.iter().any(|other| other.by == hook.by);
    let maybe = Need {
        maybe_ms: now,
        ..before.need
    };
    if before.hooks.is_empty() {
        // Written by a harness that didn't keep them.
        return maybe;
    }
    if hooks.iter().all(|hook| is_in(&before.hooks, hook)) {
        return before.need;
    }
    let mut dropped = before.hooks.iter().filter(|hook| !is_in(hooks, hook));
    let has_come = dropped.clone().any(|hook| {
        let id = hook.by.strip_prefix("observer:");
        hook.wakes != Wakes::Clock && id.is_some_and(|id| fired.iter().any(|by| by == id))
    });
    let mut kept = before.hooks.iter().filter(|hook| is_in(hooks, hook));
    let still_waits = kept.any(|hook| hook.wakes == Wakes::Once);
    match (has_come, still_waits) {
        (true, false) => Need::new(now),
        (true, true) => maybe,
        (false, true) => before.need,
        (false, false) if dropped.next().is_some() => maybe,
        (false, false) => before.need,
    }
}

async fn read(deps: &Deps, session_id: &str) -> Result<Option<Mark>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    // Unreadable is as good as gone: only an agent's own words are lost.
    Ok(serde_json::from_value(value).ok())
}

/// The mark goes: the agent took it back, the person wrote, the chat is deleted, or `only`,
/// the mark that was looked at, is over. Said again meanwhile, it is another one.
pub(crate) async fn clear(
    deps: &Deps,
    session_id: &str,
    only: Option<&Mark>,
) -> Result<(), HarnessError> {
    let id = needs_you::person_item_id(session_id);
    let _guard = deps.needs_you.guard(&id).await;
    let shown = deps.needs_you.get(&id).is_some();
    if !shown && deps.needs_you.are_marks_read() {
        return Ok(());
    }
    // Before the stored ones are read back, one can be there that nobody sees yet.
    if !shown || only.is_some() {
        let stored = read(deps, session_id).await?;
        if stored.is_none() || only.is_some_and(|only| stored.as_ref() != Some(only)) {
            return Ok(());
        }
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await?;
    needs_you::set_person(deps, session_id, None).await;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Stands,
    Over,
    /// Nobody could say.
    Unread,
}

/// Whether what `mark` hangs on is still waited for.
async fn look(deps: &Deps, mark: &Mark) -> Look {
    let Ok(turn) = last_turn(deps, &mark.session_id).await else {
        return Look::Unread;
    };
    // A turn that runs can say it again.
    if turn.as_ref().is_some_and(|turn| turn.runs) {
        return Look::Stands;
    }
    let Ok(listed) = Box::pin(read_list(deps, &mark.session_id, false)).await else {
        return Look::Unread;
    };
    let woke_since = turn.is_some_and(|turn| turn.began_at > mark.said_at_ms);
    judge(mark, &listed.items, &listed.unknown, woke_since)
}

/// `woke_since`: a turn began after the mark was said, and has ended without saying it.
fn judge(mark: &Mark, items: &[Entry], unknown: &[Part], woke_since: bool) -> Look {
    let listed = |id: &String| {
        let is = |entry: &&Entry| entry.id == *id || entry.observer.as_ref() == Some(id);
        items.iter().find(is)
    };
    // A job whose observer is gone runs on, and wakes nobody any more.
    let is_there = |id: &&String| listed(id).is_some_and(wakes);
    let there: Vec<&String> = mark.entries.iter().filter(is_there).collect();
    if there.iter().any(|id| !mark.standing.contains(*id)) {
        return Look::Stands;
    }
    if !there.is_empty() {
        // It woke the agent, which had nothing more to say of it.
        return if woke_since { Look::Over } else { Look::Stands };
    }
    let may_be_there = |id: &String| match listed(id) {
        Some(_) => unknown.contains(&Part::Observers),
        None => unknown.iter().any(|part| part.holds(id)),
    };
    if mark.entries.iter().any(may_be_there) {
        Look::Unread
    } else {
        Look::Over
    }
}

/// Looks at a mark each time its conversation rings, and takes it away once what it hangs
/// on is over.
async fn follow(deps: Deps, mut rings: UnboundedReceiver<String>) {
    let unread: Arc<Mutex<HashMap<String, Instant>>> = Arc::default();
    while let Some(session_id) = rings.recv().await {
        if deps
            .needs_you
            .get(&needs_you::person_item_id(&session_id))
            .is_none()
        {
            continue;
        }
        let (deps, unread) = (deps.clone(), unread.clone());
        tokio::spawn(async move {
            if let Err(error) = settle(&deps, &session_id, &unread).await {
                tracing::warn!(session_id, %error, "could not see whether a chat still needs the person");
            }
        });
    }
}

async fn settle(
    deps: &Deps,
    session_id: &str,
    unread: &Mutex<HashMap<String, Instant>>,
) -> Result<(), HarnessError> {
    let unread = || unread.lock().unwrap_or_else(|p| p.into_inner());
    let Some(mark) = read(deps, session_id).await? else {
        // Taken away, though the answer to that was lost.
        return show(deps, session_id).await;
    };
    let over = match look(deps, &mark).await {
        Look::Stands => {
            if !deps
                .needs_you
                .is_placed(&needs_you::person_item_id(session_id))
            {
                show(deps, session_id).await?;
            }
            false
        }
        Look::Over => {
            tokio::time::sleep(WAKES_WITHIN).await;
            look(deps, &mark).await == Look::Over
        }
        Look::Unread => {
            let since = *unread()
                .entry(session_id.to_string())
                .or_insert_with(Instant::now);
            if since.elapsed() < UNREAD_AT_MOST {
                return Ok(());
            }
            true
        }
    };
    unread().remove(session_id);
    if over {
        clear(deps, session_id, Some(&mark)).await?;
    }
    Ok(())
}

/// Looks at every mark again: not each end of a wait rings.
pub(crate) fn look_at_all(deps: &Deps) {
    let all = deps.needs_you.list(&needs_you::ListRequest::default());
    for item in all.items {
        if item.kind == needs_you::ItemKind::Action {
            deps.events.tell_waiting([&*item.session_id]);
        }
    }
}

/// Shows the marks of a harness that was away, and follows them and new ones from now on.
pub fn start(deps: &Deps) {
    let rings = deps.events.follow_waiting();
    tokio::spawn(follow(deps.clone(), rings));
    let deps = deps.clone();
    tokio::spawn(async move {
        while let Err(error) = restore(&deps).await {
            tracing::warn!(%error, "could not read which chats need the person");
            tokio::time::sleep(RESTORE_AGAIN).await;
        }
        deps.needs_you.marks_are_read();
        // One that went meanwhile is settled only now.
        crate::notices::waits_changed(&deps);
        look_at_all(&deps);
    });
}

async fn restore(deps: &Deps) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let stored: Value = crate::state::state_list(&deps.iii, SCOPE, timeout).await?;
    for mark in crate::state::parse_list::<Mark>(&stored) {
        show(deps, &mark.session_id).await?;
    }
    Ok(())
}

/// Shows the mark as it is stored now, or that there is none.
async fn show(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let id = needs_you::person_item_id(session_id);
    let _guard = deps.needs_you.guard(&id).await;
    let mark = read(deps, session_id).await?;
    needs_you::set_person(deps, session_id, mark.as_ref()).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: Kind, state: State) -> Entry {
        Entry::new(id.into(), kind, state, None)
    }

    fn code(what: &str) -> Option<String> {
        words(what)
            .err()
            .map(|error| error.rejected_code().unwrap())
    }

    // Prevents: a line in the chat list that asks for a yes or a password.
    #[test]
    fn it_says_what_to_do_and_asks_for_nothing_else() {
        for fine in [
            "Wake the Mac",
            "Approve the sign-in in your browser",
            "Allow USB debugging on the phone",
            "Das Handy anstecken",
        ] {
            assert_eq!(words(&format!(" {fine} ")).unwrap(), fine);
        }
        for (what, why) in [
            ("Approve this", "use_approval"),
            ("Allow the deploy", "use_approval"),
            ("Paste the API key", "use_secret_card"),
            ("Tell me your password", "use_secret_card"),
            ("Open https://example.com", "invalid_what"),
            ("Wake the Mac\nand the phone", "invalid_what"),
            ("  ", "invalid_what"),
        ] {
            assert_eq!(code(what).as_deref(), Some(why), "{what}");
        }
        assert_eq!(code(&"x".repeat(81)).as_deref(), Some("invalid_what"));
    }

    // Prevents: a chat that says it needs somebody although nothing would ever go on, a sign-in
    // that is refused because it listens on a port, and a sub-agent taken for what the person
    // has to end.
    #[test]
    fn it_hangs_on_what_wakes_the_agent() {
        let job = Entry {
            observer: Some("observer:o1".into()),
            ..entry("command:build", Kind::Command, State::Waiting)
        };
        let sign_in = Entry {
            observer: Some("observer:o4".into()),
            ..entry("command:login", Kind::Server, State::Waiting)
        };
        let theirs = Entry {
            end: Some(End::Background {
                harness: "claude-code".into(),
                id: "b1".into(),
            }),
            ..entry("command:b1", Kind::Server, State::Running)
        };
        let standing = entry("observer:o3", Kind::Observer, State::Running);
        let items = [
            job,
            sign_in,
            theirs,
            entry("command:other/idle", Kind::Command, State::Running),
            entry("command:dev", Kind::Server, State::Running),
            entry("agent:a", Kind::Subagent, State::Waiting),
            Entry {
                by_clock: true,
                ..entry("observer:o2", Kind::Timer, State::Waiting)
            },
            standing.clone(),
        ];
        let on = |ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            let hung = hangs_on(&items, &ids);
            (hung.entries.join(" "), hung.unmatched.join(" "))
        };
        let none = String::new;
        assert_eq!(
            on(&[]),
            ("command:build command:login observer:o2".into(), none())
        );
        // An observer on a job's end stands behind the job.
        assert_eq!(
            on(&["o1", "o4", "b1"]).0,
            "command:build command:login command:b1"
        );
        assert_eq!(
            on(&["build", "gone"]),
            ("command:build".into(), "gone".into())
        );
        for not in ["idle", "dev", "a"] {
            assert_eq!(on(&[not]), (none(), not.into()));
        }
        // By what wakes the agent, whatever name the entry has.
        let hooks = hangs_on(&items, &["build".into(), "o2".into(), "o3".into()]).hooks;
        let hooks: Vec<_> = hooks.iter().map(|hook| (&*hook.by, hook.wakes)).collect();
        assert_eq!(
            hooks,
            [
                ("observer:o1", Wakes::Once),
                ("observer:o2", Wakes::Clock),
                ("observer:o3", Wakes::Again),
            ]
        );
        // Only a standing one: it wakes the agent again and again.
        let hung = hangs_on(std::slice::from_ref(&standing), &[]);
        assert_eq!(
            (hung.entries.clone(), hung.standing),
            (vec![standing.id], hung.entries)
        );
        assert_eq!(hangs_on(&[], &[]), Hung::default());
        // A dev server alone: Claude Code would tell its agent of the end that never comes.
        let server = Entry {
            end: Some(End::Background {
                harness: "claude-code".into(),
                id: "b2".into(),
            }),
            ..entry("command:b2", Kind::Server, State::Running)
        };
        assert_eq!(hangs_on(&[server], &[]), Hung::default());
    }

    // Prevents: a chat that calls the person for good, and one that stops too early.
    #[test]
    fn it_goes_with_what_it_hangs_on() {
        let mark = |entries: &[&str], standing: &[&str]| Mark {
            session_id: "s".into(),
            what: "Wake the Mac".into(),
            entries: entries.iter().map(|id| id.to_string()).collect(),
            standing: standing.iter().map(|id| id.to_string()).collect(),
            hooks: Vec::new(),
            need: Need::default(),
            since_ms: 1,
            said_at_ms: 1,
        };
        let items = [
            Entry {
                observer: Some("observer:o1".into()),
                ..entry("command:build", Kind::Command, State::Waiting)
            },
            entry("observer:every", Kind::Observer, State::Running),
        ];
        let once = mark(&["observer:gone", "command:build"], &[]);
        for woke in [false, true] {
            assert_eq!(judge(&once, &items, &[], woke), Look::Stands);
        }
        // Read without the shell first, it stood under its observer's name.
        assert_eq!(
            judge(&mark(&["observer:o1"], &[]), &items, &[], true),
            Look::Stands
        );
        let every = mark(&["observer:every"], &["observer:every"]);
        assert_eq!(judge(&every, &items, &[], false), Look::Stands);
        assert_eq!(judge(&every, &items, &[], true), Look::Over);
        let gone = mark(&["command:x"], &[]);
        assert_eq!(judge(&gone, &items, &[Part::Observers], false), Look::Over);
        assert_eq!(judge(&gone, &items, &[Part::Commands], false), Look::Unread);
        // The job runs on, but its observer is gone: it wakes nobody.
        let left = [entry("command:build", Kind::Command, State::Running)];
        let build = mark(&["command:build"], &[]);
        assert_eq!(judge(&build, &left, &[], false), Look::Over);
        assert_eq!(
            judge(&build, &left, &[Part::Observers], false),
            Look::Unread
        );
    }

    // Prevents: "Plug in the phone" that nobody hears because "Wake the Mac" was there a
    // moment ago, and an agent that rings by finding other words.
    #[test]
    fn it_is_the_next_need_once_what_the_last_one_waited_for_came() {
        let hooks = |of: &[(&str, Wakes)]| -> Vec<Hook> {
            let hook = |&(id, wakes): &(&str, Wakes)| Hook {
                by: format!("observer:{id}"),
                wakes,
            };
            of.iter().map(hook).collect()
        };
        let first = Need {
            since_ms: 1,
            maybe_ms: 2,
        };
        let after = |before: &[(&str, Wakes)], now_on: &[(&str, Wakes)], fired: &[&str]| {
            let before = Mark {
                session_id: "s".into(),
                what: "Wake the Mac".into(),
                entries: Vec::new(),
                standing: Vec::new(),
                hooks: hooks(before),
                need: first,
                since_ms: 1,
                said_at_ms: 1,
            };
            let fired: Vec<String> = fired.iter().map(|id| id.to_string()).collect();
            need_after(&before, &hooks(now_on), &fired, 9)
        };
        let next = Need::new(9);
        let maybe = Need {
            maybe_ms: 9,
            ..first
        };
        let mac = ("mac", Wakes::Once);
        let phone = ("phone", Wakes::Once);
        let build = ("build", Wakes::Once);
        let timer = ("timer", Wakes::Clock);
        let later = ("later", Wakes::Clock);
        let every = ("every", Wakes::Again);
        assert_eq!(after(&[mac], &[phone], &["mac"]), next);
        assert_eq!(after(&[mac, timer], &[timer, phone], &["mac"]), next);
        assert_eq!(after(&[mac, every], &[every, phone], &["mac"]), next);
        // It expired, or the agent took it away. A timer ran out, and is set again.
        assert_eq!(after(&[mac], &[phone], &[]), maybe);
        assert_eq!(after(&[timer], &[later], &["timer"]), maybe);
        assert_eq!(after(&[], &[phone], &["mac"]), maybe);
        // A build is done, and the Mac still sleeps.
        assert_eq!(after(&[mac, build], &[mac, phone], &["build"]), maybe);
        assert_eq!(after(&[mac, timer], &[mac, later], &["timer"]), first);
        // On the same, on more of it and on less.
        for now_on in [&[mac][..], &[mac, phone], &[timer]] {
            assert_eq!(after(&[mac, timer], now_on, &["mac"]), first);
        }
    }
}
