//! What a person can do while a daily check is running.

use super::*;

async fn downloading(desk: &Desk, worker: &Arc<Manager>) -> tokio::task::JoinHandle<()> {
    desk.releases("1.2.0");
    worker.check_updates_at(0).await;
    let pause = Arc::new(tokio::sync::Barrier::new(2));
    *desk.publisher.pause.lock().unwrap() = Some(pause.clone());
    let checking = worker.clone();
    let mut task = tokio::spawn(async move { checking.check_updates_at(3 * DAY).await });
    // The publisher waits at a second barrier until its download is dropped.
    tokio::select! {
        _ = pause.wait() => {}
        done = &mut task => panic!("download did not start: {done:?}"),
    }
    task
}

/// A rollback takes priority and stays off, even after a restart.
#[tokio::test]
async fn going_back_interrupts_a_download() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    update(&desk, &worker, "1.1.0").await;
    see(&worker).await;
    worker.probe("reg-made-up").await.unwrap();
    let task = downloading(&desk, &worker).await;
    go_back(&worker).await;
    task.await.unwrap();
    let worker = desk.restart(worker).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), some("1.1.0"), None]
    );
    assert!(!row(&worker).await.update_by_itself);
    assert_eq!(desk.folders().len(), 2);
}

/// Removal leaves neither an unfinished download nor a later install.
#[tokio::test]
async fn removing_interrupts_a_download() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    let task = downloading(&desk, &worker).await;
    remove(&worker).await.unwrap();
    task.await.unwrap();
    assert_eq!(versions(&worker).await, [None, None, None]);
    assert!(!desk.data.path().join("made-up").exists());
}

/// A manual install still needs its second yes. It keeps the switch.
#[tokio::test]
async fn installing_by_hand_interrupts_a_download() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    let task = downloading(&desk, &worker).await;
    install(&worker).await;
    task.await.unwrap();
    at(&worker, Step::Done).await;
    assert_eq!(
        versions(&worker).await,
        [some("1.0.0"), None, some("1.2.0")]
    );
    assert!(row(&worker).await.update_by_itself);
    assert_eq!(desk.folders().len(), 2);
}

/// A person can approve the same version while its trial is still running.
/// Stopping the trial neither spoils that page nor counts as a failure.
#[tokio::test]
async fn a_manual_install_wins_during_the_trial_start() {
    let desk = Desk::new();
    let worker = installed(&desk).await;
    desk.releases("1.1.0");
    worker.check_updates_at(0).await;
    let previous = desk.agent.log().len();
    desk.agent
        .rewrite(json!({"answers":{"initialize":{"hang":true}}}));
    let checking = worker.clone();
    let task = tokio::spawn(async move { checking.check_updates_at(3 * DAY).await });
    eventually("the trial asked to initialize", || async {
        desk.agent
            .log()
            .iter()
            .skip(previous)
            .any(|frame| frame["method"] == "initialize")
    })
    .await;
    desk.agent.rewrite(json!({}));
    install(&worker).await;
    task.await.unwrap();
    at(&worker, Step::Done).await;
    let agent = row(&worker).await;
    assert!(agent.update_by_itself);
    assert_eq!(agent.update_note, None);
    assert_eq!(agent.now.unwrap().version, "1.0.0");
    assert_eq!(agent.new.unwrap().version, "1.1.0");
    assert_eq!(desk.folders().len(), 2);
}
