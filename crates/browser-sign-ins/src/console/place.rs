//! Which namespace the console put this connection into (`wire/FORMAT.md`,
//! "Where it goes").
//!
//! The engine tells it for the program's name. A name decides nothing: in
//! another namespace somebody else can have the same one. So the program calls
//! a function of its own in the namespace it was told. That function is
//! private, and the engine lets nobody call a private function but the
//! connection that has it. When it runs, the namespace is this connection's.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::{
    CallRequest, CallRequestWithMetadata, Error, IIIClient, RegisterFunction, current_invocation,
};
use serde_json::{Value, json};

/// The engine has no limit of its own.
const MAX_NAMESPACE: usize = 128;
const A_MOMENT: Duration = Duration::from_millis(50);
/// For one answer. Without it the question is asked again.
const FOR_ONE: Duration = Duration::from_secs(2);

/// Where one connection is. After the SDK connected again it is another one.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) namespace: String,
    /// The engine's own name for the connection.
    connection: String,
}

/// The function that only this program can call.
pub(super) struct Itself {
    function: String,
    heard: Arc<Mutex<Option<Place>>>,
}

impl Itself {
    pub(super) fn register(iii: &IIIClient, name: &str) -> Self {
        let function = name.replacen(':', "::", 1);
        let heard = Arc::<Mutex<Option<Place>>>::default();
        let hears = Arc::clone(&heard);
        let handler = move |input: Value| {
            let connection = current_invocation().and_then(|call| call.caller?.worker_id);
            let namespace = input["namespace"].as_str().map(str::to_string);
            *hears.lock().unwrap_or_else(PoisonError::into_inner) =
                namespace
                    .zip(connection)
                    .map(|(namespace, connection)| Place {
                        namespace,
                        connection,
                    });
            Ok::<_, Error>(Value::Null)
        };
        iii.register_function(
            &function,
            RegisterFunction::new(handler)
                .description("Tells this program which namespace it is in.")
                .private()
                .observable(false)
                // The engine has to be the one that lets the call through.
                .local_dispatch(false),
        );
        Self { function, heard }
    }

    fn heard(&self) -> MutexGuard<'_, Option<Place>> {
        self.heard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The connection as it is now, when it is in this namespace.
    pub(super) async fn is_in(&self, iii: &IIIClient, namespace: &str) -> Option<Place> {
        *self.heard() = None;
        let call = CallRequest::new(&self.function, json!({ "namespace": namespace }));
        let call = CallRequestWithMetadata::from(call).namespace(namespace);
        iii.call(call.timeout(FOR_ONE)).await.ok()?;
        self.heard()
            .take()
            .filter(|place| place.namespace == namespace)
    }

    /// Asks until there is an answer that holds. The engine knows the name of a
    /// connection a moment after it is there, and a receiver refuses a call
    /// without one: so nothing else is asked before. Never ends by itself but
    /// when the engine refuses this program.
    ///
    /// Asked by name, since the engine's list of everybody leaves out who gave no
    /// process id.
    pub(super) async fn find(&self, iii: &IIIClient, name: &str) -> Result<Place, Error> {
        loop {
            if let Some(error) = iii.fatal_error() {
                return Err(error);
            }
            let mut info = CallRequest::new("engine::workers::info", json!({ "name": name }));
            info.timeout_ms = Some(FOR_ONE.as_millis() as u64);
            if let Ok(info) = iii.call(info).await
                && let Some(namespace) = namespace_in(&info, name)
                && let Some(place) = self.is_in(iii, &namespace).await
            {
                return Ok(place);
            }
            tokio::time::sleep(A_MOMENT).await;
        }
    }
}

/// The namespace in what the engine says of the connection with this name.
/// `None` when it isn't one Compose would take.
fn namespace_in(info: &Value, name: &str) -> Option<String> {
    let worker = info.get("worker").filter(|worker| worker["name"] == name)?;
    let namespace = worker["namespace"].as_str()?;
    let plain = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
    let good = (1..=MAX_NAMESPACE).contains(&namespace.len()) && namespace.bytes().all(plain);
    good.then(|| namespace.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_namespace_is_the_one_of_the_connection_with_the_name() {
        let of = |name: &str, namespace: &str| {
            let info = json!({ "worker": { "name": name, "namespace": namespace } });
            namespace_in(&info, "me")
        };
        assert_eq!(of("me", "project-a_1").as_deref(), Some("project-a_1"));
        assert_eq!(of("other", "project-a_1"), None);
        for other in ["", "A", "a b", "a::b", "a\n", "\u{e4}", &"a".repeat(129)] {
            assert_eq!(of("me", other), None, "{other:?}");
        }
        for info in [
            json!({ "worker": { "name": "me" } }),
            json!({}),
            json!("me"),
        ] {
            assert_eq!(namespace_in(&info, "me"), None, "{info}");
        }
    }
}
