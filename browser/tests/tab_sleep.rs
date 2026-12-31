//! Tab sleep against real pages in a scratch Chromium. No engine or live site.
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use browser::session::{OpenRequest, Session};
use chromiumoxide::cdp::browser_protocol::input::InsertTextParams;
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

async fn run(tab: &Session, script: &str) {
    tab.page
        .evaluate_expression(script)
        .await
        .expect("page script");
}

async fn yes(tab: &Session, expression: &str) -> bool {
    tab.page
        .evaluate(expression)
        .await
        .expect("page answers")
        .into_value::<bool>()
        .expect("yes or no")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_input_keeps_a_tab_and_its_profile_until_the_field_is_empty() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |c| {
        c.max_sessions = 1;
        c.max_browsers = 1;
    });
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let tab = open(&sessions, None, format!("{site}/resume")).await;
    run(&tab, "document.querySelector('textarea').focus()").await;
    // Exactly what browser::act type sends, with no preceding user click.
    tab.page
        .execute(InsertTextParams::new("unfinished"))
        .await
        .unwrap();
    let spare = open(&sessions, None, format!("{site}/check")).await;
    assert_eq!(sessions.live_count(), 2);
    assert!(
        yes(
            &tab,
            "document.querySelector('textarea').value === 'unfinished'"
        )
        .await
    );
    let request = OpenRequest {
        profile: Some(work.id),
        ..OpenRequest::default()
    };
    assert!(sessions.open(request).await.is_err());
    assert!(
        sessions.get(&spare.id).is_some(),
        "sleeping it alone would free no profile"
    );
    let next = open(&sessions, None, format!("{site}/check")).await;
    assert!(
        sessions.get(&spare.id).is_none(),
        "the next eligible page sleeps"
    );
    assert!(sessions.get(&tab.id).is_some());

    run(&tab, "document.querySelector('textarea').value = ''").await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    assert!(sessions.get(&next.id).is_some());

    run(
        &next,
        "const host = document.body.appendChild(document.createElement('div'));
        host.attachShadow({mode:'closed'}).appendChild(document.createElement('input')).focus()",
    )
    .await;
    next.page
        .execute(InsertTextParams::new("inside"))
        .await
        .unwrap();
    sessions.sleep(&next.id, "idle").await;
    assert!(
        sessions.get(&next.id).is_some(),
        "an editor in a closed shadow root"
    );
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_page_can_object_and_the_timer_tries_again() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |c| c.inactive_after_ms = 0);
    let tab = open(&sessions, None, format!("{}/resume", serve_site())).await;
    run(&tab, "window.asked = false; onbeforeunload = () => { window.asked = true; return 'draft'; }; true").await;
    let mut config = (*sessions.config.load_full()).clone();
    config.inactive_after_ms = 250;
    sessions.config.store(Arc::new(config));
    sessions.config_changed();
    timeout(Duration::from_secs(10), async {
        while !yes(&tab, "window.asked").await {
            sleep(Duration::from_millis(50)).await;
        }
        assert!(sessions.get(&tab.id).is_some());
        run(&tab, "onbeforeunload = null").await;
        while sessions.get(&tab.id).is_some() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the timer asked again");
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_that_does_not_answer_keeps_its_place() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, format!("{}/resume", serve_site())).await;
    run(
        &tab,
        "addEventListener('beforeunload', () => {
        window.asked = true;
        const until = performance.now() + 3000;
        while (performance.now() < until) {}
    }, {once: true})",
    )
    .await;
    timeout(Duration::from_secs(2), sessions.sleep(&tab.id, "idle"))
        .await
        .expect("the worker stopped waiting");
    assert!(sessions.get(&tab.id).is_some());
    assert!(yes(&tab, "window.asked === true").await);
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn all_busy_tabs_get_room_up_to_the_hard_limit_and_can_still_be_closed() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |c| c.max_sessions = 1);
    let url = format!("{}/resume", serve_site());
    let (private, ..) = sessions
        .open(OpenRequest {
            incognito: true,
            url: Some(url.clone()),
            ..OpenRequest::default()
        })
        .await
        .unwrap();
    run(
        &private,
        "addEventListener('beforeunload', e => e.preventDefault())",
    )
    .await;
    let transfer = open(&sessions, None, url.clone()).await;
    transfer.tab.download_begin("file", "example", &url);
    let mut pending = Vec::new();
    for _ in 0..3 {
        let tab = open(&sessions, None, url.clone()).await;
        pending.push(
            sessions
                .ask_person(&tab.tab, &None, "Sign in", "Done")
                .unwrap(),
        );
    }
    assert_eq!(sessions.live_count(), 5);
    assert!(sessions.open(OpenRequest::default()).await.is_err());
    assert!(sessions.stop(&private.id, "stopped").await);
    assert!(sessions.tab(&private.id).is_none());
    transfer.tab.download_progress("file", 10, 10, "completed");
    open(&sessions, None, url).await;
    assert!(sessions.get(&transfer.id).is_none());
    assert_eq!(sessions.live_count(), 4);
    sessions.stop_all().await;
}

