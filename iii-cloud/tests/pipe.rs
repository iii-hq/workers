//! A `.env` that is a pipe, as 1Password makes them (src/pipe.rs): opened when somebody asked for something, once, and
//! never waited for.
#![cfg(unix)]

mod support;

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use iii_cloud::bounded::{self, Own};
use iii_cloud::pipe::{self, Look};
use support::pipe::*;

const MAX: u64 = 1 << 20;

/// What a pipe gave is known to all of the process, and forgotten in all of it.
async fn alone() -> tokio::sync::MutexGuard<'static, ()> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    ONE.lock().await
}

fn env(path: &Path) -> Result<String, String> {
    bounded::env(path, MAX, Look::to_use()).map_err(|e| e.to_string())
}

/// What is hidden for it: what it holds, whether that is all, and what it held before.
fn held(path: &Path, look: Look) -> (Option<String>, bool, Vec<String>) {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (now, before) = bounded::held(path, MAX, look, bounded::own);
    let before = before.iter().map(|b| text(b)).collect();
    match now {
        Own::Absent => (None, true, before),
        Own::Unread => (None, false, before),
        Own::Bytes(now, more) => (Some(text(&now)), !more, before),
    }
}

fn some(text: &str) -> Option<String> {
    Some(text.to_string())
}

fn dir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".env");
    (dir, path)
}

/// Halfway through, and then the rest.
fn halves(file: &mut File, a: &str, b: &str) {
    let _ = file.write_all(a.as_bytes());
    std::thread::sleep(Duration::from_millis(300));
    let _ = file.write_all(b.as_bytes());
}

#[tokio::test]
async fn its_text_is_read_whole_and_once_for_whoever_needs_it() {
    let _one = alone().await;
    let (_dir, path) = dir();
    let text = "PAY_KEY=copper-lantern\n";
    let pipe = Pipe::giving(&path, text);
    assert_eq!(env(&path), Ok(text.into()));
    assert_eq!(held(&path, Look::to_hide()), (some(text), true, vec![]));
    assert_eq!(env(&path), Ok(text.into()));
    assert_eq!(pipe.asked(), 1);
    // In two halves, with time between them.
    let (_dir, path) = dir();
    let pipe = Pipe::new(&path, false, |file, _| {
        halves(file, "PAY_KEY=copper-", "lantern\n")
    });
    assert_eq!(env(&path), Ok(text.into()));
    assert_eq!(pipe.asked(), 1);
    // It opens it again at once for the next reader, and this one gets the text twice.
    let (_dir, path) = dir();
    let long = format!("{text}# {}\n", "x".repeat(200_000));
    let given = long.clone();
    let _pipe = Pipe::new(&path, true, move |file, _| {
        let _ = file.write_all(given.as_bytes());
    });
    assert_eq!(env(&path), Ok(long));
}

#[tokio::test]
async fn one_that_gives_nothing_is_left_after_two_seconds_and_not_asked_again_at_once() {
    let _one = alone().await;
    let (_dir, path) = dir();
    make(&path);
    let mut opens = Opens::of(&path);
    let started = Instant::now();
    let why = env(&path).unwrap_err();
    let took = started.elapsed().as_secs_f64();
    assert!((1.9..4.0).contains(&took), "{took}");
    assert!(why.contains("gave nothing in 2 seconds"), "{why}");
    // Whatever else of the same call needs it knows that already.
    assert_eq!(held(&path, Look::to_hide()), (None, false, vec![]));
    assert_eq!(env(&path).unwrap_err(), why);
    assert!(started.elapsed().as_secs_f64() < took + 1.0);
    assert_eq!(opens.count(), 1);
    assert!(is_pipe(&path));
    // One that begins and never ends: what it gave is hidden, and it says that there is more.
    let (_dir, path) = dir();
    let _pipe = Pipe::new(&path, false, |file, _| {
        let _ = file.write_all(b"PAY_KEY=copper-lantern\nOTHER_");
        std::thread::sleep(Duration::from_secs(5));
    });
    let started = Instant::now();
    assert_eq!(
        env(&path).unwrap_err(),
        "it is a pipe, and it was not given whole"
    );
    assert!(started.elapsed() < Duration::from_secs(4));
    let (now, whole, _) = held(&path, Look::to_hide());
    assert!(now.unwrap().starts_with("PAY_KEY=copper-lantern\n") && !whole);
    // One without an end.
    let (_dir, path) = dir();
    let _pipe = Pipe::new(&path, false, |file, _| {
        while file.write_all(&[b'#'; 64 << 10]).is_ok() {}
    });
    let started = Instant::now();
    assert_eq!(
        env(&path).unwrap_err(),
        "it is a pipe, and it was not given whole"
    );
    let (now, whole, _) = held(&path, Look::to_hide());
    assert_eq!((now.unwrap().len() as u64, whole), (MAX, false));
    assert!(started.elapsed() < Duration::from_secs(6));
}

