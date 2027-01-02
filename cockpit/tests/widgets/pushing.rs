//! What is pushed to a widget: what is kept of it, when, and who is told.

use std::fs::Permissions;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::pin::Pin;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use crate::support::app::call;
use crate::support::engine::{Engine, Process, connect, engine, until, widgets};
use crate::support::{Bench, TALK, bench, harness, source, writing};
use cockpit::widgets::error::codes;
use cockpit::widgets::guide;
use cockpit::widgets::pushed::Push;
use cockpit::widgets::pushes::{News, Slot};
use cockpit::widgets::shelf::Widget;
use cockpit::widgets::worker::{Counted, Worker, Writing};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, ObserverOptions, RegisterFunction, Source};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::sync::broadcast::Receiver;
use tokio::time::Instant;

async fn widget(bench: &Bench) -> (Widget, Arc<Slot>) {
    let written = bench.worker.write(writing(&[])).await.ok().unwrap().widget;
    let slot = slot(&bench.worker, &written.id).await;
    (written, slot)
}

async fn slot(worker: &Worker, id: &str) -> Arc<Slot> {
    let id = id.to_string();
    worker.shelf(move |shelf| shelf.slot(&id)).await.unwrap()
}

fn push(said: Value) -> Push {
    serde_json::from_value(said).unwrap()
}

fn whole(slot: &Slot) -> Value {
    slot.pushed()
        .map_or(Value::Null, |pushed| json!(pushed.whole()))
}

/// What the file of a widget has of it.
fn on_disk(bench: &Bench, id: &str) -> Value {
    let text = std::fs::read_to_string(bench.about(id).with_file_name("pushed.json"));
    text.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap())
}

