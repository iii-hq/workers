//! A local server that answers as ElevenLabs' public API documentation says.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// One request it got.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    pub path: String,
    pub key: String,
    pub body: String,
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

pub struct Reply {
    pub status: u16,
    pub character_cost: Option<&'static str>,
    pub mime: &'static str,
    pub body: Vec<u8>,
    /// The body goes on, over and over; this counts what was taken of it.
    pub endless: Option<Arc<AtomicUsize>>,
}

impl From<(u16, String)> for Reply {
    fn from((status, body): (u16, String)) -> Self {
        Self {
            status,
            character_cost: None,
            mime: "application/json",
            body: body.into_bytes(),
            endless: None,
        }
    }
}

impl From<(u16, &'static str, &[u8])> for Reply {
    fn from((status, mime, body): (u16, &'static str, &[u8])) -> Self {
        Self {
            status,
            character_cost: None,
            mime,
            body: body.to_vec(),
            endless: None,
        }
    }
}

/// An endless answer stops here all the same, for a reader without a limit.
const ENDLESS_BYTES: usize = 400 * 1024 * 1024;
/// What the system's own buffers may hold of answers nobody reads any more.
pub const IN_BUFFERS: usize = 150 * 1024 * 1024;

/// Its address, without a version, and what it was asked.
pub async fn server<R: Into<Reply>>(
    answer: impl Fn(&Asked) -> R + Send + 'static,
) -> (String, Arc<Mutex<Vec<Asked>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let asked = log.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            let mut buffer = [0u8; 8192];
            let mut body_at = None;
            loop {
                if let Some(at) = body_at {
                    let head = String::from_utf8_lossy(&request[..at]);
                    let length = header(&head, "content-length")
                        .and_then(|n| n.parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= at + length {
                        break;
                    }
                }
                match socket.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buffer[..n]),
                }
                body_at = request
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .map(|at| at + 4);
            }
            let (head, body) = request.split_at(body_at.unwrap_or(request.len()));
            let head = String::from_utf8_lossy(head).into_owned();
            let asked = Asked {
                path: head.split(' ').nth(1).unwrap_or_default().to_string(),
                key: header(&head, "xi-api-key").unwrap_or_default().to_string(),
                body: String::from_utf8_lossy(body).into_owned(),
            };
            let reply: Reply = answer(&asked).into();
            log.lock().unwrap().push(asked);
            let length = match reply.endless {
                None => format!("content-length: {}\r\n", reply.body.len()),
                Some(_) => String::new(),
            };
            let cost = reply
                .character_cost
                .map(|v| format!("character-cost: {v}\r\n"))
                .unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {} X\r\ncontent-type: {}\r\n{length}{cost}connection: close\r\n\r\n",
                reply.status, reply.mime
            );
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&reply.body).await;
            if let Some(taken) = reply.endless {
                let more = vec![b' '; 256 * 1024];
                while taken.load(Ordering::Relaxed) < ENDLESS_BYTES
                    && socket.write_all(&more).await.is_ok()
                {
                    taken.fetch_add(more.len(), Ordering::Relaxed);
                }
            }
        }
    });
    (host, asked)
}
