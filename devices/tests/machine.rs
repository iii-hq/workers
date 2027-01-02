//! A machine over SSH, against a stand-in for `ssh` that runs the real helper
//! script and leads to a stand-in hub.

mod support;

use std::time::Duration;

use devices::commands::Do;
use devices::machine::{Machine, Pace};
use devices::models::Platform::{Android, Ios};
use devices::source::{Closing, Failure, Progress};
use support::machine::{OFF, ON, PACE, There, model, notes, open, signal, until};

type Runtime = tokio::runtime::Runtime;

/// A server of its own, which can crash.
fn server() -> Runtime {
    Runtime::new().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_look_says_what_is_there_and_puts_nothing_on_it() {
    let there = There::new();
    there.tell("no-xcode", "yes");
    let found = there.machine(PACE).check().await.unwrap();
    let said: Vec<_> = found
        .iter()
        .map(|p| (p.platform.as_str(), p.missing.as_deref()))
        .collect();
    assert_eq!(
        said,
        [("ios", Some("needs a Mac with Xcode")), ("android", None)]
    );
    assert!(!there.has("installed") && !there.has("home/.iii"));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_device_is_listed_and_a_phone_is_nobodys_to_open() {
    let there = There::new();
    let machine = there.machine(PACE);
    let models = machine.models().await.unwrap();
    let listed: Vec<_> = models
        .iter()
        .map(|m| {
            (
                m.id.as_deref().unwrap(),
                m.running,
                m.closed_to_us.is_some(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (OFF, false, false),
            (ON, true, false),
            ("R5CT", true, true),
            ("Pixel_8", false, false)
        ]
    );
    assert_eq!(models[0].version, "27.0");
    // Whatever the caller makes of it.
    let refused = machine
        .ask(&model(Android, "R5CT"), "", "a")
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("Plugged in there"),
        "{refused}"
    );
    assert!(machine.held().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_we_started_is_shut_down_and_one_that_ran_goes_on_running() {
    let there = There::new();
    let machine = there.machine(PACE);
    let lease = open(&machine, &model(Ios, OFF), "a").await;
    assert_eq!(
        (lease.device.as_str(), lease.os.as_str()),
        ("iPhone 17 Pro", "27.0")
    );
    assert!(
        there.read("noted").contains(OFF),
        "noted before it was started"
    );
    open(&machine, &model(Ios, ON), "b").await;
    assert_eq!(machine.closing("a"), Closing::ShutDown);
    assert_eq!(machine.closing("b"), Closing::LeftRunning);
    assert_eq!(machine.held(), ["a", "b"]);

    machine.release("a").await.unwrap();
    machine.release("b").await.unwrap();
    assert!(!there.runs(OFF) && there.runs(ON));
    assert_eq!(
        there.times("hub-log", "POST /vendor/serve-sim/grid/api/shutdown"),
        1
    );
    assert_eq!(machine.release("a").await, Err(Failure::LeaseEnded));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_emulator_is_found_under_the_name_it_gets_when_it_runs() {
    let there = There::new();
    let machine = there.machine(PACE);
    let lease = open(&machine, &model(Android, "Pixel_8"), "a").await;
    assert_eq!(lease.udid.as_deref(), Some("emulator-5554"));
    let launch = machine.exec("a", Android, Do::Terminate("com.example.app"));
    launch.await.unwrap();
    assert!(
        there
            .read("ran")
            .contains("-s emulator-5554 shell am force-stop com.example.app")
    );
    machine.release("a").await.unwrap();
    assert!(!there.runs("Pixel_8"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_has_one_user_at_a_time() {
    let there = There::new();
    let machine = there.machine(PACE);
    let wanted = model(Ios, OFF);
    let (one, other) = tokio::join!(
        machine.ask(&wanted, "Login", "a"),
        machine.ask(&wanted, "Login", "b")
    );
    assert!(one.is_ok() != other.is_ok());
    let refused = one.and(other).unwrap_err().to_string();
    assert!(refused.contains("'Login'"), "{refused}");
    let refused = machine.ask(&wanted, "", "c").await.unwrap_err();
    assert!(refused.to_string().contains("'Login'"));
    // The same wish again is no second one.
    let held = async || !machine.held().is_empty();
    until("it is there", held).await;
    let name = machine.held().remove(0);
    assert_eq!(machine.ask(&wanted, "Login", &name).await.unwrap(), name);

    open(&machine, &model(Ios, ON), "nameless").await;
    machine.release("nameless").await.unwrap();
    machine.ask(&model(Ios, ON), "", "nameless").await.unwrap();
    let refused = machine.ask(&model(Ios, ON), "", "d").await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("somebody here has this device open already")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_line_that_breaks_comes_back_with_its_devices() {
    let there = There::new();
    let machine = there.machine(PACE);
    let lease = open(&machine, &model(Ios, OFF), "a").await;
    let hub = there.processes("hub");
    there.tell(
        "refused",
        "ssh: connect to host studio port 22: Connection refused\n",
    );
    signal(&there.read("tunnel"), "-9");
    until("it is noticed", async || machine.is_reconnecting()).await;
    // Meanwhile it is still ours.
    assert_eq!(machine.held(), ["a"]);
    assert_eq!(machine.lease("a").await.unwrap(), lease);
    assert!(matches!(
        machine.renew("a").await,
        Err(Failure::Unreachable(_))
    ));
    there.untell("refused");
    until("it is back", async || !machine.is_reconnecting()).await;
    machine.renew("a").await.unwrap();
    assert_eq!(there.processes("hub"), hub, "the same helper");
    assert!(there.runs(OFF));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_died_or_went_silent_is_started_again() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    signal(&there.processes("hub")[0], "-9");
    until("another one runs", async || {
        there.processes("hub").len() == 1
    })
    .await;
    until("it is used", async || machine.renew("a").await.is_ok()).await;

    let tunnels = there.times("log", "tunnel");
    there.tell("mute", "yes");
    until("it is noticed", async || machine.is_reconnecting()).await;
    there.untell("mute");
    until("it is used again", async || {
        machine.renew("a").await.is_ok()
    })
    .await;
    assert!(there.times("log", "tunnel") > tunnels);
}

#[test]
fn a_crash_between_the_note_and_the_start_leaves_one_device_and_one_lease() {
    let there = There::new();
    there.tell("boot-hangs", "yes");
    let first = server();
    first.block_on(async {
        let machine = there.machine(PACE);
        machine.ask(&model(Ios, OFF), "Login", "a").await.unwrap();
        until("it is being started", async || there.has("noted")).await;
    });
    first.shutdown_background();
    there.untell("boot-hangs");

    server().block_on(async {
        let machine = there.machine(PACE);
        // Nobody asked for it again yet.
        until("it is there", async || machine.held() == ["a"]).await;
        assert!(there.runs(OFF));
        assert_eq!(machine.closing("a"), Closing::ShutDown);
        assert!(matches!(
            machine.progress("a", false).await,
            Ok(Progress::Granted(_))
        ));
        machine.release("a").await.unwrap();
        assert!(!there.runs(OFF));
    });
}

#[test]
fn after_a_crash_the_helper_is_used_again_and_no_ssh_is_left() {
    let there = There::new();
    let first = server();
    first.block_on(async {
        open(&there.machine(PACE), &model(Ios, OFF), "a").await;
    });
    let hub = there.processes("hub");
    first.shutdown_background();
    server().block_on(async {
        until("its ssh is gone", async || {
            there.processes("ssh").is_empty()
        })
        .await;
        // The other side counts ten seconds at a time.
        until("its other end too", async || {
            there.processes("remote").is_empty()
        })
        .await;
        let machine = there.machine(PACE);
        assert_eq!(machine.lease("a").await.unwrap().id, "a");
        machine.renew("a").await.unwrap();
        assert_eq!(there.processes("hub"), hub);
        assert_eq!(there.read("installed").lines().count(), 1);
    });
}

#[test]
fn a_helper_of_another_version_is_replaced_also_one_that_ignores_being_asked() {
    let there = There::new();
    there.tell("older", "yes");
    there.tell("stubborn", "yes");
    let first = server();
    first.block_on(async { there.machine(PACE).models().await.map(|_| ()).unwrap() });
    first.shutdown_background();
    let old = there.processes("hub");
    there.untell("older");
    server().block_on(async {
        there.machine(PACE).models().await.unwrap();
        let new = there.processes("hub");
        assert_eq!((old.len(), new.len()), (1, 1));
        assert_ne!(old, new);
    });
    let installed = there.read("installed");
    assert_eq!(
        installed.lines().collect::<Vec<_>>(),
        ["expo-device-hub@0.25.0", "expo-device-hub@0.26.1"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_is_taken_out_keeps_nothing_of_ours_running() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    machine.clone().retire();
    tokio::time::sleep(PACE.look * 3).await;
    assert_eq!(
        there.processes("hub").len(),
        1,
        "its device goes back first"
    );
    machine.release("a").await.unwrap();
    drop(machine);
    until("all is over", async || {
        ["hub", "ssh", "remote"]
            .iter()
            .all(|kind| there.processes(kind).is_empty())
    })
    .await;
    assert!(!there.runs(OFF));
}

#[test]
fn a_machine_that_left_the_settings_while_we_were_away_gets_everything_back() {
    let there = There::new();
    let first = server();
    first.block_on(async {
        open(&there.machine(PACE), &model(Ios, OFF), "a").await;
    });
    first.shutdown_background();
    server().block_on(async {
        let left = |known: &[_]| {
            let at_once = Pace {
                left_alone: Duration::ZERO,
                ..PACE
            };
            let (notes, ssh) = (there.dir.join("notes"), there.dir.join("ssh"));
            Machine::left_behind(known, &notes, ssh, at_once)
        };
        assert!(left(&[there.config()]).is_empty());
        let mut elsewhere = there.config();
        elsewhere.port = Some(2222);
        let left = left(&[elsewhere]);
        assert_eq!(left[0].0, there.config());
        until("all is over", async || {
            !there.runs(OFF) && there.processes("hub").is_empty()
        })
        .await;
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_nobody_uses_is_closed_by_itself() {
    let there = There::new();
    let machine = there.machine(Pace {
        left_alone: Duration::from_secs(4),
        ..PACE
    });
    open(&machine, &model(Ios, OFF), "a").await;
    open(&machine, &model(Ios, ON), "b").await;
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        machine.renew("b").await.unwrap();
    }
    until("one is over", async || machine.held() == ["b"]).await;
    assert!(!there.runs(OFF));
    until("the other too", async || machine.held().is_empty()).await;
    assert!(there.runs(ON), "it ran before");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_somebody_shut_down_over_there_is_over() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    there.untell(&format!("on/{OFF}"));
    assert_eq!(machine.lease("a").await, Err(Failure::LeaseEnded));
    assert!(machine.held().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_emulator_that_did_not_start_is_not_left_running() {
    let there = There::new();
    there.tell("boot-fails", "yes");
    let machine = there.machine(PACE);
    machine
        .ask(&model(Android, "Pixel_8"), "", "a")
        .await
        .unwrap();
    let Ok(Progress::Failed(why)) = machine.progress("a", true).await else {
        panic!("it can't start");
    };
    let why = why.to_string();
    assert!(why.contains("didn't start in time"), "{why}");
    assert!(
        !why.contains("somebody") && !why.contains(&there.token()),
        "{why}"
    );
    until("it is off", async || !there.runs("Pixel_8")).await;
    there.untell("boot-fails");
    let again = async || {
        machine
            .ask(&model(Android, "Pixel_8"), "", "b")
            .await
            .is_ok()
    };
    until("it can be opened again", again).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_way_not_to_get_there_is_told_with_the_next_step() {
    let ssh = |line: &str| ("refused", format!("{line}\n"));
    for ((file, text), says) in [
        (
            ssh("Host key verification failed."),
            "nobody confirmed the host key",
        ),
        (
            ssh(
                "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.",
            ),
            "ssh-keygen -R",
        ),
        (
            ssh("me@studio: Permission denied (publickey)."),
            "refused the login",
        ),
        (
            ssh("ssh: Could not resolve hostname studio: nope"),
            "check its address",
        ),
        (
            ssh("ssh: connect to host studio port 22: Connection timed out"),
            "doesn't answer",
        ),
        (("windows", "yes".into()), "runs Windows"),
        (("no-node", "yes".into()), "has no Node.js"),
        (("old-node", "20.19.0".into()), "older Node.js"),
        (("no-npm", "yes".into()), "has no npm"),
    ] {
        let there = There::new();
        there.tell(file, &text);
        let why = there.machine(PACE).models().await.unwrap_err().to_string();
        assert!(why.contains(says), "{text}: {why}");
        assert!(!there.has("installed"), "{text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_helper_says_and_its_token_are_in_no_error() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    there.tell("broken", "yes");
    let token = there.token();
    let mut said = vec![
        machine.models().await.unwrap_err().to_string(),
        machine.renew("a").await.unwrap_err().to_string(),
        machine.release("a").await.unwrap_err().to_string(),
        machine
            .picture("a")
            .await
            .map(|_| ())
            .unwrap_err()
            .to_string(),
    ];
    let launch = machine.exec("a", Ios, Do::Launch("com.example.App")).await;
    said.push(launch.unwrap_err().to_string());
    for why in said {
        assert!(!why.contains(&token) && !why.contains("somebody"), "{why}");
    }
    assert!(
        !std::fs::read_to_string(notes(&there.dir))
            .unwrap()
            .contains(&token)
    );
    assert_eq!(there.times("hub-log", "refused"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_list_that_could_not_be_made_is_not_an_empty_machine() {
    let there = There::new();
    let machine = there.machine(PACE);
    open(&machine, &model(Ios, OFF), "a").await;
    there.tell("no-simctl", "yes");
    machine.renew("a").await.unwrap();
    assert_eq!(machine.held(), ["a"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn this_same_machine_and_foreign_ports_are_refused_before_anything_is_there() {
    for (resolves, says) in [
        (
            "hostname 127.0.0.1\nport 22\n",
            "this is the same machine; its devices are listed",
        ),
        (
            "hostname 192.0.2.1\nport 22\nremoteforward 9 [::1]:9\n",
            "without LocalForward",
        ),
    ] {
        let there = There::new();
        there.tell("resolves", resolves);
        let machine = there.machine(PACE);
        for why in [
            machine.check().await.map(|_| ()),
            machine.models().await.map(|_| ()),
        ] {
            let why = why.unwrap_err().to_string();
            assert!(why.contains(says), "{why}");
        }
        assert!(!there.has("log") && !there.has("home/.iii"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn many_at_once_wait_for_one_connection() {
    let there = There::new();
    there.tell("slow", "300");
    let machine = there.machine(PACE);
    assert!(!there.has("log"), "nobody needed it yet");
    let asked = (0..4).map(|_| machine.models());
    for models in futures_util::future::join_all(asked).await {
        assert_eq!(models.unwrap().len(), 4);
    }
    assert_eq!(
        (there.times("log", "start"), there.times("log", "tunnel")),
        (1, 1)
    );
}
