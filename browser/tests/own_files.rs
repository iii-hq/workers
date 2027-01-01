//! No tab opens the worker's own folder, whichever way leads there. The files
//! are made up, in a scratch folder. Without a Chromium these tests fail
//! (`support/profile_world.rs`).
//!
//! The tabs are opened past the check of `browser::sessions::start` and
//! `browser::navigate`, so what refuses a file here is Chromium, which asks the
//! worker before it reads one.
#![cfg(unix)]

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use browser::config::SecurityMode;
use browser::profiles::DEFAULT_ID;
use browser::scrapling::net::{Ctx, dispatch};
use browser::session::{OpenRequest, Session, Sessions};
use chromiumoxide::cdp::browser_protocol::dom::GetDocumentParams;
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use serde_json::json;
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

fn address(file: &Path) -> String {
    format!("file://{}", file.display())
}

const FREE: &str = "free to read";
const APART: &str = "kept apart";

/// A worker, a file of its own with [`APART`] in it, and beside its folder an
/// ordinary one, `free.txt`, with [`FREE`].
fn made_up(scratch: &Scratch) -> (Arc<Sessions>, std::path::PathBuf) {
    let (sessions, _) = worker(scratch, |_| {});
    let own = scratch.data_dir().join("made-up.txt");
    std::fs::create_dir_all(scratch.data_dir()).unwrap();
    std::fs::write(&own, APART).unwrap();
    std::fs::write(scratch.0.join("free.txt"), FREE).unwrap();
    (sessions, own)
}

/// All a tab shows, its frames included.
async fn shown(session: &Session) -> String {
    let whole = GetDocumentParams::builder().depth(-1).pierce(true).build();
    let document = timeout(Duration::from_secs(20), session.page.execute(whole))
        .await
        .expect("the page answers")
        .expect("its document");
    serde_json::to_string(&document.result.root).expect("a document as text")
}

/// Whether Chromium really asks before it reads a file: everything else here
/// rests on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chromium_asks_before_it_opens_a_file() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, own) = made_up(&scratch);
    let site = open(&sessions, None, format!("{}/check", serve_site())).await;
    assert_eq!(title(&site).await, "nobody", "a page of a site");
    let free = open(&sessions, None, address(&scratch.0.join("free.txt"))).await;
    assert!(shown(&free).await.contains(FREE), "an ordinary file");

    std::os::unix::fs::symlink(scratch.data_dir(), scratch.0.join("link")).unwrap();
    let folder = scratch.0.display();
    for url in [
        address(&own),
        address(&scratch.data_dir()),
        format!("file://{folder}/link/made-up.txt"),
        format!("file://localhost{folder}/browser/made-up.txt"),
        format!("file://{folder}/nowhere/../browser/made-up.txt"),
        format!("file://{folder}/nowhere/%2e%2e/browser/m%61de-up.txt"),
    ] {
        let request = OpenRequest {
            url: Some(url.clone()),
            ..OpenRequest::default()
        };
        let Err(error) = sessions.open(request).await else {
            panic!("{url} opened");
        };
        assert!(error.contains("own folder"), "{url}: {error}");
        let named = sessions.refuse_own_file(&url, Some(DEFAULT_ID));
        assert!(named.is_err(), "{url}, when a caller names it");
    }
    sessions.stop_all().await;
}

