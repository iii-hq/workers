use std::fs;

use super::super::failure::Reason;
use super::super::follow::room;
use super::super::note::{lock, save, unreadable};
use super::super::place::Made;
use super::super::progress::Stage;
use super::super::testing::*;
use super::*;

async fn silent_one(w: &World, name: &str, cfg: ShellConfig) -> String {
    let started = w.clones.start_through(w.ask(name), Arc::new(cfg), silent());
    started.await.unwrap().clone.id
}

fn in_state(w: &World, state: State) -> usize {
    let all = w.clones.status(&StatusRequest::default()).unwrap().clones;
    all.iter().filter(|clone| clone.state == state).count()
}

#[tokio::test]
async fn three_run_and_a_stop_leaves_nothing() {
    let w = world();
    let mut ids = Vec::new();
    for name in ["a", "b", "c", "d", "e"] {
        ids.push(silent_one(&w, name, cfg()).await);
    }
    for id in &ids[..3] {
        w.until(id, |s| s.stage == Some(Stage::Connecting)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        (in_state(&w, State::Running), in_state(&w, State::Waiting)),
        (3, 2)
    );
    assert_eq!(w.in_projects().len(), 3);

    // In line, and at work: the next one takes its place.
    let stopped = w.clones.stop(&ids[3]).await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    let stopped = w.clones.stop(&ids[0]).await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    assert_eq!(stopped.failure.unwrap().reason, Reason::Stopped);
    w.until(&ids[4], |s| s.state == State::Running).await;
    // One that has ended stays as it is.
    let again = w.clones.stop(&ids[0]).await.unwrap();
    assert_eq!(again.state, State::Stopped);
    let refused = w.clones.forget(&ids[4]).await.unwrap_err();
    assert_eq!(refused.code, "S210");

    // The worker ends.
    w.clones.close().await;
    assert_eq!(in_state(&w, State::Interrupted), 3);
    assert_eq!(w.in_projects(), Vec::<String>::new());

    // And the same clone once more, with a server that answers.
    let id = &ids[0];
    let retried = w.clones.retry_through(id, Arc::new(cfg()), w.near()).await;
    assert_eq!(retried.unwrap().failure, None);
    let ended = w.ended(id).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let twice = w.clones.retry(id, Arc::new(cfg()), None).await.unwrap_err();
    assert_eq!(twice.code, "S210");
    assert!(w.clones.forget(id).await.unwrap().forgotten);
    assert!(!w.clones.forget(id).await.unwrap().forgotten);
    assert_eq!(w.in_projects(), ["a"]);
}

#[tokio::test]
async fn a_server_that_says_nothing_is_not_waited_for_for_ever() {
    let w = world();
    let mut stall = cfg();
    stall.repositories.stall_secs = 1;
    let mut total = cfg();
    (total.repositories.stall_secs, total.repositories.max_secs) = (0, 1);
    for (name, cfg, setting) in [("a", stall, "stall_secs"), ("b", total, "max_secs")] {
        let id = silent_one(&w, name, cfg).await;
        let failure = w.ended(&id).await.failure.unwrap();
        assert_eq!(failure.reason, Reason::TooSlow);
        assert!(failure.message.contains(setting), "{}", failure.message);
    }
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[tokio::test]
async fn a_repository_that_is_too_large_is_deleted() {
    let w = world();
    // Nothing git could make smaller.
    let mut state = 1_u32;
    let noise = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    });
    let noise: Vec<u8> = noise.take(3 << 20).collect();
    fs::write(w.source.join("noise"), noise).unwrap();
    sh(&w.source, &["add", "noise"]);
    sh(&w.source, &["commit", "-q", "-m", "noise"]);
    let mut small = cfg();
    small.repositories.max_size_mb = 1;
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(small), w.near());
    let failure = w.ended(&started.await.unwrap().clone.id).await.failure;
    assert_eq!(failure.unwrap().reason, Reason::TooLarge);
    assert_eq!(w.in_projects(), Vec::<String>::new());
}

#[cfg(unix)]
#[tokio::test]
async fn without_room_nothing_starts_and_nothing_goes_on() {
    let w = world();
    let mut full = cfg();
    full.worktrees.keep_free_mb = u64::MAX;
    // The same is asked every second while git runs.
    assert_eq!(room(&w.projects, &full).unwrap_err().reason, Reason::NoRoom);
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(full), w.near());
    let err = started.await.unwrap_err();
    assert_eq!(err.code, "S227");
    assert!(
        err.message.contains("worktrees.keep_free_mb"),
        "{}",
        err.message
    );
    assert_eq!(w.in_projects(), Vec::<String>::new());
    assert!(!w.notes.exists());
}

/// Hours can go by between the start and the rename.
#[tokio::test]
async fn what_came_to_the_folder_meanwhile_stays() {
    let w = world();
    let target = w.projects.join("web");
    let mut made = Made::planned(&target);
    made.make().unwrap();
    write(&made.place.join("ours.txt"), "ours");
    write(&target.join("theirs.txt"), "theirs");
    assert_eq!(made.finish(&target, &cfg()).unwrap_err().code, "S213");
    assert!(target.join("theirs.txt").exists());
    fs::remove_dir_all(&target).unwrap();
    // Its parent is another folder by now.
    let away = w.top.join("away");
    fs::rename(&w.projects, &away).unwrap();
    fs::create_dir(&w.projects).unwrap();
    assert!(made.finish(&target, &cfg()).is_err());
    fs::remove_dir(&w.projects).unwrap();
    fs::rename(&away, &w.projects).unwrap();
    // And one that is empty is no hindrance.
    fs::create_dir(&target).unwrap();
    made.finish(&target, &cfg()).unwrap();
    assert!(target.join("ours.txt").exists() && !made.place.exists());
}

