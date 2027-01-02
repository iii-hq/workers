//! The side bar: what is kept, what is never lost, and what each may do. With a
//! State in memory that can fail.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::common::chance::Chance;
use crate::common::store::{Fault, Store, Wire};
use crate::common::worker::{agent, code, on};
use cockpit::dashboard::keeper::{Whose, print};
use cockpit::dashboard::model::{By, DeviceName};
use cockpit::dashboard::refusal::{self, Refusal};
use cockpit::sidebar::keeper::{Asked, Asking, SideBar};
use cockpit::sidebar::list::{Bringing, Entry, List, MOST, Step};
use cockpit::sidebar::{Answer, Changed, Imported};
use serde_json::{Value, json};

const AT: &str = "cockpit_sidebar/list";
const TOLD: &str = "cockpit_sidebar/told";

// ---- who asks, and for what -------------------------------------------------

fn asking(by: By) -> Asking {
    Asking {
        own: Whose::of(&by).into_iter().collect(),
        by,
    }
}

/// Ana, on one of her devices.
fn ana(device: &str) -> Asking {
    asking(on(device))
}

fn chat(session: &str) -> Asking {
    asking(agent(Some(session)))
}

/// `+kanban` adds and `-kanban` takes off; `kanban` is moved. Each but the second
/// goes before what comes after `<`, or to the end.
fn steps(said: &str) -> Vec<Step> {
    let each = said.split_whitespace().map(|one| {
        let (what, before) = one.split_once('<').unwrap_or((one, ""));
        let before = (!before.is_empty()).then(|| key(before));
        match (what.strip_prefix('+'), what.strip_prefix('-')) {
            (Some(item), _) => Step::Add {
                item: key(item),
                before,
            },
            (_, Some(item)) => Step::Remove { item: key(item) },
            _ => Step::Move {
                item: key(what),
                before,
            },
        }
    });
    each.collect()
}

fn key(name: &str) -> String {
    const PLACES: [&str; 7] = [
        "chat",
        "dashboard",
        "ide",
        "tmux",
        "storage",
        "agents",
        "workers",
    ];
    match PLACES.contains(&name) {
        true => name.to_string(),
        false => format!("worker:{name}"),
    }
}

fn names(items: &[Entry]) -> String {
    let names = items.iter().map(|entry| entry.item.replace("worker:", ""));
    names.collect::<Vec<_>>().join(" ")
}

/// A worker over `store`: what a restart makes anew.
struct Bar {
    wire: Arc<Wire>,
    bar: Arc<SideBar>,
}

impl Bar {
    fn on(store: &Arc<Store>) -> Self {
        let wire = Wire::to(store);
        let bar = SideBar::new(wire.clone());
        Self { wire, bar }
    }

    /// One that Ana's Mac brought `said` to.
    async fn with(said: &str) -> (Arc<Store>, Self) {
        let store = Arc::new(Store::default());
        let bar = Self::on(&store);
        bar.import("mac", said).await.unwrap();
        bar.told();
        (store, bar)
    }

    /// `~` marks what stands there only because somebody new begins with it.
    async fn import(&self, device: &str, said: &str) -> Result<Imported, Refusal> {
        let asking = ana(device);
        let itself = asking.by.device.clone().unwrap();
        let bringing = said.split_whitespace().enumerate().map(|(index, item)| {
            let chosen = item.trim_start_matches('~');
            Bringing {
                index,
                item: key(chosen),
                default: chosen != item,
            }
        });
        let bringing: Vec<_> = bringing.collect();
        self.bar.import(itself, &bringing, &[], asking).await
    }

    async fn change(&self, who: &Asking, said: &str) -> Result<Answer, Refusal> {
        self.change_as(who, said, "").await
    }

    async fn change_as(&self, who: &Asking, said: &str, id: &str) -> Result<Answer, Refusal> {
        self.bar.apply(asked(who, said, id)).await
    }

    /// As Get started adds its tools.
    async fn get_started(&self, said: &str) -> Result<Answer, Refusal> {
        let asked = Asked {
            by_itself: true,
            ..asked(&ana("mac"), said, "")
        };
        self.bar.apply(asked).await
    }

    async fn undo(&self, who: &Asking, id: Option<&str>) -> Result<Answer, Refusal> {
        self.bar.undo(id, who.clone()).await
    }

    async fn shows(&self) -> String {
        names(&self.bar.list().await.unwrap().unwrap().items)
    }

    async fn rev(&self) -> u64 {
        self.bar.list().await.unwrap().map_or(0, |list| list.rev)
    }

    /// The changes told since the last time this was asked.
    fn told(&self) -> Vec<Changed> {
        let told = std::mem::take(&mut *self.wire.told.lock().unwrap());
        let told = told.into_iter().map(|event| {
            assert_eq!(event.function_id, "cockpit::sidebar::on-changed");
            assert!(event.waits);
            serde_json::from_value(event.event).unwrap()
        });
        told.collect()
    }

    fn revs_told(&self) -> Vec<u64> {
        self.told().iter().map(|changed| changed.rev).collect()
    }
}

fn asked(
    who: &Asking,
    said: &str,
    id: &str,
) -> Asked<impl Fn(&List) -> Result<Vec<Step>, Refusal> + use<>> {
    let own = steps(said);
    Asked {
        asking: who.clone(),
        steps: move |_: &List| Ok(own.clone()),
        sent: print(&[json!(said)]),
        change_id: (!id.is_empty()).then(|| id.to_string()),
        note: None,
        if_rev: None,
        by_itself: false,
    }
}

fn why<T: std::fmt::Debug>(answer: Result<T, Refusal>) -> (&'static str, String) {
    let refused = answer.unwrap_err();
    (refused.code, refused.message)
}

// ---- how a list begins --------------------------------------------------------

#[tokio::test]
async fn there_is_none_until_a_device_brings_its_bar() {
    let store = Arc::new(Store::default());
    let bar = Bar::on(&store);
    assert!(bar.bar.list().await.unwrap().is_none());
    bar.bar.refresh().await.unwrap();
    for refused in [
        bar.change(&ana("mac"), "+kanban").await,
        bar.change(&chat("s-1"), "+kanban").await,
        bar.undo(&ana("mac"), None).await,
    ] {
        let (code, message) = why(refused);
        assert_eq!(code, refusal::NO_SIDEBAR);
        assert!(message.contains("update the app and open it"), "{message}");
    }
    assert_eq!(store.writes(), 0, "looking writes nothing");
    assert!(bar.told().is_empty());
}

