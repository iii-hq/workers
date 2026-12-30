//! The machine's containers for the control plane: which exist, and the two
//! things it does to them, stop and restart. They are asked of the Docker
//! compatible socket this worker already finds for container names
//! (`/var/run/docker.sock`, `/run/docker.sock`); CPU and memory come from the
//! containers' cgroups, as in `system::on-containers`.
//!
//! | Function | Request | Response |
//! |---|---|---|
//! | `system::containers::list` | `{}` | `{supported, containers: [{id, name, image, state, labels, cpu_percent?, rss_bytes?, ports?}]}` |
//! | `system::containers::stop` | `{id}` | `{ok}` |
//! | `system::containers::restart` | `{id}` | `{ok}` |
//!
//! Only the control plane may call them. An id that is not in the current list
//! is refused with code `not_found`, so a caller cannot reach anything the
//! list does not show; without a socket the commands refuse `unsupported`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_activity::CallerCheck;
use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[cfg(target_os = "linux")]
use crate::linux::docker::call;
use crate::platform::Containers as Cgroups;

/// Without Docker's socket there is nobody to ask (macOS runs containers in a VM).
#[cfg(not(target_os = "linux"))]
async fn call(
    _socket: &std::path::Path,
    _method: &str,
    _path: &str,
    _timeout: Duration,
) -> Option<(u16, Vec<u8>)> {
    None
}

pub const LIST_FN: &str = "system::containers::list";
pub const STOP_FN: &str = "system::containers::stop";
pub const RESTART_FN: &str = "system::containers::restart";

pub const LIST_DESCRIPTION: &str = "Every container on the machine's Docker compatible socket, \
     running or not: { supported, containers: [{ id (full), name, image, state (running, exited, \
     ...), labels, cpu_percent (of one core, absent on the first reading), rss_bytes, ports: [{ ip?, \
     private_port, public_port?, protocol }] }] }. supported is false where there is no socket. \
     Only the control plane may call it.";

pub const STOP_DESCRIPTION: &str = "Stops the container with this id ({ id }, as the list gives \
     it) and answers { ok }. An id not in the list is refused with not_found, and a machine without \
     the socket with unsupported. Only the control plane may call it.";

pub const RESTART_DESCRIPTION: &str = "Restarts the container with this id ({ id }, as the list \
     gives it); a stopped one is started. Answers { ok }. An id not in the list is refused with \
     not_found, and a machine without the socket with unsupported. Only the control plane may \
     call it.";

/// How long the list may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(3);
/// A stop waits for the container to exit (Docker's own grace is 10 s).
const ACTION_TIMEOUT: Duration = Duration::from_secs(60);

// --- Requests and responses ------------------------------------------------

