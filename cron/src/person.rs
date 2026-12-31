//! Whether a call comes from one of the person's apps, for what only the
//! person may do. The apps are known as the home worker knows them
//! (`home/src/caller.rs`).

use std::time::Duration;

use iii_sdk::InvocationCtx;
use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::reader::SESSION_STAMP;

/// How the names of the person's apps begin: the iii app on Android, on
/// iPhone, iPad and Mac, the one for desktops, and a page in a browser, which
/// the Console is. The home worker knows them by the same (`home/src/caller.rs`).
const APPS: [&str; 4] = ["ide-android-", "ide-apple-", "iii-desktop-", "browser:"];
/// The digits a process id has at most.
const PID: usize = 7;
const ASK: Duration = Duration::from_secs(2);
/// How often, and how far apart, a connection is looked for that has not said
/// its name yet: it does so right after it opens.
const LOOKS: usize = 3;
const APART: Duration = Duration::from_millis(50);

fn is_app(name: &str) -> bool {
    // `<host>:<process id>` is what the SDK calls a program that gave no name.
    let pid = name.split_once(':').is_some_and(|(_, rest)| {
        (1..=PID).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_digit())
    });
    !pid && APPS.iter().any(|app| name.starts_with(app))
}

/// Never for a call that is made for an agent or by an observer.
pub(crate) async fn calls(bus: &dyn Bus, call: Option<InvocationCtx>) -> bool {
    let Some(call) = call else {
        return false;
    };
    let for_a_chat = call.metadata.is_some_and(|m| !m[SESSION_STAMP].is_null());
    if for_a_chat || call.activation.is_some() {
        return false;
    }
    let caller = call.caller.unwrap_or_default();
    let name = match (caller.worker_name, caller.worker_id) {
        (None, Some(connection)) => name_of(bus, &connection).await,
        (name, _) => name,
    };
    name.is_some_and(|name| is_app(&name))
}

/// The name of a connection that had none when it called: the first call of a
/// program can overtake its name.
async fn name_of(bus: &dyn Bus, connection: &str) -> Option<String> {
    for look in 0..LOOKS {
        if look > 0 {
            tokio::time::sleep(APART).await;
        }
        let ask = Outgoing::new("engine::workers::list", json!({}), ASK);
        let answer = bus.call(ask).await.ok()?;
        let mut workers = answer["workers"].as_array().into_iter().flatten();
        let own = workers.find(|worker| worker["id"] == connection);
        if let Some(name) = own.and_then(|worker: &Value| worker["name"].as_str()) {
            return Some(name.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::is_app;

    #[test]
    fn only_the_apps_are_the_persons() {
        for app in [
            "ide-android-pixel",
            "ide-apple-mac",
            "iii-desktop-1",
            "browser:page",
        ] {
            assert!(is_app(app), "{app}");
        }
        // A computer can be called like an app.
        for other in ["acme-sync", "browser:5310", "laptop:5310", "browser", ""] {
            assert!(!is_app(other), "{other}");
        }
    }
}
