//! What is read from Slack, against a stand-in for Slack on loopback. What an
//! observer hears of it is tested in `on_message.rs`.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use slack::WorkerConfig;
use slack::messages::look::Look;
use slack::messages::poll::{slack_now, step_for};
use slack::messages::reading::Place;
use slack::messages::{MessageArrived, read_bridge_event};
use slack::secrets::SecretError;
use support::pages::{cfg, matches, page, said, slack, ts, ts_of, with_person};
use support::standin::{self, Request, Response, StandIn};

/// These channels, from now on.
fn reading(channels: &[&str]) -> BTreeMap<Place, Look> {
    let place = |name: &&str| Place::Channel {
        workspace: "default".into(),
        channel: name.to_string(),
        bot_only: false,
    };
    let look = Look::from(&slack_now());
    channels
        .iter()
        .map(|name| (place(name), look.clone()))
        .collect()
}

fn reads(slack: &StandIn) -> Vec<Request> {
    let mut requests = slack.requests();
    requests.retain(|r| r.path != "/api/auth.test");
    requests
}

fn ids(found: &[MessageArrived]) -> Vec<&str> {
    found.iter().map(|m| m.event_id.as_str()).collect()
}

#[tokio::test]
async fn nothing_is_read_that_nobody_asks_about() {
    let (slack, _) = slack(|_| page(vec![])).await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    assert!(
        step_for(&deps, BTreeMap::new(), Instant::now())
            .await
            .is_empty()
    );
    assert!(slack.requests().is_empty());
}

