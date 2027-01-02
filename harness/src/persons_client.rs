//! Whether a call comes from one of the person's own apps.

/// The person's own apps, as they connect to the engine: what comes before a
/// device's id, if it has one, and eight hexadecimal digits.
const CLIENTS: [(&str, bool); 4] = [
    // Every page of the ADE, in a browser or an app (`iii-browser-sdk`).
    ("browser:", false),
    // The iii apps.
    ("ide-android-", true),
    ("ide-apple-", true),
    ("iii-desktop-", false),
];

/// The name of the person's client that makes this call. `None` for an agent,
/// an observer, a worker, or `iii call`, which is `iii-cli:call`; a program that
/// names itself nothing is `<host>:<pid>`.
pub(crate) fn name() -> Option<String> {
    let ctx = iii_sdk::current_invocation();
    if crate::functions::send::is_automated(ctx.as_ref()) {
        return None;
    }
    let name = ctx?.caller?.worker_name?;
    is_client(&name).then_some(name)
}

fn is_client(name: &str) -> bool {
    let random =
        |end: &str| end.len() == 8 && end.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let device = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric());
    CLIENTS.iter().any(|(start, has_device)| {
        name.strip_prefix(start).is_some_and(|rest| {
            if *has_device {
                rest.split_once('-')
                    .is_some_and(|(id, end)| device(id) && random(end))
            } else {
                random(rest)
            }
        })
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use iii_sdk::InvocationCtx;
    use iii_sdk::protocol::{Activation, Caller};
    use serde_json::{Value, json};

    pub(crate) fn call_by(worker: Option<&str>, metadata: Option<Value>) -> InvocationCtx {
        InvocationCtx {
            function_id: "harness::test".into(),
            invocation_id: "inv".into(),
            caller: worker.map(|name| Caller {
                worker_name: Some(name.into()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: None,
        }
    }

    /// A press on a page of the ADE.
    pub(crate) const PAGE: &str = "browser:0a1b2c3d";

    // Prevents: a call of an agent, a worker or the command line taken for a
    // press of the person's.
    #[tokio::test]
    async fn only_the_persons_own_clients_have_a_name() {
        let stamp = crate::clients::engine::session_stamp("s1");
        let mut observer = call_by(Some(PAGE), None);
        observer.activation = Some(Activation {
            observer_id: "obs".into(),
            activation_id: None,
        });
        let mut others = vec![
            call_by(Some(PAGE), Some(stamp)),
            observer,
            call_by(None, None),
        ];
        let names = [
            "iii-cli:call",
            "laptop:4242",
            "browser",
            "browser:1",
            "browser:0a1b2c3d:x",
            "ide-android-0a1b2c3d",
            "code-runner",
            "sandbox-code-runner:0a1b2c3d",
            "harness",
            "",
        ];
        others.extend(names.map(|name| call_by(Some(name), None)));
        for ctx in others {
            let who = format!("{:?}", ctx.caller);
            assert_eq!(iii_sdk::scope(ctx, async { name() }).await, None, "{who}");
        }
        assert_eq!(name(), None);
        for client in [
            PAGE,
            "ide-android-4f2a9c1e7b30-0a1b2c3d",
            "ide-apple-4F2A9C1E7B30-0a1b2c3d",
            "iii-desktop-0a1b2c3d",
        ] {
            let ctx = call_by(Some(client), Some(json!({ "k": 1 })));
            let named = iii_sdk::scope(ctx, async { name() }).await;
            assert_eq!(named.as_deref(), Some(client));
        }
    }
}
