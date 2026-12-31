//! Signed requests to the keeper, including the HTTP worker’s loopback route.
#[path = "../../../../http/tests/common/fake_engine.rs"]
mod fake_engine;

mod keys;
mod route;

use super::*;
use ring::hmac;
use std::fmt::Write;

const KEY: &str = "local fixture for a webhook";
const SEND: &str = "harness::send";

fn schedule() -> Wanted {
    let expression = (Utc::now() + TimeDelta::hours(2))
        .format("0 0 %-H * * *")
        .to_string();
    let prompt = "Read {{body.title}} {{body.missing}} {{event}}";
    Wanted {
        target: Some(
            serde_json::from_value(json!({"agent":{"model":"fixed","prompt":prompt}})).unwrap(),
        ),
        webhook: generation("a"),
        ..wanted(&expression)
    }
}

fn generation(letter: &str) -> Option<Option<webhook::Settings>> {
    Some(Some(
        serde_json::from_value(json!({"generation":letter.repeat(64)})).unwrap(),
    ))
}

fn signature(raw: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, KEY.as_bytes());
    let tag = hmac::sign(&key, raw.as_bytes());
    let mut signature = String::from("sha256=");
    for b in tag.as_ref() {
        write!(signature, "{b:02x}").unwrap();
    }
    signature
}

fn request(keeper: &Arc<Keeper>, id: &str, raw: &str) -> webhook::Request {
    let d = keeper.get(id).unwrap().definition;
    let endpoint = d.webhook.as_ref().unwrap().endpoint.clone();
    webhook::Request {
        path_params: HashMap::from([("endpoint".into(), endpoint)]),
        headers: HashMap::from([
            ("content-type".into(), "application/json".into()),
            ("x-hub-signature-256".into(), signature(raw)),
            ("x-github-event".into(), "issues".into()),
        ]),
        request_body: iii_sdk::InputStream::from_bytes(raw.to_owned()),
    }
}

fn provision(world: &World) {
    world.serves(
        "secrets::get",
        Duration::ZERO,
        Ok(json!({"consumers":["cron"]})),
    );
    world.serves(
        "secrets::resolve",
        Duration::ZERO,
        Ok(json!({"value":format!("cron:v1:{KEY}:end")})),
    );
    world.serves(
        "secrets::delete",
        Duration::ZERO,
        Ok(json!({"deleted":true})),
    );
}

async fn setup(wanted: Wanted) -> (Arc<World>, Worker, String) {
    let world = World::new();
    world.unlisted.store(true, Ordering::SeqCst);
    world.serves(SEND, Duration::ZERO, Ok(json!({"accepted":true})));
    world.serves(
        "harness::status",
        Duration::ZERO,
        Ok(json!({"status":"completed"})),
    );
    world.serves(
        "harness::usage-limits::check",
        Duration::ZERO,
        Ok(json!({"ready":true})),
    );
    provision(&world);
    let keeper = Worker::with_patience(
        &world,
        Patience {
            grace: TimeDelta::milliseconds(200),
            ..patience()
        },
    );
    until("State is found", || keeper.store() == Store::Ready).await;
    let id = create(&keeper, wanted).await;
    (world, keeper, id)
}

const BODY: &str = r#"{"title":"café"}"#;

async fn accept(keeper: &Arc<Keeper>, id: &str) {
    assert_eq!(
        keeper.receive(request(keeper, id, BODY)).await,
        webhook::response(true)
    );
}

