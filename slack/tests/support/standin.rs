//! A local stand-in for Slack bound to 127.0.0.1: a minimal HTTP/1.1 server that
//! records every request and answers with whatever the test's handler returns.
//! Point a worker at it with `api_base_url: "{base}/api"`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::IIIClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::deps::Deps;
use slack::secrets::{Fetch, SecretError, SecretValue};

/// What the stand-in for `secrets::resolve` answers, by secret name.
pub type Answers = Arc<Mutex<HashMap<String, Result<String, SecretError>>>>;

/// A stand-in for `secrets::resolve`, answering from `answers` (unknown names
/// are `SECRET_NOT_FOUND`).
pub fn fetch(answers: Answers) -> Fetch {
    Arc::new(move |name: String| {
        let outcome = answers
            .lock()
            .unwrap()
            .get(&name)
            .cloned()
            .unwrap_or(Err(SecretError::NotFound));
        Box::pin(async move { outcome.map(SecretValue::new) })
    })
}

/// Deps over `cfg` whose secrets come from `answers`. The engine client is never
/// connected: these tests make no engine call.
pub fn deps(cfg: WorkerConfig, answers: Answers) -> Deps {
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    Deps::with_secret_fetch(iii, Arc::new(RwLock::new(Arc::new(cfg))), fetch(answers))
}

#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    /// Lowercased header names.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The form-encoded body as an object of strings (Slack's Web API arguments).
    pub fn form(&self) -> serde_json::Value {
        let decode = |s: &str| {
            urlencoding::decode(&s.replace('+', " "))
                .expect("form field is UTF-8")
                .into_owned()
        };
        let fields = std::str::from_utf8(&self.body)
            .expect("form body is UTF-8")
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                (decode(k), serde_json::Value::String(decode(v)))
            })
            .collect();
        serde_json::Value::Object(fields)
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(value: serde_json::Value) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".into(), "application/json".into())],
            body: value.to_string().into_bytes(),
        }
    }

    pub fn bytes(body: Vec<u8>) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".into(), "application/octet-stream".into())],
            body,
        }
    }

    pub fn redirect(location: &str) -> Self {
        Self {
            status: 302,
            headers: vec![("location".into(), location.into())],
            body: Vec::new(),
        }
    }
}

pub struct StandIn {
    /// `http://127.0.0.1:<port>`.
    pub origin: String,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl StandIn {
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

pub async fn start<F>(handler: F) -> StandIn
where
    F: Fn(&Request) -> Response + Send + Sync + 'static,
{
    // A stand-in lives on loopback, which only the process may allow as an API root.
    slack::config::allow_loopback_api_base(true);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let log = requests.clone();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let log = log.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let Some(request) = read_request(&mut socket).await else {
                    return;
                };
                let response = handler(&request);
                log.lock().unwrap().push(request);
                // A chunked response announces no length.
                let chunked = response
                    .headers
                    .iter()
                    .any(|(k, v)| k == "transfer-encoding" && v == "chunked");
                let mut head = format!("HTTP/1.1 {} X\r\nconnection: close\r\n", response.status);
                if !chunked {
                    head.push_str(&format!("content-length: {}\r\n", response.body.len()));
                }
                for (k, v) in &response.headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = socket.write_all(head.as_bytes()).await;
                if chunked {
                    let size = format!("{:x}\r\n", response.body.len());
                    let _ = socket.write_all(size.as_bytes()).await;
                    let _ = socket.write_all(&response.body).await;
                    let _ = socket.write_all(b"\r\n0\r\n\r\n").await;
                } else {
                    let _ = socket.write_all(&response.body).await;
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    StandIn { origin, requests }
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let path = first.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let n = socket.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}
