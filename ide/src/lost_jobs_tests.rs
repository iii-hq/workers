use super::*;
use async_trait::async_trait;
use iii_sdk::errors::Error;
use serde_json::Value;

fn job(id: &str, argv: &[&str], status: JobStatus) -> JobRecord {
    JobRecord {
        id: id.into(),
        argv: argv.iter().map(|arg| arg.to_string()).collect(),
        started_at_ms: jobs::now_ms(),
        finished_at_ms: None,
        status,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        stopped_by: None,
    }
}

/// `job` as the end of the worker leaves it.
fn ended_with_it(job: JobRecord) -> JobRecord {
    JobRecord {
        status: JobStatus::Killed,
        stopped_by: Some(StoppedBy::Restart),
        ..job
    }
}

/// The answers of `session::append`, in order, then success; and what it was asked.
#[derive(Default)]
struct Sessions {
    answers: Mutex<Vec<Error>>,
    asked: Mutex<Vec<Value>>,
}

#[async_trait]
impl CallFwd for Sessions {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        assert_eq!(function_id, "session::append");
        self.asked.lock().unwrap().push(payload);
        match self.answers.lock().unwrap().pop() {
            Some(error) => Err(error),
            None => Ok(Value::Null),
        }
    }
}

fn message(asked: &Value) -> &str {
    asked["custom"]["data"]["message"].as_str().unwrap()
}

fn files(dir: &Path) -> usize {
    let files = fs::read_dir(dir).unwrap();
    files
        .filter(|f| f.as_ref().unwrap().file_name() != "lock")
        .count()
}

// Prevents: a command that vanishes from its chat without a word when the worker
// restarts, one that had ended told as lost, and a password in a file.
#[cfg(unix)]
#[tokio::test]
async fn what_ran_when_the_worker_went_is_told_in_its_chat() {
    let dir = tempfile::tempdir().unwrap();
    let (store, lost) = Store::open(dir.path()).await.unwrap();
    assert!(lost.is_empty());
    let done = job("done", &["true"], JobStatus::Finished);
    let sleep = job(
        "sleep",
        &["/bin/sleep", "--token=secret"],
        JobStatus::Killed,
    );
    let build = job("build", &["npm", "run", "build"], JobStatus::Running);
    let other = job("other", &["make"], JobStatus::Running);
    // Our own group is there for sure.
    let mine = unsafe { libc::getpgrp() } as u32;
    store.started(&done, "a", None, false);
    store.started(&sleep, "a", None, false);
    store.started(&build, "a", Some(mine), false);
    store.started(&other, "b", None, false);
    // The worker crashed, and its guard ended this one.
    let guarded = job("guarded", &["cargo"], JobStatus::Running);
    store.started(&guarded, "c", None, true);
    store.ended(&done);
    store.ended(&ended_with_it(sleep));
    for file in fs::read_dir(dir.path()).unwrap() {
        let text = fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!text.contains("secret"), "{text}");
    }
    drop(store);

    let (_store, lost) = Store::open(dir.path()).await.unwrap();
    let sessions = Arc::new(Sessions::default());
    tell(sessions.clone(), lost).await;

    let asked = sessions.asked.lock().unwrap();
    let said: Vec<_> = asked
        .iter()
        .map(|asked| (asked["session_id"].as_str().unwrap(), message(asked)))
        .collect();
    assert_eq!(
        said,
        [
            (
                "a",
                "The shell worker restarted, and sleep ended with it. The shell worker \
                 restarted and lost track of npm, which may still be running."
            ),
            (
                "b",
                "The shell worker restarted while make ran. How it ended is not known."
            ),
            ("c", "The shell worker restarted, and cargo ended with it."),
        ]
    );
    assert_eq!(files(dir.path()), 0);
}