/// Unknown fields are ignored: the engine adds its own to every payload.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct ListRequest {}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ActionRequest {
    /// The container's full id, as `list` gives it.
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PortMapping {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    pub private_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_port: Option<u16>,
    pub protocol: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Container {
    /// The full id.
    pub id: String,
    pub name: String,
    pub image: String,
    /// Docker's state: `running`, `exited`, `created`, `paused`, ...
    pub state: String,
    pub labels: BTreeMap<String, String>,
    /// Percent of one core since the previous call; absent before a call has
    /// seen the container twice, and for one that is not running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<PortMapping>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Listing {
    pub supported: bool,
    pub containers: Vec<Container>,
}

/// One entry of Docker's `GET /containers/json`.
#[derive(Deserialize)]
struct Summary {
    #[serde(rename = "Id")]
    id: String,
    #[serde(rename = "Names", default)]
    names: Vec<String>,
    #[serde(rename = "Image", default)]
    image: String,
    #[serde(rename = "State", default)]
    state: String,
    #[serde(rename = "Labels", default)]
    labels: Option<BTreeMap<String, String>>,
    #[serde(rename = "Ports", default)]
    ports: Vec<SummaryPort>,
}

#[derive(Deserialize)]
struct SummaryPort {
    #[serde(rename = "IP")]
    ip: Option<String>,
    #[serde(rename = "PrivatePort")]
    private_port: u16,
    #[serde(rename = "PublicPort")]
    public_port: Option<u16>,
    #[serde(rename = "Type", default)]
    protocol: String,
}

impl Summary {
    fn into_container(self) -> Container {
        let name = self
            .names
            .first()
            .map(|n| n.trim_start_matches('/').to_string())
            .unwrap_or_else(|| self.id.chars().take(12).collect());
        let ports: Vec<PortMapping> = self
            .ports
            .into_iter()
            .map(|p| PortMapping {
                ip: p.ip.filter(|ip| !ip.is_empty()),
                private_port: p.private_port,
                public_port: p.public_port,
                protocol: p.protocol,
            })
            .collect();
        Container {
            id: self.id,
            name,
            image: self.image,
            state: self.state,
            labels: self.labels.unwrap_or_default(),
            cpu_percent: None,
            rss_bytes: None,
            ports: (!ports.is_empty()).then_some(ports),
        }
    }
}

// --- The containers --------------------------------------------------------

/// The sockets to ask and the cgroups' previous CPU counts.
pub struct Engine {
    sockets: Vec<PathBuf>,
    measure: Mutex<Cgroups>,
}

fn refuse(code: &str, message: String) -> Error {
    Error::Remote {
        code: code.into(),
        message,
        stacktrace: None,
    }
}

impl Engine {
    pub fn new() -> Arc<Self> {
        Self::with_sockets(default_sockets())
    }

    pub fn with_sockets(sockets: Vec<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            sockets,
            measure: Mutex::new(Cgroups::default()),
        })
    }

    /// The first socket that answers the list, and the list.
    async fn ask(&self) -> Option<(PathBuf, Vec<Container>)> {
        for socket in &self.sockets {
            let Some((200, body)) =
                call(socket, "GET", "/containers/json?all=1", LIST_TIMEOUT).await
            else {
                continue;
            };
            if let Ok(list) = serde_json::from_slice::<Vec<Summary>>(&body) {
                let rows = list.into_iter().map(Summary::into_container).collect();
                return Some((socket.clone(), rows));
            }
        }
        None
    }

    pub async fn list(&self) -> Listing {
        let Some((_, mut containers)) = self.ask().await else {
            return Listing {
                supported: false,
                containers: Vec::new(),
            };
        };
        let usage = self
            .measure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .scan(Instant::now());
        for c in &mut containers {
            if let Some(u) = usage.iter().find(|u| u.key == c.id) {
                c.cpu_percent = u.cpu.is_finite().then(|| (u.cpu * 10.0).round() / 10.0);
                c.rss_bytes = Some(u.mem);
            }
        }
        Listing {
            supported: true,
            containers,
        }
    }

    pub async fn stop(&self, id: &str) -> Result<Done, Error> {
        self.act(id, "stop").await
    }

    pub async fn restart(&self, id: &str) -> Result<Done, Error> {
        self.act(id, "restart").await
    }

    async fn act(&self, id: &str, action: &str) -> Result<Done, Error> {
        let Some((socket, containers)) = self.ask().await else {
            return Err(refuse(
                "unsupported",
                "this machine has no Docker compatible socket this worker can reach".into(),
            ));
        };
        if !containers.iter().any(|c| c.id == id) {
            return Err(refuse(
                "not_found",
                format!("no container {id} in the current list"),
            ));
        }
        let path = format!("/containers/{id}/{action}");
        match call(&socket, "POST", &path, ACTION_TIMEOUT).await {
            // 204 done; 304 for a stop of a container that was not running.
            Some((204 | 304, _)) => Ok(Done { ok: true }),
            Some((status, body)) => Err(refuse(
                "failed",
                format!(
                    "docker answered {status} to {action}: {}",
                    String::from_utf8_lossy(&body).trim()
                ),
            )),
            None => Err(refuse(
                "failed",
                format!("docker did not answer the {action} in time"),
            )),
        }
    }
}

#[cfg(target_os = "linux")]
fn default_sockets() -> Vec<PathBuf> {
    Cgroups::default().docker_sockets().to_vec()
}

#[cfg(not(target_os = "linux"))]
fn default_sockets() -> Vec<PathBuf> {
    Vec::new()
}

// --- Registration ----------------------------------------------------------

