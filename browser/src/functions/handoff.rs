//! `browser::handoff` and `browser::handoff::confirm`: how an agent waits for a
//! person. It asks them for a step only a human can do (CAPTCHA, 2FA, payment),
//! or waits until a page they took is its again. The request outlives the call,
//! so an agent whose call gave up goes on waiting with another one, and the
//! person's button is still there. A headless tab is seen only through a viewer,
//! which shows the request beside the page and answers with a confirm call. A tab
//! with a window of its own also gets an in-page banner, whose button reports
//! itself through a CDP binding (`Runtime.addBinding` + `Runtime.bindingCalled`).

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::timeout;

use super::{get_session, get_tab, in_page_confirm, no_tab};
use crate::caller::Caller;
use crate::field::ask::Went;
use crate::holder::{Ended, How, Place, Who, words};
use crate::session::{Session, Sessions, now_ms};

/// The page-global function (`Runtime.addBinding`) the continue control
/// calls with its handoff id; each call arrives as `Runtime.bindingCalled`.
pub const BINDING: &str = "__iiiHandoffDone";

/// How long a call waits: less than `iii call` and the SDKs do for an answer
/// (30 s), and at most a little less than the harness (300 s).
pub const DEFAULT_WAIT_MS: u64 = 25_000;
pub const MAX_WAIT_MS: u64 = 280_000;

/// The words on the confirm button when the caller names none.
pub const DEFAULT_CONFIRM_LABEL: &str = "Continue";

/// The words for the confirm button: the caller's, or the default for none.
pub fn confirm_label(asked: Option<&str>) -> &str {
    match asked.map(str::trim) {
        Some(label) if !label.is_empty() => label,
        _ => DEFAULT_CONFIRM_LABEL,
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HandoffInput {
    pub session_id: String,
    /// What the human must do, in a few words: they read it beside the page, on
    /// a phone too. Leave it out to wait only until the page is yours again.
    #[serde(default)]
    pub instructions: Option<String>,
    /// Go on waiting for what an earlier call returned this for.
    #[serde(default)]
    pub handoff_id: Option<String>,
    /// The words on the button that confirms, e.g. `I'm signed in`. Defaults
    /// to `Continue`.
    #[serde(default)]
    pub confirm_label: Option<String>,
    /// Return `via: "timeout"` after this many ms, 25000 unless you say and
    /// 280000 at most. The request stays on their screen: call again with its
    /// `handoff_id` to go on waiting.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HandoffOutput {
    /// True when the human said that it is done, or the page is yours again.
    pub confirmed: bool,
    /// Pass it to the next call to go on waiting for the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
    /// How it ended: `in_page` or `confirm_call` (the human said that it is
    /// done), `given_back` (the page is yours again), `timeout` (not yet), or
    /// `cancelled` (nothing is left to wait for, see `detail`).
    pub via: String,
    /// Where the page is now, so that you can verify the step actually landed
    /// (human acknowledgment is not proof).
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where it was when the person took it, or was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<Place>,
    /// The person who watches used this page too since your last call: see
    /// `detail`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_acted: Option<bool>,
    /// What happened, and what to do next.
    pub detail: String,
}

/// `via`, for how a person's time with a page ended, or a request.
pub fn resolved_via(how: How) -> &'static str {
    match how {
        How::Confirmed => "confirm_call",
        How::InPage => "in_page",
        How::GivenBack | How::Left => "given_back",
        How::Expired => "timeout",
        How::Replaced | How::Closed => "cancelled",
    }
}

/// A handoff still waiting for its human, as `browser::sessions::list` shows
/// it: a viewer that opens after the request reads it here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WaitingHandoff {
    /// Pass this to `browser::handoff::confirm`.
    pub handoff_id: String,
    /// What the human must do.
    pub instructions: String,
    /// The words on the button that confirms.
    pub confirm_label: String,
    /// When it was requested.
    pub timestamp: i64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HandoffConfirmInput {
    /// Confirm a specific request by id. Omit to confirm the oldest one of
    /// `session_id`.
    #[serde(default)]
    pub handoff_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HandoffConfirmOutput {
    /// True when a request matched and is resolved.
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
}

/// JS that mounts the in-page banner; its button reports the click through
/// the [`BINDING`] function. Idempotent per handoff id. `{:?}` renders the
/// id, the binding name, and the texts as valid double-quoted JS string
/// literals, so no manual escaping is needed and injection through a text is
/// not possible.
pub fn banner_script(handoff_id: &str, instructions: &str, confirm_label: &str) -> String {
    format!(
        r#"(() => {{
  const id = {handoff_id:?};
  if (document.getElementById('iii-handoff-' + id)) return;
  const bar = document.createElement('div');
  bar.id = 'iii-handoff-' + id;
  bar.setAttribute('role', 'dialog');
  bar.setAttribute('aria-label', 'Action needed');
  bar.style.cssText = 'position:fixed;top:0;left:0;right:0;z-index:2147483647;'
    + 'background:#1f2937;color:#f9fafb;font:14px system-ui,sans-serif;'
    + 'padding:12px 16px;display:flex;gap:12px;align-items:center;'
    + 'box-shadow:0 2px 8px rgba(0,0,0,.3)';
  const msg = document.createElement('span');
  msg.style.flex = '1';
  msg.textContent = 'Action needed: ' + {instructions:?};
  const btn = document.createElement('button');
  btn.textContent = {confirm_label:?};
  btn.style.cssText = 'background:#10b981;color:#04231a;border:0;border-radius:6px;'
    + 'padding:8px 16px;font-weight:600;cursor:pointer';
  btn.addEventListener('click', () => {{
    const done = window[{BINDING:?}];
    if (typeof done === 'function') done(id);
    bar.remove();
  }});
  bar.appendChild(msg);
  bar.appendChild(btn);
  (document.body || document.documentElement).appendChild(bar);
}})()"#
    )
}

