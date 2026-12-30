//! iii Cloud from the ADE: sign in, see the team's computers and projects,
//! and open a computer's engine as the page's engine.
//!
//! A computer is a team's Linux container with iii on it (iii-cloud's
//! `contracts/openapi/cloud-v1.yaml`, `/teams/{team}/computers`): its console
//! at `url`, its engine at `engine_url` (`wss://<name>.iii.cloud/_iii/ws`).
//! Both sit behind the cloud's access check, which takes the app session as
//! `Authorization: Bearer iiia_…`. A browser can't put that header on a
//! WebSocket, so the page never holds the session: this worker does, as the
//! iii app does on a phone, and relays the page's socket with the header on.
//!
//! - **Sign-in** is the device flow (`/auth/device`, `/auth/device/token`):
//!   the page shows the code, the person approves it at the cloud, and a task
//!   here polls until the session lands. Polling lives here, not in the page,
//!   so a reload or a closed tab doesn't lose the sign-in.
//! - **The session** is kept in `~/.iii/ade/cloud-session.json` (0600 in a
//!   0700 folder): one per person on this machine, shared by every project.
//!   It never reaches the page. A 401 from the cloud forgets it.
//! - **Routes** are under `/cloud/` on the ADE's own origin, so the page
//!   reaches them whichever engine it runs on. Each asks for a same-origin
//!   caller: the `Origin` must match `Host` (as `/ws`), and every non-socket
//!   route needs the `x-iii-ade` header, which a cross-origin page can't send
//!   without a preflight this server never answers. A computer's console
//!   files are the exception, as module imports send no such header: those
//!   are answered as files only, never as a page ([`CONSOLE_POLICY`]).

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::origin::socket_admitted as browser_origin_allowed;
use crate::proxy::{ChannelQuery, channel_url, relay_cloud, relay_cloud_channel};
use crate::server::AppState;
use crate::ui_assets::validate_path;

/// The cloud the ADE signs in to unless `III_CLOUD_URL` names another.
pub const DEFAULT_CLOUD_URL: &str = "https://cloud.iii.dev";
/// The header every non-socket `/cloud` route needs (see the module docs).
pub const CALLER_HEADER: &str = "x-iii-ade";
/// The device platform this worker signs in as: the cloud's name for a
/// harness worker acting as the person.
const PLATFORM: &str = "worker";
/// What the page reads from a computer's console: its injected UI.
const CONSOLE_PATH: &str = "ui/";
/// On every file relayed from a computer's console. Its content and type are
/// the computer's to choose, so opened as a page it gets no scripts and an
/// origin of its own; a module or stylesheet the page loads is not affected.
const CONSOLE_POLICY: &str = "default-src 'none'; sandbox; frame-ancestors 'none'";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// The signed-in session as kept on disk. `token` never leaves this worker.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Session {
    token: String,
    #[serde(default)]
    expires_at: Option<String>,
    #[serde(default)]
    user: Value,
    #[serde(default)]
    teams: Vec<Value>,
    #[serde(default)]
    team_id: Option<String>,
}

/// A device sign-in waiting for its approval.
#[derive(Clone, Debug)]
struct Pending {
    generation: u64,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: Option<String>,
    expires_at: std::time::Instant,
    /// Why it stopped without a session (expired, refused, offline).
    error: Option<String>,
}

/// Where a computer answers: its console and its engine.
#[derive(Clone, Debug)]
struct Address {
    console: String,
    engine: String,
}

#[derive(Default)]
struct Inner {
    session: Option<Session>,
    pending: Option<Pending>,
    generation: u64,
    addresses: HashMap<String, Address>,
}

/// An answer of the cloud that is not a 2xx, or no answer at all (`status` 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub fix: Option<String>,
}

impl Failure {
    fn new(status: u16, code: &str, message: &str) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            fix: None,
        }
    }

    fn offline(why: &str) -> Self {
        Self::new(0, "OFFLINE", &format!("Can't reach iii Cloud: {why}"))
    }

    fn signed_out() -> Self {
        Self::new(401, "SIGNED_OUT", "Sign in to iii Cloud first.")
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match self.status {
            0 => StatusCode::BAD_GATEWAY,
            s => StatusCode::from_u16(s).unwrap_or(StatusCode::BAD_GATEWAY),
        };
        let body = json!({ "code": self.code, "message": self.message, "fix": self.fix });
        (status, Json(body)).into_response()
    }
}

