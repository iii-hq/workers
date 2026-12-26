//! Messages addressed to the person (company view, stage 4): this worker
//! classifies a message event before the agent bridge sees it, reports what is
//! for the person with `control-plane::messages::received`, and sends the
//! person's answer back with `slack::inbound::reply`.
//!
//! The person is who owns the user token, else the other side of the DM the
//! channel posts to. Without one nothing here applies and every message goes to
//! the bridge as before. With one, the bridge keeps only what is for the agent:
//! the person's own DM to the bot, and the senders listed in `bridge_users`
//! (Q14, option a). Everything else the bot hears from other people, and the
//! DMs and mentions of the person, are reported instead and never start a turn.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use iii_activity::channel::{
    self, EarlierMessage, INBOUND_CONTRACT, InboundAttachment, InboundFrom, InboundMessage,
    InboundRefusalReason, InboundReplyRequest, InboundReplyResponse, InboundWhere,
    InboundWhereKind, InboundWhy, MAX_EARLIER, MAX_INBOUND_TEXT,
};
use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::clients::{slack, state};
use crate::config::WorkerConfig;
use crate::deps::{Deps, STATE_SCOPE};
use crate::kv;
use crate::types::{MessageEvent, SlackFile};

/// How long who the person is is remembered, so a message does not cost a
/// Slack call, and a changed token or pairing is noticed soon.
const PERSON_TTL: Duration = Duration::from_secs(60);
/// The caches are cleared whole past this many entries.
const CACHE_CAP: usize = 2048;
/// How many messages of a thread one `conversations.replies` reads.
const REPLIES_READ: u32 = 200;

/// What this process learned from Slack and keeps for a while.
#[derive(Default)]
pub struct Cache {
    person: Mutex<Option<(Instant, Option<String>)>>,
    /// Channel id -> whether the bot is a member (`conversations.info` answers).
    bot_in: DashMap<String, bool>,
    /// User id -> name, and channel id -> `#name`.
    names: DashMap<String, String>,
}

impl Cache {
    /// What a list of the bot's own conversations says, which spares asking for each.
    pub(crate) fn bot_is_in(&self, channel: &str, member: bool) {
        Self::remember(&self.bot_in, channel, member);
    }

    fn remember<V: Clone>(map: &DashMap<String, V>, key: &str, value: V) {
        if map.len() > CACHE_CAP {
            map.clear();
        }
        map.insert(key.to_string(), value);
    }
}

/// Which Slack event a message came in as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// `message`: a DM, or a channel the app can read.
    Message,
    /// `app_mention`: somebody wrote `<@bot>` in a channel.
    Mention,
}

/// What dispatch does with the message after this module looked at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is for the agent bridge, as before.
    Bridge,
    /// Reported (or deliberately dropped): the bridge never sees it.
    Taken,
}

/// Q14: whether `user` may talk to the agent through the bot besides the
/// person. Empty means only the person; `*` means everybody. One function, so
/// the other option (the bridge stays open) is a small change.
fn may_bridge(cfg: &WorkerConfig, user: &str) -> bool {
    cfg.bridge_users.iter().any(|u| u == "*" || u == user)
}

/// `<@U1>` or `<@U1|name>`.
fn mentions(text: &str, user: &str) -> bool {
    text.contains(&format!("<@{user}>")) || text.contains(&format!("<@{user}|"))
}

/// The key of a conversation: `team:channel:thread_ts`, or `team:channel` in a
/// DM without a thread.
fn thread_ref(team: Option<&str>, channel: &str, thread_ts: Option<&str>) -> String {
    match thread_ts {
        Some(thread_ts) => kv::thread_key(team, channel, thread_ts),
        None => format!("{}:{channel}", team.unwrap_or("-")),
    }
}

/// `(channel, thread_ts)` of a [`thread_ref`].
pub(crate) fn parse_ref(thread_ref: &str) -> Option<(&str, Option<&str>)> {
    let mut parts = thread_ref.splitn(3, ':');
    let _team = parts.next()?;
    let channel = parts.next().filter(|c| !c.is_empty())?;
    Some((channel, parts.next().filter(|t| !t.is_empty())))
}

