//! Whether a call comes from one of the person's screens, by the name its
//! connection has. It keeps out agents, scripts and `iii call`. A program that
//! connects by itself chooses its name: that one isn't kept out.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::time::Instant;

/// As `iii-cloud/src/screen.rs` knows them: the console and what runs in it, the
/// iii app on a phone or a tablet, and the one for the computer.
const SCREENS: [&str; 4] = ["browser:", "ide-android-", "ide-apple-", "iii-desktop-"];

pub fn is_calling() -> bool {
    let call = iii_sdk::current_invocation();
    call.is_some_and(|call| {
        let worker = call.caller.and_then(|caller| caller.worker_name);
        call.activation.is_none() && is_screen(worker.as_deref().unwrap_or_default())
    })
}

/// Which of them a connection's name says it is, in words. In a name, a device's
/// id is letters and digits, and the end eight hexadecimal digits.
pub fn place(name: &str) -> Option<&'static str> {
    let device =
        |t: &str| !t.is_empty() && t.len() <= 40 && t.bytes().all(|b| b.is_ascii_alphanumeric());
    let of_device = |rest: &str| {
        rest.split_once('-')
            .is_some_and(|(id, end)| device(id) && hex(end, 8))
    };
    let at = SCREENS.iter().position(|start| {
        name.strip_prefix(start).is_some_and(|rest| {
            if start.starts_with("ide-") {
                of_device(rest)
            } else {
                hex(rest, 8)
            }
        })
    })?;
    Some(PLACES[at])
}

const PLACES: [&str; 4] = [
    "a page of iii's console",
    "the iii app on Android",
    "the iii app on iPhone or iPad",
    "the iii app on a computer",
];

pub fn is_screen(name: &str) -> bool {
    place(name).is_some()
}