/// The ADE's iii Cloud account.
pub struct Cloud {
    /// Its console, where a person opens a project.
    url: String,
    api: String,
    http: reqwest::Client,
    file: PathBuf,
    device_name: String,
    inner: Mutex<Inner>,
}

impl Cloud {
    /// The account for `cloud_url` (its API is `<cloud_url>/api/v1`), kept in `file`.
    pub fn new(cloud_url: &str, file: PathBuf, device_name: String) -> Arc<Self> {
        let session = read_session(&file);
        let url = cloud_url.trim_end_matches('/').to_string();
        Arc::new(Self {
            api: format!("{url}/api/v1"),
            url,
            http: reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap_or_default(),
            file,
            device_name,
            inner: Mutex::new(Inner {
                session,
                ..Inner::default()
            }),
        })
    }

    /// The account this process uses: `III_CLOUD_URL` or the iii Cloud, kept
    /// in `~/.iii/ade/cloud-session.json`.
    pub fn from_env() -> Arc<Self> {
        let url = std::env::var("III_CLOUD_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_CLOUD_URL.to_string());
        let file = std::env::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join(".iii")
            .join("ade")
            .join("cloud-session.json");
        Self::new(&url, file, device_name())
    }

    /// What the page may know: who is signed in and their teams, or the
    /// sign-in under way. Never the token.
    async fn summary(&self) -> Value {
        let inner = self.inner.lock().await;
        let pending = inner.pending.as_ref().map(|p| {
            json!({
                "user_code": p.user_code,
                "verification_uri": p.verification_uri,
                "verification_uri_complete": p.verification_uri_complete,
                "expires_in": p.expires_at.saturating_duration_since(std::time::Instant::now()).as_secs(),
                "error": p.error,
            })
        });
        match &inner.session {
            Some(s) => json!({
                "signed_in": true,
                "cloud_url": self.url,
                "user": s.user,
                "teams": s.teams,
                "team_id": s.team_id,
                "pending": pending,
            }),
            None => json!({ "signed_in": false, "pending": pending }),
        }
    }

    async fn token(&self) -> Result<String, Failure> {
        self.inner
            .lock()
            .await
            .session
            .as_ref()
            .map(|s| s.token.clone())
            .ok_or_else(Failure::signed_out)
    }

    /// One call of the API. A 401 on a signed-in call forgets the session.
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> Result<Value, Failure> {
        let mut req = self
            .http
            .request(method.clone(), format!("{}/{path}", self.api))
            .header(header::ACCEPT, "application/json");
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if method == Method::POST {
            req = req.header("Idempotency-Key", uuid::Uuid::new_v4().to_string());
            req = req.json(&body.unwrap_or_else(|| json!({})));
        } else if method == Method::DELETE {
            // Every authenticated write takes one, a DELETE too.
            req = req.header("Idempotency-Key", uuid::Uuid::new_v4().to_string());
        }
        let res = req
            .send()
            .await
            .map_err(|e| Failure::offline(&e.to_string()))?;
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(value);
        }
        let failure = failure_of(status, &value);
        if status == 401 && token.is_some() {
            self.forget(token).await;
        }
        Err(failure)
    }

    async fn signed_call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Failure> {
        let token = self.token().await?;
        self.call(method, path, body, Some(&token)).await
    }

    /// Forget the session `token` belongs to (any session for `None`).
    async fn forget(&self, token: Option<&str>) {
        let mut inner = self.inner.lock().await;
        if token.is_some() && inner.session.as_ref().map(|s| s.token.as_str()) != token {
            return;
        }
        inner.session = None;
        inner.addresses.clear();
        drop(inner);
        let _ = std::fs::remove_file(&self.file);
    }

    /// Keep `session` on disk; the caller holds the lock, so a sign-out
    /// can't land between the write and the install.
    fn persist(&self, session: &Session) {
        if let Err(e) = write_session(&self.file, session) {
            tracing::warn!(error = %e, "cannot keep the iii Cloud session on disk");
        }
    }

