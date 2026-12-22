//! "Fix ready" (§6.2.5): an agent finished a fix and only the person puts it live, so it waits
//! for them in Needs you, as one `action_required` of that work.
//!
//! The `fixes` table says how a fix goes, and the memory of the link says what is live. The items
//! follow the two: [`fixes`] leaves open exactly what waits now, however many times it runs, so a
//! restart in the middle neither loses an item nor raises it twice.

use std::sync::Arc;

use iii_activity::{
    AttentionRecord, AttentionSeverity, AttentionState, AttentionSubject, Authority, now_ms,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{action, close_and_tell, item};
use crate::ctx::Ctx;
use crate::federation::cloud::{self, Environment};
use crate::ingest::{ATTENTION, Emit};
use crate::store::rows;
use crate::types::AttentionEvent;

const PREFIX: &str = "control-plane:fix:";
/// The type of the item's subject. Only a `function_id` leaves the machine.
const SUBJECT: &str = "fix";
/// Why an item closed when what broke is live again and the fix is not needed: it stays closed.
const LIVE_AGAIN: &str = "live_again";

/// A fix that is ready and waits for the person.
struct Ready {
    activity: String,
    project: Option<String>,
    environment: String,
    about: String,
    deployment: Option<String>,
    incident: Option<String>,
    files: u32,
    commit: String,
    /// Why iii cloud refused it, when the person tried already.
    refused: Option<String>,
}

/// What an item knows of its fix, in its subject. Never in its id, which leaves the machine: iii
/// cloud is not told which deployment or incident the work is about.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Of {
    environment: String,
    about: String,
    commit: String,
    /// The number of what was live when it was raised.
    live: Option<u32>,
}

struct Raised {
    id: String,
    activity: String,
    state: String,
    title: String,
    description: String,
    why: Option<String>,
    of: Of,
}

impl Ready {
    fn has(&self, item: &Raised) -> bool {
        self.activity == item.activity
            && self.environment == item.of.environment
            && self.about == item.of.about
    }

    /// The deployment that put right what broke, when it was not this fix.
    fn live_again(&self, seen: &[Environment], before: Option<u32>) -> Option<u32> {
        let environment = seen.iter().find(|e| e.id == self.environment)?;
        let live = environment.current.as_ref()?;
        let newest = environment.latest.as_ref();
        // Newer than what was live when the fix began to wait; at first, the newest of all.
        let newer = before.map_or(newest.is_some_and(|d| d.id == live.id), |n| live.number > n);
        let over = if let Some(failed) = &self.deployment {
            // The same one, on a retry; else any that came after it.
            live.id == *failed || newer && !live.rollback && newest.is_none_or(|d| d.id != *failed)
        } else {
            let sick = |kind: &str| matches!(kind, "crash_loop" | "start_failed");
            self.incident.is_some()
                && newer
                && !live.rollback
                && environment.health.as_deref() == Some("healthy")
                && !environment.needs.iter().any(|n| sick(&n.kind))
        };
        over.then_some(live.number)
    }

    fn title(&self) -> String {
        let what = match self.about.as_str() {
            "unpublished" => "Ready to deploy",
            _ => "Fix ready",
        };
        match self.files {
            0 => what.to_owned(),
            1 => format!("{what} · 1 file"),
            n => format!("{what} · {n} files"),
        }
    }

    /// What the person gets when they deploy it.
    fn description(&self, seen: &[Environment]) -> String {
        if let Some(code) = &self.refused {
            return refusal(code);
        }
        let place = seen
            .iter()
            .find(|e| e.id == self.environment)
            .map_or("iii cloud", |e| &e.name);
        let gain = if self.about == "unpublished" {
            format!("Deploy it to put your commits live in {place}.")
        } else if self.deployment.is_some() {
            format!("Deploy it to get your change live in {place}.")
        } else {
            format!("Deploy it to get {place} working again.")
        };
        format!("Checked on this machine. {gain}")
    }

    fn record(&self, seen: &[Environment], live: Option<u32>, now: i64) -> AttentionRecord {
        let of = Of {
            environment: self.environment.clone(),
            about: self.about.clone(),
            commit: self.commit.clone(),
            live,
        };
        AttentionRecord {
            created_at: now,
            subject: Some(AttentionSubject {
                kind: SUBJECT.into(),
                value: json!(of).to_string(),
                words: None,
                words_cut: false,
            }),
            ..item(
                format!("{PREFIX}{}", uuid::Uuid::new_v4().simple()),
                Some(self.activity.clone()),
                "action_required",
                AttentionSeverity::Warning,
                self.title(),
                self.description(seen),
                vec![
                    action("deploy", "Deploy the fix", Some("primary")),
                    action("dismiss", "Dismiss", None),
                ],
            )
        }
    }
}

