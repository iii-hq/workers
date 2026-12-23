//! The person at a screen, and how the worker knows it. A name proves nothing: the queue, told to call
//! `engine::workers::register`, gives its own connection a screen's. So an agent's power over production takes two
//! things that a relayed call has not:
//!
//! 1. a connection that hosts a screen's own handlers and nothing else (`on_a_screen`). A relay is something one calls,
//!    so it hosts what it is called by, whatever its name is;
//! 2. the answer to the first call, sent back in a second one (`Confirms`). The queue, a schedule, an observer and a
//!    webhook call and never see an answer.
//!
//! Neither stops code that runs on this machine: it opens a connection of its own, hosts what a page hosts, and reads
//! its answers. Only a key that lives in the person's device would.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res};
use crate::power::{Caller, Reach, chat_of};
use crate::types::Handoff;

/// The person's screens, by the name each one connects to the engine as. In a name, `#` is eight hexadecimal digits,
/// `@` is a device's id. What is known to be a screen, and nothing else: the next relay is the one nobody listed.
const SCREENS: [&str; 4] = [
    // The web page: every page of the ADE, and the ADE's page inside the apps (`iii-browser-sdk` names itself so).
    // The `browser` worker, which agents drive, has no colon in its name.
    "browser:#",
    // The iii app on Android (`EngineSession.workerName`). A worker's native UI calls through the app.
    "ide-android-@-#",
    // The iii app on iPhone, iPad and the older Mac (`EngineSession.workerName`).
    "ide-apple-@-#",
    // The iii app for the computer (`worker_name` in its `engine.rs`).
    "iii-desktop-#",
];

fn hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn is_screen(name: &str) -> bool {
    let device =
        |t: &str| !t.is_empty() && t.len() <= 40 && t.bytes().all(|b| b.is_ascii_alphanumeric());
    SCREENS.iter().any(|pattern| {
        let start = &pattern[..pattern.find(['@', '#']).unwrap_or(pattern.len())];
        let Some(rest) = name.strip_prefix(start) else {
            return false;
        };
        match pattern.contains('@') {
            true => rest
                .split_once('-')
                .is_some_and(|(id, end)| device(id) && hex(end, 8)),
            false => hex(rest, 8),
        }
    })
}

/// The first of these functions that is not a handler the screen of this name registers for itself. Each screen ends
/// its handlers' ids in what only that one connection is called, and there is always one: a connection that hosts
/// nothing is no screen, only something with a screen's name.
fn not_its_own<'a>(name: &str, functions: &'a [String]) -> Option<&'a str> {
    // The apps on a phone: `iii::<ui>::<event>[::…]::console-android-<device>-<8 hex>`, the end of its own name.
    if let Some(device) = name.strip_prefix("ide-") {
        let end = format!("::console-{device}");
        let own = |f: &str| f.starts_with("iii::") && f.ends_with(&end);
        return functions.iter().map(String::as_str).find(|f| !own(f));
    }
    // The app for the computer: where its events arrive, and a terminal's output.
    if name.starts_with("iii-desktop-") {
        let own = |f: &str| {
            f.strip_prefix("iii-desktop::on-event::")
                .is_some_and(|id| hex(id, 12))
                || (f.starts_with("iii::")
                    && f.rsplit_once("::console-desktop-")
                        .is_some_and(|(_, id)| hex(id, 8)))
        };
        return functions.iter().map(String::as_str).find(|f| !own(f));
    }
    // The page: `<event>::console-<id>`, and one page has one id, which its name does not say.
    let end = |f: &'a str| f.rsplit_once("::").map(|(_, end)| end);
    let page = functions.first().and_then(|f| end(f));
    let id = |end: &str| {
        end.strip_prefix("console-").is_some_and(|id| {
            id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    };
    functions
        .iter()
        .map(String::as_str)
        .find(|f| end(f) != page || !page.is_some_and(id))
}

// ------------------------------------------------------------------ what a connection is

/// What the engine says that a connection hosts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hosted {
    /// All of its functions.
    All(Vec<String>),
    /// Some of them: the engine counts more than it names.
    Some(Vec<String>),
    /// Another connection answers to this name.
    Another,
    /// The engine did not say.
    Unknown,
}

