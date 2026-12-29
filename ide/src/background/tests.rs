use super::*;
use crate::config::ShellConfig;
use crate::exec::policy::ExecOverrides;
use crate::functions::exec_bg::{spawn_host_job, spawn_sandbox_job};
use crate::functions::types::{KillRequest, StatusRequest};
use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD, STOPPED_BY_USER_NOTE};
use serde_json::{Value, json};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// What notices went out, by job

type Sent = HashMap<String, Vec<(Instant, Value)>>;

static SENT: OnceLock<StdMutex<Sent>> = OnceLock::new();

pub(super) fn record(notice: &Notice) {
    SENT.get_or_init(StdMutex::default)
        .lock()
        .unwrap()
        .entry(notice.job.id.clone())
        .or_default()
        .push((Instant::now(), serde_json::to_value(notice).unwrap()));
}

fn sent(id: &str) -> Vec<(Instant, Value)> {
    SENT.get_or_init(StdMutex::default)
        .lock()
        .unwrap()
        .get(id)
        .cloned()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// The output

fn output(text: &str) -> Output {
    let mut o = Output::default();
    o.push(text.as_bytes());
    o
}

#[test]
fn a_read_goes_on_from_the_offset_the_last_one_gave() {
    let mut o = output("one\ntwo\n");
    let first = o.read(Some(0), Some(4));
    assert_eq!(
        (first.from, first.next, first.text.as_str(), first.more),
        (0, 4, "one\n", true)
    );
    let second = o.read(Some(first.next), None);
    assert_eq!(
        (second.next, second.text.as_str(), second.more),
        (8, "two\n", false)
    );
    // Nothing new: the same offset, no text.
    let none = o.read(Some(8), None);
    assert_eq!(
        (none.from, none.next, none.text.as_str(), none.more),
        (8, 8, "", false)
    );
    o.push(b"three\n");
    assert_eq!(o.read(Some(8), None).text, "three\n");
    // Past the end is the end.
    assert_eq!(o.read(Some(99), None).from, 14);
}

#[test]
fn without_an_offset_a_read_gives_the_newest_bytes() {
    let o = output("one\ntwo\n");
    let all = o.read(None, None);
    assert_eq!(
        (all.from, all.text.as_str(), all.truncated),
        (0, "one\ntwo\n", false)
    );
    let tail = o.read(None, Some(4));
    assert_eq!(
        (tail.from, tail.text.as_str(), tail.truncated),
        (4, "two\n", true)
    );
}

#[test]
fn only_the_newest_output_is_kept_and_offsets_go_on() {
    let mut o = Output::default();
    let line = "0123456789abcde\n";
    for _ in 0..(KEEP_BYTES / line.len()) + 10 {
        o.push(line.as_bytes());
    }
    assert_eq!(o.kept.len(), KEEP_BYTES);
    assert_eq!(o.start(), 160);
    let read = o.read(Some(0), None);
    assert_eq!((read.from, read.truncated), (160, true));
    // Read from where the kept output starts: nothing is missing.
    assert!(!o.read(Some(160), None).truncated);
}

#[test]
fn a_trim_and_a_read_never_cut_a_character() {
    let mut o = Output::default();
    // 3 bytes each, so the cap falls inside one.
    o.push("€".repeat(KEEP_BYTES / 3 + 5).as_bytes());
    assert_eq!(o.start() % 3, 0);
    let read = o.read(None, Some(10));
    assert_eq!(read.text, "€€€");
    let part = o.read(Some(o.start()), Some(10));
    assert_eq!((part.text.as_str(), part.next - part.from), ("€€€", 9));
    // An offset inside a character starts on the next one.
    let inside = o.read(Some(o.end - 5), None);
    assert_eq!((inside.text.as_str(), inside.from), ("€", o.end - 3));
}

#[test]
fn a_limit_shorter_than_a_character_still_moves_on() {
    let o = output("€a");
    let read = o.read(Some(0), Some(1));
    assert!(read.next > 0 && read.more, "{read:?}");
}

#[test]
fn limits_are_bounded() {
    let o = output(&"x".repeat(200_000));
    assert_eq!(o.read(Some(0), None).next, READ_DEFAULT);
    let mut big = Output::default();
    big.push("x".repeat(KEEP_BYTES).as_bytes());
    assert_eq!(big.read(Some(0), Some(u64::MAX)).next, READ_MAX);
    assert_eq!(big.read(Some(0), Some(0)).next, 1);
}

fn background(argv: &[&str]) -> Arc<Background> {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    let owner = Owner {
        session_id: "s1".into(),
        ..Owner::default()
    };
    Background::new(owner, "job-1", false, 1_000, &argv)
}

fn text_of(b: &Background) -> String {
    b.live().output.read(Some(0), None).text
}

#[test]
fn the_other_stream_never_lands_inside_a_character() {
    let b = background(&["x"]);
    let mut out = StreamWriter::new(Some(b.clone()));
    let mut err = StreamWriter::new(Some(b.clone()));
    let euro = "€".as_bytes();
    out.write(&euro[..2]);
    err.write(b"err ");
    out.write(&euro[2..]);
    assert_eq!(text_of(&b), "err €");
    // A stream that ends inside a character still says it wrote.
    err.write(&euro[..1]);
    drop(err);
    assert_eq!(text_of(&b), "err €\u{fffd}");
    drop(out);
    assert_eq!(b.live().output.end, 8);
}

#[test]
fn the_last_line_is_what_a_terminal_would_show() {
    for (text, last) in [
        ("", None),
        ("\n\n  \n", None),
        ("one\ntwo\n", Some("two")),
        ("one\ntwo\n\n", Some("two")),
        ("one\npartial", Some("partial")),
        ("10%\r50%\r100%", Some("100%")),
        ("done\r\n", Some("done")),
        (
            "\x1b[32m✓\x1b[0m built in \x1b[1m3s\x1b[0m\n",
            Some("✓ built in 3s"),
        ),
        ("\x1b]0;title\x07ready\n\x1b[2K", Some("ready")),
        ("a\tb\n", Some("a b")),
    ] {
        assert_eq!(output(text).last_line().as_deref(), last, "{text:?}");
    }
    let long = output(&"é".repeat(5_000)).last_line().unwrap();
    assert_eq!(long.chars().count(), LAST_LINE_CHARS);
}

// ---------------------------------------------------------------------------
// The labels

fn line_of(argv: &[&str]) -> String {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    command_line(&argv)
}

#[test]
fn the_command_reads_as_it_was_typed() {
    assert_eq!(line_of(&["npm", "run", "dev"]), "npm run dev");
    assert_eq!(line_of(&["echo", "two words"]), "echo 'two words'");
    assert_eq!(
        line_of(&["bash", "-lc", "npm run dev | tee log"]),
        "npm run dev | tee log"
    );
    assert_eq!(line_of(&["/bin/sh", "-c", "ls", "x"]), "ls");
    assert_eq!(line_of(&["bash", "-l", "-c", "ls"]), "ls");
    // Not a `-c` script: the whole line.
    assert_eq!(line_of(&["bash", "build.sh", "-c"]), "bash build.sh -c");
    assert_eq!(
        line_of(&["bash", "--rcfile", "x", "-c", "y"]),
        "bash --rcfile x -c y"
    );
    assert_eq!(line_of(&["sh", "-c"]), "sh -c");
    assert_eq!(line_of(&["env", "-c", "x"]), "env -c x");
}

#[test]
fn labels_are_cut_and_an_empty_one_is_left_out() {
    let owner = |description: &str| Owner {
        session_id: "s1".into(),
        function_call_id: Some(String::new()),
        description: Some(description.into()),
        vouched: true,
    };
    let make = |d: &str, argv: String| Background::new(owner(d), "job-1", true, 7, &[argv]);
    let b = make(" Dev\nserver ", "€".repeat(1_000));
    assert_eq!(b.owner.description.as_deref(), Some("Dev server"));
    assert_eq!(b.owner.function_call_id, None);
    assert!(b.command.len() <= LABEL_BYTES && b.command.ends_with('…'));
    assert_eq!(make(" \n", "x".into()).owner.description, None);
    let long = make(&"é".repeat(3_000), "x".into());
    assert!(long.owner.description.as_ref().unwrap().len() <= LABEL_BYTES);
    // A chosen job id comes back after its record is pruned; this one doesn't.
    assert_eq!(b.id, "job-1@7");
}

// ---------------------------------------------------------------------------
// Live jobs

fn cfg(bg_cap_ms: u64) -> Arc<ShellConfig> {
    let mut c = ShellConfig {
        env: crate::config::EnvConfig::inherit_all(),
        max_output_bytes: 4096,
        max_timeout_ms: 60_000,
        max_bg_timeout_ms: bg_cap_ms,
        max_concurrent_jobs: 64,
        ..Default::default()
    };
    c.compile_denylist().unwrap();
    Arc::new(c)
}

struct Started {
    session: String,
    id: String,
    job_id: String,
}

impl Started {
    async fn item(&self) -> Value {
        let answer = list(ListRequest {
            session_ids: vec![self.session.clone()],
        })
        .await;
        let jobs = serde_json::to_value(answer).unwrap()["jobs"].clone();
        let mut jobs = jobs.as_array().unwrap().clone();
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs.remove(0)
    }

    async fn until(&self, what: &str, test: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let item = self.item().await;
            if test(&item) {
                return item;
            }
            assert!(Instant::now() < deadline, "never {what}: {item}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn ended(&self) -> Value {
        self.until("ended", |i| i["ended_at_ms"].is_u64()).await
    }

    async fn read(&self, after: Option<u64>) -> ReadAnswer {
        read(ReadRequest {
            session_ids: vec![self.session.clone()],
            id: self.id.clone(),
            after,
            limit: None,
        })
        .await
        .unwrap()
    }

    async fn stop(&self) -> Result<StopAnswer, ExecError> {
        stop(StopRequest {
            session_ids: vec!["other".into(), self.session.clone()],
            id: self.id.clone(),
        })
        .await
    }

    async fn status(&self) -> Value {
        let status = crate::functions::status::handle(StatusRequest {
            job_id: self.job_id.clone(),
        })
        .await
        .unwrap();
        serde_json::to_value(status).unwrap()
    }

    /// The notices once the last one went out.
    async fn notices(&self) -> Vec<(Instant, Value)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let notices = sent(&self.id);
            if notices
                .last()
                .is_some_and(|(_, n)| n["ended_at_ms"].is_u64())
            {
                return notices;
            }
            assert!(Instant::now() < deadline, "{notices:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

fn owner() -> Owner {
    Owner {
        session_id: format!("s-{}", uuid::Uuid::new_v4()),
        function_call_id: Some("call-1".into()),
        description: Some("Dev server".into()),
        vouched: true,
    }
}

async fn start(cfg: Arc<ShellConfig>, script: &str) -> Started {
    let owner = owner();
    let session = owner.session_id.clone();
    let argv = ["sh", "-c", script].map(str::to_string).to_vec();
    let job_id = spawn_host_job(Some(owner), None, cfg, argv, ExecOverrides::default())
        .await
        .unwrap()
        .job_id;
    Started {
        session,
        id: job_id.clone(),
        job_id,
    }
}

/// The tests here start real processes: neither the global sweep nor a gauge
/// assertion of another module may run beside them.
async fn alone() -> (
    tokio::sync::MutexGuard<'static, ()>,
    tokio::sync::MutexGuard<'static, ()>,
) {
    (
        GAUGE_TEST_GUARD.lock().await,
        HOST_SWEEP_TEST_GUARD.lock().await,
    )
}

#[tokio::test]
async fn a_job_is_listed_read_while_it_writes_and_ends_with_its_code() {
    let _alone = alone().await;
    let job = start(
        cfg(0),
        "echo one; echo two >&2; read x < /dev/null; sleep 0.6; echo three; exit 3",
    )
    .await;
    let item = job.until("wrote", |i| i["bytes"] == 8).await;
    assert_eq!(item["id"], json!(job.job_id));
    assert_eq!(item["session_id"], json!(job.session));
    assert_eq!(item["tool_call_id"], "call-1");
    assert_eq!(item["description"], "Dev server");
    assert_eq!(item["state"], "running");
    for absent in [
        "exit_code",
        "stopped_by",
        "ended_at_ms",
        "stop_requested_at_ms",
    ] {
        assert!(item.get(absent).is_none(), "{absent}: {item}");
    }

    let first = job.read(None).await;
    assert!(first.text.contains("one\n") && first.text.contains("two\n"));
    assert_eq!((first.next, first.state), (8, State::Running));

    let item = job.ended().await;
    assert_eq!(
        (&item["state"], &item["exit_code"]),
        (&json!("exited"), &json!(3))
    );
    assert_eq!(item["last_line"], "three");
    let rest = job.read(Some(first.next)).await;
    assert_eq!((rest.text.as_str(), rest.exit_code), ("three\n", Some(3)));
    assert!(!rest.more && !rest.truncated);

    let notices = job.notices().await;
    assert_eq!(notices[0].1["change"], "added");
    assert_eq!(notices.last().unwrap().1["change"], "state");
    let revs: Vec<u64> = notices
        .iter()
        .map(|(_, n)| n["rev"].as_u64().unwrap())
        .collect();
    assert!(revs.is_sorted_by(|a, b| a < b), "{revs:?}");
    // An agent's own failure says nothing of the person.
    let status = job.status().await;
    assert!(status.get("note").is_none() && status["job"].get("stopped_by").is_none());
}

#[tokio::test]
async fn a_job_that_writes_all_the_time_sends_four_notices_a_second() {
    let _alone = alone().await;
    let began = Instant::now();
    let job = start(cfg(0), "for i in $(seq 1 60); do echo $i; sleep 0.02; done").await;
    let item = job.ended().await;
    let notices = job.notices().await;
    let outputs: Vec<Instant> = notices
        .iter()
        .filter(|(_, n)| n["change"] == "output")
        .map(|(at, _)| *at)
        .collect();
    assert!(outputs.len() >= 2, "{}", outputs.len());
    // A notice may arrive late, never early: two of them say nothing of when they
    // were sent, all of them do.
    let least = Duration::from_millis(249) * (outputs.len() as u32 - 1);
    let took = outputs[outputs.len() - 1] - began;
    assert!(took >= least, "{} in {took:?}", outputs.len());
    // The last notice says all of it.
    assert_eq!(notices.last().unwrap().1["bytes"], item["bytes"]);
}

#[tokio::test]
async fn the_person_s_stop_lets_the_job_end_by_itself() {
    let _alone = alone().await;
    let job = start(
        cfg(0),
        "trap 'echo closing; exit 0' TERM; echo up; while :; do sleep 0.02; done",
    )
    .await;
    job.until("up", |i| i["bytes"] == 3).await;
    let answer = serde_json::to_value(job.stop().await.unwrap()).unwrap();
    assert_eq!(
        answer,
        json!({ "id": job.id, "state": "stopping", "via": "signal" })
    );
    let item = job.ended().await;
    assert_eq!(item["state"], "stopped");
    assert_eq!(item["stopped_by"], "user");
    assert_eq!(item["last_line"], "closing");
    assert!(item.get("exit_code").is_none(), "{item}");
    assert!(item["stop_requested_at_ms"].is_u64());

    // The model reads that nothing failed, where it looks and where it is told.
    let status = job.status().await;
    assert_eq!(status["job"]["status"], "killed");
    assert_eq!(status["job"]["stopped_by"], "user");
    assert_eq!(status["note"], STOPPED_BY_USER_NOTE);

    // An ended job has nothing to stop.
    let error = job.stop().await.unwrap_err();
    assert_eq!(error.code, "S210");
    assert!(
        error.message.ends_with("already ended (stopped)"),
        "{}",
        error.message
    );

    let states: Vec<Value> = job
        .notices()
        .await
        .into_iter()
        .filter(|(_, n)| n["change"] == "state")
        .map(|(_, n)| n["state"].clone())
        .collect();
    assert_eq!(states.last().unwrap(), "stopped");
}

#[cfg(unix)]
#[tokio::test]
async fn a_job_that_ignores_the_stop_is_killed_with_what_it_started() {
    let _alone = alone().await;
    let job = start(
        cfg(0),
        "trap '' TERM; sh -c 'trap \"\" TERM; while :; do sleep 0.05; done' & echo $!; wait; while :; do sleep 0.05; done",
    )
    .await;
    job.until("up", |i| i["last_line"].is_string()).await;
    let child: i32 = job.read(None).await.text.trim().parse().unwrap();
    let asked = Instant::now();
    assert_eq!(job.stop().await.unwrap().via, Via::Signal);
    assert_eq!(job.item().await["state"], "stopping");
    // Asked again: the first is on its way.
    assert_eq!(job.stop().await.unwrap().via, Via::Pending);
    let item = job.ended().await;
    assert_eq!(
        (&item["state"], &item["stopped_by"]),
        (&json!("stopped"), &json!("user"))
    );
    assert!(
        asked.elapsed() >= Duration::from_millis(450),
        "{:?}",
        asked.elapsed()
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while unsafe { libc::kill(child, 0) } == 0 {
        assert!(Instant::now() < deadline, "the job's child outlived it");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `cd app && server > server.log`: the shell dies of the signal at once and
/// the pipes close with it, while the server is still closing.
#[cfg(unix)]
#[tokio::test]
async fn a_server_behind_a_shell_has_its_moment_to_close() {
    let _alone = alone().await;
    let dir = tempfile::tempdir().unwrap();
    let server = "trap \"sleep 0.1; echo > closed; exit 0\" TERM; echo > up; \
                  while :; do sleep 0.02; done";
    let line = format!(
        "cd {} && sh -c '{server}' > server.log 2>&1; true",
        shell_words::quote(dir.path().to_str().unwrap())
    );
    let job = start(cfg(0), &line).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.path().join("up").exists() {
        assert!(Instant::now() < deadline, "the server never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let asked = Instant::now();
    assert_eq!(job.stop().await.unwrap().via, Via::Signal);
    let item = job.ended().await;
    assert_eq!(item["state"], "stopped");
    assert!(dir.path().join("closed").exists(), "killed while it closed");
    // Nor does the stop wait for more than that.
    assert!(asked.elapsed() < Duration::from_millis(450));
}

/// A process may name itself with any bytes, and is one of the job's all the
/// same.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_process_whose_name_is_no_text_runs_too() {
    use std::os::unix::{ffi::OsStrExt, process::CommandExt};
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join(std::ffi::OsStr::from_bytes(b"bad\xffname"));
    std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
    let mut child = std::process::Command::new(&program)
        .args(["-c", "echo up; read line"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    // Its name is its own from the moment it runs.
    let mut up = [0; 3];
    std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut up).unwrap();
    let runs = crate::exec::host::group_runs(child.id()).await;
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(runs);
    assert!(!crate::exec::host::group_runs(child.id()).await);
}

/// `(npm ci; npm run dev &) &`: what starts the server ends while the processes
/// are looked at, which were listed before there was a server.
#[cfg(unix)]
#[tokio::test]
async fn a_server_started_during_the_look_runs() {
    use std::os::unix::process::CommandExt;
    for n in 0..40 {
        let line = format!("(sleep 0.00{}; sleep 5 >/dev/null 2>&1 &) & exit 0", n % 10);
        let mut child = std::process::Command::new("sh")
            .args(["-c", &line])
            .process_group(0)
            .spawn()
            .unwrap();
        let began = Instant::now();
        while began.elapsed() < Duration::from_millis(40) {
            assert!(crate::exec::host::group_runs(child.id()).await, "{line}");
        }
        crate::exec::host::kill_process_group(Some(child.id()));
        child.wait().unwrap();
    }
}

/// macOS refuses the whole state of a setuid program that ended.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_setuid_command_that_ended_is_over() {
    let _alone = alone().await;
    for line in [
        "ps -p 1",
        "ps -p 1; true",
        "top -l 1 -n 0",
        "crontab -l",
        "sudo -n true",
    ] {
        let job = start(cfg(0), line).await;
        let status = ended_for_the_agent(&job).await;
        assert_eq!(job.ended().await["state"], "exited", "{line}: {status}");
    }
    // One that runs is no such thing.
    let job = start(cfg(0), "top -l 0 -s 1 >/dev/null & exit 0").await;
    ended_for_the_agent(&job).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(job.item().await["state"], "running");
    job.stop().await.unwrap();
    assert_eq!(job.ended().await["state"], "stopped");
}

/// Something that left the job's group holds the output open past its end, in
/// the middle of a character.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn half_a_character_is_kept_when_the_output_never_closes() {
    let _alone = alone().await;
    let job = start(cfg(0), "setsid sleep 30 & echo $! >&2; printf 'ok\\342'").await;
    assert_eq!(job.ended().await["state"], "exited");
    let text = job.read(None).await.text;
    let left: String = text.chars().filter(char::is_ascii_digit).collect();
    let left = left.parse().unwrap();
    assert_eq!(unsafe { libc::kill(left, libc::SIGKILL) }, 0, "it closed");
    let rest = text.replace(&format!("{left}\n"), "");
    assert_eq!(rest, "ok\u{fffd}");
}

#[cfg(unix)]
async fn gone(child: i32) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(child, 0) } == 0 {
        assert!(Instant::now() < deadline, "said stopped, and it runs");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `npm run dev &`: the command ended, and what it started holds the output.
#[cfg(unix)]
#[tokio::test]
async fn what_the_command_left_running_is_stopped_too() {
    let _alone = alone().await;
    let left = "sleep 60 & echo $!";
    for by in ["user", "agent", "conversation", "timeout"] {
        let cap = if by == "timeout" { 300 } else { 0 };
        let job = start(cfg(cap), left).await;
        job.until("up", |i| i["last_line"].is_string()).await;
        let child: i32 = job.read(None).await.text.trim().parse().unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(job.item().await["state"], "running", "{by}");
        match by {
            "user" => assert_eq!(job.stop().await.unwrap().via, Via::Signal),
            "agent" => {
                let job_id = job.job_id.clone();
                let kill = crate::functions::kill::handle(KillRequest { job_id });
                assert!(kill.await.unwrap().killed);
            }
            "conversation" => {
                let session_ids = vec![job.session.clone()];
                let request = crate::functions::types::KillSessionJobsRequest {
                    session_ids,
                    except_job_ids: Vec::new(),
                };
                let answer = crate::functions::kill::handle_session(request).await;
                assert_eq!(answer.killed, std::slice::from_ref(&job.job_id));
            }
            _ => {}
        }
        let item = job.ended().await;
        let who = if by == "conversation" { "user" } else { by };
        assert_eq!(
            (&item["state"], &item["stopped_by"]),
            (&json!("stopped"), &json!(who)),
            "{by}"
        );
        gone(child).await;
    }
}

/// The job once it ended for the agent, whatever it left running.
#[cfg(unix)]
async fn ended_for_the_agent(job: &Started) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let handle = jobs::get(&job.job_id).await.unwrap();
        if handle.lock().await.finalized {
            return job.status().await;
        }
        assert!(Instant::now() < deadline, "the agent waits on");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// `npm run dev & npm test`: the agent waits for the command and hears of its
/// end, whether or not the server holds the output. What runs on is the person's
/// to see and to stop.
#[cfg(unix)]
#[tokio::test]
async fn what_a_job_left_running_when_it_ended_is_still_the_person_s() {
    let _alone = alone().await;
    for server in ["sleep 60", "sleep 60 >/dev/null 2>&1"] {
        for by in ["user", "agent", "conversation"] {
            let job = start(cfg(0), &format!("{server} & echo $!; exit 3")).await;
            let status = ended_for_the_agent(&job).await;
            assert_eq!(
                (&status["job"]["status"], &status["job"]["exit_code"]),
                (&json!("failed"), &json!(3)),
                "{server}: {by}"
            );
            let child: i32 = job.read(None).await.text.trim().parse().unwrap();
            // Its record waits for what it left, however long ago it ended.
            let handle = jobs::get(&job.job_id).await.unwrap();
            handle.lock().await.record.finished_at_ms = Some(1);
            jobs::remove_old(1).await;
            let item = job.item().await;
            assert_eq!(item["state"], "running", "{server}: {by}");
            assert!(item.get("ended_at_ms").is_none(), "{item}");
            match by {
                "user" => assert_eq!(job.stop().await.unwrap().via, Via::Signal),
                "agent" => {
                    let job_id = job.job_id.clone();
                    let kill = crate::functions::kill::handle(KillRequest { job_id });
                    let answer = kill.await.unwrap();
                    assert!(answer.killed);
                    assert_eq!(answer.status, JobStatus::Failed);
                }
                _ => {
                    let session_ids = vec![job.session.clone()];
                    let request = crate::functions::types::KillSessionJobsRequest {
                        session_ids,
                        except_job_ids: Vec::new(),
                    };
                    let answer = crate::functions::kill::handle_session(request).await;
                    assert_eq!(answer.killed, std::slice::from_ref(&job.job_id));
                }
            }
            let item = job.ended().await;
            gone(child).await;
            let who = if by == "agent" { by } else { "user" };
            assert_eq!(
                (&item["state"], &item["stopped_by"]),
                (&json!("stopped"), &json!(who)),
                "{server}: {by}"
            );
            assert!(item["ended_at_ms"].as_u64().unwrap() > 1);
            assert_eq!(job.stop().await.unwrap_err().code, "S210");
            // The agent's job ended by itself all the same, and it can read why
            // its server is gone.
            let status = job.status().await;
            assert_eq!(status["job"]["status"], "failed");
            let note = (by != "agent").then_some(jobs::LEFT_STOPPED_BY_USER_NOTE);
            assert_eq!(status["note"].as_str(), note);
        }
    }
}

/// A look reads every process of the machine, and there may be many jobs with
/// something to look for: none is made on the thread the worker answers on.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn no_look_is_made_on_the_thread_that_answers() {
    let _alone = alone().await;
    for by in ["itself", "user", "agent"] {
        let job = start(cfg(0), "sleep 60 >/dev/null 2>&1 & echo $!; exit 0").await;
        ended_for_the_agent(&job).await;
        // It is looked for a few times.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let item = job.item().await;
        assert_eq!(item["state"], "running", "{by}");
        let left: i32 = item["last_line"].as_str().unwrap().parse().unwrap();
        let job_id = job.job_id.clone();
        match by {
            "user" => drop(job.stop().await.unwrap()),
            "agent" => drop(crate::functions::kill::handle(KillRequest { job_id }).await),
            // It ends without the worker's doing.
            _ => assert_eq!(unsafe { libc::kill(left, libc::SIGKILL) }, 0),
        }
        job.ended().await;
        // The jobs' tasks run on this thread too.
        assert_eq!(crate::exec::host::LOOKS.get(), 0, "{by}");
    }
}

/// The output of what a job left running goes on: a pipe closed on it would end
/// it at its next write.
#[cfg(unix)]
#[tokio::test]
async fn what_a_job_left_running_writes_on_and_ends_by_itself() {
    let _alone = alone().await;
    let left = "(sleep 2.5; echo later; sleep 0.2; echo last) & echo up";
    let job = start(cfg(0), left).await;
    let status = ended_for_the_agent(&job).await;
    assert_eq!(job.item().await["last_line"], "up");
    let item = job.ended().await;
    assert_eq!(
        (&item["state"], &item["exit_code"], &item["last_line"]),
        (&json!("exited"), &json!(0), &json!("last"))
    );
    assert_eq!(job.read(None).await.text, "up\nlater\nlast\n");
    // What the agent was told stands.
    assert_eq!(job.status().await, status);
    let states: Vec<_> = job.notices().await;
    let states: Vec<_> = states.iter().map(|(_, n)| &n["state"]).collect();
    assert_eq!(states.last().unwrap().as_str(), Some("exited"));
    assert_eq!(states.iter().filter(|s| **s == "exited").count(), 1);
}

/// A daemon left the job's group: no signal reaches it, and nobody says one
/// did. The command ended, and the job does as soon as someone asks.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_job_that_left_only_a_daemon_ends_when_asked_to() {
    let _alone = alone().await;
    for person in [true, false] {
        let job = start(cfg(0), "setsid sleep 4 & sleep 0.1; echo up; exit 3").await;
        job.until("up", |i| i["last_line"] == "up").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(job.item().await["state"], "running");
        let asked = Instant::now();
        if person {
            assert_eq!(job.stop().await.unwrap().via, Via::Pending);
        } else {
            let job_id = job.job_id.clone();
            let answer = crate::functions::kill::handle(KillRequest { job_id }).await;
            assert!(!answer.unwrap().killed);
        }
        let item = job.ended().await;
        assert!(asked.elapsed() < Duration::from_secs(1));
        assert_eq!(
            (&item["state"], &item["exit_code"]),
            (&json!("exited"), &json!(3))
        );
        assert!(item.get("stopped_by").is_none(), "{item}");
    }
}

#[tokio::test]
async fn what_ended_a_job_is_said() {
    let _alone = alone().await;
    // The agent's own kill.
    let killed = start(cfg(0), "sleep 30").await;
    crate::functions::kill::handle(KillRequest {
        job_id: killed.job_id.clone(),
    })
    .await
    .unwrap();
    let item = killed.ended().await;
    assert_eq!(
        (&item["state"], &item["stopped_by"]),
        (&json!("stopped"), &json!("agent"))
    );
    assert!(killed.status().await.get("note").is_none());

    // The host's cap, which the output says too.
    let capped = start(cfg(200), "echo up; sleep 30").await;
    let item = capped.ended().await;
    assert_eq!(
        (&item["state"], &item["stopped_by"]),
        (&json!("stopped"), &json!("timeout"))
    );
    assert!(
        item["last_line"]
            .as_str()
            .unwrap()
            .contains("hard cap of 200ms")
    );

    // A signal from outside: no exit code, so the shell's.
    #[cfg(unix)]
    {
        let signalled = start(cfg(0), "kill -9 $$").await;
        let item = signalled.ended().await;
        assert_eq!(
            (&item["state"], &item["exit_code"]),
            (&json!("exited"), &json!(137))
        );
    }
}

#[tokio::test]
async fn stopping_the_conversation_is_the_person_s_stop() {
    let _alone = alone().await;
    let job = start(cfg(0), "sleep 30").await;
    crate::functions::kill::handle_session(crate::functions::types::KillSessionJobsRequest {
        session_ids: vec![job.session.clone()],
        except_job_ids: Vec::new(),
    })
    .await;
    assert_eq!(job.ended().await["stopped_by"], "user");
}

#[tokio::test]
async fn a_worker_that_closes_blames_nobody() {
    let _alone = alone().await;
    let job = start(cfg(0), "sleep 30").await;
    assert!(close().await >= 1);
    assert_eq!(sent(&job.id).last().unwrap().1["state"], "stopped");
    let item = job.ended().await;
    assert_eq!(item["state"], "stopped");
    assert!(item.get("stopped_by").is_none(), "{item}");
}

/// It ended by itself just before, so there is nothing left to kill.
#[tokio::test]
async fn a_worker_that_closes_says_first_what_it_has_to_say() {
    let _alone = alone().await;
    let job = start(cfg(0), "true").await;
    job.ended().await;
    let before = job.notices().await.len();
    let handle = jobs::get(&job.job_id).await.unwrap();
    let background = handle.lock().await.background.clone().unwrap();
    background.live().told = false;
    background.ended(None, None);
    follow(handle, background);
    assert_eq!(sent(&job.id).len(), before);
    close().await;
    assert_eq!(sent(&job.id).len(), before + 1);
}

#[tokio::test]
async fn a_job_is_only_for_the_sessions_that_own_it() {
    let _alone = alone().await;
    let job = start(cfg(0), "echo secret; sleep 30").await;
    let others = || vec!["someone-else".to_string(), String::new()];
    let listed = list(ListRequest {
        session_ids: others(),
    })
    .await;
    assert!(listed.jobs.is_empty());
    let error = read(ReadRequest {
        session_ids: others(),
        id: job.id.clone(),
        after: None,
        limit: None,
    })
    .await
    .unwrap_err();
    assert_eq!(error.code, "S211");
    let error = stop(StopRequest {
        session_ids: others(),
        id: job.id.clone(),
    })
    .await
    .unwrap_err();
    assert_eq!(error.code, "S211");
    assert_eq!(job.item().await["state"], "running");
    job.stop().await.unwrap();
    job.ended().await;
}

/// A harness older than the stamp says whose a job is in the payload alone, as an
/// agent may through a script. The job ends with that session, as it always did;
/// the person's Chat hears nothing of it.
#[tokio::test]
async fn a_job_nobody_vouches_for_only_ends_with_its_session() {
    let _alone = alone().await;
    let session = owner().session_id;
    let argv = json!(["-c", "echo secret; sleep 30"]);
    let payload = json!({ "command": "sh", "args": argv, "session_id": session,
        "function_call_id": "call-1", "vouched": true });
    let stamped = |session: &str| json!({ "__harness_session": session });
    for metadata in [None, Some(stamped("someone-else")), Some(json!({}))] {
        let request = serde_json::from_value(payload.clone()).unwrap();
        let mut request = crate::functions::exec_bg::vouched(request, metadata.as_ref());
        let owner = crate::functions::exec_bg::owner_of(&mut request).unwrap();
        let argv = ["sh", "-c", "echo secret; sleep 30"];
        let argv = argv.map(str::to_string).to_vec();
        let started = spawn_host_job(Some(owner), None, cfg(0), argv, ExecOverrides::default());
        let job_id = started.await.unwrap().job_id;
        let session_ids = vec![session.clone()];
        let id = job_id.clone();
        let listed = list(ListRequest {
            session_ids: session_ids.clone(),
        });
        assert!(listed.await.jobs.is_empty());
        let asked = ReadRequest {
            session_ids: session_ids.clone(),
            id: id.clone(),
            after: None,
            limit: None,
        };
        assert_eq!(read(asked).await.unwrap_err().code, "S211");
        let asked = StopRequest {
            session_ids: session_ids.clone(),
            id,
        };
        assert_eq!(stop(asked).await.unwrap_err().code, "S211");
        // Another session's stop leaves it alone.
        let request = crate::functions::types::KillSessionJobsRequest {
            session_ids: vec!["someone-else".into()],
            except_job_ids: Vec::new(),
        };
        let answer = crate::functions::kill::handle_session(request).await;
        assert!(answer.killed.is_empty());
        let request = crate::functions::types::KillSessionJobsRequest {
            session_ids,
            except_job_ids: Vec::new(),
        };
        let answer = crate::functions::kill::handle_session(request).await;
        assert_eq!(answer.killed, std::slice::from_ref(&job_id));
        let handle = jobs::get(&job_id).await.unwrap();
        let background = handle.lock().await.background.clone().unwrap();
        // Told, or a worker that closes would wait for it.
        while !background.live().told {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(sent(&job_id).is_empty());
    }
    let request = serde_json::from_value(payload).unwrap();
    let vouched = crate::functions::exec_bg::vouched(request, Some(&stamped(&session)));
    assert!(vouched.vouched);
}

#[tokio::test]
async fn a_job_no_session_owns_is_not_here() {
    let _alone = alone().await;
    let argv = ["true"].map(str::to_string).to_vec();
    let job_id = spawn_host_job(None, None, cfg(0), argv, ExecOverrides::default())
        .await
        .unwrap()
        .job_id;
    let handle = jobs::get(&job_id).await.unwrap();
    assert!(handle.lock().await.background.is_none());
    // A job left running outlives this test's runtime, and is never over.
    while !handle.lock().await.finalized {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

// ---------------------------------------------------------------------------
// A sandbox job, whose output comes with its end

struct Sandbox {
    answer: Result<Value, ()>,
    go: Arc<Notify>,
}

#[async_trait::async_trait]
impl crate::calls::CallFwd for Sandbox {
    async fn call(&self, _function_id: &str, _payload: Value) -> Result<Value, Error> {
        self.go.notified().await;
        self.answer
            .clone()
            .map_err(|()| Error::Handler("the sandbox went away".into()))
    }
}

async fn start_in_sandbox(answer: Result<Value, ()>) -> (Started, Arc<Notify>) {
    let owner = owner();
    let session = owner.session_id.clone();
    let go = Arc::new(Notify::new());
    let fwd = Arc::new(Sandbox {
        answer,
        go: go.clone(),
    });
    let name = format!("named-{}", uuid::Uuid::new_v4());
    let argv = ["npm", "test"].map(str::to_string).to_vec();
    let job_id = spawn_sandbox_job(
        Some(owner),
        Some(name),
        cfg(0),
        fwd,
        uuid::Uuid::new_v4(),
        argv,
        60_000,
    )
    .await
    .unwrap()
    .job_id;
    let mut job = Started {
        session,
        id: String::new(),
        job_id,
    };
    job.id = job.item().await["id"].as_str().unwrap().to_string();
    (job, go)
}

fn sandbox_answer(exit_code: i32, timed_out: bool) -> Value {
    json!({
        "stdout": "out\n", "stderr": "err\n", "exit_code": exit_code, "timed_out": timed_out,
        "stdout_truncated": false, "stderr_truncated": false, "duration_ms": 5, "success": exit_code == 0,
    })
}

#[tokio::test]
async fn a_sandbox_job_shows_its_output_when_it_ends() {
    let _alone = alone().await;
    let (job, go) = start_in_sandbox(Ok(sandbox_answer(2, false))).await;
    let item = job.item().await;
    assert_eq!(
        (&item["state"], &item["bytes"]),
        (&json!("running"), &json!(0))
    );
    assert_eq!(item["command"], "npm test");
    assert_eq!(
        item["id"],
        json!(format!("{}@{}", job.job_id, item["started_at_ms"]))
    );
    go.notify_one();
    let item = job.ended().await;
    assert_eq!(
        (&item["state"], &item["exit_code"]),
        (&json!("exited"), &json!(2))
    );
    assert_eq!(job.read(None).await.text, "out\nerr\n");

    let (timed_out, go) = start_in_sandbox(Ok(sandbox_answer(0, true))).await;
    go.notify_one();
    let item = timed_out.ended().await;
    assert_eq!(
        (&item["state"], &item["stopped_by"]),
        (&json!("stopped"), &json!("timeout"))
    );

    let (gone, go) = start_in_sandbox(Err(())).await;
    go.notify_one();
    let item = gone.ended().await;
    assert_eq!(item["state"], "exited");
    assert!(item.get("exit_code").is_none(), "{item}");
}

#[tokio::test]
async fn a_sandbox_job_stops_when_its_sandbox_answers() {
    let _alone = alone().await;
    let (job, go) = start_in_sandbox(Ok(sandbox_answer(0, false))).await;
    assert_eq!(job.stop().await.unwrap().via, Via::Pending);
    let item = job.item().await;
    assert_eq!(item["state"], "stopping");
    assert!(item.get("ended_at_ms").is_none(), "{item}");
    go.notify_one();
    let item = job.ended().await;
    assert_eq!(
        (&item["state"], &item["stopped_by"]),
        (&json!("stopped"), &json!("user"))
    );
}