/// A refusal of "Deploy the fix": what happened, and what to do.
fn refusal(code: &str) -> String {
    match code {
        "not_ready" => "Checked before the last change. Ask the agent to check it again.".into(),
        "values_changed" => {
            "A setting changed since the check. Ask the agent to check it again.".into()
        }
        "deploy_busy" => "Another deployment is on its way. Try again when it ends.".into(),
        "signed_out" => "This machine is signed out of iii cloud. Sign in, then try again.".into(),
        "worker_missing" => {
            "The iii-cloud worker isn't running on this machine. Nothing changed: start it, then try again.".into()
        }
        "worker_silent" => {
            "The iii-cloud worker on this machine didn't answer. Nothing changed: try again.".into()
        }
        // It may have gone: asked again, the worker answers with the same deployment.
        "no_answer" | "cloud_unreachable" => {
            "iii cloud didn't say if it took it. It's safe to try again.".into()
        }
        code => format!("iii cloud didn't take it ({code}). Open the chat to see what it needs."),
    }
}

fn ready(conn: &Connection) -> rusqlite::Result<Vec<Ready>> {
    conn.prepare_cached(
        "SELECT f.activity_id, a.project_id, f.environment_id, f.about, f.deployment_id, f.incident_id,
                COALESCE(json_extract(f.last, '$.files'), 0), COALESCE(json_extract(f.last, '$.commit'), ''),
                json_extract(f.last, '$.deploy.why')
         FROM fixes f JOIN activities a ON a.id = f.activity_id
         WHERE f.closed_at IS NULL AND json_extract(f.last, '$.state') = 'ready'
           AND COALESCE(json_extract(f.last, '$.deploy.state'), 'refused') = 'refused'",
    )?
    .query_map([], |r| {
        Ok(Ready {
            activity: r.get(0)?,
            project: r.get(1)?,
            environment: r.get(2)?,
            about: r.get(3)?,
            deployment: r.get(4)?,
            incident: r.get(5)?,
            files: r.get(6)?,
            commit: r.get(7)?,
            refused: r.get(8)?,
        })
    })?
    .collect()
}

/// The items of the fixes, the newest first.
fn raised(conn: &Connection) -> rusqlite::Result<Vec<Raised>> {
    conn.prepare_cached(
        "SELECT id, COALESCE(activity_id, ''), state, COALESCE(title, ''), COALESCE(description, ''),
                CASE WHEN json_valid(resolved_by) THEN json_extract(resolved_by, '$.reason') END,
                CASE WHEN json_valid(subject) THEN json_extract(subject, '$.value') END
         FROM attention WHERE source = 'control-plane' AND substr(id, 1, ?2) = ?1
         ORDER BY created_at DESC, rowid DESC",
    )?
    .query_map(params![PREFIX, PREFIX.len() as i64], |r| {
        let of: Option<String> = r.get(6)?;
        Ok(Raised {
            id: r.get(0)?,
            activity: r.get(1)?,
            state: r.get(2)?,
            title: r.get(3)?,
            description: r.get(4)?,
            why: r.get(5)?,
            of: of
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
        })
    })?
    .collect()
}

/// Leaves open exactly the fixes that wait for the person.
pub async fn fixes(ctx: &Ctx) {
    let waiting = ctx.store.with_conn(ready).unwrap_or_default();
    // Read before the transaction: the memory of the link reads the store too.
    let mut projects: Vec<String> = waiting.into_iter().filter_map(|f| f.project).collect();
    projects.sort();
    projects.dedup();
    let seen: Vec<Environment> = projects
        .iter()
        .filter_map(|project| cloud::of(ctx, project))
        .flat_map(|status| status.folders)
        .flat_map(|folder| folder.projects)
        .flat_map(|project| project.environments)
        .collect();
    let events = ctx
        .store
        .with_tx(|conn| settle(conn, &seen, now_ms()))
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "the fixes that wait for the person were not read");
            vec![]
        });
    if !events.is_empty() {
        let emit = |event| Emit {
            function: ATTENTION,
            payload: json!(event),
        };
        ctx.send(events.into_iter().map(emit).collect()).await;
    }
}