/// A clone as a worker leaves it that dies in the middle.
async fn left_behind(w: &World, name: &str) -> (String, Made) {
    let id = w.start(name).await;
    let ended = w.ended(&id).await;
    let target = PathBuf::from(&ended.path);
    fs::remove_dir_all(&target).unwrap();
    let mut made = Made::planned(&target);
    made.make().unwrap();
    write(&made.place.join("half.txt"), "half");
    let mut status = ended;
    (status.state, status.ended_at) = (State::Running, None);
    let record = Record {
        status,
        key: None,
        made: Some(made.clone()),
    };
    save(&w.notes, &record).unwrap();
    (id, made)
}

// Prevents: another worker's clone taken for interrupted because its lock could
// not be asked, and an empty folder deleted that only has the name.
#[cfg(unix)]
#[tokio::test]
async fn what_cannot_be_told_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let w = world();
    let (id, made) = left_behind(&w, "theirs").await;
    let lock = w.notes.join(format!("{id}.lock"));
    fs::write(&lock, "").unwrap();
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o444)).unwrap();
    // Whoever may do everything can open it all the same.
    if fs::File::options().write(true).open(&lock).is_err() {
        let next = Clones::new(w.data.clone(), Feed::new(None), nobody());
        let (left, busy) = next.read_back();
        assert!(left.is_empty() && !busy);
        let note = super::super::note::one(&w.notes, &id).unwrap();
        assert_eq!(note.status.state, State::Running);
    }

    let elsewhere = w.top.join("elsewhere");
    fs::rename(&made.place, &elsewhere).unwrap();
    fs::create_dir(&made.place).unwrap();
    made.remove().unwrap();
    assert!(made.place.exists() && elsewhere.join("half.txt").exists());
}

// Prevents: a link deleted that only has the folder's name.
#[test]
fn a_link_in_its_place_stays() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as link;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as link;
    let dir = tempfile::tempdir().unwrap();
    let mut made = Made::planned(&dir.path().join("app"));
    made.make().unwrap();
    fs::rename(&made.place, dir.path().join("ours")).unwrap();
    let theirs = dir.path().join("theirs");
    fs::create_dir(&theirs).unwrap();
    link(&theirs, &made.place).unwrap();
    assert!(made.remove().is_err());
    assert!(made.place.symlink_metadata().is_ok() && theirs.exists());
}

#[tokio::test]
async fn a_restart_clears_what_was_left_and_offers_another_try() {
    let w = world();
    let (half, half_made) = left_behind(&w, "half").await;
    let (whole, whole_made) = left_behind(&w, "whole").await;
    let (theirs, theirs_made) = left_behind(&w, "theirs").await;
    // This one had its name already, only the note was missing.
    fs::rename(&whole_made.place, w.projects.join("whole")).unwrap();
    // And here is somebody else's folder, with the same name.
    // The first one goes on elsewhere, so its number is not given again.
    fs::rename(&theirs_made.place, w.top.join("elsewhere")).unwrap();
    write(&theirs_made.place.join("theirs.txt"), "theirs");

    let next = Clones::new(w.data.clone(), Feed::new(None), nobody());
    let (left, busy) = next.read_back();
    assert!(!busy);
    // Known at once, before anything is deleted.
    let interrupted = status(&next, &half);
    assert_eq!(interrupted.state, State::Interrupted);
    assert_eq!(interrupted.failure.unwrap().reason, Reason::Interrupted);
    assert_eq!(status(&next, &whole).state, State::Done);
    assert_eq!(status(&next, &theirs).state, State::Interrupted);
    next.clone().clear(left, busy).await;
    assert!(!half_made.place.exists());
    assert!(w.projects.join("whole/half.txt").exists());
    assert!(theirs_made.place.join("theirs.txt").exists());

    let again = next.retry_through(&half, Arc::new(cfg()), w.near()).await;
    assert_eq!(again.unwrap().state, State::Waiting);
    let limit = Duration::from_secs(60);
    let ended = async {
        while status(&next, &half).state != State::Done {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(limit, ended).await.unwrap();
    assert!(w.projects.join("half/base.txt").exists());
}

/// Neither lost without a word nor in the way of the others.
#[tokio::test]
async fn a_record_that_cannot_be_read_is_named_and_stays() {
    let w = world();
    let (half, made) = left_behind(&w, "half").await;
    let broken = w.notes.join("broken.json");
    write(&broken, r#"{ "status": "private.example/web" }"#);
    let named = unreadable(&w.notes);
    let [(note, error)] = &named[..] else {
        panic!("{named:?}");
    };
    assert_eq!(note, &broken);
    // Where it breaks, but nothing of what is in it.
    let error = error.to_string();
    assert!(
        error.contains("line 1") && !error.contains("private"),
        "{error}"
    );

    let next = Clones::new(w.data.clone(), Feed::new(None), nobody());
    let (left, busy) = next.read_back();
    assert_eq!(status(&next, &half).state, State::Interrupted);
    next.clone().clear(left, busy).await;
    assert!(broken.exists() && !made.place.exists());
}

/// The one before can still be ending when the next one starts.
#[tokio::test]
async fn a_worker_leaves_the_clones_of_another_alone() {
    let w = world();
    let id = silent_one(&w, "web", cfg()).await;
    w.until(&id, |s| s.state == State::Running).await;
    let next = Clones::new(w.data.clone(), Feed::new(None), nobody());
    let (left, busy) = next.read_back();
    assert!(left.is_empty() && busy);
    assert_eq!(w.in_projects().len(), 1);
    assert!(lock(&w.notes, &id).is_err());
    w.clones.stop(&id).await.unwrap();
    assert!(!next.read_back().1);
    assert_eq!(status(&next, &id).state, State::Stopped);
}
