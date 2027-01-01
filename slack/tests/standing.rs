//! What `slack::message::watch` asks Slack before it follows something, against
//! a stand-in for Slack on loopback.

mod support;

use std::sync::Arc;

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::watches::standing::{self, Standing};
use slack::watches::types::Thing;
use support::pages::{cfg, page, slack, with_person};
use support::standin::{self, Request, Response};

const THREAD: &str = "1700000001.000200";

fn thing(thread_ts: Option<&str>) -> Thing {
    Thing {
        workspace: "default".into(),
        channel: Some("C1".into()),
        thread_ts: thread_ts.map(str::to_string),
        user: None,
    }
}

async fn ask(
    cfg: &WorkerConfig,
    thread_ts: Option<&str>,
    as_person: bool,
    closely: bool,
) -> Result<Standing, String> {
    let deps = standin::deps(cfg.clone(), Arc::default());
    standing::of(&deps, cfg, &thing(thread_ts), as_person, closely).await
}

fn info(fields: Value) -> Response {
    let mut channel = json!({ "id": "C1", "name": "releases" });
    let fields = fields.as_object().unwrap().clone();
    channel.as_object_mut().unwrap().extend(fields);
    Response::json(json!({ "ok": true, "channel": channel }))
}

fn error(code: &str) -> Response {
    Response::json(json!({ "ok": false, "error": code }))
}

fn asks_info(request: &Request) -> bool {
    request.path == "/api/conversations.info"
}

fn by_bot(request: &Request) -> bool {
    request.header("authorization") == Some("Bearer xoxb-bot")
}

fn releases() -> Standing {
    Standing::Open {
        channel_name: Some("releases".into()),
    }
}

#[tokio::test]
async fn a_public_channel_the_bot_is_not_in_is_refused_with_what_to_do() {
    let (slack, _) = slack(|request| info(json!({ "is_member": !by_bot(request) }))).await;
    let (bot, both) = (cfg(&slack), with_person(&slack));
    for (cfg, or) in [(&bot, "configure a user_token"), (&both, "say use_user")] {
        let why = ask(cfg, None, false, false).await.unwrap_err();
        assert!(why.contains("invite it there") && why.contains(or), "{why}");
    }
    assert_eq!(ask(&both, None, true, false).await, Ok(releases()));
}

#[tokio::test]
async fn an_archived_channel_and_a_deleted_thread_are_done() {
    let (slack, pages) = slack(|_| info(json!({ "is_archived": true }))).await;
    let cfg = cfg(&slack);
    for (thread, closely) in [(None, false), (None, true), (Some(THREAD), true)] {
        let standing = ask(&cfg, thread, false, closely).await;
        assert!(matches!(standing, Ok(Standing::Done(_))), "{standing:?}");
    }

    let tombstone = json!({ "subtype": "tombstone", "ts": THREAD });
    let there = json!({ "user": "U1", "ts": THREAD });
    type Answer = fn(Value) -> Response;
    let replies: [(Answer, Value, bool); 3] = [
        (|message| page(vec![message]), tombstone, true),
        (|_| error("thread_not_found"), json!(null), true),
        (|message| page(vec![message]), there, false),
    ];
    for (answer, message, deleted) in replies {
        *pages.lock().unwrap() = Box::new(move |request| match asks_info(request) {
            true => info(json!({})),
            false => answer(message.clone()),
        });
        let standing = ask(&cfg, Some(THREAD), false, true).await;
        match deleted {
            true => assert!(matches!(standing, Ok(Standing::Done(_))), "{standing:?}"),
            false => assert_eq!(standing, Ok(releases())),
        }
    }
}

/// `conversations.info` may leave out that the bot is not in the channel.
#[tokio::test]
async fn whether_the_bot_can_read_is_tried_before_a_running_watch_goes_back_to_it() {
    let (slack, pages) = slack(|request| match (asks_info(request), by_bot(request)) {
        (true, _) => info(json!({})),
        (false, true) => error("not_in_channel"),
        (false, false) => page(vec![]),
    })
    .await;
    let cfg = with_person(&slack);
    assert_eq!(ask(&cfg, None, false, false).await, Ok(releases()));
    assert_eq!(slack.requests().len(), 1, "a new watch asks once");
    let why = ask(&cfg, None, false, true).await.unwrap_err();
    assert!(why.contains("the bot cannot read C1"), "{why}");
    assert_eq!(ask(&cfg, None, true, true).await, Ok(releases()));

    *pages.lock().unwrap() = Box::new(|request| match asks_info(request) {
        true => info(json!({})),
        false => Response {
            status: 429,
            headers: vec![("retry-after".into(), "30".into())],
            body: Vec::new(),
        },
    });
    let why = match ask(&cfg, None, false, true).await {
        Ok(Standing::Unclear(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(why.contains("wait 30 s"), "{why}");

    // A bot that may read messages but not ask about the channel.
    *pages.lock().unwrap() = Box::new(|request| match asks_info(request) {
        true => error("missing_scope"),
        false => page(vec![]),
    });
    let readable = Standing::Readable("missing_scope".into());
    assert_eq!(ask(&cfg, None, false, true).await, Ok(readable));
    let standing = ask(&cfg, None, false, false).await;
    assert!(matches!(standing, Ok(Standing::Unclear(_))), "{standing:?}");
}

/// Its history can still be read, so only its newest line tells.
#[tokio::test]
async fn an_archived_channel_is_done_also_when_slack_does_not_let_the_token_ask() {
    let (slack, pages) = slack(|request| match asks_info(request) {
        true => error("missing_scope"),
        false => page(vec![json!({ "subtype": "channel_archive", "ts": THREAD })]),
    })
    .await;
    let cfg = cfg(&slack);
    let standing = ask(&cfg, None, false, true).await;
    assert!(matches!(standing, Ok(Standing::Done(_))), "{standing:?}");
    // What Slack says outright counts for more.
    *pages.lock().unwrap() = Box::new(|request| match asks_info(request) {
        true => info(json!({ "is_archived": false })),
        false => page(vec![json!({ "subtype": "channel_archive", "ts": THREAD })]),
    });
    assert_eq!(ask(&cfg, None, false, true).await, Ok(releases()));
}

#[tokio::test]
async fn the_person_is_asked_where_the_bot_gets_no_clear_answer() {
    let (slack, pages) = slack(|_| error("missing_scope")).await;
    let cfg = with_person(&slack);
    for (person_sees, expected) in [
        (Some(false), Some(releases())),
        (Some(true), None),
        (None, Some(Standing::Readable("missing_scope".into()))),
    ] {
        *pages.lock().unwrap() = Box::new(move |request| {
            if !asks_info(request) {
                return page(vec![json!({ "user": "U1", "ts": THREAD })]);
            }
            match person_sees {
                Some(archived) if !by_bot(request) => info(json!({ "is_archived": archived })),
                _ => error("missing_scope"),
            }
        });
        let standing = ask(&cfg, Some(THREAD), true, true).await.unwrap();
        match expected {
            Some(expected) => assert_eq!(standing, expected),
            None => assert!(matches!(standing, Standing::Done(_)), "{standing:?}"),
        }
        let bot = ask(&cfg, Some(THREAD), false, true).await;
        assert_eq!(bot, Ok(Standing::Readable("missing_scope".into())));
    }
}