#[tokio::test]
async fn the_first_device_gives_the_order_and_the_chat_is_always_there() {
    let store = Arc::new(Store::default());
    let bar = Bar::on(&store);
    let brought = bar.import("mac", "~dashboard ~chat ~workers kanban tmux kanban");
    let brought = brought.await.unwrap();
    assert_eq!(
        names(&brought.items),
        "dashboard chat workers kanban tmux",
        "what somebody new begins with makes the first list too, and each is there once"
    );
    assert!(brought.skipped.is_empty());
    assert!(brought.items.iter().all(|entry| entry.by.is_none()));
    let [told] = &bar.told()[..] else {
        panic!("told once");
    };
    assert_eq!((told.rev, &told.items), (brought.rev, &brought.items));
    assert_eq!(told.change.did, "Brought the side bar of Ana's mac");
    assert_eq!(told.change.by, on("mac"));
    // There is none to go back to, whoever names it.
    let undone = bar.undo(&ana("mac"), Some(&told.change.id)).await;
    assert_eq!(code(undone), refusal::NOTHING_TO_UNDO);
    assert_eq!(
        code(bar.undo(&ana("mac"), None).await),
        refusal::NOTHING_TO_UNDO
    );

    // Somebody took the Chat out of a phone's bar.
    let (_, bar) = Bar::with("storage dashboard").await;
    assert_eq!(bar.shows().await, "chat storage dashboard");
    let (_, bar) = Bar::with("").await;
    assert_eq!(bar.shows().await, "chat");
}

#[tokio::test]
async fn each_other_device_brings_once_what_the_list_lacks() {
    let (store, bar) = Bar::with("chat kanban cron storage").await;
    bar.change(&ana("mac"), "-cron").await.unwrap();
    let rev = bar.rev().await;
    bar.told();

    let brought = bar.import("phone", "~chat ~dashboard queue cron storage tmux");
    let brought = brought.await.unwrap();
    assert_eq!(names(&brought.items), "chat kanban storage queue tmux");
    assert_eq!(brought.rev, rev + 1);
    let [passed] = &brought.skipped[..] else {
        panic!("{:?}", brought.skipped);
    };
    assert_eq!(
        (passed.index, passed.item.as_str(), passed.code.as_str()),
        (Some(3), "worker:cron", refusal::TAKEN_OFF)
    );
    assert_eq!(passed.by, Some(on("mac")));
    assert_eq!(
        passed.message,
        "Ana's mac took cron off the side bar, just now: it stays off until somebody adds it"
    );
    let [told] = &bar.told()[..] else {
        panic!("told once");
    };
    assert_eq!(told.change.did, "Added queue and tmux to the side bar");
    assert_eq!(told.change.by, on("phone"));

    // Once, whatever it has by then, and after a restart.
    for bar in [&bar, &Bar::on(&store)] {
        let again = bar.import("phone", "chat database").await.unwrap();
        assert_eq!((again.rev, &again.items), (brought.rev, &brought.items));
        assert!(again.skipped.is_empty());
        let mac = bar.import("mac", "chat database").await.unwrap();
        assert_eq!(mac.rev, brought.rev);
    }
    // One with nothing new is no change, and is known all the same.
    let writes = store.writes();
    let tablet = bar.import("tablet", "chat kanban ~agents").await.unwrap();
    assert_eq!(tablet.rev, brought.rev);
    assert_eq!(store.writes(), writes + 1);
    let tablet = Bar::on(&store).import("tablet", "chat sentinel").await;
    assert_eq!(tablet.unwrap().rev, brought.rev);
    assert!(bar.told().is_empty());

    // What a device brought nobody asked for, so "undo that" doesn't mean it. By
    // its name it is taken back.
    let own = bar.undo(&ana("phone"), None).await;
    assert_eq!(code(own), refusal::NOTHING_TO_UNDO);
    let undone = bar.undo(&ana("phone"), Some(&told.change.id)).await;
    assert_eq!(names(&undone.unwrap().items), "chat kanban storage");
}

/// Whoever is first, the other's is added to it, and nothing is lost or there
/// twice. With one worker, and with two that write at the same time.
#[tokio::test]
async fn two_devices_that_bring_theirs_at_the_same_moment_make_one_list() {
    for two_workers in [false, true] {
        let store = Arc::new(Store::default());
        let one = Bar::on(&store);
        let other = two_workers.then(|| Bar::on(&store));
        let other = other.as_ref().unwrap_or(&one);
        let (mac, phone) = tokio::join!(
            one.import("mac", "chat kanban cron"),
            other.import("phone", "cron chat queue"),
        );
        let (mac, phone) = (mac.unwrap(), phone.unwrap());
        let last = if mac.rev > phone.rev { &mac } else { &phone };
        let all = names(&last.items);
        assert!(
            ["chat kanban cron queue", "cron chat queue kanban"].contains(&all.as_str()),
            "{all}"
        );
        assert_eq!(mac.rev.abs_diff(phone.rev), 1);
        let again = Bar::on(&store);
        assert_eq!(again.shows().await, all);
        assert_eq!(again.import("mac", "sentinel").await.unwrap().rev, last.rev);
        assert_eq!(
            again.import("phone", "sentinel").await.unwrap().rev,
            last.rev
        );
    }

    // Another worker makes the list between this one's look and its write.
    let (other, _) = Bar::with("chat storage").await;
    let store = Arc::new(Store::default());
    let bar = Bar::on(&store);
    assert!(bar.bar.list().await.unwrap().is_none());
    store.is_overtaken_by(AT, other.records()[AT].clone());
    let brought = bar.import("phone", "kanban chat").await.unwrap();
    assert_eq!(names(&brought.items), "chat storage kanban");
}

// ---- changes ------------------------------------------------------------------

