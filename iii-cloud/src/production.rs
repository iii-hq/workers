//! A hand-off that may act on production: every open screen of the person's hears it at once, with who said
//! so as far as the worker knows, and stops it with `iii-cloud::handoff::stop`. `screen.rs` says why it is told and not
//! only checked.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ctx::Ctx;
use crate::power::{Given, Reach};
use crate::store::State;
use crate::types::*;

/// How long one stays here after it can't act there any more: long enough for whoever was away.
const HOURS: i64 = 24;

/// A hand-off that may act on production, or was let to in the last 24 hours.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InProduction {
    /// `iii-cloud::handoff::stop {id}` ends it, from anywhere, in one call.
    pub handoff_id: String,
    /// What it is about. Part of it may be a log line: show it as text.
    pub title: String,
    /// What its chat is called, as Activity and iii cloud show it, where `title` is only the error it is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub environment_id: String,
    pub environment: Option<String>,
    pub cloud_project_id: Option<String>,
    pub project: Option<String>,
    pub session_id: Option<String>,
    /// It may act there now. False: it was stopped or done, or it goes less far by now.
    pub now: bool,
    /// The last time somebody gave it: when, by which connection, from which kind of screen, and whether it was on the
    /// device that started the hand-off. `iii-cloud::handoffs` has all of them, and keeps them.
    pub given: Given,
}

/// `iii-cloud::on-change` of kind `production`: all of them now, as `status.production` has them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Production {
    pub handoffs: Vec<InProduction>,
}

/// Every one of them, the last given first.
pub fn list(ctx: &Ctx, s: &State) -> Vec<InProduction> {
    let last = |given: &[Given]| {
        let one = given.iter().rev().find(|g| g.reach == Reach::Production);
        one.cloned()
    };
    let going = s.handoffs.iter().filter_map(|h| {
        let given = last(&h.live.given)?;
        let row = crate::history::row(h);
        Some(of(&row, crate::power::may_act_there(ctx, h), given))
    });
    let past = s
        .past_handoffs
        .iter()
        .filter_map(|row| Some(of(row, false, last(&row.given)?)));
    let mut all: Vec<InProduction> = going
        .chain(past)
        .filter(|p| p.now || is_recent(&p.given.at))
        .collect();
    all.sort_by(|a, b| b.given.at.cmp(&a.given.at));
    all
}

fn of(row: &crate::history::HandoffRow, now: bool, given: Given) -> InProduction {
    InProduction {
        handoff_id: row.id.clone(),
        title: row.title.clone(),
        name: (row.kind == HandoffKind::LiveFix && row.moment.is_some())
            .then(|| crate::live::name(row.environment.as_deref())),
        environment_id: row.environment_id.clone(),
        environment: row.environment.clone(),
        cloud_project_id: row.cloud_project_id.clone(),
        project: row.project.clone(),
        session_id: row.session_id.clone(),
        now,
        given,
    }
}

fn is_recent(at: &str) -> bool {
    at.parse::<chrono::DateTime<chrono::Utc>>()
        .is_ok_and(|t| chrono::Utc::now() - t < chrono::Duration::hours(HOURS))
}

/// Tell every screen, when it is not as it was last told. One that was given and taken back at once is told too: it
/// stays in the list.
pub fn tell(ctx: &Ctx) {
    let mut told = ctx.told.lock().unwrap_or_else(|e| e.into_inner());
    let now = ctx.store.read(|s| list(ctx, s));
    if *told == now {
        return;
    }
    let open = now.iter().filter(|p| p.now).count();
    let summary = match now.first() {
        Some(p) => {
            let place = [p.project.as_deref(), p.environment.as_deref()];
            format!(
                "an agent {} act on production in {}: said on {}{}",
                if p.now { "may" } else { "can no longer" },
                place.into_iter().flatten().collect::<Vec<_>>().join(", "),
                p.given
                    .screen
                    .map_or("something that is no screen", |s| s.place()),
                match (p.given.known_device, p.given.new_connection) {
                    (Some(false), _) => ", not on the device that started it",
                    (None, Some(true)) => ", which connected after the hand-off began",
                    _ => "",
                }
            )
        }
        None => "no agent may act on production".into(),
    };
    let record = Production { handoffs: now };
    ctx.emit(
        EventKind::Production,
        "current",
        open == 0,
        summary,
        &record,
    );
    *told = record.handoffs;
}
