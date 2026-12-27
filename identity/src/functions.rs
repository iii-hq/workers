//! `identity::*` registration.
//!
//! Requests are parsed here and not by the SDK: serde's errors quote what
//! they were given, which for `identity::admit` is a person's token.
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::admit::{Active, admit, bearer};
use crate::api::{
    AdmitRequest, AdmitResponse, ConnectionsStatus, CreatePeopleRequest, CreatePeopleResponse,
    EmptyRequest, PeopleResponse, Proof, SetPersonRequest, StatusResponse, WhoPerson, WhoRequest,
    WhoResponse, ids, metadata,
};
use crate::config::IdentityConfig;
use crate::connections::{Connections, Entry};
use crate::engine::Engine;
use crate::error::{IdentityError, codes};
use crate::files;
use crate::manager::ManagerToken;
use crate::people::{People, Person};
use crate::provider::Provider;

/// The one person of a computer where no sign-in was ever set up.
const LOCAL: &str = "local";
/// Says that a sign-in was set up here once. The list says so too, but
/// `data_dir` can point somewhere else later.
const SET_UP: &str = "sign-in-set-up";
const SET_UP_TEXT: &str = "A sign-in was set up here, so identity::who never answers `local` again.\nDelete this file and the list of people to go back to one person without a sign-in.\n";
const ON_WORKERS_CHANGED: &str = "identity::on-workers-changed";

pub struct Ctx {
    active: RwLock<Active>,
    provider: Provider,
    manager: ManagerToken,
    engine: Arc<dyn Engine>,
    connections: Connections,
    set_up: PathBuf,
}

impl Ctx {
    /// `home`: a folder that no setting moves.
    pub fn new(
        config: Result<IdentityConfig, String>,
        manager: ManagerToken,
        engine: Arc<dyn Engine>,
        home: &Path,
    ) -> anyhow::Result<Self> {
        let ctx = Self {
            set_up: home.join(SET_UP),
            engine,
            connections: Connections::default(),
            active: RwLock::new(activate(config, None)),
            provider: Provider::new()?,
            manager,
        };
        ctx.keep_set_up();
        Ok(ctx)
    }

    fn mark_set_up(&self) -> std::io::Result<()> {
        files::create_private(&self.set_up, SET_UP_TEXT.as_bytes())
    }

    /// A list that was brought here from somewhere else has no mark yet. Only
    /// one that was really seen gets it: the mark stays when a mistyped
    /// `data_dir` is corrected.
    fn keep_set_up(&self) {
        if self.active().people.seen_here()
            && !files::may_exist(&self.set_up)
            && let Err(error) = self.mark_set_up()
        {
            tracing::error!(path = %self.set_up.display(), %error, "can't note that a sign-in was set up here");
        }
    }

    fn active(&self) -> Active {
        self.active
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
    }

    /// Settings that can't be read let nobody in, instead of leaving the last
    /// ones in force: they may have been changed to keep somebody out.
    pub fn apply(&self, config: Result<IdentityConfig, String>) {
        let mut active = self.active.write().unwrap_or_else(|held| held.into_inner());
        let next = activate(config, Some(&active.people));
        let changed = next.rules != active.rules;
        *active = next;
        drop(active);
        self.keep_set_up();
        // Who came in under other rules is not known under these.
        if changed {
            self.connections.end_all();
        }
    }

    pub async fn admit(&self, request: AdmitRequest) -> Result<AdmitResponse, IdentityError> {
        let active = self.active();
        let admitted = admit(&active, &self.provider, bearer(&request.headers)).await?;
        let noted = match &request.connection_id {
            Some(id) => self.note(id, &admitted).await,
            None => None,
        };
        // The settings may have changed while this waited for the provider.
        if self.active().rules != active.rules {
            if let Some(id) = noted {
                self.connections.end(id);
            }
            return Err(IdentityError::new(
                codes::NOT_READY,
                "the sign-in settings have just changed; try again",
            ));
        }
        Ok(admitted)
    }

    /// Notes whose connection it will be, only while it isn't there yet. The
    /// engine asks before the connection exists, and nobody else knows its id
    /// by then. Any worker can call `identity::admit` with a token of its own
    /// and the id of an open connection, and would otherwise put its name on
    /// everything that connection does.
    ///
    /// Without a note the person gets in all the same and stays unknown.
    async fn note(&self, id: &str, admitted: &AdmitResponse) -> Option<Uuid> {
        let id = Uuid::parse_str(id).ok()?;
        match self.engine.is_connected(id).await {
            Ok(false) => {}
            Ok(true) => {
                tracing::warn!("not noted: a sign-in named a connection that is open already");
                return None;
            }
            Err(why) => {
                tracing::warn!(why, "not noted: the engine did not say whether it is open");
                return None;
            }
        }
        let entry = Entry {
            person: admitted.context.user_id.clone(),
            groups: admitted.context.groups.clone(),
            since: SystemTime::now(),
        };
        if self.connections.note(id, entry) {
            return Some(id);
        }
        tracing::warn!("not noted: a second sign-in for one connection");
        None
    }