/// A Slack `ts` ("1712345678.000100") in Unix milliseconds.
pub(crate) fn ts_ms(ts: &str) -> Option<i64> {
    let (seconds, fraction) = ts.split_once('.').unwrap_or((ts, ""));
    let millis: String = format!("{fraction:0<3}").chars().take(3).collect();
    Some(seconds.parse::<i64>().ok()? * 1000 + millis.parse::<i64>().ok()?)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// At most [`MAX_INBOUND_TEXT`] bytes, cut at a character boundary.
fn cut_text(text: &str) -> String {
    let text = text.trim();
    if text.len() <= MAX_INBOUND_TEXT {
        return text.to_string();
    }
    let mut end = MAX_INBOUND_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// Before the ref of every thread that was reported, in the state.
pub(crate) const THREAD_KEY: &str = "inbound:thread:";

fn thread_state_key(thread_ref: &str) -> String {
    format!("{THREAD_KEY}{thread_ref}")
}

async fn is_reported(deps: &Deps, thread_ref: &str) -> bool {
    let timeout = deps.cfg().await.timeout_ms;
    state::get_value(
        &deps.iii,
        STATE_SCOPE,
        &thread_state_key(thread_ref),
        timeout,
    )
    .await
    .is_some()
}

/// The key under which a message is remembered as reported, so an event that
/// arrives twice (the bot's subscription and the person's), or the echo of the
/// person's own answer, is reported once.
fn seen_key(channel: &str, ts: &str) -> String {
    format!("inbound:{channel}:{ts}")
}

// ---------------------------------------------------------------------------
// Who the person is, and what Slack says about places and people
// ---------------------------------------------------------------------------

/// The person's Slack user id: the owner of the user token, else the other
/// side of the DM the channel posts to. `None` while neither is known.
pub async fn person(deps: &Deps) -> Option<String> {
    {
        let cached = deps.runtime.inbound.person.lock().unwrap();
        if let Some((at, person)) = cached.as_ref()
            && at.elapsed() < PERSON_TTL
        {
            return person.clone();
        }
    }
    let found = find_person(deps).await;
    *deps.runtime.inbound.person.lock().unwrap() = Some((Instant::now(), found.clone()));
    found
}

/// Who the person is may come from the chat the channel was linked to.
pub(crate) fn forget_person(deps: &Deps) {
    *deps.runtime.inbound.person.lock().unwrap() = None;
}

async fn find_person(deps: &Deps) -> Option<String> {
    let cfg = deps.cfg().await;
    if cfg.has_user()
        && let Ok(identity) = slack::auth_test_with(deps, None, slack::TokenKind::User).await
        && identity.user_id.is_some()
    {
        return identity.user_id;
    }
    if !cfg.has_bot() {
        return None;
    }
    let dm = state::get_string(&deps.iii, STATE_SCOPE, "channel:sender", cfg.timeout_ms)
        .await
        .filter(|dm| !dm.is_empty())?;
    other_side(deps, &dm).await
}

/// Who a DM of the bot is with.
pub(crate) async fn other_side(deps: &Deps, dm: &str) -> Option<String> {
    let info = slack::call(deps, "conversations.info", json!({ "channel": dm }))
        .await
        .ok()?;
    info["channel"]["user"].as_str().map(str::to_string)
}

/// Whether `user` may talk to the agent through the bot.
pub(crate) async fn talks_to_the_agent(deps: &Deps, user: Option<&str>) -> bool {
    let Some(user) = user else { return false };
    person(deps).await.as_deref() == Some(user) || may_bridge(&*deps.cfg().await, user)
}

/// Whether `user` may stop a turn: who may talk to the agent, and anybody while
/// nobody knows who the person is, as for every message ([`route`]).
pub(crate) async fn may_stop(deps: &Deps, user: Option<&str>) -> bool {
    person(deps).await.is_none() || talks_to_the_agent(deps, user).await
}

/// Whether the bot is a member of `channel`. A DM between two other people
/// answers `channel_not_found` to the bot's token. Any other failure leaves it
/// unknown, and unknown counts as a member (what happened before this module),
/// without being remembered.
pub(crate) async fn bot_in(deps: &Deps, channel: &str) -> bool {
    if let Some(known) = deps.runtime.inbound.bot_in.get(channel) {
        return *known;
    }
    if !deps.cfg().await.has_bot() {
        return false;
    }
    match slack::call(deps, "conversations.info", json!({ "channel": channel })).await {
        Ok(_) => {
            Cache::remember(&deps.runtime.inbound.bot_in, channel, true);
            true
        }
        Err(error) if error.to_string().contains("channel_not_found") => {
            Cache::remember(&deps.runtime.inbound.bot_in, channel, false);
            false
        }
        Err(error) => {
            tracing::warn!(%error, channel, "conversations.info failed; treating the bot as a member");
            true
        }
    }
}

/// A read-only Slack call with the bot's token, then the person's when the bot
/// cannot see the place.
async fn read(deps: &Deps, method: &str, params: Value) -> Option<Value> {
    let cfg = deps.cfg().await;
    if cfg.has_bot()
        && let Ok(answer) = slack::call(deps, method, params.clone()).await
    {
        return Some(answer);
    }
    if cfg.has_user() {
        return slack::call_user(deps, None, method, params).await.ok();
    }
    None
}

/// The name Slack shows for a user: display name, real name, handle, else the id.
async fn name_of(deps: &Deps, user: &str) -> String {
    if let Some(known) = deps.runtime.inbound.names.get(user) {
        return known.clone();
    }
    let info = read(deps, "users.info", json!({ "user": user })).await;
    let found = info.and_then(|info| {
        let person = &info["user"];
        [
            &person["profile"]["display_name"],
            &person["profile"]["real_name"],
            &person["name"],
        ]
        .iter()
        .find_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string))
    });
    match found {
        Some(name) => {
            Cache::remember(&deps.runtime.inbound.names, user, name.clone());
            name
        }
        None => user.to_string(),
    }
}

