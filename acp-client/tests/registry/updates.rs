//! Each check gets the time from the test. The list and npm are local.

use super::*;
use acp_client::registry::install::InstalledAgent;

#[path = "events.rs"]
mod events;
#[path = "updates/priority.rs"]
mod priority;
#[path = "updates/record.rs"]
mod record;

const DAY: i64 = 86_400_000;

async fn row(worker: &Manager) -> InstalledAgent {
    worker.registry_installed().await.unwrap().agents.remove(0)
}

async fn switch(worker: &Manager, enabled: bool) {
    let now = row(worker).await.now.unwrap();
    worker
        .registry_updates(request(json!({
            "id": "made-up", "fingerprint": now.fingerprint, "enabled": enabled
        })))
        .await
        .unwrap();
}

async fn installed(desk: &Desk) -> Arc<Manager> {
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    switch(&worker, true).await;
    worker.probe("reg-made-up").await.unwrap();
    worker
}

/// A worker that starts looks at the agent by itself, and an agent that is
/// being looked at isn't idle. The first look here can come before that one,
/// the second only after it.
async fn looked_at(worker: &Arc<Manager>) {
    for _ in 0..2 {
        worker.probe("reg-made-up").await.unwrap();
    }
}

/// A conversation, a stale page and a request for all agents have no say.
#[tokio::test]
async fn only_the_person_can_opt_in_one_installed_agent() {
    let desk = Desk::new();
    let worker = desk.worker().await;
    install(&worker).await;
    at(&worker, Step::Done).await;
    see(&worker).await;
    let first = row(&worker).await;
    assert!(!first.update_by_itself);
    let fingerprint = first.now.unwrap().fingerprint;
    for payload in [
        json!({"id":"made-up", "fingerprint":fingerprint, "enabled":true, "session_id":"s1"}),
        json!({"id":"made-up", "fingerprint":"old", "enabled":true}),
        json!({"id":"*", "fingerprint":fingerprint, "enabled":true}),
    ] {
        worker.registry_updates(request(payload)).await.unwrap_err();
    }
    desk.releases("1.1.0");
    worker.check_updates_at(0).await;
    worker.check_updates_at(4 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    switch(&worker, true).await;
    let worker = desk.restart(worker).await;
    assert!(row(&worker).await.update_by_itself);
    switch(&worker, false).await;
    assert!(!row(&worker).await.update_by_itself);
}

/// A changed file starts the clock over, including across restarts. An
/// offline check must never install from the cached list.
#[tokio::test]
async fn three_days_for_the_same_checksum_then_back_stays_off() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.1.0");
    worker.check_updates_at(0).await;
    let looks = desk.publisher.looks.load(Ordering::SeqCst);
    worker.check_updates_at(DAY - 1).await;
    assert_eq!(desk.publisher.looks.load(Ordering::SeqCst), looks);
    desk.publisher
        .now
        .lock()
        .unwrap()
        .1
        .extend_from_slice(b"# republished\n");
    worker.check_updates_at(DAY).await;
    assert!(row(&worker).await.update_note.unwrap().contains("checksum"));
    let worker = desk.restart(worker).await;
    looked_at(&worker).await;
    worker.check_updates_at(4 * DAY - 1).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    desk.publisher.offline.store(true, Ordering::SeqCst);
    worker.check_updates_at(5 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    desk.publisher.offline.store(false, Ordering::SeqCst);
    worker.check_updates_at(6 * DAY).await;
    let current = row(&worker).await;
    let now = current.now.unwrap();
    assert_eq!(now.version, "1.1.0");
    assert_eq!(now.updated_from, some("1.0.0"));
    assert_eq!(now.installed_at_ms, 6 * DAY);
    assert!(now.taken.is_none());
    assert!(current.updates_agreed.is_some());
    assert_eq!(now.agreed, current.updates_agreed);
    assert_eq!(current.before.unwrap().version, "1.0.0");
    assert_eq!(current.update_note, None);
    go_back(&worker).await;
    let worker = desk.restart(worker).await;
    worker.check_updates_at(7 * DAY).await;
    worker.check_updates_at(10 * DAY).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), some("1.1.0"), None]
    );
    assert!(!row(&worker).await.update_by_itself);
}

/// None of these changes may even start a download. The page still offers
/// the person the normal update.
#[tokio::test]
async fn changed_launch_source_or_major_version_waits_for_the_person() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    for (i, change) in [
        json!({"cmd":"other"}),
        json!({"args":["new"]}),
        json!({"env":{"MODE":"other"}}),
        json!({"archive":"https://other.example/made-up"}),
        json!({"sha256":null}),
        json!({}),
    ]
    .into_iter()
    .enumerate()
    {
        let version = if change == json!({}) {
            "2.0.0"
        } else {
            "1.1.0"
        };
        desk.releases(version);
        *desk.publisher.change.lock().unwrap() = change;
        let start = i as i64 * 4 * DAY;
        worker.check_updates_at(start).await;
        worker.check_updates_at(start + 3 * DAY).await;
        assert_eq!(row(&worker).await.listed, some(version));
        assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    }
}

