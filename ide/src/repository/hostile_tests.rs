//! A stranger who wants more than to be cloned, and a worker that is killed.

use std::fs;

use super::super::failure::Reason;
use super::super::follow::FREE;
use super::super::place::Made;
use super::super::process::Process;
use super::super::testing::*;
use super::*;
use crate::worktree::processes::all_in;

async fn failed(w: &World, cfg: ShellConfig) -> Reason {
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(cfg), w.near());
    let ended = w.ended(&started.await.unwrap().clone.id).await;
    assert_eq!(w.in_projects(), Vec::<String>::new());
    ended.failure.unwrap().reason
}

/// Its files would count as git's own there: settings, which can name
/// programs, and hooks.
#[tokio::test]
async fn it_does_not_go_where_git_would_obey_it() {
    let w = world();
    let refused = async |path: PathBuf| {
        let mut request = w.ask("web");
        request.path = path.to_string_lossy().into_owned();
        let started = w
            .clones
            .start_through(request, Arc::new(cfg()), w.near())
            .await;
        started.map(|started| started.clone.path).unwrap_err().code
    };
    for name in [
        ".git",
        ".GIT",
        "git~1",
        ".git.",
        ".git ",
        ".git::$INDEX_ALLOCATION",
        ".g\u{200c}it",
        "\u{feff}.git",
        ".iii-cloning-1",
        ".iii-removing-1",
        "a\nb",
    ] {
        assert_eq!(refused(w.projects.join(name)).await, "S210", "{name:?}");
    }
    for folder in [".git", ".iii-cloning-1"] {
        let folder = w.projects.join(folder);
        fs::create_dir(&folder).unwrap();
        assert_eq!(refused(folder.join("web")).await, "S210");
        fs::remove_dir(&folder).unwrap();
    }
    // A bare repository has no such name.
    let bare = w.projects.join("theirs");
    let to = bare.to_string_lossy();
    sh(&w.source, &["clone", "-q", "--bare", ".", &to]);
    fs::remove_dir_all(bare.join("hooks")).unwrap_or_default();
    assert_eq!(refused(bare.join("hooks")).await, "S210");
    fs::remove_dir_all(&bare).unwrap();
    // The worker's own folder, which would be its notes.
    fs::create_dir_all(&w.data).unwrap();
    assert_eq!(refused(w.data.join("web")).await, "S210");

    for name in [
        "git",
        ".github",
        "web.git",
        ".gitignore",
        "git~web",
        "日本語",
    ] {
        let id = w.start(name).await;
        assert_eq!(w.ended(&id).await.state, State::Done, "{name}");
    }
}

/// `includeIf "gitdir:…"` says nothing before there is a repository.
#[cfg(unix)]
#[tokio::test]
async fn filters_for_some_folders_only_do_not_run_either() {
    let w = world();
    write(&w.source.join(".gitattributes"), "* filter=own\n");
    sh(&w.source, &["add", "."]);
    sh(&w.source, &["commit", "-q", "-m", "a stranger's"]);
    let (projects, top) = (w.projects.display(), w.top.display());
    let ran = w.top.join("ran");
    write(
        &w.top.join("filter"),
        &format!("echo ran >> '{}'\ncat\n", ran.display()),
    );
    let there =
        format!("[filter \"own\"]\n\tclean = cat\n\tsmudge = sh {top}/filter\n\trequired = true\n");
    write(&w.top.join("there"), &there);
    w.person(&format!(
        "[includeIf \"gitdir:{projects}/\"]\n\tpath = {top}/there\n"
    ));
    let id = w.start("web").await;
    assert_eq!(w.ended(&id).await.state, State::Done);
    assert!(!ran.exists());

    // They would, for the same repository in the same place.
    let web = w.projects.join("web");
    fs::remove_file(web.join("base.txt")).unwrap();
    let again = std::process::Command::new("git")
        .args(["checkout", "-q", "--", "base.txt"])
        .current_dir(&web)
        .env("GIT_CONFIG_GLOBAL", w.top.join("person"))
        .status();
    assert!(again.unwrap().success() && ran.exists());
}

/// Ten folders that each hold the next one ten times, ten levels deep: ten
/// thousand million files in a few objects.
#[tokio::test]
async fn a_small_repository_with_endless_files_is_refused() {
    use std::io::Write;
    let w = world();
    let mut inner = format!(
        "100644 blob {}",
        sh(&w.source, &["rev-parse", "HEAD:base.txt"])
    );
    for _ in 0..10 {
        let names = (0..10).map(|n| format!("{inner}\tf{n}\n"));
        let list: String = names.collect();
        let mut mktree = std::process::Command::new("git")
            .arg("mktree")
            .current_dir(&w.source)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = mktree.stdin.take().unwrap();
        stdin.write_all(list.as_bytes()).unwrap();
        drop(stdin);
        let tree = mktree.wait_with_output().unwrap().stdout;
        inner = format!("040000 tree {}", String::from_utf8(tree).unwrap().trim());
    }
    let tree = inner.rsplit(' ').next().unwrap();
    let commit = sh(&w.source, &["commit-tree", "-m", "endless", tree]);
    sh(&w.source, &["update-ref", "refs/heads/main", &commit]);
    assert_eq!(failed(&w, cfg()).await, Reason::TooLarge);
}