/// How often the engine is asked for what it did not say yet, and how long between.
const TRIES: u32 = 4;
const WAIT: Duration = Duration::from_millis(50);

/// What this connection hosts now. It is found by its name and known by its id, which the engine gave it.
pub(crate) async fn hosted(ctx: &Ctx, name: &str, worker_id: &str) -> Hosted {
    let mut last = Hosted::Unknown;
    for n in 0..TRIES {
        if n > 0 {
            tokio::time::sleep(WAIT).await;
        }
        let Ok(info) = ctx
            .plat
            .call("engine::workers::info", json!({ "name": name }))
            .await
        else {
            continue;
        };
        if info.pointer("/worker/id").and_then(Value::as_str) != Some(worker_id) {
            last = Hosted::Another;
            continue;
        }
        let functions: Option<Vec<String>> =
            info.get("functions").and_then(Value::as_array).map(|all| {
                all.iter()
                    .filter_map(|f| f.get("function_id")?.as_str().map(str::to_owned))
                    .collect()
            });
        let count = info
            .pointer("/worker/function_count")
            .and_then(Value::as_u64);
        last = match (functions, count) {
            (Some(all), Some(n)) if all.len() as u64 == n => return Hosted::All(all),
            // One came or went between the two.
            (Some(some), _) => Hosted::Some(some),
            (None, _) => Hosted::Unknown,
        };
    }
    last
}

/// The connection of the call being served, as the engine numbers it.
fn worker_id() -> Option<String> {
    iii_sdk::current_invocation()?
        .caller?
        .worker_id
        .filter(|id| !id.is_empty())
}

/// A connection that is one of the person's screens, as the engine said it a moment ago.
#[derive(Debug, Clone)]
pub(crate) struct Screen {
    worker_id: String,
}

/// What gives an agent power over production comes from a screen of the person's, and from nowhere else.
pub(crate) async fn on_a_screen(ctx: &Ctx, caller: &Caller) -> Res<Screen> {
    let named = format!("`{}`", caller.name());
    let from = match caller {
        Caller::Screen(name) => {
            let worker_id = worker_id();
            let hosts = match &worker_id {
                Some(id) => hosted(ctx, name, id).await,
                None => Hosted::Unknown,
            };
            match (hosts, worker_id) {
                (Hosted::All(functions), Some(worker_id)) if !functions.is_empty() => {
                    match not_its_own(name, &functions) {
                        None => return Ok(Screen { worker_id }),
                        Some(f) => format!(
                            "{named}, which is no screen: others can call its `{}`",
                            crate::moment::clean(f, &[], 80)
                        ),
                    }
                }
                _ => format!("{named}, and iii can't say now that it is a screen"),
            }
        }
        Caller::Agent(_) | Caller::Observer(_) => caller.name(),
        Caller::Other(None) => "something that does not say what it is".to_string(),
        Caller::Relay(_) | Caller::Other(_) => named,
    };
    // The app for the computer had the machine's name until 21 December 2026, as any program has.
    let older = match caller {
        Caller::Other(Some(name)) if machines(name) => {
            " If this is the iii app for the computer, update it: an older one does not say that it is a screen."
        }
        _ => "",
    };
    Err(CloudError::new(
        "PERSON_ONLY",
        format!(
            "Only the person says that an agent may go further, and only on a screen: iii cloud in the iii app, or its page in the browser. This came from {from}, so nothing changed.{older}"
        ),
    ))
}

/// `host:pid`, what a program that gives itself no name is called.
fn machines(name: &str) -> bool {
    name.rsplit_once(':').is_some_and(|(host, pid)| {
        !host.is_empty() && !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit())
    })
}

/// What a connection turns out to be, whatever it is called: a relay keeps the functions it is called by when it takes
/// another name.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Behind {
    /// What its name says.
    ItsName,
    /// The worker that runs the person's schedules.
    Cron,
    /// Something that calls for others. In words, for the person.
    Relay(String),
}

/// The functions of what calls whatever it is told: `power::RELAYS`, by what each one hosts.
fn is_relays(function: &str) -> bool {
    const HOSTED: [&str; 4] = [
        "engine::queue::",
        "iii::queue::",
        "iii::durable::",
        "bridge.",
    ];
    HOSTED.iter().any(|start| function.starts_with(start))
        || function
            .split_once("::")
            .is_some_and(|(worker, _)| crate::power::is_relay(worker))
}

