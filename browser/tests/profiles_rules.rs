//! What browser profiles must not do to anything beside them: to a tab in
//! somebody else's browser, to a tab nobody asked about, to an older worker on
//! the same folder, and to what an agent is told. Without a Chromium these tests
//! fail (`support/profile_world.rs`).
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use browser::events::{EventKind, ON_HANDOFF_RESOLVED_FN, ON_SESSION_STOPPED_FN};
use browser::functions::{CLEAR_BROWSER_DATA_ID, HANDOFF_CONFIRM_ID, SESSIONS_STOP_ID};
use browser::profiles::DEFAULT_ID;
use browser::recorder::starter::Starter;
use browser::session::{OpenRequest, Session};
use serde_json::json;
use tokio::time::timeout;

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

/// A tab attached to another browser frees no room when it closes, and an
/// incognito one, which can only close, says why it did.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn making_room_closes_no_tab_in_somebody_elses_browser() {
    if !private_home::in_child() {
        return;
    }
    let site = serve_site();
    // Somebody else's: another worker's, on a folder of its own.
    let elsewhere = Scratch::new();
    let (other, _) = worker(&elsewhere, |_| {});
    open(&other, None, format!("{site}/check")).await;
    let port_file = other.chromium_dir(DEFAULT_ID).join("DevToolsActivePort");
    let port = std::fs::read_to_string(port_file).expect("Chromium says where it listens");
    let cdp = format!("http://127.0.0.1:{}", port.lines().next().unwrap());

    let scratch = Scratch::new();
    let (sessions, told) = worker(&scratch, |config| config.max_browsers = 1);
    sessions.profiles.create("Work", true, 0).unwrap();
    let regular = open(&sessions, None, format!("{site}/check")).await;
    let (incognito, ..) = sessions
        .open(OpenRequest {
            incognito: true,
            ..OpenRequest::default()
        })
        .await
        .expect("open an incognito tab");
    let attached = sessions
        .attach(cdp, Some(format!("{site}/check")), None, false, None)
        .await
        .expect("attach to the other browser");

    open(&sessions, Some("Work"), format!("{site}/check")).await;
    assert!(sessions.get(&regular.id).is_none(), "asleep");
    assert!(sessions.get(&attached.id).is_some(), "still attached");
    assert_eq!(title(&attached).await, "nobody", "and still open");
    assert!(sessions.tab(&incognito.id).is_none(), "gone");
    let stopped = |id: &str| {
        let told = told.0.lock().unwrap();
        told.iter()
            .find(|(kind, event)| *kind == EventKind::SessionStopped && event["session_id"] == id)
            .map(|(_, event)| event["reason"].clone())
    };
    assert_eq!(stopped(&incognito.id), Some(json!("make_room")));
    assert_eq!(stopped(&attached.id), None);
    sessions.stop_all().await;
    other.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_that_is_refused_puts_no_other_to_sleep() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |config| {
        config.max_browsers = 1;
        config.max_sessions = 2;
    });
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let idle = open(&sessions, None, format!("{site}/check")).await;
    let watched = open(&sessions, None, format!("{site}/check")).await;
    sessions
        .join_anonymous_viewer(&watched, false)
        .await
        .unwrap();
    let request = OpenRequest {
        profile: Some(work.id.clone()),
        ..OpenRequest::default()
    };
    let Err(error) = sessions.open(request).await else {
        panic!("a second browser started");
    };
    assert!(error.contains("max_browsers"), "{error}");
    assert!(sessions.get(&idle.id).is_some(), "it slept for nothing");
    assert!(sessions.tabs_of(&work.id).is_empty());
    sessions.stop_all().await;
}

/// An older worker reads `tabs.json` alone and would open what it finds there in
/// the default profile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_worker_is_never_shown_a_tab_in_a_profile() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let plain = open(&sessions, None, format!("{site}/plain")).await;
    let in_work = open(&sessions, Some("Work"), format!("{site}/work")).await;
    // Its address is kept by now, however soon the worker stops.
    let kept = std::fs::read_to_string(scratch.data_dir().join("profile-tabs.json")).unwrap();
    assert!(kept.contains("/work"), "{kept}");
    sessions.stop_all().await;
    drop(sessions);
    let file = scratch.data_dir().join("tabs.json");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("/plain"), "{saved}");
    assert!(
        !saved.contains("/work") && !saved.contains("profile"),
        "{saved}"
    );

    // That worker starts over in its own file, and gives the number again.
    let older = json!({
        "next_slot": 0,
        "tabs": [{
            "id": in_work.id, "url": "about:blank", "title": "Older", "created_ms": 1
        }]
    });
    std::fs::write(&file, older.to_string()).unwrap();
    let (sessions, _) = worker(&scratch, |_| {});
    let kept = sessions.tabs_of(&work.id);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].url(), format!("{site}/work"));
    assert_ne!(kept[0].id, in_work.id, "two tabs with one number");
    let older = sessions.tab(&in_work.id).expect("the older worker's tab");
    assert_eq!(
        (older.title().as_str(), older.profile.as_deref()),
        ("Older", None)
    );
    let new = open(&sessions, None, format!("{site}/check")).await;
    assert!(![&plain.id, &in_work.id, &kept[0].id].contains(&&new.id));
    sessions.stop_all().await;
}

