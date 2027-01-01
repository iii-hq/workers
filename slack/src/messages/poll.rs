//! Reads the conversations somebody asks about, for an engine Slack's events
//! cannot reach. Nothing is read that no observer names and no chat follows.
//! What is for the person behind the user token, and what one person writes,
//! Slack's search finds.
//!
//! Each [`step`] makes at most one request per method and workspace, when its
//! [`Pace`] allows one, for whichever conversation has waited longest.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::Filter;
use serde_json::{Value, json};

use super::ask::{Refusal, ask};
use super::look::{Look, text};
use super::pace::{Pace, SLOW};
use super::parse::Context;
use super::reading::{
    BESIDE_EVENTS, HISTORY, INTERVAL, Job, Place, REPLIES, Reading, Refused, SEARCH, distance,
};
use super::{MessageArrived, ON_MESSAGE_FN, arrived};
use crate::clients::slack::{Route, credentials};
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::httpio::now_unix;
use crate::watches;
use crate::workspaces::Workspace;

const TICK: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Poll {
    pub readings: HashMap<Place, Reading>,
    paces: HashMap<(String, &'static str), Pace>,
    /// What chats follow and no observer names: `slack::message::watch-status`
    /// says why that cannot be read, not `slack::config-status`.
    only_followed: BTreeSet<Place>,
}

/// Now, as Slack writes it.
pub fn slack_now() -> String {
    format!("{}.000000", now_unix())
}

/// The places the observers of `slack::on-message` name in their filters, each
/// read from when the first of them was added.
fn observed(deps: &Deps, cfg: &WorkerConfig) -> BTreeMap<Place, Look> {
    let mut wanted: BTreeMap<Place, Look> = BTreeMap::new();
    for observer in deps.iii.observers(ON_MESSAGE_FN) {
        let since = deps.messages.observed_since(observer.id());
        for place in places(observer.filters(), cfg) {
            let look = wanted.entry(place).or_insert_with(|| Look::from(&since));
            if since < look.since {
                *look = Look::from(&since);
            }
        }
    }
    wanted
}

/// iii keeps a filter as `{"$and": [{"input.channel": {"$eq": "C1"}}, …]}`.
/// Only what is required at the top counts.
fn values(filters: &Value, path: &str) -> Vec<Value> {
    let clauses = filters["$and"].as_array().into_iter().flatten();
    clauses
        .filter_map(|clause| clause.get(path))
        .flat_map(|rule| {
            let listed = rule["$in"].as_array().cloned().unwrap_or_default();
            listed.into_iter().chain([rule["$eq"].clone()])
        })
        .filter(|value| !value.is_null())
        .collect()
}

fn strings(filters: &Value, path: &str) -> Vec<String> {
    let values = values(filters, path).into_iter();
    values
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

/// The workspaces a filter names, and those of them that are not configured.
pub fn workspaces(filters: &Value, cfg: &WorkerConfig) -> (Vec<String>, Vec<String>) {
    let named = strings(filters, "input.workspace");
    let configured = cfg.workspace_names();
    let mut unknown = named.clone();
    unknown.retain(|name| !configured.contains(name));
    (named, unknown)
}

/// The configured workspaces to read for a filter: those it names, else the
/// default one, without those it rules out.
fn asked(filters: &Value, cfg: &WorkerConfig) -> Vec<String> {
    let (mut asked, unknown) = workspaces(filters, cfg);
    if asked.is_empty() {
        asked.push(cfg.default_ws().name.to_string());
    }
    asked.retain(|name| !unknown.contains(name) && passes(filters, name) != Some(false));
    asked
}

/// Whether a message from this workspace passes the filter. `None` when that
/// depends on more than the workspace.
fn passes(filters: &Value, workspace: &str) -> Option<bool> {
    let each = |filters: &Value| -> Vec<Option<bool>> {
        let filters = filters.as_array().into_iter().flatten();
        filters.map(|one| passes(one, workspace)).collect()
    };
    let not = |passes: Option<bool>| passes.map(|passes| !passes);
    let clauses = filters.as_object().into_iter().flatten();
    let clauses = clauses.map(|(key, rule)| match key.as_str() {
        "$and" => all(&each(rule)),
        "$or" => not(all(&each(rule).into_iter().map(not).collect::<Vec<_>>())),
        "$not" => not(passes(rule, workspace)),
        "input.workspace" => {
            let filter = Filter::parse(&json!({ "input.workspace": rule })).ok()?;
            Some(filter.matches_value(&json!({ "input": { "workspace": workspace } })))
        }
        _ => None,
    });
    all(&clauses.collect::<Vec<_>>())
}

fn all(clauses: &[Option<bool>]) -> Option<bool> {
    if clauses.contains(&Some(false)) {
        return Some(false);
    }
    (!clauses.contains(&None)).then_some(true)
}

/// Slack's events come for the default workspace only.
fn has_events(ws: &Workspace<'_>, cfg: &WorkerConfig) -> bool {
    ws.is_default && cfg.bridge_enabled()
}

/// Whether an observer asks for a search although nobody let observers read as
/// the person, who has a token.
fn not_allowed(ws: &Workspace<'_>) -> bool {
    ws.has_user() && !ws.observers_read_as_person()
}

/// What observers do not hear because of that, in words for a person.
fn searches_not_allowed(observers: &[(String, Value)], cfg: &WorkerConfig) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (_, filters) in observers {
        let named = named_places(filters, cfg);
        for place in &named {
            let mut with = match place {
                Place::ForMe { .. } => "input.for_me",
                Place::Person { .. } => "input.user",
                Place::Channel { .. } | Place::Thread { .. } => continue,
            }
            .to_string();
            let Ok(ws) = cfg.workspace(Some(place.workspace())) else {
                continue;
            };
            if !not_allowed(&ws) {
                continue;
            }
            let mut there = named.iter().filter(|p| p.workspace() == place.workspace());
            let has_channel = there.any(|p| p.channel().is_some());
            if has_channel {
                with += " and input.channel";
            }
            let hears = if has_channel || has_events(&ws, cfg) {
                "only of what the bot can read"
            } else {
                "nothing of its own"
            };
            found.insert(format!(
                "Whoever observes slack::on-message with {with} hears {hears} in workspace {}. Turn on {} to have it searched with {}.",
                ws.name,
                ws.field("observe_as_person"),
                ws.field("user_token"),
            ));
        }
    }
    found
}

/// In words for a person, as [`no_user_token`].
fn not_configured(deps: &Deps, cfg: &WorkerConfig) -> Vec<String> {
    let observers = deps.iii.observers(ON_MESSAGE_FN).into_iter();
    let unknown: BTreeSet<String> = observers
        .flat_map(|observer| workspaces(observer.filters(), cfg).1)
        .collect();
    let configured = cfg.workspace_names().join(", ");
    unknown
        .iter()
        .map(|name| format!(
            "Workspace {name:?} is not configured, so whoever observes slack::on-message with it in input.workspace hears nothing from there; configured: {configured}."
        ))
        .collect()
}

/// Observers that hear nothing by themselves: nothing is read for a filter that
/// names nothing, and Slack's events do not come. In words for a person.
fn unheard(observers: &[(String, Value)], cfg: &WorkerConfig) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (id, filters) in observers {
        let asked = asked(filters, cfg);
        if asked.is_empty() && workspaces(filters, cfg).1.is_empty() {
            found.insert(format!(
                "Observer {id} of slack::on-message hears nothing of its own: its filter rules out the default workspace and names no other, or rules out every one it names. Name one in input.workspace with $eq or $in, at the top of the filter, not inside $or, or drop the condition that rules it out; configured: {}.",
                cfg.workspace_names().join(", ")
            ));
        }
        let named = named_places(filters, cfg);
        for name in &asked {
            let Ok(ws) = cfg.workspace(Some(name)) else {
                continue;
            };
            if has_events(&ws, cfg) || named.iter().any(|place| place.workspace() == name) {
                continue;
            }
            let mut needs = Vec::new();
            if !ws.has_user() {
                needs.push(ws.field("user_token"));
            }
            if !ws.observers_read_as_person() {
                needs.push(ws.field("observe_as_person"));
            }
            let needs = match needs.is_empty() {
                true => String::new(),
                false => format!("; the last two also need {}", needs.join(" and ")),
            };
            let bridge = match (ws.is_default, ws.has_bot()) {
                (true, true) => "Or turn on the bridge for Slack's events.",
                (true, false) => "Or turn on the bridge for Slack's events, with a bot token.",
                (false, _) => "Slack's events come for the default workspace only.",
            };
            found.insert(format!(
                "Observer {id} of slack::on-message hears nothing of its own from workspace {name}: its filter names nothing to read there. At the top of the filter, not inside $or, name input.channel with $eq or $in, input.user the same way, or input.for_me with $eq true{needs}. {bridge}"
            ));
        }
    }
    found
}

