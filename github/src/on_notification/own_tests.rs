//! What the account did itself is left out, and only that, against
//! `tests/fixtures/notifications-gh.py`.

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};

use super::look_tests::Fake;
use super::tests::ago;

type Acts<'a> = &'a [(&'a str, DateTime<Utc>, Option<&'a str>)];

impl Fake {
    /// What GitHub has of a pull request or issue in one of its lists.
    fn has(&self, list: &str, number: u64, acts: Acts<'_>) {
        let acts: Vec<Value> = acts
            .iter()
            .map(|(event, at, who)| json!({ "event": event, "at": at, "who": who }))
            .collect();
        self.edit(|state| state[list][number.to_string()] = json!(acts));
    }

    /// What its timeline says.
    fn did(&self, number: u64, acts: Acts<'_>) {
        self.has("timelines", number, acts);
    }

    /// The comments in the review threads of a pull request.
    fn replied(&self, number: u64, at: DateTime<Utc>, who: &[&str]) {
        let comment = |who| ("line-commented", at, Some(who));
        let comments: Vec<_> = who.iter().copied().map(comment).collect();
        self.has("comments", number, &comments);
    }

    fn opened(&self, number: u64, at: DateTime<Utc>, who: &str) {
        self.has("opened", number, &[("opened", at, Some(who))]);
    }

    /// The paths asked for since there were `before` requests.
    fn paths(&self, before: usize) -> Vec<String> {
        let requests = self.requests().split_off(before);
        requests.into_iter().map(|args| args[4].clone()).collect()
    }
}

#[tokio::test]
async fn what_the_account_did_itself_is_no_news() {
    let mut fake = Fake::new();
    fake.look().await;
    // GitHub moves the thread for the account's own comment too.
    fake.list(1, ago(0));
    fake.did(
        1,
        &[
            ("commented", ago(30), Some("hubot")),
            ("commented", ago(0), Some("Mona")),
            ("mentioned", ago(0), Some("hubot")),
        ],
    );
    fake.look().await;
    assert!(fake.place().held.is_empty());
    let requests = fake.requests();
    assert_eq!(requests.len(), 3, "one more, for the thread that changed");
    assert!(requests[2][4].starts_with("repos/acme/shop/issues/1/timeline?"));
    fake.look().await;
    assert!(fake.place().held.is_empty());
    assert_eq!(fake.requests().len(), 4);

    // Somebody else was there as well, in the same minute.
    fake.list(2, ago(0));
    fake.did(
        2,
        &[
            ("reviewed", ago(1), Some("hubot")),
            ("commented", ago(0), Some("mona")),
        ],
    );
    // Nobody can say who it was.
    fake.list(3, ago(0));
    fake.look().await;
    assert_eq!(fake.kinds("2"), ["reviewed"]);
    assert_eq!(fake.kinds("3"), ["changed"]);

    // The account's answer neither repeats what waits nor takes it away.
    let answered = ago(0) + TimeDelta::seconds(30);
    fake.list(2, answered);
    fake.did(
        2,
        &[
            ("reviewed", ago(1), Some("hubot")),
            ("commented", answered, Some("mona")),
        ],
    );
    let before = fake.place().held.clone();
    fake.look().await;
    assert_eq!(fake.place().held, before);
}

/// GitHub moves the thread about 25 seconds after each of two changes, and a look
/// between the two reads both.
#[tokio::test]
async fn a_change_that_was_read_before_its_thread_moved_is_told_once() {
    let first = ago(1);
    let second = first + TimeDelta::seconds(20);
    let lag = TimeDelta::seconds(25);
    for (one, other, told) in [
        ("hubot", "hubot", 2),
        ("hubot", "mona", 1),
        ("mona", "mona", 0),
    ] {
        let mut fake = Fake::new();
        fake.look().await;
        fake.did(
            1,
            &[
                ("commented", ago(30), Some("hubot")),
                ("commented", first, Some(one)),
                ("commented", second, Some(other)),
            ],
        );
        fake.list(1, first + lag);
        fake.look().await;
        let held = fake.place().held.clone();
        let items = held.get("1").map_or(0, |held| held.event.items.len());
        assert_eq!(items, told, "{one} and {other}");
        fake.list(1, second + lag);
        fake.look().await;
        assert_eq!(fake.place().held, held, "{one} and {other}");
        // What moves it later is something that cannot be seen.
        fake.list(1, second + TimeDelta::seconds(61));
        fake.look().await;
        assert_eq!(fake.kinds("1").last().unwrap(), "changed");
    }
}