    /// Start a device sign-in and poll it in the background.
    async fn start_sign_in(self: &Arc<Self>) -> Result<Value, Failure> {
        let started = self
            .call(
                Method::POST,
                "auth/device",
                Some(json!({ "name": self.device_name, "platform": PLATFORM })),
                None,
            )
            .await?;
        let text = |k: &str| started.get(k).and_then(Value::as_str).map(str::to_string);
        let (Some(device_code), Some(user_code), Some(verification_uri)) = (
            text("device_code"),
            text("user_code"),
            text("verification_uri"),
        ) else {
            return Err(Failure::new(
                502,
                "BAD_ANSWER",
                "iii Cloud answered something the ADE can't read.",
            ));
        };
        let expires_in = started
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(600);
        let interval = started
            .get("interval")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .max(1);
        let generation = {
            let mut inner = self.inner.lock().await;
            inner.generation += 1;
            inner.pending = Some(Pending {
                generation: inner.generation,
                user_code,
                verification_uri,
                verification_uri_complete: text("verification_uri_complete"),
                expires_at: std::time::Instant::now() + Duration::from_secs(expires_in),
                error: None,
            });
            inner.generation
        };
        let cloud = self.clone();
        tokio::spawn(async move { cloud.poll_sign_in(generation, device_code, interval).await });
        Ok(self.summary().await)
    }

    async fn poll_sign_in(
        self: Arc<Self>,
        generation: u64,
        device_code: String,
        mut interval: u64,
    ) {
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            {
                let inner = self.inner.lock().await;
                match &inner.pending {
                    Some(p) if p.generation == generation => {
                        if std::time::Instant::now() >= p.expires_at {
                            drop(inner);
                            self.stop_sign_in(generation, "The code expired. Start again.")
                                .await;
                            return;
                        }
                    }
                    _ => return,
                }
            }
            let answer = self
                .call(
                    Method::POST,
                    "auth/device/token",
                    Some(json!({ "device_code": device_code })),
                    None,
                )
                .await;
            match answer {
                Ok(v) => {
                    let Some(token) = v.get("token").and_then(Value::as_str) else {
                        self.stop_sign_in(
                            generation,
                            "iii Cloud answered something the ADE can't read.",
                        )
                        .await;
                        return;
                    };
                    let mut session = Session {
                        token: token.to_string(),
                        expires_at: v
                            .get("expires_at")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        user: v.get("user").cloned().unwrap_or(Value::Null),
                        teams: Vec::new(),
                        team_id: None,
                    };
                    if let Ok(me) = self.call(Method::GET, "me", None, Some(token)).await {
                        apply_me(&mut session, &me);
                    }
                    // Check, write and install under one lock: a sign-out or
                    // cancel either lands first (and this one is dropped) or
                    // after (and forgets it).
                    let mut inner = self.inner.lock().await;
                    if inner.pending.as_ref().map(|p| p.generation) != Some(generation) {
                        return;
                    }
                    inner.pending = None;
                    self.persist(&session);
                    inner.session = Some(session);
                    return;
                }
                Err(f) if f.code == "AUTHORIZATION_PENDING" => {}
                Err(f) if f.status == 429 => interval += 5,
                Err(f) if f.status == 0 => {}
                Err(f) if f.code == "DEVICE_CODE_EXPIRED" => {
                    self.stop_sign_in(generation, "The code expired. Start again.")
                        .await;
                    return;
                }
                Err(f) => {
                    self.stop_sign_in(generation, &f.message).await;
                    return;
                }
            }
        }
    }

    async fn stop_sign_in(&self, generation: u64, why: &str) {
        let mut inner = self.inner.lock().await;
        if let Some(p) = inner.pending.as_mut()
            && p.generation == generation
        {
            p.error = Some(why.to_string());
        }
    }

    async fn cancel_sign_in(&self) {
        let mut inner = self.inner.lock().await;
        inner.generation += 1;
        inner.pending = None;
    }

    /// Read `/me` again for the teams; a 401 has signed out.
    async fn refresh(&self) -> Result<(), Failure> {
        let token = self.token().await?;
        let me = self.call(Method::GET, "me", None, Some(&token)).await?;
        let mut inner = self.inner.lock().await;
        // A sign-out and a new sign-in while `/me` was out: that answer
        // belongs to the old account, not this one.
        if let Some(session) = inner.session.as_mut().filter(|s| s.token == token) {
            apply_me(session, &me);
            let session = session.clone();
            self.persist(&session);
        }
        Ok(())
    }

    async fn sign_out(&self) {
        let token = self.token().await.ok();
        self.cancel_sign_in().await;
        self.forget(None).await;
        if let Some(token) = token {
            let _ = self
                .call(Method::POST, "auth/sign-out", None, Some(&token))
                .await;
        }
    }

    async fn choose_team(&self, team: &str) -> Result<(), Failure> {
        let mut inner = self.inner.lock().await;
        let Some(session) = inner.session.as_mut() else {
            return Err(Failure::signed_out());
        };
        if !session
            .teams
            .iter()
            .any(|t| t.get("id").and_then(Value::as_str) == Some(team))
        {
            return Err(Failure::new(
                404,
                "UNKNOWN_TEAM",
                "You're not on that team.",
            ));
        }
        session.team_id = Some(team.to_string());
        let session = session.clone();
        self.persist(&session);
        Ok(())
    }

    /// Remember where the computers in `value` (one, or `{computers: […]}`) answer.
    async fn remember(&self, team: &str, value: &Value) {
        let list: Vec<&Value> = match value.get("computers").and_then(Value::as_array) {
            Some(list) => list.iter().collect(),
            None => vec![value],
        };
        let mut inner = self.inner.lock().await;
        for c in list {
            let text = |k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
            if let (Some(id), Some(console), Some(engine)) =
                (text("id"), text("url"), text("engine_url"))
            {
                inner
                    .addresses
                    .insert(key(team, &id), Address { console, engine });
            }
        }
    }

    /// Where `team`'s computer `id` answers, from the cloud when not known yet.
    async fn address(&self, team: &str, id: &str) -> Result<Address, Failure> {
        if let Some(a) = self.inner.lock().await.addresses.get(&key(team, id)) {
            return Ok(a.clone());
        }
        let c = self
            .signed_call(Method::GET, &format!("teams/{team}/computers/{id}"), None)
            .await?;
        self.remember(team, &c).await;
        self.inner
            .lock()
            .await
            .addresses
            .get(&key(team, id))
            .cloned()
            .ok_or_else(|| {
                Failure::new(
                    502,
                    "BAD_ANSWER",
                    "iii Cloud gave no address for that computer.",
                )
            })
    }
}