/// Check the bytes and the signing team before trying the program.
#[tokio::test]
async fn neither_bad_bytes_nor_another_team_can_take_over() {
    let mut desk = Desk::new();
    let team = Arc::new(Mutex::new(Some("FIRST12345".to_string())));
    let signing = team.clone();
    desk.signer = Some(Arc::new(move |_| {
        let team = signing.lock().unwrap().clone();
        Box::pin(async move {
            Ok(team.map(|team| Signed {
                name: "Example".into(),
                team: Some(team),
            }))
        })
    }));
    let worker = installed(&desk).await;
    desk.releases("1.0.1");
    worker.check_updates_at(0).await;
    let mut body = desk.publisher.now.lock().unwrap().1.clone();
    body.push(b' ');
    body.remove(0);
    *desk.publisher.sends.lock().unwrap() = Some(body);
    worker.check_updates_at(3 * DAY).await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.0");
    *desk.publisher.sends.lock().unwrap() = None;
    *team.lock().unwrap() = Some("OTHER12345".into());
    worker.check_updates_at(4 * DAY).await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.0");
    *team.lock().unwrap() = None;
    worker.check_updates_at(5 * DAY).await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.0");
    *team.lock().unwrap() = Some("FIRST12345".into());
    worker.check_updates_at(6 * DAY).await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.1");
}

/// A broken release doesn't get a second unattended try.
#[tokio::test]
async fn a_failed_trial_keeps_the_old_version_and_turns_updates_off() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    *desk.publisher.now.lock().unwrap() = ("1.0.1".into(), b"#!/bin/sh\nexit 3\n".to_vec());
    worker.check_updates_at(0).await;
    worker.check_updates_at(3 * DAY).await;
    let current = row(&worker).await;
    assert!(!current.update_by_itself);
    assert!(
        current
            .update_note
            .unwrap()
            .contains("failed its first start")
    );
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    assert_eq!(desk.folders().len(), 1);
}

/// A chat that claims the old version while the download runs keeps it.
#[tokio::test]
async fn a_chat_wins_both_before_and_during_a_download() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.0.1");
    worker.check_updates_at(0).await;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    *desk.publisher.pause.lock().unwrap() = Some(barrier.clone());
    let checking = worker.clone();
    let mut task = tokio::spawn(async move { checking.check_updates_at(3 * DAY).await });
    tokio::select! {
        _ = barrier.wait() => {}
        done = &mut task => panic!("download did not start: {done:?}"),
    }
    turn(&desk, "t1").await;
    barrier.wait().await;
    task.await.unwrap();
    assert_eq!(desk.folders().len(), 1);
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.0");
    worker.check_updates_at(4 * DAY).await;
    turn(&desk, "t2").await;
    assert_eq!(row(&worker).await.now.unwrap().version, "1.0.0");
}

/// A manual install owns the check until the person stops it.
#[tokio::test]
async fn no_background_lookup_during_a_manual_install() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.0.1");
    desk.publisher.hangs.store(true, Ordering::SeqCst);
    install(&worker).await;
    let looks = desk.publisher.looks.load(Ordering::SeqCst);
    worker.check_updates_at(0).await;
    assert_eq!(desk.publisher.looks.load(Ordering::SeqCst), looks);
    let stop = json!({"id":"made-up","fingerprint":standing(&worker).fingerprint});
    worker.registry_stop(request(stop)).await.unwrap();
}

/// The whole npm lock must age, and a new script or bin needs a person
/// even if the command and the total number of scripts stayed the same.
#[tokio::test]
async fn npm_checks_the_lock_bin_and_which_packages_bring_scripts() {
    let desk = Desk::new();
    desk.comes_from_npm();
    let worker = installed(&desk).await;
    desk.releases("1.0.1");
    desk.npm_has("1.0.1");
    let lock = desk.npm.path().join("lock");
    let original: Value = serde_json::from_slice(&std::fs::read(&lock).unwrap()).unwrap();
    let mut changed = original.clone();
    changed["packages"]["node_modules/made-up"]["hasInstallScript"] = json!(true);
    changed["packages"]["node_modules/needed"]["hasInstallScript"] = json!(false);
    std::fs::write(&lock, changed.to_string()).unwrap();
    worker.check_updates_at(0).await;
    worker.check_updates_at(3 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);

    let mut changed = original.clone();
    changed["packages"]["node_modules/made-up"]["bin"] = json!({"other":"agent"});
    std::fs::write(&lock, changed.to_string()).unwrap();
    worker.check_updates_at(4 * DAY).await;
    assert!(row(&worker).await.update_note.unwrap().contains("checksum"));
    worker.check_updates_at(7 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);

    std::fs::write(&lock, original.to_string()).unwrap();
    worker.check_updates_at(8 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    // Same lock flag on the dependency, with an additional hook.
    let manifest = desk.npm.path().join("needed.json");
    std::fs::write(
        &manifest,
        r#"{"scripts":{"install":"one","postinstall":"two"}}"#,
    )
    .unwrap();
    worker.check_updates_at(11 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
    std::fs::write(&manifest, r#"{"scripts":{"install":"one"}}"#).unwrap();
    worker.check_updates_at(12 * DAY).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.1"), some("1.0.0"), None]
    );
}

/// A different checksum on a page between checks also resets the wait.
#[tokio::test]
async fn opening_the_list_counts_a_changed_checksum() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.0.1");
    worker.check_updates_at(0).await;
    desk.publisher.now.lock().unwrap().1.push(b'\n');
    worker.registry_list(request(json!({}))).await.unwrap();
    assert!(row(&worker).await.update_note.unwrap().contains("checksum"));
    worker.check_updates_at(3 * DAY).await;
    assert_eq!(versions(&worker).await, [some("1.0.0"), None, None]);
}