#[tokio::test]
async fn a_change_is_kept_told_and_answered() {
    let (store, bar) = Bar::with("chat dashboard kanban").await;
    let begin = bar.rev().await;
    let done = bar.change(&chat("s-1"), "+cron<kanban dashboard").await;
    let done = done.unwrap();
    assert_eq!(names(&done.items), "chat cron kanban dashboard");
    assert_eq!(done.rev, begin + 1);
    assert_eq!(done.change.by, agent(Some("s-1")));
    assert_eq!(
        done.change.did,
        "Changed the side bar: added cron; moved the Dashboard"
    );
    assert_eq!(done.items[1].by, Some(agent(Some("s-1"))));
    let [told] = &bar.told()[..] else {
        panic!("told once");
    };
    assert_eq!((told.rev, &told.items), (done.rev, &done.items));
    assert_eq!(told.change, done.change);
    assert!(store.records()[AT]["rev"] == json!(done.rev));

    for (said, did) in [
        ("-cron", "Took cron off the side bar"),
        ("kanban", "Moved kanban on the side bar"),
        ("kanban<chat dashboard<chat", "Rearranged the side bar"),
        (
            "+cron +queue +tmux",
            "Added cron, queue and tmux to the side bar",
        ),
        (
            "-cron -queue -tmux -kanban",
            "Took 4 items off the side bar",
        ),
        (
            "+storage -dashboard",
            "Changed the side bar: added Storage; took off the Dashboard",
        ),
    ] {
        let done = bar.change(&ana("mac"), said).await.unwrap();
        assert_eq!(done.change.did, did, "{said}");
    }
    assert_eq!(bar.shows().await, "chat storage");
    assert_eq!(bar.told().len(), 6);
    assert_eq!(Bar::on(&store).shows().await, "chat storage");
}

#[tokio::test]
async fn the_ops_of_a_call_are_done_all_or_none() {
    let (store, bar) = Bar::with("chat dashboard kanban cron").await;
    let (rev, writes) = (bar.rev().await, store.writes());
    for (said, code, at, words) in [
        ("+queue +kanban", refusal::ALREADY_THERE, 1, "use a move"),
        (
            "+queue -tmux",
            refusal::BAD_OP,
            1,
            "tmux is not on the side bar",
        ),
        ("-cron tmux", refusal::BAD_OP, 1, "cockpit::sidebar::get"),
        (
            "-cron +queue<cron",
            refusal::BAD_OP,
            1,
            "cron is not on the side bar",
        ),
        (
            "-kanban cron<kanban",
            refusal::BAD_OP,
            1,
            "nothing can stand before it",
        ),
        ("-kanban -cron -chat", refusal::STAYS, 2, "never leaves"),
    ] {
        let (is, message) = why(bar.change(&ana("mac"), said).await);
        assert_eq!(is, code, "{said}");
        assert!(message.starts_with(&format!("ops[{at}]: ")), "{message}");
        assert!(message.contains(words), "{message}");
    }
    assert_eq!(bar.shows().await, "chat dashboard kanban cron");
    assert_eq!((bar.rev().await, store.writes()), (rev, writes));
    assert!(bar.told().is_empty());

    // What comes to nothing is no change.
    for said in ["kanban<cron", "kanban<kanban", "+queue -queue", "cron"] {
        let nothing = bar.change(&ana("mac"), said).await.unwrap();
        assert_eq!(nothing.rev, rev, "{said}");
        assert_eq!(nothing.change.did, "Changed nothing");
    }
    assert!(bar.told().is_empty());
}

#[tokio::test]
async fn the_chat_stays_and_only_the_person_takes_the_dashboard_off() {
    let (_, bar) = Bar::with("dashboard chat kanban").await;
    for who in [ana("mac"), chat("s-1"), asking(agent(None))] {
        let (code, message) = why(bar.change(&who, "-chat").await);
        assert_eq!(code, refusal::STAYS, "{message}");
        // It can be moved.
        bar.change(&who, "chat").await.unwrap();
        bar.change(&who, "chat<dashboard").await.unwrap();
    }
    let (code, message) = why(bar.change(&chat("s-1"), "-kanban -dashboard").await);
    assert_eq!(code, refusal::STAYS);
    assert!(message.contains("only the person"), "{message}");
    bar.change(&chat("s-1"), "-kanban").await.unwrap();

    // Nor by taking back that somebody put it there.
    bar.change(&ana("mac"), "-dashboard").await.unwrap();
    let put = bar.change(&ana("mac"), "+dashboard +cron").await.unwrap();
    let undone = bar.undo(&chat("s-1"), Some(&put.change.id)).await.unwrap();
    assert_eq!(names(&undone.items), "chat dashboard");
    assert_eq!(undone.skipped[0].code, refusal::STAYS);
    assert!(undone.change.did.starts_with("Undid part of"));
    let put = bar.change(&ana("mac"), "-dashboard").await.unwrap();
    bar.undo(&chat("s-1"), Some(&put.change.id)).await.unwrap();
    let put = bar.change(&ana("mac"), "-dashboard").await.unwrap();
    bar.change(&ana("mac"), "+dashboard").await.unwrap();
    let only = bar.undo(&ana("mac"), None).await.unwrap();
    assert_eq!(names(&only.items), "chat", "{put:?}");
}

#[tokio::test]
async fn a_list_has_room_for_forty() {
    let many = |from: usize, to: usize| {
        let all: Vec<_> = (from..to).map(|n| format!("w{n:02}")).collect();
        all.join(" ")
    };
    // The Chat is one of them, also when it had to be put there.
    let store = Arc::new(Store::default());
    let bar = Bar::on(&store);
    let brought = bar.import("mac", &many(0, 41)).await.unwrap();
    assert_eq!(brought.items.len(), MOST);
    assert_eq!(names(&brought.items), format!("chat {}", many(0, 39)));
    let left: Vec<_> = brought.skipped.iter().map(|one| one.index).collect();
    assert_eq!(left, [Some(39), Some(40)]);
    assert!(brought.skipped.iter().all(|one| one.code == refusal::LIMIT));
    let more = bar.import("phone", "more").await.unwrap();
    assert_eq!(more.skipped[0].code, refusal::LIMIT);
    // And when it comes after more than there is room for.
    let late = Bar::on(&Arc::new(Store::default()));
    let said = format!("{} chat", many(0, 41));
    let late = late.import("mac", &said).await.unwrap();
    assert_eq!(names(&late.items), format!("{} chat", many(0, 39)));
    let left: Vec<_> = late.skipped.iter().map(|one| one.index).collect();
    assert_eq!(left, [Some(39), Some(40)]);

    let (code, message) = why(bar.change(&ana("mac"), "+more").await);
    assert_eq!(code, refusal::LIMIT);
    assert!(message.contains("Take one off"), "{message}");
    // One for another, in whatever order it is said.
    bar.change(&ana("mac"), "+more -w00").await.unwrap();
    let moved = bar.change(&ana("mac"), "-w01 w02").await.unwrap();
    bar.change(&ana("phone"), "+w01").await.unwrap();
    bar.change(&ana("phone"), "-w01").await.unwrap();
    bar.change(&ana("phone"), "+other").await.unwrap();
    // No room for what was taken off, and what was only moved is not lost.
    bar.undo(&ana("phone"), None).await.unwrap();
    bar.undo(&ana("phone"), None).await.unwrap();
    bar.undo(&ana("phone"), None).await.unwrap();
    bar.change(&ana("phone"), "+other").await.unwrap();
    let undone = bar.undo(&ana("mac"), Some(&moved.change.id)).await.unwrap();
    assert_eq!(undone.items.len(), MOST);
    assert_eq!(undone.skipped.len(), 1);
    assert_eq!(undone.skipped[0].code, refusal::LIMIT);
    assert_eq!(undone.skipped[0].item, "worker:w01");
    assert!(names(&undone.items).contains("chat w02 w03"));
}

