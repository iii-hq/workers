//! Against real processes, with a stand-in for the calls this worker makes.

use std::collections::BTreeMap;

use super::*;

const WORKER: &str = "worker-1";
const OUTPUT: &str = "test::output";

const QUICK: Timing = Timing {
    stop_grace: Duration::from_millis(400),
    owner_grace: Duration::from_millis(300),
    retries: &[Duration::from_millis(10), Duration::from_millis(10)],
};

/// Keeps what the output function was called with, and answers as told.
#[derive(Default)]
struct Heard {
    calls: Mutex<Vec<Value>>,
    changed: Notify,
    /// Calls that fail from now on.
    failing: AtomicUsize,
    /// While it is held for writing, the receiver does not answer.
    slow: tokio::sync::RwLock<()>,
    connected: Mutex<Vec<String>>,
}

#[async_trait]
impl CallFwd for Heard {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        if function_id == "engine::workers::list" {
            let ids = locked(&self.connected).clone();
            let workers: Vec<_> = ids.iter().map(|id| json!({ "id": id })).collect();
            return Ok(json!({ "workers": workers }));
        }
        assert_eq!(function_id, OUTPUT);
        let _answering = self.slow.read().await;
        let less = |left: usize| left.checked_sub(1);
        let (set, fetch) = (Ordering::SeqCst, Ordering::SeqCst);
        if self.failing.fetch_update(set, fetch, less).is_ok() {
            return Err(Error::Handler("not now".into()));
        }
        locked(&self.calls).push(payload);
        self.changed.notify_waiters();
        Ok(Value::Null)
    }
}

