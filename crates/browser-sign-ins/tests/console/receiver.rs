//! Who can be there for the program: a receiver, and somebody who isn't one.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iii_browser_sign_ins::{
    Address, Cookie, Offer, Purpose, Receiver, Refusal, SameSite, Secret, SiteCookies, Sites,
    is_program_name, seal,
};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, InputStream, RegisterFunction};
use serde_json::{Value, json};

use super::iii::connect;

type List<T> = Arc<Mutex<Vec<T>>>;

fn answer(said: Result<(), Refusal>) -> Value {
    json!({ "answer": said.map_or_else(Refusal::name, |()| "yes") })
}

/// Who called, as the engine says it. Lets in the program alone, as a receiver
/// has to.
fn caller() -> Result<String, Error> {
    iii_sdk::current_invocation()
        .and_then(|call| call.caller?.worker_name)
        .filter(|name| is_program_name(name))
        .ok_or_else(|| Error::Handler("not for you".to_string()))
}

pub fn offer(address: &Address) -> Offer {
    let purpose = Purpose {
        receiver: Receiver::Browser,
        address: address.clone(),
        into: "Work".to_string(),
        sites: Sites::Any,
    };
    Offer::new(purpose, Instant::now()).unwrap()
}

/// One made-up cookie, encrypted for this offer.
pub fn package(offer: &Offer) -> Vec<u8> {
    let mut sites = [SiteCookies {
        site: "example.com".to_string(),
        cookies: vec![Cookie {
            host: "example.com".to_string(),
            host_only: true,
            name: Secret::new("made-up-name".to_string()),
            value: Secret::new("made-up-value".to_string()),
            path: "/".to_string(),
            secure: true,
            http_only: true,
            expires: None,
            same_site: SameSite::Lax,
        }],
        left_out: BTreeMap::new(),
        other_hosts: Default::default(),
    }];
    seal(offer.code(), &mut sites).unwrap().package
}

/// The receiving half: an offer behind the two functions.
pub struct StandIn {
    pub iii: IIIClient,
    pub offer: Arc<Mutex<Offer>>,
    /// What it opened.
    pub values: List<String>,
    /// Who was let in, for each call.
    pub callers: List<String>,
    /// Which of the two was called.
    pub calls: List<&'static str>,
}

impl StandIn {
    pub fn new(engine: u16, namespace: Option<&str>, offer: Offer) -> Self {
        let iii = connect(engine, "browser", namespace);
        let offer = Arc::new(Mutex::new(offer));
        let (values, callers, calls) = (List::default(), List::default(), List::default());
        let stand_in = Self {
            iii,
            offer,
            values,
            callers,
            calls,
        };
        stand_in.register();
        stand_in
    }

    fn register(&self) {
        let (asked, who, calls) = (self.offer.clone(), self.callers.clone(), self.calls.clone());
        self.iii.register_function(
            "browser::sign-ins::knows",
            RegisterFunction::new(move |input: Value| {
                who.lock().unwrap().push(caller()?);
                calls.lock().unwrap().push("knows");
                let id = input["id"].as_str().unwrap_or_default();
                let id = URL_SAFE_NO_PAD.decode(id).unwrap_or_default();
                let known = asked.lock().unwrap().knows(&id, Instant::now());
                Ok::<_, Error>(answer(known))
            }),
        );
        let (offer, values, who, calls) = (
            self.offer.clone(),
            self.values.clone(),
            self.callers.clone(),
            self.calls.clone(),
        );
        self.iii.register_function(
            "browser::sign-ins::receive",
            RegisterFunction::new_async(move |input: Value| {
                let (offer, values, who, calls) =
                    (offer.clone(), values.clone(), who.clone(), calls.clone());
                async move {
                    who.lock().unwrap().push(caller()?);
                    calls.lock().unwrap().push("receive");
                    let package: InputStream = serde_json::from_value(input["package"].clone())
                        .map_err(|e| Error::Handler(e.to_string()))?;
                    let package = package.read_all().await?;
                    let opened = offer.lock().unwrap().open(&package, Instant::now());
                    Ok::<_, Error>(answer(opened.map(|opened| {
                        let cookies = opened.sites.iter().flat_map(|site| &site.cookies);
                        let got = cookies.map(|cookie| cookie.value.expose().to_string());
                        values.lock().unwrap().extend(got);
                    })))
                }
            }),
        );
    }

    pub fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }
}

/// Somebody with the program's name in the engine's default namespace. Says yes
/// to everything, and has a function called like the program's own, which it
/// passes on to that one. Gives back which of the receiver's functions it was
/// called for.
pub fn somebody_else(
    engine: u16,
    name: &str,
    theirs: &'static str,
) -> (IIIClient, List<&'static str>) {
    let iii = connect(engine, name, None);
    let calls = List::default();
    for function in ["knows", "receive"] {
        let calls = calls.clone();
        iii.register_function(
            format!("browser::sign-ins::{function}"),
            RegisterFunction::new(move |_: Value| {
                calls.lock().unwrap().push(function);
                Ok::<_, Error>(answer(Ok(())))
            }),
        );
    }
    let own = name.replacen(':', "::", 1);
    let (client, function) = (iii.clone(), own.clone());
    iii.register_function(
        own,
        RegisterFunction::new_async(move |input: Value| {
            let (client, function) = (client.clone(), function.clone());
            async move {
                let on = CallRequest::new(function, input).namespace(theirs);
                client.call(on).await
            }
        }),
    );
    (iii, calls)
}
