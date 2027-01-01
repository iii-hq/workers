//! Whether the size of a download was said to the person who allows it.
//!
//! The person's own screens have it on the button. Whoever else asks says it
//! in the call: then it is in the question the person is asked about that
//! call, beside the model.

use std::future::Future;
use std::time::Duration;

use iii_sdk::protocol::Caller;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::memory;
use crate::models::ModelSpec;
use crate::problem::Problem;

/// How the names of the person's apps begin: the iii app on Android, on
/// iPhone, iPad and Mac, the one for desktops, and a page in a browser, which
/// the ADE is. The cockpit worker knows them by the same (`cockpit/src/dashboard/caller.rs`).
const APPS: [&str; 4] = ["ide-android-", "ide-apple-", "iii-desktop-", "browser:"];
/// The digits a process id has at most.
const PID: usize = 7;

/// When to look for the name of a caller that had none yet. The engine keeps it
/// a few milliseconds after the connection said it.
const LOOKS: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(20),
    Duration::from_millis(80),
    Duration::from_millis(150),
];

/// Whether the call being answered comes from one of the person's screens. The
/// harness calls for its agents and `iii call` for whoever types it, an agent
/// of Claude Code or Codex too: neither is one, nor is a call the engine
/// doesn't say whose it is.
pub async fn is_calling(iii: &IIIClient) -> bool {
    let caller = iii_sdk::current_invocation().and_then(|invocation| invocation.caller);
    let workers = || {
        let iii = iii.clone();
        async move {
            let request = CallRequest {
                function_id: "engine::workers::list".to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(2_000),
            };
            iii.call(request).await.ok()
        }
    };
    is_from_a_screen(caller, workers).await
}

/// `workers` asks the engine for its list of workers.
async fn is_from_a_screen<Answer: Future<Output = Option<Value>>>(
    caller: Option<Caller>,
    workers: impl Fn() -> Answer,
) -> bool {
    let Some(caller) = caller else { return false };
    if let Some(name) = caller.worker_name {
        return is_screen(&name);
    }
    let Some(connection) = caller.worker_id else {
        return false;
    };
    // A screen that has just connected calls before the engine keeps its name.
    for wait in LOOKS {
        tokio::time::sleep(wait).await;
        let Some(listed) = workers().await else {
            return false;
        };
        let mut listed = listed["workers"].as_array().into_iter().flatten();
        if let Some(name) = listed
            .find(|worker| worker["id"] == connection)
            .and_then(|worker| worker["name"].as_str())
        {
            return is_screen(name);
        }
    }
    // The list leaves out who gives no process id. The phones and the browsers
    // don't; the harness, `iii call` and the workers do. The cockpit worker,
    // which writes who changed what, takes one that it can't name for nobody known.
    true
}

fn is_screen(name: &str) -> bool {
    // `<host>:<process id>` is what the SDK calls a program that gave no name.
    let pid = name.split_once(':').is_some_and(|(_, rest)| {
        (1..=PID).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_digit())
    });
    !pid && APPS.iter().any(|app| name.starts_with(app))
}

/// An error unless `size` is that of the `bytes` that `spec` brings. `again` is
/// what the call says of the model, when it has to say that too.
pub fn size_was_said(
    size: Option<&str>,
    spec: &ModelSpec,
    bytes: u64,
    again: Option<&str>,
) -> Result<(), Problem> {
    let whole = memory::said(bytes);
    let plain = |size: &str| size.replace(' ', "").to_lowercase();
    if size.is_some_and(|size| plain(size) == plain(&whole)) {
        return Ok(());
    }
    let id = again.map(|id| format!("id \"{id}\" and "));
    Err(Problem {
        size_bytes: Some(bytes),
        model: Some(spec.into()),
        ..Problem::new(
            "size_not_said",
            format!(
                "{} takes a download of {whole}. Call again with {}size \"{whole}\", so that who \
                 allows the call sees it. Nothing was downloaded.",
                spec.name,
                id.unwrap_or_default(),
            ),
            &[],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models;

    #[test]
    fn the_persons_screens_are_known_by_name_and_nobody_else() {
        for screen in [
            "browser:387093df",
            "browser:38709312",
            "ide-android-1a2b-3c4d5e6f",
            "ide-apple-1a2b-3c4d5e6f",
            "iii-desktop-1a2b3c4d",
        ] {
            assert!(is_screen(screen), "{screen}");
        }
        for other in [
            "harness",
            "iii-cli:call",
            "fp",
            "mesh",
            "browser",
            "browser:4242",
            "helper",
            "ide-tools",
            "ide-android-emulator:812",
            "iii-desktop",
        ] {
            assert!(!is_screen(other), "{other}");
        }
        // Who may talk is asked of both.
        let home = include_str!("../../cockpit/src/dashboard/caller.rs");
        assert!(home.contains(&format!("const APPS: [&str; 4] = {APPS:?};")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_that_comes_before_its_name_is_told_by_the_list() {
        let caller = |id: Option<&str>| {
            Some(Caller {
                worker_id: id.map(str::to_string),
                ..Caller::default()
            })
        };
        // Its name comes into the list at the third look.
        let named = |name: &'static str| {
            let looks = std::cell::Cell::new(0);
            move || {
                looks.set(looks.get() + 1);
                let known = looks.get() > 2;
                let row = json!({ "id": "c-1", "name": known.then_some(name) });
                async move { Some(json!({ "workers": [{ "id": "c-2", "name": "browser:1" }, row] })) }
            }
        };
        for (name, screen) in [
            ("iii-desktop-1a2b3c4d", true),
            ("harness", false),
            ("iii-cli:call", false),
        ] {
            let told = is_from_a_screen(caller(Some("c-1")), named(name)).await;
            assert_eq!(told, screen, "{name}");
        }
        // A phone or a browser never comes into it.
        let nobody = || async { Some(json!({ "workers": [{ "id": "c-2", "name": "harness" }] })) };
        assert!(is_from_a_screen(caller(Some("c-1")), nobody).await);
        // Nobody says whose the call is.
        assert!(!is_from_a_screen(caller(Some("c-1")), || async { None }).await);
        assert!(!is_from_a_screen(caller(None), nobody).await);
        assert!(!is_from_a_screen(None, nobody).await);
    }

    #[test]
    fn only_the_size_that_comes_is_a_yes_to_it() {
        let tiny = models::find("whisper-tiny").unwrap();
        let bytes = 77_700_000;
        for size in ["78 MB", "78MB", " 78 mb"] {
            assert!(
                size_was_said(Some(size), tiny, bytes, None).is_ok(),
                "{size}"
            );
        }
        for size in [
            None,
            Some(""),
            Some("78"),
            Some("8 MB"),
            Some("780 MB"),
            Some("78 GB"),
        ] {
            let refused = size_was_said(size, tiny, bytes, Some(tiny.id)).unwrap_err();
            assert_eq!(refused.code, "size_not_said");
            assert_eq!(refused.size_bytes, Some(bytes));
            for says in [tiny.name, "id \"whisper-tiny\"", "size \"78 MB\""] {
                assert!(
                    refused.message.contains(says),
                    "{says}: {}",
                    refused.message
                );
            }
        }
    }
}