async fn lines(bench: &Bench, slot: &Arc<Slot>, text: &str) -> Counted {
    let counted = bench.worker.push_lines(slot, text.as_bytes()).await;
    counted.unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// What is told from now on, without waiting for more.
fn told(news: &mut Receiver<News>) -> Vec<Value> {
    let all = std::iter::from_fn(|| news.try_recv().ok());
    all.map(|news| json!(news.pushed.whole())).collect()
}

/// Prevents: work that was done and is running again after the worker started
/// again, or done at another time.
#[tokio::test]
async fn what_was_pushed_is_there_after_the_worker_and_the_widget_began_again() {
    let bench = bench();
    let (widget, slot) = widget(&bench).await;
    assert_eq!(whole(&slot), Value::Null);
    let all = json!({ "data": { "p95": [212] }, "line": "40 of 40", "progress": { "done": 40, "all": 40 }, "state": "done" });
    bench.worker.push(&slot, push(all)).await.unwrap();
    let before = whole(&slot);
    assert!(before["state_at_ms"].is_i64());
    assert_eq!(
        whole(&*self::slot(&bench.again(), &widget.id).await),
        before
    );
    // A new version compiles, and finds it.
    let again = Writing {
        widget_id: Some(widget.id.clone()),
        version: Some(1),
        source: source(&[]).replace("Ana", "Leo"),
        ..Writing::default()
    };
    let again = Writing {
        session_id: TALK.to_string(),
        ..again
    };
    assert_eq!(
        bench
            .worker
            .write(again)
            .await
            .ok()
            .unwrap()
            .widget
            .version(),
        2
    );
    assert_eq!(whole(&*self::slot(&bench.worker, &widget.id).await), before);
    // It goes with the widget.
    let folder = bench.about(&widget.id).parent().unwrap().to_path_buf();
    bench.worker.remove(widget.id.clone()).await.unwrap();
    assert!(!folder.exists());
    let late = bench
        .worker
        .push(&slot, push(json!({ "line": "late" })))
        .await;
    assert_eq!(late.unwrap_err().code, codes::NOT_FOUND);
    assert!(!folder.exists());
}

/// Prevents: a file of it that can't be read keeping the worker from starting, or
/// the widget from being pushed to.
#[tokio::test]
async fn a_file_that_cannot_be_read_is_as_none() {
    let bench = bench();
    let (widget, slot) = widget(&bench).await;
    bench
        .worker
        .push(&slot, push(json!({ "line": "one" })))
        .await
        .unwrap();
    let file = bench.about(&widget.id).with_file_name("pushed.json");
    std::fs::write(&file, "{\"told\":{\"at_ms\":1").unwrap();
    let worker = bench.again();
    let slot = self::slot(&worker, &widget.id).await;
    assert_eq!(whole(&slot), Value::Null);
    worker
        .push(&slot, push(json!({ "line": "two" })))
        .await
        .unwrap();
    assert_eq!(
        whole(&*self::slot(&bench.again(), &widget.id).await)["line"],
        "two"
    );
}

#[tokio::test]
async fn a_widget_takes_twenty_calls_a_second() {
    let bench = bench();
    let (_, slot) = widget(&bench).await;
    tokio::time::pause();
    for _ in 0..2 {
        for _ in 0..20 {
            slot.call().unwrap();
        }
        assert_eq!(slot.call().unwrap_err().code, codes::TOO_OFTEN);
        tokio::time::advance(Duration::from_millis(1_001)).await;
    }
}

/// Prevents: a line that is wrong taking the ones after it along, and one that
/// nobody was told of lost.
#[tokio::test]
async fn each_line_is_joined_and_a_wrong_one_is_refused_alone() {
    let bench = bench();
    let (_, slot) = widget(&bench).await;
    let mut news = bench.worker.news();
    tokio::time::pause();
    let said = "{\"progress\":{\"done\":1,\"all\":40}}\n\n{\"progress\":{\"done\":41,\"all\":40}}\nnot json\r\n\
                {\"line\":\"1 of 40\"}\r\n{\"data\":[212]}";
    let counted = lines(&bench, &slot, said).await;
    assert_eq!((counted.taken, counted.refused), (3, 2));
    let first = counted.first_refused.unwrap();
    assert_eq!((first.line, first.code), (3, codes::BAD_REQUEST));
    assert!(first.message.contains("41 of 40"), "{}", first.message);
    let mut now = whole(&slot);
    now.as_object_mut().unwrap().remove("at_ms");
    assert_eq!(
        now,
        json!({ "progress": { "done": 1, "all": 40 }, "line": "1 of 40", "data": [212] })
    );
    tokio::time::sleep(Duration::from_millis(1)).await;
    let told = told(&mut news);
    assert_eq!(told, [whole(&slot)], "once, with all three");
    // What ends says nothing of the work.
    lines(&bench, &slot, "{\"state\":\"running\"}\n").await;
    assert_eq!(whole(&slot)["state"], "running");
    // One that only says that the work goes on.
    let before = whole(&slot)["at_ms"].as_i64().unwrap();
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(lines(&bench, &slot, "{}").await.taken, 1);
    assert!(whole(&slot)["at_ms"].as_i64().unwrap() > before);
}

/// Prevents: the apps told each of what comes a hundred times a second, and the
/// last of it never.
#[tokio::test]
async fn a_widget_is_told_once_a_second_and_the_last_counts() {
    let bench = bench();
    let (_, slot) = widget(&bench).await;
    let mut news = bench.worker.news();
    tokio::time::pause();
    let (mut writes, reads) = tokio::io::duplex(1 << 16);
    let (worker, of) = (bench.worker.clone(), slot.clone());
    let open = tokio::spawn(async move { worker.push_lines(&of, reads).await });
    let began = Instant::now();
    for done in 1..=300 {
        let line = format!("{{\"progress\":{{\"done\":{done},\"all\":300}}}}\n");
        writes.write_all(line.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(writes);
    assert_eq!(open.await.unwrap().unwrap().taken, 300);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let told = told(&mut news);
    assert!(
        (3..=5).contains(&told.len()),
        "{} in {:?}",
        told.len(),
        began.elapsed()
    );
    assert_eq!(told[0]["progress"]["done"], 1, "the first at once");
    assert_eq!(told.last().unwrap()["progress"]["done"], 300);
}

/// Prevents: work that is over and runs again after a restart, because that it is
/// over was still waiting for the disk.
#[tokio::test]
async fn that_it_is_over_is_on_the_disk_at_once_and_the_rest_soon() {
    let bench = bench();
    let (widget, slot) = widget(&bench).await;
    let (mut writes, reads) = tokio::io::duplex(1 << 16);
    let (worker, of) = (bench.worker.clone(), slot.clone());
    let open = tokio::spawn(async move { worker.push_lines(&of, reads).await });
    let kept = async |what: &str, is: &dyn Fn(&Value) -> bool| {
        until(what, async || is(&on_disk(&bench, &widget.id)["told"])).await;
    };
    let begun = std::time::Instant::now();
    writes
        .write_all(b"{\"state\":\"running\",\"line\":\"1\"}\n")
        .await
        .unwrap();
    until("the line", async || whole(&slot)["line"] == "1").await;
    assert_eq!(on_disk(&bench, &widget.id), Value::Null);
    writes
        .write_all(b"{\"state\":\"failed\",\"line\":\"2\"}\n")
        .await
        .unwrap();
    kept("the end", &|told| told["state"] == "failed").await;
    assert!(
        begun.elapsed() < Duration::from_secs(4),
        "{:?}",
        begun.elapsed()
    );
    writes.write_all(b"{\"line\":\"3\"}\n").await.unwrap();
    kept("the last line", &|told| told["line"] == "3").await;
    let took = begun.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    assert!(!open.is_finished());
    drop(writes);
    assert_eq!(open.await.unwrap().unwrap().taken, 3);
}

/// Prevents: what a script writes as fast as it can taking a processor of the
/// worker for itself.
#[tokio::test]
async fn lines_are_read_no_faster_than_a_widget_may_have_them() {
    let bench = bench();
    let (_, slot) = widget(&bench).await;
    tokio::time::pause();
    for (line, a_second) in [
        ("{}\n".to_string(), 40_700),
        (format!("{{\"line\":{:?}}}\n", "x".repeat(8_000)), 517),
    ] {
        let many = line.repeat(a_second * 5);
        let began = Instant::now();
        let counted = lines(&bench, &slot, &many).await;
        assert_eq!(counted.taken as usize, a_second * 5);
        let took = began.elapsed().as_secs_f64();
        // The first of them at once.
        assert!((3.8..5.0).contains(&took), "{took} s");
        tokio::time::advance(Duration::from_secs(20)).await;
    }
}

/// Prevents: a call that outlives the widgets, and writes where a new worker does.
#[tokio::test]
async fn a_call_that_stays_open_ends_with_the_widgets_and_with_its_own() {
    let bench = bench();
    for removed in [true, false] {
        let (widget, slot) = widget(&bench).await;
        let (mut writes, reads) = tokio::io::duplex(1 << 16);
        let (worker, of) = (bench.worker.clone(), slot.clone());
        let open = tokio::spawn(async move { worker.push_lines(&of, reads).await });
        writes.write_all(b"{\"line\":\"1\"}\n").await.unwrap();
        until("the line", async || !whole(&slot).is_null()).await;
        let code = match removed {
            true => {
                bench.worker.remove(widget.id.clone()).await.unwrap();
                codes::NOT_FOUND
            }
            false => {
                bench.worker.stop().await;
                assert_eq!(on_disk(&bench, &widget.id)["told"]["line"], "1");
                codes::OFFLINE
            }
        };
        let ended = tokio::time::timeout(Duration::from_secs(10), open).await;
        let ended = ended.expect("the call goes on and on").unwrap();
        assert_eq!(ended.unwrap_err().code, code);
    }
}

/// Prevents: a stream that broke off and reads as a whole one.
#[tokio::test]
async fn a_stream_that_breaks_off_is_said_and_what_came_counts() {
    struct Breaks;
    impl AsyncRead for Breaks {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context,
            _: &mut ReadBuf,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(ErrorKind::ConnectionReset.into()))
        }
    }
    let bench = bench();
    let (widget, slot) = widget(&bench).await;
    let came = b"{\"line\":\"1\"}\n{\"line\":\"2\"}\n{\"line\":".chain(Breaks);
    let refusal = bench.worker.push_lines(&slot, came).await.unwrap_err();
    assert_eq!(refusal.code, codes::OFFLINE);
    assert!(
        refusal.message.contains("after line 2"),
        "{}",
        refusal.message
    );
    assert_eq!(on_disk(&bench, &widget.id)["told"]["line"], "2");
}

struct Whole {
    engine: Engine,
    folder: TempDir,
    widgets: Option<Process>,
    iii: Arc<IIIClient>,
    id: String,
}

const PUSH: &str = "cockpit::widgets::push";

/// This worker on an engine, and a widget of [`TALK`]'s.
async fn on_an_engine() -> Option<Whole> {
    let engine = engine().await?;
    let iii = connect(&engine.url, "acme");
    harness::stand_in(&iii);
    let folder = tempfile::tempdir().unwrap();
    let widgets = Some(widgets(&engine.url, &folder).await);
    let draft = json!({ "session_id": TALK, "title": "Checkout \u{202e}benchmark\u{7}", "text": "How far", "source": source(&[]) });
    let written = call(&iii, "cockpit::widgets::write", draft).await.unwrap();
    assert_eq!(
        (&written["session_id"], &written["title"]),
        (&json!(TALK), &json!("Checkout benchmark"))
    );
    let id = written["widget_id"].as_str().unwrap().to_string();
    Some(Whole {
        engine,
        folder,
        widgets,
        iii,
        id,
    })
}

impl Whole {
    async fn push(&self, said: Value) -> Result<Value, String> {
        let pushed = call(&self.iii, PUSH, said).await;
        pushed.map_err(|error| match error {
            Error::Remote { code, .. } => code,
            other => panic!("{other:?}"),
        })
    }

    async fn read(&self) -> Value {
        let read = json!({ "widget_id": self.id, "session_id": TALK });
        call(&self.iii, "cockpit::widgets::read", read)
            .await
            .unwrap()
    }

    /// Where what is known of a widget is kept.
    fn file(&self, id: &str) -> std::path::PathBuf {
        let all = std::fs::read_dir(self.folder.path()).unwrap();
        let within = all.map(|one| one.unwrap().path().join(id).join("widget.json"));
        let direct = [self.folder.path().join(id).join("widget.json")];
        let mut files = direct.into_iter().chain(within);
        files.find(|file| file.is_file()).expect("it is kept")
    }

    fn about(&self, id: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.file(id)).unwrap()).unwrap()
    }

    /// `script`, where `iii` and the ids are.
    fn command(&self, language: &str, script: &str) -> Command {
        let iii = std::env::var("III_ENGINE_BIN").unwrap_or("iii".into());
        let mut command = Command::new(language);
        command
            .args(["-c", script])
            .env("III", iii)
            .env("HOME", self.folder.path())
            .env("III_URL", &self.engine.url)
            .env("III_ENGINE_WS_URL", &self.engine.url)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("WIDGET", &self.id)
            .env("TALK", TALK);
        command
    }

    /// `script` in a shell.
    async fn sh(&self, script: &str, stdin: &str) -> Output {
        let mut shell = self
            .command("bash", script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut to = shell.stdin.take().unwrap();
        // A shell that reads nothing of it ends before this is written.
        let _ = to.write_all(stdin.as_bytes());
        drop(to);
        let ended = tokio::task::spawn_blocking(move || shell.wait_with_output());
        ended.await.unwrap().unwrap()
    }
}