#[tokio::test]
async fn waits_for_the_target_after_restart_and_starts_once() {
    let (world, keeper, id) = setup(schedule()).await;
    accept(&keeper, &id).await;
    keeper.kill();
    world.state_crashes();
    let keeper = start(&world).await;
    let other = start(&world).await;
    tokio::time::sleep(patience().grace.to_std().unwrap() + Duration::from_millis(100)).await;
    assert!(world.calls_of(SEND).is_empty());
    assert_eq!(log(&keeper, &id).fired, 0);
    assert!(log(&keeper, &id).deliveries[0].pending.is_some());
    world.unlisted.store(false, Ordering::SeqCst);
    until("one run", || world.calls_of(SEND).len() == 1).await;
    until("both saw the claim", || {
        [&keeper, &other]
            .iter()
            .all(|k| log(k, &id).deliveries[0].pending.is_none())
    })
    .await;
    let calls = world.calls_of(SEND);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].payload["model"], "fixed");
    let message = calls[0].payload["message"].as_str().unwrap();
    assert!(
        message.contains("café")
            && message.contains("issues")
            && message.contains("untrusted data")
    );
    assert!(!message.contains(KEY));
    let events = world.events_of(ON_RUN_FN);
    assert!(events[0]["run"]["webhook"] == true);
    assert!(!json!(events).to_string().contains(KEY));
    assert_eq!(log(&keeper, &id).fired, 1);
    keeper.kill();
    other.kill();
    world.state_crashes();
    let again = start(&world).await;
    assert!(again.get(&id).unwrap().definition.max_fires.is_none());
    accept(&again, &id).await;
    let after = log(&again, &id);
    assert_eq!(after.deliveries.len(), 1);
    assert!(after.deliveries[0].pending.is_none());
    assert_eq!(after.fired, 1);
    assert_eq!(world.calls_of(SEND).len(), 1);
    again.kill();
}

#[tokio::test]
async fn lost_webhook_claim_answer_reuses_one_run() {
    let (world, keeper, id) = setup(schedule()).await;
    accept(&keeper, &id).await;
    world.state_is(StateIs::MuteToWrites);
    world.unlisted.store(false, Ordering::SeqCst);
    until("claim on disk", || {
        world.on_disk(&runs_of(&id), &id)["active"][0]["webhook"] == true
    })
    .await;
    let claimed = world.on_disk(&runs_of(&id), &id)["active"][0]["id"].clone();
    // Past the 200 ms grace period and the first retry, both answers lost.
    tokio::time::sleep(Duration::from_millis(850)).await;
    assert!(world.calls_of(SEND).is_empty());
    world.state_is(StateIs::Up);
    until("settled", || log(&keeper, &id).totals.ok == 1).await;
    assert_eq!(log(&keeper, &id).runs[0].id, claimed.as_str().unwrap());
    assert_eq!(world.calls_of(SEND).len(), 1);
    keeper.kill();
}

#[tokio::test]
async fn paused_or_expired_while_waiting() {
    for pause in [true, false] {
        let mut wanted = schedule();
        if !pause {
            wanted.expires_at = Some(Some(now_ms() + 1000));
        }
        let (world, keeper, id) = setup(wanted).await;
        accept(&keeper, &id).await;
        if pause {
            keeper.pause(&id).await.unwrap();
        }
        until("skipped", || log(&keeper, &id).totals.skipped == 1).await;
        if !pause {
            assert_eq!(keeper.get(&id).unwrap().definition.revision, 1);
        }
        assert_eq!(log(&keeper, &id).fired, 0);
        assert!(world.calls_of(SEND).is_empty());
        keeper.kill();
    }
}

#[tokio::test]
async fn a_run_in_progress_skips_a_delivery_without_charging_a_fire() {
    let (world, keeper, id) = setup(schedule()).await;
    keeper.run_now(&id, None).await.unwrap();
    until("agent started", || !world.calls_of(SEND).is_empty()).await;
    accept(&keeper, &id).await;
    let runs = log(&keeper, &id);
    assert_eq!(runs.active.len(), 1);
    assert_eq!(runs.totals.skipped, 1);
    assert!(runs.runs[0].webhook);
    assert_eq!(runs.fired, 0);
    keeper.kill();
}

#[tokio::test]
async fn plain_signatures_and_body_filters_use_only_the_selected_fields() {
    let mut wanted = schedule();
    wanted.webhook = Some(Some(
        serde_json::from_value(json!({
            "signature":"plain","generation":"a".repeat(64),
            "filters":[{"path":"body.action","op":"equals","values":["opened"]}]
        }))
        .unwrap(),
    ));
    let (world, keeper, id) = setup(wanted).await;
    for action in ["closed", "opened"] {
        let raw = json!({"action":action,"title":"test"}).to_string();
        let mut request = request(&keeper, &id, &raw);
        request
            .headers
            .insert("x-signature-256".into(), signature(&raw)[7..].into());
        assert_eq!(keeper.receive(request).await, webhook::response(true));
        assert_eq!(
            log(&keeper, &id).deliveries.len(),
            usize::from(action == "opened")
        );
    }
    assert!(
        !world
            .on_disk(&runs_of(&id), &id)
            .to_string()
            .contains("opened")
    );
    keeper.kill();
}