/// Whether a `Runtime.bindingCalled` event is the banner's click for this
/// handoff (another handoff on the same page carries another id).
pub fn is_in_page_confirm(binding: &str, payload: &str, handoff_id: &str) -> bool {
    binding == BINDING && payload == handoff_id
}

/// JS that removes the banner for a handoff id (on confirm-call or timeout).
pub fn remove_script(handoff_id: &str) -> String {
    format!(
        "(() => {{ const el = document.getElementById('iii-handoff-' + {handoff_id:?}); if (el) el.remove(); return true; }})()"
    )
}

/// What a call waited for is over.
enum Over {
    /// A request, or a person's time with the page.
    Ended(Ended),
    /// The tab closed under it. The person may be in a window that it opened.
    Closed,
    /// What the page asked them is no longer theirs to answer, after so many ms.
    Asked(Went, i64),
    /// There was nothing to wait for.
    Free,
    Unknown,
}

/// Wait until no person has the tab, or is asked something by its page. `first`:
/// what it waits for, which it tells of: its own request, or what comes first.
async fn until_it_is_free(sessions: &Sessions, tab: &str, first: &mut Option<String>) -> Over {
    let mut asked_them = None;
    loop {
        let ended = sessions
            .until_holds(|holds| match holds.held(tab) {
                Some(held) => {
                    first.get_or_insert(held.id);
                    None
                }
                None => Some(first.as_ref().and_then(|id| holds.ended(id)).cloned()),
            })
            .await;
        if ended.is_none() && sessions.tab(tab).is_none() {
            return Over::Closed;
        }
        let session = sessions.get(tab);
        let asked = session.and_then(|session| Some((session.asks().theirs(None)?, session)));
        let Some((time, session)) = asked else {
            return match (ended, asked_them) {
                // It was asked for by somebody else, who is told how it went.
                (
                    Some(Ended {
                        how: How::Expired | How::Replaced,
                        ..
                    }),
                    _,
                ) => Over::Free,
                (Some(ended), _) => Over::Ended(ended),
                (None, Some((went, time))) => Over::Asked(went, time),
                (None, None) => Over::Free,
            };
        };
        let since = now_ms() - time.as_millis() as i64;
        let went = session.asks().until_answered().await;
        asked_them = Some((went, now_ms() - since));
    }
}

async fn until_it_ends(sessions: &Sessions, id: &str) -> Over {
    sessions
        .until_holds(|holds| {
            let lasts = holds.is_open(id) || holds.has_taken(id);
            let ended = || holds.ended(id).cloned().map_or(Over::Unknown, Over::Ended);
            (!lasts).then(ended)
        })
        .await
}

/// The page is not the agent's yet while the person has a question of its to
/// answer. `over`: what it waited for, and how that ended.
async fn until_nobody_is_asked(sessions: &Sessions, tab: &str, over: &Over) {
    let is_over = |how| !matches!(how, How::Expired | How::Replaced | How::Closed);
    if !matches!(over, Over::Ended(ended) if is_over(ended.how)) {
        return;
    }
    while let Some(session) = sessions.get(tab)
        && session.asks().theirs(None).is_some()
    {
        session.asks().until_answered().await;
    }
}