/// Prevents: a push into the widget of another conversation, and one of nobody's.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_pushes_into_another_conversations_widget() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    let id = &whole.id;
    let good =
        json!({ "widget_id": id, "session_id": TALK, "line": "1 of 40", "data": { "n": 1 } });
    assert!(whole.push(good).await.unwrap()["at_ms"].is_i64());
    let before = whole.read().await;
    assert_eq!(
        (&before["pushed"]["data"], &before["pushed"]["line"]),
        (&json!({ "n": 1 }), &json!("1 of 40"))
    );
    assert!(before["now_ms"].as_i64() >= before["pushed"]["at_ms"].as_i64());
    for (wrong, code) in [
        (json!({ "session_id": "s-other", "line": "x" }), "not_yours"),
        (json!({ "line": "x" }), "bad_request"),
        (json!({ "session_id": TALK }), "bad_request"),
        (json!({ "session_id": TALK, "within_s": 60 }), "bad_request"),
        (
            json!({ "session_id": TALK, "data": "x".repeat(33 << 10) }),
            "too_big",
        ),
        (json!({ "session_id": TALK, "percent": 4 }), "bad_request"),
    ] {
        let mut wrong = wrong;
        wrong["widget_id"] = json!(id);
        assert_eq!(
            whole.push(wrong.clone()).await.unwrap_err(),
            code,
            "{wrong}"
        );
    }
    let gone = json!({ "widget_id": "w_0000000000000000", "session_id": TALK, "line": "x" });
    assert_eq!(whole.push(gone).await.unwrap_err(), "not_found");
    // An agent of another conversation, whatever it says.
    for said in [json!({}), json!({ "session_id": TALK })] {
        let mut said = said;
        said["widget_id"] = json!(id);
        said["line"] = json!("x");
        let request =
            CallRequest::new(PUSH, said).metadata(json!({ "__harness_session": "s-other" }));
        assert!(whole.iii.call(request).await.is_err());
    }
    let after = whole.read().await;
    assert_eq!(after["pushed"], before["pushed"]);
    // The rows say it too, without what is the widget's own.
    let list = call(
        &whole.iii,
        "cockpit::widgets::list",
        json!({ "session_id": TALK }),
    )
    .await
    .unwrap();
    let mut pushed = before["pushed"].clone();
    pushed.as_object_mut().unwrap().remove("data");
    assert_eq!(list["widgets"][0]["pushed"], pushed);
    assert!(list["now_ms"].is_i64());
}

