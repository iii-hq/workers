//! Browser profiles against a real Chromium: what a person signs in to in one
//! is in no other, survives sleep and a restart, and goes only when that one is
//! cleared or removed. The worker's own `Sessions` run in the test's process on
//! made-up profiles in a folder of the test's. Without a Chromium these tests
//! fail (`support/profile_world.rs`).
#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use browser::config::BrowserEngine;
use browser::events::EventKind;
use browser::session::{AsleepBecause, OpenRequest, Sessions};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_worker.rs"]
mod profile_worker;
#[path = "support/profile_world.rs"]
mod profile_world;

use profile_worker::{open, title, worker};
use profile_world::{Scratch, serve_site};

/// Who the site takes the profile for, asked in a tab that closes again.
async fn who(sessions: &Arc<Sessions>, profile: Option<&str>, site: &str) -> String {
    let session = open(sessions, profile, format!("{site}/check")).await;
    let who = title(&session).await;
    sessions.stop(&session.id, "stopped").await;
    who
}

async fn everything_asleep(sessions: &Arc<Sessions>) {
    for tab in sessions.list_tabs() {
        sessions.sleep(&tab.id, "idle").await;
    }
    assert!(!sessions.browser_running().await, "a browser is left");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_is_in_its_own_profile_only_and_stays_there() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    sessions.profiles.create("Private", true, 0).unwrap();

    let tab = open(&sessions, Some("Work"), format!("{site}/as/anna")).await;
    open(&sessions, Some("Private"), format!("{site}/as/otto")).await;
    assert_eq!(who(&sessions, Some("work"), &site).await, "anna");
    assert_eq!(who(&sessions, Some("Private"), &site).await, "otto");
    assert_eq!(who(&sessions, None, &site).await, "nobody", "the default");
    let (incognito, ..) = sessions
        .open(OpenRequest {
            url: Some(format!("{site}/check")),
            incognito: true,
            ..OpenRequest::default()
        })
        .await
        .expect("open an incognito tab");
    assert_eq!(title(&incognito).await, "nobody", "incognito");
    assert!(sessions.profile_of(&incognito.tab).is_none());
    sessions.stop(&incognito.id, "stopped").await;

    everything_asleep(&sessions).await;
    let reopened = sessions.activate(&tab.id).await.expect("wake the tab");
    assert_eq!(title(&reopened).await, "anna", "after sleep");
    assert_eq!(who(&sessions, None, &site).await, "nobody", "after sleep");

    sessions.stop_all().await;
    drop(sessions);
    let (sessions, _) = worker(&scratch, |_| {});
    let restored = sessions.tab(&tab.id).expect("the tab is saved");
    let named = sessions.profile_of(&restored).expect("with its profile");
    assert_eq!(named.id, work.id);
    assert_eq!(named.name.as_deref(), Some("Work"));
    let reopened = sessions.activate(&tab.id).await.expect("wake the tab");
    assert_eq!(title(&reopened).await, "anna", "after a restart");
    assert_eq!(who(&sessions, Some("Private"), &site).await, "otto");

    // Signed in to the default one too, then only "Work" is cleared.
    let tab_in_default = open(&sessions, None, format!("{site}/as/paul")).await;
    let closed = sessions.clear_browser_data(&work.id).await.expect("clear");
    assert_eq!(closed, 1, "the one live tab of that profile");
    assert!(sessions.get(&tab_in_default.id).is_some(), "still open");
    assert_eq!(who(&sessions, Some("Work"), &site).await, "nobody");
    assert_eq!(who(&sessions, Some("Private"), &site).await, "otto");
    assert_eq!(who(&sessions, None, &site).await, "paul");

    // And without a name it is the default one that is cleared.
    sessions
        .clear_browser_data(browser::profiles::DEFAULT_ID)
        .await
        .expect("clear the default one");
    assert_eq!(who(&sessions, None, &site).await, "nobody");
    assert_eq!(who(&sessions, Some("Private"), &site).await, "otto");
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_profile_takes_its_tabs_and_data_and_no_others() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let folder = scratch.data_dir().join("own-profiles").join(&work.id);
    let gone = open(&sessions, Some("Work"), format!("{site}/as/anna")).await;
    let stays = open(&sessions, None, format!("{site}/as/paul")).await;
    assert!(folder.join("chromium").is_dir());

    // SAFETY: only reads the process's own user id. Root deletes anything.
    if unsafe { libc::geteuid() } != 0 {
        use std::os::unix::fs::PermissionsExt;
        let own = folder.parent().unwrap();
        let mode = |mode| std::fs::set_permissions(own, std::fs::Permissions::from_mode(mode));
        mode(0o500).unwrap();
        let error = sessions.remove_profile(&work.id).await.unwrap_err();
        mode(0o700).unwrap();
        assert!(error.contains("the profile stays"), "{error}");
        assert!(sessions.profiles.get(&work.id).unwrap().is_some());
    }
    sessions.remove_profile(&work.id).await.expect("remove it");
    assert!(sessions.profiles.get(&work.id).unwrap().is_none());
    assert!(!folder.exists());
    assert!(sessions.tab(&gone.id).is_none());
    assert_eq!(title(&stays).await, "nobody", "its page is still open");
    assert_eq!(who(&sessions, None, &site).await, "paul");
    assert!(sessions.remove_profile("default").await.is_err());
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_whose_profile_is_gone_opens_in_no_other() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let saved = json!({
        "next_slot": 1,
        "tabs": [{
            "id": "b1", "url": "http://127.0.0.1:9/", "title": "Mail",
            "profile": "feedface", "created_ms": 1
        }]
    });
    std::fs::create_dir_all(scratch.data_dir()).unwrap();
    let file = scratch.data_dir().join("profile-tabs.json");
    std::fs::write(&file, saved.to_string()).unwrap();
    for (list, says) in [(None, "is gone"), (Some("{ half a li"), "cannot be read")] {
        if let Some(list) = list {
            std::fs::write(scratch.data_dir().join("profiles.json"), list).unwrap();
        }
        let (sessions, _) = worker(&scratch, |_| {});
        let tab = sessions.tab("b1").expect("the tab is listed");
        assert_eq!(sessions.profile_of(&tab).unwrap().name, None);
        let Err(error) = sessions.activate("b1").await else {
            panic!("the tab opened in another profile");
        };
        assert!(error.contains(says), "{error}");
        assert!(!sessions.browser_running().await);
        assert!(!sessions.open_to_agents(&tab));
        sessions.stop_all().await;
        // It is saved with its profile, not without.
        let kept = std::fs::read_to_string(&file).unwrap();
        assert!(kept.contains("feedface"), "{kept}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_browser_too_many_puts_the_oldest_unwatched_profile_to_sleep() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, told) = worker(&scratch, |config| config.max_browsers = 2);
    for name in ["Work", "Private"] {
        sessions.profiles.create(name, true, 0).unwrap();
    }
    let oldest = open(&sessions, None, format!("{site}/check")).await;
    sleep(Duration::from_millis(20)).await;
    let work = open(&sessions, Some("Work"), format!("{site}/check")).await;
    sleep(Duration::from_millis(20)).await;
    let private = open(&sessions, Some("Private"), format!("{site}/check")).await;
    assert!(sessions.get(&oldest.id).is_none(), "asleep");
    assert!(sessions.get(&work.id).is_some(), "used since");
    assert_eq!(oldest.tab.asleep_because(), Some(AsleepBecause::MakeRoom));
    let word = |event: &(EventKind, Value)| {
        event.0 == EventKind::SessionUpdated
            && event.1["session_id"] == oldest.id
            && event.1["asleep_because"] == "make_room"
    };
    assert!(told.0.lock().unwrap().iter().any(word), "nobody was told");

    // "Work" is the oldest now, but somebody watches it.
    sessions.join_anonymous_viewer(&work, false).await.unwrap();
    sessions.activate(&oldest.id).await.expect("wake the first");
    assert_eq!(oldest.tab.asleep_because(), None);
    assert!(sessions.get(&work.id).is_some(), "watched");
    assert!(sessions.get(&private.id).is_none(), "asleep");

    // Somebody is busy in both: neither is taken away.
    assert!(sessions.take(&oldest.tab, "phone"));
    assert!(sessions.activate(&private.id).await.is_err());
    assert!(sessions.get(&oldest.id).is_some());
    assert!(sessions.give_back(&oldest.id));
    sessions
        .ask_person(&oldest.tab, &None, "Sign in", "Done")
        .unwrap();
    let Err(error) = sessions.activate(&private.id).await else {
        panic!("a third browser started");
    };
    assert!(error.contains("max_browsers"), "{error}");
    assert!(sessions.get(&oldest.id).is_some() && sessions.get(&work.id).is_some());
    sessions.stop_all().await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_puts_only_its_own_tabs_to_sleep() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let site = serve_site();
    let (sessions, _) = worker(&scratch, |_| {});
    let work = sessions.profiles.create("Work", true, 0).unwrap();
    let other = open(&sessions, None, format!("{site}/check")).await;
    let crashed = open(&sessions, Some("Work"), format!("{site}/check")).await;

    let lock = sessions.chromium_dir(&work.id).join("SingletonLock");
    let holder = std::fs::read_link(&lock).expect("Chromium holds its profile");
    let name = holder.to_string_lossy();
    let pid: i32 = name.rsplit('-').next().unwrap().parse().expect("a pid");
    // SAFETY: plain libc call on the Chromium this test started: its lock is in
    // the test's own folder.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    timeout(Duration::from_secs(20), async {
        while crashed.tab.asleep_because().is_none() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the crash was never noticed");
    assert_eq!(crashed.tab.asleep_because(), Some(AsleepBecause::Crashed));
    assert!(sessions.get(&crashed.id).is_none());
    assert_eq!(title(&other).await, "nobody", "the other browser runs on");
    let reopened = sessions.activate(&crashed.id).await.expect("wake it");
    assert_eq!(title(&reopened).await, "nobody");
    sessions.stop_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incognito_and_other_engines_have_no_profiles() {
    if !private_home::in_child() {
        return;
    }
    let scratch = Scratch::new();
    let (sessions, _) = worker(&scratch, |_| {});
    sessions.profiles.create("Work", false, 0).unwrap();
    let ask = |profile, incognito, agent| sessions.profile_to_open(profile, incognito, agent);
    assert_eq!(ask(None, false, true), Ok(None));
    assert_eq!(ask(Some("DEFAULT"), false, false), Ok(None));
    assert!(ask(Some("Work"), false, false).unwrap().is_some());
    assert!(ask(Some("Work"), true, false).is_err());
    assert!(ask(Some(" "), false, false).is_err());
    // To an agent a closed profile is one that is not there.
    let closed = ask(Some("Work"), false, true).unwrap_err();
    let missing = ask(Some("Play"), false, true).unwrap_err();
    assert_eq!(closed.replace("Work", "Play"), missing);
    sessions.profiles.set_agents("default", false).unwrap();
    assert!(ask(None, false, true).is_err());
    assert_eq!(ask(None, true, true), Ok(None), "incognito is no profile");

    let other = Scratch::new();
    let (sessions, _) = worker(&other, |config| config.engine = BrowserEngine::Lightpanda);
    sessions.profiles.create("Work", true, 0).unwrap();
    let error = sessions.profile_to_open(Some("Work"), false, false);
    assert!(error.unwrap_err().contains("lightpanda"));
    assert_eq!(sessions.profile_to_open(None, false, false), Ok(None));
}
