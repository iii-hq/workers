//! A device's picture and its input over a machine's hub, for both platforms.

mod support;

use std::sync::Arc;

use devices::commands::Do;
use devices::frames::{Frame, Splitter};
use devices::hub::emu;
use devices::input::Line;
use devices::leases::{Leases, Limits, Owner, Who};
use devices::machine::Machine;
use devices::models::Platform::{Android, Ios};
use devices::source::{Closing, Source};
use serde_json::json;
use support::machine::{OFF, ON, PACE, There, model, open, until};

async fn frames(machine: &Machine, name: &str, count: usize) -> Vec<Frame> {
    let mut picture = machine.picture(name).await.unwrap();
    let (mut splitter, mut frames) = (Splitter::default(), Vec::new());
    while frames.len() < count {
        let piece = picture.piece().await.unwrap().expect("it goes on");
        frames.extend(splitter.push(&piece).unwrap());
    }
    frames
}

#[tokio::test(flavor = "multi_thread")]
async fn both_pictures_arrive_in_the_frames_the_page_reads() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    open(&machine, &model(Android, "Pixel_8"), "b").await;

    let seen = frames(&machine, "a", 4).await;
    assert!(matches!(&seen[0], Frame::Meta(m) if (m.width, m.height) == (1206, 2622)));
    assert_eq!(seen[1], Frame::Seed(b"jpeg".to_vec()));
    assert_eq!(seen[2], Frame::Description(b"sets".to_vec()));
    assert_eq!(seen[3], Frame::Key(b"picture".to_vec()));

    let seen = frames(&machine, "b", 4).await;
    assert!(matches!(&seen[0], Frame::Meta(m) if (m.width, m.height) == (540, 1200)));
    assert!(matches!(&seen[1], Frame::Description(d) if d[..4] == [1, 0x42, 0xc0, 0x1f]));
    assert_eq!(seen[2], Frame::Key(vec![0, 0, 0, 2, 0x65, 7]));
    assert_eq!(seen[3], Frame::Delta(vec![0, 0, 0, 2, 0x41, 8]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finger_and_a_text_arrive_as_each_platform_reads_them() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    open(&machine, &model(Android, "Pixel_8"), "b").await;
    let source = Source::Machine(machine);

    let line = Line::open(&source, "a").await.unwrap();
    assert!(!line.takes_text());
    let down = json!({ "op": "touch", "phase": "down", "x": 603, "y": 1311 });
    line.send(down).await.unwrap();
    until("it is heard", async || {
        there
            .read("hub-log")
            .contains("heard \u{3}{\"type\":\"begin\",\"x\":0.5,\"y\":0.5}")
    })
    .await;

    let line = Line::open(&source, "b").await.unwrap();
    // In the pixels of a screenshot, though the video is smaller.
    assert_eq!(line.screen().unwrap().width, 1080.0);
    let down = json!({ "op": "touch", "phase": "down", "x": 540, "y": 600 });
    line.send(down).await.unwrap();
    for command in emu::text("hello").unwrap() {
        line.send(command).await.unwrap();
    }
    until("both are heard", async || {
        let heard = there.read("hub-log");
        let heard = heard.lines().filter_map(|l| l.strip_prefix("heard "));
        let heard: Vec<serde_json::Value> =
            heard.filter_map(|l| serde_json::from_str(l).ok()).collect();
        heard
            == [
                json!({ "type": "touch", "action": "down", "x": 0.5, "y": 0.25, "ack": false }),
                json!({ "type": "text", "text": "hello", "ack": false }),
            ]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screenshot_the_hub_can_not_take_is_taken_by_simctl() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    open(&machine, &model(Ios, ON), "b").await;
    let shot = machine.exec("a", Ios, Do::Screenshot).await.unwrap();
    assert!(shot.starts_with(b"\x89PNG"));
    let shot = machine.exec("b", Ios, Do::Screenshot).await.unwrap();
    assert_eq!(shot, b"shot");
    machine.exec("a", Ios, Do::Copy("grüße")).await.unwrap();
    assert_eq!(there.read("pasted"), "grüße");
    let url = "https://example.com/?a='b'&c=$(id)";
    machine.exec("a", Ios, Do::OpenUrl(url)).await.unwrap();
    assert!(
        there
            .read("ran")
            .contains(&format!("simctl openurl {OFF} {url}"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_closes_one_says_truly_what_becomes_of_it() {
    let there = There::new();
    let source = Arc::new(Source::Machine(there.machine(PACE)));
    let leases = Leases::new(there.dir.join("leases.json"), Box::new(|_| {}));
    let limits = Limits {
        at_once: 2,
        longest: std::time::Duration::MAX,
    };
    let owner = |id: &str| Owner {
        id: id.into(),
        name: Some("Login".into()),
    };
    let mut ids = Vec::new();
    for udid in [OFF, ON] {
        let wanted = model(Ios, udid);
        let id = leases.open("studio", source.clone(), limits, wanted, Some(owner("1")));
        ids.push(id.unwrap());
        until("it is there", async || leases.held().len() == ids.len()).await;
    }
    let other = Who::Chat {
        id: "2".into(),
        session: "2".into(),
    };
    let said = leases.close_own(&ids[0], &other).await.unwrap_err();
    assert!(
        said.contains("shuts it down") && !said.contains("deletes"),
        "{said}"
    );
    assert!(said.contains(r#""closing":"shut_down""#), "{said}");
    let said = leases.close_own(&ids[1], &other).await.unwrap_err();
    assert!(said.contains("leaves it running"), "{said}");

    let close = |id: &str, told| {
        let id = id.to_string();
        let leases = leases.clone();
        async move { leases.close_any(&id, "iPhone 17 Pro", "Login", told).await }
    };
    for untrue in [Closing::Deleted, Closing::LeftRunning] {
        let said = close(&ids[0], Some(untrue)).await.unwrap_err();
        assert!(said.contains("Nothing was closed"), "{said}");
    }
    assert!(there.runs(OFF));
    assert_eq!(close(&ids[0], Some(Closing::ShutDown)).await, Ok(true));
    assert_eq!(close(&ids[1], None).await, Ok(true));
    assert!(!there.runs(OFF) && there.runs(ON));
}