/// Prevents: a widget for the Context that an app from before it draws nowhere,
/// and a page that is a message too.
#[tokio::test(flavor = "multi_thread")]
async fn a_widget_for_the_context_is_in_the_conversation_for_an_older_app() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    for (wrote, told) in [
        (json!(["context"]), json!(["message", "context"])),
        (json!(["context", "page"]), json!(["context", "page"])),
        (json!(["message"]), json!(["message"])),
    ] {
        let draft = json!({ "session_id": TALK, "title": "Checkout", "text": "How far", "source": source(&[]), "places": wrote });
        let written = call(&whole.iii, "cockpit::widgets::write", draft).await;
        let written = written.unwrap();
        assert_eq!(written["places"], told);
        let id = &written["widget_id"];
        let one = json!({ "widget_id": id, "session_id": TALK });
        let read = call(&whole.iii, "cockpit::widgets::read", one.clone()).await;
        assert_eq!(read.unwrap()["places"], told);
        let list = json!({ "session_id": TALK });
        let list = call(&whole.iii, "cockpit::widgets::list", list).await;
        assert_eq!(list.unwrap()["widgets"][0]["places"], told);
        assert_eq!(whole.about(id.as_str().unwrap())["places"], wrote);
    }
}

/// Prevents: a script or an agent that learns of the widgets of every
/// conversation, and an app that keeps them all by asking which there are.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_app_hears_which_widgets_there_are_and_it_is_no_look_at_them() {
    let Some(mut whole) = on_an_engine().await else {
        return;
    };
    const LIST: &str = "cockpit::widgets::list";
    drop(whole.widgets.take());
    let mut about = whole.about(&whole.id);
    about["looked_ms"] = json!(about["looked_ms"].as_i64().unwrap() - 40 * 86_400_000);
    std::fs::write(whole.file(&whole.id), about.to_string()).unwrap();
    whole.widgets = Some(widgets(&whole.engine.url, &whole.folder).await);

    let marked = json!({ "__harness_session": true });
    let agent = CallRequest::new(LIST, json!({})).metadata(marked);
    let script = connect(&whole.engine.url, "code-runner");
    for refused in [
        call(&whole.iii, LIST, json!({})).await,
        call(&script, LIST, json!({})).await,
        whole.iii.call(agent).await,
    ] {
        match refused {
            Err(Error::Remote { code, .. }) => assert_eq!(code, "bad_request"),
            other => panic!("{other:?}"),
        }
    }
    let ran = whole
        .sh("\"$III\" call cockpit::widgets::list --no-follow", "")
        .await;
    assert!(!ran.status.success() && !String::from_utf8_lossy(&ran.stdout).contains(&whole.id));

    let app = connect(&whole.engine.url, "ide-apple-1a2b3c4d");
    let all = call(&app, LIST, json!({})).await.unwrap();
    let there = json!([{ "widget_id": whole.id, "session_id": TALK }]);
    assert_eq!(all["widgets"], there);
    // Nor is reading it, by which `cockpit::open` knows that it is there.
    let one = json!({ "widget_id": whole.id });
    let read = call(&app, "cockpit::widgets::read", one.clone()).await;
    assert_eq!(read.unwrap()["widget_id"], whole.id.as_str());
    assert_eq!(whole.about(&whole.id)["looked_ms"], about["looked_ms"]);
    // Opened, it was looked at.
    call(&app, "cockpit::widgets::open", one).await.unwrap();
    assert_ne!(whole.about(&whole.id)["looked_ms"], about["looked_ms"]);
}

