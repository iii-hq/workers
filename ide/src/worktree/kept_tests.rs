//! What git deletes, or leaves without its folder, and does not mention.

use std::fs;
use std::time::Duration;

use super::super::testing::*;
use super::*;
use crate::exec::policy::ExecOverrides;
use crate::functions::exec_bg::spawn_host_job;
use crate::jobs;

#[tokio::test]
async fn ignored_files_that_are_only_here_keep_it() {
    let r = repos();
    ignore(&r, ".env\ndata/\ntarget/\n");
    let folder = made(&r, "a").await;
    let env = folder.join(".env");
    write(&env, "KEY=1");
    stays(
        &folder,
        "it has ignored files that are nowhere else, such as .env",
    )
    .await;
    // The main checkout has another one, of the same length.
    write(&r.repo.join(".env"), "KEY=2");
    stays(&folder, "such as .env").await;
    write(&r.repo.join(".env"), "KEY=1");
    // A local database, beside a file that is a copy.
    write(&r.repo.join("data/a.json"), "{}");
    write(&folder.join("data/a.json"), "{}");
    write(&folder.join("data/deep/local.db"), "rows");
    let database = Path::new("data").join("deep").join("local.db");
    stays(&folder, &format!("such as {}", database.display())).await;
    fs::remove_dir_all(folder.join("data")).unwrap();
    // A folder that only has the name, or a tag that is none.
    write(&folder.join("target/notes.txt"), "mine");
    stays(&folder, "such as target").await;
    write(&folder.join("target/CACHEDIR.TAG"), "Signature: none");
    stays(&folder, "such as target").await;
    write(&folder.join("target/CACHEDIR.TAG"), CACHE_TAG);
    goes(&folder).await;
}

#[tokio::test]
async fn a_copy_that_is_too_large_or_no_copy_keeps_it() {
    let r = repos();
    ignore(&r, "dump\n.env\n");
    let folder = made(&r, "a").await;
    let dump = "x".repeat(5 << 20);
    write(&r.repo.join("dump"), &dump);
    write(&folder.join("dump"), &dump);
    stays(&folder, "such as dump").await;
    fs::remove_file(folder.join("dump")).unwrap();
    // The main checkout only points to the one in the worktree.
    #[cfg(unix)]
    {
        write(&folder.join(".env"), "KEY=1");
        std::os::unix::fs::symlink(folder.join(".env"), r.repo.join(".env")).unwrap();
        stays(&folder, "such as .env").await;
        fs::remove_file(folder.join(".env")).unwrap();
    }
    goes(&folder).await;
}

#[tokio::test]
async fn a_stash_made_on_its_branch_keeps_it() {
    let r = repos();
    let (a, ab) = (made(&r, "a").await, made(&r, "ab").await);
    let edit = |folder: &Path| fs::write(folder.join("base.txt"), "edited").unwrap();
    edit(&a);
    sh(&a, &["stash", "push", "-q"]);
    stays(&a, "it has a stash made on it, \"WIP on a: ").await;
    // The same with a message, and not the newest one any more.
    sh(&a, &["stash", "drop", "-q"]);
    edit(&a);
    sh(&a, &["stash", "push", "-q", "-m", "half done"]);
    edit(&r.repo);
    sh(&r.repo, &["stash", "push", "-q"]);
    stays(&a, "\"On a: half done\"").await;
    // Another branch, whose name only starts the same.
    goes(&ab).await;
    sh(&r.repo, &["stash", "drop", "-q", "stash@{1}"]);
    goes(&a).await;
}

