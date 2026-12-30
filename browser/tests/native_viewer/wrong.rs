//! What went wrong on a page (`browser::wrong::read`, `detail`, and `wrong` in
//! a tab's row and event): each thing once, none that nobody has to know of, and
//! only of the page that the tab shows.

use std::sync::{Arc, Mutex};

use iii_sdk::{Capture, RegisterFunction, Source};

use super::*;

const SHOP: &str = "<!doctype html><title>Shop</title>\
    <meta name=viewport content='width=device-width'><link rel=icon href='OTHER/icon.png'>\
    <img src=/mug.png>\
    <script src=/app.js?v=3></script>";

/// Each line is one of the things the test looks for.
const APP: &str = "const later = (f) => setTimeout(f, 0);
fetch('/api/orders?who=1').then(() => fetch('/api/orders?who=2'));
fetch('GONE/a').catch(() => {});
fetch('OTHER/b').catch(() => {});
const stop = new AbortController(); fetch('/slow', stop).catch(() => {}); later(() => stop.abort());
later(() => { throw new TypeError('no table\\nhere') });
console.error('Cannot show %s', 'orders');
console.warn('careful');
const late = Promise.reject(Error('caught late')); setTimeout(() => late.catch(() => {}), 200);
";

/// A server with these pages on every host of this machine. A 500 takes 300 ms
/// to come, and `/slow` doesn't.
fn serve_shop() -> String {
    let gone = {
        let nobody = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        format!("http://{}", nobody.local_addr().expect("local addr"))
    };
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let other = format!("http://localhost:{}", addr.port());
    // An icon that the page has, and this worker may not read.
    let shop = SHOP.replace("OTHER", &other);
    let app = APP.replace("GONE", &gone).replace("OTHER", &other);
    let orders = format!("{{\"error\":\"{}\"}}", "é".repeat(3_000));
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let (shop, app, orders) = (shop.clone(), app.clone(), orders.clone());
            std::thread::spawn(move || {
                let mut asked = [0u8; 4096];
                let got = stream.read(&mut asked).unwrap_or_default();
                let asked = String::from_utf8_lossy(&asked[..got]).to_string();
                let path = asked.split(['?', ' ']).nth(1).unwrap_or_default();
                let (status, kind, body): (u16, &str, Vec<u8>) = match path {
                    "/" => (200, "text/html", shop.into()),
                    "/plain" => (200, "text/html", "<title>Plain</title>".into()),
                    "/app.js" => (200, "text/javascript", app.into()),
                    "/api/orders" => (500, "application/json", orders.into()),
                    "/mug.png" => (404, "image/png", b"\x89PNG\0\xff".to_vec()),
                    "/broken" => (502, "text/html", "<h1>Bad gateway</h1>".into()),
                    "/b" | "/icon.png" => (200, "text/plain", "b".into()),
                    "/slow" => {
                        std::thread::sleep(Duration::from_secs(30));
                        return;
                    }
                    _ => (404, "text/plain", "nothing here".into()),
                };
                if status == 500 {
                    std::thread::sleep(Duration::from_millis(300));
                }
                let head = format!(
                    "HTTP/1.1 {status} Whatever\r\nContent-Type: {kind}; charset=utf-8\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            });
        }
    });
    format!("http://{addr}")
}

async fn wrongs(client: &IIIClient, id: &str) -> Vec<Value> {
    let read = call(client, "browser::wrong::read", json!({ "session_id": id })).await;
    read["entries"].as_array().expect("entries").clone()
}

/// Reads until there are so many, and once more after a while: no more came.
async fn wrongs_are(client: &IIIClient, id: &str, many: usize) -> Vec<Value> {
    let by = Instant::now() + Duration::from_secs(10);
    let mut rows = wrongs(client, id).await;
    while rows.len() < many && Instant::now() < by {
        sleep(Duration::from_millis(100)).await;
        rows = wrongs(client, id).await;
    }
    sleep(Duration::from_millis(1_200)).await;
    rows = wrongs(client, id).await;
    assert_eq!(rows.len(), many, "{rows:#?}");
    rows
}

async fn detail(client: &IIIClient, id: &str, row: &Value) -> Value {
    let ask = json!({ "session_id": id, "id": row["id"] });
    call(client, "browser::wrong::detail", ask).await
}

async fn tab_row(client: &IIIClient, id: &str) -> Value {
    let list = call(client, "browser::sessions::list", json!({})).await;
    let rows = list["sessions"].as_array().expect("sessions").clone();
    let row = rows.into_iter().find(|row| row["session_id"] == id);
    row.expect("the tab is listed")
}

fn find<'a>(rows: &'a [Value], kind: &str, path: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["kind"] == kind && row["path"] == path)
        .unwrap_or_else(|| panic!("no {kind} of {path} in {rows:#?}"))
}

