//! The way to iii: the console at the address the person typed, through the
//! worker socket its own page uses (`wire/FORMAT.md`, "Where it goes"). The
//! SDK's connection follows no redirect, takes no certificate the computer
//! doesn't trust, and is never tried again without encryption.
//!
//! What the other side learns is this program's name and version, the `id` of
//! the code and the encrypted package: not the computer's name, and no traces.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, CallRequestWithMetadata, Error, IIIClient, InitOptions, InputStream,
    WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::name::new_program_name;
use crate::{Address, Destination, PutError, Receiver, Refusal, package_id};

mod place;
use place::{Itself, Place};

/// The SDK sends what is in it to every address it connects to.
const TOKEN: &str = "III_TOKEN";

const TO_CONNECT: Duration = Duration::from_secs(15);
const A_MOMENT: Duration = Duration::from_millis(50);
/// Usually it takes a few milliseconds.
const TO_BE_NAMED: Duration = Duration::from_secs(10);
const TO_ANSWER: Duration = Duration::from_secs(20);
/// The receiver waits a minute for a package.
const TO_TAKE: Duration = Duration::from_secs(75);

pub struct Console {
    /// What it is called there, the same until the program ends.
    name: String,
    open: Mutex<Option<Line>>,
}

/// One connection, kept from the question to the package. A second one could come
/// before the engine noticed that the first is gone, and its name with it.
struct Line {
    address: Address,
    name: String,
    iii: IIIClient,
    itself: Itself,
    /// Looked up once for each connection, and used for every call over it.
    place: Option<Place>,
    /// The code that the receiver over there said yes to.
    known: Option<(Receiver, [u8; 16])>,
}

/// Why there is no answer.
enum Without {
    Connection,
    /// The engine refused this program before it asked, or didn't say in time
    /// where this connection is.
    Registration,
    /// The same, when the call was already out: it may have arrived.
    RegistrationSince,
    /// It connected again, and there was no second yes to the code. Nothing was
    /// sent.
    Yes,
    /// Nobody there has the function.
    Function,
    /// There was an error in place of an answer.
    Consent,
    /// None came, or none that the format knows.
    Answer,
}

type Said = Result<Result<(), Refusal>, Without>;

impl Console {
    /// `None` while there is a token in the environment: it is for the person's
    /// own engine, and the address can be anybody's. Also `None` where the
    /// system has no random numbers.
    #[must_use]
    pub fn new() -> Option<Self> {
        if std::env::var_os(TOKEN).is_some() {
            return None;
        }
        Some(Self {
            name: new_program_name()?,
            open: Mutex::default(),
        })
    }

    /// Takes the token out of the environment first.
    ///
    /// # Safety
    /// No other thread may run yet, as for [`std::env::remove_var`].
    #[must_use]
    pub unsafe fn without_token() -> Option<Self> {
        // SAFETY: as the caller promises.
        unsafe { std::env::remove_var(TOKEN) };
        Self::new()
    }

    /// Ends the connection. The next call makes a new one.
    pub async fn close(&self) {
        end(&mut *self.open.lock().await).await;
    }
}

async fn end(open: &mut Option<Line>) {
    if let Some(line) = open.take() {
        line.iii.shutdown_async().await;
    }
}

/// What to do with the connection after an answer, or none.
async fn after(open: &mut Option<Line>, said: Said) -> Said {
    // After an answer it is good for the next call.
    if !matches!(
        said,
        Ok(_) | Err(Without::Function | Without::Consent | Without::Yes)
    ) {
        end(open).await;
    }
    said
}

/// The connection to this address.
async fn line<'a>(open: &'a mut Option<Line>, address: &Address, name: &str) -> &'a mut Line {
    if open.as_ref().is_some_and(|line| line.address != *address) {
        end(open).await;
    }
    open.get_or_insert_with(|| Line::to(address, name))
}

impl Line {
    fn to(address: &Address, name: &str) -> Self {
        let iii = connect(address, name);
        Self {
            address: address.clone(),
            name: name.to_string(),
            itself: Itself::register(&iii, name),
            iii,
            place: None,
            known: None,
        }
    }

