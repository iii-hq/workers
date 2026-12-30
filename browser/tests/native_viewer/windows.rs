//! Windows that a site opens (`window.open`, `target="_blank"`): each is a tab
//! of its own beside the one that opened it, which goes on, and none is lost
//! without a word.

use iii_sdk::{Capture, RegisterFunction, Source};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// What a person's tap or an agent's click opens, by the id of the button. The
/// page counts the frames it draws, and keeps what its windows tell it.
const OPENS: &str = "<!doctype html><title>First</title><meta name=viewport content='width=device-width'>\
    <style>button,a{display:block;margin:8px;height:32px;width:200px;background:#ccc}</style>\
    <button id=popup onclick=\"w = window.open('NEXT')\">Popup</button>\
    <button id=small onclick=\"w = window.open('NEXT', 'x', 'width=300,height=200')\">Small</button>\
    <a id=link href='NEXT' target=_blank>Link</a>\
    <form action='NEXT' method=post target=_blank><button id=form>Form</button></form>\
    <button id=own onclick=\"w = window.open(''); w.document.write('<title>Written</title>hi'); w.document.close()\">Own</button>\
    <button id=later onclick=\"setTimeout(() => window.open('NEXT'), 1500)\">Later</button>\
    <button id=many onclick=\"for (let i = 0; i < 50; i++) window.open('NEXT?' + i)\">Many</button>\
    <a id=file href='NEXTfile' target=_blank>File</a>\
    <button id=report onclick=\"w = window.open(''); w.location = 'NEXTfile'\">Report</button>\
    <button id=asks onclick=\"w = window.open('NEXTasks')\">Asks</button>\
    <button id=endless onclick=\"w = window.open('OTHERendless')\">Endless</button>\
    <button id=stands onclick=\"w = window.open('BUSYstands')\">Stands</button><b id=tick></b>\
    <script>n = 0; (f = () => { tick.textContent = ++n; requestAnimationFrame(f) })();\
      told = []; onmessage = ({ data }) => told.push(data)</script>";

const NEXT: &str = "<!doctype html><title>Next</title><meta name=viewport content='width=device-width'>\
    <link rel=icon href='data:image/png;base64,AAAA'><body style='background:#cfc'>next <b id=tick></b>\
    <script>n = 0; (f = () => { tick.textContent = ++n; requestAnimationFrame(f) })();\
      opener?.postMessage('here', '*'); alone = !opener; first = navigator.userAgent</script>";

/// `NEXT` everywhere, but for `/file`, which is one, sent after `wait` ms, and
/// `/asks` and `/endless`, which ask before they are pages, `/stands`, which is
/// busy, and `/brief?20`, which closes itself after 20 ms.
fn serve_next(wait: u64) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut asked = [0u8; 4096];
                let got = stream.read(&mut asked).unwrap_or_default();
                let asked = &asked[..got];
                let file = asked.starts_with(b"GET /file");
                let (kind, body) = match file {
                    true => (
                        "application/octet-stream\r\nContent-Disposition: attachment; filename=report.bin",
                        "0123456789",
                    ),
                    false if asked.starts_with(b"GET /asks") => {
                        // No site is as fast as one on this machine.
                        std::thread::sleep(Duration::from_millis(50));
                        (
                            "text/html",
                            "<title>Asks</title><script>said = confirm('Go on?')</script>asked",
                        )
                    }
                    false if asked.starts_with(b"GET /endless") => (
                        "text/html",
                        "<title>Endless</title><script>for (;;) alert(1)</script>",
                    ),
                    false if asked.starts_with(b"GET /stands") => (
                        "text/html",
                        "<title>Stands</title><script>for (const at = Date.now(); Date.now() - at < 20000;);</script>",
                    ),
                    false if asked.starts_with(b"GET /brief") => (
                        "text/html",
                        "<title>Brief</title><script>setTimeout(() => close(), Number(location.search.slice(1)))</script>",
                    ),
                    false => ("text/html", NEXT),
                };
                if file {
                    std::thread::sleep(Duration::from_millis(wait));
                }
                let length = body.len();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                );
                let _ = stream.write_all(response.as_bytes());
            });
        }
    });
    format!("http://{addr}/")
}

struct Opening {
    client: IIIClient,
    /// The tab that opens windows.
    id: String,
    next: String,
    started: UnboundedReceiver<Value>,
    stopped: UnboundedReceiver<Value>,
}