// ---- what was taken off -------------------------------------------------------

#[tokio::test]
async fn what_was_taken_off_does_not_come_back_by_itself() {
    let (store, bar) = Bar::with("chat dashboard kanban cron").await;
    bar.change(&ana("mac"), "-kanban").await.unwrap();
    bar.told();
    let rev = bar.rev().await;

    // Get started passes over it and does the rest.
    let started = bar.get_started("+kanban +queue +tmux<queue").await.unwrap();
    assert_eq!(names(&started.items), "chat dashboard cron tmux queue");
    let [passed] = &started.skipped[..] else {
        panic!("{:?}", started.skipped);
    };
    assert_eq!(
        (passed.index, passed.item.as_str(), passed.code.as_str()),
        (Some(0), "worker:kanban", refusal::TAKEN_OFF)
    );
    // With nothing else to do there is no change, and it still says why.
    let started = bar.get_started("+kanban").await.unwrap();
    assert_eq!((started.rev, started.skipped.len()), (rev + 1, 1));
    assert_eq!(started.change.did, "Changed nothing");
    assert_eq!(bar.told().len(), 1);
    // What was to stand before it goes to the end.
    bar.change(&ana("mac"), "-tmux").await.unwrap();
    let started = bar.get_started("+kanban +storage<kanban").await.unwrap();
    assert_eq!(names(&started.items), "chat dashboard cron queue storage");
    // What is there is refused, as of anybody.
    let there = bar.get_started("+cron").await;
    assert_eq!(code(there), refusal::ALREADY_THERE);

    // For good, and apart from the changes that are kept.
    for _ in 0..30 {
        bar.change(&ana("mac"), "+w1").await.unwrap();
        bar.change(&ana("mac"), "-w1").await.unwrap();
    }
    let again = Bar::on(&store);
    let started = again.get_started("+kanban").await.unwrap();
    assert_eq!(started.skipped.len(), 1);

    // Any other add puts it back, and nothing is remembered of it.
    let back = again.change(&chat("s-1"), "+kanban<cron").await.unwrap();
    assert_eq!(
        names(&back.items),
        "chat dashboard kanban cron queue storage"
    );
    // An undo puts both back as they were: it is off, and somebody took it off.
    again.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(again.shows().await, "chat dashboard cron queue storage");
    let started = again.get_started("+kanban").await.unwrap();
    assert_eq!(started.skipped.len(), 1);
    assert_eq!(started.skipped[0].by, Some(on("mac")));
}

#[tokio::test]
async fn an_undo_puts_back_what_was_remembered_too() {
    let (_, bar) = Bar::with("chat kanban cron").await;
    // That it was taken off is taken back with it.
    bar.change(&ana("mac"), "-kanban").await.unwrap();
    bar.undo(&ana("mac"), None).await.unwrap();
    assert_eq!(bar.shows().await, "chat kanban cron");
    let phone = bar.import("phone", "queue kanban").await.unwrap();
    assert!(phone.skipped.is_empty());
    // One that nobody ever took off comes again after the undo of its add.
    bar.change(&ana("mac"), "+storage").await.unwrap();
    bar.undo(&ana("mac"), None).await.unwrap();
    let started = bar.get_started("+storage").await.unwrap();
    assert!(started.skipped.is_empty());
    assert_eq!(names(&started.items), "chat kanban cron queue storage");
}

// ---- undo ---------------------------------------------------------------------

#[tokio::test]
async fn an_undo_takes_a_call_back_whole_to_where_things_were() {
    let (_, bar) = Bar::with("chat dashboard kanban cron queue tmux").await;
    let before = bar.shows().await;
    let said = "-kanban -cron tmux<chat +storage<dashboard queue";
    let done = bar.change(&chat("s-1"), said).await.unwrap();
    assert_eq!(names(&done.items), "tmux chat storage dashboard queue");
    let undone = bar.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(names(&undone.items), before);
    assert_eq!(undone.rev, done.rev + 1);
    assert_eq!(undone.change.undo_of.as_ref(), Some(&done.change.id));
    assert_eq!(undone.change.did, format!("Undid “{}”", done.change.did));
    assert!(undone.skipped.is_empty());

    // Asked for again it answers the same, and nothing is done twice.
    let again = bar.undo(&chat("s-1"), Some(&done.change.id)).await.unwrap();
    assert_eq!(again, undone);
    assert_eq!(
        code(bar.undo(&chat("s-1"), None).await),
        refusal::NOTHING_TO_UNDO
    );
    // And an undo that is undone does the change again.
    let redone = bar.undo(&ana("mac"), Some(&undone.change.id)).await;
    let redone = redone.unwrap();
    assert_eq!(names(&redone.items), names(&done.items));
    assert_eq!(
        redone.change.did,
        format!("Did “{}” again", done.change.did)
    );
    // So "undo that" means it again.
    let undone = bar.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(names(&undone.items), before);
    let revs = bar.revs_told();
    assert_eq!(revs.len(), 4, "each change once: {revs:?}");
}