/// The places of a filter that may be read.
fn places(filters: &Value, cfg: &WorkerConfig) -> Vec<Place> {
    let mut places = named_places(filters, cfg);
    places.retain(|place| {
        let ws = cfg.workspace(Some(place.workspace()));
        place.channel().is_some() || !ws.is_ok_and(|ws| not_allowed(&ws))
    });
    places
}

fn named_places(filters: &Value, cfg: &WorkerConfig) -> Vec<Place> {
    let named = |path: &str| strings(filters, path);
    let for_me = values(filters, "input.for_me") == [json!(true)];
    let threads = named("input.thread_ts");
    let channels = named("input.channel");
    let mut places = Vec::new();
    for workspace in &asked(filters, cfg) {
        let ws = cfg.workspace(Some(workspace));
        let bot_only = ws.is_ok_and(|ws| not_allowed(&ws));
        if for_me {
            places.push(Place::ForMe {
                workspace: workspace.clone(),
            });
        } else if channels.is_empty() {
            places.extend(named("input.user").into_iter().map(|user| Place::Person {
                workspace: workspace.clone(),
                user,
            }));
        }
        for channel in &channels {
            if threads.is_empty() {
                places.push(Place::Channel {
                    workspace: workspace.clone(),
                    channel: channel.clone(),
                    bot_only,
                });
                continue;
            }
            places.extend(threads.iter().map(|thread_ts| Place::Thread {
                workspace: workspace.clone(),
                channel: channel.clone(),
                thread_ts: thread_ts.clone(),
                bot_only,
            }));
        }
    }
    places
}