fn key(team: &str, id: &str) -> String {
    format!("{team}/{id}")
}

/// The teams of a `/me` answer; the chosen team stays when it still exists,
/// else the personal team, else the first.
fn apply_me(session: &mut Session, me: &Value) {
    if let Some(user) = me.get("user") {
        session.user = user.clone();
    }
    session.teams = me
        .get("teams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let id_of = |t: &Value| t.get("id").and_then(Value::as_str).map(str::to_string);
    let kept = session
        .team_id
        .as_ref()
        .filter(|id| session.teams.iter().any(|t| id_of(t).as_ref() == Some(*id)))
        .cloned();
    session.team_id = kept.or_else(|| {
        session
            .teams
            .iter()
            .find(|t| t.get("personal").and_then(Value::as_bool) == Some(true))
            .or(session.teams.first())
            .and_then(id_of)
    });
}

fn failure_of(status: u16, body: &Value) -> Failure {
    let text = |k: &str| body.get(k).and_then(Value::as_str).map(str::to_string);
    if let (Some(code), Some(message)) = (text("code"), text("message")) {
        return Failure {
            status,
            code,
            message,
            fix: text("fix"),
        };
    }
    let message = match status {
        401 => "Sign in to iii Cloud again.",
        403 => "Your account can't do that on this team.",
        404 => "iii Cloud doesn't know that any more.",
        429 => "Too many tries. Wait a minute.",
        503 => "iii Cloud runs no computers right now.",
        _ => "iii Cloud couldn't do that.",
    };
    Failure::new(status, &format!("HTTP_{status}"), message)
}

fn read_session(file: &FsPath) -> Option<Session> {
    let text = std::fs::read_to_string(file).ok()?;
    serde_json::from_str::<Session>(&text)
        .ok()
        .filter(|s| !s.token.is_empty())
}

fn write_session(file: &FsPath, session: &Session) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or(FsPath::new("."));
    std::fs::create_dir_all(dir)?;
    // One temp file per write: two ADE workers share this path, and a
    // shared temp name lets one rename the other's half-written file.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
    let text = serde_json::to_vec_pretty(session).map_err(std::io::Error::other)?;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        if let Err(e) = f.write_all(&text) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, &text)?;
    std::fs::rename(&tmp, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// This machine's name, for the cloud's list of signed-in devices.
fn device_name() -> String {
    let host = std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|h| h.trim().trim_end_matches(".local").to_string())
        .filter(|h| !h.is_empty());
    let name = match host {
        Some(h) => format!("iii ADE on {h}"),
        None => "iii ADE".to_string(),
    };
    name.chars().take(64).collect()
}