impl Opening {
    async fn on(h: &Harness, start: Value, wait: u64) -> Self {
        let client = connect(h).await;
        let mut heard = Vec::new();
        for kind in ["started", "stopped"] {
            let (tell, events) = tokio::sync::mpsc::unbounded_channel();
            let hears = format!("iii::browser-test::{kind}");
            client.register_function(
                &hears,
                RegisterFunction::new(move |event: Value| {
                    let _ = tell.send(event["output"].clone());
                    Ok::<_, iii_sdk::errors::Error>(json!(null))
                }),
            );
            let source = format!("browser::on-session-{kind}");
            let source = Source::function(source).capture([Capture::Output]);
            let observer = client.observe(source, &hears);
            timeout(Duration::from_secs(30), observer.ready())
                .await
                .expect("observer not active in time")
                .expect("observer refused");
            std::mem::forget(observer);
            heard.push(events);
        }
        let next = serve_next(wait);
        // Sites of their own, and so processes.
        let page = OPENS
            .replace("NEXT", &next)
            .replace("OTHER", &next.replace("127.0.0.1", "localhost"))
            .replace("BUSY", &next.replace("127.0.0.1", "busy.localhost"));
        let url = serve_html(page.leak());
        let mut start = start;
        start["url"] = json!(url);
        let started = call(&client, "browser::sessions::start", start).await;
        let id = started["session_id"]
            .as_str()
            .expect("session_id")
            .to_string();
        let size = json!({ "session_id": id, "width": 412, "height": 760, "mobile": true });
        call(&client, "browser::resize", size).await;
        let (stopped, started) = (heard.pop().unwrap(), heard.pop().unwrap());
        let mut on = Self {
            client,
            id,
            next,
            started,
            stopped,
        };
        assert_eq!(on.starts().await["session_id"], on.id.as_str());
        on
    }

    async fn starts(&mut self) -> Value {
        let event = timeout(Duration::from_secs(10), self.started.recv()).await;
        event.expect("no tab started").expect("the observer went")
    }

    async fn stops(&mut self) -> Value {
        let event = timeout(Duration::from_secs(10), self.stopped.recv()).await;
        event.expect("no tab stopped").expect("the observer went")
    }

    /// The middle of a button.
    async fn at(&self, button: &str) -> Value {
        let find = format!(
            "(({{ x, y, width, height }}) => [x + width / 2, y + height / 2])({button}.getBoundingClientRect())"
        );
        evaluate(&self.client, &self.id, &find).await
    }

    async fn tap(&self, button: &str) {
        let at = self.at(button).await;
        let tap = json!({ "session_id": self.id, "action": "click", "x": at[0], "y": at[1], "ghost_cursor": false });
        call(&self.client, "browser::act", tap).await;
    }

    async fn click(&self, button: &str) -> Value {
        let at = self.at(button).await;
        let click = json!({ "session_id": self.id, "action": "click", "x": at[0], "y": at[1] });
        call(&self.client, "browser::act", click).await
    }

    async fn list(&self) -> Vec<Value> {
        let list = call(&self.client, "browser::sessions::list", json!({})).await;
        list["sessions"].as_array().expect("sessions").clone()
    }

    /// The name of the `n`th download of the tab, once it is whole and there.
    async fn file(&self, n: usize) -> String {
        let start = Instant::now();
        loop {
            let list = json!({ "session_id": self.id });
            let list = call(&self.client, "browser::downloads::list", list).await;
            let files = list["downloads"].as_array().unwrap();
            if files.len() == n && files[0]["state"] == "completed" {
                let get = json!({ "session_id": self.id, "guid": files[0]["guid"] });
                let file = call(&self.client, "browser::download", get).await;
                assert_eq!(file["size_bytes"], 10, "{file}");
                return file["file_name"].as_str().unwrap().to_string();
            }
            assert!(start.elapsed() < Duration::from_secs(8), "{list}");
            sleep(Duration::from_millis(50)).await;
        }
    }

    async fn stop(&mut self, id: &str) {
        let stop = json!({ "session_id": id });
        call(&self.client, "browser::sessions::stop", stop).await;
        assert_eq!(self.stops().await["session_id"], id);
    }