/// A tab on an ordinary file goes on from there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_on_a_page_leads_to_the_workers_folder() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, own) = made_up(&scratch);
    let page = address(&scratch.0.join("free.txt"));
    let there = json!(address(&own));
    let ways = [
        (
            "an address",
            page.clone(),
            format!("location.href = {there}"),
        ),
        (
            "a replacement",
            page.clone(),
            format!("location.replace({there})"),
        ),
        (
            "a link",
            page,
            format!(
                "const a = document.createElement('a'); a.href = {there}; \
                 document.body.append(a); a.click()"
            ),
        ),
        (
            "a folder's listing",
            address(&scratch.0),
            "[...document.querySelectorAll('a')]\
             .find((a) => a.textContent.startsWith('browser')).click()"
                .to_string(),
        ),
    ];
    for (way, from, script) in ways {
        let tab = open(&sessions, None, from).await;
        tab.clear_navigation_error();
        // The page may be gone before it answers.
        let _ = timeout(Duration::from_secs(5), tab.page.evaluate(script)).await;
        let refused = timeout(Duration::from_secs(10), async {
            loop {
                if let Some(refused) = tab.take_navigation_error() {
                    return refused;
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{way}: nobody was asked"));
        assert!(refused.contains("own folder"), "{way}: {refused}");
        assert!(!shown(&tab).await.contains(APART), "{way}");
        sessions.stop(&tab.id, "stopped").await;
    }
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_page_loads_a_file_of_the_workers_folder() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, own) = made_up(&scratch);
    let there = json!(address(&own));
    // The first frame shows that a frame's text would be seen; a script fires
    // `load` once it was read, whatever is in it.
    let html = format!(
        "<!doctype html><title>waits</title><iframe src=\"free.txt\"></iframe>\
         <iframe src={there}></iframe><object data={there}></object>\
         <script src={there} onload=\"document.title='read'\" \
         onerror=\"document.title='refused'\"></script>"
    );
    let page = scratch.0.join("page.html");
    std::fs::write(&page, html).unwrap();
    let tab = open(&sessions, None, address(&page)).await;
    assert_eq!(title(&tab).await, "refused");
    let shown = shown(&tab).await;
    assert!(shown.contains(FREE), "{shown}");
    assert!(!shown.contains(APART), "{shown}");
    // Sent there again, after the refusal: a frame may be a process apart by then.
    for n in 0..5 {
        let again = format!(
            "document.querySelectorAll('iframe').forEach((f) => {{ f.src = {there} + '?{n}' }}); 0"
        );
        tab.page.evaluate(again).await.expect("the page answers");
        sleep(Duration::from_millis(500)).await;
        let shown = self::shown(&tab).await;
        assert!(!shown.contains(APART), "time {n}: {shown}");
    }
    sessions.stop_all().await;
}

/// What a tab downloaded opens in the tabs of its profile. Another file in that
/// folder does not: no tab recorded it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_opens_in_its_own_profile_only() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = made_up(&scratch);
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let (tab, ..) = sessions
        .open(OpenRequest::default())
        .await
        .expect("open a tab");
    let folder = tab.tab.downloads_dir.clone().expect("a downloads folder");
    for guid in ["recorded", "unknown"] {
        std::fs::write(folder.join(guid), APART).unwrap();
    }
    tab.tab
        .download_begin("recorded", "report.txt", "https://a.test/report.txt");
    let recorded = address(&folder.join("recorded"));
    let opens = |url: &str, profile| sessions.refuse_own_file(url, profile).is_ok();
    assert!(opens(&recorded, Some(DEFAULT_ID)));
    assert!(sessions.refuse_own_file_in(&tab.tab, &recorded).is_ok());
    assert!(!opens(&recorded, Some(&work.id)), "another profile");
    assert!(!opens(&recorded, None), "an incognito tab");
    assert!(!opens(&address(&folder.join("unknown")), Some(DEFAULT_ID)));
    assert!(!opens(&address(&folder), Some(DEFAULT_ID)), "the folder");

    let (incognito, ..) = sessions
        .open(OpenRequest {
            incognito: true,
            ..OpenRequest::default()
        })
        .await
        .expect("open an incognito tab");
    let folder = incognito.tab.downloads_dir.clone().expect("one of its own");
    assert!(!opens(&address(&folder), None), "an incognito tab's folder");
    sessions.stop_all().await;
}

/// Only ordinary files reach the opener's downloads, in its own profile
/// or incognito context.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_of_the_workers_folder_is_not_downloaded_either() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = made_up(&scratch);
    sessions.profiles.create("Work", true, 0).unwrap();
    // Nothing a browser shows, so it downloads them.
    let binary = |text: &str| [&b"\0\x01"[..], text.as_bytes(), &b"\xff"[..]].concat();
    let own = scratch.data_dir().join("made-up.bin");
    std::fs::write(&own, binary(APART)).unwrap();
    // Still being written when it is cancelled.
    let big = scratch.data_dir().join("big.bin");
    let mut bytes = binary(APART);
    bytes.resize(64 << 20, 1);
    std::fs::write(&big, bytes).unwrap();

    let request = OpenRequest {
        url: Some(address(&own)),
        ..OpenRequest::default()
    };
    assert!(sessions.open(request).await.is_err(), "asked for by itself");

    // Each in a browser that was just started: the last tab of the one before is
    // closed by then.
    let page = address(&scratch.0.join("free.txt"));
    for (round, place) in ["Default", "Work", "incognito", "Default"]
        .iter()
        .enumerate()
    {
        let tab = match *place {
            "incognito" => {
                let request = OpenRequest {
                    url: Some(page.clone()),
                    incognito: true,
                    ..OpenRequest::default()
                };
                sessions.open(request).await.expect("open a tab").0
            }
            profile => open(&sessions, Some(profile), page.clone()).await,
        };
        let folder = tab.tab.downloads_dir.clone().expect("a downloads folder");
        let there = || {
            std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.file_name())
                .collect::<HashSet<_>>()
        };
        let before = there();
        // The new files that hold `bytes`.
        let holding = |bytes: &[u8]| {
            there()
                .difference(&before)
                .filter(|name| std::fs::read(folder.join(name)).is_ok_and(|has| has == bytes))
                .count()
        };
        // An ordinary file before and after them: windows do download here, and
        // by the time the last one is there the others would be too.
        let (first, last) = (format!("first {round}"), format!("last {round}"));
        for text in [&first, &last] {
            let file = scratch.0.join(format!("{text}.bin"));
            std::fs::write(&file, binary(text)).unwrap();
            let files = if text == &first {
                vec![&file, &own, &big]
            } else {
                vec![&file]
            };
            for file in files {
                let script = EvaluateParams::builder()
                    .expression(format!("window.open({}); 0", json!(address(file))))
                    .user_gesture(true)
                    .build()
                    .expect("a script");
                let opened = tab.page.evaluate(script);
                let _ = timeout(Duration::from_secs(5), opened).await;
            }
            timeout(Duration::from_secs(20), async {
                while holding(&binary(text)) == 0 {
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{place}: {text} was never downloaded"));
        }
        let gone = timeout(Duration::from_secs(5), async {
            while there().difference(&before).count() > 2 {
                sleep(Duration::from_millis(50)).await;
            }
        });
        assert!(gone.await.is_ok(), "{place}: more is there: {:?}", there());
        // Not only for a moment, and the two ordinary ones stay.
        sleep(Duration::from_secs(1)).await;
        assert_eq!(there().difference(&before).count(), 2, "{place}");
        for text in [&first, &last] {
            assert_eq!(holding(&binary(text)), 1, "{place}: {text}");
        }
        {
            let downloads = tab.tab.downloads.lock().unwrap();
            assert_eq!(downloads.len(), 2, "{place}: {downloads:?}");
            for text in [&first, &last] {
                assert!(
                    downloads.iter().any(|d| {
                        std::fs::read(folder.join(&d.guid)).is_ok_and(|bytes| bytes == binary(text))
                    }),
                    "{place}: missing {text}"
                );
            }
        }
        assert!(sessions.stop(&tab.id, "stopped").await);
        assert!(!sessions.browser_running().await, "{place}");
    }
    sessions.stop_all().await;
}

/// Nothing is started for any of it: the flags are read first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_scraping_browser_starts_on_the_workers_folder() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |config| {
        config.scrapling.security_mode = SecurityMode::Compat;
    });
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let own = sessions.chromium_dir(&work.id);
    std::fs::create_dir_all(&own).unwrap();
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&own, &link).unwrap();
    let ctx = Ctx::new(sessions.clone(), sessions.iii.clone());
    let named = |folder: &Path| format!("--user-data-dir={}", folder.display());
    for flags in [
        vec![named(&own), "--".to_string()],
        vec![named(&link)],
        vec![named(&scratch.0)],
        vec![format!(" {} ", named(&own))],
        vec![format!("-user-data-dir={}", own.display())],
        vec!["--user-data-dir".to_string(), own.display().to_string()],
        vec![format!("--disk-cache-dir={}/cache", own.display())],
        vec![address(&own)],
        vec!["--profile-directory=../elsewhere".to_string()],
    ] {
        for function in ["browser::dynamic-fetch", "browser::session-open"] {
            let payload = json!({
                "url": "http://127.0.0.1:9/", "type": "dynamic", "retries": 1,
                "extra_flags": flags
            });
            let Err(error) = dispatch(&ctx, function, &payload).await else {
                panic!("{function} started with {flags:?}");
            };
            let refused = ["own folder", "not a path"];
            assert!(
                refused.iter().any(|words| error.contains(words)),
                "{function}, {flags:?}: {error}"
            );
        }
    }
    let other = scratch.0.join("other");
    let ordinary = [named(&other), "--mute-audio".to_string()];
    assert_eq!(sessions.refuse_own_flags(&ordinary), Ok(()));
    assert!(!sessions.browser_running().await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_chosen_in_a_profile_are_private_and_open_in_no_tab() {
    use std::os::unix::fs::PermissionsExt;

    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = made_up(&scratch);
    let work = sessions.profiles.create("Work", false, 0).unwrap();
    let root = scratch
        .data_dir()
        .join("own-profiles")
        .join(&work.id)
        .join("uploads");
    let url = address(&scratch.0.join("free.txt"));
    let tab = open(&sessions, Some("Work"), url).await;
    let folder = tab.create_upload_dir().unwrap();
    assert_eq!(folder.parent(), Some(root.as_path()));
    for path in [&root, &folder] {
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    let file = folder.join("choice.txt");
    std::fs::write(&file, APART).unwrap();
    for profile in [None, Some(DEFAULT_ID), Some(work.id.as_str())] {
        assert!(sessions.refuse_own_file(&address(&file), profile).is_err());
    }
    let request = OpenRequest {
        url: Some(address(&file)),
        ..OpenRequest::default()
    };
    assert!(sessions.open(request).await.is_err());
    let request = OpenRequest {
        incognito: true,
        ..OpenRequest::default()
    };
    let (private, ..) = sessions.open(request).await.unwrap();
    let temporary = private.create_upload_dir().unwrap();
    assert!(!temporary.starts_with(scratch.data_dir()));
    assert!(
        sessions
            .refuse_own_file(&address(&temporary), None)
            .is_err()
    );
    assert_eq!(
        temporary.metadata().unwrap().permissions().mode() & 0o077,
        0
    );
    sessions.stop_all().await;
    assert!(!temporary.exists());
    assert!(!folder.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sites_window_runs_in_the_openers_profile_from_its_first_document() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = made_up(&scratch);
    let work = sessions.profiles.create("Work", false, 0).unwrap();
    let free = scratch.0.join("free.html");
    let own = scratch.data_dir().join("own.html");
    std::fs::write(&free, "<title>Allowed</title>").unwrap();
    std::fs::write(&own, "<script>opener.postMessage('read', '*')</script>").unwrap();
    let other = open(&sessions, None, address(&free)).await;
    let tab = open(&sessions, Some("Work"), address(&free)).await;
    let open_window = |file: &Path| {
        let expression = format!("window.open({}); 0", json!(address(file)));
        let script = EvaluateParams::builder()
            .expression(expression)
            .user_gesture(true)
            .build()
            .unwrap();
        tab.page.evaluate(script)
    };
    tab.page
        .evaluate_expression("onmessage = () => document.title = 'read'; 0")
        .await
        .unwrap();
    open_window(&own).await.unwrap();
    open_window(&free).await.unwrap();
    let child = timeout(Duration::from_secs(20), async {
        loop {
            for candidate in sessions.list_tabs() {
                let window = candidate.window.as_ref();
                if window.is_some_and(|w| w.opener == tab.id)
                    && candidate.url() == address(&free)
                    && let Some(live) = sessions.get(&candidate.id)
                {
                    return live;
                }
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the ordinary window became a tab");
    assert!(sessions.until_windows_came(&tab).await);
    assert_eq!(title(&tab).await, "Allowed");
    assert_eq!(child.tab.profile_id(), work.id);
    assert!(!sessions.open_to_agents(&child.tab));
    let browser = child.shared_browser().unwrap();
    assert!(Arc::ptr_eq(&browser, &tab.shared_browser().unwrap()));
    assert!(!Arc::ptr_eq(&browser, &other.shared_browser().unwrap()));
    let event = json!({ "session_id": child.id });
    assert!(sessions.hidden_from_agents("browser::on-session-started", &event));
    sessions.stop_all().await;
}