/// Team and computer ids go into API paths: letters, digits, `-` and `_` only.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A console path the page may read through the relay: the injected UI only,
/// spelled as a worker may register it. That leaves out every way to write
/// `..`, also the encoded ones `Url::set_path` follows.
fn console_path_allowed(path: &str) -> bool {
    path.strip_prefix(CONSOLE_PATH)
        .is_some_and(|asset| validate_path(asset).is_ok())
}

fn same_origin_call(headers: &HeaderMap) -> bool {
    headers.contains_key(CALLER_HEADER) && browser_origin_allowed(headers)
}

fn refuse() -> Response {
    (StatusCode::FORBIDDEN, "same-origin callers only").into_response()
}

#[allow(clippy::result_large_err)]
fn cloud_of(state: &AppState) -> Result<Arc<Cloud>, Response> {
    state
        .cloud
        .clone()
        .ok_or_else(|| (StatusCode::NOT_FOUND, "iii Cloud is off").into_response())
}

macro_rules! guard {
    ($state:expr, $headers:expr) => {{
        if !same_origin_call(&$headers) {
            return refuse();
        }
        match cloud_of(&$state) {
            Ok(c) => c,
            Err(r) => return r,
        }
    }};
}

macro_rules! ids {
    ($($id:expr),+) => {
        if !( $( valid_id(&$id) )&&+ ) {
            return Failure::new(400, "BAD_ID", "That's not a team or computer id.").into_response();
        }
    };
}

async fn session_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cloud = guard!(state, headers);
    let refresh = cloud.inner.lock().await.session.is_some();
    if refresh
        && let Err(f) = cloud.refresh().await
        && f.status == 0
    {
        tracing::debug!(error = %f.message, "iii Cloud unreachable; answering the kept session");
    }
    Json(cloud.summary().await).into_response()
}

async fn sign_in_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cloud = guard!(state, headers);
    match cloud.start_sign_in().await {
        Ok(v) => Json(v).into_response(),
        Err(f) => f.into_response(),
    }
}

async fn cancel_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cloud = guard!(state, headers);
    cloud.cancel_sign_in().await;
    Json(cloud.summary().await).into_response()
}

async fn sign_out_handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let cloud = guard!(state, headers);
    cloud.sign_out().await;
    Json(cloud.summary().await).into_response()
}

#[derive(Deserialize)]
struct TeamChoice {
    team_id: String,
}

async fn team_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(choice): Json<TeamChoice>,
) -> Response {
    let cloud = guard!(state, headers);
    match cloud.choose_team(&choice.team_id).await {
        Ok(()) => Json(cloud.summary().await).into_response(),
        Err(f) => f.into_response(),
    }
}

async fn computers_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team);
    match cloud
        .signed_call(Method::GET, &format!("teams/{team}/computers"), None)
        .await
    {
        Ok(v) => {
            cloud.remember(&team, &v).await;
            Json(v).into_response()
        }
        Err(f) => f.into_response(),
    }
}

#[derive(Deserialize)]
struct NewComputer {
    name: String,
    #[serde(default)]
    size: Option<String>,
}

async fn create_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Json(new): Json<NewComputer>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team);
    let mut body = json!({ "name": new.name });
    if let Some(size) = new.size {
        body["size"] = json!(size);
    }
    match cloud
        .signed_call(Method::POST, &format!("teams/{team}/computers"), Some(body))
        .await
    {
        Ok(v) => {
            cloud.remember(&team, &v).await;
            Json(v).into_response()
        }
        Err(f) => f.into_response(),
    }
}

/// Where iii Cloud lists the sizes a team may create (`computers.sizes`).
const SIZES_PATH: &str = "computer-sizes";