    /// Frames that a page draws in half a second.
    async fn draws(&self, id: &str) -> u64 {
        let count =
            "new Promise((done) => { const from = n; setTimeout(() => done(n - from), 500) })";
        evaluate(&self.client, id, count).await.as_u64().unwrap()
    }
}

/// Every way a page has to open one. The new tab is the very page, a phone of
/// the same size, below the one that opened it, and both are drawn.
#[tokio::test]
async fn a_window_is_a_tab_beside_the_one_that_opened_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    let last = open(&on.client, &on.next).await;
    on.starts().await;
    for (button, title, tells) in [
        ("popup", "Next", true),
        ("small", "Next", true),
        ("link", "Next", false),
        ("form", "Next", false),
        ("own", "Written", false),
    ] {
        on.tap(button).await;
        let tab = on.starts().await;
        assert_eq!(
            (&tab["opener"], &tab["by"], &tab["preview"]),
            (&json!(on.id), &json!("person"), &json!(false)),
            "{button}: {tab}"
        );
        let id = tab["session_id"].as_str().unwrap().to_string();
        // What a page writes itself has its own address.
        let written = button == "own";
        assert_eq!(tab["url"] == on.next.as_str(), !written, "{button}: {tab}");
        let list = on.list().await;
        let ids: Vec<&str> = list
            .iter()
            .map(|tab| tab["session_id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [&on.id, &id, &last], "{button}");
        assert_eq!(
            (&list[1]["opener"], &list[1]["title"], &list[1]["active"]),
            (&json!(on.id), &json!(title), &json!(true)),
            "{button}: {}",
            list[1]
        );
        if !written {
            wait_for(&on.client, &id, "document.readyState === 'complete'").await;
            let phone =
                "[innerWidth, navigator.maxTouchPoints > 1, /Android/.test(navigator.userAgent)]";
            let phone = evaluate(&on.client, &id, phone).await;
            assert_eq!(phone, json!([412, true, true]), "{button}");
            // It asked for its page before it was one, and gave no other name.
            let first = evaluate(&on.client, &id, "first").await;
            assert!(first.as_str().unwrap().contains(" Chrome/"), "{first}");
            assert_eq!(evaluate(&on.client, &id, "alone").await, !tells, "{button}");
            let told = evaluate(&on.client, &on.id, "told.splice(0)").await;
            assert_eq!(
                told,
                if tells { json!(["here"]) } else { json!([]) },
                "{button}"
            );
            let (first, second) = tokio::join!(on.draws(&on.id), on.draws(&id));
            assert!(first > 5 && second > 5, "{button}: {first} {second}");
        }
        on.stop(&id).await;
    }

    // One that closes itself says so, and one that the page opens on its own,
    // long after the tap, is nobody's.
    on.tap("popup").await;
    let tab = on.starts().await;
    evaluate(&on.client, &on.id, "w.close()").await;
    let closed = on.stops().await;
    assert_eq!(
        (&closed["session_id"], &closed["reason"]),
        (&tab["session_id"], &json!("closed"))
    );
    on.tap("later").await;
    let tab = on.starts().await;
    assert_eq!(tab["by"], "page", "{tab}");
    // It outlives the tab that opened it.
    let first = on.id.clone();
    on.stop(&first).await;
    let list = on.list().await;
    assert_eq!(list.len(), 2);
    assert!(list[0].get("opener").is_none(), "{}", list[0]);
    let id = list[0]["session_id"].as_str().unwrap().to_string();
    assert_eq!(evaluate(&on.client, &id, "document.title").await, "Next");
    on.client.shutdown_async().await;
}

/// An agent reads in the answer of its act where to go on. What was a file
/// leaves no tab behind, and is a download of the tab it was asked for in.
#[tokio::test]
async fn an_agent_hears_what_its_act_opened() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    for (wait, opens) in [(0, "file"), (0, "report"), (1_200, "file"), (4_000, "file")] {
        let mut on = Opening::on(&h, json!({}), wait).await;
        let act = on.click("link").await;
        let tab = on.starts().await;
        assert_eq!(
            (&tab["by"], &tab["preview"]),
            (&json!("agent"), &json!(true))
        );
        let want = json!([{ "session_id": tab["session_id"], "url": on.next }]);
        assert_eq!(act["opened"], want, "{act}");
        let detail = act["detail"].as_str().unwrap();
        let id = tab["session_id"].as_str().unwrap();
        assert!(detail.contains(id), "{detail}");

        let act = on.click(opens).await;
        let detail = act["detail"].as_str().unwrap();
        let slow = detail.contains("has not answered yet");
        assert_eq!(slow, wait > 3_000, "{detail}");
        assert_eq!(on.file(1).await, "report.bin", "{opens} {wait}");
        // Chromium leaves one open that the page opened with nothing in it.
        let stays = opens == "report";
        assert_eq!(act.get("opened").is_some(), stays, "{opens}: {act}");
        let tabs = on.list().await.len();
        assert_eq!(tabs, 2 + usize::from(stays), "{opens}");

        // A window that closes takes no download from the others.
        let id = id.to_string();
        on.stop(&id).await;
        on.click("file").await;
        assert_eq!(on.file(2).await, "report.bin");
        for tab in on.list().await {
            on.stop(tab["session_id"].as_str().unwrap()).await;
        }
        on.client.shutdown_async().await;
    }
}