fn hex(text: &str, digits: usize) -> bool {
    text.len() == digits
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ── what a connection hosts ─────────────────────────────────────────────

/// Asks the engine about the connection of this name. `None`: it didn't say.
pub type Connections = Arc<dyn Fn(String) -> BoxFuture<'static, Option<Value>> + Send + Sync>;

/// One that just came back registers its handlers after its name: it is asked
/// again for so long.
const ASKED_FOR: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_millis(50);

pub fn from_engine(iii: Arc<IIIClient>) -> Connections {
    Arc::new(move |name| {
        let iii = iii.clone();
        Box::pin(async move {
            let request = CallRequest {
                function_id: "engine::workers::info".to_string(),
                payload: json!({ "name": name }),
                action: None,
                timeout_ms: Some(2_000),
            };
            iii.call(request).await.ok()
        })
    })
}

/// The connection of the call being served: its name, and what the engine calls
/// it.
pub fn calling() -> Option<(String, String)> {
    let caller = iii_sdk::current_invocation()?.caller?;
    Some((caller.worker_name?, caller.worker_id?))
}

/// Whether the connection of this name is one of the person's screens, as far as
/// one can show it: it hosts the handlers such a screen registers for itself, and
/// nothing that others call. A worker that passes calls on can take a screen's
/// name, and still hosts what it is called by. `id` is the connection that is
/// meant, where that is known.
pub async fn check(connections: &Connections, name: &str, id: Option<&str>) -> Result<(), String> {
    if !is_screen(name) {
        return Err("it doesn't come from one of the person's screens".into());
    }
    let until = Instant::now() + ASKED_FOR;
    loop {
        if let Some(functions) = hosted(connections, name, id).await? {
            return match not_its_own(name, &functions) {
                None => Ok(()),
                Some(_) => {
                    Err("it comes from something that others can call, and no screen".into())
                }
            };
        }
        if Instant::now() >= until {
            return Err("iii can't say now that it comes from one of the person's screens".into());
        }
        tokio::time::sleep(WAIT).await;
    }
}

/// All it hosts. `None` when the engine didn't say yet, or it hosts nothing yet.
async fn hosted(
    connections: &Connections,
    name: &str,
    id: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    let Some(info) = connections(name.to_string()).await else {
        return Ok(None);
    };
    let is = info.pointer("/worker/id").and_then(Value::as_str);
    if id.is_some() && is.is_some() && is != id {
        return Err("another connection has the name it comes from".into());
    }
    let functions = info.get("functions").and_then(Value::as_array);
    let count = info
        .pointer("/worker/function_count")
        .and_then(Value::as_u64);
    let all: Option<Vec<String>> = functions.map(|all| {
        let ids = all.iter().filter_map(|f| f.get("function_id")?.as_str());
        ids.map(str::to_string).collect()
    });
    // Less than the engine counts isn't all.
    Ok(all.filter(|all| is.is_some() && !all.is_empty() && count == Some(all.len() as u64)))
}

/// The first of these functions that isn't a handler the screen of this name
/// registers for itself: each ends in what only that one connection is called.
/// The same as in `iii-cloud/src/screen.rs`.
fn not_its_own<'a>(name: &str, functions: &'a [String]) -> Option<&'a str> {
    let word = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    let mut functions = functions.iter().map(String::as_str);
    if let Some(device) = name.strip_prefix("ide-") {
        let end = format!("::console-{device}");
        let hears = |f: &str| {
            let (what, whose) = f.strip_prefix("app::voice-")?.split_once("::")?;
            let n = whose.strip_prefix(device)?.strip_prefix('-')?;
            Some(word(what) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        let own = |f: &str| (f.starts_with("iii::") && f.ends_with(&end)) || hears(f) == Some(true);
        return functions.find(|f| !own(f));
    }
    if name.starts_with("iii-desktop-") {
        let event = |f: &str| {
            let (what, id) = f.strip_prefix("iii-desktop::")?.split_once("::")?;
            Some(word(what) && (hex(id, 32) || (what == "on-event" && hex(id, 12))))
        };
        let console = |f: &str| {
            let (_, id) = f.strip_prefix("iii::")?.rsplit_once("::console-desktop-")?;
            Some(hex(id, 8))
        };
        return functions.find(|f| event(f) != Some(true) && console(f) != Some(true));
    }
    // One page has one id, which its name doesn't say.
    let end = |f: &'a str| f.rsplit_once("::").map(|(_, end)| end);
    let page = functions.clone().next().and_then(end);
    let id = |end: &str| {
        end.strip_prefix("console-").is_some_and(|id| {
            id.len() >= 8 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    };
    functions.find(|f| end(f) != page || !page.is_some_and(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_persons_screens_are_known_by_name() {
        for name in [
            "browser:0a1b2c3d",
            "ide-android-Pixel9-0a1b2c3d",
            "ide-apple-7F2A-0a1b2c3d",
            "iii-desktop-0a1b2c3d",
        ] {
            assert!(is_screen(name), "{name}");
        }
        for name in [
            "",
            "browser",
            "browser:",
            "host:4711",
            "browser:anything-0a1b2c3d",
            "browser:0A1B2C3D",
            "ide-android--0a1b2c3d",
            "ide-apple-a-b-0a1b2c3d",
            "code-runner",
            "harness",
        ] {
            assert!(!is_screen(name), "{name}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_screen_hosts_its_own_handlers_and_nothing_that_others_call() {
        let says = |functions: Value, count: u64| {
            let connections: Connections = Arc::new(move |_| {
                let info = json!({
                    "worker": { "id": "w1", "function_count": count }, "functions": functions
                });
                Box::pin(async move { Some(info) })
            });
            connections
        };
        let hosts = |ids: &[&str]| {
            let all: Vec<_> = ids.iter().map(|f| json!({ "function_id": f })).collect();
            says(all.into(), ids.len() as u64)
        };
        let page = "browser:0a1b2c3d";
        let own = [
            "devices::on-list::console-5f2e9a10-77aa",
            "ade::on-tab::console-5f2e9a10-77aa",
        ];
        assert_eq!(check(&hosts(&own), page, Some("w1")).await, Ok(()));
        assert_eq!(check(&hosts(&own), page, None).await, Ok(()));
        let phone = "ide-android-a1b2-0a1b2c3d";
        let its = ["iii::devices::changed::console-android-a1b2-0a1b2c3d"];
        assert_eq!(check(&hosts(&its), phone, Some("w1")).await, Ok(()));

        // What passes calls on, under a screen's name.
        for relay in [
            &["engine::queue::enqueue"][..],
            &[own[0], "bridge.invoke"],
            // The handlers of another page.
            &[own[0], "ade::on-tab::console-99999999-77aa"],
        ] {
            assert!(check(&hosts(relay), page, Some("w1")).await.is_err());
        }
        // A page's handlers under a phone's name.
        assert!(check(&hosts(&own), phone, Some("w1")).await.is_err());
        // Another connection, nothing hosted, or not all of it told.
        assert!(check(&hosts(&own), page, Some("w2")).await.is_err());
        assert!(check(&hosts(&[]), page, Some("w1")).await.is_err());
        let some = says(json!([{ "function_id": own[0] }]), 2);
        assert!(check(&some, page, Some("w1")).await.is_err());
        let silent: Connections = Arc::new(|_| Box::pin(async { None }));
        assert!(check(&silent, page, None).await.is_err());
        assert!(check(&hosts(&own), "iii-cli:call", None).await.is_err());
    }
}