/// Prevents: a script whose own input is gone after one push, and one that
/// writes its states into a call and learns nothing of them.
#[tokio::test(flavor = "multi_thread")]
async fn a_script_pushes_from_a_shell_in_both_ways() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    let ids = "widget_id=\"$WIDGET\" session_id=\"$TALK\"";
    let once = format!(
        "while read -r step; do \"$III\" call {PUSH} {ids} line=\"step $step\" --no-follow || exit; done"
    );
    let ran = whole.sh(&once, "one\ntwo\nthree\n").await;
    let said = String::from_utf8_lossy(&ran.stdout);
    assert_eq!(said.matches("at_ms").count(), 3, "{said} {ran:?}");
    assert_eq!(whole.read().await["pushed"]["line"], "step three");
    // A state wins over what is in the input, which is not read.
    let both = format!("\"$III\" call {PUSH} {ids} line=mine --print-result");
    let ran = whole.sh(&both, "{\"line\":\"of the input\"}\n").await;
    assert!(
        String::from_utf8_lossy(&ran.stdout).contains("at_ms"),
        "{ran:?}"
    );
    assert_eq!(whole.read().await["pushed"]["line"], "mine");
    // One call for all of it.
    let many = format!("\"$III\" call {PUSH} {ids} --print-result");
    let lines = "{\"line\":\"1\",\"state\":\"running\"}\n{\"lines\":\"2\"}\n{\"progress\":{\"done\":3,\"all\":3}}\n";
    let ran = whole.sh(&many, lines).await;
    let said: Value = serde_json::from_slice(&ran.stdout).unwrap_or_else(|_| panic!("{ran:?}"));
    assert_eq!((&said["taken"], &said["refused"]), (&json!(2), &json!(1)));
    assert_eq!(
        (
            &said["first_refused"]["line"],
            &said["first_refused"]["code"]
        ),
        (&json!(2), &json!("bad_request"))
    );
    let pushed = whole.read().await["pushed"].clone();
    assert_eq!(
        (
            &pushed["line"],
            &pushed["state"],
            &pushed["progress"]["done"]
        ),
        (&json!("1"), &json!("running"), &json!(3))
    );
    // With no state and nothing to read it is a mistake, and not a push.
    let ran = whole
        .sh(&format!("\"$III\" call {PUSH} {ids} --no-follow"), "")
        .await;
    assert!(!ran.status.success());
}

/// Prevents: a turn that a push begins, and an agent that is told of each.
#[tokio::test(flavor = "multi_thread")]
async fn the_apps_hear_of_a_push_and_no_agent_does() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    let sent: Arc<Mutex<usize>> = Arc::default();
    let sends = sent.clone();
    let send = move |_: Value| {
        *sends.lock().unwrap() += 1;
        Ok::<_, Error>(json!({}))
    };
    whole
        .iii
        .register_function("harness::send", RegisterFunction::new(send));
    let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
    let hears = heard.clone();
    let hear = move |observed: Value| {
        hears.lock().unwrap().push(observed["input"].clone());
        Ok::<_, Error>(json!({}))
    };
    for target in ["app::heard", "harness::heard"] {
        whole
            .iii
            .register_function(target, RegisterFunction::new(hear.clone()));
    }
    let source = |session: &str| {
        Source::function("cockpit::widgets::on-push")
            .filters(json!({ "input.session_id": { "$eq": session } }))
    };
    let app = whole
        .iii
        .observe_with(source(TALK), "app::heard", ObserverOptions::default());
    app.ready().await.unwrap();
    let other = whole
        .iii
        .observe_with(source("s-other"), "app::heard", ObserverOptions::default());
    other.ready().await.unwrap();
    let agent = whole
        .iii
        .observe_with(source(TALK), "harness::heard", ObserverOptions::default());
    assert!(agent.ready().await.is_err());
    for done in 1..=20 {
        let said = json!({ "widget_id": whole.id, "session_id": TALK, "data": { "secret": 1 },
            "progress": { "done": done, "all": 20 } });
        whole.push(said).await.unwrap();
    }
    until("the last one", async || {
        let heard = heard.lock().unwrap();
        heard
            .last()
            .is_some_and(|last| last["pushed"]["progress"]["done"] == 20)
    })
    .await;
    let heard = heard.lock().unwrap();
    assert!(heard.len() <= 3, "{heard:?}");
    for one in heard.iter() {
        assert_eq!(
            (&one["widget_id"], &one["session_id"]),
            (&json!(whole.id), &json!(TALK))
        );
        assert!(one["now_ms"].as_i64() >= one["pushed"]["at_ms"].as_i64());
        assert_eq!(one["pushed"].get("data"), None);
    }
    assert_eq!(*sent.lock().unwrap(), 0, "no message and no turn");
}