/// A page that opens fifty gets the one it was tapped for and ten of its own.
/// Those that open windows themselves count with it.
#[tokio::test]
async fn a_page_cannot_flood_the_browser_with_tabs() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    let act = on.click("many").await;
    let mut by = Vec::new();
    for _ in 0..11 {
        by.push(on.starts().await["by"].as_str().unwrap().to_string());
    }
    assert_eq!(by.iter().filter(|by| *by == "agent").count(), 1, "{by:?}");
    // On a slow machine some come after the act.
    let next = json!({ "session_id": on.id, "action": "scroll", "delta_y": 10 });
    let next = call(&on.client, "browser::act", next).await;
    let opened = [&act, &next].map(|act| act["opened"].as_array().cloned());
    let opened = opened.into_iter().flatten().flatten();
    let (refused, tabs): (Vec<_>, Vec<_>) = opened.partition(|w| w["refused"].is_string());
    assert_eq!(tabs.len(), 11, "{act} {next}");
    let why = refused[0]["refused"].as_str().unwrap();
    assert!(why.contains("at most 10 windows"), "{why}");
    let times = refused.iter().map(|w| w["times"].as_u64().unwrap_or(1));
    assert_eq!(times.sum::<u64>(), 39, "{act} {next}");
    let list = on.list().await;
    assert_eq!(list.len(), 12, "{list:?}");
    // Not one page is left that is no tab.
    let awake = list[1..].iter().filter(|tab| tab["active"] == true).count();
    let start = Instant::now();
    loop {
        let pages = open_pages(&h).await;
        let is_theirs = |page: &&Value| page["url"].as_str().unwrap().contains(&on.next);
        let theirs = pages.iter().filter(is_theirs).count();
        if theirs == awake {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{theirs} {awake}");
        sleep(Duration::from_millis(50)).await;
    }

    // A window's own windows are counted with the rest.
    let window = list.iter().rev().find(|tab| tab["active"] == true).unwrap();
    let from = json!({ "session_id": window["session_id"], "expression": format!("setTimeout(() => window.open('{}'), 1500)", on.next) });
    call(&on.client, "browser::evaluate", from).await;
    sleep(Duration::from_millis(2500)).await;
    assert_eq!(on.list().await.len(), 12);
    // An act opens one more all the same.
    let act = on.click("link").await;
    assert!(
        act["opened"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["session_id"].is_string()),
        "{act}"
    );
    on.client.shutdown_async().await;
}

