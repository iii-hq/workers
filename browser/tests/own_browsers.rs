//! None attaches to the worker's own browser, whatever address leads there and
//! whichever function takes one, and no tab opens its control page. The browser runs on a made-up profile in a
//! scratch folder. Without a Chromium these tests fail
//! (`support/profile_world.rs`).
#![cfg(unix)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use browser::config::SecurityMode;
use browser::profiles::DEFAULT_ID;
use browser::scrapling::cdp::CdpClient;
use browser::scrapling::net::{Ctx, dispatch};
use browser::session::{OpenRequest, Session, Sessions};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

/// Where the worker's browser listens: its port, and the path with its id.
fn listens(sessions: &Sessions) -> (u16, String) {
    let file = sessions.chromium_dir(DEFAULT_ID).join("DevToolsActivePort");
    let text = std::fs::read_to_string(file).expect("Chromium says where it listens");
    let (port, path) = text.trim().split_once('\n').expect("a port and a path");
    (port.parse().expect("a port"), path.to_string())
}

/// Passes on to `port` what comes in, as another name of the machine or a tunnel
/// does, and calls the browser's `path` `/elsewhere`. Returns its own port.
async fn relay(port: u16, path: String) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let own = listener.local_addr().expect("local addr").port();
    tokio::spawn(async move {
        while let Ok((mut from, _)) = listener.accept().await {
            let path = path.clone();
            tokio::spawn(async move {
                let Ok(mut to) = TcpStream::connect(("127.0.0.1", port)).await else {
                    return;
                };
                let mut head = vec![0u8; 8192];
                let read = from.read(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..read]).replacen("/elsewhere", &path, 1);
                if to.write_all(head.as_bytes()).await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
                }
            });
        }
    });
    own
}

/// A tab in the worker's browser, and addresses that lead to that browser.
async fn addresses(sessions: &Arc<Sessions>, site: &str) -> (Arc<Session>, Vec<String>) {
    let tab = open(sessions, None, format!("{site}/check")).await;
    let (port, path) = listens(sessions);
    let elsewhere = relay(port, path.clone()).await;
    let addresses = vec![
        format!("ws://127.0.0.1:{port}{path}"),
        format!("ws://localhost:{port}{path}"),
        format!("ws://127.0.0.1:{port}/devtools/page/{}", tab.target_id()),
        // Another port, and then nothing of the browser's own address at all.
        format!("ws://127.0.0.1:{elsewhere}{path}"),
        format!("ws://127.0.0.1:{elsewhere}/elsewhere"),
        // These say only when asked where the browser is.
        format!("http://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{elsewhere}"),
    ];
    (tab, addresses)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_tab_attaches_to_the_workers_own_browser() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let (tab, addresses) = addresses(&sessions, &serve_site()).await;
    for cdp in addresses {
        let attached = sessions.attach(cdp.clone(), None, None, false, None).await;
        let Err(error) = attached else {
            panic!("attached through {cdp}");
        };
        assert!(error.contains("own browser"), "{cdp}: {error}");
        let Err(error) = sessions.remote_tabs(&cdp).await else {
            panic!("listed through {cdp}");
        };
        assert!(error.contains("own browser"), "{cdp}: {error}");
    }
    assert_eq!(sessions.live_count(), 1);
    assert_eq!(title(&tab).await, "nobody", "its own tab is as it was");
    sessions.stop_all().await;
}

/// The scraping functions take a `cdp_url` in compat mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_scraping_function_attaches_to_it_either() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |config| {
        config.scrapling.security_mode = SecurityMode::Compat;
    });
    let site = serve_site();
    let (_, addresses) = addresses(&sessions, &site).await;
    let ctx = Ctx::new(sessions.clone(), sessions.iii.clone());
    // They take no http endpoint.
    for cdp in addresses.iter().filter(|cdp| cdp.starts_with("ws:")) {
        for (function, kind) in [
            ("browser::dynamic-fetch", None),
            ("browser::stealthy-fetch", None),
            ("browser::screenshot-url", None),
            ("browser::session-open", Some("dynamic")),
            ("browser::session-open", Some("stealthy")),
        ] {
            let mut payload = json!({ "url": site, "cdp_url": cdp, "retries": 1 });
            if let Some(kind) = kind {
                payload["type"] = json!(kind);
            }
            let Err(error) = dispatch(&ctx, function, &payload).await else {
                panic!("{function} attached through {cdp}");
            };
            assert!(error.contains("own browser"), "{function}, {cdp}: {error}");
        }
    }
    sessions.stop_all().await;
}

/// Answers every request by sending it on to `address`.
async fn sends_on(address: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let own = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut asked, _)) = listener.accept().await {
            let _ = asked.read(&mut [0u8; 4096]).await;
            let answer = format!(
                "HTTP/1.1 302 Found\r\nLocation: {address}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
            let _ = asked.write_all(answer.as_bytes()).await;
        }
    });
    format!("http://{own}/")
}