/// The two scripts of the guide, as an agent would put its ids in them, and in a
/// folder of each one with the work they do: a round of `./bench`, which fails as
/// soon as there is a file `fail`. `round`: how long one is, in seconds.
struct Script<'a> {
    whole: &'a Whole,
    language: &'static str,
    text: String,
    round: &'static str,
    folder: TempDir,
}

impl Script<'_> {
    fn both(whole: &Whole) -> [Script<'_>; 2] {
        let bench = "#!/bin/sh\nsleep $ROUND\n[ -e fail ] && exit 3\necho >>rounds\necho 412\n";
        let counted = "#!/bin/sh\necho >>calls\nexec \"$III\" \"$@\"\n";
        [("bash", guide::BASH), ("python3", guide::PYTHON)].map(|(language, text)| {
            let folder = tempfile::tempdir().unwrap();
            for (name, text) in [("bench", bench), ("iii", counted)] {
                let file = folder.path().join(name);
                std::fs::write(&file, text).unwrap();
                std::fs::set_permissions(&file, Permissions::from_mode(0o755)).unwrap();
            }
            let text = text
                .replace("w_…", &whole.id)
                .replace("s_…", TALK)
                .replace("(iii call", "(./iii call")
                .replace("\"iii\", \"call\"", "\"./iii\", \"call\"");
            assert!(text.contains(&whole.id) && text.contains(TALK) && !text.contains('…'));
            assert!(text.contains("./iii"));
            Script {
                whole,
                language,
                text,
                round: "0.1",
                folder,
            }
        })
    }

    /// In a group of its own, to see what it leaves behind.
    async fn start(&self) -> Running {
        let _ = std::fs::remove_file(self.folder.path().join("rounds"));
        // Nothing of the one before.
        let none = json!({ "widget_id": self.whole.id, "session_id": TALK,
            "state": null, "progress": null, "line": null, "data": null });
        self.whole.push(none).await.unwrap();
        let mut command = self.whole.command(self.language, &self.text);
        command.current_dir(self.folder.path()).process_group(0);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        command.env("ROUND", self.round);
        Running(command.spawn().unwrap())
    }

    fn rounds(&self) -> usize {
        self.count("rounds")
    }

    fn count(&self, what: &str) -> usize {
        let lines = std::fs::read(self.folder.path().join(what));
        lines.map_or(0, |lines| lines.len())
    }

    fn fail(&self) {
        std::fs::write(self.folder.path().join("fail"), "").unwrap();
    }

    /// Waits until the widget has more than `done` rounds of this run.
    async fn past(&self, done: u64) {
        until("the rounds", async || {
            let pushed = self.whole.read().await["pushed"].clone();
            pushed["state"] == "running" && pushed["progress"]["done"].as_u64() > Some(done)
        })
        .await;
    }
}

struct Running(std::process::Child);

/// Of a test that fails nothing goes on either: the script is a group of its own.
impl Drop for Running {
    fn drop(&mut self) {
        if !self.left().is_empty() {
            let group = format!("-{}", self.0.id());
            let _ = Command::new("kill")
                .args(["-s", "KILL", "--", &group])
                .status();
        }
        let _ = self.0.wait();
    }
}

impl Running {
    async fn over(&mut self) -> Option<i32> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status.code();
            }
            assert!(Instant::now() < deadline, "the script goes on and on");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn signal(&self, name: &str) {
        let pid = self.0.id().to_string();
        let sent = Command::new("kill").args(["-s", name, &pid]).status();
        assert!(sent.unwrap().success());
    }

    /// What of it runs still, whoever began it.
    fn left(&self) -> Vec<String> {
        let group = self.0.id().to_string();
        let all = Command::new("ps")
            .args(["-eo", "pgid=,stat=,args="])
            .output();
        let all = String::from_utf8(all.unwrap().stdout).unwrap();
        let its = all.lines().filter(|line| {
            let mut words = line.split_whitespace();
            words.next() == Some(&group) && !words.next().unwrap_or_default().starts_with('Z')
        });
        its.map(str::to_string).collect()
    }
}