#[tokio::test]
async fn what_somebody_changed_since_stays() {
    let (_, bar) = Bar::with("chat dashboard kanban cron queue").await;
    bar.change(&chat("s-1"), "-kanban -cron queue<chat")
        .await
        .unwrap();
    // Ana puts one of them back, somewhere else.
    bar.change(&ana("mac"), "+cron<dashboard").await.unwrap();
    let undone = bar.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(names(&undone.items), "chat cron dashboard kanban queue");
    let [left] = &undone.skipped[..] else {
        panic!("{:?}", undone.skipped);
    };
    assert_eq!(left.item, "worker:cron");
    assert_eq!((left.index, &left.by), (None, &Some(on("mac"))));
    assert_eq!(
        left.message,
        "cron stays as it is: Ana's mac changed it since"
    );
    assert!(undone.change.did.starts_with("Undid part of “"));

    // With nothing left it is refused, and says what else there is to undo.
    let (_, bar) = Bar::with("chat dashboard kanban cron queue").await;
    let first = bar.change(&chat("s-1"), "-queue").await.unwrap();
    bar.change(&chat("s-1"), "-kanban").await.unwrap();
    bar.change(&ana("mac"), "+kanban").await.unwrap();
    let (code, message) = why(bar.undo(&chat("s-1"), None).await);
    assert_eq!(code, refusal::NOTHING_TO_UNDO);
    assert!(
        message.starts_with("kanban stays as it is: Ana's mac changed it since. "),
        "{message}"
    );
    assert!(message.contains(&first.change.id), "{message}");
    // It is refused only while that is so.
    bar.undo(&ana("mac"), None).await.unwrap();
    let undone = bar.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(names(&undone.items), "chat dashboard kanban cron");
}

#[tokio::test]
async fn undo_that_means_ones_own() {
    let (_, bar) = Bar::with("chat dashboard").await;
    bar.change(&chat("s-1"), "+kanban").await.unwrap();
    let phone = bar.change(&ana("phone"), "+cron").await.unwrap();
    bar.change(&ana("mac"), "+queue").await.unwrap();
    for (who, words) in [
        (chat("s-2"), "none of the changes left to undo is yours"),
        (ana("tablet"), "none of the changes left to undo is yours"),
        (asking(agent(None)), "give session_id, or the change.id"),
    ] {
        let (code, message) = why(bar.undo(&who, None).await);
        assert_eq!(code, refusal::NOTHING_TO_UNDO);
        assert!(
            message.starts_with(words) || message.contains(words),
            "{message}"
        );
        assert!(
            message.contains("The last change of the side bar is “Added queue to the side bar”"),
            "{message}"
        );
        assert!(message.contains("by Ana's mac, just now"), "{message}");
    }
    bar.undo(&chat("s-1"), None).await.unwrap();
    assert_eq!(bar.shows().await, "chat dashboard cron queue");
    // By its name, anybody's.
    bar.undo(&chat("s-2"), Some(&phone.change.id))
        .await
        .unwrap();
    bar.undo(&ana("mac"), None).await.unwrap();
    assert_eq!(bar.shows().await, "chat dashboard");
    let (_, message) = why(bar.undo(&ana("mac"), None).await);
    assert!(message.starts_with("there is nothing to undo"), "{message}");
    let (code, message) = why(bar.undo(&ana("mac"), Some("nobody's")).await);
    assert_eq!(code, refusal::NOTHING_TO_UNDO);
    assert!(message.contains("the last 50 are kept"), "{message}");

    // An app that never said its device is known by its connection, and by its
    // device from then on. What it did before is still its own.
    let connection = Whose::Device("connection:iii-desktop-1".to_string());
    let unnamed = Asking {
        by: By {
            device: None,
            ..on("mac")
        },
        own: vec![connection.clone()],
    };
    bar.change(&unnamed, "+storage").await.unwrap();
    let mut named = ana("laptop");
    named.own.push(connection);
    bar.undo(&named, None).await.unwrap();
    assert_eq!(bar.shows().await, "chat dashboard");
}

#[tokio::test]
async fn the_last_fifty_changes_can_be_undone_and_no_other() {
    let (store, bar) = Bar::with("chat dashboard").await;
    let mut done = Vec::new();
    for n in 0..53 {
        let said = match n % 3 {
            0 => format!("+w{n}"),
            1 => format!("w{}<chat", n - 1),
            _ => format!("-w{}", n - 2),
        };
        let before = bar.shows().await;
        let change = bar.change(&ana("mac"), &said).await.unwrap().change;
        done.push((before, change));
    }
    let bar = Bar::on(&store);
    let too_old = bar.undo(&ana("mac"), Some(&done[2].1.id)).await;
    assert_eq!(code(too_old), refusal::NOTHING_TO_UNDO);
    // One after the other, each leads to what there was before it.
    for (before, change) in done.iter().skip(3).rev() {
        let undone = bar.undo(&ana("mac"), None).await.unwrap();
        assert_eq!(undone.change.undo_of.as_ref(), Some(&change.id));
        assert_eq!(names(&undone.items), *before);
    }
    let none = bar.undo(&ana("mac"), None).await;
    assert_eq!(code(none), refusal::NOTHING_TO_UNDO);
}

/// Undo and do again, more often than undos are kept.
#[tokio::test]
async fn a_change_undone_and_done_again_many_times_can_still_be_undone() {
    let (_, bar) = Bar::with("chat dashboard").await;
    let who = ana("mac");
    let added = bar.change(&who, "+kanban").await.unwrap().change.id;
    let mut last = added.clone();
    for n in 0..121 {
        let done = bar.undo(&who, Some(&last)).await.unwrap();
        let is = ["chat dashboard", "chat dashboard kanban"][n % 2];
        assert_eq!(names(&done.items), is, "{n}");
        last = done.change.id;
    }
    // It is undone now, and done again once more.
    let undone = bar.undo(&who, Some(&added)).await;
    assert_eq!(code(undone), refusal::NOTHING_TO_UNDO);
    bar.undo(&who, Some(&last)).await.unwrap();
    let undone = bar.undo(&who, Some(&added)).await.unwrap();
    assert_eq!(names(&undone.items), "chat dashboard");
}

// ---- calls that come twice, or late -------------------------------------------

#[tokio::test]
async fn a_call_sent_again_is_done_once_after_a_restart_too() {
    let (store, bar) = Bar::with("chat dashboard").await;
    let who = chat("s-1");
    let first = bar.change_as(&who, "+kanban", "a").await.unwrap();
    let second = bar.change_as(&who, "-kanban +cron", "b").await.unwrap();
    for bar in [&bar, &Bar::on(&store)] {
        bar.told();
        let again = bar.change_as(&who, "+kanban", "a").await.unwrap();
        assert_eq!(again.change, first.change);
        // The bar as it is, not as it was: an app shows what it is answered.
        assert_eq!((again.rev, &again.items), (second.rev, &second.items));
        let (code, message) = why(bar.change_as(&who, "+queue", "a").await);
        assert_eq!(code, refusal::BAD_OP);
        assert!(message.contains("was used for another change"), "{message}");
        let other = bar.change_as(&chat("s-2"), "+kanban", "a").await;
        assert_eq!(why(other).0, refusal::BAD_OP);
    }
    // An app that was opened again sends what it did not hear of.
    bar.change_as(&ana("mac"), "+queue", "c").await.unwrap();
    let rev = bar.rev().await;
    let unnamed = Asking {
        by: By {
            device: None,
            ..on("mac")
        },
        own: vec![Whose::Device("connection:iii-desktop-2".to_string())],
    };
    let again = bar.change_as(&unnamed, "+queue", "c").await.unwrap();
    assert_eq!(again.rev, rev);
    for id in [" ", "two\nlines", &"x".repeat(65)] {
        let refused = bar.change_as(&who, "+tmux", id).await;
        assert_eq!(why(refused).0, refusal::BAD_OP, "{id:?}");
    }
}

