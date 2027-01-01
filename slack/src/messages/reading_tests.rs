use super::*;

#[test]
fn a_thread_whose_first_message_is_deleted_is_gone() {
    let now = Instant::now();
    let thread = Place::Thread {
        workspace: "default".into(),
        channel: "C1".into(),
        thread_ts: "1700000000.000100".into(),
        bot_only: false,
    };
    let mut reading = Reading::new(Look::from("1700000001.000000"), now);
    let mut read = |first: Value| {
        let answer = json!({ "ok": true, "messages": [first] });
        reading.take(&Job::OwnThread, &thread, &answer, now, INTERVAL, "");
        reading.gone
    };
    assert!(!read(json!({ "ts": "1700000000.000100", "user": "U1" })));
    assert!(read(
        json!({ "ts": "1700000000.000100", "subtype": "tombstone" })
    ));
}

#[test]
fn a_conversation_that_fails_is_asked_less_and_less() {
    let now = Instant::now();
    let mut reading = Reading::new(Look::from("10.0"), now);
    let mut waits = Vec::new();
    for _ in 0..8 {
        reading.failed(now, &Refusal::Down("HTTP 500".into()));
        waits.push((reading.not_before - now).as_secs());
    }
    assert_eq!(waits, [15, 30, 60, 120, 240, 480, 900, 900]);
    assert_eq!(reading.refusals, 0, "Slack did not say no");
    reading.failed(now, &Refusal::Refused("channel_not_found".into()));
    assert_eq!((reading.failures, reading.refusals), (9, 1));
    assert!(
        reading
            .jobs(
                &Place::Channel {
                    workspace: "default".into(),
                    channel: "C1".into(),
                    bot_only: false,
                },
                now
            )
            .is_empty()
    );
}

#[test]
fn what_is_for_the_person_takes_two_questions_in_turns() {
    let now = Instant::now();
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    let mut reading = Reading::new(Look::from("10.0"), now);
    let nothing = json!({ "ok": true, "messages": { "matches": [] } });
    let mut queries = Vec::new();
    for n in 0..3u32 {
        let now = now + n * SEARCH_INTERVAL / 2;
        let jobs = reading.jobs(&place, now);
        let [(_, job)] = jobs.as_slice() else {
            panic!("one request at a time: {jobs:?}");
        };
        queries.push(reading.params(job, &place, "UME")["query"].clone());
        reading.take(job, &place, &nothing, now, INTERVAL, "UME");
        assert!(reading.jobs(&place, now).is_empty(), "not again at once");
    }
    let (with, mention) = ("with:<@UME> -from:<@UME>", "<@UME> -from:<@UME>");
    assert_eq!(queries, [with, mention, with]);
}

#[test]
fn what_search_leaves_out_beside_a_match_is_read() {
    let now = Instant::now();
    let person = Place::Person {
        workspace: "default".into(),
        user: "U1".into(),
    };
    let start = now_unix();
    let at = |seconds: i64| format!("{}.000100", start + seconds);
    let mut reading = Reading::new(Look::from(&at(0)), now);
    let search = Job::Search(Question::By("U1".into()));
    let one = json!({ "channel": { "id": "C7" }, "user": "U1", "ts": at(20) });
    let answer = json!({ "ok": true, "messages": { "matches": [one] } });
    let news = reading.take(&search, &person, &answer, now, INTERVAL, "UME");
    assert_eq!(news.len(), 1);

    let jobs = reading.jobs(&person, now);
    let [(_, job)] = jobs.as_slice() else {
        panic!("the conversation is read: {jobs:?}");
    };
    assert_eq!(job.method(), HISTORY);
    let asked = reading.params(job, &person, "UME");
    assert_eq!(asked["channel"], "C7");
    assert!(asked["oldest"].as_str().unwrap() < at(20).as_str());
    let said = |seconds: i64, user: &str| json!({ "user": user, "ts": at(seconds) });
    let page = [
        said(21, "U1"),
        said(20, "U1"),
        said(19, "U2"),
        said(18, "U1"),
        said(-5, "U1"),
    ];
    let answer = json!({ "ok": true, "messages": page });
    let news = reading.take(job, &person, &answer, now, INTERVAL, "UME");
    let new: Vec<_> = news.iter().filter_map(|n| text(&n.raw, "ts")).collect();
    assert_eq!(new, [at(21), at(18)], "theirs, once, and none from before");
    assert!(reading.jobs(&person, now).is_empty());

    // The same match is listed again: something may have come beside it.
    let one = json!({ "channel": { "id": "C7" }, "user": "U1", "ts": at(20) });
    let again = json!({ "ok": true, "messages": { "matches": [one] } });
    assert!(
        reading
            .take(&search, &person, &again, now, INTERVAL, "UME")
            .is_empty()
    );
    assert_eq!(reading.jobs(&person, now).len(), 1);
}

#[test]
fn only_so_many_conversations_are_read_beside_matches() {
    let now = Instant::now();
    let mut reading = Reading::new(Look::from("10.0"), now);
    let start = now_unix();
    for n in 0..30 {
        let found =
            json!({ "channel": { "id": format!("C{n}") }, "ts": format!("{}.0", start + n) });
        reading.note_beside(&Question::MentionsMe, &found, false);
    }
    assert_eq!(reading.beside.len(), MAX_BESIDE);
    assert!(reading.beside.keys().all(|b| b.channel != "C0"));
}

