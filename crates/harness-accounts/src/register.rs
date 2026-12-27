//! `<prefix>::accounts::*` (contract §2.8) over one family's [`Accounts`].

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallAction;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::accounts::Accounts;
use crate::harness::Harness;
use crate::wire::{ChangeKind, Empty, OwnerEvent, Refusal};

/// One function an owner registers, for the worker's README and its tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionSpec {
    /// After `<prefix>::accounts::`.
    pub name: &'static str,
    pub description: &'static str,
}

const ON_CHANGED: &str = "on-changed";

const DESCRIBE: FunctionSpec = FunctionSpec {
    name: "describe",
    description: "Which account families this worker holds and what can be done with them: {contract: 1, families: [{id, name, multi, sign_in, can, runs}], owner, can_own, via?}. The harness worker finds the owners of harness::accounts::* by this function.",
};
const LIST: FunctionSpec = FunctionSpec {
    name: "list",
    description: "The family's accounts as harness::accounts::list answers them: who each is signed in as, its state (ok | signed_out | needs_sign_in | at_limit), its usage, the default one and the sign-ins under way (never their links or codes). Marks the accounts watched for 10 minutes, in which usage goes on being read.",
};
const USAGE_READ: FunctionSpec = FunctionSpec {
    name: "usage::read",
    description: "The usage of the family's accounts, or of one. With refresh it is read now, at most once a minute for each account (or as often as this family is read anyway); one that takes too long is answered as it was read last.",
};
const START: FunctionSpec = FunctionSpec {
    name: "sign_in::start",
    description: "Sign an account in with the harness's own CLI, run in a hidden terminal: answers a SignIn with the page to open (and the code to type on it) once the CLI shows it, within 45 s. Without account it makes a new one, for which client_ref is required; that account goes again when the sign-in ends without done. For an account signing in already it replaces that sign-in; with the client_ref of one under way it answers that one. Errors: not_supported, not_installed, unknown_account, shape_unavailable (with next, the shape to offer), busy, failed.",
};
const STATUS: FunctionSpec = FunctionSpec {
    name: "sign_in::status",
    description: "A sign-in now, or with version as soon as it is past that one, waiting at most wait_ms (up to 25000). One that ended is kept for 60 s, then the error is gone.",
};
const INPUT: FunctionSpec = FunctionSpec {
    name: "sign_in::input",
    description: "Give a sign-in the code its page shows, or the key, and answer once the CLI checked it (up to 60 s). Never logged, kept or sent back. Errors: invalid_code and invalid_key (retry: input, it still waits), rejected and expired (retry: new_link), gone, failed.",
};
const CANCEL: FunctionSpec = FunctionSpec {
    name: "sign_in::cancel",
    description: "Stop a sign-in, its CLI and every process of its group, and remove the account made for it. Answers how it ended: done when it finished all the same.",
};
const SET_DEFAULT: FunctionSpec = FunctionSpec {
    name: "set_default",
    description: "Make an account the one new runs use. Nothing that runs moves. state: switched | unchanged. Errors: not_signed_in (never for the built-in one), unknown_account, not_supported.",
};
const ADD: FunctionSpec = FunctionSpec {
    name: "add",
    description: "Add an account, with a folder of its own, without signing it in.",
};
const UPDATE: FunctionSpec = FunctionSpec {
    name: "update",
    description: "Rename or recolour an account. Its id and folder stay.",
};
const REMOVE: FunctionSpec = FunctionSpec {
    name: "remove",
    description: "Take an account off the list, with delete_files its folder too; where there is only one account, sign it out if the harness can. removed is false when it was gone already. Errors: is_builtin, is_default, signing_in, in_use (something runs on its folder), not_supported.",
};
const CREDENTIAL: FunctionSpec = FunctionSpec {
    name: "credential",
    description: "An account's access token for another worker of this engine. Never logged and never through harness::accounts.",
};
const CHANGED: FunctionSpec = FunctionSpec {
    name: ON_CHANGED,
    description: "Event: something about the family's accounts changed, read list again: {family, change: accounts | default | usage | sign_in, account?, login_id?, state?}. Never a link, a code or a key.",
};

/// The functions [`register`] registers for `harness`, in its order.
pub fn catalog<H: Harness>(harness: &H) -> Vec<FunctionSpec> {
    let mut functions = vec![
        DESCRIBE,
        LIST,
        USAGE_READ,
        START,
        STATUS,
        INPUT,
        CANCEL,
        SET_DEFAULT,
        ADD,
        UPDATE,
        REMOVE,
    ];
    if harness.spec().credential {
        functions.push(CREDENTIAL);
    }
    functions.push(CHANGED);
    functions
}