pub async fn run(deps: Arc<Deps>) {
    loop {
        step(&deps, Instant::now(), now_unix() * 1000).await;
        tokio::time::sleep(TICK).await;
    }
}

/// Asks Slack what is due, announces what is new and tells the watches. `now`
/// paces the requests, `now_ms` is the time of day.
pub async fn step(deps: &Deps, now: Instant, now_ms: i64) {
    // A watch knows how far it had read, so its look goes before a new one.
    let cfg = deps.cfg().await;
    let mut wanted = observed(deps, &cfg);
    let followed = watches::wanted(deps).await;
    let only_followed = followed.keys().filter(|place| !wanted.contains_key(place));
    deps.messages.poll.lock().await.only_followed = only_followed.cloned().collect();
    wanted.extend(followed);
    for message in step_for(deps, wanted, now).await {
        // Read as the person for one chat, which was let to: nobody else hears.
        let ws = cfg.workspace(Some(&message.workspace));
        if !message.use_user_token || ws.is_ok_and(|ws| ws.observers_read_as_person()) {
            arrived(deps, &message).await;
        }
        watches::offer(deps, &message, now_ms).await;
    }
    watches::settle(deps, now_ms).await;
}

/// Reads what is due of `wanted` and may be asked now; a place that is new is
/// read from its [`Look`] on. Returns what is new, the oldest first.
pub async fn step_for(
    deps: &Deps,
    mut wanted: BTreeMap<Place, Look>,
    now: Instant,
) -> Vec<MessageArrived> {
    let cfg = deps.cfg().await;
    let mut problems = not_configured(deps, &cfg);
    let observers = deps.iii.observers(ON_MESSAGE_FN).into_iter();
    let filters: Vec<_> = observers
        .map(|observer| (observer.id().to_string(), observer.filters().clone()))
        .collect();
    problems.extend(searches_not_allowed(&filters, &cfg));
    problems.extend(unheard(&filters, &cfg));
    wanted.retain(|place, _| {
        let missing = no_user_token(place, &cfg);
        let readable = missing.is_none();
        problems.extend(missing);
        readable
    });
    let mut poll = deps.messages.poll.lock().await;
    let only_followed = std::mem::take(&mut poll.only_followed);
    poll.readings.retain(|place, _| wanted.contains_key(place));
    for (place, look) in wanted {
        poll.readings
            .entry(place)
            .or_insert_with(|| Reading::new(look, now));
    }
    let mut found = Vec::new();
    for (place, job) in poll.next_jobs(now) {
        match poll.read(deps, &cfg, &place, &job, now).await {
            Ok(new) => found.extend(new),
            Err(e) => {
                let Some(reading) = poll.readings.get_mut(&place) else {
                    continue;
                };
                // The log gets the problems below once.
                if matches!(e, Refusal::Refused(_)) && !only_followed.contains(&place) {
                    tracing::debug!(error = %e, ?place, "a Slack conversation was not read");
                } else {
                    tracing::warn!(error = %e, ?place, "a Slack conversation was not read");
                }
                if let Refusal::Refused(code) = &e {
                    let ws = cfg.workspace(Some(place.workspace()));
                    reading.refuse(job.method(), code, ws.is_ok_and(|ws| ws.has_bot()));
                }
                reading.failed(now, &e);
            }
        }
    }
    let named = || {
        let readings = poll.readings.iter();
        readings.filter(|(place, _)| !only_followed.contains(place))
    };
    problems.extend(named().filter_map(|(place, reading)| {
        let refused = reading.refused.as_ref();
        unreadable(place, refused?, &cfg)
    }));
    problems.extend(named().filter_map(|(place, reading)| {
        let error = reading.last_error.as_deref();
        search_failed(place, error?)
    }));
    problems.extend(named().filter_map(|(place, reading)| {
        let error = reading.unchecked.as_deref()?;
        let scopes = match error.contains("missing_scope") {
            true => " The user token needs the scopes channels:history, groups:history, im:history and mpim:history.",
            false => "",
        };
        Some(format!(
            "An answer in a thread in workspace {} was not told, because the thread could not be read to see whether you take part: {error}.{scopes}",
            place.workspace()
        ))
    }));
    for ((workspace, method), pace) in &mut poll.paces {
        if pace.slow_is_over(now) {
            tracing::info!(workspace, method, "Slack is asked at the usual pace again");
        }
    }
    problems.extend(poll.slowed(now));
    deps.messages.note_problems(problems);
    found.sort_by(|a, b| a.ts.cmp(&b.ts));
    found
}