#[tokio::test]
async fn many_at_the_same_time_share_one_reading() {
    let _one = alone().await;
    let (dir, path) = dir();
    let link = dir.path().join(".env.local");
    std::os::unix::fs::symlink(".env", &link).unwrap();
    let pipe = Pipe::new(&path, false, |file, n| {
        halves(file, "PAY_KEY=", &format!("copper-{n}\n"));
    });
    let start = Arc::new(Barrier::new(8));
    let all: Vec<_> = (0..8)
        .map(|n| {
            let (start, path) = (start.clone(), [&path, &link][n % 2].clone());
            std::thread::spawn(move || {
                start.wait();
                env(&path)
            })
        })
        .collect();
    for one in all {
        assert_eq!(one.join().unwrap(), Ok("PAY_KEY=copper-0\n".into()));
    }
    assert_eq!(pipe.asked(), 1);
    // Many pipes that give nothing have as long as one.
    let dir = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = (0..40)
        .map(|n| dir.path().join(format!(".env.{n}")))
        .collect();
    paths.iter().for_each(|path| make(path));
    let started = Instant::now();
    let look = Look::to_hide();
    pipe::read_all(&paths, look);
    for path in &paths {
        assert_eq!(held(path, look), (None, false, vec![]));
    }
    let took = started.elapsed().as_secs_f64();
    assert!(took < 5.0, "{took}");
}

/// A repository may be anybody's, and a link of it may lead anywhere: it opens no pipe that isn't a `.env`.
#[tokio::test]
async fn a_link_leads_to_no_other_pipe() {
    let _one = alone().await;
    let (dir, path) = dir();
    let other = dir.path().join("orders.sock");
    let pipe = Pipe::giving(&other, "PAY_KEY=copper-lantern\n");
    std::os::unix::fs::symlink("orders.sock", &path).unwrap();
    assert_eq!(env(&path).unwrap_err(), "it is not a plain file");
    assert_eq!(held(&path, Look::to_hide()), (None, false, vec![]));
    assert_eq!(pipe.asked(), 0);
}

#[tokio::test]
async fn nothing_opens_it_before_somebody_asked() {
    let _one = alone().await;
    let (_dir, path) = dir();
    let pipe = Pipe::giving(&path, "PAY_KEY=copper-lantern\n");
    let unknown = (None, false, vec![]);
    assert_eq!(held(&path, Look::by_itself()), unknown);
    pipe::read_all(std::slice::from_ref(&path), Look::by_itself());
    // Also not what is read for its values, in what this worker does by itself, whatever task does it.
    let of = path.clone();
    let of = async move {
        let inner = of.clone();
        let task = tokio::spawn(pipe::call(async move { env(&inner).is_err() }));
        (env(&of).is_err(), task.await.unwrap())
    };
    assert_eq!(pipe::unasked(of).await, (true, true));
    assert_eq!(pipe.asked(), 0);
    // Then what it gave is good for the rest.
    assert!(env(&path).is_ok());
    let known = (some("PAY_KEY=copper-lantern\n"), true, vec![]);
    assert_eq!(held(&path, Look::by_itself()), known);
    assert!(pipe::unasked(async { env(&path) }).await.is_ok());
    assert_eq!(pipe.asked(), 1);
    // Until it is forgotten: nobody has asked again.
    let gave = pipe::forget();
    assert!(gave.iter().any(|text| text == b"PAY_KEY=copper-lantern\n"));
    assert_eq!(held(&path, Look::by_itself()), unknown);
    assert_eq!(pipe.asked(), 1);
    assert!(env(&path).is_ok());
    assert_eq!(pipe.asked(), 2);
}