#[tokio::test]
async fn a_stash_on_a_commit_no_branch_has_keeps_a_detached_one() {
    let r = repos();
    let folder = made(&r, "a").await;
    sh(&folder, &["switch", "-q", "--detach"]);
    let edit = || fs::write(folder.join("base.txt"), "edited").unwrap();
    // On a commit `main` has, it can be found again from there.
    edit();
    sh(&folder, &["stash", "push", "-q"]);
    let dry = remove(take(&folder, true), cfg(), None).await.unwrap();
    assert_eq!(dry.branch, None);
    let lone = commit(&folder, "lone.txt", "lone");
    edit();
    sh(&folder, &["stash", "push", "-q"]);
    sh(&folder, &["switch", "-q", "--detach", "origin/main"]);
    // The commit itself, which only the log knows now, is named first.
    stays(&folder, "has a stash made on it, \"WIP on (no branch): ").await;
    sh(&folder, &["stash", "drop", "-q"]);
    // The commit itself is a reason too, until a branch has it.
    sh(&r.repo, &["branch", "rescued", &lone]);
    goes(&folder).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_background_job_keeps_it_until_it_ends() {
    // Other tests stop every job there is.
    let _gauge = jobs::GAUGE_TEST_GUARD.lock().await;
    let _sweep = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
    let r = repos();
    let folder = made(&r, "a").await;
    let cfg = ShellConfig {
        max_concurrent_jobs: usize::MAX,
        ..ShellConfig::default()
    };
    let place = ExecOverrides {
        cwd: Some(folder.clone()),
        ..ExecOverrides::default()
    };
    let sleep = vec!["sleep".to_string(), "60".to_string()];
    let job = spawn_host_job(None, None, Arc::new(cfg), sleep, place);
    let job = job.await.unwrap().job_id;
    stays(&folder, "it has a background job running in it").await;
    jobs::kill_signal_for(&job).unwrap().notify_one();
    let ended = async {
        while jobs::live_folders().await.contains(&folder) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let limit = Duration::from_secs(30);
    tokio::time::timeout(limit, ended).await.unwrap();
    goes(&folder).await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_open_terminal_keeps_it_and_one_that_ended_does_not() {
    use crate::code::config::CoderConfig;
    use crate::code::path::PathResolver;
    use crate::pty::{CloseRequest, OpenRequest};
    let r = repos();
    let folder = made(&r, "a").await;
    let config = CoderConfig {
        base_paths: vec![r.repo.parent().unwrap().to_path_buf()],
        ..CoderConfig::default()
    };
    let resolver = Arc::new(PathResolver::new(&config).unwrap());
    let terminals = PtyManager::new(
        iii_sdk::IIIClient::new("ws://127.0.0.1:1"),
        Arc::new(tokio::sync::RwLock::new(resolver)),
    );
    let open = |program: &str, args: &[&str]| OpenRequest {
        request_id: None,
        cwd: folder.to_string_lossy().into_owned(),
        cols: 80,
        rows: 24,
        output_function_id: format!(
            "iii::shell-ui::pty-output::console-{}",
            uuid::Uuid::new_v4()
        ),
        program: Some(program.into()),
        args: Some(args.iter().map(|arg| arg.to_string()).collect()),
        env: None,
        caller_worker_id: Some("test".into()),
    };
    let ask = || remove(take(&folder, false), cfg(), Some(terminals.clone()));

    // Its program ends at once. It is still listed, for its last output.
    terminals.open(open("true", &[])).await.unwrap();
    let ended = async {
        while !terminals.live_folders().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let limit = Duration::from_secs(30);
    tokio::time::timeout(limit, ended).await.unwrap();
    assert_eq!(terminals.sessions().await.sessions.len(), 1);

    let opened = terminals.open(open("sleep", &["60"])).await.unwrap();
    let err = ask().await.unwrap_err();
    assert_eq!(err.code, "S224", "{}", err.message);
    let why = "it has a terminal open in it";
    assert!(err.message.contains(why), "{}", err.message);
    let close = CloseRequest {
        session_id: opened.session_id,
        access_key: opened.access_key,
        caller_worker_id: Some("test".into()),
    };
    assert!(terminals.close(close).await.unwrap().closed);
    ask().await.unwrap();
    assert!(!folder.exists());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[tokio::test]
async fn any_other_process_in_it_keeps_it() {
    let r = repos();
    let folder = made(&r, "a").await;
    fs::create_dir(folder.join("web")).unwrap();
    let mut server = std::process::Command::new("sleep")
        .arg("60")
        .current_dir(folder.join("web"))
        .spawn()
        .unwrap();
    let why = format!("it has a process running in it, sleep ({})", server.id());
    stays(&folder, &why).await;
    server.kill().unwrap();
    server.wait().unwrap();
    goes(&folder).await;
}