    pub fn who(&self, request: &WhoRequest) -> WhoResponse {
        let nobody = WhoResponse {
            person: None,
            proof: Proof::None,
        };
        let active = self.active();
        if active.untouched && !active.people.begun() && !files::may_exist(&self.set_up) {
            return WhoResponse {
                person: Some(WhoPerson {
                    id: LOCAL.to_owned(),
                    groups: None,
                }),
                ..nobody
            };
        }
        let Ok(rules) = &active.rules else {
            return nobody;
        };
        let id = request
            .caller
            .as_ref()
            .and_then(|caller| Uuid::parse_str(caller.worker_id.as_deref()?).ok());
        let known_for = Duration::from_secs(rules.known_for_s);
        let Some(entry) = id.and_then(|id| self.connections.whose(&id, known_for)) else {
            return nobody;
        };
        // The list decides, so turning somebody off counts at once, also when
        // another instance did it.
        if !active.people.is_on(&entry.person).unwrap_or(false) {
            return nobody;
        }
        WhoResponse {
            person: Some(WhoPerson {
                id: entry.person,
                groups: entry.groups,
            }),
            proof: Proof::Connection,
        }
    }

    /// A connection ended, as far as somebody says. Only the engine's word
    /// counts, or anybody could make anybody unknown.
    pub async fn ended(&self, id: &str) {
        if let Ok(id) = Uuid::parse_str(id)
            && self.engine.is_connected(id).await == Ok(false)
        {
            self.connections.end(id);
        }
    }

    /// Now and then, so that notes nobody asks about any more go too.
    pub fn tidy(&self) {
        if let Ok(rules) = &self.active().rules {
            self.connections
                .tidy(Duration::from_secs(rules.known_for_s));
        }
    }

    /// The settings could not be read, so nobody gets in until they are.
    pub fn unread(&self) -> bool {
        self.active().unread
    }

    pub async fn status(&self) -> StatusResponse {
        let active = self.active();
        let known_for = active.rules.as_ref().map_or(0, |rules| rules.known_for_s);
        let known = self.connections.known(Duration::from_secs(known_for));
        let listed = self.engine.listed().await.ok();
        let connections = ConnectionsStatus {
            known: known.len(),
            unknown: listed.map(|ids| ids.iter().filter(|id| !known.contains(id)).count()),
        };
        // The answer names the token's file, so the file must be there. A
        // failure is reported by the call that needs it.
        let _ = self.manager.prepare();
        let people = active.people.list();
        let problem = active
            .rules
            .as_ref()
            .err()
            .cloned()
            .or_else(|| people.as_ref().err().map(|error| error.message.clone()));
        let rules = active.rules.ok();
        StatusResponse {
            ready: problem.is_none(),
            problem,
            issuer: rules.as_ref().map(|rules| rules.issuer.clone()),
            client_id: rules.map(|rules| rules.client_id),
            people: people.ok().map(|people| people.len()),
            connections,
            manager_token: self.manager.location(),
        }
    }

    /// A lost list may have said who was turned off, so only whoever runs this
    /// computer may begin a new one.
    pub fn create_people(
        &self,
        request: &CreatePeopleRequest,
    ) -> Result<CreatePeopleResponse, IdentityError> {
        self.manager.check(request.manager_token.as_deref())?;
        let people = self.active().people;
        // First, so that there is never a list without it.
        self.mark_set_up().map_err(|error| {
            tracing::error!(path = %self.set_up.display(), %error, "no list begun: can't note that a sign-in was set up here");
            IdentityError::new(
                codes::PEOPLE_UNAVAILABLE,
                "the list of people cannot be begun; see the identity worker's log",
            )
        })?;
        people.create()?;
        let path = people.path().display().to_string();
        tracing::info!(path, "list of people begun");
        Ok(CreatePeopleResponse { path })
    }

    pub fn set_person(&self, request: &SetPersonRequest) -> Result<Person, IdentityError> {
        self.manager.check(request.manager_token.as_deref())?;
        let person = self.active().people.set_on(&request.id, request.on)?;
        if !person.on {
            self.connections.end_person(&person.id);
        }
        tracing::info!(person = person.id, on = person.on, "person changed");
        Ok(person)
    }
}