#[test]
fn only_body_paths_within_the_json_limit_and_the_event_placeholder_are_allowed() {
    let mut wanted = schedule();
    for path in [
        "headers.x-github-event".to_string(),
        "event".into(),
        format!("body.{}title", "x.".repeat(32)),
        format!("body.{}", "x".repeat(252)),
    ] {
        wanted.webhook = Some(Some(
            serde_json::from_value(
                json!({"filters":[{"path":path,"op":"equals","values":["yes"]}]}),
            )
            .unwrap(),
        ));
        let failure =
            Definition::new(new_id(), wanted.clone(), "app".into(), Utc::now()).unwrap_err();
        assert!(failure.message.contains("webhook.filters[0].path"));
    }
    assert!(
        serde_json::from_value::<webhook::Settings>(
            json!({"signature":{"header":"X-Test","prefix":""}})
        )
        .is_err()
    );
    let mut wanted = schedule();
    if let Some(Work::Agent { agent }) = &mut wanted.target {
        agent.prompt = "Read {{headers.x-github-event}}".into();
    }
    let failure = Definition::new(new_id(), wanted, "app".into(), Utc::now()).unwrap_err();
    assert!(failure.message.contains("target.agent.prompt"));
}

// Prevents: a stranger's words become part of a command the agent runs.
#[test]
fn a_prompt_that_an_agent_could_take_for_a_command_is_refused() {
    let made = |prompt: String| {
        let mut wanted = schedule();
        if let Some(Work::Agent { agent }) = &mut wanted.target {
            agent.prompt = prompt;
        }
        Definition::new(new_id(), wanted, "app".into(), Utc::now())
    };
    for sign in ['!', '/', '&', '#'] {
        for before in [
            "",
            " \n\t",
            "\u{200b}",
            "\u{3164}",
            "\u{feff} \u{2060}",
            "- ",
        ] {
            let refused = made(format!("{before}{sign}echo {{{{body.title}}}}")).unwrap_err();
            assert!(
                refused.message.contains("target.agent.prompt"),
                "{before:?} {sign}"
            );
        }
        let word_first = format!("Look at {sign}5 and {{{{body.title}}}}");
        assert!(made(word_first).is_ok());
    }
    assert!(made("{{body.title}} is new".into()).is_ok());
    assert!(made("Überprüfe {{body.title}}".into()).is_ok());
}

// Prevents: who knows an address, and not its key, keeps its sender out.
#[tokio::test]
async fn slow_requests_without_the_key_keep_no_signed_one_out() {
    let (world, keeper, id) = setup(schedule()).await;
    let (mut writers, mut slow) = (Vec::new(), Vec::new());
    for _ in 0..9 {
        let (writer, reader) = tokio::io::duplex(8);
        let mut request = request(&keeper, &id, BODY);
        request.request_body = iii_sdk::InputStream::from_reader(reader);
        let keeper = keeper.keeper.clone();
        writers.push(writer);
        slow.push(tokio::spawn(async move { keeper.receive(request).await }));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Eight are read at once: the first gave way to the ninth.
    until("the first gave way", || slow[0].is_finished()).await;
    assert!(!slow[1..].iter().any(|it| it.is_finished()));
    let accepted = tokio::time::timeout(Duration::from_secs(2), accept(&keeper, &id)).await;
    accepted.expect("no wait for the slow ones");
    assert_eq!(log(&keeper, &id).deliveries.len(), 1);
    drop(writers);
    for it in slow {
        assert_eq!(it.await.unwrap(), webhook::response(false));
    }
    assert_eq!(log(&keeper, &id).deliveries.len(), 1);
    drop(world);
    keeper.kill();
}