/// Of the connection being served, or of the one with this id. The engine not saying changes nothing here: this is for
/// what anybody at this machine could always call, and only what is seen to be a relay is refused.
pub(crate) async fn behind(ctx: &Ctx, name: &str, id: Option<&str>) -> Behind {
    let Some(id) = id.map(str::to_owned).or_else(worker_id) else {
        return Behind::ItsName;
    };
    let functions = match hosted(ctx, name, &id).await {
        Hosted::All(all) | Hosted::Some(all) => all,
        Hosted::Another => {
            return Behind::Relay(format!(
                "`{}`, a name that another connection has",
                crate::moment::clean(name, &[], 80)
            ));
        }
        Hosted::Unknown => return Behind::ItsName,
    };
    let is = |f: &str| {
        format!(
            "`{}`, which hosts `{}`",
            crate::moment::clean(name, &[], 80),
            crate::moment::clean(f, &[], 80)
        )
    };
    if let Some(f) = functions.iter().find(|f| is_relays(f)) {
        return Behind::Relay(is(f));
    }
    if functions.iter().any(|f| f.starts_with("cron::")) {
        return Behind::Cron;
    }
    // With a screen's name, and something of its own that others call.
    match is_screen(name).then(|| not_its_own(name, &functions)) {
        Some(Some(f)) => Behind::Relay(is(f)),
        _ => Behind::ItsName,
    }
}

// ------------------------------------------------------------------ the answer that has to come back

/// How long the person's own screen has to send it back.
const CONFIRM_SECONDS: u64 = 60;
/// How many are out at once: nobody presses more.
const CONFIRMS_MAX: usize = 64;

struct Confirm {
    word: String,
    handoff: String,
    environment: String,
    reach: Reach,
    worker_id: String,
    /// The chat that would have the power, as it was when this was given out.
    chat: Option<String>,
    until: Instant,
}

/// What the worker answered to a first call, and to which connection. In memory, and nowhere else: never in the
/// worker's file, in a record, in a log or in an error.
#[derive(Default)]
pub struct Confirms(Mutex<Vec<Confirm>>);

pub(crate) fn confirm_again() -> CloudError {
    CloudError::new(
        "CONFIRM_AGAIN",
        "That took too long, or this hand-off changed meanwhile. Nothing changed: say again that its agent may act on production.",
    )
}