#[tokio::test]
async fn what_went_wrong_on_a_page_is_told_once_for_each_thing() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let told = Arc::new(Mutex::new(Vec::<Value>::new()));
    let hears = told.clone();
    client.register_function(
        "iii::browser-test::updated",
        RegisterFunction::new(move |event: Value| {
            hears.lock().unwrap().push(event["output"].clone());
            Ok::<_, iii_sdk::errors::Error>(json!(null))
        }),
    );
    let source = Source::function("browser::on-session-updated").capture([Capture::Output]);
    let observer = client.observe(source, "iii::browser-test::updated");
    timeout(Duration::from_secs(30), observer.ready())
        .await
        .expect("observer not active in time")
        .expect("observer refused");

    let shop = serve_shop();
    let id = open(&client, &format!("{shop}/")).await;
    let rows = wrongs_are(&client, &id, 6).await;

    let orders = find(&rows, "answered", "/api/orders");
    assert_eq!(
        (&orders["status"], &orders["times"], &orders["of"]),
        (&json!(500), &json!(2), &json!("data"))
    );
    assert_eq!(orders["method"], "GET");
    assert_eq!(format!("http://{}", orders["host"].as_str().unwrap()), shop);
    let took = orders["took_ms"].as_u64().expect("took_ms");
    assert!((300..3_000).contains(&took), "{took} ms");
    assert!(orders["last"].as_i64() > orders["first"].as_i64());
    let mug = find(&rows, "answered", "/mug.png");
    assert_eq!(
        (&mug["status"], &mug["of"]),
        (&json!(404), &json!("picture"))
    );
    let gone = find(&rows, "unreachable", "/a");
    assert_eq!(gone["error"], "ERR_CONNECTION_REFUSED");
    let threw = find(&rows, "threw", "/app.js");
    assert_eq!(
        (&threw["line"], &threw["secret_text"]),
        (&json!(6), &json!("TypeError: no table"))
    );
    let logged = find(&rows, "logged", "/app.js");
    assert_eq!(
        (&logged["line"], &logged["secret_text"]),
        (&json!(7), &json!("Cannot show orders"))
    );
    let refused = find(&rows, "logged", "/");
    let line = refused["secret_text"].as_str().unwrap();
    assert!(line.starts_with("Access to fetch at"), "{line}");

    let full = detail(&client, &id, orders).await;
    assert_eq!(full["kept"], true);
    assert_eq!(full["secret_url"], format!("{shop}/api/orders?who=2"));
    let answer = full["secret_answer"].as_str().unwrap();
    assert!(answer.starts_with("{\"error\":\"éé"), "{answer}");
    assert_eq!(
        (answer.chars().count(), &full["cut"]),
        (2_000, &json!(true))
    );
    let full = detail(&client, &id, mug).await;
    assert_eq!(full["kept"], true);
    assert_eq!(full.get("secret_answer"), None, "no text: {full}");
    let full = detail(&client, &id, gone).await;
    assert_eq!(
        (&full["kept"], &full["error"]),
        (&json!(true), &gone["error"])
    );
    let full = detail(&client, &id, threw).await;
    let stack = full["secret_stack"].as_str().unwrap();
    assert!(stack.starts_with("TypeError: no table\nhere\n"), "{stack}");
    assert!(stack.contains("/app.js?v=3:6:"), "{stack}");

    assert_eq!(tab_row(&client, &id).await["wrong"], 6);
    let told = told.lock().unwrap().clone();
    let of_tab: Vec<_> = told
        .iter()
        .filter(|event| event["session_id"] == *id)
        .collect();
    assert_eq!(of_tab.last().unwrap()["wrong"], 6, "{of_tab:?}");
    // The page's title, and what came in its first second and in the next.
    assert!(of_tab.len() <= 6, "{of_tab:#?}");
}

