//! Who may use an account: the person, at one of iii's own screens. A worker
//! that calls for somebody else does not say for whom.

use std::time::Duration;

use iii_sdk::InvocationCtx;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::relay::Calls;
use crate::fs::error::FsError;
use crate::worktree::list::refuse;

const WORKERS: &str = "engine::workers::list";
const WORKER: &str = "engine::workers::info";
/// What the harness writes in a call it makes for an agent.
const AGENT: &str = "__harness_session";
/// The engine can be slower with a name than a page with its first call.
const TRIES: u32 = 4;
/// A screen that just came back has its name before its handlers.
const FOR_HANDLERS: Duration = Duration::from_secs(2);
const BETWEEN: Duration = Duration::from_millis(50);
const SOON: Duration = Duration::from_secs(5);

/// Refuses every call that is not one of a screen by itself.
pub async fn only_the_person(
    calls: &dyn Calls,
    call: Option<&InvocationCtx>,
) -> Result<(), FsError> {
    let caller = match direct(call) {
        Some((id, Some(name))) => Some((id, name.to_string())),
        Some((id, None)) => name_of(calls, id).await.map(|name| (id, name)),
        None => None,
    };
    let is_theirs = match caller {
        Some((id, name)) => is_screen(&name) && hosts_a_screen(calls, &name, id).await,
        None => false,
    };
    is_theirs.then_some(()).ok_or_else(|| {
        refuse(
            "only the person can use the github worker's account, on a screen of iii: ask them to \
             clone it there",
        )
    })
}

/// The connection a call came from and its name, as the engine gave them.
/// `None` for one through an observer, for an agent's, and for nobody's.
fn direct(call: Option<&InvocationCtx>) -> Option<(&str, Option<&str>)> {
    let call = call.filter(|call| call.activation.is_none())?;
    let mark = call.metadata.as_ref().and_then(|all| all.get(AGENT));
    if mark.is_some_and(|mark| !mark.is_null()) {
        return None;
    }
    let caller = call.caller.as_ref()?;
    let name = caller.worker_name.as_deref().filter(|n| !n.is_empty());
    Some((caller.worker_id.as_deref()?, name))
}

async fn name_of(calls: &dyn Calls, id: &str) -> Option<String> {
    for again in 0..TRIES {
        if again > 0 {
            tokio::time::sleep(BETWEEN).await;
        }
        let list = calls.call(WORKERS, json!({}), SOON).await.ok()?;
        let mut all = list["workers"].as_array()?.iter();
        let name = all.find(|worker| worker["id"] == id).map(|w| &w["name"]);
        if let Some(name) = name.and_then(Value::as_str).filter(|n| !n.is_empty()) {
            return Some(name.to_string());
        }
    }
    None
}

/// Whether all that connection `id` hosts are handlers a screen of this name
/// has, and there is one. A queue, say, can be given a screen's name, and still
/// hosts what it is called by.
async fn hosts_a_screen(calls: &dyn Calls, name: &str, id: &str) -> bool {
    let end = Instant::now() + FOR_HANDLERS;
    loop {
        let info = calls.call(WORKER, json!({ "name": name }), SOON).await;
        let functions = info.as_ref().ok().and_then(|info| hosted(info, id));
        if let Some(functions) = functions.filter(|all| !all.is_empty()) {
            return are_a_screens(name, &functions);
        }
        if Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(BETWEEN).await;
    }
}

/// What the connection hosts. `None` when that is another one, or when the
/// engine counts more than it names.
fn hosted<'a>(info: &'a Value, id: &str) -> Option<Vec<&'a str>> {
    let all = info["functions"].as_array()?;
    let names = all.iter().map(|one| one["function_id"].as_str());
    let names: Vec<&str> = names.collect::<Option<_>>()?;
    let worker = &info["worker"];
    (worker["id"] == id && worker["function_count"] == names.len()).then_some(names)
}

