//! A hand-off that may act on production is never silent: every screen hears it at once, with who gave it as far as the
//! worker knows, and it stays on the record.

mod support;

use chrono::{Duration, Utc};
use iii_cloud::handoff::create;
use iii_cloud::history::handoffs;
use iii_cloud::power::{Given, Reach, reach};
use iii_cloud::production::{InProduction, Production, tell};
use iii_cloud::screen::ScreenKind;
use iii_cloud::status::status;
use iii_cloud::types::*;
use serde_json::{Value, json};
use support::live::*;

const PHONE: &str = "ide-android-4f2a9c1e7b30-0a1b2c3d";

async fn shown(s: &Setup) -> Vec<InProduction> {
    status(&s.h.ctx, StatusRequest::default())
        .await
        .unwrap()
        .production
}

/// Every event of this kind so far: whether nobody may act there now, its line, and what it carries.
fn heard(s: &Setup) -> Vec<(bool, String, Vec<InProduction>)> {
    let events = s.h.fake.events.lock().unwrap();
    events
        .iter()
        .filter(|e| e.kind == EventKind::Production)
        .map(|e| {
            let record: Production = serde_json::from_value(e.record.clone()).unwrap();
            (e.terminal, e.summary.clone(), record.handoffs)
        })
        .collect()
}

async fn rows(s: &Setup) -> Vec<iii_cloud::history::HandoffRow> {
    handoffs(&s.h.ctx, HandoffsRequest::default())
        .await
        .unwrap()
        .handoffs
}

/// The connection of every call here opened then.
fn opened(s: &Setup, at_ms: Option<i64>) {
    s.h.fake.on("engine::workers::info", move |r| {
        let name = r["name"].as_str().unwrap();
        let mut info = connection("w", name, &handlers(name));
        if let Some(at) = at_ms {
            info["worker"]["connected_at_ms"] = json!(at);
        }
        Ok(info)
    });
}

fn first_given(s: &Setup, id: &str) -> Given {
    let given = s.handoff(id).live.given;
    let mut of_production = given.into_iter().filter(|g| g.reach == Reach::Production);
    of_production.next().expect("somebody gave it")
}