#[tokio::test]
async fn closing_a_profile_to_agents_ends_its_recordings_and_hides_the_older_ones() {
    if required::required(which::which("ffmpeg").ok(), "`ffmpeg` on PATH").is_none() {
        eprintln!("skipping: ffmpeg not available");
        return;
    }
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let in_work = open(&sessions, Some("Work"), format!("{site}/check")).await;
    let plain = open(&sessions, None, format!("{site}/check")).await;
    let record = async |tab: &Arc<Session>| {
        sessions
            .start_recording(tab, Some("webm"), None, None, &Starter::Person)
            .await
            .expect("record")
            .recording_id
    };
    let older = record(&in_work).await;
    let whole = sessions.stop_recording(&in_work.id, &Starter::Person).await;
    whole.expect("it recorded").expect("a whole video");
    let closed = |id: &str| sessions.recording_closed(&sessions.recordings.get(id).unwrap());
    assert!(!closed(&older), "agents may use the profile so far");

    let (running, not_its) = (record(&in_work).await, record(&plain).await);
    let (changed, ended) = sessions.set_agents(&work.id, false).await.unwrap();
    assert!(!changed.agents);
    assert_eq!(ended, std::slice::from_ref(&in_work.id));
    assert!(
        sessions
            .stop_recording(&in_work.id, &Starter::Person)
            .await
            .is_none()
    );
    assert!(closed(&older) && closed(&running) && !closed(&not_its));
    assert!(
        sessions
            .stop_recording(&plain.id, &Starter::Person)
            .await
            .is_some(),
        "not its tab"
    );

    // It is closed already: this one is a person's.
    record(&in_work).await;
    let (_, ended) = sessions.set_agents(&work.id, false).await.unwrap();
    assert!(ended.is_empty());
    assert!(
        sessions
            .stop_recording(&in_work.id, &Starter::Person)
            .await
            .is_some()
    );

    // A record from before there were profiles is of the default one, and an
    // incognito tab's of none.
    let mut old = sessions.recordings.get(&not_its).unwrap();
    old.profile = None;
    sessions.set_agents(DEFAULT_ID, false).await.unwrap();
    assert!(sessions.recording_closed(&old));
    old.incognito = true;
    assert!(!sessions.recording_closed(&old));
    timeout(Duration::from_secs(60), sessions.stop_all())
        .await
        .expect("the worker stops");
}

/// Two sleeping tabs for the next worker on the folder: "b1", which agents may
/// use, and "b2" in a profile that is closed to them.
fn one_open_and_one_closed(scratch: &Scratch) {
    let private = {
        let (sessions, _) = worker(scratch, |_| {});
        sessions.profiles.create("Private", false, 0).unwrap()
    };
    let saved = |id: &str, profile: Option<&str>| {
        let tab = json!({
            "id": id, "url": "https://a.test/", "title": "A", "created_ms": 1, "profile": profile
        });
        json!({ "next_slot": 2, "tabs": [tab] }).to_string()
    };
    let file = |name: &str| scratch.data_dir().join(name);
    std::fs::write(file("tabs.json"), saved("b1", None)).unwrap();
    let others = saved("b2", Some(&private.id));
    std::fs::write(file("profile-tabs.json"), others).unwrap();
}

#[tokio::test]
async fn agents_hear_the_end_of_the_tabs_they_could_see_and_of_no_others() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    one_open_and_one_closed(&scratch);
    let (sessions, _) = worker(&scratch, |_| {});
    let hidden = |function: &str, id: &str| {
        sessions.hidden_from_agents(function, &json!({ "session_id": id }))
    };
    // A closed tab's handoff is resolved after the tab left the list.
    let of_a_closing_tab = [
        ON_HANDOFF_RESOLVED_FN,
        ON_SESSION_STOPPED_FN,
        SESSIONS_STOP_ID,
    ];
    for function in of_a_closing_tab {
        assert!(
            !hidden(function, "b1") && hidden(function, "b2"),
            "{function}"
        );
    }
    for id in ["b1", "b2"] {
        assert!(sessions.stop(id, "stopped").await);
    }
    for function in of_a_closing_tab {
        assert!(!hidden(function, "b1"), "{function} of a tab agents saw");
        assert!(hidden(function, "b2"), "{function} of one they did not");
    }
    let clearing = |input| sessions.hidden_from_agents(CLEAR_BROWSER_DATA_ID, &input);
    assert!(clearing(json!({ "profile": "Private" })));
    assert!(!clearing(json!({})));
}