/// The person's name as Slack shows it to others, when both who they are and
/// their name are known.
pub async fn person_name(deps: &Deps) -> Option<String> {
    let person = person(deps).await?;
    let name = name_of(deps, &person).await;
    // `name_of` answers the id when Slack does not say the name.
    (name != person).then_some(name)
}

/// `#name` of a channel, when Slack says it.
async fn channel_label(deps: &Deps, channel: &str) -> Option<String> {
    let key = format!("#{channel}");
    if let Some(known) = deps.runtime.inbound.names.get(&key) {
        return Some(known.clone());
    }
    let info = read(deps, "conversations.info", json!({ "channel": channel })).await?;
    let label = format!("#{}", info["channel"]["name"].as_str()?);
    Cache::remember(&deps.runtime.inbound.names, &key, label.clone());
    Some(label)
}

/// Slack markup as the plain text the contract asks for: the person's own
/// mention is "@you", anybody else's "@name", a channel "#name". Other markup
/// stays as Slack wrote it.
async fn plain(deps: &Deps, text: &str, person: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let Some(end) = rest[start..].find('>').map(|end| start + end) else {
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &rest[start + 1..end];
        let (target, label) = inner.split_once('|').unwrap_or((inner, ""));
        if let Some(user) = target.strip_prefix('@') {
            if user == person {
                out.push_str("@you");
            } else {
                out.push('@');
                match label.trim_start_matches('@') {
                    "" => out.push_str(&name_of(deps, user).await),
                    label => out.push_str(label),
                }
            }
        } else if let Some(channel) = target.strip_prefix('#') {
            match label.trim_start_matches('#') {
                "" => match channel_label(deps, channel).await {
                    Some(name) => out.push_str(&name),
                    None => out.push_str(&format!("#{channel}")),
                },
                label => {
                    out.push('#');
                    out.push_str(label);
                }
            }
        } else {
            out.push_str(&rest[start..=end]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

// ---------------------------------------------------------------------------
// Classifying and reporting
// ---------------------------------------------------------------------------

/// Where a message was said, as far as the verdict needs it.
struct Place {
    kind: InboundWhereKind,
    /// A DM or a group DM (no `#name`).
    direct: bool,
}

/// Decides what a message is and reports it. `m` is not from a bot, has no
/// subtype and is not the bot's own. Every message that reaches the person's
/// side is reported here and never reaches `turn::handle_addressed`. `Err` when
/// nobody took the report: the message is to be handled again.
pub async fn route(
    deps: &Deps,
    team: Option<&str>,
    m: &MessageEvent,
    event: Event,
) -> Result<Verdict, Error> {
    let (Some(user), Some(channel), Some(ts)) =
        (m.user.as_deref(), m.channel.as_deref(), m.ts.as_deref())
    else {
        return Ok(Verdict::Bridge);
    };
    let cfg = deps.cfg().await;
    let person = match person(deps).await {
        Some(person) => person,
        // Only a DM said who the person was, and they disconnected it: whoever
        // writes is not known to be them. A channel in the settings never says.
        None if cfg.default_channel.as_deref().is_none_or(str::is_empty)
            && crate::channel::is_off(deps).await? =>
        {
            String::new()
        }
        None => return Ok(Verdict::Bridge),
    };
    let text = m.text.as_deref().unwrap_or_default();
    let me = user == person;
    let thread_ts = m.thread_ts.as_deref();
    let say = Say {
        team,
        user,
        channel,
        ts,
        text,
        me,
        person: &person,
        files: &m.files,
    };

    // A DM or group DM: the bot's own is the person's talk with the agent, and
    // anybody else's talk to the bot is Q14; one the bot is not in is between
    // other people and the person, and never the agent's.
    if event == Event::Message && matches!(m.channel_type.as_deref(), Some("im" | "mpim")) {
        let kind = if m.channel_type.as_deref() == Some("im") {
            InboundWhereKind::Dm
        } else {
            InboundWhereKind::Group
        };
        let place = Place { kind, direct: true };
        let key = thread_ref(team, channel, thread_ts);
        if bot_in(deps, channel).await {
            if me || may_bridge(&cfg, user) {
                return Ok(Verdict::Bridge);
            }
            say.report(deps, &place, &key, Some(InboundWhy::Bot), thread_ts)
                .await?;
        } else if me {
            if is_reported(deps, &key).await {
                say.report(deps, &place, &key, None, thread_ts).await?;
            }
        } else {
            say.report(deps, &place, &key, Some(InboundWhy::Dm), thread_ts)
                .await?;
        }
        return Ok(Verdict::Taken);
    }

    let place = Place {
        kind: InboundWhereKind::Channel,
        direct: false,
    };
    let root = thread_ts.unwrap_or(ts);
    let key = thread_ref(team, channel, Some(root));
    let in_thread = thread_ts.is_some_and(|t| t != ts);
    match event {
        Event::Mention => {
            if me {
                return Ok(Verdict::Bridge);
            }
            let why = if mentions(text, &person) {
                InboundWhy::Mention
            } else if may_bridge(&cfg, user) {
                return Ok(Verdict::Bridge);
            } else {
                InboundWhy::Bot
            };
            say.report(deps, &place, &key, Some(why), thread_ts).await?;
            Ok(Verdict::Taken)
        }
        Event::Message => {
            // `app_mention` carries a message that names the bot.
            if mentions_bot(deps, text).await {
                return Ok(Verdict::Bridge);
            }
            if me {
                if !is_reported(deps, &key).await {
                    return Ok(Verdict::Bridge);
                }
                say.report(deps, &place, &key, None, thread_ts).await?;
                return Ok(Verdict::Taken);
            }
            let why = if mentions(text, &person) {
                InboundWhy::Mention
            } else if in_thread && is_reported(deps, &key).await {
                InboundWhy::Reply
            } else {
                return Ok(Verdict::Bridge);
            };
            say.report(deps, &place, &key, Some(why), thread_ts).await?;
            Ok(Verdict::Taken)
        }
    }
}

async fn mentions_bot(deps: &Deps, text: &str) -> bool {
    match deps.bot_user_id().await {
        Some(id) => mentions(text, &id),
        None => false,
    }
}

/// A file by name (else title) and kind (the mimetype's first part, else `file`).
fn attachment(file: &SlackFile) -> InboundAttachment {
    let named = |v: &Option<String>| v.clone().filter(|s| !s.is_empty());
    let kind = file
        .mimetype
        .as_deref()
        .and_then(|mime| mime.split('/').next())
        .filter(|kind| !kind.is_empty());
    InboundAttachment {
        name: named(&file.name)
            .or_else(|| named(&file.title))
            .unwrap_or_else(|| "file".to_string()),
        kind: kind.unwrap_or("file").to_string(),
    }
}

/// One message on its way to the control plane.
struct Say<'a> {
    team: Option<&'a str>,
    user: &'a str,
    channel: &'a str,
    ts: &'a str,
    text: &'a str,
    me: bool,
    person: &'a str,
    files: &'a [SlackFile],
}

impl Say<'_> {
    async fn report(
        &self,
        deps: &Deps,
        place: &Place,
        thread_ref: &str,
        why: Option<InboundWhy>,
        thread_ts: Option<&str>,
    ) -> Result<(), Error> {
        let seen = seen_key(self.channel, self.ts);
        if !crate::dispatch::record_seen(&deps.runtime.seen_events, &seen, Instant::now()) {
            return Ok(());
        }
        let first = !is_reported(deps, thread_ref).await;
        // The earlier messages of a thread only come with its first report.
        let earlier = match thread_ts.filter(|t| first && *t != self.ts) {
            Some(thread_ts) => self.earlier(deps, thread_ts).await,
            None => Vec::new(),
        };
        let label = if place.direct {
            None
        } else {
            channel_label(deps, self.channel).await
        };
        let account = deps
            .identity
            .read()
            .await
            .as_ref()
            .and_then(|identity| identity.team.clone());
        let message = InboundMessage {
            contract: INBOUND_CONTRACT,
            channel: crate::channel::CHANNEL.to_string(),
            account: account.or_else(|| self.team.map(str::to_string)),
            thread_ref: thread_ref.to_string(),
            message_ref: self.ts.to_string(),
            from: InboundFrom {
                id: self.user.to_string(),
                label: name_of(deps, self.user).await,
                me: self.me,
            },
            why,
            place: Some(InboundWhere {
                kind: place.kind,
                label,
            }),
            text: cut_text(&plain(deps, self.text, self.person).await),
            attachments: self.files.iter().map(attachment).collect(),
            at: ts_ms(self.ts).unwrap_or_else(now_ms),
            earlier,
        };
        match channel::received(&deps.iii, &message).await {
            Ok(answer) if answer.accepted => {
                let timeout = deps.cfg().await.timeout_ms;
                let _ = state::set(
                    &deps.iii,
                    STATE_SCOPE,
                    &thread_state_key(thread_ref),
                    json!(now_ms()),
                    timeout,
                )
                .await;
            }
            Ok(_) => tracing::debug!("messages::received did not accept the message"),
            Err(error) if channel::report_again(&error) => {
                deps.runtime.seen_events.remove(&seen);
                return Err(error);
            }
            Err(error) => tracing::warn!(%error, "messages::received refused the message"),
        }
        crate::catch_up::begin(deps).await;
        Ok(())
    }

    /// Up to ten messages said in the thread before this one, oldest first.
    async fn earlier(&self, deps: &Deps, thread_ts: &str) -> Vec<EarlierMessage> {
        let params = json!({ "channel": self.channel, "ts": thread_ts, "limit": REPLIES_READ });
        let Some(replies) = read(deps, "conversations.replies", params).await else {
            return Vec::new();
        };
        let mut before: Vec<(&str, &str, &str)> = replies["messages"]
            .as_array()
            .map(|messages| messages.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|m| m["bot_id"].is_null())
            .filter_map(|m| Some((m["ts"].as_str()?, m["user"].as_str()?, m["text"].as_str()?)))
            .filter(|(ts, _, text)| *ts < self.ts && !text.trim().is_empty())
            .collect();
        let skip = before.len().saturating_sub(MAX_EARLIER);
        before.drain(..skip);
        let mut out = Vec::with_capacity(before.len());
        for (ts, user, text) in before {
            out.push(EarlierMessage {
                message_ref: ts.to_string(),
                from: InboundFrom {
                    id: user.to_string(),
                    label: name_of(deps, user).await,
                    me: user == self.person,
                },
                text: cut_text(&plain(deps, text, self.person).await),
                at: ts_ms(ts).unwrap_or_else(now_ms),
            });
        }
        out
    }
}

// ---------------------------------------------------------------------------
// The answer
// ---------------------------------------------------------------------------

fn refused(reason: InboundRefusalReason) -> Result<InboundReplyResponse, Error> {
    Ok(InboundReplyResponse::refused(reason))
}

/// What Slack's error says about why the answer did not go out.
fn refusal_of(error: &Error) -> InboundRefusalReason {
    let text = error.to_string();
    if ["not_in_channel", "channel_not_found", "restricted"]
        .iter()
        .any(|code| text.contains(code))
    {
        InboundRefusalReason::NotAllowed
    } else {
        InboundRefusalReason::Failed
    }
}

/// `slack::inbound::reply`: the person's answer in the conversation that was
/// reported. With the user token it is posted as the person, in the thread;
/// without, the bot posts it in the thread with the person's name on the first
/// line.
pub async fn reply(deps: &Deps, req: InboundReplyRequest) -> Result<InboundReplyResponse, Error> {
    let Some((channel, thread_ts)) = parse_ref(&req.thread_ref) else {
        return refused(InboundRefusalReason::Failed);
    };
    let cfg = deps.cfg().await;
    let mut params = json!({ "channel": channel, "text": req.text });
    if let Some(thread_ts) = thread_ts {
        params["thread_ts"] = json!(thread_ts);
    }
    let posted = if cfg.has_user() {
        slack::call_user(deps, None, "chat.postMessage", params).await
    } else {
        // A place the bot is not in is the person's alone to write in.
        if !cfg.has_bot() || !bot_in(deps, channel).await {
            return refused(InboundRefusalReason::NoUserToken);
        }
        if let Some(person) = person(deps).await {
            let name = name_of(deps, &person).await;
            params["text"] = json!(format!("*{name}*\n{}", req.text));
        }
        slack::call(deps, "chat.postMessage", params).await
    };
    let posted = match posted {
        Ok(posted) => posted,
        Err(error) => {
            tracing::warn!(%error, "inbound reply failed");
            return refused(refusal_of(&error));
        }
    };
    let Some(ts) = posted["ts"].as_str() else {
        return refused(InboundRefusalReason::Failed);
    };
    // The answer comes back as an event written by the person: not a new message.
    crate::dispatch::record_seen(
        &deps.runtime.seen_events,
        &seen_key(channel, ts),
        Instant::now(),
    );
    Ok(InboundReplyResponse::Sent {
        message_ref: ts.to_string(),
        at: ts_ms(ts).unwrap_or_else(now_ms),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_ref_round_trips_with_and_without_a_thread() {
        let with = thread_ref(Some("T1"), "C1", Some("1.2"));
        assert_eq!(with, "T1:C1:1.2");
        assert_eq!(parse_ref(&with), Some(("C1", Some("1.2"))));
        let without = thread_ref(Some("T1"), "D1", None);
        assert_eq!(without, "T1:D1");
        assert_eq!(parse_ref(&without), Some(("D1", None)));
        assert_eq!(parse_ref("T1"), None);
    }

    #[test]
    fn a_mention_is_the_plain_or_the_named_form() {
        assert!(mentions("hi <@U1> there", "U1") && mentions("hi <@U1|ana>", "U1"));
        assert!(!mentions("hi <@U12>", "U1") && !mentions("hi U1", "U1"));
    }

    #[test]
    fn only_the_listed_users_or_everybody_may_use_the_bridge() {
        let mut cfg = WorkerConfig::default();
        assert!(!may_bridge(&cfg, "UBOB"));
        cfg.bridge_users = vec!["UBOB".into()];
        assert!(may_bridge(&cfg, "UBOB") && !may_bridge(&cfg, "UEVE"));
        cfg.bridge_users = vec!["*".into()];
        assert!(may_bridge(&cfg, "UEVE"));
    }

    #[test]
    fn a_long_text_is_cut_at_a_character_boundary() {
        let long = "é".repeat(MAX_INBOUND_TEXT);
        let cut = cut_text(&long);
        assert!(cut.len() <= MAX_INBOUND_TEXT && cut.chars().all(|c| c == 'é'));
        assert_eq!(cut_text("  hi \n"), "hi");
    }

    #[test]
    fn slack_errors_map_to_the_contract_reasons() {
        let error = |code: &str| Error::Handler(format!("slack chat.postMessage failed: {code}"));
        for code in ["not_in_channel", "channel_not_found", "restricted_action"] {
            assert_eq!(refusal_of(&error(code)), InboundRefusalReason::NotAllowed);
        }
        assert_eq!(
            refusal_of(&error("ratelimited")),
            InboundRefusalReason::Failed
        );
    }

    #[test]
    fn a_ts_is_unix_milliseconds() {
        assert_eq!(ts_ms("1712345678.000100"), Some(1_712_345_678_000));
        assert_eq!(ts_ms("x"), None);
    }
}