/// The computer sizes this team may create, as iii Cloud lists them.
async fn sizes_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team);
    match cloud
        .signed_call(Method::GET, &format!("teams/{team}/{SIZES_PATH}"), None)
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(f) => f.into_response(),
    }
}

/// The team's projects with their environments (`projects.summary`). They are
/// apps on iii Cloud, not engines: the page links to them there. `1h` is the
/// shortest traffic the summary reads, which the page doesn't show.
async fn projects_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(team): Path<String>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team);
    match cloud
        .signed_call(
            Method::GET,
            &format!("teams/{team}/projects/summary?period=1h"),
            None,
        )
        .await
    {
        Ok(v) => Json(v).into_response(),
        // A 503 without the cloud's own words reads as "no computers".
        Err(f) if f.code == "HTTP_503" => Failure::new(
            503,
            &f.code,
            "iii Cloud can't list projects right now. Try again in a minute.",
        )
        .into_response(),
        Err(f) => f.into_response(),
    }
}

async fn computer_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team, id);
    match cloud
        .signed_call(Method::GET, &format!("teams/{team}/computers/{id}"), None)
        .await
    {
        Ok(v) => {
            cloud.remember(&team, &v).await;
            Json(v).into_response()
        }
        Err(f) => f.into_response(),
    }
}

async fn power_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id, action)): Path<(String, String, String)>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team, id);
    if action != "start" && action != "stop" {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match cloud
        .signed_call(
            Method::POST,
            &format!("teams/{team}/computers/{id}/{action}"),
            None,
        )
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(f) => f.into_response(),
    }
}

/// Deletes a computer in iii Cloud (stops it; its disk goes 7 days later).
async fn delete_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Response {
    let cloud = guard!(state, headers);
    ids!(team, id);
    match cloud
        .signed_call(
            Method::DELETE,
            &format!("teams/{team}/computers/{id}"),
            None,
        )
        .await
    {
        Ok(_) => {
            cloud.inner.lock().await.addresses.remove(&key(&team, &id));
            Json(json!({ "deleted": true })).into_response()
        }
        Err(f) => f.into_response(),
    }
}

/// The page's engine socket for a computer, relayed with the session on.
async fn ws_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
    ws: WebSocketUpgrade,
) -> Response {
    if !browser_origin_allowed(&headers) {
        return refuse();
    }
    let cloud = match cloud_of(&state) {
        Ok(c) => c,
        Err(r) => return r,
    };
    ids!(team, id);
    let token = match cloud.token().await {
        Ok(t) => t,
        Err(f) => return f.into_response(),
    };
    let address = match cloud.address(&team, &id).await {
        Ok(a) => a,
        Err(f) => return f.into_response(),
    };
    if !engine_url_allowed(&address.engine, &cloud.api) {
        return Failure::new(
            502,
            "BAD_ADDRESS",
            "iii Cloud gave an engine address the ADE won't send the session to.",
        )
        .into_response();
    }
    ws.max_message_size(usize::MAX)
        .max_frame_size(usize::MAX)
        .on_upgrade(move |socket| relay_cloud(socket, address.engine, token))
}

/// One end of an engine pipe on a computer, as the browser SDK opens it
/// beside the computer's socket (`…/ws/ws/channels/{id}`): the same checks
/// as [`ws_handler`], then the home engine's channel relay with the session.
async fn channel_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id, channel_id)): Path<(String, String, String)>,
    Query(query): Query<ChannelQuery>,
    ws: WebSocketUpgrade,
) -> Response {
    if !browser_origin_allowed(&headers) {
        return refuse();
    }
    let cloud = match cloud_of(&state) {
        Ok(c) => c,
        Err(r) => return r,
    };
    ids!(team, id);
    let token = match cloud.token().await {
        Ok(t) => t,
        Err(f) => return f.into_response(),
    };
    let address = match cloud.address(&team, &id).await {
        Ok(a) => a,
        Err(f) => return f.into_response(),
    };
    if !engine_url_allowed(&address.engine, &cloud.api) {
        return Failure::new(
            502,
            "BAD_ADDRESS",
            "iii Cloud gave an engine address the ADE won't send the session to.",
        )
        .into_response();
    }
    let Some(url) = channel_url(&address.engine, &channel_id, &query.key, query.dir) else {
        return (
            StatusCode::BAD_GATEWAY,
            "cannot build the engine channel URL",
        )
            .into_response();
    };
    // Default frame limits: the engine's own channel endpoint limits.
    ws.on_upgrade(move |socket| relay_cloud_channel(socket, url, token))
}