    /// The namespace this connection is in. When the SDK has connected again, it
    /// is looked up again, and the yes to the code doesn't count any more.
    async fn namespace(&mut self) -> Result<String, Without> {
        match tokio::time::timeout(TO_CONNECT, connected(&self.iii)).await {
            Ok(Ok(())) => {}
            Ok(Err(Error::RegistrationRejected { .. })) => return Err(Without::Registration),
            Ok(Err(_)) | Err(_) => return Err(Without::Connection),
        }
        if let Some(place) = &self.place {
            let now = self.itself.is_in(&self.iii, &place.namespace).await;
            if now.as_ref() == Some(place) {
                return Ok(place.namespace.clone());
            }
        }
        let find = self.itself.find(&self.iii, &self.name);
        let Ok(Ok(place)) = tokio::time::timeout(TO_BE_NAMED, find).await else {
            // It may have been lost only a moment ago.
            return Err(if self.is_lost() {
                Without::Connection
            } else {
                Without::Registration
            });
        };
        let namespace = place.namespace.clone();
        if self.place.as_ref() != Some(&place) {
            self.known = None;
        }
        self.place = Some(place);
        Ok(namespace)
    }

    /// Without one, and not because the engine refused this program.
    fn is_lost(&self) -> bool {
        self.iii.get_connection_state() != IIIConnectionState::Connected
            && self.iii.fatal_error().is_none()
    }

    async fn knows(&mut self, receiver: Receiver, id: [u8; 16]) -> Said {
        self.known = None;
        let namespace = self.namespace().await?;
        let function = format!("{}::knows", name(receiver));
        let payload = json!({ "id": URL_SAFE_NO_PAD.encode(id) });
        let said = call(&self.iii, namespace, function, payload, TO_ANSWER).await;
        if matches!(said, Ok(Ok(()))) {
            self.known = Some((receiver, id));
        }
        said
    }

    /// Goes only to where the yes came from.
    async fn put(&mut self, receiver: Receiver, id: [u8; 16], package: Vec<u8>) -> Said {
        for _ in 0..2 {
            let namespace = self.namespace().await?;
            if self.known == Some((receiver, id)) {
                let function = format!("{}::receive", name(receiver));
                let payload = json!({ "package": InputStream::from_bytes(package) });
                return call(&self.iii, namespace, function, payload, TO_TAKE).await;
            }
            if !matches!(self.knows(receiver, id).await, Ok(Ok(()))) {
                break;
            }
        }
        Err(Without::Yes)
    }
}

/// The receiver's name, by the kind the code names, and never from elsewhere.
fn name(receiver: Receiver) -> &'static str {
    match receiver {
        Receiver::Browser => "browser::sign-ins",
        Receiver::Account => "web-sessions::sign-ins",
    }
}

/// `ws` only where the address is `http`, which is this computer itself.
fn socket(address: &Address) -> String {
    let address = address.as_str();
    match address.strip_prefix("https://") {
        Some(rest) => format!("wss://{rest}/ws"),
        None => format!("ws://{}/ws", address.trim_start_matches("http://")),
    }
}