/// The banner in a tab that has its own window, until the request is over.
fn show_in_page(sessions: &Arc<Sessions>, session: Arc<Session>, id: &str) {
    let mut waiting = sessions.waiting_handoffs(&session.id).into_iter();
    let Some(waiting) = waiting.find(|waiting| waiting.handoff_id == id) else {
        return;
    };
    let sessions = sessions.clone();
    tokio::spawn(async move {
        let id = waiting.handoff_id.as_str();
        tokio::select! {
            () = in_page_confirm(&session, &waiting) => {
                sessions.confirm_handoff(Some(id), None, None, How::InPage);
            }
            _ = until_it_ends(&sessions, id) => {}
        }
        // Best-effort and short: the answer is already in.
        let removed = session.page.evaluate(remove_script(id));
        let _ = timeout(Duration::from_secs(2), removed).await;
    });
}

/// Where the page is, of a tab that may sleep or load.
async fn place_of(sessions: &Sessions, id: &str) -> Option<Place> {
    let mut place = sessions.tab(id)?.place();
    if let Some(session) = sessions.get(id) {
        let (url, title) = tokio::join!(
            session.page.url(),
            timeout(Duration::from_secs(2), session.page.get_title())
        );
        if let Some(url) = url.ok().flatten().filter(|url| !url.is_empty()) {
            place.url = url;
        }
        if let Ok(Ok(title)) = title {
            place.title = title.unwrap_or_default();
        }
    }
    Some(place)
}

/// `browser::handoff`.
pub(super) async fn wait_for_person(
    sessions: &Arc<Sessions>,
    req: HandoffInput,
) -> Result<HandoffOutput, Error> {
    let given = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
    let (instructions, handoff_id) = (given(req.instructions), given(req.handoff_id));
    let wait = req.timeout_ms.unwrap_or(DEFAULT_WAIT_MS);
    let until = tokio::time::Instant::now() + Duration::from_millis(wait.min(MAX_WAIT_MS));
    let ended_with_tab = |id: &String| {
        let ended = sessions.read_holds(|holds| holds.ended(id).cloned());
        ended.filter(|ended| ended.tab == req.session_id)
    };
    if sessions.tab(&req.session_id).is_none()
        && let Some(ended) = handoff_id.as_ref().and_then(ended_with_tab)
    {
        let over = Some(Over::Ended(ended));
        return Ok(told(sessions, &req.session_id, &None, handoff_id, over).await);
    }
    let tab = get_tab(sessions, &req.session_id).await?;
    let who = sessions.agent_of(&Caller::of_call(false, None), &tab.id);
    let is_known = |id: &String| {
        sessions.read_holds(|holds| {
            holds.is_open(id) || holds.has_taken(id) || holds.ended(id).is_some()
        })
    };
    let mut waits_for = handoff_id.clone().filter(is_known);
    if waits_for.is_none()
        && let Some(instructions) = instructions
    {
        // Its viewer sees the page that the request is about.
        let session = get_session(sessions, &tab.id).await?;
        let label = confirm_label(req.confirm_label.as_deref());
        let asked = sessions.ask_person(&tab, &who, &instructions, label);
        // It closed while its page came.
        let (id, is_new) = asked.ok_or_else(|| no_tab(&tab.id))?;
        if is_new && !session.headless {
            show_in_page(sessions, session.clone(), &id);
        }
        waits_for = Some(id);
    } else if waits_for.is_none() && handoff_id.is_some() {
        return Ok(told(sessions, &tab.id, &who, handoff_id, Some(Over::Unknown)).await);
    }
    let is_for_page = waits_for.is_none();
    // What it asked for itself comes first.
    let mut id =
        waits_for.or_else(|| sessions.read_holds(|holds| holds.own_request(&tab.id, &who)));
    tab.touch();
    let waits = sessions.waits_for(&tab.id, &who, id.as_deref());
    let over = {
        let ends = async {
            match id.clone().filter(|_| !is_for_page) {
                Some(id) => {
                    let over = until_it_ends(sessions, &id).await;
                    until_nobody_is_asked(sessions, &tab.id, &over).await;
                    over
                }
                None => until_it_is_free(sessions, &tab.id, &mut id).await,
            }
        };
        tokio::select! {
            over = ends => Some(over),
            () = tokio::time::sleep_until(until) => None,
        }
    };
    tab.touch();
    // One that ended at that very moment.
    let ended = || sessions.read_holds(|holds| holds.ended(id.as_deref()?).cloned());
    let over = over.or_else(|| ended().map(Over::Ended));
    let is_free = matches!(over, Some(Over::Free));
    let gave_up = over.is_none();
    let mut told = told(sessions, &tab.id, &who, id, over).await;
    if told.confirmed {
        sessions.hears(&tab.id, &who);
        let (person_acted, news) = sessions.news(&tab.id, &who);
        // What else it waited for says so itself.
        if let Some(news) = news.filter(|_| is_free) {
            told.detail = format!("{} {news}", told.detail);
            told.person_acted = person_acted.then_some(true);
        }
    }
    // It has the page neither way, and its turn may end now.
    if (told.confirmed || gave_up)
        && let Some(held) = sessions.held(&tab.id)
    {
        sessions.stops(&tab.id, &who, &held.id);
    }
    // Until here it was to hear by this call.
    drop(waits);
    Ok(told)
}