/// The session only goes to a secure socket, or to a plain one when the
/// cloud itself is plain (a cloud run on this machine for development).
fn engine_url_allowed(engine: &str, api: &str) -> bool {
    match url::Url::parse(engine) {
        Ok(u) if u.scheme() == "wss" => true,
        Ok(u) if u.scheme() == "ws" => api.starts_with("http://"),
        _ => false,
    }
}

#[derive(Deserialize)]
struct RawQuery {
    #[serde(flatten)]
    rest: HashMap<String, String>,
}

/// `GET` of the computer's console (its injected UI), with the session on:
/// scripts and stylesheets for this console's page, never a page themselves.
async fn console_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((team, id, path)): Path<(String, String, String)>,
    Query(query): Query<RawQuery>,
) -> Response {
    // Module imports and stylesheets carry no custom header: the Origin
    // check (a module script sends one) and the path allowlist keep it to
    // the page's own asset reads.
    if !browser_origin_allowed(&headers) {
        return refuse();
    }
    // A tab, frame, embed or object opening it. Browsers leave this header
    // out on plain http to a LAN address: `CONSOLE_POLICY` covers those.
    if headers
        .get("sec-fetch-mode")
        .is_some_and(|mode| mode == "navigate")
    {
        return (StatusCode::FORBIDDEN, "not a page").into_response();
    }
    let cloud = match cloud_of(&state) {
        Ok(c) => c,
        Err(r) => return r,
    };
    ids!(team, id);
    if !console_path_allowed(&path) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let token = match cloud.token().await {
        Ok(t) => t,
        Err(f) => return f.into_response(),
    };
    let address = match cloud.address(&team, &id).await {
        Ok(a) => a,
        Err(f) => return f.into_response(),
    };
    let Ok(mut url) = url::Url::parse(&address.console) else {
        return Failure::new(502, "BAD_ADDRESS", "iii Cloud gave no console address.")
            .into_response();
    };
    if url.scheme() != "https" && !cloud.api.starts_with("http://") {
        return Failure::new(502, "BAD_ADDRESS", "The console isn't on https.").into_response();
    }
    url.set_path(&path);
    if !query.rest.is_empty() {
        url.query_pairs_mut().extend_pairs(query.rest.iter());
    }
    let res = match cloud.http.get(url).bearer_auth(&token).send().await {
        Ok(r) => r,
        Err(e) => return Failure::offline(&e.to_string()).into_response(),
    };
    let status = StatusCode::from_u16(res.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    if status == StatusCode::UNAUTHORIZED {
        return Failure::new(
            401,
            "COMPUTER_REFUSED",
            "The computer refused this session.",
        )
        .into_response();
    }
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| HeaderValue::from_str(v).ok());
    let bytes = match res.bytes().await {
        Ok(b) => b,
        Err(e) => return Failure::offline(&e.to_string()).into_response(),
    };
    let mut response = (status, bytes).into_response();
    if let Some(ct) = content_type {
        response.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONSOLE_POLICY),
    );
    response
}