/// Whether a screen of this name registers each of these for itself, by the
/// rules of `iii-cloud/src/screen.rs`: a handler's id ends in what only that
/// one connection is called.
fn are_a_screens(name: &str, functions: &[&str]) -> bool {
    let is_word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    // `iii::<ui>::<event>[::…]::console-android-<device>-<8 hex>`; Android's
    // hears the person at `app::voice-<word>::android-<device>-<8 hex>-<n>`.
    if let Some(device) = name.strip_prefix("ide-") {
        let end = format!("::console-{device}");
        let hears = |f: &str| {
            let (what, whose) = f.strip_prefix("app::voice-")?.split_once("::")?;
            let n = whose.strip_prefix(device)?.strip_prefix('-')?;
            Some(is_word(what) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        return functions
            .iter()
            .all(|f| f.starts_with("iii::") && f.ends_with(&end) || hears(f) == Some(true));
    }
    // Its events, what it hears, and a terminal's output.
    if name.starts_with("iii-desktop-") {
        let is_its = |f: &str| {
            let (what, id) = f.strip_prefix("iii-desktop::")?.split_once("::")?;
            Some(is_word(what) && (is_hex(id, 32) || what == "on-event" && is_hex(id, 12)))
        };
        let is_a_terminals = |f: &str| {
            let (_, id) = f.strip_prefix("iii::")?.rsplit_once("::console-desktop-")?;
            Some(is_hex(id, 8))
        };
        return functions
            .iter()
            .all(|f| is_its(f) == Some(true) || is_a_terminals(f) == Some(true));
    }
    // The page: `<event>::console-<id>`, with one id for all.
    let end = |f: &str| Some(f.rsplit_once("::")?.1.to_string());
    let page = functions.first().and_then(|f| end(f));
    let has_id = page
        .as_deref()
        .and_then(|end| end.strip_prefix("console-"))
        .is_some_and(|id| {
            id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    has_id && functions.iter().all(|f| end(f) == page)
}

fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| b"0123456789abcdef".contains(&b))
}

/// The names iii's screens connect with, as `iii-cloud/src/screen.rs` has
/// them: the page, and the apps on Android, on Apple's devices and on a
/// computer.
fn is_screen(name: &str) -> bool {
    let digits = |text: &str| is_hex(text, 8);
    let device = |text: &str| {
        (1..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    if let Some(rest) = ["browser:", "iii-desktop-"]
        .iter()
        .find_map(|start| name.strip_prefix(start))
    {
        return digits(rest);
    }
    ["ide-android-", "ide-apple-"]
        .iter()
        .find_map(|start| name.strip_prefix(start)?.split_once('-'))
        .is_some_and(|(id, end)| device(id) && digits(end))
}

#[cfg(test)]
pub fn a_call(caller: Value) -> InvocationCtx {
    InvocationCtx {
        function_id: super::CLONE_WITH_ACCOUNT_FN_ID.into(),
        invocation_id: "i-1".into(),
        caller: serde_json::from_value(caller).unwrap(),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

/// What the engine says of a connection that hosts these.
#[cfg(test)]
pub fn hosting(id: &str, functions: &[&str]) -> Value {
    let named = functions.iter().map(|f| json!({ "function_id": f }));
    json!({
        "worker": { "id": id, "function_count": functions.len() },
        "functions": named.collect::<Vec<_>>(),
        "observers": [],
    })
}

/// What [`a_screen`] hosts.
#[cfg(test)]
pub const A_PAGES: &str = "ade::on-changed::console-0a1b2c3d4e";

/// The person's, in the web page.
#[cfg(test)]
pub fn a_screen() -> InvocationCtx {
    a_call(json!({ "worker_id": "w-1", "worker_name": "browser:0a1b2c3d" }))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use async_trait::async_trait;
    use iii_sdk::errors::Error;

    use super::*;

    /// An engine that has `w-late`'s name from the third time it is asked, and
    /// what a connection hosts from the second.
    struct Engine {
        asked: AtomicU32,
        info: Value,
        late: bool,
    }

    impl Engine {
        fn with(info: Value) -> Self {
            Self {
                asked: AtomicU32::default(),
                info,
                late: false,
            }
        }
    }

    #[async_trait]
    impl Calls for Engine {
        async fn call(&self, function: &str, _: Value, _: Duration) -> Result<Value, Error> {
            let before = self.asked.fetch_add(1, Ordering::SeqCst);
            if function == WORKER {
                return Ok(match self.late && before == 0 {
                    true => hosting("w-1", &[]),
                    false => self.info.clone(),
                });
            }
            assert_eq!(function, WORKERS);
            let late = match before {
                0 | 1 => Value::Null,
                _ => "browser:0a1b2c3d".into(),
            };
            Ok(json!({ "workers": [
                { "id": "w-late", "name": late },
                { "id": "w-queue", "name": "queue" },
            ] }))
        }
    }

    async fn may(call: Option<&InvocationCtx>) -> bool {
        let engine = Engine::with(hosting("w-1", &[A_PAGES]));
        only_the_person(&engine, call).await.is_ok()
    }

    async fn may_with(name: &str, info: Value) -> bool {
        let call = a_call(json!({ "worker_id": "w-1", "worker_name": name }));
        only_the_person(&Engine::with(info), Some(&call))
            .await
            .is_ok()
    }

    #[tokio::test(start_paused = true)]
    async fn the_person_may_at_every_screen() {
        let screens: [(&str, &[&str]); 4] = [
            ("browser:0a1b2c3d", &[A_PAGES, "a::b::console-0a1b2c3d4e"]),
            (
                "ide-android-pixel9-0a1b2c3d",
                &[
                    "iii::ade::on-changed::x::console-android-pixel9-0a1b2c3d",
                    "app::voice-heard::android-pixel9-0a1b2c3d-12",
                ],
            ),
            (
                "ide-apple-iPhone17-0a1b2c3d",
                &["iii::ade::on-changed::console-apple-iPhone17-0a1b2c3d"],
            ),
            (
                "iii-desktop-0a1b2c3d",
                &[
                    "iii-desktop::on-event::0a1b2c3d4e5f",
                    "iii-desktop::voice::0a1b2c3d4e5f0a1b2c3d4e5f0a1b2c3d",
                    "iii::terminal::on-output::console-desktop-0a1b2c3d",
                ],
            ),
        ];
        for (name, functions) in screens {
            assert!(may_with(name, hosting("w-1", functions)).await, "{name}");
        }
        let late = a_call(json!({ "worker_id": "w-late" }));
        let engine = Engine::with(hosting("w-late", &[A_PAGES]));
        assert!(only_the_person(&engine, Some(&late)).await.is_ok());
        // One that just came back has its name before its handlers.
        let engine = Engine {
            late: true,
            ..Engine::with(hosting("w-1", &[A_PAGES]))
        };
        assert!(only_the_person(&engine, Some(&a_screen())).await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_screens_name_alone_is_not_enough() {
        let page = "browser:0a1b2c3d";
        let android = "ide-android-pixel9-0a1b2c3d";
        let desktop = "iii-desktop-0a1b2c3d";
        let odd: [(&str, &[&str]); 10] = [
            (page, &[]),
            (page, &["queue::enqueue"]),
            (page, &[A_PAGES, "queue::enqueue"]),
            (page, &[A_PAGES, "a::b::console-another00"]),
            (page, &["a::b::console-short"]),
            (android, &[A_PAGES]),
            (android, &["iii::a::b::console-android-another-0a1b2c3d"]),
            (android, &["app::voice-heard::android-pixel9-0a1b2c3d-x"]),
            (desktop, &["iii-desktop::on-event::0a1b2c3d"]),
            (desktop, &["queue::a::console-desktop-0a1b2c3d"]),
        ];
        for (name, functions) in odd {
            let info = hosting("w-1", functions);
            assert!(!may_with(name, info).await, "{name}: {functions:?}");
        }
        // Another connection, more than is named, and an engine that says nothing.
        assert!(!may_with(page, hosting("w-2", &[A_PAGES])).await);
        let mut more = hosting("w-1", &[A_PAGES]);
        more["worker"]["function_count"] = 2.into();
        assert!(!may_with(page, more).await);
        assert!(!may_with(page, json!({})).await);
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_else_may() {
        assert!(!may(None).await);
        for name in [
            "harness",
            "code-runner",
            "sandbox-code-runner-7",
            "fp",
            "queue",
            "cron",
            "http",
            "mcp-server",
            "ide",
            "browser",
            "host:4711",
            "rbac-proxy:s-1:browser:0a1b2c3d",
            "browser:0a1b2c3",
            "browser:0A1B2C3D",
            "browser:0a1b2c3d ",
            "ide-android--0a1b2c3d",
            "ide-android-0a1b2c3d",
            "iii-desktop-",
        ] {
            assert!(!may_with(name, hosting("w-1", &[A_PAGES])).await, "{name}");
        }
        for caller in [
            Value::Null,
            json!({}),
            // Not what the engine wrote.
            json!({ "worker_name": "browser:0a1b2c3d" }),
            json!({ "worker_id": "w-queue", "worker_name": "" }),
            json!({ "worker_id": "w-gone" }),
        ] {
            assert!(!may(Some(&a_call(caller.clone()))).await, "{caller}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_screens_name_does_not_help_an_agent_or_an_observer() {
        for mark in [json!("s-1"), json!(true), json!("")] {
            let mut call = a_screen();
            call.metadata = Some(json!({ AGENT: mark }));
            assert!(!may(Some(&call)).await, "{mark}");
        }
        let mut call = a_screen();
        call.metadata = Some(json!({ AGENT: null, "other": 1 }));
        assert!(may(Some(&call)).await);
        let observer = json!({ "observer_id": "o-1" });
        call.activation = Some(serde_json::from_value(observer).unwrap());
        assert!(!may(Some(&call)).await);
    }
}