#[test]
fn an_older_message_is_not_lost_to_a_newer_one_found_first() {
    let now = Instant::now();
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    // Nobody asked for more than an hour: the machine slept.
    let start = now_unix() - 4200;
    let at = |seconds: i64| format!("{}.000100", start + seconds);
    let said =
        |seconds: i64, words: &str| json!({ "user": "U1", "ts": at(seconds), "text": words });
    let listed = |channel: &str, mut found: Value| {
        found["channel"] = json!({ "id": channel });
        json!({ "ok": true, "messages": { "matches": [found] } })
    };
    let history = |page: Vec<Value>| json!({ "ok": true, "messages": page });
    let mut reading = Reading::new(Look::from(&at(0)), now);
    let mut take = |job: &Job, answer: &Value| {
        let news = reading.take(job, &place, answer, now, INTERVAL, "UME");
        let ts = |n: &News| text(&n.raw, "ts").unwrap().to_string();
        let new: Vec<String> = news.iter().map(ts).collect();
        let beside = reading.jobs(&place, now + INTERVAL);
        let beside = beside.into_iter().map(|(_, job)| job);
        let beside: Vec<Job> = beside.filter(|job| matches!(job, Job::Beside(_))).collect();
        (new, beside, reading.look.since.clone())
    };
    let with_me = Job::Search(Question::WithMe);
    let mentions_me = Job::Search(Question::MentionsMe);

    let (new, beside, _) = take(&with_me, &listed("D1", said(4140, "hi")));
    assert_eq!((new, beside.len()), (vec![at(4140)], 1));
    let (new, _, _) = take(&beside[0], &history(vec![said(4139, "are you there?")]));
    assert_eq!(new, [at(4139)]);
    // An hour older than the direct message, and one more right beside it.
    let (new, beside, since) = take(&mentions_me, &listed("C7", said(600, "<@UME> look")));
    assert_eq!((new, beside.len()), (vec![at(600)], 1));
    assert_eq!(since, at(0), "what lies beside it is still to be read");
    let (new, _, since) = take(&beside[0], &history(vec![said(590, "<@UME>")]));
    assert_eq!(new, [at(590)]);
    assert_eq!(since, at(0), "nothing was known before this round");

    let nothing = json!({ "ok": true, "messages": { "matches": [] } });
    let (_, _, since) = take(&with_me, &nothing);
    assert_eq!(since, at(0), "one of two questions");
    let (_, _, since) = take(&mentions_me, &nothing);
    assert_eq!(since, earlier(&at(4140), 900));
}

#[test]
fn a_thread_somebody_waits_for_is_read_first_and_whole() {
    let now = Instant::now();
    let place = Place::ForMe {
        workspace: "default".into(),
    };
    let start = now_unix();
    let at = |seconds: i64| format!("{}.000100", start + seconds);
    let mut reading = Reading::new(Look::from(&at(0)), now);
    let dm = json!({ "channel": { "id": "C1", "is_mpim": true }, "user": "U1", "ts": at(5) });
    let answer =
        json!({ "channel": { "id": "C2" }, "user": "U1", "ts": at(6), "thread_ts": at(-9000) });
    let found = json!({ "ok": true, "messages": { "matches": [dm, answer] } });
    let search = Job::Search(Question::WithMe);
    let news = reading.take(&search, &place, &found, now, INTERVAL, "UME");
    assert_eq!(news.len(), 1, "the answer waits for its thread");

    let (_, job) = reading.jobs(&place, now).remove(0);
    let asked = reading.params(&job, &place, "UME");
    assert_eq!(
        (&asked["channel"], &asked["ts"]),
        (&json!("C2"), &json!(at(-9000)))
    );
    assert_eq!(asked["limit"], 1000);
    assert!(asked["oldest"].is_null(), "from its first message on");
    // Also for an app under Slack's lower limit.
    reading.leave_out_extras();
    assert_eq!(reading.beside.len(), 1);

    // They wrote in it long ago. Slack names only some of those who answered.
    let thread = json!({ "ok": true, "messages": [
        { "user": "U2", "ts": at(-9000), "thread_ts": at(-9000), "reply_users": ["U1", "U3"] },
        { "user": "UME", "ts": at(-8000), "thread_ts": at(-9000) },
    ] });
    let news = reading.take(&job, &place, &thread, now, INTERVAL, "UME");
    let new: Vec<_> = news.iter().filter_map(|n| text(&n.raw, "ts")).collect();
    assert_eq!(new, [at(6)], "told, though the page ended before it");
}

/// A watch goes on with a token that somebody else had this channel read with.
#[test]
fn going_back_finds_a_reply_again_that_was_read_for_somebody_else() {
    let now = Instant::now();
    let place = Place::Channel {
        workspace: "default".into(),
        channel: "C1".into(),
        bot_only: false,
    };
    let thread = "1700000000.000100";
    let start = Look::from("1700000001.000000");
    let mut reading = Reading::new(start.clone(), now);
    let parent = json!({ "ts": thread, "user": "U1", "latest_reply": "1700000005.000000" });
    let reply = json!({ "ts": "1700000005.000000", "user": "U2", "thread_ts": thread });
    let newest = json!({ "ok": true, "messages": [parent] });
    let replies = json!({ "ok": true, "messages": [parent, reply] });
    let read_all = |reading: &mut Reading| {
        let mut found = 0;
        while let Some((_, job)) = reading.jobs(&place, now).pop() {
            let answer = match job {
                Job::Thread(_) => &replies,
                _ => &newest,
            };
            found += reading.take(&job, &place, answer, now, INTERVAL, "").len();
        }
        found
    };
    assert_eq!(read_all(&mut reading), 1);
    assert_eq!(read_all(&mut reading), 0);
    // Nothing newer stands in the channel itself, so `top` does not tell.
    assert_eq!(reading.look.top, start.top);
    reading.go_back(&start, now);
    assert_eq!(read_all(&mut reading), 1, "at once, not at the next turn");
    let further = Look::from("1700000009.000000");
    reading.go_back(&further, now);
    assert_eq!(reading.look.top, start.top, "nobody else misses anything");
}
