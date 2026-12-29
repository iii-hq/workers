//! A merge by somebody who watches the pull request.
use super::again_tests::watched;
use super::budget_tests::used_up;
use super::tests::{Fake, comment, items, waiting};
use super::*;
use crate::webhooks::ends::StoppedBecause;
use crate::webhooks::merged::EndedWatch;

const PULL: ((Option<&str>, &str, &str), u64) = ((None, "owner", "repo"), 1);

/// GitHub merges it.
fn goes_in(fake: &Fake) {
    fake.pr(|pr| {
        pr["state"] = json!("MERGED");
        pr["merged"] = json!(true);
        pr["updatedAt"] = json!("2026-01-01T05:00:00Z");
    });
}
/// `w1` is the watch of who merges. `now`: it goes in at once.
async fn merge(fake: &Fake, now: bool) -> Option<EndedWatch> {
    let merge = async {
        if now {
            goes_in(fake);
        }
        Ok(())
    };
    fake.s.while_merging("w1", PULL, merge).await.unwrap().1
}
fn jobs(fake: &Fake) -> Vec<Job> {
    let data = fake.s.store().unwrap().read().unwrap();
    data.jobs.values().cloned().collect()
}

// Prevents: a turn that only says what the agent just did, and news that is lost
// because the watch ends without an event.
#[tokio::test]
async fn who_merges_hears_it_in_the_answer_and_everybody_else_as_always() {
    let fake = watched().await;
    fake.observe("w2");
    fake.watch("w2", 1).await.unwrap();
    let one = comment(1, "2026-01-01T04:00:00Z", "found before");
    fake.pr(|pr| pr["comments"]["nodes"] = json!([one]));
    fake.s.poll(true).await.unwrap();
    assert_eq!(jobs(&fake).len(), 2, "a digest for each waits");
    let two = comment(2, "2026-01-01T04:59:00Z", "right before the merge");
    fake.pr(|pr| pr["comments"]["nodes"] = json!([one, two]));

    let ended = merge(&fake, true).await.unwrap();
    assert_eq!(ended.stopped_because, Some(StoppedBecause::Done));
    let said = |i: &notifications::DigestItem| i.detail.as_ref()?.body.clone();
    let said: Vec<_> = ended.untold.iter().filter_map(said).collect();
    assert_eq!(said, ["found before", "right before the merge"]);
    assert_eq!(fake.s.status("w1").unwrap().status, WatchState::Completed);
    // Nothing comes after it, and nothing is untold twice.
    fake.s.poll(true).await.unwrap();
    fake.s.maintain().await.unwrap();
    let left = jobs(&fake);
    let [Job::ReviewNotify { target, .. }] = &left[..] else {
        panic!("one digest");
    };
    assert_eq!(target.id, "observer-of-w2");
    let kinds = ["issue_comment:created", "issue_comment:created", "merged"];
    assert_eq!(waiting(&fake), kinds);
    assert!(fake.s.watch_status("w1").await.unwrap().untold.is_empty());
}

// Prevents: a watch that ends although the merge waits for a queue or for checks.
#[tokio::test]
async fn a_merge_that_waits_is_told_when_it_happens() {
    let fake = watched().await;
    assert!(merge(&fake, false).await.is_none());
    assert_eq!(fake.s.status("w1").unwrap().status, WatchState::Active);
    goes_in(&fake);
    fake.s.poll(true).await.unwrap();
    assert_eq!(waiting(&fake), ["merged"]);
}

// Prevents: a watch that goes on after its merge because the worker's own looks have
// used their points, or a call that takes some of them.
#[tokio::test]
async fn the_look_after_a_merge_is_a_call() {
    let fake = watched().await;
    used_up(&fake).await;
    let cfg = fake.s.cell.read().await.clone();
    let used = budget::used(&cfg, None);
    assert!(merge(&fake, true).await.is_some());
    assert_eq!(budget::used(&cfg, None), used);
    assert_eq!(fake.calls().last().unwrap()["whole"], true);
}

// Prevents: a look that finds the merge before the watch has ended tells it.
#[tokio::test]
async fn a_look_at_the_same_moment_does_not_tell_it() {
    let fake = watched().await;
    let went_in = tokio::sync::Notify::new();
    let merge = async {
        goes_in(&fake);
        went_in.notify_one();
        // gh takes longer than the look and what it would tell.
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        Ok(())
    };
    let look = async {
        went_in.notified().await;
        fake.s.poll(true).await.unwrap();
        let jobs = fake.s.store().unwrap().read().unwrap().jobs;
        for id in jobs.keys() {
            fake.s.process(id).await.unwrap();
        }
    };
    let (ended, ()) = tokio::join!(fake.s.while_merging("w1", PULL, merge), look);
    assert!(ended.unwrap().1.is_some());
    assert!(items(&fake).is_empty());
    let calls = fake.s.bus.as_ref().unwrap().calls();
    assert!(calls.iter().all(|c| c.function != ON_EVENT_FN), "{calls:?}");
}