/// The tabs are opened past the check of `browser::sessions::start` and
/// `browser::navigate`: Chromium asks before it opens a page of this machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_tab_opens_the_control_page_of_the_workers_own_browser() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let site = open(&sessions, None, format!("{}/check", serve_site())).await;
    assert_eq!(title(&site).await, "nobody", "another page of this machine");
    let (port, _) = listens(&sessions);
    let page = |host: &str| format!("http://{host}:{port}/json/list");
    for url in [
        page("127.0.0.1"),
        page("localhost"),
        page("127.1"),
        page("a.localhost"),
        page("[::ffff:127.0.0.1]"),
        page("0.0.0.0"),
        page("somebody@127.0.0.1"),
        sends_on(page("127.0.0.1")).await,
    ] {
        let request = OpenRequest {
            url: Some(url.clone()),
            ..OpenRequest::default()
        };
        let Err(error) = sessions.open(request).await else {
            panic!("{url} opened");
        };
        assert!(error.contains("control page"), "{url}: {error}");
    }
    sessions.stop_all().await;
}

/// A site: `/sends?to=…` goes on to `to` by itself, and `/late?to=…` is sent
/// there by the site after three seconds. Any other page has its path as text.
async fn site() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let own = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut asked, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = [0u8; 4096];
                let read = asked.read(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..read]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let answer = match path.split_once("?to=") {
                    Some(("/late", to)) => {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\
                             Connection: close\r\n\r\n"
                        )
                    }
                    sends => {
                        let page = match sends {
                            Some((_, to)) => format!("<script>location.href = '{to}'</script>"),
                            None => format!("<title>site</title>{path}"),
                        };
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                             Connection: close\r\n\r\n{page}",
                            page.len()
                        )
                    }
                };
                let _ = asked.write_all(answer.as_bytes()).await;
            });
        }
    });
    own
}

/// Of a frame that did not get where it was sent: who refused it, in Chromium's
/// words. The worker's own refusal is this one.
const BY_THE_WORKER: &str = "ERR_BLOCKED_BY_CLIENT";