/// A handoff is confirmed by its own id, which says nothing of the tab.
#[tokio::test]
async fn a_handoff_is_as_hidden_as_the_tab_it_waits_in() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    one_open_and_one_closed(&scratch);
    let (sessions, _) = worker(&scratch, |_| {});
    let hidden = |input| sessions.hidden_from_agents(HANDOFF_CONFIRM_ID, &input);
    let waiting = |id: &str| {
        let tab = sessions.tab(id).unwrap();
        sessions
            .ask_person(&tab, &None, "Sign in", "Done")
            .unwrap()
            .0
    };
    let of = |id: &str| json!({ "handoff_id": id });

    // Confirmed, and left behind: before it is over, and afterwards.
    for confirmed in [true, false] {
        let open = waiting("b1");
        let closed = waiting("b2");
        for over in [false, true] {
            assert!(!hidden(of(&open)), "{confirmed} {over}");
            assert!(hidden(of(&closed)), "{confirmed} {over}");
            // Whatever tab is named beside it.
            let both = json!({ "handoff_id": closed, "session_id": "b1" });
            assert!(hidden(both), "{confirmed} {over}");
            for id in [&open, &closed] {
                let how = if confirmed {
                    browser::holder::How::Confirmed
                } else {
                    browser::holder::How::Expired
                };
                sessions.confirm_handoff(Some(id), None, None, how);
            }
        }
    }
    assert!(hidden(json!({ "session_id": "b2" })));
    assert!(!hidden(json!({ "session_id": "b1" })));
}

#[tokio::test]
async fn clearing_and_removing_a_profile_forget_its_recorded_moments_only() {
    if required::required(which::which("ffmpeg").ok(), "`ffmpeg` on PATH").is_none()
        || !private_home::in_child()
    {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let site = serve_site();
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let plain = open(&sessions, None, format!("{site}/plain")).await;
    let record = async |session: &Arc<Session>| {
        let info = sessions
            .start_recording(session, Some("webm"), None, None, &Starter::Person)
            .await
            .unwrap();
        sessions
            .agent_does(&session.tab, browser::steps::Doing::Script, &None)
            .is_over(true);
        tokio::time::sleep(Duration::from_millis(300)).await;
        sessions
            .stop_recording(&session.id, &Starter::Person)
            .await
            .unwrap()
            .unwrap();
        assert!(!sessions.recordings.moments(&info.recording_id).is_empty());
        info.recording_id
    };
    let other = record(&plain).await;
    let (private, ..) = sessions
        .open(OpenRequest {
            url: Some(format!("{site}/private")),
            incognito: true,
            ..OpenRequest::default()
        })
        .await
        .unwrap();
    let private_id = record(&private).await;
    let before = sessions.recordings.get(&private_id).unwrap();
    assert!(before.started_by.is_some());
    sessions.stop(&private.id, "stopped").await;
    sessions.recordings.began_by(&before);
    assert!(sessions.recordings.moments(&private_id).is_empty());
    assert!(
        sessions
            .recordings
            .get(&private_id)
            .unwrap()
            .started_by
            .is_none()
    );
    let saved = |id: &str| {
        let path = sessions.recordings.dir().join(format!("{id}.json"));
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        record.get("moments").is_some()
    };
    for remove in [false, true] {
        let tab = open(&sessions, Some("Work"), format!("{site}/work")).await;
        let id = record(&tab).await;
        assert!(saved(&id));
        if remove {
            sessions.remove_profile(&work.id).await.unwrap();
        } else {
            // Even a recording whose tab no longer exists belongs to this profile.
            sessions.stop(&tab.id, "stopped").await;
            sessions.clear_browser_data(&work.id).await.unwrap();
        }
        assert!(sessions.recordings.moments(&id).is_empty() && !saved(&id));
        assert!(sessions.recordings.get(&id).is_ok(), "the video stays");
        assert!(!sessions.recordings.moments(&other).is_empty() && saved(&other));
    }
    sessions.stop_all().await;
}

#[tokio::test]
async fn errors_go_with_a_cleared_removed_or_incognito_page_even_while_a_reader_holds_it() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    let site = serve_site();
    let work = sessions.profiles.create("Work", false, 0).unwrap();
    let log = async |session: &Arc<Session>| {
        session
            .page
            .evaluate_expression("console.error('private-page-error'); 1")
            .await
            .unwrap();
        timeout(Duration::from_secs(10), async {
            while session.wrong.count() == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("an error on the page");
        session.wrong.read()[0].id
    };
    let (private, ..) = sessions
        .open(OpenRequest {
            url: Some(format!("{site}/check")),
            incognito: true,
            ..OpenRequest::default()
        })
        .await
        .unwrap();
    let id = log(&private).await;
    sessions.stop(&private.id, "stopped").await;
    assert!(private.wrong.read().is_empty());
    assert!(!private.wrong_detail(id).await.unwrap().kept);
    for remove in [false, true] {
        let page = open(&sessions, Some("Work"), format!("{site}/check")).await;
        let id = log(&page).await;
        if remove {
            sessions.remove_profile(&work.id).await.unwrap();
        } else {
            sessions.clear_browser_data(&work.id).await.unwrap();
        }
        assert!(page.wrong.read().is_empty());
        assert!(!page.wrong_detail(id).await.unwrap().kept);
    }
    sessions.stop_all().await;
}