// Prevents: two lines for one restart, or none because the session worker came later.
#[tokio::test]
async fn it_is_said_once_however_often_it_is_tried() {
    let missing = || Error::Remote {
        code: "session/not_found".into(),
        message: "session/not_found: session a does not exist".into(),
        stacktrace: None,
    };
    for (answers, tries) in [
        (vec![Error::NotConnected, Error::NotConnected], 3),
        (vec![missing()], 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = Store::open(dir.path()).await.unwrap();
        store.started(&job("j", &["make"], JobStatus::Running), "a", None, false);
        drop(store);
        let (_store, lost) = Store::open(dir.path()).await.unwrap();
        let sessions = Arc::new(Sessions::default());
        *sessions.answers.lock().unwrap() = answers;

        tell(sessions.clone(), lost).await;

        let asked = sessions.asked.lock().unwrap();
        assert_eq!(asked.len(), tries);
        assert!(asked.iter().all(|a| a["entry_id"] == asked[0]["entry_id"]));
        assert_eq!(files(dir.path()), 0);
    }
}

// Prevents: a second line for one of two jobs that were told together, when the worker ends
// after it has forgotten the first of them.
#[tokio::test]
async fn what_was_told_together_stays_one_line_over_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path()).await.unwrap();
    for id in ["one", "two"] {
        store.started(&job(id, &["make"], JobStatus::Running), "a", None, false);
    }
    drop(store);
    let (store, mut lost) = Store::open(dir.path()).await.unwrap();
    let said = name_line(&mut lost).unwrap();
    // It was sent, and the worker ended here.
    remove(&lost[0].path);
    store.started(
        &job("three", &["npm"], JobStatus::Running),
        "a",
        None,
        false,
    );
    drop(store);
    // Cut off as it was written: the job's own file is still whole.
    fs::write(lost[1].path.with_extension(HALF), "{").unwrap();

    let (_store, lost) = Store::open(dir.path()).await.unwrap();
    let sessions = Arc::new(Sessions::default());
    tell(sessions.clone(), lost).await;

    let asked = sessions.asked.lock().unwrap();
    let ids: Vec<&str> = asked
        .iter()
        .map(|a| a["entry_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids.iter().filter(|id| **id == said).count(), 1);
    let fresh = asked.iter().find(|a| a["entry_id"] != *said).unwrap();
    assert!(message(fresh).contains("npm") && !message(fresh).contains("make"));
    assert_eq!(files(dir.path()), 0);
}

// Prevents: an agent that waits for the job never hearing of it, and `shell::status`
// saying that there is no such job.
#[tokio::test]
async fn a_lost_job_is_there_again_as_one_that_ended() {
    let _gauge = jobs::GAUGE_TEST_GUARD.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path()).await.unwrap();
    let (killed, gone) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let make = |id: uuid::Uuid| job(&id.to_string(), &["make"], JobStatus::Running);
    store.started(&make(killed), "a", None, false);
    store.started(&make(gone), "a", None, false);
    store.ended(&ended_with_it(make(killed)));
    drop(store);
    let (_store, lost) = Store::open(dir.path()).await.unwrap();

    restore(&lost).await;

    for (id, status) in [(killed, JobStatus::Killed), (gone, JobStatus::Failed)] {
        let handle = jobs::get(&id.to_string()).await.expect("the job is there");
        let handle = handle.lock().await;
        assert!(handle.finalized);
        assert_eq!(handle.record.status, status);
        assert_eq!(handle.record.stopped_by, Some(StoppedBy::Restart));
        assert!(handle.record.finished_at_ms.is_some());
        assert!(handle.record.stderr.contains("restarted"));
    }

    // Whoever starts it again can call it the same.
    let again = crate::functions::exec_bg::spawn_host_job(
        None,
        Some(gone.to_string()),
        Arc::new(crate::config::ShellConfig::default()),
        vec!["true".into()],
        Default::default(),
    );
    again.await.expect("its id is free");
}

// Prevents: the end of the worker forgetting what it ended, or telling an agent only that
// its command was killed.
#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_worker_keeps_what_it_ended() {
    let _gauge = jobs::GAUGE_TEST_GUARD.lock().await;
    let _sweep = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
    let dir = tempfile::tempdir().unwrap();
    assert!(open(dir.path()).await.is_empty());
    let started = crate::functions::exec_bg::spawn_host_job(
        Some(crate::background::Owner {
            session_id: "a".into(),
            vouched: true,
            ..Default::default()
        }),
        None,
        Arc::new(crate::config::ShellConfig::default()),
        vec!["sleep".into(), "30".into()],
        Default::default(),
    );
    let id = started.await.unwrap().job_id;

    jobs::kill_running_host_jobs().await;

    let handle = jobs::get(&id).await.unwrap();
    let record = handle.lock().await.record.clone();
    assert_eq!(record.status, JobStatus::Killed);
    assert_eq!(record.stopped_by, Some(StoppedBy::Restart));
    let left = STORE.get().unwrap().dir.clone();
    let left = fs::read_dir(left).unwrap().flatten();
    let entry = left
        .filter_map(|file| serde_json::from_slice::<Entry>(&fs::read(file.path()).ok()?).ok())
        .find(|entry| entry.job_id == id)
        .expect("kept for the next start");
    assert!(entry.ended);
}

// Prevents: a second worker with the same folder telling the first one's jobs as lost.
#[tokio::test(start_paused = true)]
async fn a_folder_in_use_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let _first = Store::open(dir.path()).await.unwrap();
    assert!(Store::open(dir.path()).await.is_err());
}

#[test]
fn several_are_named_in_one_sentence() {
    let lost = |program: &str, fate| Lost {
        path: PathBuf::from("f.json"),
        entry: Entry {
            job_id: "j".into(),
            session_id: "a".into(),
            program: program.into(),
            started_at_ms: 1,
            group: None,
            guarded: false,
            ended: false,
            line: None,
        },
        fate,
    };
    let all = ["make", "npm", "sleep"].map(|program| lost(program, Fate::Ended));
    assert_eq!(
        words(&all),
        "The shell worker restarted, and make, npm and sleep ended with it."
    );
    let all = ["make", "npm"].map(|program| lost(program, Fate::Unknown));
    assert_eq!(
        words(&all),
        "The shell worker restarted while make and npm ran. How they ended is not known."
    );
}