/// The answer of a call that waited. `over`: none when it gave up.
async fn told(
    sessions: &Sessions,
    tab: &str,
    who: &Who,
    handoff_id: Option<String>,
    over: Option<Over>,
) -> HandoffOutput {
    let place = place_of(sessions, tab).await;
    // What the person said that they did is done, with the tab or without.
    let is_done = |ended: &Ended| matches!(ended.how, How::Confirmed | How::InPage);
    let over = match over {
        Some(Over::Ended(ended)) if is_done(&ended) => Some(Over::Ended(ended)),
        _ if place.is_none() => Some(Over::Closed),
        over => over,
    };
    let held = sessions.held(tab);
    let (confirmed, via, was, mut detail) = match &over {
        Some(Over::Ended(ended)) => {
            let via = resolved_via(ended.how);
            let is_done = !matches!(ended.how, How::Expired | How::Replaced | How::Closed);
            let was = (is_done && ended.tab == tab).then(|| ended.was.clone());
            (is_done, via, was, words::over(ended, tab, place.as_ref()))
        }
        Some(Over::Asked(went, time)) => {
            let is_answered = *went == Went::Answered;
            let via = if is_answered {
                "given_back"
            } else {
                "cancelled"
            };
            (
                is_answered,
                via,
                None,
                words::asked_them(*went, *time, &place.clone().unwrap_or_default()),
            )
        }
        Some(Over::Closed) => (
            false,
            resolved_via(How::Closed),
            None,
            words::CLOSED.to_string(),
        ),
        Some(Over::Free) => (true, "given_back", None, words::FREE.to_string()),
        Some(Over::Unknown) => (false, "cancelled", None, words::UNKNOWN.to_string()),
        None => {
            let own = |id: &String| sessions.read_holds(|holds| holds.is_open(id));
            let detail = match handoff_id.as_ref().is_some_and(own) {
                true => words::not_done_yet(who.is_some()),
                false => words::not_back_yet(held.as_ref(), who.is_some(), now_ms()),
            };
            (false, "timeout", None, detail)
        }
    };
    // An agent said that it is done, and the person is still there, or has
    // something else to do that another agent asked for.
    if let Some(held) = held.filter(|_| confirmed) {
        detail = format!("{detail} {}", words::meanwhile(tab, &held, now_ms()));
    }
    // It gave up on that alone.
    let session = sessions.get(tab).filter(|_| confirmed);
    if let Some(time) = session.and_then(|session| session.asks().theirs(None)) {
        let words = words::theirs_to_answer(time.as_millis() as i64);
        detail = format!("{detail} {words}");
    }
    let ended = match over {
        Some(Over::Ended(ended)) => Some(ended.id),
        _ => None,
    };
    let place = place.unwrap_or_default();
    HandoffOutput {
        confirmed,
        handoff_id: ended.or(handoff_id),
        via: via.to_string(),
        title: (!place.title.is_empty()).then_some(place.title),
        url: place.url,
        was,
        person_acted: None,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_renders_instructions_as_a_quoted_literal() {
        let js = banner_script("h1", "click \"here\" now", "I'm \"in\"");
        // {:?} escapes the embedded quotes so the JS literal stays valid.
        assert!(js.contains(r#"\"here\""#), "{js}");
        assert!(js.contains(r#"btn.textContent = "I'm \"in\"";"#), "{js}");
        assert!(js.contains("iii-handoff-"));
        // The click reports itself through the binding, with the handoff id.
        assert!(js.contains(&format!("window[{BINDING:?}]")), "{js}");
        assert!(js.contains("done(id)"), "{js}");
    }

    #[test]
    fn a_button_always_has_words() {
        assert_eq!(confirm_label(Some(" I'm signed in ")), "I'm signed in");
        assert_eq!(confirm_label(Some("  ")), DEFAULT_CONFIRM_LABEL);
        assert_eq!(confirm_label(None), DEFAULT_CONFIRM_LABEL);
    }

    #[test]
    fn only_this_handoffs_click_confirms_it() {
        assert!(is_in_page_confirm(BINDING, "h7", "h7"));
        assert!(!is_in_page_confirm(BINDING, "h8", "h7"));
        assert!(!is_in_page_confirm("somethingElse", "h7", "h7"));
    }

    #[test]
    fn remove_references_the_id() {
        assert!(remove_script("h7").contains("\"h7\""));
    }
}