/// Prevents: work that waits for its widget, or fails with it, and a widget that
/// says `failed` of work that goes on.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_go_on_when_the_worker_starts_again() {
    let Some(mut whole) = on_an_engine().await else {
        return;
    };
    for language in 0..2 {
        let script = &mut Script::both(&whole)[language];
        script.round = "0.2";
        let mut running = script.start().await;
        script.past(3).await;
        let (folder, text) = (script.folder.path().to_path_buf(), script.language);
        let rounds = || std::fs::read(folder.join("rounds")).unwrap().len();
        drop(whole.widgets.take());
        let before = rounds();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let meanwhile = rounds() - before;
        assert!(
            meanwhile > 5,
            "{text}: {meanwhile} rounds without the worker"
        );
        whole.widgets = Some(widgets(&whole.engine.url, &whole.folder).await);
        let mut states = Vec::new();
        let again = Instant::now();
        let code = loop {
            let waits = again.elapsed() > Duration::from_secs(60);
            assert!(!waits, "{text}: the work waits for its widget");
            states.push(whole.read().await["pushed"].clone());
            if let Some(status) = running.0.try_wait().unwrap() {
                break status.code();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!((code, rounds()), (Some(0), 40), "{text}");
        assert!(states.iter().all(|one| one["state"] != "failed"), "{text}");
        let went = states.iter().filter(|one| one["state"] == "running");
        assert!(went.count() > 0, "{text}: nothing came before it was over");
        let last = whole.read().await["pushed"].clone();
        assert_eq!(last["state"], "done", "{text}");
        assert_eq!(last["progress"], json!({ "done": 40, "all": 40 }), "{text}");
        assert_eq!(last["data"]["p95"].as_array().unwrap().len(), 40, "{text}");
        assert_eq!(running.left(), [""; 0], "{text}");
    }
}

/// The engine goes in the middle of both scripts, and is back two seconds later,
/// or never. `limit`: of a call, in ms, for the half a minute of the guide.
async fn the_engine_goes(limit: &str, back: bool) {
    let one = async |language: usize| {
        let Some(mut whole) = on_an_engine().await else {
            return;
        };
        let script = &mut Script::both(&whole)[language];
        assert_eq!(script.text.matches("30000").count(), 1);
        script.text = script.text.replace("30000", limit);
        let mut running = script.start().await;
        script.past(3).await;
        let (folder, text) = (script.folder.path().to_path_buf(), script.language);
        let rounds = || std::fs::read(folder.join("rounds")).unwrap().len();
        whole.engine.stop();
        let before = rounds();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(rounds() > before + 5, "{text}: the work waits for it");
        if back {
            whole.engine.start().await;
        }
        assert_eq!((running.over().await, rounds()), (Some(0), 40), "{text}");
        if back {
            let last = whole.read().await["pushed"].clone();
            assert_eq!(last["state"], "done", "{text}");
            assert_eq!(last["progress"], json!({ "done": 40, "all": 40 }), "{text}");
        }
        until("its end", async || running.left().is_empty()).await;
    };
    tokio::join!(one(0), one(1));
}

/// Prevents: a call that waits for an engine that isn't there any more, and a
/// widget that hears nothing else of the work.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_go_on_when_the_engine_starts_again() {
    the_engine_goes("3000", true).await;
}

/// Prevents: a widget that is running for ever, for its work ended while the call
/// still waited for the engine of before.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_end_after_the_engine_started_again() {
    the_engine_goes("12000", true).await;
}

/// Prevents: work that fails with the engine, and a process of it that stays.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_end_without_an_engine() {
    the_engine_goes("12000", false).await;
}

/// Prevents: a process and a connection each second, for as long as the work goes
/// on, where a call can't but end at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_call_ever_less_when_the_widget_went() {
    let one = async |language: usize| {
        let Some(whole) = on_an_engine().await else {
            return;
        };
        let script = &mut Script::both(&whole)[language];
        script.round = "0.35";
        let (began, text) = (Instant::now(), script.language);
        let mut running = script.start().await;
        script.past(1).await;
        let gone = json!({ "widget_id": whole.id, "session_id": TALK });
        let gone = call(&whole.iii, "cockpit::widgets::remove", gone).await;
        assert_eq!(gone.unwrap()["removed"], true);
        until("the work", async || script.rounds() == 40).await;
        // One that it had, and four after 1, 2, 4 and 8 s: the fifth after 16 more.
        let (spent, calls) = (began.elapsed().as_secs(), script.count("calls"));
        assert!(
            spent >= 13 && calls > 2,
            "{text}: {calls} calls in {spent} s"
        );
        assert!(calls <= 5, "{text}: {calls} calls in {spent} s");
        // It is asleep as the work ends, which doesn't wait for it.
        let over = Instant::now();
        assert_eq!(running.over().await, Some(0), "{text}");
        assert!(over.elapsed() < Duration::from_secs(8), "{text}: {over:?}");
        until("its end", async || running.left().is_empty()).await;
    };
    tokio::join!(one(0), one(1));
}