/// The tab that opened a window is there for it, whatever the limit of tabs
/// and however long nobody looked at it.
#[tokio::test]
async fn the_tab_that_opened_a_window_stays_awake_for_it() {
    let Some(h) = boot("  max_sessions: 1\n  inactive_after_ms: 2500\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    on.tap("popup").await;
    let tab = on.starts().await;
    let id = tab["session_id"].as_str().unwrap().to_string();
    let viewer = json!({ "session_id": id, "viewer_id": "phone", "lease_ms": 60_000 });
    call(&on.client, "browser::screencast::start", viewer).await;
    sleep(Duration::from_secs(5)).await;
    let awake: Vec<Value> = on
        .list()
        .await
        .iter()
        .map(|tab| tab["active"].clone())
        .collect();
    assert_eq!(awake, [true, true]);
    evaluate(&on.client, &id, "opener.postMessage('done', '*'), close()").await;
    assert_eq!(on.stops().await["reason"], "closed");
    let told = evaluate(&on.client, &on.id, "told").await;
    assert_eq!(told, json!(["here", "done"]));
    // Then it sleeps in its time.
    let start = Instant::now();
    while on.list().await[0]["active"] == true {
        assert!(start.elapsed() < Duration::from_secs(10));
        sleep(Duration::from_millis(200)).await;
    }
    on.client.shutdown_async().await;
}

/// Once a window came, or came to nothing, nobody looks at it or at the tab
/// that opened it, and both sleep in their time.
#[tokio::test]
async fn a_window_on_its_way_keeps_no_tab_awake_after() {
    let Some(h) = boot("  inactive_after_ms: 2500\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 4_000).await;
    on.opens("", 0).await;
    on.starts().await;
    let sleep_all = async |on: &Opening, tabs: usize| {
        let start = Instant::now();
        loop {
            let list = on.list().await;
            assert_eq!(list.len(), tabs, "{list:?}");
            if list.iter().all(|tab| tab["active"] == false) {
                return start.elapsed();
            }
            let waited = start.elapsed() < Duration::from_secs(12);
            assert!(waited, "awake: {list:?}");
            sleep(Duration::from_millis(100)).await;
        }
    };
    // One after the other.
    sleep_all(&on, 2).await;
    // A file, which its site gives after the time that the tab has.
    on.opens("file", 0).await;
    let took = sleep_all(&on, 2).await;
    assert!(took > Duration::from_secs(3), "{took:?}");
    on.client.shutdown_async().await;
}

/// A window of an incognito tab is as private, shares its cookies, and keeps
/// them when that tab closes first.
#[tokio::test]
async fn a_window_of_an_incognito_tab_is_incognito() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let private = json!({ "incognito": true, "ttl_ms": 600_000 });
    let mut on = Opening::on(&h, private, 0).await;
    evaluate(&on.client, &on.id, "document.cookie = 'who=ana'").await;
    on.tap("popup").await;
    let tab = on.starts().await;
    let id = tab["session_id"].as_str().unwrap().to_string();
    let list = on.list().await;
    assert_eq!(list[1]["incognito"], true);
    let left = list[1]["ttl_ms"].as_u64().unwrap();
    assert!((500_000..600_000).contains(&left), "{left}");
    // The same host, on another port.
    assert_eq!(
        evaluate(&on.client, &id, "document.cookie").await,
        "who=ana"
    );
    let first = on.id.clone();
    on.stop(&first).await;
    assert_eq!(
        evaluate(&on.client, &id, "document.cookie").await,
        "who=ana"
    );
    on.stop(&id).await;
    on.client.shutdown_async().await;
}

/// The operator's rules hold for windows. The first request of one is out
/// before the worker has it: its page closes, and the act says why.
#[tokio::test]
async fn a_window_of_a_forbidden_site_closes_and_is_told() {
    let rules = "  origin_policies:\n    localhost:\n      access: deny\n";
    let Some(h) = boot(rules).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    let far = on.next.replace("127.0.0.1", "localhost");
    let point = format!("link.href = '{far}'");
    evaluate(&on.client, &on.id, &point).await;
    let act = on.click("link").await;
    let opened = &act["opened"][0];
    assert_eq!(
        (&opened["url"], opened.get("session_id")),
        (&json!(far), None),
        "{act}"
    );
    let why = opened["refused"].as_str().unwrap();
    assert!(why.contains("is denied by origin_policies"), "{why}");
    assert_eq!(on.list().await.len(), 1);
    // One that goes there later is held to them like any tab.
    let act = on.click("popup").await;
    let id = act["opened"][0]["session_id"].as_str().unwrap().to_string();
    on.starts().await;
    evaluate(&on.client, &on.id, &format!("w.location = '{far}'")).await;
    sleep(Duration::from_millis(700)).await;
    assert_ne!(evaluate(&on.client, &id, "document.title").await, "Next");
    on.client.shutdown_async().await;
}

/// A finger over the video opens one. The phone goes on with it by video, and
/// the capture of the tab it came from goes on as well, for whoever watches.
#[tokio::test]
async fn a_window_has_video_beside_the_tab_that_opened_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    let first = open(&on.client, &serve_html(STATIC_PAGE)).await;
    let viewer = json!({ "session_id": on.id, "viewer_id": "phone", "scale": 1 });
    watch(&on.client, &first, &viewer).await;
    wait_for(&on.client, &first, "window.ch?.readyState === 'open'").await;
    let second = open(&on.client, &serve_html(STATIC_PAGE)).await;
    for _ in 0..2 {
        on.starts().await;
    }
    for button in ["link", "small"] {
        let at = on.at(button).await;
        let tap = format!(
            "send('s', [[1, {}, {}]], 0); await wait(40); send('e', [], 40)",
            at[0], at[1]
        );
        move_fingers(&on.client, &first, &tap).await;
        let tab = on.starts().await;
        assert_eq!(tab["by"], "person", "{button}: {tab}");
        let id = tab["session_id"].as_str().unwrap().to_string();
        let viewer = json!({ "session_id": id, "viewer_id": "phone", "scale": 1 });
        evaluate(
            &on.client,
            &second,
            "window.pc?.close(); window.frames = 0; true",
        )
        .await;
        watch(&on.client, &second, &viewer).await;
        for watcher in [&first, &second] {
            evaluate(&on.client, watcher, "window.frames = 0; true").await;
            wait_for(&on.client, watcher, "window.frames > 5").await;
        }
        wait_for(&on.client, &second, "window.wide === 412").await;
        for tab in [&on.id, &id] {
            let shot = json!({ "session_id": tab, "ghost_cursor": false });
            let shot = call(&on.client, "browser::screenshot", shot).await;
            assert!(shot.to_string().len() > 1000, "{button}");
        }
        on.stop(&id).await;
        evaluate(&on.client, &first, "window.frames = 0; true").await;
        wait_for(&on.client, &first, "window.frames > 5").await;
    }
    on.client.shutdown_async().await;
}