/// Every frame with a name in the browser: where it is, where it did not get, and
/// why. Also of a frame with a process of its own, which its page's frames are
/// without: one of another site, and in Chrome 158 one whose request was refused.
async fn frames(browser: &CdpClient) -> HashMap<String, (String, String, String)> {
    let ask = async |method: &str, params: Value| -> Value {
        let answer = browser.send(method, params).expect("the browser is there");
        answer.await.unwrap_or_default()
    };
    let pages = json!({ "filter": [{ "type": "page" }, { "type": "iframe" }] });
    let targets = ask("Target.getTargets", pages).await;
    let mut found = HashMap::new();
    for target in targets["targetInfos"].as_array().into_iter().flatten() {
        let attach = json!({ "targetId": target["targetId"], "flatten": true });
        let attached = ask("Target.attachToTarget", attach).await;
        // It may be gone by now.
        let Some(session) = attached["sessionId"].as_str() else {
            continue;
        };
        let page = browser.session(session);
        let of_page = async |method: &str, params: Value| -> Value {
            let answer = page.send(method, params).expect("the browser is there");
            answer.await.unwrap_or_default()
        };
        let mut tree = of_page("Page.getFrameTree", json!({})).await;
        let mut trees = vec![tree["frameTree"].take()];
        while let Some(mut tree) = trees.pop() {
            if let Some(children) = tree["childFrames"].as_array_mut() {
                trees.append(children);
            }
            let text = |key: &str| tree["frame"][key].as_str().unwrap_or_default().to_string();
            if text("name").is_empty() {
                continue;
            }
            let mut why = String::new();
            if !text("unreachableUrl").is_empty() {
                let world = json!({ "frameId": text("id"), "worldName": "why" });
                let world = of_page("Page.createIsolatedWorld", world).await;
                let read = json!({
                    "contextId": world["executionContextId"],
                    "returnByValue": true,
                    "expression": "document.documentElement.outerHTML.match(/ERR_[A-Z_]+/)?.[0] ?? ''",
                });
                let read = of_page("Runtime.evaluate", read).await;
                why = read["result"]["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
            }
            found.insert(text("name"), (text("url"), text("unreachableUrl"), why));
        }
        ask("Target.detachFromTarget", json!({ "sessionId": session })).await;
    }
    found
}

/// Until the worker refused the frame `name` its way to `address`. It never gets
/// there meanwhile. Chromium lets no page show its control page in a frame either,
/// but it asks for it first: that refusal is another one, and not enough here.
async fn is_refused(browser: &CdpClient, name: &str, address: &str) {
    let mut last = HashMap::new();
    for _ in 0..200 {
        last = frames(browser).await;
        for (url, ..) in last.values() {
            assert!(!url.contains("/json/"), "{name}: {last:?}");
        }
        if let Some((url, unreachable, why)) = last.get(name)
            && url.starts_with("chrome-error:")
            && unreachable == address
            && !why.is_empty()
        {
            assert_eq!(why, BY_THE_WORKER, "{name}: {last:?}");
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{name} was not refused {address}: {last:?}");
}

/// The browser's own connection, and an address of its control page.
async fn control(sessions: &Sessions) -> (CdpClient, String) {
    let (port, path) = listens(sessions);
    let address = format!("ws://127.0.0.1:{port}{path}");
    let browser = CdpClient::connect_websocket_url(&address).await;
    let browser = browser.expect("the browser answers");
    (browser, format!("http://127.0.0.1:{port}/json/list"))
}

/// Nor does a frame, whoever sends it there and however often: one of the
/// page's site, one of another site, one in that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_frame_opens_the_control_page_of_the_workers_own_browser() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let port = site().await.port();
    for (own, other) in [("127.0.0.1", "localhost"), ("localhost", "127.0.0.1")] {
        let tab = open(&sessions, None, format!("http://{own}:{port}/")).await;
        let (browser, list) = control(&sessions).await;
        let run = async |script: String| {
            tab.page.evaluate(script).await.expect("the page answers");
        };
        let add = |name: &str, url: String| {
            let (name, url) = (json!(name), json!(url));
            format!(
                "{{ const f = document.createElement('iframe'); f.name = {name}; f.src = {url}; \
                 document.body.append(f) }} 0"
            )
        };
        let send = |name: &str, url: &str| {
            format!(
                "document.querySelector('[name={name}]').src = {}; 0",
                json!(url)
            )
        };
        // Its own, again and again: from the first on it may be a process apart.
        run(add("again", format!("{list}?1"))).await;
        is_refused(&browser, "again", &format!("{list}?1")).await;
        for n in 2..5 {
            let to = format!("{list}?{n}");
            run(send("again", &to)).await;
            is_refused(&browser, "again", &to).await;
        }
        // Another site's goes by itself.
        let to = format!("{list}?itself");
        run(add(
            "itself",
            format!("http://{other}:{port}/sends?to={to}"),
        ))
        .await;
        is_refused(&browser, "itself", &to).await;
        // Another site's is sent there by the page, once it is there.
        run(add("sent", format!("http://{other}:{port}/there"))).await;
        let there = async {
            while !(frames(&browser).await.get("sent")).is_some_and(|f| f.0.ends_with("/there")) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let there = tokio::time::timeout(Duration::from_secs(20), there).await;
        there.expect("an ordinary frame of another site opens");
        let to = format!("{list}?sent");
        run(send("sent", &to)).await;
        is_refused(&browser, "sent", &to).await;
        sessions.stop(&tab.id, "stopped").await;
    }
    sessions.stop_all().await;
}

/// A site's window keeps its request check for as long as it is open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sites_window_keeps_its_request_check_for_as_long_as_it_is_open() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let port = site().await.port();
    let tab = open(&sessions, None, format!("http://127.0.0.1:{port}/")).await;
    let (browser, list) = control(&sessions).await;
    let open_window = async |url: String| {
        let script = EvaluateParams::builder()
            .expression(format!("window.open({}); 0", json!(url)))
            .user_gesture(true)
            .build()
            .expect("a script");
        tab.page.evaluate(script).await.expect("the page answers");
    };
    let windows = || {
        let mut tabs = sessions.live_sessions();
        tabs.retain(|live| {
            let window = live.tab.window.as_ref();
            window.is_some_and(|window| window.opener == tab.id)
        });
        tabs
    };
    // Straight there: no tab comes of it.
    open_window(list.clone()).await;
    assert!(sessions.until_windows_came(&tab).await);
    assert!(windows().is_empty());
    // An ordinary one, whose frames are sent on late.
    open_window(format!("http://127.0.0.1:{port}/window")).await;
    assert!(sessions.until_windows_came(&tab).await);
    let window = windows().pop().expect("the window became a tab");
    let to = format!("{list}?late");
    let frames_of_it = format!(
        "for (const [name, to] of [['own', {}], ['free', '/there']]) {{\
         const f = document.createElement('iframe'); f.name = name; f.src = '/late?to=' + to;\
         document.body.append(f) }} 0",
        json!(to)
    );
    let asked = window.page.evaluate(frames_of_it).await;
    asked.expect("the window answers");
    is_refused(&browser, "own", &to).await;
    let mut free = String::new();
    for _ in 0..100 {
        free = frames(&browser).await.remove("free").unwrap_or_default().0;
        if free.ends_with("/there") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(free.ends_with("/there"), "the other frame: {free}");
    sessions.stop_all().await;
}