fn settle(
    conn: &Connection,
    seen: &[Environment],
    now: i64,
) -> rusqlite::Result<Vec<AttentionEvent>> {
    let ready = ready(conn)?;
    let raised = raised(conn)?;
    let mut events = vec![];
    let mut tell = |id: &str, op: &str, cp_rev: i64| {
        events.push(AttentionEvent {
            item_id: id.to_owned(),
            op: op.into(),
            cp_rev,
            kind: "action_required".into(),
            severity: "warning".into(),
        });
    };
    for item in raised.iter().filter(|i| i.state == "open") {
        let fix = ready.iter().find(|f| f.has(item));
        let again = fix.and_then(|f| f.live_again(seen, item.of.live));
        if let (Some(fix), None) = (fix, again) {
            // The link was not read yet, as after a restart: nothing new to say.
            if live_in(seen, fix).is_none() && fix.refused.is_none() {
                continue;
            }
            let now_says = fix.record(seen, item.of.live.or_else(|| live_in(seen, fix)), now);
            let subject = json!(now_says.subject);
            if (&item.title, &item.description) != (&now_says.title, &now_says.description)
                || subject["value"] != json!(json!(item.of).to_string())
            {
                let rev = rows::next_rev(conn)?;
                conn.execute(
                    "UPDATE attention SET title = ?2, description = ?3, subject = ?4, cp_rev = ?5 WHERE id = ?1",
                    params![item.id, now_says.title, now_says.description, subject.to_string(), rev],
                )?;
                tell(&item.id, "set", rev);
            }
            continue;
        }
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET state = 'resolved', resolved_at = ?2, resolved_by = ?3, cp_rev = ?4,
                    title = COALESCE(?5, title) WHERE id = ?1",
            params![item.id, now, closed_by(again).to_string(), rev, again.map(live_again_title)],
        )?;
        tell(&item.id, "clear", rev);
    }
    for fix in &ready {
        let last = raised.iter().find(|i| fix.has(i));
        // Put aside by the person, or not needed any more: until the agent makes another commit.
        let over = |i: &Raised| {
            i.of.commit == fix.commit
                && (i.state == "dismissed" || i.why.as_deref() == Some(LIVE_AGAIN))
        };
        if last.is_some_and(|i| i.state == "open" || over(i)) {
            continue;
        }
        let again = fix.live_again(seen, last.and_then(|i| i.of.live));
        let mut record = fix.record(seen, live_in(seen, fix), now);
        // The same work waits again, as after a refusal: one fix is one item.
        if let (Some(i), None) = (last.filter(|i| i.of.commit == fix.commit), again) {
            let rev = rows::next_rev(conn)?;
            conn.execute(
                "UPDATE attention SET state = 'open', created_at = ?2, resolved_at = NULL, resolved_by = NULL,
                        title = ?3, description = ?4, cp_rev = ?5 WHERE id = ?1",
                params![i.id, now, record.title, record.description, rev],
            )?;
            tell(&i.id, "set", rev);
            continue;
        }
        let rev = rows::next_rev(conn)?;
        if let Some(number) = again {
            // It was over before anybody was told: kept closed, so nothing raises it later.
            record.title = live_again_title(number);
            record.state = AttentionState::Resolved;
            record.resolved_at = Some(now);
            record.resolved_by = Some(closed_by(again));
        } else {
            tell(&record.id, "set", rev);
        }
        rows::attention_put(conn, &record, rev)?;
    }
    Ok(events)
}

fn live_in(seen: &[Environment], fix: &Ready) -> Option<u32> {
    let environment = seen.iter().find(|e| e.id == fix.environment)?;
    environment.current.as_ref().map(|live| live.number)
}

fn live_again_title(number: u32) -> String {
    format!("Live again since #{number}")
}

fn closed_by(again: Option<u32>) -> Value {
    match again {
        Some(number) => json!({ "type": "system", "reason": LIVE_AGAIN, "deployment": number }),
        None => json!({ "type": "system", "reason": "no_longer_waits" }),
    }
}

/// The person's "Deploy the fix", from the item.
pub(super) async fn deploy(ctx: &Arc<Ctx>, id: &str, by: &Authority) -> Value {
    let item = ctx
        .store
        .with_conn(raised)
        .unwrap_or_default()
        .into_iter()
        .find(|i| i.id == id);
    let sent = match &item {
        Some(i) => put_live(ctx, &i.activity, Some(&i.of.environment), by).await,
        None => Err("not_ready".into()),
    };
    match sent {
        Ok(()) => json!({ "status": "completed" }),
        Err(code) => json!({ "status": "refused", "message": refusal(&code), "reason": code }),
    }
}