/// A window whose page asks before it is one is a tab all the same: nobody can
/// be there yet, so it hears what a page with nobody there does.
#[tokio::test]
async fn a_window_that_asks_at_once_is_a_tab_all_the_same() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    for _ in 0..4 {
        on.tap("asks").await;
        let tab = on.starts().await;
        let id = tab["session_id"].as_str().unwrap().to_string();
        wait_for(&on.client, &id, "document.readyState === 'complete'").await;
        assert_eq!(evaluate(&on.client, &id, "said").await, false);
        // Who acts there next hears of it.
        let act = json!({ "session_id": id, "action": "scroll", "delta_y": 10 });
        let act = call(&on.client, "browser::act", act).await;
        let asked = json!({ "kind": "confirm", "message": "Go on?", "answered": { "ok": false } });
        assert_eq!(act["asked"], json!([asked]));
        on.stop(&id).await;
    }
    // One that says nothing is closed after a while, one that never ends to ask
    // at once, and the page that opened them goes on.
    let refused = |act: &Value, why: &str| {
        let mut opened = act["opened"][0].clone();
        opened["url"] = json!("");
        assert_eq!(opened, json!({ "url": "", "refused": why }), "{act}");
    };
    let act = on.click("stands").await;
    let detail = act["detail"].as_str().unwrap();
    assert!(detail.contains("has not answered yet"), "{act}");
    sleep(Duration::from_secs(8)).await;
    let act = json!({ "session_id": on.id, "action": "scroll", "delta_y": 10 });
    let act = call(&on.client, "browser::act", act).await;
    refused(&act, "it stands still, maybe at a question");
    let act = on.click("endless").await;
    refused(&act, "it asks one thing after another");
    assert_eq!(on.list().await.len(), 1);
    assert!(on.draws(&on.id).await > 5);
    on.client.shutdown_async().await;
}

impl Opening {
    /// Open a window at `path` of the next site, `after` ms from now.
    async fn opens(&self, path: &str, after: u32) {
        let open = format!(
            "setTimeout(() => window.open('{}{path}'), {after}); true",
            self.next
        );
        evaluate(&self.client, &self.id, &open).await;
    }

    /// The tabs but for the first, once every page of a window is one of them.
    async fn windows(&self, h: &Harness) -> Vec<Value> {
        let start = Instant::now();
        loop {
            let pages = open_pages(h).await;
            let of_them = |page: &&Value| page["url"].as_str().unwrap().contains(&self.next);
            let pages = pages.iter().filter(of_them).count();
            let mut tabs = self.list().await;
            tabs.retain(|tab| tab["session_id"] != self.id.as_str());
            if tabs.len() == pages {
                return tabs;
            }
            let waited = start.elapsed() < Duration::from_secs(5);
            assert!(waited, "{pages} pages, and the tabs {tabs:?}");
            sleep(Duration::from_millis(50)).await;
        }
    }