#[tokio::test]
async fn what_went_wrong_is_of_the_page_a_tab_shows() {
    let Some(h) = boot("  inactive_after_ms: 4000\n").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let shop = serve_shop();
    let id = open(&client, &format!("{shop}/")).await;
    let first = wrongs_are(&client, &id, 6).await;
    // A step of a single-page app is no new page.
    evaluate(&client, &id, "history.pushState({}, '', '/step')").await;
    assert_eq!(wrongs(&client, &id).await, first);

    let go = |path: &str| json!({ "session_id": id, "url": format!("{shop}{path}") });
    call(&client, "browser::navigate", go("/broken")).await;
    let rows = wrongs_are(&client, &id, 1).await;
    let broken = find(&rows, "answered", "/broken");
    assert_eq!(
        (&broken["of"], &broken["status"]),
        (&json!("page"), &json!(502))
    );
    let full = detail(&client, &id, broken).await;
    assert_eq!(full["secret_answer"], "<h1>Bad gateway</h1>");
    let before = detail(&client, &id, &first[0]).await;
    assert_eq!(before, json!({ "kept": false }), "of the page before");
    // Nobody there: Chromium shows a page of its own, whose request it was.
    let gone = {
        let nobody = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        format!("http://{}/", nobody.local_addr().expect("local addr"))
    };
    let leave = format!("setTimeout(() => location = '{gone}', 0), 1");
    evaluate(&client, &id, &leave).await;
    let by = Instant::now() + Duration::from_secs(10);
    let nobody = loop {
        match &wrongs(&client, &id).await[..] {
            [row] if row["kind"] == "unreachable" => break row.clone(),
            rows => assert!(Instant::now() < by, "{rows:#?}"),
        }
        sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(
        (&nobody["of"], &nobody["error"]),
        (&json!("page"), &json!("ERR_CONNECTION_REFUSED"))
    );
    call(&client, "browser::navigate", go("/plain")).await;
    wrongs_are(&client, &id, 0).await;
    assert_eq!(tab_row(&client, &id).await["wrong"], 0);

    // Back on the first one, as it was or loaded again.
    call(&client, "browser::navigate", go("/")).await;
    wrongs_are(&client, &id, 6).await;

    // Reading keeps no tab awake, and one asleep stays asleep.
    let by = Instant::now() + Duration::from_secs(15);
    while tab_row(&client, &id).await["active"] == true {
        assert!(Instant::now() < by, "the tab doesn't sleep");
        wrongs(&client, &id).await;
        sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(wrongs(&client, &id).await, Vec::<Value>::new());
    assert_eq!(detail(&client, &id, &first[0]).await["kept"], false);
    let row = tab_row(&client, &id).await;
    assert_eq!((&row["active"], &row["wrong"]), (&json!(false), &json!(0)));
    // What it opens when it is used again is a new page.
    evaluate(&client, &id, "1").await;
    let again = wrongs_are(&client, &id, 6).await;
    let is_new = |row: &Value| first.iter().all(|old| old["id"] != row["id"]);
    assert!(again.iter().all(is_new));
}

#[tokio::test]
async fn a_page_that_comes_back_has_what_went_wrong_on_it() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let shop = serve_shop();
    let id = open(&client, &format!("{shop}/")).await;
    let first = wrongs_are(&client, &id, 6).await;
    evaluate(&client, &id, "kept = true").await;
    let next = json!({ "session_id": id, "url": format!("{shop}/plain") });
    call(&client, "browser::navigate", next).await;
    wrongs_are(&client, &id, 0).await;
    let back = json!({ "session_id": id, "action": "back" });
    call(&client, "browser::history", back).await;
    let rows = wrongs_are(&client, &id, 6).await;
    let was_kept = evaluate(&client, &id, "typeof kept !== 'undefined'").await;
    eprintln!("the page was kept: {was_kept}");
    if was_kept == true {
        assert_eq!(
            rows, first,
            "Chromium says its errors again: none counts twice"
        );
    }
}

/// What a page says before anything else, and a frame of its own site; one of
/// another site has a process of its own, which isn't heard.
#[tokio::test]
async fn a_frame_is_heard_when_it_is_of_the_pages_own_site() {
    let Some(h) = boot("").await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let says = |name: &str| &*format!("<script>throw Error('{name}')</script>").leak();
    let near = serve_html(says("near"));
    let far = serve_html(says("far")).replace("127.0.0.1", "localhost");
    let loaded = "<script>onload = () => document.title = 'loaded'</script>";
    let own = says("own");
    let page = format!("{own}<iframe src='{near}'></iframe><iframe src='{far}'></iframe>{loaded}");
    let id = open(&client, &serve_html(page.leak())).await;
    wait_for(&client, &id, "document.title == 'loaded'").await;
    let rows = wrongs_are(&client, &id, 2).await;
    let said: Vec<_> = rows.iter().map(|row| &row["secret_text"]).collect();
    assert_eq!(said, ["Error: near", "Error: own"]);
    client.shutdown_async().await;
}

#[tokio::test]
async fn what_an_operator_forbids_is_not_wrong() {
    let shop = serve_shop();
    let denied = shop.replace("127.0.0.1", "localhost");
    let seed = format!("  origin_policies:\n    \"{denied}\":\n      access: deny\n");
    let Some(h) = boot(&seed).await else {
        eprintln!("skipping: `iii` or Chromium not available");
        return;
    };
    let client = connect(&h).await;
    let id = open(&client, &format!("{shop}/plain")).await;
    let leave = format!("setTimeout(() => location = '{denied}/plain', 0), 1");
    evaluate(&client, &id, &leave).await;
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        let ask = json!({ "session_id": id, "failed_only": true });
        let failed = call(&client, "browser::network::read", ask).await;
        if failed.to_string().contains("ERR_BLOCKED_BY_CLIENT") {
            break;
        }
        assert!(Instant::now() < by, "nothing was forbidden: {failed}");
        sleep(Duration::from_millis(100)).await;
    }
    wrongs_are(&client, &id, 0).await;
}