fn activate(config: Result<IdentityConfig, String>, before: Option<&Arc<People>>) -> Active {
    let unread = config.is_err();
    let untouched = config.as_ref().is_ok_and(IdentityConfig::untouched);
    let (rules, data_dir) = match config {
        Ok(config) => (config.rules(), config.data_dir),
        Err(why) => (Err(why), IdentityConfig::default().data_dir),
    };
    match &rules {
        Ok(rules) => tracing::info!(
            issuer = rules.issuer,
            client_id = rules.client_id,
            "people can sign in"
        ),
        Err(why) => tracing::warn!(why, "nobody can sign in"),
    }
    let data_dir = match data_dir.trim() {
        "" => IdentityConfig::default().data_dir,
        path => path.to_owned(),
    };
    let people = People::new(&iii_worker_paths::resolve_path(data_dir));
    let people = match before {
        Some(before) if unread || before.path() == people.path() => before.clone(),
        _ => Arc::new(people),
    };
    Active {
        rules,
        people,
        unread,
        untouched,
    }
}

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register_fn::<AdmitRequest, AdmitResponse, _, _>(
        iii,
        ctx,
        ids::ADMIT,
        "Sign-in function for a listener: set it as auth_function_id of the engine's RBAC listener or of rbac-proxy. Checks the OpenID Connect ID token in Authorization: Bearer against the configured issuer and client id, asks whether the person's groups may come in, and returns context.user_id, iii's own lasting id for the person. Refuses everybody while the settings are incomplete.",
        |ctx, request| async move { ctx.admit(request).await },
    );
    register_fn::<CreatePeopleRequest, CreatePeopleResponse, _, _>(
        iii,
        ctx,
        ids::PEOPLE_CREATE,
        "Begin an empty list of people where there is none. Once when setting up, and after the list was lost or data_dir changed: nobody can sign in without one, and a new one forgets who was turned off. Never replaces a list. Takes manager_token.",
        |ctx, request| async move { ctx.create_people(&request) },
    );
    register_fn::<EmptyRequest, PeopleResponse, _, _>(
        iii,
        ctx,
        ids::PEOPLE_LIST,
        "Everybody who has signed in: iii's id, the name the provider gave last, issuer and subject there, whether they are on, and when they were first and last seen. Names people, so agents ask first.",
        |ctx, _| async move {
            let people = ctx.active().people.list()?;
            Ok(PeopleResponse { people })
        },
    );
    register_fn::<SetPersonRequest, Person, _, _>(
        iii,
        ctx,
        ids::PEOPLE_SET,
        "Turn a person off, so that they are refused whatever the provider says, or on again. Counts from their next connection. Takes manager_token.",
        |ctx, request| async move { ctx.set_person(&request) },
    );
    register_fn::<EmptyRequest, StatusResponse, _, _>(
        iii,
        ctx,
        ids::STATUS,
        "Whether people can sign in with the present settings and, if not, what is missing. Does not ask the provider, and does not know which listeners use identity::admit.",
        |ctx, _| async move { Ok(ctx.status().await) },
    );
    register_fn::<WhoRequest, WhoResponse, _, _>(
        iii,
        ctx,
        ids::WHO,
        "For a worker: which person the call it handles is for. Pass the invocation's caller. proof \"connection\": the calling connection signed in through identity::admit. person null: nobody is known, which is also the answer for a call that came through queue, an observer or another worker. person.id \"local\": no sign-in was ever set up here.",
        |ctx, request| async move { Ok(ctx.who(&request)) },
    );
}

/// Marks each connection that the engine says is gone, signed in or not.
pub fn follow_connections(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let ctx = ctx.clone();
    iii.register_function(
        ON_WORKERS_CHANGED,
        RegisterFunction::new_async(move |event: Value| {
            let ctx = ctx.clone();
            async move {
                if let Some(id) = event["input"]["worker_id"].as_str() {
                    ctx.ended(id).await;
                }
                Ok::<Value, Error>(Value::Null)
            }
        })
        .description("Internal: a connection is gone, so nobody is known on it any more.")
        .metadata(json!({ "internal": true })),
    );
    iii.observe(
        Source::function("engine::on-workers-changed")
            .filters(json!({ "input.event": { "$eq": "worker_disconnected" } }))
            .capture([Capture::Input]),
        ON_WORKERS_CHANGED,
    );
}

fn register_fn<Req, Resp, F, Fut>(
    iii: &IIIClient,
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &'static str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, Req) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, IdentityError>> + Send + 'static,
{
    let ctx = ctx.clone();
    let handler = Arc::new(handler);
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let (ctx, handler) = (ctx.clone(), handler.clone());
        async move {
            let request = parse_request::<Req>(payload)?;
            handler(ctx, request).await.map_err(Error::from)
        }
    })
    .description(description)
    .request_format(schema::<Req>())
    .response_format(schema::<Resp>())
    .metadata(metadata(id))
    // An observer gets a copy of the input: a person's token, or the
    // manager's.
    .observable(false);
    iii.register_function(id, registration);
}

pub fn parse_request<T: DeserializeOwned>(payload: Value) -> Result<T, IdentityError> {
    let payload = match payload {
        Value::Null => Value::Object(Default::default()),
        payload => payload,
    };
    serde_json::from_value(payload).map_err(|_| {
        IdentityError::new(
            codes::INVALID_REQUEST,
            "the request does not match the function's schema",
        )
    })
}

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("schema serializes")
}