    /// What was told of windows until now: each that stopped had started before.
    async fn told(&mut self) -> (Vec<String>, Vec<String>) {
        sleep(Duration::from_millis(300)).await;
        let all = |events: &mut UnboundedReceiver<Value>| {
            let events = std::iter::from_fn(|| events.try_recv().ok());
            let told = |event: Value| {
                let id = event["session_id"].as_str().unwrap().to_string();
                (id, event["timestamp"].as_i64().unwrap())
            };
            events.map(told).collect::<Vec<_>>()
        };
        let (started, stopped) = (all(&mut self.started), all(&mut self.stopped));
        for (id, at) in &stopped {
            let start = started.iter().find(|(other, _)| other == id);
            let (_, start) = start.unwrap_or_else(|| panic!("{id} never started: {started:?}"));
            assert!(start <= at, "{id} started {start}, and stopped {at}");
        }
        let ids = |told: Vec<(String, i64)>| told.into_iter().map(|(id, _)| id).collect();
        (ids(started), ids(stopped))
    }
}

/// A window that closes itself while it becomes a tab was one before it ended,
/// or nobody hears of it.
#[tokio::test]
async fn a_window_that_closes_at_once_starts_before_it_stops() {
    let Some(h) = boot("  max_sessions: 40\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    // About as long as it takes to be one, however busy the machine is.
    for n in 0..60 {
        on.opens(&format!("brief?{}", n * 10), 0).await;
        if n % 6 == 5 {
            sleep(Duration::from_millis(300)).await;
        }
    }
    let start = Instant::now();
    while !on.windows(&h).await.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(5), "one stays");
        sleep(Duration::from_millis(50)).await;
    }
    let (mut started, mut stopped) = on.told().await;
    started.sort();
    stopped.sort();
    assert_eq!(started, stopped);
    // One that goes holds up none of those that come after it.
    assert!(started.len() > 20, "{} became tabs", started.len());
    on.client.shutdown_async().await;
}

/// Whoever closes a tab as soon as they can know of it closes its page.
#[tokio::test]
async fn a_window_closed_as_it_comes_leaves_no_page() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let mut on = Opening::on(&h, json!({}), 0).await;
    for _ in 0..12 {
        on.opens("", 0).await;
        let start = Instant::now();
        let id = loop {
            assert!(start.elapsed() < Duration::from_secs(5), "no window");
            if let Some(tab) = on.list().await.get(1) {
                break tab["session_id"].clone();
            }
        };
        let stop = json!({ "session_id": id });
        call(&on.client, "browser::sessions::stop", stop).await;
        assert!(on.windows(&h).await.is_empty());
    }
    let (started, stopped) = on.told().await;
    assert_eq!((started.len(), &started), (12, &stopped));
    on.client.shutdown_async().await;
}

/// A browser that goes while a window becomes a tab leaves none that is awake
/// and has no page.
#[cfg(unix)]
#[tokio::test]
async fn a_browser_that_goes_leaves_no_window_awake() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let on = Opening::on(&h, json!({}), 0).await;
    for after in [30, 50, 70, 90, 110] {
        on.opens("", 0).await;
        sleep(Duration::from_millis(after)).await;
        // `<host>-<pid>`
        let lock = h.data_dir.join("data/browser/profile/SingletonLock");
        let lock = std::fs::read_link(lock).expect("the browser's lock");
        let pid = lock.to_str().unwrap().rsplit('-').next().unwrap().parse();
        // SAFETY: plain libc call on the Chromium that the worker above started.
        unsafe { libc::kill(pid.expect("a pid"), libc::SIGKILL) };
        let start = Instant::now();
        while on.list().await[0]["active"] == true {
            assert!(start.elapsed() < Duration::from_secs(10), "still there");
            sleep(Duration::from_millis(50)).await;
        }
        sleep(Duration::from_millis(500)).await;
        for tab in on.list().await {
            assert_eq!(tab["active"], false, "{after} ms: {tab}");
        }
        // It wakes in a browser of its own.
        wait_for(&on.client, &on.id, "document.readyState === 'complete'").await;
    }
    on.client.shutdown_async().await;
}