impl Heard {
    async fn until<T>(&self, what: &str, found: impl Fn(&[Value]) -> Option<T>) -> T {
        let wait = async {
            loop {
                let changed = self.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if let Some(found) = found(&locked(&self.calls)) {
                    return found;
                }
                changed.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap_or_else(|_| panic!("never heard {what}: {:?}", locked(&self.calls)))
    }

    /// The last word, after which nothing may come.
    async fn end(&self) -> Value {
        let is_end = |call: &&Value| call.get("stream").is_none();
        self.until("the end", |calls| calls.iter().find(is_end).cloned())
            .await
    }

    fn text(&self, stream: &str) -> String {
        let bytes: Vec<u8> = locked(&self.calls)
            .iter()
            .filter(|call| call["stream"] == stream)
            .flat_map(|call| BASE64.decode(call["data"].as_str().unwrap()).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    fn assert_in_order(&self) {
        let calls = locked(&self.calls);
        for (at, call) in calls.iter().enumerate() {
            assert_eq!(call["sequence"], at, "{call}");
            let last = at + 1 == calls.len();
            assert_eq!(call.get("stream").is_none(), last, "{call}");
        }
    }
}

struct Bench {
    programs: ProgramManager,
    heard: Arc<Heard>,
    cfg: ShellConfig,
}

fn config() -> ShellConfig {
    let mut cfg = ShellConfig {
        env: crate::config::EnvConfig::inherit_all(),
        denylist_patterns: vec!["forbidden-word".into()],
        ..Default::default()
    };
    cfg.fs.allow_unjailed = true;
    cfg.compile_denylist().unwrap();
    cfg
}

fn bench() -> Bench {
    let heard = Arc::new(Heard::default());
    locked(&heard.connected).push(WORKER.into());
    let programs = ProgramManager::with(heard.clone(), QUICK);
    Bench {
        programs,
        heard,
        cfg: config(),
    }
}

fn request(program: &str, args: &[&str]) -> OpenRequest {
    OpenRequest {
        program: program.into(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        cwd: None,
        env: None,
        output_function_id: OUTPUT.into(),
        caller_worker_id: Some(WORKER.into()),
    }
}

fn code(error: Error) -> String {
    error.code().unwrap_or("none").to_string()
}

impl Bench {
    async fn open(&self, program: &str, args: &[&str]) -> OpenResponse {
        let opened = self.programs.open(&self.cfg, request(program, args)).await;
        opened.unwrap_or_else(|error| panic!("{program}: {error}"))
    }

    async fn sh(&self, script: &str) -> OpenResponse {
        self.open("sh", &["-c", script]).await
    }

    async fn refused(&self, request: OpenRequest) -> Error {
        match self.programs.open(&self.cfg, request).await {
            Ok(_) => panic!("it was opened"),
            Err(error) => error,
        }
    }

    async fn write(
        &self,
        opened: &OpenResponse,
        data: &[u8],
        end: bool,
    ) -> Result<usize, &'static str> {
        let request = WriteRequest {
            program_id: opened.program_id.clone(),
            access_key: opened.access_key.clone(),
            data: BASE64.encode(data),
            end: end.then_some(true),
            caller_worker_id: Some(WORKER.into()),
        };
        let wrote = self.programs.write(request).await;
        wrote.map(|wrote| wrote.written).map_err(|error| error.code)
    }

    fn status_for(&self, opened: &OpenResponse, worker: &str) -> Result<StatusResponse, ExecError> {
        self.programs.status(StatusRequest {
            program_id: opened.program_id.clone(),
            access_key: opened.access_key.clone(),
            caller_worker_id: Some(worker.into()),
        })
    }

    /// The program's state once its last word was handed over or given up.
    async fn told(&self, opened: &OpenResponse) -> State {
        let program = locked(&self.programs.programs).by_id[&opened.program_id].clone();
        let mut state = program.shared.state.subscribe();
        let told = state.wait_for(|state| state.told.is_some());
        let told = tokio::time::timeout(Duration::from_secs(20), told).await;
        told.expect("the last word").unwrap().clone()
    }

    async fn stop(&self, opened: &OpenResponse) -> bool {
        let request = StopRequest {
            program_id: opened.program_id.clone(),
            access_key: opened.access_key.clone(),
            caller_worker_id: Some(WORKER.into()),
        };
        self.programs.stop(request).await.unwrap().stopped
    }
}

fn alive(pid: i32) -> bool {
    // A zombie is over: nobody may be there to reap a grandchild.
    let stat = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&stat.stdout).trim().to_string();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[tokio::test]
async fn cat_gives_back_what_it_gets_until_its_input_is_closed() {
    let bench = bench();
    let cat = bench.open("cat", &[]).await;
    assert!(cat.pid.is_some());
    assert_eq!(bench.write(&cat, b"one\n", false).await, Ok(4));
    bench
        .heard
        .until("one", |calls| (!calls.is_empty()).then_some(()))
        .await;
    assert!(bench.status_for(&cat, WORKER).unwrap().running);
    assert_eq!(bench.write(&cat, b"two\n", true).await, Ok(4));
    // Nothing to write is no error, also after the end.
    assert_ne!(
        bench.write(&cat, b"", true).await,
        Err("PROGRAM_INPUT_CLOSED")
    );

    let end = bench.heard.end().await;
    assert_eq!(end["program_id"], cat.program_id.as_str());
    assert_eq!(end["exit_code"], 0);
    assert_eq!(end.get("signal"), Some(&Value::Null));
    assert_eq!(bench.heard.text("stdout"), "one\ntwo\n");
    bench.heard.assert_in_order();

    let status = bench.status_for(&cat, WORKER).unwrap();
    assert_eq!((status.running, status.exit_code), (false, Some(0)));
    assert!(!bench.stop(&cat).await);
}

#[tokio::test]
async fn both_streams_and_the_exit_code_arrive() {
    let bench = bench();
    bench.sh("echo out; echo err >&2; exit 7").await;
    let end = bench.heard.end().await;
    assert_eq!(end["exit_code"], 7);
    assert_eq!(bench.heard.text("stdout"), "out\n");
    assert_eq!(bench.heard.text("stderr"), "err\n");
    bench.heard.assert_in_order();
}

/// The receiver does not answer: the program stops writing once the pipe and
/// the few pieces under way are full, and nothing is lost when it goes on.
#[tokio::test]
async fn a_slow_receiver_holds_the_program_back() {
    let bench = bench();
    let folder = tempfile::tempdir().unwrap();
    let progress = folder.path().join("progress");
    let script = "i=0; while [ $i -lt 64 ]; do head -c 65536 /dev/zero | tr '\\0' x; \
                  i=$((i+1)); echo $i > \"$0\"; done";
    let held = bench.heard.slow.write().await;
    bench
        .open("sh", &["-c", script, progress.to_str().unwrap()])
        .await;
    let reached = || {
        let text = std::fs::read_to_string(&progress).unwrap_or_default();
        text.trim().parse::<u32>().unwrap_or(0)
    };
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let stood_at = reached();
    assert!(stood_at < 32, "{stood_at} blocks were written");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(reached(), stood_at);
    drop(held);

    bench.heard.end().await;
    assert_eq!(bench.heard.text("stdout").len(), 64 * 65536);
    bench.heard.assert_in_order();
    for call in locked(&bench.heard.calls).iter() {
        let data = call["data"].as_str().unwrap_or_default();
        assert!(BASE64.decode(data).unwrap().len() <= output::MAX_PIECE_BYTES);
    }
}

/// Each is longer than a pipe holds, so they would mix without their order.
#[tokio::test]
async fn writes_keep_their_order() {
    let bench = bench();
    let cat = bench.open("cat", &[]).await;
    let parts: Vec<Vec<u8>> = (b'a'..=b'f').map(|letter| vec![letter; 200_000]).collect();
    let writes = parts.iter().map(|part| bench.write(&cat, part, false));
    for wrote in futures_util::future::join_all(writes).await {
        assert_eq!(wrote, Ok(200_000));
    }
    bench.write(&cat, b"", true).await.unwrap();
    bench.heard.end().await;
    assert!(bench.heard.text("stdout").as_bytes() == parts.concat());
}

#[tokio::test]
async fn input_is_refused_after_the_end_and_when_too_much_waits() {
    let bench = bench();
    let sleeper = bench.open("sleep", &["30"]).await;
    let much = vec![0; MAX_WAITING_INPUT_BYTES + 1];
    assert_eq!(
        bench.write(&sleeper, &much, false).await,
        Err("PROGRAM_BUSY")
    );
    assert_eq!(bench.write(&sleeper, b"", true).await, Ok(0));
    assert_eq!(bench.write(&sleeper, b"", false).await, Ok(0));
    assert_eq!(bench.write(&sleeper, b"", true).await, Ok(0));
    assert_eq!(
        bench.write(&sleeper, b"more", false).await,
        Err("PROGRAM_INPUT_CLOSED")
    );
    assert!(bench.stop(&sleeper).await);
}

/// A write to a program that does not read waits, and a stop still works.
#[tokio::test]
async fn stop_ends_a_program_and_a_write_that_waits() {
    let bench = bench();
    let sleeper = bench.open("sleep", &["30"]).await;
    let much = vec![0; 1024 * 1024];
    let (wrote, stopped) = tokio::join!(bench.write(&sleeper, &much, false), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        bench.stop(&sleeper).await
    });
    assert_eq!(wrote, Err("PROGRAM_INPUT_CLOSED"));
    assert!(stopped);
    let end = bench.heard.end().await;
    assert_eq!(end["signal"], "SIGTERM");
    assert_eq!(end["exit_code"], Value::Null);
    let status = bench.status_for(&sleeper, WORKER).unwrap();
    assert_eq!(status.signal.as_deref(), Some("SIGTERM"));
}

async fn pid_said(bench: &Bench) -> i32 {
    let said = |calls: &[Value]| (!calls.is_empty()).then_some(());
    bench.heard.until("a pid", said).await;
    bench.heard.text("stdout").trim().parse().unwrap()
}

#[tokio::test]
async fn stop_kills_what_ignores_term_and_what_the_program_started() {
    let bench = bench();
    let stubborn = bench
        .sh("trap '' TERM; sleep 30 & echo $!; while :; do sleep 1; done")
        .await;
    let started = pid_said(&bench).await;
    assert!(alive(started));
    assert!(bench.stop(&stubborn).await);
    assert!(!alive(started));
    assert_eq!(bench.heard.end().await["signal"], "SIGKILL");
}

/// What a program leaves running does not hold its last word, and a stop
/// that comes later still ends it.
#[tokio::test]
async fn a_process_left_behind_does_not_hold_the_end_and_can_be_stopped() {
    let bench = bench();
    let parent = bench.sh("sleep 30 & echo $!").await;
    assert_eq!(bench.heard.end().await["exit_code"], 0);
    let left: i32 = bench.heard.text("stdout").trim().parse().unwrap();
    assert!(alive(left));
    assert!(bench.stop(&parent).await);
    assert!(!alive(left));
    assert!(!bench.stop(&parent).await);
}

#[tokio::test]
async fn a_failed_call_is_repeated_with_its_sequence() {
    let bench = bench();
    bench.heard.failing.store(2, Ordering::SeqCst);
    bench.sh("echo hello").await;
    bench.heard.end().await;
    assert_eq!(bench.heard.text("stdout"), "hello\n");
    bench.heard.assert_in_order();
}

/// A piece that was given up leaves a gap, and the last word still comes.
#[tokio::test]
async fn the_last_word_comes_after_a_piece_was_given_up() {
    let bench = bench();
    bench.heard.failing.store(3, Ordering::SeqCst);
    let program = bench.sh("echo lost").await;
    let end = bench.heard.end().await;
    assert_eq!(end["sequence"], 1);
    assert_eq!(locked(&bench.heard.calls).len(), 1);

    // It is over for who still writes to it, and `status` knows how.
    bench.told(&program).await;
    assert_eq!(
        bench.write(&program, b"", false).await,
        Err("PROGRAM_NOT_FOUND")
    );
    assert!(!bench.status_for(&program, WORKER).unwrap().running);
}

#[tokio::test]
async fn a_program_ends_when_its_worker_is_gone_and_not_when_it_came_back() {
    let bench = bench();
    tokio::spawn(bench.programs.clone().watch_owners());
    let kept = bench.open("sleep", &["30"]).await;
    let lost = bench.open("sleep", &["30"]).await;
    // The worker reconnects: it has a new id, and uses the key of one.
    *locked(&bench.heard.connected) = vec!["worker-2".into()];
    bench.programs.look.notify_one();
    assert!(bench.status_for(&kept, "worker-2").unwrap().running);

    assert!(bench.told(&lost).await.abandoned);
    assert!(bench.status_for(&kept, "worker-2").unwrap().running);
    assert_eq!(bench.programs.close_all().await, 1);
}

#[tokio::test]
async fn shutdown_ends_all_and_opens_nothing_more() {
    let bench = bench();
    bench.open("sleep", &["30"]).await;
    bench.open("cat", &[]).await;
    assert_eq!(bench.programs.close_all().await, 2);
    assert_eq!(locked(&bench.heard.calls).len(), 2);
    assert_eq!(bench.programs.permits.available_permits(), MAX_PROGRAMS);
    assert_eq!(code(bench.refused(request("cat", &[])).await), "S216");
}

#[tokio::test]
async fn a_program_needs_its_key() {
    let bench = bench();
    let mut cat = bench.open("cat", &[]).await;
    let key = std::mem::replace(&mut cat.access_key, "guess".into());
    assert_eq!(bench.write(&cat, b"x", false).await, Err("S210"));
    assert_eq!(bench.status_for(&cat, WORKER).unwrap_err().code, "S210");
    assert_eq!(bench.status_for(&cat, "").unwrap_err().code, "S210");
    cat.access_key = key;
    assert!(bench.stop(&cat).await);
    cat.program_id = "unknown".into();
    assert_eq!(
        bench.write(&cat, b"", false).await,
        Err("PROGRAM_NOT_FOUND")
    );
    assert!(!bench.stop(&cat).await);
}

#[tokio::test]
async fn open_keeps_the_rules_of_exec() {
    let mut bench = bench();
    let jail = tempfile::tempdir().unwrap();
    bench.cfg.fs.host_roots = vec![jail.path().to_path_buf()];

    let denied = bench
        .refused(request("echo", &["forbidden-word"]))
        .await
        .to_string();
    assert!(denied.contains("denylist"), "{denied}");

    let mut outside = request("pwd", &[]);
    outside.cwd = Some("/".into());
    assert_eq!(code(bench.refused(outside).await), "S215");

    for key in ["PATH", "LD_PRELOAD", "HOME", "A=B"] {
        let mut env = request("env", &[]);
        env.env = Some(BTreeMap::from([(key.to_string(), "x".to_string())]));
        assert_eq!(code(bench.refused(env).await), "S210", "{key}");
    }
    for output in ["", "engine::workers::register", "shell::exec"] {
        let mut elsewhere = request("cat", &[]);
        elsewhere.output_function_id = output.into();
        assert_eq!(code(bench.refused(elsewhere).await), "S210", "{output}");
    }
    let mut nobody = request("cat", &[]);
    nobody.caller_worker_id = None;
    assert_eq!(code(bench.refused(nobody).await), "S210");
    assert_eq!(code(bench.refused(request("", &[])).await), "S210");
    let missing = request("no-such-program-here", &[]);
    assert_eq!(code(bench.refused(missing).await), "S216");
    // None of them kept a place.
    assert_eq!(bench.programs.permits.available_permits(), MAX_PROGRAMS);

    let mut inside = request("sh", &["-c", "pwd; echo $III_URL"]);
    inside.cwd = Some(jail.path().display().to_string());
    inside.env = Some(BTreeMap::from([("III_URL".into(), "ws://here".into())]));
    bench.programs.open(&bench.cfg, inside).await.ok().unwrap();
    bench.heard.end().await;
    let real = std::fs::canonicalize(jail.path()).unwrap();
    let expected = format!("{}\nws://here\n", real.display());
    assert_eq!(bench.heard.text("stdout"), expected);
}

#[tokio::test]
async fn only_so_many_programs_are_open_and_ended_ones_are_forgotten() {
    let mut bench = bench();
    bench.programs.permits = Arc::new(Semaphore::new(1));
    let cat = bench.open("cat", &[]).await;
    assert_eq!(
        code(bench.refused(request("cat", &[])).await),
        "PROGRAM_LIMIT"
    );
    bench.stop(&cat).await;
    bench.programs.close_all().await;
    let mut programs = locked(&bench.programs.programs);
    prune(&mut programs, Duration::from_secs(60));
    assert_eq!(programs.by_id.len(), 1);
    prune(&mut programs, Duration::ZERO);
    assert!(programs.by_id.is_empty());
}

fn run_request(script: &str) -> RunRequest {
    RunRequest {
        program: "sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: None,
        stdin: None,
        timeout_ms: None,
    }
}

#[tokio::test]
async fn run_answers_like_exec() {
    let cfg = Arc::new(config());
    let mut with_secret = run_request("cat; echo $TOKEN; echo err >&2; exit 3");
    with_secret.stdin = Some("in\n".into());
    with_secret.env = Some(BTreeMap::from([("TOKEN".into(), "t".into())]));
    let out = run(cfg.clone(), with_secret).await.unwrap();
    assert_eq!(
        (out.stdout.as_str(), out.stderr.as_str()),
        ("in\nt\n", "err\n")
    );
    assert_eq!((out.exit_code, out.timed_out), (Some(3), false));

    let mut long = run_request("echo start; sleep 30");
    long.timeout_ms = Some(200);
    let out = run(cfg.clone(), long).await.unwrap();
    assert!(out.timed_out && out.stderr.contains("200ms"), "{out:?}");
    assert_eq!(out.stdout, "start\n");

    let denied = run(cfg, run_request("forbidden-word")).await.unwrap_err();
    assert!(denied.to_string().contains("denylist"));
}
