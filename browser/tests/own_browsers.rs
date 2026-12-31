//! None attaches to the worker's own browser, whatever address leads there and
//! whichever function takes one, and no tab opens its control page. The browser runs on a made-up profile in a
//! scratch folder. Without a Chromium these tests fail
//! (`support/profile_world.rs`).
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use browser::config::SecurityMode;
use browser::profiles::DEFAULT_ID;
use browser::scrapling::net::{Ctx, dispatch};
use browser::session::{OpenRequest, Session, Sessions};
use chromiumoxide::cdp::browser_protocol::page::{FrameTree, GetFrameTreeParams};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use serde_json::json;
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

/// A page with two frames, `own` and `free`. Each is sent on only after three
/// seconds: `own` to `address`, `free` to an ordinary page.
async fn sends_frames_on_late(address: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let own = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        while let Ok((mut asked, _)) = listener.accept().await {
            let address = address.clone();
            tokio::spawn(async move {
                let mut head = [0u8; 4096];
                let read = asked.read(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..read]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let to = match path {
                    "/own" => address,
                    "/free" => "/there".to_string(),
                    _ => String::new(),
                };
                let answer = if to.is_empty() {
                    let body = match path {
                        "/there" => "there",
                        _ => {
                            "<iframe name=own src=/own></iframe><iframe name=free src=/free></iframe>"
                        }
                    };
                    let length = body.len();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {length}\r\n\
                         Connection: close\r\n\r\n{body}"
                    )
                } else {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\
                         Connection: close\r\n\r\n"
                    )
                };
                let _ = asked.write_all(answer.as_bytes()).await;
            });
        }
    });
    format!("http://{own}/")
}

/// Where a frame of the page is, by its name.
fn frame(tree: &FrameTree, name: &str) -> String {
    let mut frames = tree.child_frames.iter().flatten().map(|child| &child.frame);
    let found = frames.find(|frame| frame.name.as_deref() == Some(name));
    found.map(|frame| frame.url.clone()).unwrap_or_default()
}

/// A site's window keeps its request check for as long as it is open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sites_window_keeps_its_request_check_for_as_long_as_it_is_open() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, format!("{}/check", serve_site())).await;
    let (port, _) = listens(&sessions);
    let late = sends_frames_on_late(format!("http://127.0.0.1:{port}/json/list")).await;
    let script = EvaluateParams::builder()
        .expression(format!("window.open({}); 0", json!(late)))
        .user_gesture(true)
        .build()
        .expect("a script");
    tab.page.evaluate(script).await.expect("the window opens");
    let opened = |id: &str| {
        let window = sessions.tab(id).and_then(|tab| tab.window.clone());
        window.is_some_and(|window| window.opener == tab.id)
    };
    let mut last = (String::new(), String::new());
    for _ in 0..200 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut live = sessions.live_sessions().into_iter();
        let Some(window) = live.find(|session| opened(&session.id)) else {
            continue;
        };
        let answer = window.page.execute(GetFrameTreeParams::default()).await;
        let tree = &answer.expect("the frames").result.frame_tree;
        last = (frame(tree, "own"), frame(tree, "free"));
        assert!(!last.0.contains("/json/"), "{last:?}");
        if last.1.ends_with("/there") && last.0.starts_with("chrome-error:") {
            break;
        }
    }
    assert!(last.1.ends_with("/there"), "the other frame: {last:?}");
    assert!(last.0.starts_with("chrome-error:"), "blocked: {last:?}");
    sessions.stop_all().await;
}