#[tokio::test]
async fn a_change_of_another_revision_is_refused() {
    let (_, bar) = Bar::with("chat dashboard").await;
    let rev = bar.rev().await;
    let at = |rev: u64, said: &str, id: &str| Asked {
        if_rev: Some(rev),
        ..asked(&ana("mac"), said, id)
    };
    let done = bar.bar.apply(at(rev, "+kanban", "a")).await.unwrap();
    assert_eq!(done.rev, rev + 1);
    let (code, message) = why(bar.bar.apply(at(rev, "+cron", "b")).await);
    assert_eq!(code, refusal::STALE);
    assert!(
        message.contains(&format!("at revision {}", rev + 1)),
        "{message}"
    );
    assert!(message.contains("cockpit::sidebar::get"), "{message}");
    // The one that was done is still answered.
    let again = bar.bar.apply(at(rev, "+kanban", "a")).await.unwrap();
    assert_eq!(again, done);
    assert_eq!(bar.shows().await, "chat dashboard kanban");
}

// ---- State, and a worker that stops ---------------------------------------------

/// What is answered was written, and what was not written is not told.
#[tokio::test]
async fn nothing_is_answered_or_told_that_is_not_on_disk() {
    let (store, bar) = Bar::with("chat dashboard").await;
    store.fails([Fault::Away]);
    let (code, message) = why(bar.change(&ana("mac"), "+kanban").await);
    assert_eq!(code, refusal::STATE_UNAVAILABLE);
    assert!(message.ends_with("Nothing was changed"), "{message}");
    assert!(bar.told().is_empty());
    assert_eq!(bar.shows().await, "chat dashboard");
    assert_eq!(Bar::on(&store).shows().await, "chat dashboard");

    for fault in [Fault::Unheard, Fault::Unflushed] {
        let (store, bar) = Bar::with("chat dashboard").await;
        store.fails([fault]);
        let (code, message) = why(bar.change_as(&ana("mac"), "+kanban", "a").await);
        assert_eq!(code, refusal::STATE_UNAVAILABLE);
        assert!(message.contains("with the change_id \"a\""), "{message}");
        assert!(bar.told().is_empty(), "{fault:?}");
        // Sent again it is known to be done, is on disk, and was told once.
        let again = bar.change_as(&ana("mac"), "+kanban", "a").await.unwrap();
        assert_eq!(names(&again.items), "chat dashboard kanban");
        assert_eq!(bar.revs_told(), [again.rev]);
        store.goes_away();
        store.comes_back(false);
        assert_eq!(Bar::on(&store).shows().await, "chat dashboard kanban");
        // And what comes next is told after it.
        let next = bar.change(&ana("mac"), "+cron").await.unwrap();
        assert_eq!(bar.revs_told(), [next.rev]);
    }
}

/// Whoever isn't told whether it was done reads how to ask again without having
/// another thing done.
#[tokio::test]
async fn an_undo_and_an_import_that_nobody_knows_of_can_be_asked_for_again() {
    let (store, bar) = Bar::with("chat dashboard").await;
    let who = ana("mac");
    bar.change(&who, "+kanban").await.unwrap();
    let last = bar.change(&who, "+cron").await.unwrap().change.id;
    store.fails([Fault::Unheard]);
    let (code, message) = why(bar.undo(&who, None).await);
    assert_eq!(code, refusal::STATE_UNAVAILABLE);
    let again = format!("Undo it again with the change_id \"{last}\"");
    assert!(message.contains(&again), "{message}");
    let undone = bar.undo(&who, Some(&last)).await.unwrap();
    assert_eq!(undone.change.undo_of, Some(last));
    assert_eq!(names(&undone.items), "chat dashboard kanban");

    store.fails([Fault::Unheard]);
    let (code, message) = why(bar.import("phone", "queue").await);
    assert_eq!(code, refusal::STATE_UNAVAILABLE);
    assert!(message.contains("brings its bar once"), "{message}");
    let brought = bar.import("phone", "queue").await.unwrap();
    assert_eq!(names(&brought.items), "chat dashboard kanban queue");

    // A change without an id of its own is told the one it was given.
    store.fails([Fault::Unheard]);
    let (_, message) = why(bar.change(&who, "+tmux").await);
    let id = message.split('"').nth(1).unwrap();
    let again = bar.change_as(&who, "+tmux", id).await.unwrap();
    assert_eq!(again.change.id, id);
    assert_eq!(names(&again.items), "chat dashboard kanban queue tmux");
}

