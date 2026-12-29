//! Which of the two a call is from that copied sign-ins have to do with: a page
//! of the console, or the program on the other computer. Both are known by the
//! name they connect with, which any connection can take. Everybody else is
//! nobody here, and so is whoever calls for others (`person.rs`).
//!
//! Only the name on the call itself counts. A call that came before the engine
//! had given its caller one is refused, and the next one has it.

use iii_browser_sign_ins::is_program_name;
use iii_sdk::IIIClient;

use crate::person::{self, Asking};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Page,
    Program,
    /// The call has no name on it. Whoever it is can try again.
    Nameless,
    Nobody,
}

/// The console's page connects as `browser:` and eight hexadecimal digits.
fn is_page_name(name: &str) -> bool {
    name.strip_prefix("browser:").is_some_and(|id| {
        id.len() == 8 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn named(name: &str) -> Who {
    if is_page_name(name) {
        Who::Page
    } else if is_program_name(name) {
        Who::Program
    } else {
        Who::Nobody
    }
}

/// The running call.
pub struct Call {
    asking: Asking,
    name: Option<String>,
}

impl Call {
    /// Read in the handler's own task, before it waits for anything.
    pub fn now() -> Self {
        let caller = iii_sdk::current_invocation().and_then(|call| call.caller);
        let name = caller.and_then(|caller| caller.worker_name);
        Self {
            asking: Asking::now(),
            name: name.filter(|name| !name.trim().is_empty()),
        }
    }

    pub async fn who(&self, iii: &IIIClient) -> Who {
        match self.asking.caller(iii).await {
            person::Caller::Agent | person::Caller::Relay => Who::Nobody,
            person::Caller::Nameless => Who::Nameless,
            person::Caller::Other => self.name.as_deref().map_or(Who::Nameless, named),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_page_and_the_program_are_known_by_their_whole_names() {
        assert_eq!(named("browser:0a1b2c3d"), Who::Page);
        assert_eq!(named("copy-sign-ins:0a1b2c3d"), Who::Program);
        for name in [
            "browser",
            "browser:0A1B2C3D",
            "browser:0a1b2c3",
            "browser:0a1b2c3d4",
            "rbac-proxy:s:browser:0a1b2c3d",
            "copy-sign-ins",
            "copy-sign-ins:0a1b2c3d4",
            "laptop:4711",
            "",
        ] {
            assert_eq!(named(name), Who::Nobody, "{name}");
        }
    }

    /// Everything about them but their name, which is a page's.
    #[tokio::test]
    async fn who_calls_for_others_is_nobody_and_a_call_without_a_name_is_nameless() {
        let page = || iii_sdk::InvocationCtx {
            function_id: "browser::sign-ins::load".to_string(),
            invocation_id: "i-1".to_string(),
            caller: Some(iii_sdk::protocol::Caller {
                worker_id: Some("w-1".to_string()),
                worker_name: Some("browser:0a1b2c3d".to_string()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        // Never connected: none of these needs the engine.
        let iii = IIIClient::new("ws://127.0.0.1:9");
        let who = async |call: iii_sdk::InvocationCtx| {
            let call = iii_sdk::scope(call, async { Call::now() }).await;
            call.who(&iii).await
        };
        assert_eq!(who(page()).await, Who::Page);

        let mut observed = page();
        observed.activation = Some(iii_sdk::protocol::Activation {
            observer_id: "o-1".to_string(),
            activation_id: None,
        });
        assert_eq!(who(observed).await, Who::Nobody);

        let mut agent = page();
        agent.metadata = Some(json!({ "__harness_session": "s-1" }));
        assert_eq!(who(agent).await, Who::Nobody);

        let mut nameless = page();
        nameless.caller = Some(iii_sdk::protocol::Caller::default());
        assert_eq!(who(nameless).await, Who::Nameless);
        let mut unsigned = page();
        unsigned.caller = None;
        assert_eq!(who(unsigned).await, Who::Nameless);
    }
}