const SET: &str =
    "sessionStorage.setItem('test', ['only', 'in', 'memory'].join('-')); scrollTo(0, 700)";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn storage_precedes_page_scripts_stays_private_and_is_restored_only_once() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, told) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let url = format!("{site}/resume");
    let tab = open(&sessions, Some("Work"), url.clone()).await;
    run(&tab, SET).await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    sessions.persist();
    for name in ["tabs.json", "profile-tabs.json"] {
        let saved = std::fs::read_to_string(scratch.data_dir().join(name)).unwrap();
        assert!(!saved.contains("only-in-memory"));
    }
    let other = open(&sessions, None, url.clone()).await;
    assert_eq!(title(&other).await, "empty");
    let (a, b) = tokio::join!(sessions.activate(&tab.id), sessions.activate(&tab.id));
    let back = a.unwrap();
    assert!(Arc::ptr_eq(&back, &b.unwrap()));
    assert_eq!(title(&back).await, "restored");
    assert!(yes(&back, "scrollY === 700").await);
    run(&back, "sessionStorage.clear()").await;
    back.page.goto(url).await.unwrap();
    assert_eq!(title(&back).await, "empty", "no replay after sign-out");
    run(&back, SET).await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    sessions.clear_browser_data(&work.id).await.unwrap();
    let clean = sessions.activate(&tab.id).await.unwrap();
    assert_eq!(title(&clean).await, "empty");
    sessions.stop_all().await;
    assert!(
        told.0
            .lock()
            .unwrap()
            .iter()
            .all(|(_, event)| !event.to_string().contains("only-in-memory"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_to_another_port_gets_no_storage_or_scroll() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let other = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, format!("{site}/resume")).await;
    run(&tab, SET).await;
    let port = other.rsplit(':').next().unwrap();
    run(
        &tab,
        &format!("history.replaceState(null, '', '/away/{port}')"),
    )
    .await;
    tab.tab
        .commit_location(&format!("{site}/away/{port}"), None);
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    let back = sessions.activate(&tab.id).await.unwrap();
    assert_eq!(title(&back).await, "empty");
    assert!(yes(&back, "scrollY === 0 && sessionStorage.length === 0").await);
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_origin_denial_still_applies_when_a_tab_reopens() {
    use browser::config::{OriginPolicy, OriginPolicyDecision};

    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, format!("{site}/resume")).await;
    run(&tab, SET).await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    let mut config = (*sessions.config.load_full()).clone();
    let denied = OriginPolicy {
        access: Some(OriginPolicyDecision::Deny),
        ..OriginPolicy::default()
    };
    config.origin_policies = Some([(site, denied)].into());
    sessions.config.store(Arc::new(config));
    sessions.config_changed();
    let back = sessions.activate(&tab.id).await.unwrap();
    assert!(yes(&back, "document.querySelector('textarea') === null").await);
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn storage_one_byte_over_the_limit_keeps_the_page_and_just_under_returns_whole() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let tab = open(&sessions, None, format!("{}/resume", serve_site())).await;
    // [["k",""]] takes ten bytes. Each é takes two more in UTF-8.
    let under = "'é'.repeat((1024 * 1024 - 12) / 2) + 'x'";
    run(&tab, &format!("sessionStorage.setItem('k', {under} + 'é')")).await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_some());
    assert!(
        yes(
            &tab,
            &format!("sessionStorage.getItem('k') === {under} + 'é'")
        )
        .await
    );

    run(&tab, &format!("sessionStorage.setItem('k', {under})")).await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());
    let back = sessions.activate(&tab.id).await.unwrap();
    assert!(yes(&back, &format!("sessionStorage.getItem('k') === {under}")).await);
    sessions.stop_all().await;
}

/// A server that answers `/` at once with a page whose picture never comes.
async fn serve_endless() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
    let listener = listener.expect("bind loopback");
    let own = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((mut asked, _)) = listener.accept().await {
            let mut head = [0u8; 4096];
            let read = asked.read(&mut head).await.unwrap_or(0);
            if head[..read].starts_with(b"GET / ") {
                let page = "<h1>here</h1><img src=/never>";
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{page}",
                    page.len()
                );
                let _ = asked.write_all(answer.as_bytes()).await;
            }
            open.push(asked);
        }
    });
    format!("http://{own}/")
}

/// Such a page is not waited for, neither the first time nor once it was woken.
/// What it had is, until that is back in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_that_never_finishes_loading_sleeps_again_and_loses_nothing() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |c| c.default_timeout_ms = 1000);
    let tab = open(&sessions, None, serve_endless().await).await;
    let wakes = async || {
        let back = sessions.activate(&tab.id).await.expect("it wakes");
        let there = async {
            let here = "document.querySelector('h1')?.textContent === 'here'";
            while !back
                .page
                .evaluate(here)
                .await
                .is_ok_and(|here| here.into_value::<bool>().is_ok_and(|here| here))
            {
                sleep(Duration::from_millis(50)).await;
            }
        };
        let there = timeout(Duration::from_secs(10), there).await;
        there.expect("its document comes");
        back
    };
    for _ in 0..2 {
        sessions.sleep(&tab.id, "idle").await;
        assert!(sessions.get(&tab.id).is_none(), "nothing holds it");
        wakes().await;
    }
    let back = wakes().await;
    run(&back, "sessionStorage.setItem('kept', 'yes')").await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_none());

    let back = wakes().await;
    sessions.sleep(&tab.id, "idle").await;
    assert!(sessions.get(&tab.id).is_some(), "it is still coming back");
    assert!(yes(&back, "sessionStorage.getItem('kept') === 'yes'").await);
    sessions.stop_all().await;
}