fn internal() -> Value {
    json!({ "internal": true })
}

/// `call` as a function: the request read, and a refusal as the one JSON
/// object an error's message is (contract §1.2).
fn function<Req, Res, F>(
    spec: FunctionSpec,
    call: impl Fn(Req) -> F + Send + Sync + 'static,
) -> RegisterFunction
where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Res: Serialize + JsonSchema + Send + 'static,
    F: Future<Output = Result<Res, Refusal>> + Send + 'static,
{
    RegisterFunction::new_async(move |request: Req| {
        let answer = call(request);
        async move {
            answer
                .await
                .map_err(|refusal| Error::Handler(refusal.to_string()))
        }
    })
    .description(spec.description)
    .metadata(internal())
}

/// Register the family's functions and its event under
/// `<prefix>::accounts::`, and tell what changes from now on. To call from
/// within the runtime. One family per prefix.
pub fn register<H: Harness>(iii: &IIIClient, prefix: &str, accounts: &Accounts<H>) {
    let id = |spec: FunctionSpec| format!("{prefix}::accounts::{}", spec.name);
    macro_rules! register {
        ($spec:expr, |$accounts:ident, $request:ident| $call:expr, $observable:expr) => {{
            let owned = accounts.clone();
            let registration = function($spec, move |$request| {
                let $accounts = owned.clone();
                async move { $call.await }
            });
            iii.register_function(id($spec), registration.observable($observable));
        }};
    }
    register!(
        DESCRIBE,
        |accounts, request| async {
            let Empty {} = request;
            Ok(accounts.describe())
        },
        true
    );
    register!(LIST, |accounts, request| accounts.list(request), true);
    register!(
        USAGE_READ,
        |accounts, request| accounts.usage_read(request),
        true
    );
    // Not observable: an observer would get links, codes and keys.
    register!(START, |accounts, request| accounts.start(request), false);
    register!(STATUS, |accounts, request| accounts.status(request), false);
    register!(INPUT, |accounts, request| accounts.input(request), false);
    register!(CANCEL, |accounts, request| accounts.cancel(request), false);
    register!(
        SET_DEFAULT,
        |accounts, request| accounts.set_default(request),
        true
    );
    register!(ADD, |accounts, request| accounts.add(request), true);
    register!(UPDATE, |accounts, request| accounts.update(request), true);
    register!(REMOVE, |accounts, request| accounts.remove(request), true);
    if accounts.harness().spec().credential {
        register!(
            CREDENTIAL,
            |accounts, request| accounts.credential(request),
            false
        );
    }

    let format = serde_json::to_value(schemars::schema_for!(OwnerEvent)).unwrap_or_default();
    let changed = id(CHANGED);
    iii.register_function(
        changed.clone(),
        RegisterFunction::new(|event: Value| Ok::<Value, Error>(event))
            .description(CHANGED.description)
            .request_format(format.clone())
            .response_format(format)
            .private()
            .metadata(internal()),
    );
    tokio::spawn(tell(iii.clone(), changed.clone(), accounts.clone()));
    let iii = iii.clone();
    tokio::spawn(accounts.clone().follow(move || iii.is_observed(&changed)));
}

/// Every change, to whoever observes the event.
async fn tell<H: Harness>(iii: IIIClient, id: String, accounts: Accounts<H>) {
    use tokio::sync::broadcast::error::RecvError;
    let mut changes = accounts.changes();
    let family = accounts.harness().spec().id;
    drop(accounts);
    loop {
        let event = match changes.recv().await {
            Ok(event) => event,
            // Too many at once: one that makes them read it all again.
            Err(RecvError::Lagged(_)) => OwnerEvent {
                family: family.into(),
                change: ChangeKind::Accounts,
                account: None,
                login_id: None,
                state: None,
            },
            Err(RecvError::Closed) => return,
        };
        if !iii.is_observed(&id) {
            continue;
        }
        let sent = iii
            .call(CallRequest {
                function_id: id.clone(),
                payload: serde_json::to_value(&event).unwrap_or_default(),
                action: Some(CallAction::Void),
                timeout_ms: None,
            })
            .await;
        if let Err(error) = sent {
            tracing::debug!(%error, id, "an accounts change was not told");
        }
    }
}