impl Confirms {
    fn all(&self) -> std::sync::MutexGuard<'_, Vec<Confirm>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        all.retain(|c| c.until > now);
        all
    }

    /// For this hand-off as it is now, for this one connection, once. The one it had before is over.
    pub(crate) fn give(&self, ctx: &Ctx, h: &Handoff, reach: Reach, screen: &Screen) -> String {
        let word = new_id();
        let mut all = self.all();
        all.retain(|c| c.handoff != h.id || c.worker_id != screen.worker_id);
        let extra = (all.len() + 1).saturating_sub(CONFIRMS_MAX);
        all.drain(..extra);
        all.push(Confirm {
            word: word.clone(),
            handoff: h.id.clone(),
            environment: h.environment_id.clone(),
            reach,
            worker_id: screen.worker_id.clone(),
            chat: chat_of(h).cloned(),
            until: Instant::now() + ctx.secs(CONFIRM_SECONDS),
        });
        word
    }

    /// Whether it is the answer that this connection got for this. Said once by a screen, right or wrong, it is over.
    pub(crate) fn take(&self, word: &str, h: &Handoff, reach: Reach, screen: &Screen) -> Res<()> {
        let mut all = self.all();
        let said = all
            .iter()
            .position(|c| c.word == word)
            .map(|at| all.remove(at));
        let right = said.is_some_and(|c| {
            c.handoff == h.id
                && c.environment == h.environment_id
                && c.reach == reach
                && c.worker_id == screen.worker_id
                && c.chat.as_ref() == chat_of(h)
        });
        match right {
            true => Ok(()),
            false => Err(confirm_again()),
        }
    }

    /// The person is about to give this one production: a second press is about the same hand-off.
    pub(crate) fn waits(&self, handoff: &str) -> bool {
        self.all().iter().any(|c| c.handoff == handoff)
    }

    /// The connection it was given to named the hand-off's chat meanwhile.
    pub(crate) fn chat_named(&self, handoff: &str, chat: &str) {
        let by = worker_id();
        for c in self.all().iter_mut() {
            if c.handoff == handoff && Some(&c.worker_id) == by.as_ref() {
                c.chat = Some(chat.to_string());
            }
        }
    }

    /// Somebody took power away, or ended it: what was about to give more is over.
    pub(crate) fn forget(&self, handoff: &str) {
        self.all().retain(|c| c.handoff != handoff);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(name: &str, functions: &[&str]) -> bool {
        let all: Vec<String> = functions.iter().map(|f| f.to_string()).collect();
        not_its_own(name, &all).is_none()
    }

    /// What each screen registers, copied from it: `EngineSession.kt`, `EngineSession.swift`, the desktop's `engine.rs`
    /// and `term/mod.rs`, and the ADE's `iii-client.ts`.
    #[test]
    fn each_screens_own_handlers_are_known() {
        let android = "ide-android-4f2a9c1e7b30-0a1b2c3d";
        assert!(own(
            android,
            &[
                "iii::shell-ui::pty-output::console-android-4f2a9c1e7b30-0a1b2c3d",
                "iii::agent-ui::on-created::android-12::console-android-4f2a9c1e7b30-0a1b2c3d",
            ]
        ));
        assert!(own(
            "ide-apple-4F2A9C1E7B30-0a1b2c3d",
            &["iii::ide-apple-ui::pty-output::console-apple-4F2A9C1E7B30-0a1b2c3d"]
        ));
        assert!(own(
            "iii-desktop-0a1b2c3d",
            &[
                "iii-desktop::on-event::0a1b2c3d4e5f",
                "iii::tmux-ui::pty-output::console-desktop-99aabbcc",
            ]
        ));
        assert!(own(
            "browser:0a1b2c3d",
            &[
                "iii-cloud::ui::on-change::console-3f0e8a52-7c1b-4e0e-9a53-0c5b8f3f7a11",
                "traces::live::console-3f0e8a52-7c1b-4e0e-9a53-0c5b8f3f7a11",
            ]
        ));
        assert!(own("browser:0a1b2c3d", &["x::console-mb2k1x9q-8f3k2a"]));

        // Another's, or one that others call.
        for (name, functions) in [
            (
                android,
                vec!["iii::shell-ui::pty-output::console-android-4f2a9c1e7b30-ffffffff"],
            ),
            (
                android,
                vec!["app::run::console-android-4f2a9c1e7b30-0a1b2c3d"],
            ),
            (
                "iii-desktop-0a1b2c3d",
                vec!["iii-desktop::on-event::0a1b2c3d4e5f", "x::y"],
            ),
            ("iii-desktop-0a1b2c3d", vec!["iii-desktop::on-event::x"]),
            ("browser:0a1b2c3d", vec!["engine::queue::enqueue"]),
            ("browser:0a1b2c3d", vec!["app::run"]),
            ("browser:0a1b2c3d", vec!["x::console-"]),
            (
                "browser:0a1b2c3d",
                vec!["x::console-aaaaaaaa", "y::console-bbbbbbbb"],
            ),
            (
                "browser:0a1b2c3d",
                vec!["x::console-aaaaaaaa", "queue::define"],
            ),
        ] {
            assert!(!own(name, &functions), "{name}: {functions:?}");
        }
    }

    #[test]
    fn a_relay_is_known_by_what_it_hosts() {
        for f in [
            "queue::define",
            "engine::queue::enqueue",
            "iii::durable::publish",
            "code-runner::run",
            "sandbox-code-runner::run",
            "fp::pipe",
            "harness::send",
            "bridge.invoke",
            "mesh::nodes::list",
        ] {
            assert!(is_relays(f), "{f}");
        }
        for f in ["orders::create", "iii-cloud::deploy", "fpx::run", "ping"] {
            assert!(!is_relays(f), "{f}");
        }
    }

    #[test]
    fn a_program_without_a_name_has_the_machines() {
        assert!(machines("anas-laptop:4242"));
        for name in ["browser:0a1b2c3d", "my-worker", ":4", "box:", "box:4x"] {
            assert!(!machines(name), "{name}");
        }
    }
}