/// Registers the three functions; only the control plane may call them.
pub fn register(iii: &IIIClient) -> Vec<FunctionRef> {
    let engine = Engine::new();
    let check = Arc::new(CallerCheck::control_plane());
    let mut functions = Vec::new();
    {
        let (iii, engine, check) = (iii.clone(), engine.clone(), check.clone());
        functions.push(
            iii.clone().register_function(
                LIST_FN,
                RegisterFunction::new_async(move |_: ListRequest| {
                    let (iii, engine, check) = (iii.clone(), engine.clone(), check.clone());
                    async move {
                        check.require(&iii).await?;
                        Ok::<_, Error>(engine.list().await)
                    }
                })
                .description(LIST_DESCRIPTION),
            ),
        );
    }
    {
        let (iii, engine, check) = (iii.clone(), engine.clone(), check.clone());
        functions.push(
            iii.clone().register_function(
                STOP_FN,
                RegisterFunction::new_async(move |request: ActionRequest| {
                    let (iii, engine, check) = (iii.clone(), engine.clone(), check.clone());
                    async move {
                        check.require(&iii).await?;
                        engine.stop(&request.id).await
                    }
                })
                .description(STOP_DESCRIPTION),
            ),
        );
    }
    {
        let iii = iii.clone();
        functions.push(
            iii.clone().register_function(
                RESTART_FN,
                RegisterFunction::new_async(move |request: ActionRequest| {
                    let (iii, engine, check) = (iii.clone(), engine.clone(), check.clone());
                    async move {
                        check.require(&iii).await?;
                        engine.restart(&request.id).await
                    }
                })
                .description(RESTART_DESCRIPTION),
            ),
        );
    }
    functions
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const WEB: &str = "55fe274371bb0a8ec2d42ed22e8a6a8d50f1a5c1b6fe0e8bb7f5a0e6c1a2b3c4";
    const OLD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// A Docker API on a unix socket that records each request line and
    /// answers the list and the two actions the way the daemon does.
    struct FakeDocker {
        _dir: tempfile::TempDir,
        socket: PathBuf,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl FakeDocker {
        fn start() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let socket = dir.path().join("docker.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let seen = requests.clone();
            tokio::spawn(async move {
                loop {
                    let Ok((mut s, _)) = listener.accept().await else {
                        return;
                    };
                    let mut buf = [0u8; 1024];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let line = text.lines().next().unwrap_or_default().to_string();
                    seen.lock().unwrap().push(line.clone());
                    let answer = if line.starts_with("GET /containers/json?all=1 ") {
                        let body = format!(
                            r#"[{{"Id":"{WEB}","Names":["/web"],"Image":"nginx:1","State":"running","Labels":{{"com.docker.compose.project":"shop"}},"Ports":[{{"IP":"0.0.0.0","PrivatePort":80,"PublicPort":8080,"Type":"tcp"}}]}},{{"Id":"{OLD}","Names":["/old"],"Image":"redis","State":"exited","Labels":null,"Ports":[]}}]"#
                        );
                        format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
                    } else if line.starts_with("POST /containers/") && line.contains("/stop ") {
                        // The container named old was not running.
                        if line.contains(OLD) {
                            "HTTP/1.0 304 Not Modified\r\n\r\n".into()
                        } else {
                            "HTTP/1.0 204 No Content\r\n\r\n".into()
                        }
                    } else if line.starts_with("POST /containers/") {
                        "HTTP/1.0 204 No Content\r\n\r\n".into()
                    } else {
                        "HTTP/1.0 404 Not Found\r\n\r\n".into()
                    };
                    let _ = s.write_all(answer.as_bytes()).await;
                }
            });
            Self {
                _dir: dir,
                socket,
                requests,
            }
        }

        fn engine(&self) -> Arc<Engine> {
            Engine::with_sockets(vec![self.socket.clone()])
        }

        fn posts(&self) -> Vec<String> {
            let seen = self.requests.lock().unwrap();
            seen.iter()
                .filter(|l| l.starts_with("POST"))
                .cloned()
                .collect()
        }
    }

    fn code(error: Error) -> String {
        match error {
            Error::Remote { code, .. } => code,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn the_list_has_every_container_with_its_labels_and_ports() {
        let docker = FakeDocker::start();
        let listing = docker.engine().list().await;
        assert!(listing.supported);
        assert_eq!(listing.containers.len(), 2);
        let web = &listing.containers[0];
        assert_eq!(
            (web.id.as_str(), web.name.as_str(), web.image.as_str()),
            (WEB, "web", "nginx:1")
        );
        assert_eq!(web.state, "running");
        assert_eq!(web.labels["com.docker.compose.project"], "shop");
        assert_eq!(
            web.ports,
            Some(vec![PortMapping {
                ip: Some("0.0.0.0".into()),
                private_port: 80,
                public_port: Some(8080),
                protocol: "tcp".into(),
            }])
        );
        let old = &listing.containers[1];
        assert_eq!((old.name.as_str(), old.state.as_str()), ("old", "exited"));
        assert!(old.labels.is_empty() && old.ports.is_none());
        let wire = serde_json::to_value(old).unwrap();
        assert!(wire.get("cpu_percent").is_none() && wire.get("ports").is_none());
    }

    #[tokio::test]
    async fn stop_and_restart_post_to_the_container() {
        let docker = FakeDocker::start();
        let engine = docker.engine();
        assert_eq!(engine.stop(WEB).await.unwrap(), Done { ok: true });
        assert_eq!(engine.restart(OLD).await.unwrap(), Done { ok: true });
        // Stopping what already stopped is still done.
        assert_eq!(engine.stop(OLD).await.unwrap(), Done { ok: true });
        let posts = docker.posts();
        assert_eq!(posts.len(), 3, "{posts:?}");
        assert_eq!(posts[0], format!("POST /containers/{WEB}/stop HTTP/1.0"));
        assert_eq!(posts[1], format!("POST /containers/{OLD}/restart HTTP/1.0"));
    }

    #[tokio::test]
    async fn an_id_not_in_the_list_is_not_found_and_nothing_is_posted() {
        let docker = FakeDocker::start();
        let engine = docker.engine();
        for id in ["deadbeef", "../../etc", &WEB[..12]] {
            assert_eq!(code(engine.stop(id).await.unwrap_err()), "not_found");
            assert_eq!(code(engine.restart(id).await.unwrap_err()), "not_found");
        }
        assert!(docker.posts().is_empty());
    }

    #[tokio::test]
    async fn without_a_socket_nothing_is_supported() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::with_sockets(vec![dir.path().join("none.sock")]);
        let listing = engine.list().await;
        assert!(!listing.supported && listing.containers.is_empty());
        assert_eq!(code(engine.stop(WEB).await.unwrap_err()), "unsupported");
        assert_eq!(code(engine.restart(WEB).await.unwrap_err()), "unsupported");
    }
}