#[tokio::test]
async fn nobody_is_asked_who_did_it_when_few_requests_are_left() {
    // The list and one thread fit above a fifth of the 5,000, or not even that.
    for (left, asked) in [(1002, 2), (1001, 1), (1000, 0)] {
        let mut fake = Fake::new();
        fake.look().await;
        for (number, minutes) in [(1, 1), (2, 0)] {
            fake.list(number, ago(minutes));
            fake.did(
                number,
                &[
                    ("commented", ago(30), Some("hubot")),
                    ("commented", ago(minutes), Some("mona")),
                ],
            );
        }
        fake.edit(|state| state["left"] = json!(left));
        fake.look().await;
        assert_eq!(fake.requests().len(), 2 + asked, "{left}");
        // The newest first; what is not read is told.
        assert_eq!(fake.waits_for("2"), asked < 1, "{left}");
        assert_eq!(fake.waits_for("1"), asked < 2, "{left}");
    }
}

/// A review that only answers in a thread is not in the timeline.
#[tokio::test]
async fn a_reply_in_a_review_thread_is_told_beside_the_accounts_own_comment() {
    let mut fake = Fake::new();
    fake.look().await;
    fake.list_as("PullRequest", 1, ago(0));
    fake.did(
        1,
        &[
            ("commented", ago(30), Some("hubot")),
            ("commented", ago(0), Some("mona")),
            // The same comment, as the timeline has it at times.
            ("line-commented", ago(0), Some("hubot")),
        ],
    );
    fake.replied(1, ago(0), &["mona", "hubot"]);
    fake.look().await;
    assert_eq!(fake.kinds("1"), ["line-commented"]);
    let paths = fake.paths(2);
    assert_eq!(paths.len(), 2, "{paths:?}");
    assert!(paths[0].starts_with("repos/acme/shop/issues/1/timeline?"));
    assert!(paths[1].starts_with("repos/acme/shop/pulls/1/comments?since="));
}

#[tokio::test]
async fn the_accounts_own_reply_is_no_news_and_in_doubt_it_is() {
    let mut fake = Fake::new();
    fake.look().await;
    for number in 1..=3 {
        fake.list_as("PullRequest", number, ago(0));
        fake.did(number, &[("commented", ago(30), Some("hubot"))]);
        fake.replied(number, ago(0), &["mona"]);
    }
    // More than one page of them, and one that cannot be read.
    fake.replied(2, ago(0), &["mona"; 100]);
    fake.edit(|state| state["gone"] = json!(["pulls/3/comments"]));
    fake.look().await;
    assert!(!fake.waits_for("1"));
    assert_eq!(fake.kinds("2"), ["changed"]);
    assert_eq!(fake.kinds("3"), ["changed"]);
}

#[tokio::test]
async fn something_new_is_told_unless_the_account_opened_it() {
    let mut fake = Fake::new();
    fake.look().await;
    // The account reacted before the worker looked.
    for (number, who) in [(1, "hubot"), (2, "mona")] {
        fake.list(number, ago(0));
        fake.opened(number, ago(1), who);
        fake.did(number, &[("commented", ago(0), Some("mona"))]);
    }
    fake.look().await;
    assert_eq!(fake.kinds("1"), ["opened"]);
    assert!(!fake.waits_for("2"));
    let mut paths = fake.paths(2);
    paths.retain(|path| !path.contains("/timeline?"));
    paths.sort();
    assert_eq!(
        paths,
        ["repos/acme/shop/issues/1", "repos/acme/shop/issues/2"]
    );
}

#[tokio::test]
async fn after_a_pause_the_accounts_own_doing_is_told_too() {
    for (pause, told) in [(4, false), (6, true)] {
        let mut fake = Fake::new();
        fake.look().await;
        fake.place().looked = Some(Utc::now() - TimeDelta::minutes(pause));
        fake.list(1, ago(0));
        fake.did(
            1,
            &[
                ("commented", ago(30), Some("hubot")),
                ("commented", ago(0), Some("mona")),
            ],
        );
        fake.look().await;
        assert_eq!(fake.waits_for("1"), told, "after {pause} minutes");
        // Nobody is asked who did it when it is told anyway.
        assert_eq!(fake.requests().len(), if told { 2 } else { 3 });
    }
}

#[tokio::test]
async fn an_unchanged_list_is_a_look_too() {
    let mut fake = Fake::new();
    fake.look().await;
    fake.place().looked = Some(ago(60));
    fake.look().await;
    fake.list(1, ago(0));
    fake.did(
        1,
        &[
            ("commented", ago(30), Some("hubot")),
            ("commented", ago(0), Some("mona")),
        ],
    );
    fake.look().await;
    assert!(!fake.waits_for("1"));
}

#[tokio::test]
async fn a_long_timeline_is_read_from_its_end() {
    let mut fake = Fake::new();
    fake.look().await;
    let mut acts = vec![("commented", ago(500), Some("hubot")); 250];
    acts.push(("commented", ago(0), Some("mona")));
    fake.list(1, ago(0));
    fake.did(1, &acts);
    fake.look().await;
    assert!(fake.place().held.is_empty());
    let pages = fake.paths(2);
    assert_eq!(
        pages.len(),
        2,
        "the first says how many there are: {pages:?}"
    );
    assert!(pages[1].ends_with("&page=3"), "{pages:?}");
}