/// Slack's search takes a user token only. In words for a person, who sees them
/// in `slack::config-status` and in the log.
fn no_user_token(place: &Place, cfg: &WorkerConfig) -> Option<String> {
    let ws = cfg.workspace(Some(place.workspace())).ok()?;
    let field = ws.field("user_token");
    let setting = match ws.observers_read_as_person() {
        true => String::new(),
        false => format!(" and turn on {}", ws.field("observe_as_person")),
    };
    match place {
        _ if ws.has_user() => None,
        Place::ForMe { .. } => Some(format!(
            "{field} is not configured, so messages for you cannot be told apart: whoever observes slack::on-message with input.for_me hears nothing from workspace {}. Add your user token with the scope search:read{setting}.",
            ws.name
        )),
        Place::Person { user, .. } if !has_events(&ws, cfg) => Some(format!(
            "{field} is not configured, so nothing looks for what {user} writes in workspace {}. Add a user token with the scope search:read{setting}.",
            ws.name
        )),
        Place::Person { user, .. } => Some(format!(
            "{field} is not configured, so what {user} writes in workspace {} is only heard of through Slack's events. Add a user token with the scope search:read{setting}.",
            ws.name
        )),
        Place::Channel { .. } | Place::Thread { .. } => None,
    }
}

/// Why a conversation or thread that a filter names cannot be read, and what
/// to do about it. Its ids come from the filter, so they are quoted.
fn unreadable(place: &Place, refused: &Refused, cfg: &WorkerConfig) -> Option<String> {
    let ws = cfg.workspace(Some(place.workspace())).ok()?;
    let what = match place {
        Place::Channel { channel, .. } if refused.method == REPLIES => {
            format!("The threads of conversation {channel:?}")
        }
        Place::Channel { channel, .. } => format!("Conversation {channel:?}"),
        Place::Thread {
            channel, thread_ts, ..
        } => format!("Thread {thread_ts:?} of conversation {channel:?}"),
        Place::Person { .. } | Place::ForMe { .. } => return None,
    };
    let (bot, person) = (refused.bot.as_deref(), refused.person.as_deref());
    let error = match (bot, person) {
        (Some(bot), Some(person)) => format!("{bot} for the bot, {person} for the user token"),
        (one, other) => one.or(other)?.to_string(),
    };
    let said = |codes: &[&str]| {
        [bot, person]
            .into_iter()
            .flatten()
            .any(|e| codes.contains(&e))
    };
    let user_token = ws.field("user_token");
    let join = match (ws.has_bot(), ws.has_user()) {
        _ if place.bot_only() => format!(
            "invite the bot there, or turn on {} to have it read with {user_token} as well",
            ws.field("observe_as_person")
        ),
        (true, true) => format!("invite the bot there, or the person behind {user_token}"),
        (true, false) => {
            format!("invite the bot there, or configure {user_token} of somebody who is in it")
        }
        (false, _) => format!("the person behind {user_token} has to be in it"),
    };
    let what_to_do = if said(&["missing_scope"]) {
        "Add the scope channels:history to the token that lacks it (groups:history for a private channel, im:history for a direct message, mpim:history for a group DM) and install the app again.".to_string()
    } else if said(&["thread_not_found"]) {
        "Correct input.thread_ts in the filter, or stop observing it if the thread is deleted."
            .into()
    } else if said(&["channel_not_found"]) {
        format!("Correct input.channel in the filter; if it is right, {join}.")
    } else if said(&["not_in_channel", "no_permission", "access_denied"]) {
        format!("To hear of it, {join}.")
    } else if said(&[
        "invalid_auth",
        "not_authed",
        "account_inactive",
        "token_expired",
        "token_revoked",
    ]) {
        "Configure a token that works.".into()
    } else {
        format!(
            "Slack explains its errors at https://docs.slack.dev/reference/methods/{}.",
            refused.method
        )
    };
    Some(format!(
        "{what} in workspace {} could not be read: {error}. {what_to_do}",
        ws.name
    ))
}

fn search_failed(place: &Place, error: &str) -> Option<String> {
    let what = match place {
        Place::ForMe { .. } => "messages for you".to_string(),
        Place::Person { user, .. } => format!("what {user} writes"),
        Place::Channel { .. } | Place::Thread { .. } => return None,
    };
    let scope = match error.contains("missing_scope") {
        true => " The user token needs the scope search:read.",
        false => "",
    };
    Some(format!(
        "Slack's search for {what} in workspace {} failed: {error}.{scope}",
        place.workspace()
    ))
}