/// Takes 10 real seconds: that is how long what it gave is good for a press.
#[tokio::test]
async fn a_name_that_is_gone_from_it_is_still_hidden() {
    let _one = alone().await;
    let (_dir, path) = dir();
    let texts = ["PAY_KEY=copper-lantern\n", "MAIL_KEY=tide-lamp\n"];
    let given = Arc::new(AtomicUsize::new(0));
    let which = given.clone();
    let pipe = Pipe::new(&path, false, move |file, _| {
        let _ = file.write_all(texts[which.load(SeqCst)].as_bytes());
    });
    assert_eq!(env(&path), Ok(texts[0].into()));
    given.store(1, SeqCst);
    std::thread::sleep(Duration::from_millis(10_100));
    // Whoever hides, and what goes on by itself, has the first a while longer.
    for look in [Look::to_hide(), Look::by_itself()] {
        assert_eq!(held(&path, look), (some(texts[0]), true, vec![]));
    }
    assert_eq!(pipe.asked(), 1);
    assert_eq!(env(&path), Ok(texts[1].into()));
    let both = |now| (now, true, vec![texts[0].to_string()]);
    assert_eq!(held(&path, Look::by_itself()), both(some(texts[1])));
    // A plain file takes its place: what the pipe gave is hidden all the same.
    drop(pipe);
    std::fs::remove_file(&path).unwrap();
    std::fs::write(&path, "NEW_KEY=river\n").unwrap();
    let (now, whole, before) = held(&path, Look::to_hide());
    assert_eq!((now, whole), (some("NEW_KEY=river\n"), true));
    assert_eq!(before, texts);
    assert_eq!(env(&path), Ok("NEW_KEY=river\n".into()));
}

/// It is somebody's, and goes with them: also what of it was kept to be hidden. What the person gave stays.
#[tokio::test]
async fn what_it_gave_goes_when_the_person_signs_out_or_removes_a_project() {
    use iii_cloud::types::*;
    let _one = alone().await;
    let h = support::harness("http://127.0.0.1:9", Arc::default());
    let (dir, path) = dir();
    let _pipe = Pipe::giving(&path, "PAY_KEY=copper-lantern\n");
    let row = |cloud: &str| RecentProject {
        path: dir.path().to_string_lossy().into_owned(),
        repository: "acme/courier".into(),
        cloud_project_id: cloud.into(),
        cloud_project_name: "courier".into(),
        team_name: None,
        environment_id: None,
        environment_name: None,
        mode: WorkspaceMode::Worktree,
        used_at: "2026-12-24T00:00:00Z".into(),
        missing: false,
        team_id: None,
    };
    h.ctx
        .store
        .update(|s| s.recent_projects = vec![row("p"), row("q")]);
    for signs_out in [true, false] {
        assert!(env(&path).is_ok());
        let given = ["copper-lantern", "typed-by-ana"].map(String::from);
        *h.ctx.known_secrets.lock().unwrap() = given.to_vec();
        match signs_out {
            true => h
                .ctx
                .set_connection(Connection::signed_out("http://127.0.0.1:9")),
            false => {
                let request = ProjectForget {
                    path: row("p").path,
                    cloud_project_id: "p".into(),
                    confirm: Some(true),
                };
                let told = iii_cloud::project::forget(&h.ctx, request).await;
                assert!(told.unwrap().removed);
            }
        }
        assert_eq!(*h.ctx.known_secrets.lock().unwrap(), ["typed-by-ana"]);
        let now = held(&path, Look::by_itself());
        assert_eq!(now, (None, false, vec![]), "{signs_out}");
    }
}
