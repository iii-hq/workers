//! What a bot edits is told once, when a later look finds it unchanged.
use super::again_tests::watched;
use super::tests::{Fake, comment};
use super::*;

/// A look, two minutes after everything that is known so far.
async fn look(fake: &Fake) {
    age(fake, 2);
    fake.s.poll(true).await.unwrap();
}
pub(super) fn age(fake: &Fake, minutes: i64) {
    fake.change(|d| {
        for stored in d.event_history.values_mut() {
            stored.created_at -= minutes * 60 * 1000;
        }
    });
}
/// The comment of a bot, edited in this minute, and a look at it.
async fn says(fake: &Fake, minute: u32, words: &str) {
    let mut it = comment(7, "2026-01-01T02:00:00Z", words);
    it["author"] = json!({ "__typename": "Bot", "login": "coverage" });
    if minute > 0 {
        it["lastEditedAt"] = json!(format!("2026-01-01T02:{minute:02}:00Z"));
    }
    fake.pr(|pr| pr["comments"]["nodes"] = json!([it]));
    look(fake).await;
}
/// What the digests say, taken away as if delivered. Of what is no comment the kind.
pub(super) fn told(fake: &Fake) -> Vec<String> {
    let mut said = Vec::new();
    fake.change(|d| {
        d.jobs.retain(|id, job| match job {
            Job::ReviewNotify { payload, .. } if !edits::waits(id) => {
                said.extend(payload.items.iter().map(|i| {
                    let words = i.detail.as_ref().and_then(|d| d.body.clone());
                    words.unwrap_or_else(|| i.kind.clone())
                }));
                false
            }
            _ => true,
        });
    });
    said
}

// Prevents: a turn for every edit of a coverage or deploy comment.
#[tokio::test]
async fn only_the_text_that_stands_still_is_told_and_once() {
    let fake = watched().await;
    says(&fake, 0, "running").await;
    assert_eq!(told(&fake), ["running"], "a new comment never waits");
    says(&fake, 1, "10 %").await;
    says(&fake, 2, "20 %").await;
    assert_eq!(told(&fake), [""; 0]);
    // A call of `watch` right after a look says nothing of the text.
    fake.s.poll(true).await.unwrap();
    assert_eq!(told(&fake), [""; 0]);
    fake.restart().await;
    age(&fake, 2);
    fake.s.recover_polling(false).await.unwrap();
    assert_eq!(told(&fake), ["20 %"]);
    look(&fake).await;
    assert_eq!(told(&fake), [""; 0]);
    // Back to what was told: the text in between is no news.
    says(&fake, 3, "30 %").await;
    says(&fake, 4, "20 %").await;
    look(&fake).await;
    assert_eq!(told(&fake), [""; 0]);
    assert!(fake.s.store().unwrap().read().unwrap().jobs.is_empty());
}

// Prevents: a last result that is lost because the merge came first.
#[tokio::test]
async fn the_end_lets_out_what_waits() {
    let fake = watched().await;
    says(&fake, 0, "running").await;
    says(&fake, 1, "done").await;
    assert_eq!(told(&fake), ["running"]);
    fake.pr(|pr| {
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-01T03:00:00Z");
    });
    fake.s.poll(true).await.unwrap();
    assert_eq!(told(&fake), ["done", "merged"]);
}

// Prevents: a bot that edits at every look is never told, or its half hour starts
// again with every observer.
#[tokio::test]
async fn one_that_never_stops_is_told_after_half_an_hour() {
    let fake = watched().await;
    says(&fake, 0, "running").await;
    says(&fake, 1, "10 %").await;
    assert_eq!(told(&fake), ["running"]);
    let gone = ["observer-of-w1".to_string()];
    fake.s.drop_subscribers(&gone).await.unwrap();
    age(&fake, 31);
    fake.observe("w1");
    says(&fake, 2, "20 %").await;
    assert_eq!(told(&fake), ["20 %"]);
    says(&fake, 3, "30 %").await;
    assert_eq!(told(&fake), [""; 0], "and then it waits again");
}

// Prevents: a turn about a text that nobody can read any more, and a last text
// that is lost because newer comments pushed it out of what a look reads.
#[tokio::test]
async fn what_waits_goes_with_its_comment_only_when_that_is_gone() {
    let older = |id: u64| comment(id, "2026-01-01T01:00:00Z", "older");
    for (left, news) in [(49, vec![]), (50, vec!["10 %"])] {
        let fake = watched().await;
        says(&fake, 0, "running").await;
        says(&fake, 1, "10 %").await;
        assert_eq!(told(&fake), ["running"]);
        let others: Vec<Value> = (100..100 + left).map(older).collect();
        fake.pr(|pr| pr["comments"]["nodes"] = json!(others));
        look(&fake).await;
        assert_eq!(told(&fake), news, "{left}");
        assert!(fake.s.store().unwrap().read().unwrap().jobs.is_empty());
    }
}