impl Poll {
    /// What Slack's lower limit costs those who observe, in words for a person.
    /// One refusal costs nothing but a wait, so it is only in the log.
    fn slowed(&self, now: Instant) -> Vec<String> {
        let slow = self.paces.iter().filter(|(_, pace)| pace.slow(now));
        let slow = slow.filter_map(|((workspace, method), _)| {
            let read = self.readings.keys().filter(|p| p.workspace() == workspace);
            let read: Vec<&Place> = read.collect();
            let searches = read.iter().any(|p| p.channel().is_none());
            let channels = read.iter().any(|p| matches!(p, Place::Channel { .. }));
            let used = match *method {
                SEARCH => searches,
                HISTORY => searches || channels,
                _ => !read.is_empty(),
            };
            if !used {
                return None;
            }
            let mut costs = String::new();
            if *method != SEARCH {
                if channels {
                    costs += " Slack may also give only 15 messages at a time, so in a busy channel or in an older thread some can be missed.";
                }
                if searches {
                    costs += " What lies beside a search match is not read until then, so of several messages written close together some can be missed.";
                }
                costs += " Slack has such a limit for an app that was installed outside its own workspace after 29 May 2025 and is not approved for the Slack Marketplace.";
            }
            Some(format!(
                "Slack refused {method} in workspace {workspace} again after a request or two, so the worker looks for new messages with it at most once in {} seconds until an hour has passed without a refusal: messages are told later.{costs}",
                SLOW.as_secs()
            ))
        });
        let mut slow: Vec<String> = slow.collect();
        slow.sort();
        slow
    }

    /// For each method and workspace that may be asked now, what has waited
    /// longest.
    fn next_jobs(&self, now: Instant) -> Vec<(Place, Job)> {
        let mut first: HashMap<(&str, &str), (Instant, &Place, Job)> = HashMap::new();
        for (place, reading) in &self.readings {
            for (due, job) in reading.jobs(place, now) {
                let key = (place.workspace(), job.method());
                let pace = self.paces.get(&(key.0.to_string(), job.method()));
                if pace.is_some_and(|pace| !pace.ready(now)) {
                    continue;
                }
                match first.get(&key) {
                    Some((earlier, other, _)) if (*earlier, *other) <= (due, place) => {}
                    _ => {
                        first.insert(key, (due, place, job));
                    }
                }
            }
        }
        first
            .into_values()
            .map(|(_, place, job)| (place.clone(), job))
            .collect()
    }