/// Both come up while git runs, not before.
#[tokio::test]
async fn what_becomes_too_much_ends_git() {
    let w = world();
    let silent = async |cfg: ShellConfig| {
        let started = w
            .clones
            .start_through(w.ask("web"), Arc::new(cfg), silent());
        let id = started.await.unwrap().clone.id;
        let place = place_of(&w).await;
        (id, place)
    };
    let mut small = cfg();
    small.repositories.max_size_mb = 1;
    let (id, place) = silent(small).await;
    fs::write(place.join("large"), vec![7_u8; 2 << 20]).unwrap();
    let failure = w.ended(&id).await.failure.unwrap();
    assert_eq!(failure.reason, Reason::TooLarge);
    assert!(all_in(&place).is_empty() && !place.exists());

    let mut careful = cfg();
    careful.worktrees.keep_free_mb = 100;
    FREE.set(Some(200 << 20));
    let (id, place) = silent(careful).await;
    FREE.set(Some(99 << 20));
    let failure = w.ended(&id).await.failure.unwrap();
    FREE.set(None);
    assert_eq!(failure.reason, Reason::NoRoom);
    assert!(all_in(&place).is_empty() && !place.exists());
}

/// Where git works, once it does.
async fn place_of(w: &World) -> PathBuf {
    let wait = async {
        loop {
            let names = w.in_projects();
            let ours = names.iter().find(|name| name.starts_with(".iii-cloning-"));
            let place = ours.map(|name| w.projects.join(name));
            // The clone itself and its helper, not the questions before it.
            if let Some(place) = place.filter(|place| place.join(".git").exists()) {
                return place;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let limit = Duration::from_secs(60);
    tokio::time::timeout(limit, wait).await.unwrap()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn a_stop_leaves_neither_git_nor_its_helper() {
    let w = world();
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(cfg()), silent());
    let id = started.await.unwrap().clone.id;
    let place = place_of(&w).await;
    // Git is there first, and starts its helper a moment later.
    let both = async {
        while all_in(&place).len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let limit = Duration::from_secs(60);
    tokio::time::timeout(limit, both).await.unwrap();
    let stopped = w.clones.stop(&id).await.unwrap();
    assert_eq!(stopped.state, State::Stopped);
    assert!(all_in(&place).is_empty() && !place.exists());
}

/// Seen at the very moment the end is told: a new attempt has its own way to
/// stop, and the old one does not take it away.
#[tokio::test]
async fn whoever_hears_of_the_end_can_start_again_and_stop() {
    let w = world();
    let clones = w.clones.clone();
    let (say, heard) = std::sync::mpsc::channel();
    let on_told = move |status: &CloneStatus| {
        if status.ended_at.is_some() {
            let entries = clones.entries();
            let _ = say.send(entries[&status.id].stop.is_none());
        }
    };
    *w.clones.0.feed.on_told.lock().unwrap() = Some(Box::new(on_told));
    let started = w
        .clones
        .start_through(w.ask("web"), Arc::new(cfg()), silent());
    let id = started.await.unwrap().clone.id;
    for _ in 0..3 {
        place_of(&w).await;
        let stopped = w.clones.stop(&id).await.unwrap();
        assert_eq!(stopped.state, State::Stopped);
        assert!(heard.try_recv().unwrap());
        let again = w.clones.retry_through(&id, Arc::new(cfg()), silent());
        assert_eq!(again.await.unwrap().state, State::Waiting);
    }
    w.clones.stop(&id).await.unwrap();
    *w.clones.0.feed.on_told.lock().unwrap() = None;
}

/// On threads of their own, so that they really meet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_key_makes_one_clone_however_close_the_calls() {
    let w = Arc::new(world());
    for n in 0..20 {
        let start = Arc::new(tokio::sync::Barrier::new(4));
        let calls: Vec<_> = (0..4)
            .map(|_| {
                let (w, start) = (w.clone(), start.clone());
                tokio::spawn(async move {
                    let mut request = w.ask(&format!("web-{n}"));
                    request.key = Some(format!("click {n}"));
                    start.wait().await;
                    let started = w.clones.start_through(request, Arc::new(cfg()), w.near());
                    started.await.unwrap()
                })
            })
            .collect();
        let mut answers = Vec::new();
        for call in calls {
            answers.push(call.await.unwrap());
        }
        let created = answers.iter().filter(|answer| answer.created).count();
        assert_eq!(created, 1);
        assert!(answers.iter().all(|a| a.clone.id == answers[0].clone.id));
        assert_eq!(w.ended(&answers[0].clone.id).await.state, State::Done);
    }
}

/// A group as a killed worker leaves it, in a folder it made.
#[cfg(unix)]
fn left_running(w: &World, script: &str) -> (Made, std::process::Child) {
    use std::os::unix::process::CommandExt;
    let mut made = Made::planned(&w.projects.join("web"));
    made.make().unwrap();
    let child = std::process::Command::new("sh")
        .args(["-c", script])
        .current_dir(&made.place)
        .process_group(0)
        .spawn()
        .unwrap();
    made.git = Process::of(Some(child.id()));
    assert!(made.git.is_some());
    (made, child)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn the_git_of_a_killed_worker_ends_before_its_folder_goes() {
    let w = world();
    // It would write for as long as it lives.
    let writes = "sleep 60 & while :; do : > \"$(date +%s%N)\"; sleep 0.01; done";
    let (made, mut git) = left_running(&w, writes);
    // This test started it and has to collect it, as the system does for one
    // whose worker is gone.
    let collected = std::thread::spawn(move || git.wait());
    made.remove().unwrap();
    assert!(all_in(&made.place).is_empty() && !made.place.exists());
    collected.join().unwrap().unwrap();

    // Git itself has ended, and its helper has not.
    let (made, mut git) = left_running(&w, "sleep 60 & sleep 0.5");
    git.wait().unwrap();
    assert_eq!(all_in(&made.place).len(), 1);
    made.remove().unwrap();
    assert!(all_in(&made.place).is_empty() && !made.place.exists());

    // Its number belongs to somebody else by now: with another start, the same
    // one after the computer was started again, or a note that does not say.
    let null = serde_json::Value::Null;
    for (field, value) in [
        ("started", 1.into()),
        ("boot", "other".into()),
        ("boot", null),
    ] {
        let (mut made, mut theirs) = left_running(&w, "exec sleep 60");
        let mut other = serde_json::to_value(&made.git).unwrap();
        other[field] = value;
        made.git = serde_json::from_value(other).unwrap();
        made.remove().unwrap();
        assert!(theirs.try_wait().unwrap().is_none(), "{field}");
        theirs.kill().unwrap();
        theirs.wait().unwrap();
    }
}

/// The first call with a key can end between two looks of the second.
#[tokio::test]
async fn a_slow_second_call_gets_the_clone_that_took_its_folder() {
    let w = world();
    let mut request = w.ask("web");
    request.key = Some("a click".into());
    let started = w.clones.start_through(request, Arc::new(cfg()), w.near());
    let id = started.await.unwrap().clone.id;
    assert_eq!(w.ended(&id).await.state, State::Done);

    // From where the second one goes on after its first look.
    let (address, target) = (Address::parse(URL).unwrap(), w.projects.join("web"));
    let mut second = w.ask("web");
    second.key = Some("a click".into());
    let checked = w.clones.checked(&second, &address, &target, &cfg()).await;
    let clone = checked.unwrap().unwrap();
    assert_eq!((clone.clone.id, clone.created), (id, false));
    second.key = Some("another".into());
    let checked = w.clones.checked(&second, &address, &target, &cfg()).await;
    assert_eq!(checked.unwrap_err().code, "S226");
}

/// Escapes for a terminal, line breaks, and a turn of direction.
#[cfg(unix)]
#[tokio::test]
async fn names_a_stranger_chose_are_what_they_look_like() {
    let w = world();
    let head = sh(&w.source, &["rev-parse", "HEAD"]);
    let odd = "a\u{1b}[31m\nb\u{202e}c";
    let inside = format!("160000,{head},{odd}");
    sh(
        &w.source,
        &["update-index", "--add", "--cacheinfo", &inside],
    );
    sh(&w.source, &["commit", "-q", "-m", "odd"]);
    sh(&w.source, &["switch", "-q", "-c", "x\u{202e}y"]);
    let id = w.start("web").await;
    let ended = w.ended(&id).await;
    assert_eq!((ended.state, &ended.failure), (State::Done, &None));
    let found = ended.found.unwrap();
    assert_eq!(found.submodules, ["a\u{fffd}[31m\u{fffd}b\u{fffd}c"]);
    assert_eq!(found.branch.as_deref(), Some("x\u{fffd}y"));
}

#[tokio::test]
async fn a_stop_before_the_first_step_is_heard() {
    let w = world();
    let id = w.start("web").await;
    // Said before the clone had its first turn.
    let stop = w.clones.entries()[&id].stop.clone().unwrap();
    stop.send(Some(Stop::Asked)).unwrap();
    assert_eq!(w.ended(&id).await.state, State::Stopped);
    assert_eq!(w.in_projects(), Vec::<String>::new());
}