/// Puts the fix of a conversation live, for whoever asked and wherever they did: its item closes as
/// theirs, and a refusal opens it again. How the deploy goes from there is in `fixes`.
pub(crate) async fn put_live(
    ctx: &Arc<Ctx>,
    activity: &str,
    environment: Option<&str>,
    by: &Authority,
) -> Result<(), String> {
    let mut open = ctx.store.with_conn(raised).unwrap_or_default();
    open.retain(|i| {
        i.state == "open"
            && i.activity == activity
            && environment.is_none_or(|e| i.of.environment == e)
    });
    // With more than one, the deploy asks which: none of them is on its way.
    if let [one] = &open[..] {
        close_and_tell(ctx, &one.id, by, "resolved").await;
    }
    let sent = crate::federation::fixes::deploy(ctx, activity, environment).await;
    fixes(ctx).await;
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// What a refusal says is what happened: only iii cloud's silence is iii cloud's.
    #[test]
    fn a_refusal_says_who_did_not_answer() {
        for code in ["worker_missing", "worker_silent"] {
            let said = refusal(code);
            assert!(said.starts_with("The iii-cloud worker"), "{code}: {said}");
            assert!(said.contains("Nothing changed"), "{code}: {said}");
        }
        // Too long to answer may be after it took it.
        assert_eq!(refusal("cloud_unreachable"), refusal("no_answer"));
    }

    const FAILED: &str = "d42";

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute_batch("INSERT INTO activities (id, kind, project_id) VALUES ('s1', 'agent.session', 'p1');")
            })
            .unwrap();
        store
    }

    /// The worker's word on the fix of `about`, and the settling that follows it.
    fn told(store: &Store, about: &str, last: Value, seen: &Value) -> Vec<String> {
        let (deployment, incident) = match about {
            "i1" => (None, Some(about)),
            "errors" | "unpublished" => (None, None),
            _ => (Some(about), None),
        };
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO fixes (activity_id, environment_id, about, deployment_id, incident_id, at, last, closed_at)
                     VALUES ('s1', 'e1', ?1, ?2, ?3, 1, ?4, ?5)",
                    params![about, deployment, incident, last.to_string(), last["closed"].as_i64()],
                )
                .map(|_| ())
            })
            .unwrap();
        again(store, seen)
    }

    fn again(store: &Store, seen: &Value) -> Vec<String> {
        let seen: Vec<Environment> = serde_json::from_value(json!([seen])).unwrap();
        static NOW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
        let now = NOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let events = store.with_tx(|c| settle(c, &seen, now)).unwrap();
        events.into_iter().map(|e| e.op).collect()
    }

    /// `(state, title)` of every item, in the order they were raised.
    fn items(store: &Store) -> Vec<(String, String)> {
        let mut all = store.with_conn(raised).unwrap();
        all.reverse();
        all.into_iter().map(|i| (i.state, i.title)).collect()
    }

    fn open(title: &str) -> (String, String) {
        ("open".into(), title.into())
    }

    fn closed(title: &str) -> (String, String) {
        ("resolved".into(), title.into())
    }

    fn a_ready(files: u32, commit: &str) -> Value {
        json!({ "state": "ready", "files": files, "commit": commit })
    }

    /// Production with #41 live, and #42, the newest, broken.
    fn broken() -> Value {
        json!({ "id": "e1", "name": "production", "production": true, "health": "healthy",
            "current": { "id": "d41", "number": 41 }, "latest": { "id": FAILED, "number": 42, "status": "failed" } })
    }

    fn serving(id: &str, number: u32) -> Value {
        json!({ "id": "e1", "name": "production", "health": "healthy", "current": { "id": id, "number": number } })
    }

    #[test]
    fn a_fix_waits_once_from_ready_until_it_goes_up() {
        let store = store();
        let working = json!({ "state": "working" });
        assert!(told(&store, FAILED, working.clone(), &broken()).is_empty());
        assert_eq!(told(&store, FAILED, a_ready(3, "a"), &broken()), ["set"]);
        // Read again, or after a restart, with the link still unread: the same one.
        assert!(again(&store, &broken()).is_empty());
        assert!(again(&store, &json!({ "id": "other" })).is_empty());
        assert_eq!(items(&store), [open("Fix ready · 3 files")]);
        let said = store.with_conn(raised).unwrap().remove(0);
        assert_eq!(
            said.description,
            "Checked on this machine. Deploy it to get your change live in production."
        );

        // The person asked the agent for more: the same one waits again when the agent ends.
        assert_eq!(told(&store, FAILED, working.clone(), &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, a_ready(3, "a"), &broken()), ["set"]);
        assert_eq!(items(&store), [open("Fix ready · 3 files")]);
        // Another commit is another one to look at.
        assert_eq!(told(&store, FAILED, working, &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, a_ready(1, "b"), &broken()), ["set"]);
        assert_eq!(
            items(&store),
            [closed("Fix ready · 3 files"), open("Fix ready · 1 file")]
        );

        // On its way it waits for nobody; refused, it does, and says why.
        let going = |state: &str| {
            let mut last = a_ready(1, "b");
            last["deploy"] =
                json!({ "state": state, "why": (state == "refused").then_some("values_changed") });
            last
        };
        assert_eq!(told(&store, FAILED, going("sending"), &broken()), ["clear"]);
        assert_eq!(told(&store, FAILED, going("refused"), &broken()), ["set"]);
        let said = store.with_conn(raised).unwrap().remove(0);
        assert_eq!(said.description, refusal("values_changed"));
        let mut sent = going("sent");
        sent["closed"] = json!(5);
        assert_eq!(told(&store, FAILED, sent, &serving("d43", 43)), ["clear"]);
        assert!(again(&store, &serving("d43", 43)).is_empty());
        assert!(items(&store).iter().all(|(state, _)| state == "resolved"));
    }

    #[test]
    fn it_ends_when_the_person_stops_the_agent_or_puts_it_aside() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        assert_eq!(
            told(&store, FAILED, json!({ "state": "stopped" }), &broken()),
            ["clear"]
        );
        assert!(again(&store, &broken()).is_empty());

        told(&store, FAILED, a_ready(2, "b"), &broken());
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE attention SET state = 'dismissed' WHERE state = 'open'",
                    [],
                )
            })
            .unwrap();
        assert!(again(&store, &broken()).is_empty(), "it stays put aside");
        assert_eq!(told(&store, FAILED, a_ready(2, "c"), &broken()), ["set"]);
    }

    #[test]
    fn another_change_that_is_live_ends_it_and_a_rollback_does_not() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        let mut back = serving("d43", 43);
        back["current"]["rollback"] = json!(true);
        assert!(again(&store, &back).is_empty(), "the change is still out");
        assert_eq!(again(&store, &serving("d44", 44)), ["clear"]);
        assert_eq!(items(&store), [closed("Live again since #44")]);
        // One more on its way does not bring it back.
        let mut next = serving("d44", 44);
        next["latest"] = json!({ "id": "d45", "number": 45, "status": "queued" });
        assert!(again(&store, &next).is_empty());

        // It was over before the agent ended: nobody is told, then or later.
        let mut over = serving("d44", 44);
        over["latest"] = json!({ "id": "d44", "number": 44, "status": "live" });
        assert!(told(&store, "d40", a_ready(1, "z"), &over).is_empty());
        assert!(again(&store, &next).is_empty());
        assert_eq!(items(&store).len(), 2);
        // Not told which is the newest: not known to be over, so it waits.
        assert_eq!(
            told(&store, "d39", a_ready(1, "y"), &serving("d44", 44)),
            ["set"]
        );
    }

    #[test]
    fn two_fixes_of_one_conversation_are_two_items() {
        let store = store();
        told(&store, FAILED, a_ready(2, "a"), &broken());
        assert_eq!(
            told(&store, "unpublished", a_ready(4, "b"), &broken()),
            ["set"]
        );
        assert_eq!(
            items(&store),
            [
                open("Fix ready · 2 files"),
                open("Ready to deploy · 4 files")
            ]
        );
        // What ends one leaves the other.
        assert_eq!(again(&store, &serving("d43", 43)), ["clear"]);
        assert_eq!(
            items(&store),
            [
                closed("Live again since #43"),
                open("Ready to deploy · 4 files")
            ]
        );
    }

    #[test]
    fn an_incident_is_over_only_with_another_deployment_that_is_well() {
        let store = store();
        let sick = |id: &str, number: u32| {
            let mut e = serving(id, number);
            e["health"] = json!("degraded");
            e["needs"] = json!([{ "kind": "crash_loop", "count": 1 }]);
            e
        };
        told(&store, "i1", a_ready(1, "a"), &sick("d41", 41));
        let said = store.with_conn(raised).unwrap().remove(0);
        assert_eq!(
            said.description,
            "Checked on this machine. Deploy it to get production working again."
        );
        // Well between two crashes, and a new one that is as sick.
        assert!(again(&store, &serving("d41", 41)).is_empty());
        assert!(again(&store, &sick("d42", 42)).is_empty());
        assert_eq!(again(&store, &serving("d42", 42)), ["clear"]);
        // Nothing on this machine says that errors ended.
        told(&store, "errors", a_ready(1, "b"), &serving("d42", 42));
        assert!(again(&store, &serving("d43", 43)).is_empty());
    }
}