fn connect(address: &Address, name: &str) -> IIIClient {
    register_worker(
        &socket(address),
        InitOptions {
            // Every field, since the defaults say what this computer is called.
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: name.to_string(),
                os: String::new(),
                description: None,
                pid: None,
                telemetry: None,
                isolation: None,
                namespace: None,
            }),
            otel: Some(iii_helpers::observability::OtelConfig {
                enabled: Some(false),
                ..Default::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    )
}

/// Until the engine is there.
async fn connected(iii: &IIIClient) -> Result<(), Error> {
    iii.wait_until_registered(TO_CONNECT).await?;
    // One that was kept can be on its way back.
    while iii.get_connection_state() != IIIConnectionState::Connected {
        if let Some(error) = iii.fatal_error() {
            return Err(error);
        }
        tokio::time::sleep(A_MOMENT).await;
    }
    Ok(())
}

/// The SDK doesn't tell why there is none.
fn no_connection(address: &Address) -> PutError {
    if address.as_str().starts_with("https://") {
        PutError::NoSafeConnection
    } else {
        PutError::Unreachable
    }
}

/// `yes`, or the refusal by its name.
fn read(answer: &Value) -> Option<Result<(), Refusal>> {
    let said = answer.get("answer")?.as_str()?;
    if said == "yes" {
        return Some(Ok(()));
    }
    Refusal::ALL
        .into_iter()
        .find(|refusal| refusal.name() == said)
        .map(Err)
}

async fn call(
    iii: &IIIClient,
    namespace: String,
    function: String,
    payload: Value,
    patience: Duration,
) -> Said {
    let call = CallRequestWithMetadata::from(CallRequest::new(function, payload))
        .namespace(namespace)
        .timeout(patience);
    match iii.call(call).await {
        Ok(answer) => read(&answer).ok_or(Without::Answer),
        // Its words stay here: they are the other side's.
        Err(Error::Remote { code, .. }) if code == "function_not_found" => Err(Without::Function),
        Err(_) if iii.fatal_error().is_some() => Err(Without::RegistrationSince),
        Err(Error::Remote { .. }) => Err(Without::Consent),
        Err(_) => Err(Without::Answer),
    }
}

impl Destination for Console {
    async fn knows(
        &self,
        address: &Address,
        receiver: Receiver,
        id: [u8; 16],
    ) -> Result<(), PutError> {
        let mut open = self.open.lock().await;
        let line = line(&mut open, address, &self.name).await;
        let said = line.knows(receiver, id).await;
        match after(&mut open, said).await {
            Ok(answer) => answer.map_err(PutError::Refused),
            Err(Without::Connection) => Err(no_connection(address)),
            Err(Without::Function) => Err(PutError::Refused(Refusal::OtherCode)),
            Err(Without::Registration | Without::RegistrationSince) => Err(PutError::NotRegistered),
            Err(Without::Consent) => Err(PutError::NotAllowed),
            Err(Without::Answer | Without::Yes) => Err(PutError::BrokenOff),
        }
    }

    async fn put(
        &self,
        address: &Address,
        receiver: Receiver,
        package: Vec<u8>,
    ) -> Result<(), PutError> {
        let id = package_id(&package).map_err(|_| PutError::NotSent)?;
        let mut open = self.open.lock().await;
        let line = line(&mut open, address, &self.name).await;
        let said = line.put(receiver, id, package).await;
        match after(&mut open, said).await {
            Ok(answer) => answer.map_err(PutError::Refused),
            Err(Without::Connection) => Err(no_connection(address)),
            Err(Without::Function) => Err(PutError::Refused(Refusal::OtherCode)),
            Err(Without::Registration) => Err(PutError::NotRegistered),
            Err(Without::Yes) => Err(PutError::NotSent),
            // Each of these can come after the package did.
            Err(Without::RegistrationSince | Without::Consent | Without::Answer) => {
                Err(PutError::BrokenOff)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_is_at_the_typed_address_and_as_encrypted() {
        for (address, at) in [
            ("https://iii.example.com", "wss://iii.example.com/ws"),
            (
                "https://iii.example.com:8443",
                "wss://iii.example.com:8443/ws",
            ),
            ("http://localhost:3113", "ws://localhost:3113/ws"),
            ("http://[::1]:3113", "ws://[::1]:3113/ws"),
        ] {
            assert_eq!(socket(&Address::parse(address).unwrap()), at);
        }
    }

    #[test]
    fn an_answer_is_yes_or_a_refusal_the_format_knows() {
        assert_eq!(read(&json!({ "answer": "yes" })), Some(Ok(())));
        for refusal in Refusal::ALL {
            let answer = json!({ "answer": refusal.name() });
            assert_eq!(read(&answer), Some(Err(refusal)));
        }
        for other in [
            json!({ "answer": "Yes" }),
            json!({}),
            json!("yes"),
            json!(null),
        ] {
            assert_eq!(read(&other), None, "{other}");
        }
    }
}