/// Prevents: news that come later and later, though every call is well and ends
/// at its limit alone.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_call_again_soon_after_one_that_lasted() {
    let one = async |language: usize| {
        let Some(whole) = on_an_engine().await else {
            return;
        };
        let script = &mut Script::both(&whole)[language];
        script.round = "0.5";
        // A call lasts 2 s, and that is long.
        let long = ["began < 20", "began > 20"][language];
        for (of, to) in [("30000", "2000"), (long, &long.replace("20", "1"))] {
            assert_eq!(script.text.matches(of).count(), 1, "{of}");
            script.text = script.text.replace(of, to);
        }
        let mut running = script.start().await;
        until("the work", async || script.rounds() == 40).await;
        // Each 3 to 4 s. After 1, 2, 4 and 8 s there would be four in the 20.
        let (calls, text) = (script.count("calls"), script.language);
        assert!(calls >= 5, "{text}: {calls} calls");
        assert_eq!(running.over().await, Some(0), "{text}");
        let last = whole.read().await["pushed"].clone();
        assert_eq!(
            (&last["state"], &last["progress"]["done"]),
            (&json!("done"), &json!(40))
        );
    };
    tokio::join!(one(0), one(1));
}

/// Prevents: a widget that is running for ever, and one that calls done what
/// wasn't.
#[tokio::test(flavor = "multi_thread")]
async fn the_scripts_of_the_guide_say_how_they_ended() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    for script in &Script::both(&whole) {
        let text = script.language;
        // It is stopped, as by the agent: it has the time to say so.
        let mut running = script.start().await;
        script.past(1).await;
        running.signal("TERM").await;
        assert_eq!(running.over().await, Some(1), "{text}");
        let stopped = whole.read().await["pushed"].clone();
        assert_eq!(stopped["state"], "failed", "{text}");
        assert_eq!(running.left(), [""; 0], "{text}");
        // It is killed: nothing says anything any more, and nothing stays.
        let mut running = script.start().await;
        script.past(1).await;
        running.signal("KILL").await;
        assert_eq!(running.over().await, None, "{text}");
        until("its end", async || running.left().is_empty()).await;
        let killed = whole.read().await["pushed"].clone();
        assert_eq!(killed["state"], "running", "{text}");
        // The work fails: what it had, and that it failed.
        let mut running = script.start().await;
        script.past(1).await;
        script.fail();
        assert_eq!(running.over().await, Some(1), "{text}");
        let failed = whole.read().await["pushed"].clone();
        assert_eq!(failed["state"], "failed", "{text}");
        assert_eq!(failed["progress"]["done"], script.rounds(), "{text}");
        assert!(failed["line"].as_str().unwrap().contains("412"), "{failed}");
    }
}

/// Prevents: work that is slower for its widget, and a worker that keeps what
/// it can't read in time.
#[tokio::test(flavor = "multi_thread")]
async fn work_that_writes_faster_than_it_is_read_waits_for_nothing() {
    let Some(whole) = on_an_engine().await else {
        return;
    };
    let script = &Script::both(&whole)[1];
    let (widget, _) = script.text.split_once("\nsignal.signal").unwrap();
    let work = "
began = time.monotonic()
with Widget() as widget:
    for n in range(100_000):
        widget.say(line=str(n), data={'n': n})
    spent = time.monotonic() - began
print(spent)
";
    let work = format!("import signal\nsignal.alarm(60)\n{widget}{work}");
    let mut python = whole.command("python3", &work);
    python.current_dir(script.folder.path());
    let ran = tokio::task::spawn_blocking(move || python.output().unwrap());
    let ran = ran.await.unwrap();
    let spent = String::from_utf8_lossy(&ran.stdout).trim().parse::<f64>();
    assert!(spent.is_ok_and(|spent| spent < 5.0), "{ran:?}");
    assert_eq!(whole.read().await["pushed"]["data"]["n"], 99_999);

    // A script that writes into the call itself waits for it, and nothing heaps up
    // in the worker: neither in lines, nor in one that has no end.
    let worker = whole.widgets.as_ref().unwrap().id();
    let call =
        format!("\"$III\" call {PUSH} widget_id=\"$WIDGET\" session_id=\"$TALK\" --print-result");
    let before = memory(worker);
    let many = format!("seq 30000 | sed 's/.*/{{\"line\":\"&\"}}/' | {call}");
    let long = format!(
        "{{ head -c 3000000 /dev/zero | tr '\\0' x; echo; echo '{{\"line\":\"after\"}}'; }} | {call}"
    );
    for (script, taken, refused, line) in [(many, 30_000, 0, "30000"), (long, 1, 1, "after")] {
        let ran = whole.sh(&script, "").await;
        let said: Value = serde_json::from_slice(&ran.stdout).unwrap_or_else(|_| panic!("{ran:?}"));
        assert_eq!(
            (&said["taken"], &said["refused"]),
            (&json!(taken), &json!(refused))
        );
        assert_eq!(whole.read().await["pushed"]["line"], line);
    }
    let more = memory(worker).saturating_sub(before);
    assert!(more < 24 << 20, "{} KiB more", more >> 10);
}

/// The most that a process ever held, in bytes.
fn memory(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find(|line| line.starts_with("VmHWM:"));
    let held = line.unwrap().split_whitespace().nth(1).unwrap();
    held.parse::<u64>().unwrap() << 10
}