#[tokio::test]
async fn every_screen_hears_it_at_once() {
    let s = setup().await;
    let made = s.ask(fix_production()).await;
    // Asked for and not given: nothing to say yet.
    assert!(shown(&s).await.is_empty());
    assert!(heard(&s).is_empty());

    as_person(reach(
        &s.h.ctx,
        HandoffReachRequest {
            confirm: made.confirm,
            ..to(&made.id, Reach::Production)
        },
    ))
    .await
    .unwrap();
    let now = shown(&s).await;
    let [one] = now.as_slice() else {
        panic!("{now:?}")
    };
    assert_eq!((&one.handoff_id, one.now), (&made.id, true));
    assert_eq!(one.project.as_deref(), Some("courier"));
    assert_eq!(one.environment.as_deref(), Some("production"));
    // The error is what it is about, and never its name (R16).
    assert_eq!(one.name.as_deref(), Some("Fix the live app · production"));
    assert_ne!(one.title, one.name.clone().unwrap());
    assert_eq!(one.given, first_given(&s, &made.id));
    assert_eq!(one.given.by, SCREEN);
    assert_eq!(one.given.screen, Some(ScreenKind::Web));
    // The event is the same, and the hand-off's own row too.
    let events = heard(&s);
    let [(false, said, record)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(record, &now);
    assert_eq!(
        said,
        "an agent may act on production in courier, production: said on the web page"
    );
    let row = rows(&s).await.remove(0);
    assert!(row.given.contains(&one.given));

    // Stop is one call from anywhere, and it is heard.
    s.stop(&one.handoff_id).await;
    let events = heard(&s);
    let (none_may, said, record) = events.last().unwrap();
    assert!(none_may);
    assert!(said.starts_with("an agent can no longer act on production in courier"));
    assert_eq!((record.len(), record[0].now), (1, false));
}

#[tokio::test]
async fn who_gave_it_is_said_as_far_as_it_is_known() {
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let began = s.handoff(&id).asked_at_ms;
    let give = async |name: &str, at: Option<i64>| {
        opened(&s, at);
        as_caller(name, says(&s.h.ctx, to(&id, Reach::Production)))
            .await
            .unwrap();
        let given = shown(&s).await.remove(0).given;
        let (_, said, _) = heard(&s).pop().unwrap();
        (
            given.screen,
            given.new_connection,
            said.contains("connected after"),
        )
    };
    let android = Some(ScreenKind::Android);
    assert_eq!(
        give(PHONE, Some(began - 60_000)).await,
        (android, Some(false), false)
    );
    // The person's phone, opened to do it: said, and not refused.
    assert_eq!(
        give(PHONE, Some(began + 60_000)).await,
        (android, Some(true), true)
    );
    // An engine that does not say when.
    assert_eq!(give(PHONE, None).await, (android, None, false));
    let apple = "ide-apple-4F2A9C1E7B30-0a1b2c3d";
    assert_eq!(give(apple, None).await.0, Some(ScreenKind::Apple));
    let computer = "iii-desktop-0a1b2c3d";
    assert_eq!(give(computer, None).await.0, Some(ScreenKind::Computer));
}

/// The phone's connection is a new one each time its app comes back, and the person is not asked about their own phone
/// for that. The text it is known by is answered nowhere, and kept only as a hash.
#[tokio::test]
async fn the_device_that_started_it_is_known_whatever_its_connection() {
    const MINE: &str = "b3Vyc19pc19hX3JhbmRvbV90ZXh0X29mXzMyX2J5dGVz";
    const OTHERS: &str = "YW5vdGhlcl9yYW5kb21fdGV4dF9vZl8zMl9ieXRlc18x";
    let device =
        |text: Value| -> iii_cloud::device::Device { serde_json::from_value(text).unwrap() };
    let mine = || device(json!(MINE));
    let s = setup().await;
    let started = HandoffRequest {
        device: mine(),
        ..fix()
    };
    let id = s.start(started).await.id;
    let began = s.handoff(&id).asked_at_ms;
    opened(&s, Some(began + 60_000));
    let give = async |device: iii_cloud::device::Device| {
        let request = HandoffReachRequest {
            device,
            ..to(&id, Reach::Production)
        };
        as_caller(PHONE, says(&s.h.ctx, request)).await.unwrap();
        let given = shown(&s).await.remove(0).given;
        assert_eq!(given.new_connection, Some(true));
        let (_, said, _) = heard(&s).pop().unwrap();
        assert!(!said.contains("connected after"), "{said}");
        (given.known_device, said.contains("not on the device"))
    };
    assert_eq!(give(mine()).await, (Some(true), false));
    // Another, or nothing, or no such text: it is given all the same, and said. Twice does not make it known.
    for other in [
        json!(OTHERS),
        json!(OTHERS),
        json!(null),
        json!(""),
        json!(7),
    ] {
        let told = give(device(other.clone())).await;
        assert_eq!(told, (Some(false), true), "{other}");
    }
    assert_eq!(give(mine()).await, (Some(true), false));

    // The same start pressed again on another device is the same hand-off, and still the first one's.
    let again = HandoffRequest {
        device: device(json!(OTHERS)),
        ..fix()
    };
    assert_eq!(s.start(again).await.id, id);
    assert_eq!(give(device(json!(OTHERS))).await, (Some(false), true));

    // An agent that knows the text is refused as before.
    let chat = s.handoff(&id).live.chat.expect("its chat");
    let agents = HandoffReachRequest {
        device: mine(),
        ..to(&id, Reach::Production)
    };
    let refused = as_agent(&chat, reach(&s.h.ctx, agents)).await.unwrap_err();
    assert_eq!(refused.code, "PERSON_ONLY");

    let hash = s.handoff(&id).live.started_on.expect("it is kept");
    let events = s.h.fake.events.lock().unwrap().clone();
    let brief = iii_cloud::handoff::brief_for(
        &s.h.ctx,
        serde_json::from_value(json!({"handoff_id": id})).unwrap(),
    )
    .await
    .unwrap();
    let answers = [
        serde_json::to_string(&shown(&s).await).unwrap(),
        serde_json::to_string(&status(&s.h.ctx, StatusRequest::default()).await.unwrap()).unwrap(),
        serde_json::to_string(&rows(&s).await).unwrap(),
        serde_json::to_string(&brief).unwrap(),
        format!("{events:?} {refused:?} {:?}", s.handoff(&id).live.given),
    ];
    for answer in &answers {
        assert!(
            !answer.contains(MINE) && !answer.contains(&hash),
            "{answer}"
        );
    }
    let kept = s.h.ctx.store.read(|st| serde_json::to_string(st).unwrap());
    assert!(kept.contains(&hash) && !kept.contains(MINE) && !kept.contains(OTHERS));
}

/// However it ends, it is shown for a day more, and it is on the record for good.
#[tokio::test]
async fn it_stays_on_the_record_when_it_is_over() {
    let end = async |how: &str| {
        let s = setup().await;
        let (id, _) = s.trusted().await;
        assert!(shown(&s).await[0].now, "{how}");
        match how {
            "stopped" => s.stop(&id).await,
            "lowered" => {
                reach(&s.h.ctx, to(&id, Reach::Prepare)).await.unwrap();
            }
            // The follower found that its chat was stopped.
            "found stopped" => s.h.ctx.store.update(|st| {
                st.handoffs[0].agent.state = AgentPhase::Stopped;
            }),
            "done" => s.h.ctx.store.update(|st| {
                st.handoffs[0].agent.state = AgentPhase::Done;
                st.handoffs[0].live.finished = true;
            }),
            _ => {
                // Another moment of the same environment: this one is put away.
                let mut other = fix();
                other.moment.as_mut().unwrap().line = None;
                s.start(other).await;
            }
        }
        let shown_now = shown(&s).await;
        let one = shown_now.iter().find(|p| p.handoff_id == id);
        assert!(one.is_some_and(|p| !p.now), "{how}: {shown_now:?}");

        // Two days later.
        let old = (Utc::now() - Duration::hours(48)).to_rfc3339();
        s.h.ctx.store.update(|st| {
            let past = st.past_handoffs.iter_mut().flat_map(|r| &mut r.given);
            let going = st.handoffs.iter_mut().flat_map(|h| &mut h.live.given);
            past.chain(going).for_each(|g| g.at.clone_from(&old));
        });
        assert!(shown(&s).await.is_empty(), "{how}");
        let row = rows(&s).await.into_iter().find(|r| r.id == id).unwrap();
        let gave = |g: &Given| g.reach == Reach::Production && g.by == SCREEN;
        assert!(row.given.iter().any(gave), "{how}: {:?}", row.given);
    };
    for how in ["stopped", "lowered", "found stopped", "done", "replaced"] {
        Box::pin(end(how)).await;
    }
}

/// Somebody takes it back before the first word about it is out: it is told all the same.
#[tokio::test]
async fn one_that_lasted_a_moment_is_told_too() {
    let s = setup().await;
    let id = s.start(fix()).await.id;
    s.h.ctx.store.update(|st| {
        let live = &mut st.handoffs[0].live;
        live.given.push(Given {
            at: iii_cloud::ctx::now(),
            reach: Reach::Production,
            by: SCREEN.into(),
            screen: Some(ScreenKind::Web),
            new_connection: Some(true),
            known_device: None,
        });
        live.reach = Some(Reach::Prepare);
    });
    tell(&s.h.ctx);
    let (none_may, _, record) = heard(&s).pop().expect("it is told");
    assert!(none_may);
    assert_eq!(
        (record[0].handoff_id.as_str(), record[0].now),
        (id.as_str(), false)
    );
    // Once.
    let so_far = heard(&s).len();
    tell(&s.h.ctx);
    assert_eq!(heard(&s).len(), so_far);
}

/// Saying other things after it, or the same again, pushes nobody out of the record.
#[tokio::test]
async fn a_long_record_keeps_who_gave_it() {
    let s = setup().await;
    let (id, _) = s.trusted().await;
    let first = first_given(&s, &id);
    for _ in 0..15 {
        for less in [Reach::Look, Reach::Prepare] {
            as_person(reach(&s.h.ctx, to(&id, less))).await.unwrap();
        }
    }
    assert_eq!(s.handoff(&id).live.given.len(), 20);
    assert_eq!(first_given(&s, &id), first);
    for _ in 0..25 {
        as_person(says(&s.h.ctx, to(&id, Reach::Production)))
            .await
            .unwrap();
    }
    assert_eq!(s.handoff(&id).live.given.len(), 20);
    assert_eq!(first_given(&s, &id), first);
}

/// An agent of another chat reads that one may, and no id to act or to stop it with.
#[tokio::test]
async fn another_agent_gets_no_id() {
    let s = setup().await;
    let (id, chat) = s.trusted().await;
    let read = async |chat: &str| {
        let all = as_agent(chat, status(&s.h.ctx, StatusRequest::default()))
            .await
            .unwrap();
        serde_json::to_value(all.production).unwrap()
    };
    let id_of = |v: &Value| v[0]["handoff_id"].as_str().unwrap().to_string();
    assert_eq!(id_of(&read(&chat).await), id);
    let other = read("s-another").await;
    assert_eq!(id_of(&other), "");
    assert!(!other.to_string().contains(&id[..8]), "{other}");
}

/// A screen that just came back has its name before its handlers, and the person's press may be there first.
#[tokio::test]
async fn a_screen_that_is_coming_back_is_waited_for() {
    let s = setup().await;
    let id = s.start(fix()).await.id;
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let comes_at = |n: usize| {
        asked.store(0, std::sync::atomic::Ordering::SeqCst);
        let asked = asked.clone();
        s.h.fake.on("engine::workers::info", move |r| {
            let name = r["name"].as_str().unwrap();
            let hosts = match asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1 >= n {
                true => handlers(name),
                false => vec![],
            };
            Ok(connection("w", name, &hosts))
        });
    };
    // 2 s of asking, 50 ms apart.
    comes_at(40);
    as_person(says(&s.h.ctx, to(&id, Reach::Production)))
        .await
        .unwrap();
    reach(&s.h.ctx, to(&id, Reach::Prepare)).await.unwrap();
    comes_at(1000);
    let e = as_person(reach(&s.h.ctx, to(&id, Reach::Production)))
        .await
        .unwrap_err();
    assert_eq!(e.code, "PERSON_ONLY");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 40);
    // One that others call is refused at the first answer.
    let asked_of_a_relay = asked.clone();
    asked.store(0, std::sync::atomic::Ordering::SeqCst);
    s.h.fake.on("engine::workers::info", move |r| {
        asked_of_a_relay.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let name = r["name"].as_str().unwrap();
        Ok(connection("w", name, &["queue::define".into()]))
    });
    let start = as_person(Box::pin(create(&s.h.ctx, fix_production()))).await;
    assert_eq!(start.unwrap_err().code, "PERSON_ONLY");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}