#[tokio::test]
async fn a_new_message_is_found_once_by_either_source() {
    let new = said(5, "U1");
    let (slack, _) = slack({
        let page_of = vec![new.clone(), said(-60, "U1")];
        move |_| page(page_of.clone())
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let now = Instant::now();
    let wanted = reading(&["C1"]);
    let found = step_for(&deps, wanted.clone(), now).await;
    let id = format!("slack:default:C1:{}", ts_of(&new));
    assert_eq!(ids(&found), [id.as_str()]);
    assert_eq!(
        found[0].link.as_deref(),
        Some(
            format!(
                "https://acme.slack.com/archives/C1/p{}",
                ts_of(&new).replace('.', "")
            )
            .as_str()
        )
    );

    let mut event = new.clone();
    event["channel"] = json!("C1");
    let same = read_bridge_event(&deps, &event).await.unwrap();
    assert_eq!(same.event_id, id, "Slack's event for it has the same id");

    let later = now + Duration::from_secs(60);
    assert!(step_for(&deps, wanted, later).await.is_empty());
}

#[tokio::test]
async fn a_reply_in_a_thread_of_the_channel_is_read_too() {
    let (parent_ts, reply_ts) = (ts(-60), ts(5));
    let (slack, _) = slack({
        let (parent_ts, reply_ts) = (parent_ts.clone(), reply_ts.clone());
        move |request| {
            let parent = json!({ "user": "U1", "ts": parent_ts, "thread_ts": parent_ts, "latest_reply": reply_ts });
            if request.path == "/api/conversations.replies" {
                let reply = json!({ "user": "U2", "ts": reply_ts, "thread_ts": parent_ts });
                return page(vec![parent, reply]);
            }
            page(vec![parent])
        }
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let now = Instant::now();
    let wanted = reading(&["C1"]);
    assert!(step_for(&deps, wanted.clone(), now).await.is_empty());
    let found = step_for(&deps, wanted, now + Duration::from_secs(1)).await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].thread_ts, Some(parent_ts.clone()));
    let asked = reads(&slack);
    assert_eq!(asked[1].form()["ts"], json!(parent_ts));
}

#[tokio::test]
async fn slack_is_asked_no_sooner_than_it_says() {
    let (slack, pages) = slack(|_| Response {
        status: 429,
        headers: vec![("retry-after".into(), "120".into())],
        body: br#"{"ok":false,"error":"ratelimited"}"#.to_vec(),
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let now = Instant::now();
    let wanted = reading(&["C1", "C2"]);
    let new = said(5, "U1");
    step_for(&deps, wanted.clone(), now).await;
    *pages.lock().unwrap() = Box::new(move |_| page(vec![new.clone()]));
    step_for(&deps, wanted.clone(), now + Duration::from_secs(119)).await;
    assert_eq!(
        reads(&slack).len(),
        1,
        "the refusal counts for the whole workspace"
    );
    // Not lost: the refused read is made again.
    let mut found = step_for(&deps, wanted.clone(), now + Duration::from_secs(120)).await;
    found.extend(step_for(&deps, wanted.clone(), now + Duration::from_secs(121)).await);
    assert_eq!((found.len(), reads(&slack).len()), (1, 2), "one at a time");
    found.extend(step_for(&deps, wanted, now + Duration::from_secs(123)).await);
    assert_eq!(found.len(), 2, "one refusal does not slow it down");
}

#[tokio::test]
async fn the_lower_limit_is_a_problem_until_its_hour_is_over() {
    let log = log();
    let (slack, _) = slack(|request| match request.path.as_str() {
        "/api/search.messages" => {
            Response::json(json!({ "ok": true, "messages": { "matches": [] } }))
        }
        _ => Response {
            status: 429,
            headers: vec![("retry-after".into(), "7".into())],
            body: br#"{"ok":false,"error":"ratelimited"}"#.to_vec(),
        },
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let now = Instant::now();
    let mut wanted = reading(&["C1"]);
    let at = |wanted: &BTreeMap<Place, Look>, seconds: u64| {
        step_for(&deps, wanted.clone(), now + Duration::from_secs(seconds))
    };
    at(&wanted, 0).await;
    assert!(deps.messages.problems().is_empty(), "one refusal passes");
    let refusal = ["pause", "conversations.history", "wait_secs=7"];
    assert_eq!(log.lines_with(&refusal), 1);

    at(&wanted, 7).await;
    let problems = deps.messages.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    for part in ["conversations.history", "workspace default", "90 seconds"] {
        assert!(problems[0].contains(part), "{part}: {problems:?}");
    }
    assert!(problems[0].contains("15 messages"), "{problems:?}");
    assert!(!problems[0].contains("search match"), "nobody searches");
    let person = Place::Person {
        workspace: "default".into(),
        user: "U1".into(),
    };
    wanted.insert(person, Look::from(&slack_now()));
    at(&wanted, 8).await;
    let problems = deps.messages.problems();
    assert!(
        problems[0].contains("beside a search match"),
        "{problems:?}"
    );
    for seconds in [9, 96] {
        at(&wanted, seconds).await;
        assert_eq!(deps.messages.problems(), problems, "it stays");
    }
    let said = log.lines_with(&["at most once in 90 seconds", "beside a search match"]);
    assert_eq!(said, 1, "and is said once");

    let thread = Place::Thread {
        workspace: "default".into(),
        channel: "C1".into(),
        thread_ts: ts(-60),
        bot_only: false,
    };
    let thread = BTreeMap::from([(thread, Look::from(&slack_now()))]);
    at(&thread, 97).await;
    assert!(
        deps.messages.problems().is_empty(),
        "a thread needs replies"
    );

    at(&wanted, 7 + 3600).await;
    assert!(deps.messages.problems().is_empty(), "the hour is over");
    let back = ["usual pace again", "conversations.history"];
    assert_eq!(log.lines_with(&back), 1);
}

#[tokio::test]
async fn a_conversation_the_bot_cannot_read_is_read_as_the_person() {
    let new = said(5, "U1");
    let (slack, _) = slack(move |request| {
        if request.header("authorization") == Some("Bearer xoxb-bot") {
            return Response::json(json!({ "ok": false, "error": "channel_not_found" }));
        }
        page(vec![new.clone()])
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let now = Instant::now();
    let wanted = reading(&["C1"]);
    assert!(step_for(&deps, wanted.clone(), now).await.is_empty());
    let found = step_for(&deps, wanted, now + Duration::from_secs(3)).await;
    assert_eq!(found.len(), 1);
    assert!(
        found[0].use_user_token,
        "the reader of the text needs the same token"
    );
}

/// Nobody said that it may be.
#[tokio::test]
async fn a_place_for_the_bot_only_is_not_read_as_the_person() {
    let (slack, _) =
        slack(|_| Response::json(json!({ "ok": false, "error": "channel_not_found" }))).await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let place = Place::Channel {
        workspace: "default".into(),
        channel: "C1".into(),
        bot_only: true,
    };
    let wanted = BTreeMap::from([(place.clone(), Look::from(&slack_now()))]);
    let now = Instant::now();
    for seconds in [0, 15, 45] {
        step_for(&deps, wanted.clone(), now + Duration::from_secs(seconds)).await;
    }
    let asked = reads(&slack);
    assert_eq!(asked.len(), 3);
    let by_bot = |r: &Request| r.header("authorization") == Some("Bearer xoxb-bot");
    assert!(asked.iter().all(by_bot));
    assert_eq!(deps.messages.poll.lock().await.readings[&place].refusals, 3);
    let problems = deps.messages.problems();
    assert!(
        problems[0].contains("turn on observe_as_person"),
        "{problems:?}"
    );
}

#[tokio::test]
async fn what_a_person_writes_anywhere_is_found_by_search() {
    let (thread_ts, reply_ts) = (ts(-60), ts(5));
    let link = format!("https://acme.slack.com/archives/C7/p1?thread_ts={thread_ts}&cid=C7");
    let hit = json!({ "channel": { "id": "C7" }, "user": "U1", "ts": reply_ts, "permalink": link });
    let (slack, _) = slack(move |_| {
        Response::json(json!({ "ok": true, "messages": { "matches": [hit.clone()] } }))
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let person = Place::Person {
        workspace: "default".into(),
        user: "U1".into(),
    };
    let wanted = BTreeMap::from([(person, Look::from(&slack_now()))]);
    let found = step_for(&deps, wanted, Instant::now()).await;
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].channel.as_str(), &found[0].thread_ts),
        ("C7", &Some(thread_ts))
    );
    let asked = &reads(&slack)[0];
    assert_eq!(asked.form()["query"], "from:<@U1>");
    assert_eq!(asked.header("authorization"), Some("Bearer xoxp-person"));
}

fn for_me() -> BTreeMap<Place, Look> {
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    BTreeMap::from([(place, Look::from(&slack_now()))])
}

#[tokio::test]
async fn what_is_for_the_person_is_found_without_naming_a_conversation() {
    let found_in = |channel: &str, seconds: i64, words: &str| json!({ "channel": { "id": channel }, "user": "U1", "ts": ts(seconds), "text": words });
    let dm = found_in("D7", 5, "made-up words");
    let mention = found_in("C7", 6, "<@UME> made-up words");
    let elsewhere = found_in("C8", 7, "made-up words");
    let (slack, _) = slack({
        let (dm, mention) = (dm.clone(), mention.clone());
        move |request| {
            if request.path != "/api/search.messages" {
                return page(vec![]);
            }
            match request.form()["query"].as_str() {
                Some(query) if query.starts_with("with:") => {
                    matches(vec![elsewhere.clone(), dm.clone()])
                }
                _ => matches(vec![elsewhere.clone(), mention.clone()]),
            }
        }
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let (now, wanted) = (Instant::now(), for_me());
    let searches = || {
        let mut asked = reads(&slack);
        asked.retain(|r| r.path == "/api/search.messages");
        asked.len()
    };
    let mut found = step_for(&deps, wanted.clone(), now).await;
    assert_eq!(searches(), 1, "one request at a time");
    found.extend(step_for(&deps, wanted.clone(), now + Duration::from_secs(5)).await);
    assert_eq!(searches(), 1, "at a pace of its own");
    found.extend(step_for(&deps, wanted.clone(), now + Duration::from_secs(15)).await);
    assert_eq!(searches(), 2);
    let expected = [&dm, &mention].map(|m| {
        let channel = m["channel"]["id"].as_str().unwrap();
        format!("slack:default:{channel}:{}", ts_of(m))
    });
    assert_eq!(
        ids(&found),
        expected,
        "and not a match that is not for them"
    );
    assert!(found.iter().all(|m| m.for_me && m.use_user_token));

    // Slack's event for the mention is the same event.
    let mut event = mention.clone();
    event["channel"] = json!("C7");
    let same = read_bridge_event(&deps, &event).await.unwrap();
    assert_eq!(same.event_id, expected[1]);
    assert!(same.for_me);
}

/// A match of Slack's search in the thread of `thread_ts`.
fn reply_in(channel: &str, thread_ts: &str, reply_ts: &str) -> serde_json::Value {
    let link = format!("https://acme.slack.com/archives/{channel}/p1?thread_ts={thread_ts}");
    json!({ "channel": { "id": channel }, "user": "U1", "ts": reply_ts, "permalink": link })
}

#[tokio::test]
async fn an_answer_is_for_the_person_only_where_the_thread_says_they_take_part() {
    // Slack may not know `with:` here and list every answer it finds.
    let (thread, theirs, others) = (ts(-900), ts(-400), ts(-401));
    let hits = vec![
        reply_in("C7", &thread, &theirs),
        reply_in("C8", &thread, &others),
    ];
    let (slack, _) = slack(move |request| {
        let form = request.form();
        if request.path == "/api/search.messages" {
            let with = form["query"].as_str().unwrap().starts_with("with:");
            return matches(if with { hits.clone() } else { vec![] });
        }
        let by = |user: &str, at: &str| json!({ "user": user, "ts": at, "thread_ts": thread });
        page(match form["channel"].as_str() {
            Some("C7") => vec![by("UME", &thread), by("U1", &theirs)],
            _ => vec![by("U2", &thread), by("U1", &others)],
        })
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    let wanted = BTreeMap::from([(place, Look::from(&ts(-1000)))]);
    let now = Instant::now();
    let mut found = Vec::new();
    for seconds in [0, 3, 6, 15, 30, 33, 36, 45] {
        let now = now + Duration::from_secs(seconds);
        found.extend(step_for(&deps, wanted.clone(), now).await);
    }
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].channel.as_str(), found[0].for_me), ("C7", true));
    let mut threads = reads(&slack);
    threads.retain(|r| r.path == "/api/conversations.replies");
    assert_eq!(threads.len(), 2, "each thread once, though listed again");
}

#[tokio::test]
async fn a_thread_that_may_not_be_read_is_not_told_and_the_person_learns_why() {
    let hit = reply_in("C7", &ts(-900), &ts(-400));
    let (slack, _) = slack(move |request| match request.path.as_str() {
        "/api/search.messages" => matches(vec![hit.clone()]),
        _ => Response::json(json!({ "ok": false, "error": "missing_scope" })),
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    let wanted = BTreeMap::from([(place, Look::from(&ts(-1000)))]);
    let now = Instant::now();
    for seconds in [0, 3, 6] {
        let now = now + Duration::from_secs(seconds);
        assert!(step_for(&deps, wanted.clone(), now).await.is_empty());
    }
    assert_eq!(reads(&slack).len(), 2, "the thread is asked for once");
    let problems = deps.messages.problems();
    assert!(problems[0].contains("channels:history"), "{problems:?}");
}

/// The machine slept for an hour. The newer message is found first.
#[tokio::test]
async fn a_new_direct_message_does_not_hide_an_older_mention() {
    let found_in = |channel: &str, seconds: i64, words: &str| json!({ "channel": { "id": channel }, "user": "U1", "ts": ts(seconds), "text": words });
    let dm = found_in("D7", -400, "made-up words");
    let mention = found_in("C7", -3600, "<@UME> made-up words");
    let expected = [ts_of(&dm).to_string(), ts_of(&mention).to_string()];
    let (slack, _) = slack(move |request| {
        if request.path != "/api/search.messages" {
            return page(vec![]);
        }
        match request.form()["query"].as_str() {
            Some(query) if query.starts_with("with:") => matches(vec![dm.clone()]),
            _ => matches(vec![mention.clone()]),
        }
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    let wanted = BTreeMap::from([(place, Look::from(&ts(-4200)))]);
    let now = Instant::now();
    let mut found = Vec::new();
    for seconds in [0, 3, 15, 18, 30, 45] {
        let now = now + Duration::from_secs(seconds);
        found.extend(step_for(&deps, wanted.clone(), now).await);
    }
    let found: Vec<_> = found.iter().map(|m| m.ts.as_str()).collect();
    assert_eq!(found, expected, "each once");
}

#[tokio::test]
async fn without_a_user_token_a_person_is_told_why_nothing_comes() {
    let (slack, _) = slack(|_| page(vec![])).await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    assert!(step_for(&deps, for_me(), Instant::now()).await.is_empty());
    assert!(slack.requests().is_empty(), "nothing is read instead");
    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    assert_eq!(status.on_message_problems.len(), 1);
    let problem = &status.on_message_problems[0];
    assert!(
        problem.contains("user_token is not configured"),
        "{problem}"
    );
    step_for(&deps, BTreeMap::new(), Instant::now()).await;
    assert!(deps.messages.problems().is_empty(), "nobody asks any more");
}

#[tokio::test]
async fn a_search_without_its_scope_says_so() {
    let (slack, _) =
        slack(|_| Response::json(json!({ "ok": false, "error": "missing_scope" }))).await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    step_for(&deps, for_me(), Instant::now()).await;
    let problems = deps.messages.problems();
    assert!(problems[0].contains("search:read"), "{problems:?}");
}

/// While one token has not said whose it is, its messages could not be told
/// from somebody else's.
#[tokio::test]
async fn nothing_is_announced_before_the_worker_knows_both_its_accounts() {
    let up = Arc::new(Mutex::new(false));
    let new = said(5, "UME");
    let slack = standin::start({
        let up = up.clone();
        move |request| {
            let person = request.header("authorization") == Some("Bearer xoxp-person");
            match request.path.as_str() {
                "/api/auth.test" if person && !*up.lock().unwrap() => Response {
                    status: 503,
                    headers: Vec::new(),
                    body: b"down".to_vec(),
                },
                "/api/auth.test" => {
                    let user = if person { "UME" } else { "UBOT" };
                    Response::json(json!({ "ok": true, "user_id": user }))
                }
                _ => page(vec![new.clone()]),
            }
        }
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let (now, wanted) = (Instant::now(), reading(&["C1"]));
    assert!(step_for(&deps, wanted.clone(), now).await.is_empty());
    *up.lock().unwrap() = true;
    let found = step_for(&deps, wanted, now + Duration::from_secs(15)).await;
    assert_eq!(found.len(), 1, "read later, not lost");
    assert!(found[0].own);
}

const REFERENCE: &str = "secret://SLACK_USER";

/// The same while the secrets worker is still starting. A secret it will not
/// give is no reason to wait: nobody can write with that token.
#[tokio::test]
async fn a_token_that_waits_for_the_secrets_worker_is_waited_for() {
    let new = said(5, "UME");
    let (slack, _) = slack(move |_| page(vec![new.clone()])).await;
    let cfg = WorkerConfig {
        user_token: Some(REFERENCE.into()),
        ..cfg(&slack)
    };
    let answer = |outcome: Result<String, SecretError>| -> standin::Answers {
        Arc::new(Mutex::new([(REFERENCE.to_string(), outcome)].into()))
    };

    let answers = answer(Err(SecretError::Unavailable));
    let deps = standin::deps(cfg.clone(), answers.clone());
    let (now, wanted) = (Instant::now(), reading(&["C1"]));
    assert!(step_for(&deps, wanted.clone(), now).await.is_empty());
    let up = Ok("xoxp-person".to_string());
    answers.lock().unwrap().insert(REFERENCE.into(), up);
    deps.secrets.evict(REFERENCE);
    let found = step_for(&deps, wanted.clone(), now + Duration::from_secs(15)).await;
    assert_eq!(found.len(), 1, "read later, not lost");
    assert!(found[0].own);

    let deps = standin::deps(cfg, answer(Err(SecretError::Forbidden)));
    assert_eq!(step_for(&deps, wanted, now).await.len(), 1);
}

fn no(code: &str) -> Response {
    Response::json(json!({ "ok": false, "error": code }))
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(line)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What all tests here log. For every thread: tracing leaves out for good what a
/// test without a subscriber logs first. The others' lines come too, so a test
/// looks for what no other one logs.
fn log() -> Log {
    static LOG: LazyLock<Log> = LazyLock::new(|| {
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
        tracing::callsite::rebuild_interest_cache();
        log
    });
    LOG.clone()
}

impl Log {
    fn lines_with(&self, parts: &[&str]) -> usize {
        let logged = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
        let has_all = |line: &&str| parts.iter().all(|part| line.contains(part));
        logged.lines().filter(has_all).count()
    }
}

#[tokio::test]
async fn a_channel_that_cannot_be_read_is_a_problem_until_a_read_works() {
    let log = log();
    let answer = Arc::new(Mutex::new("channel_not_found"));
    let (slack, _) = slack({
        let answer = answer.clone();
        move |_| match *answer.lock().unwrap() {
            "" => page(vec![]),
            code => no(code),
        }
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let wanted = reading(&["CLOG"]);
    let now = Instant::now();
    let at = |seconds: u64| step_for(&deps, wanted.clone(), now + Duration::from_secs(seconds));

    at(0).await;
    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    let problems = status.on_message_problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
    for part in [
        "\"CLOG\"",
        "workspace default",
        "channel_not_found",
        "input.channel",
        "invite the bot",
    ] {
        assert!(problems[0].contains(part), "{part}: {problems:?}");
    }
    at(5).await;
    assert_eq!(reads(&slack).len(), 1, "not its turn yet");
    assert_eq!(deps.messages.problems(), problems);
    at(15).await;
    // Slack being down in between says nothing new about the channel.
    *answer.lock().unwrap() = "internal_error";
    at(45).await;
    assert_eq!(reads(&slack).len(), 3);
    assert_eq!(deps.messages.problems(), problems);
    let said = log.lines_with(&["CLOG", "channel_not_found"]);
    assert_eq!(said, 1, "refused twice, said once");

    *answer.lock().unwrap() = "";
    at(105).await;
    assert_eq!(reads(&slack).len(), 4);
    assert!(deps.messages.problems().is_empty(), "it is read now");
}

#[tokio::test]
async fn a_problem_goes_with_the_last_who_asks_and_what_passes_by_itself_is_none() {
    let (slack, _) = slack(|request| {
        no(match request.form()["channel"].as_str() {
            Some("C1") => "not_in_channel",
            Some("C2") => "internal_error",
            _ => "ratelimited",
        })
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    for channel in ["C2", "C3"] {
        step_for(&deps, reading(&[channel]), Instant::now()).await;
        assert!(deps.messages.problems().is_empty(), "{channel}");
    }
    assert_eq!(reads(&slack).len(), 1, "C2 has just used the turn");
    let later = Instant::now() + Duration::from_secs(5);
    step_for(&deps, reading(&["C3"]), later).await;
    assert!(deps.messages.problems().is_empty(), "a limit");
    let later = later + Duration::from_secs(120);
    step_for(&deps, reading(&["C1"]), later).await;
    assert_eq!(deps.messages.problems().len(), 1);
    step_for(&deps, BTreeMap::new(), later).await;
    assert!(deps.messages.problems().is_empty(), "nobody asks any more");
}

#[tokio::test]
async fn a_thread_that_is_not_there_is_named() {
    let (slack, _) = slack(|_| no("thread_not_found")).await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let place = Place::Thread {
        workspace: "default".into(),
        channel: "C1".into(),
        thread_ts: "10.1".into(),
        bot_only: false,
    };
    let wanted = BTreeMap::from([(place, Look::from(&slack_now()))]);
    step_for(&deps, wanted, Instant::now()).await;
    let problems = deps.messages.problems();
    let named = "Thread \"10.1\" of conversation \"C1\"";
    assert!(problems[0].contains(named), "{problems:?}");
    assert!(problems[0].contains("input.thread_ts"), "{problems:?}");
}

#[tokio::test]
async fn the_bot_is_asked_again_after_neither_token_could_read_a_channel() {
    let invited = Arc::new(Mutex::new(false));
    let (slack, _) = slack({
        let invited = invited.clone();
        move |request| match request.header("authorization") {
            Some("Bearer xoxp-person") => no("channel_not_found"),
            _ if *invited.lock().unwrap() => page(vec![]),
            _ => no("missing_scope"),
        }
    })
    .await;
    let deps = standin::deps(with_person(&slack), Arc::default());
    let wanted = reading(&["C1"]);
    let now = Instant::now();
    let at = |seconds: u64| step_for(&deps, wanted.clone(), now + Duration::from_secs(seconds));
    at(0).await;
    assert!(deps.messages.problems().is_empty(), "the person is next");
    at(3).await;
    let problems = deps.messages.problems();
    let both = "missing_scope for the bot, channel_not_found for the user token";
    assert!(problems[0].contains(both), "{problems:?}");
    assert!(problems[0].contains("channels:history"), "{problems:?}");
    *invited.lock().unwrap() = true;
    at(18).await;
    assert!(deps.messages.problems().is_empty(), "the bot reads it");
}

#[tokio::test]
async fn threads_that_cannot_be_read_stay_a_problem_while_the_channel_can() {
    let mut parent = said(-60, "U1");
    parent["latest_reply"] = json!(ts(30));
    let (slack, _) = slack(move |request| match request.path.as_str() {
        "/api/conversations.replies" => no("missing_scope"),
        _ => page(vec![parent.clone()]),
    })
    .await;
    let deps = standin::deps(cfg(&slack), Arc::default());
    let wanted = reading(&["C1"]);
    let now = Instant::now();
    let mut seen = Vec::new();
    for seconds in [0, 1, 16] {
        step_for(&deps, wanted.clone(), now + Duration::from_secs(seconds)).await;
        seen.push(deps.messages.problems());
    }
    assert!(seen[0].is_empty(), "{seen:?}");
    assert!(
        seen[1][0].contains("The threads of conversation"),
        "{seen:?}"
    );
    assert_eq!(seen[2], seen[1], "the channel was read again in between");
}