    async fn read(
        &mut self,
        deps: &Deps,
        cfg: &WorkerConfig,
        place: &Place,
        job: &Job,
        now: Instant,
    ) -> Result<Vec<MessageArrived>, Refusal> {
        let workspace = place.workspace();
        let own = deps.messages.own.of(deps, cfg, workspace).await?;
        let me = own.person.as_deref().unwrap_or_default();
        if matches!(place, Place::ForMe { .. }) && me.is_empty() {
            return Err(Refusal::Down(
                "the user token did not say whose it is".into(),
            ));
        }
        let key = |method: &'static str| (workspace.to_string(), method);
        let slow = [HISTORY, REPLIES].into_iter().any(|method| {
            let pace = self.paces.get(&key(method));
            pace.is_some_and(|pace| pace.slow(now))
        });
        let Some(reading) = self.readings.get_mut(place) else {
            return Ok(Vec::new());
        };
        let ws = cfg.workspace(Some(workspace)).map_err(Refusal::Down)?;
        // A search and what lies beside its matches.
        let searched = place.channel().is_none();
        let use_user_token = searched || reading.use_user_token || !ws.has_bot();
        let route = Route {
            workspace: Some(workspace.to_string()),
            use_user_token,
        };
        let creds = credentials(deps, job.method(), &route)
            .await
            .map_err(|e| Refusal::Down(e.to_string()))?;
        let pace = self
            .paces
            .entry(key(job.method()))
            .or_insert_with(|| Pace::every(distance(job.method())));
        pace.asked(now);
        let params = reading.params(job, place, me);
        let answer = match ask(deps, &creds, job.method(), &params).await {
            Ok(answer) => answer,
            Err(Refusal::Slower(wait)) => {
                // While it is slow, `slowed` says it.
                if !pace.slow(now) {
                    tracing::info!(
                        workspace,
                        method = job.method(),
                        wait_secs = wait.as_secs(),
                        "Slack asks for a pause after too many requests"
                    );
                }
                pace.refused(now, wait);
                return Ok(Vec::new());
            }
            Err(refusal)
                if refusal.is_about_access()
                    && !use_user_token
                    && ws.has_user()
                    && !place.bot_only() =>
            {
                reading.ask_the_person(&refusal);
                return Ok(Vec::new());
            }
            Err(refusal) => {
                // The search itself goes on without it.
                if let (Job::Beside(beside), Refusal::Refused(_)) = (job, &refusal) {
                    tracing::debug!(error = %refusal, ?place, "nothing was read beside a match");
                    reading.give_up(beside, &refusal);
                    return Ok(Vec::new());
                }
                if refusal == Refusal::Refused("thread_not_found".into()) {
                    if let Job::Thread(thread) = job {
                        reading.look.owed.remove(thread);
                        return Ok(Vec::new());
                    }
                    reading.gone = true;
                }
                return Err(refusal);
            }
        };
        // The events come to the bot, so not where only the person is.
        let events = ws.is_default && cfg.bridge_enabled() && !use_user_token;
        let next = if events { BESIDE_EVENTS } else { INTERVAL };
        let mut news = reading.take(job, place, &answer, now, next, me);
        if slow {
            // Room for the conversations somebody names.
            reading.leave_out_extras();
        }
        news.sort_by(|a, b| text(&a.raw, "ts").cmp(&text(&b.raw, "ts")));
        let context = Context {
            cfg,
            own: &own,
            workspace,
            use_user_token,
            searched,
        };
        let beside = match job {
            Job::Beside(beside) => Some(beside.channel.as_str()),
            _ => None,
        };
        Ok(news
            .iter()
            .filter_map(|news| {
                let named = || text(&news.raw["channel"], "id");
                let channel = place.channel().or(beside).or_else(named)?;
                context.message(channel, news)
            })
            .filter(|message| message.for_me || !matches!(place, Place::ForMe { .. }))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(name: &str) -> Place {
        Place::Channel {
            workspace: "default".into(),
            channel: name.into(),
            bot_only: false,
        }
    }

    fn cfg() -> WorkerConfig {
        WorkerConfig {
            bot_token: "xoxb-1".into(),
            ..WorkerConfig::default()
        }
    }

    #[test]
    fn a_filter_names_the_conversations_to_read() {
        let one = json!({ "$and": [{ "input.channel": { "$eq": "C1" } }, { "input.user": { "$eq": "U1" } }] });
        assert_eq!(places(&one, &cfg()), [channel("C1")]);
        let two = json!({ "$and": [{ "input.channel": { "$in": ["C1", "C2"] } }] });
        assert_eq!(places(&two, &cfg()), [channel("C1"), channel("C2")]);
        let thread = json!({ "$and": [{ "input.channel": { "$eq": "C1" } }, { "input.thread_ts": { "$eq": "10.1" } }] });
        assert_eq!(
            places(&thread, &cfg()),
            [Place::Thread {
                workspace: "default".into(),
                channel: "C1".into(),
                thread_ts: "10.1".into(),
                bot_only: false,
            }]
        );
        let person = json!({ "$and": [{ "input.user": { "$eq": "U1" } }] });
        assert_eq!(
            places(&person, &cfg()),
            [Place::Person {
                workspace: "default".into(),
                user: "U1".into()
            }]
        );
        for nothing in [
            json!({}),
            json!({ "$and": [{ "input.own": { "$eq": false } }] }),
            json!({ "$and": [{ "input.for_me": { "$eq": false } }] }),
            json!({ "$and": [{ "input.for_me": { "$in": [true, false] } }] }),
            json!({ "$and": [{ "input.for_me": { "$ne": false } }] }),
            json!({ "$and": [{ "input.channel": { "$ne": "C1" } }] }),
            json!({ "$and": [{ "$not": { "$and": [{ "input.channel": { "$eq": "C1" } }] } }] }),
            json!({ "$and": [{ "input.channel": { "$eq": "C1" } }, { "input.workspace": { "$eq": "nope" } }] }),
        ] {
            assert!(places(&nothing, &cfg()).is_empty(), "{nothing}");
        }
    }

    #[test]
    fn a_filter_tells_which_of_its_workspaces_are_not_configured() {
        let mut cfg = cfg();
        cfg.workspaces.insert("acme".into(), Default::default());
        let unknown = |rule: Value, cfg: &WorkerConfig| {
            workspaces(&json!({ "$and": [{ "input.workspace": rule }] }), cfg).1
        };
        assert_eq!(unknown(json!({ "$eq": "acmee" }), &cfg), ["acmee"]);
        assert!(unknown(json!({ "$in": ["default", "acme"] }), &cfg).is_empty());
        assert_eq!(unknown(json!({ "$in": ["acme", "nope"] }), &cfg), ["nope"]);
        assert!(unknown(json!({ "$ne": "nope" }), &cfg).is_empty());
        // The events of a default workspace with a name carry that name.
        cfg.default_workspace = Some("acme".into());
        assert_eq!(unknown(json!({ "$eq": "default" }), &cfg), ["default"]);
    }

    #[test]
    fn an_observer_alone_has_nothing_read_as_the_person() {
        let mut cfg = WorkerConfig {
            user_token: Some("xoxp-1".into()),
            ..cfg()
        };
        let there = json!({ "$and": [{ "input.for_me": { "$eq": true } }, { "input.channel": { "$eq": "C1" } }] });
        let by = json!({ "$and": [{ "input.user": { "$eq": "U1" } }] });
        let as_bot = places(&there, &cfg);
        assert_eq!(as_bot.len(), 1);
        assert!(as_bot[0].channel() == Some("C1") && as_bot[0].bot_only());
        assert!(places(&by, &cfg).is_empty());
        cfg.observe_as_person = true;
        let as_person = places(&there, &cfg);
        assert!(as_person.len() == 2 && !as_person.iter().any(Place::bot_only));
        assert_eq!(places(&by, &cfg).len(), 1);
        // A user token alone reads everything, as every function does then.
        cfg.observe_as_person = false;
        cfg.bot_token = String::new();
        assert_eq!(places(&there, &cfg), as_person);
    }

    #[test]
    fn an_observer_whose_search_is_off_is_told_what_it_still_hears() {
        let user = json!({ "$and": [{ "input.user": { "$eq": "U1" } }] });
        let for_me = json!({ "$and": [{ "input.for_me": { "$eq": true } }] });
        let with_channel = json!({ "$and": [{ "input.for_me": { "$eq": true } }, { "input.channel": { "$eq": "C1" } }] });
        let mut cfg = WorkerConfig {
            user_token: Some("xoxp-1".into()),
            ..cfg()
        };
        let said = |filters: &Value, cfg: &WorkerConfig| -> String {
            let all = searches_not_allowed(&[("sub_1".into(), filters.clone())], cfg);
            all.into_iter().collect()
        };
        for filters in [&user, &for_me] {
            let said = said(filters, &cfg);
            assert!(said.contains("hears nothing of its own"), "{said}");
        }
        let both = said(&with_channel, &cfg);
        assert!(
            both.contains("input.for_me and input.channel hears only of what the bot can read"),
            "{both}"
        );
        cfg.signing_secret = Some("s".into());
        cfg.public_base_url = Some("https://engine.example".into());
        let bridged = said(&user, &cfg);
        assert!(
            bridged.contains("hears only of what the bot can read"),
            "{bridged}"
        );
        cfg.observe_as_person = true;
        assert!(said(&user, &cfg).is_empty());
    }

    #[test]
    fn a_person_is_heard_of_through_slacks_events_only_where_they_come() {
        let mut cfg = cfg();
        let person = |workspace: &str| Place::Person {
            workspace: workspace.into(),
            user: "U1".into(),
        };
        let nobody = no_user_token(&person("default"), &cfg).unwrap();
        assert!(nobody.contains("nothing looks for what U1 writes in workspace default. Add a user token with the scope search:read and turn on observe_as_person."), "{nobody}");
        cfg.signing_secret = Some("s".into());
        cfg.public_base_url = Some("https://engine.example".into());
        let acme = crate::workspaces::WorkspaceConfig {
            bot_token: Some("xoxb-2".into()),
            ..Default::default()
        };
        cfg.workspaces.insert("acme".into(), acme);
        let events = no_user_token(&person("default"), &cfg).unwrap();
        assert!(
            events.contains("only heard of through Slack's events"),
            "{events}"
        );
        let elsewhere = no_user_token(&person("acme"), &cfg).unwrap();
        assert!(elsewhere.contains("nothing looks for"), "{elsewhere}");
    }

    #[test]
    fn an_observer_that_can_hear_nothing_is_a_problem_with_what_to_do() {
        let of = |filters: Value, cfg: &WorkerConfig| -> Vec<String> {
            let all = unheard(&[("sub_1".into(), filters)], cfg);
            all.into_iter().collect()
        };
        let nothing = [
            json!({}),
            json!({ "$and": [{ "input.own": { "$eq": false } }] }),
            json!({ "$and": [{ "input.channel": { "$ne": "C1" } }] }),
            json!({ "$and": [{ "input.thread_ts": { "$eq": "10.1" } }] }),
            json!({ "$and": [{ "input.for_me": { "$eq": false } }] }),
            json!({ "$and": [{ "$or": [{ "input.channel": { "$eq": "C1" } }, { "input.channel": { "$eq": "C2" } }] }] }),
        ];
        for filters in &nothing {
            let said = of(filters.clone(), &cfg());
            assert_eq!(said.len(), 1, "{filters}");
            assert!(said[0].starts_with("Observer sub_1 "), "{said:?}");
            let advice = "At the top of the filter, not inside $or, name input.channel with $eq or $in, input.user the same way, or input.for_me with $eq true; the last two also need user_token and observe_as_person. Or turn on the bridge for Slack's events.";
            assert!(said[0].ends_with(advice), "{said:?}");
        }
        let user_token = Some("xoxp-1".to_string());
        let both = WorkerConfig {
            user_token: user_token.clone(),
            ..cfg()
        };
        let said = of(json!({}), &both);
        assert!(
            said[0].contains("the last two also need observe_as_person. Or turn"),
            "{said:?}"
        );
        let person = WorkerConfig {
            user_token,
            ..WorkerConfig::default()
        };
        let said = of(json!({}), &person);
        assert!(
            said[0].ends_with(
                "with $eq true. Or turn on the bridge for Slack's events, with a bot token."
            ),
            "{said:?}"
        );
        for path in ["input.channel", "input.user"] {
            let named = json!({ "$and": [{ path: { "$eq": "X1" } }] });
            assert!(of(named, &cfg()).is_empty(), "{path}");
        }
        // Slack's events bring the default workspace, and no other.
        let mut bridged = WorkerConfig {
            signing_secret: Some("s".into()),
            public_base_url: Some("https://engine.example".into()),
            ..cfg()
        };
        let acme = crate::workspaces::WorkspaceConfig {
            bot_token: Some("xoxb-2".into()),
            ..Default::default()
        };
        bridged.workspaces.insert("acme".into(), acme);
        assert!(of(nothing[1].clone(), &bridged).is_empty());
        let both = json!({ "$and": [{ "input.workspace": { "$in": ["default", "acme"] } }] });
        let said = of(both, &bridged);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("workspace acme"), "{said:?}");
        // Without the default workspace and with no other named, nothing is left.
        let without_default = [
            json!({ "$and": [{ "input.workspace": { "$ne": "default" } }, { "input.channel": { "$eq": "C1" } }] }),
            json!({ "$and": [{ "input.workspace": { "$nin": ["default"] } }] }),
            json!({ "$and": [{ "$or": [{ "input.workspace": { "$eq": "acme" } }, { "input.workspace": { "$in": ["b"] } }] }] }),
            json!({ "$and": [{ "$not": { "$and": [{ "input.workspace": { "$eq": "default" } }] } }, { "input.channel": { "$eq": "C1" } }] }),
            json!({ "$and": [{ "input.workspace": { "$prefix": "ac" } }] }),
            json!({ "$and": [{ "input.workspace": { "$eq": "default" } }, { "input.workspace": { "$ne": "default" } }] }),
        ];
        for filters in &without_default {
            assert!(places(filters, &bridged).is_empty(), "{filters}");
            let said = of(filters.clone(), &bridged);
            assert_eq!(said.len(), 1, "{filters}");
            assert!(said[0].contains("rules out every one it names"), "{said:?}");
            assert!(said[0].ends_with("configured: default, acme."), "{said:?}");
        }
        let one_left = json!({ "$and": [{ "input.workspace": { "$in": ["default", "acme"], "$ne": "default" } }, { "input.channel": { "$eq": "C1" } }] });
        let left: Vec<_> = places(&one_left, &bridged)
            .iter()
            .map(|p| p.workspace().to_string())
            .collect();
        assert_eq!(left, ["acme"]);
        let not_in_one_channel = json!({ "$not": { "$and": [{ "input.workspace": { "$eq": "default" } }, { "input.channel": { "$eq": "C1" } }] } });
        for clause in [
            json!({ "input.workspace": { "$ne": "acme" } }),
            json!({ "input.workspace": { "$nin": ["acme"] } }),
            not_in_one_channel,
        ] {
            let filters = json!({ "$and": [clause] });
            assert!(of(filters.clone(), &bridged).is_empty(), "{filters}");
        }
        // An unknown workspace has a problem of its own.
        let nope = json!({ "$and": [{ "input.workspace": { "$eq": "nope" } }] });
        assert!(of(nope, &bridged).is_empty());
    }

    #[test]
    fn a_filter_on_for_me_asks_for_what_is_for_the_person() {
        let mine = Place::ForMe {
            workspace: "default".into(),
        };
        let any = json!({ "$and": [{ "input.for_me": { "$eq": true } }] });
        assert_eq!(places(&any, &cfg()), std::slice::from_ref(&mine));
        // One search finds them all, whoever writes.
        let by = json!({ "$and": [{ "input.for_me": { "$eq": true } }, { "input.user": { "$eq": "U1" } }] });
        assert_eq!(places(&by, &cfg()), std::slice::from_ref(&mine));
        let there = json!({ "$and": [{ "input.for_me": { "$in": [true] } }, { "input.channel": { "$eq": "C1" } }] });
        assert_eq!(places(&there, &cfg()), [mine, channel("C1")]);
    }

    #[test]
    fn the_conversation_that_waited_longest_is_asked_first_and_one_at_a_time() {
        let now = Instant::now();
        let mut poll = Poll::default();
        for (name, waited) in [("C1", 1), ("C2", 9), ("C3", 5)] {
            let mut reading = Reading::new(Look::from("10.0"), now);
            reading.due = now - Duration::from_secs(waited);
            reading.not_before = reading.due;
            poll.readings.insert(channel(name), reading);
        }
        assert_eq!(poll.next_jobs(now), [(channel("C2"), Job::Newest)]);
        poll.paces
            .entry(("default".into(), Job::Newest.method()))
            .or_insert_with(|| Pace::every(distance(HISTORY)))
            .asked(now);
        assert!(poll.next_jobs(now).is_empty());
    }
}