/// A worker that stops in the middle of a change did it or did not, and what it
/// did and could not say is said when it is back, once.
#[tokio::test(start_paused = true)]
async fn a_worker_that_stopped_in_the_middle_of_a_change_says_it_when_it_is_back() {
    let (store, bar) = Bar::with("chat dashboard").await;
    let before = bar.rev().await;
    // It wrote, and died before it heard so.
    store.fails([Fault::Unheard]);
    bar.change(&ana("mac"), "+kanban -dashboard")
        .await
        .unwrap_err();
    assert!(bar.told().is_empty());

    let back = Bar::on(&store);
    let tending = tokio::spawn({
        let bar = back.bar.clone();
        async move { bar.tend().await }
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let [told] = &back.told()[..] else {
        panic!("told once");
    };
    assert_eq!(told.rev, before + 1);
    assert_eq!(names(&told.items), "chat kanban");
    // It dies again at once: that it was heard is not noted yet.
    tending.abort();
    assert!(!store.records().contains_key(TOLD));
    let back = Bar::on(&store);
    let tending = tokio::spawn({
        let bar = back.bar.clone();
        async move { bar.tend().await }
    });
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(back.revs_told(), [before + 1]);
    assert_eq!(store.records()[TOLD], json!({ "rev": before + 1 }));
    // From then on a start says nothing, whatever wakes it.
    back.bar.look_again();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(back.told().is_empty());
    let done = back.change(&ana("mac"), "+cron").await.unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(back.revs_told(), [done.rev]);
    tending.abort();
    let calm = Bar::on(&store);
    calm.bar.refresh().await.unwrap();
    assert_eq!(calm.shows().await, "chat kanban cron");
    assert!(calm.told().is_empty());
}

/// An engine that does not take an event is told it again, and a change that
/// comes first tells all there is.
#[tokio::test(start_paused = true)]
async fn what_the_engine_did_not_take_is_told_again() {
    let (_, bar) = Bar::with("chat dashboard").await;
    let tending = tokio::spawn({
        let bar = bar.bar.clone();
        async move { bar.tend().await }
    });
    let deaf = |deaf: bool| bar.wire.deaf.store(deaf, Ordering::SeqCst);
    deaf(true);
    let done = bar.change(&ana("mac"), "+kanban").await.unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(bar.told().is_empty());
    deaf(false);
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(bar.revs_told(), [done.rev]);

    deaf(true);
    let second = bar.change(&ana("mac"), "+cron").await.unwrap();
    deaf(false);
    let third = bar.change(&ana("mac"), "+queue").await.unwrap();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(bar.revs_told(), [second.rev, third.rev]);
    tending.abort();
}

#[tokio::test]
async fn without_state_it_says_the_last_it_knew_and_changes_nothing() {
    let (store, bar) = Bar::with("chat kanban").await;
    store.goes_away();
    assert_eq!(bar.shows().await, "chat kanban");
    let (code, message) = why(bar.change(&ana("mac"), "+cron").await);
    assert_eq!(code, refusal::STATE_UNAVAILABLE);
    assert!(message.contains("state worker is not running"), "{message}");
    // One that never read it can't tell it from none.
    let new = Bar::on(&store);
    let unread = new.bar.list().await.unwrap_err();
    assert_eq!(unread.code, refusal::STATE_UNAVAILABLE);
    store.comes_back(false);
    assert_eq!(new.shows().await, "chat kanban");

    // A State that lost everything gets it again, with nothing to tell.
    let rev = bar.rev().await;
    store.goes_away();
    store.comes_back(true);
    bar.bar.refresh().await.unwrap();
    assert!(bar.told().is_empty());
    let again = Bar::on(&store);
    assert_eq!(
        (again.shows().await, again.rev().await),
        ("chat kanban".into(), rev)
    );
    // Or with the next change, if that comes first.
    store.goes_away();
    store.comes_back(true);
    bar.change(&ana("mac"), "+cron").await.unwrap();
    assert_eq!(Bar::on(&store).shows().await, "chat kanban cron");
}

#[tokio::test]
async fn what_another_worker_wrote_meanwhile_is_built_on() {
    let (store, bar) = Bar::with("chat kanban").await;
    let other = Bar::on(&store);
    other.change(&ana("phone"), "+cron").await.unwrap();
    let theirs = store.records()[AT].clone();
    // This one has not heard of it, and writes over nothing.
    let done = bar.change(&ana("mac"), "+queue").await.unwrap();
    assert_eq!(names(&done.items), "chat kanban cron queue");
    assert_eq!(done.rev, theirs["rev"].as_u64().unwrap() + 1);
}

#[tokio::test]
async fn a_record_that_cannot_be_read_is_put_aside_and_what_can_be_is_kept() {
    let (store, bar) = Bar::with("chat kanban cron").await;
    bar.change(&ana("mac"), "-cron").await.unwrap();
    let rev = bar.rev().await;
    let mut broken = store.records()[AT].clone();
    broken["changes"] = json!("gone");
    broken["items"].as_array_mut().unwrap().push(json!(7));
    store.put(AT, broken.clone());
    let mended = Bar::on(&store);
    assert_eq!(mended.shows().await, "chat kanban");
    assert!(mended.rev().await > rev);
    assert_eq!(store.records()["cockpit_sidebar/unreadable"], broken);
    // Who observes may have had more of it.
    let [told] = &mended.told()[..] else {
        panic!("told once");
    };
    assert_eq!(told.rev, mended.rev().await);
    assert_eq!(names(&told.items), "chat kanban");
    assert!(told.change.did.contains("again"), "{}", told.change.did);
    let back = mended.undo(&ana("mac"), Some(&told.change.id)).await;
    assert_eq!(why(back).0, refusal::NOTHING_TO_UNDO);
    let back = mended.undo(&ana("mac"), None).await;
    assert_eq!(why(back).0, refusal::NOTHING_TO_UNDO);
    // What was taken off, and who brought theirs, is still known.
    let started = mended.get_started("+cron").await.unwrap();
    assert_eq!(started.skipped.len(), 1);
    let mac = mended.import("mac", "queue").await.unwrap();
    assert_eq!(names(&mac.items), "chat kanban");

    // One of a later version is left as it is.
    let newer = json!({ "v": 2, "rows": [] });
    store.put(AT, newer.clone());
    let older = Bar::on(&store);
    let (code, message) = why(older.change(&ana("mac"), "+queue").await);
    assert_eq!(code, refusal::STATE_UNAVAILABLE);
    assert!(message.contains("update this one"), "{message}");
    assert_eq!(why(older.bar.list().await).0, refusal::STATE_UNAVAILABLE);
    assert_eq!(store.records()[AT], newer);
}

/// Keys that a later version wrote, where this one knows the rest.
#[tokio::test]
async fn what_it_does_not_know_it_keeps() {
    let (store, _) = Bar::with("chat kanban").await;
    let mut raw = store.records()[AT].clone();
    raw["pinned_by"] = json!("Leo");
    raw["items"][1]["label"] = json!("Orders");
    store.put(AT, raw);
    let bar = Bar::on(&store);
    bar.change(&ana("mac"), "+cron").await.unwrap();
    let raw = &store.records()[AT];
    assert_eq!(raw["pinned_by"], "Leo");
    assert_eq!(raw["items"][1]["label"], "Orders");
}

// ---- whatever happens -----------------------------------------------------------

/// Thousands of calls of many hands over a State that fails, the same at every
/// run. The Chat is always there, nothing is there twice or is lost, what is
/// answered is kept, each revision is told once and in order, and an undo with
/// nothing after its change leads exactly to what there was before.
#[tokio::test]
async fn whatever_is_asked_the_list_is_whole() {
    const CALLS: usize = 4_000;
    const ITEMS: [&str; 12] = [
        "chat",
        "dashboard",
        "ide",
        "tmux",
        "kanban",
        "cron",
        "queue",
        "storage",
        "shop",
        "lab",
        "acme",
        "mail",
    ];
    let mut chance = Chance(7);
    let who = [ana("mac"), ana("phone"), chat("s-1"), chat("s-2")];
    let mut exact = 0;
    for world in 0..20 {
        let store = Arc::new(Store::default());
        let mut bar = Bar::on(&store);
        bar.import("mac", "chat dashboard kanban").await.unwrap();
        let mut told = bar.revs_told();
        // What it was before the last changes, one after the other.
        let mut past: VecDeque<(String, Vec<Entry>)> = VecDeque::new();
        for _ in 0..CALLS / 20 {
            let before = bar.bar.list().await.unwrap().unwrap();
            let asks = chance.of(&who).clone();
            let fault = match chance.below(12) {
                0 => Fault::Away,
                1 => Fault::Unheard,
                2 => Fault::Unflushed,
                _ => Fault::None,
            };
            store.fails([fault]);
            let id = format!("c{}", chance.below(1 << 40));
            let (answer, undoes) = match chance.below(4) {
                0 => {
                    let target = (chance.one_in(2)).then(|| {
                        let last = past.back().map(|(id, _)| id.clone());
                        last.unwrap_or_default()
                    });
                    (bar.undo(&asks, target.as_deref()).await, target)
                }
                _ => {
                    let many = 1 + chance.below(4);
                    let ops = (0..many).map(|_| {
                        let (item, to) = (chance.of(&ITEMS), chance.of(&ITEMS));
                        let to = if chance.one_in(2) { to } else { &"" };
                        match chance.below(3) {
                            0 => format!("+{item}<{to}"),
                            1 => format!("-{item}"),
                            _ => format!("{item}<{to}"),
                        }
                    });
                    let ops: Vec<_> = ops.collect();
                    let said = ops.join(" ");
                    let mut done = bar.change_as(&asks, &said, &id).await;
                    // Who did not hear sends it again, here or to a worker that
                    // started again.
                    if why_code(&done) == Some(refusal::STATE_UNAVAILABLE) {
                        store.fails([]);
                        if chance.one_in(2) {
                            told.extend(bar.revs_told());
                            bar = Bar::on(&store);
                        }
                        done = bar.change_as(&asks, &said, &id).await;
                    }
                    (done, None)
                }
            };
            store.fails([]);
            bar.bar.refresh().await.unwrap();
            let now = bar.bar.list().await.unwrap().unwrap();
            let all = names(&now.items);
            assert!(now.items.iter().any(|entry| entry.item == "chat"), "{all}");
            let mut once: Vec<_> = now.items.iter().map(|entry| &entry.item).collect();
            once.sort_unstable();
            once.dedup();
            assert_eq!(once.len(), now.items.len(), "{world}: {all}");
            let kept = Bar::on(&store).bar.list().await.unwrap().unwrap();
            assert_eq!(*kept, *now);
            match &answer {
                Ok(done) => {
                    assert_eq!((done.rev, &done.items), (now.rev, &now.items));
                    if let (Some(target), Some((last, was))) = (&undoes, past.back())
                        && target == last
                        && done.skipped.is_empty()
                    {
                        assert_eq!(now.items, *was, "{} is not {all}", names(was));
                        exact += 1;
                    }
                }
                Err(refused) if refused.code != refusal::STATE_UNAVAILABLE => {
                    assert_eq!(*before, *now, "{refused:?}");
                }
                Err(_) => {}
            }
            // An undo is a change as well: what was before it is what an undo of
            // that one leads to.
            match now.newest() {
                Some(change) if now.rev == before.rev + 1 => {
                    past.push_back((change.done.id.clone(), before.items.clone()));
                }
                _ if now.rev == before.rev => {}
                _ => past.clear(),
            }
            told.extend(bar.revs_told());
        }
        let last = bar.rev().await;
        let mut heard = told.clone();
        heard.dedup();
        let first = told[0];
        assert_eq!(heard, (first..=last).collect::<Vec<_>>(), "in order");
    }
    assert!(exact > 200, "{exact}");
}

fn why_code<T>(answer: &Result<T, Refusal>) -> Option<&'static str> {
    answer.as_ref().err().map(|refused| refused.code)
}

/// A widget that an agent wrote neither reads, changes nor observes it, whatever
/// it says that it calls.
#[tokio::test]
async fn no_widget_reaches_it() {
    let functions = crate::common::every_function().await.into_keys();
    let bar: Vec<_> = functions
        .filter(|id| id.starts_with("cockpit::sidebar::"))
        .collect();
    assert_eq!(bar.len(), 5, "{bar:?}");
    for id in bar {
        // A mesh writes the machine before a function's own id.
        for id in [id.clone(), format!("laptop::{id}")] {
            for observes in [false, true] {
                let why = cockpit::widgets::lists::never(&id, observes);
                assert_eq!(why.as_deref(), Some("no widget reaches cockpit::*"), "{id}");
            }
        }
    }
}

/// What it is as JSON: the contract that three apps read.
#[tokio::test]
async fn it_says_what_the_apps_read() {
    let (_, bar) = Bar::with("chat worker").await;
    let mut asked = asked(&chat("s-1"), "+kanban<chat", "a");
    asked.note = Some("For the\nrelease".to_string());
    let done = bar.bar.apply(asked).await.unwrap();
    let by = json!({ "kind": "agent", "session_id": "s-1", "harness": "codex" });
    let at = done.change.at;
    let items = json!([
        { "item": "worker:kanban", "by": by }, { "item": "chat" }, { "item": "worker:worker" },
    ]);
    let change = json!({
        "id": "a", "did": "Added kanban to the side bar", "by": by, "at": at, "note": "For the release",
    });
    assert_eq!(
        json!(done),
        json!({ "rev": done.rev, "items": items, "change": change, "skipped": [] })
    );
    assert_eq!(
        json!(bar.told()),
        json!([{ "rev": done.rev, "items": items, "change": change }])
    );
    let undone: Value = json!(bar.undo(&chat("s-1"), None).await.unwrap());
    assert_eq!(undone["change"]["undo_of"], "a");
    assert_eq!(
        undone["items"],
        json!([{ "item": "chat" }, { "item": "worker:worker" }])
    );
}

/// The device of `import` is who it says.
#[test]
fn a_device_is_who_brings() {
    let device: DeviceName = on("mac").device.unwrap();
    assert_eq!(Whose::of(&on("mac")), Some(Whose::Device(device.id)));
}