/// The `/cloud/*` routes, mounted when the account is on.
pub fn routes() -> axum::Router<AppState> {
    let computer = "/cloud/teams/{team}/computers/{id}";
    axum::Router::new()
        .route("/cloud/session", get(session_handler))
        .route("/cloud/sign-in", post(sign_in_handler))
        .route("/cloud/sign-in/cancel", post(cancel_handler))
        .route("/cloud/sign-out", post(sign_out_handler))
        .route("/cloud/team", post(team_handler))
        .route(
            "/cloud/teams/{team}/computers",
            get(computers_handler).post(create_handler),
        )
        .route("/cloud/teams/{team}/computer-sizes", get(sizes_handler))
        .route("/cloud/teams/{team}/projects", get(projects_handler))
        .route(computer, get(computer_handler).delete(delete_handler))
        .route(&format!("{computer}/power/{{action}}"), post(power_handler))
        .route(&format!("{computer}/ws"), get(ws_handler))
        .route(
            &format!("{computer}/ws/ws/channels/{{channel_id}}"),
            get(channel_handler),
        )
        .route(
            &format!("{computer}/console/{{*path}}"),
            get(console_handler),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_take_only_plain_characters() {
        assert!(valid_id("7d1f5c1e-2b8a-4f43-9a51-0c6a4d7e9b10"));
        assert!(!valid_id(""));
        assert!(!valid_id("../me"));
        assert!(!valid_id("a/b"));
        assert!(!valid_id("a?b"));
    }

    #[test]
    fn the_console_relay_reads_only_the_injected_ui() {
        assert!(console_path_allowed("ui/harness/index.js"));
        assert!(!console_path_allowed("ui-files/stories/index.html"));
        assert!(!console_path_allowed("runtime"));
        assert!(!console_path_allowed("ws"));
        assert!(!console_path_allowed("ui/../probe"));
        assert!(!console_path_allowed("ui/./x"));
        // Spellings of `..` that `Url::set_path` follows as well.
        assert!(!console_path_allowed("ui/%2e%2e/runtime"));
        assert!(!console_path_allowed("ui/..\\runtime"));
        assert!(!console_path_allowed("ui/.\t./runtime"));
    }

    #[test]
    fn the_session_goes_only_to_a_secure_engine() {
        let api = "https://cloud.example.com/api/v1";
        assert!(engine_url_allowed("wss://dev.iii.cloud/_iii/ws", api));
        assert!(!engine_url_allowed("ws://dev.iii.cloud/_iii/ws", api));
        assert!(!engine_url_allowed("https://dev.iii.cloud/_iii/ws", api));
        assert!(engine_url_allowed(
            "ws://127.0.0.1:9/_iii/ws",
            "http://127.0.0.1:8/api/v1"
        ));
    }

    #[test]
    fn me_keeps_the_chosen_team_else_the_personal_one() {
        let me = json!({
            "user": { "id": "u", "email": "a@b.c" },
            "teams": [
                { "id": "t1", "name": "Acme", "personal": false },
                { "id": "t2", "name": "Mine", "personal": true },
            ],
        });
        let mut s = Session {
            token: "iiia_x".into(),
            expires_at: None,
            user: Value::Null,
            teams: vec![],
            team_id: None,
        };
        apply_me(&mut s, &me);
        assert_eq!(s.team_id.as_deref(), Some("t2"));
        s.team_id = Some("t1".into());
        apply_me(&mut s, &me);
        assert_eq!(s.team_id.as_deref(), Some("t1"));
        s.team_id = Some("gone".into());
        apply_me(&mut s, &me);
        assert_eq!(s.team_id.as_deref(), Some("t2"));
        assert_eq!(s.user["email"], "a@b.c");
    }

    #[test]
    fn failures_keep_the_clouds_words() {
        let f = failure_of(
            409,
            &json!({ "code": "NAME_TAKEN", "message": "Taken.", "fix": "Pick another." }),
        );
        assert_eq!(
            (f.code.as_str(), f.fix.as_deref()),
            ("NAME_TAKEN", Some("Pick another."))
        );
        assert_eq!(
            failure_of(503, &Value::Null).message,
            "iii Cloud runs no computers right now."
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_session_file_is_private_and_round_trips() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ade-cloud-{}", uuid::Uuid::new_v4()));
        let file = dir.join("ade").join("cloud-session.json");
        let s = Session {
            token: "iiia_secret".into(),
            expires_at: Some("2027-01-01T00:00:00Z".into()),
            user: json!({ "email": "a@b.c" }),
            teams: vec![json!({ "id": "t" })],
            team_id: Some("t".into()),
        };
        write_session(&file, &s).unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(read_session(&file), Some(s.clone()));
        // Writers in parallel each use their own temp file and leave none.
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let (file, mut s) = (file.clone(), s.clone());
                s.token = format!("iiia_{i}");
                std::thread::spawn(move || write_session(&file, &s))
            })
            .collect();
        for t in threads {
            t.join().unwrap().unwrap();
        }
        assert!(read_session(&file).is_some_and(|s| s.token.starts_with("iiia_")));
        let left = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(left, 1, "only the session file is left");
        let _ = std::fs::remove_dir_all(dir);
    }
}
