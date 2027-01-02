//! A stand-in for whatever this worker talks to: answers over HTTP, and over a
//! WebSocket one message at a time, and keeps what it was asked.

#![allow(dead_code)] // Each test uses a part of it.

pub mod machine;

use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone)]
pub struct Asked {
    /// `GET /v1/identity`
    pub line: String,
    /// In small letters, as they came.
    pub headers: String,
    pub body: Value,
}

type Answer = dyn Fn(&Asked) -> (u16, String) + Send + Sync;

pub struct StandIn {
    pub url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl StandIn {
    pub async fn new(answer: impl Fn(&Asked) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
        let (answer, log): (Arc<Answer>, _) = (Arc::new(answer), asked.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, answer.clone(), log.clone()));
            }
        });
        Self { url, asked }
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

/// What begins a connection, without taking it off the line.
async fn begins(stream: &TcpStream) -> String {
    let mut seen = [0; 8192];
    loop {
        match stream.peek(&mut seen).await {
            Ok(n) if n > 0 => {
                let text = String::from_utf8_lossy(&seen[..n]).into_owned();
                if text.contains("\r\n\r\n") || n == seen.len() {
                    return text;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            _ => return String::new(),
        }
    }
}

/// A lease's input line, as Simlock has it: ready at once, and what comes over it
/// is kept.
async fn take_input(stream: TcpStream, path: &str, log: &Mutex<Vec<Asked>>) {
    let mut line = tokio_tungstenite::accept_async(stream).await.unwrap();
    let screen: &[u8] = br#"{"width":1000,"height":2000}"#;
    for bytes in [vec![0x83], [&[0x82_u8][..], screen].concat()] {
        line.send(Message::binary(bytes)).await.unwrap();
    }
    while let Some(Ok(message)) = line.next().await {
        let bytes = message.into_data();
        let body = bytes.get(1..).map(serde_json::from_slice::<Value>);
        let Some(Ok(body)) = body else {
            continue;
        };
        log.lock().unwrap().push(Asked {
            line: format!("WS {path}"),
            headers: String::new(),
            body,
        });
    }
}

/// Each message is asked as `WS /path`. An empty answer is none.
async fn converse(stream: TcpStream, head: &str, answer: &Answer, log: &Mutex<Vec<Asked>>) {
    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
    if path.ends_with("/input") {
        return take_input(stream, &path, log).await;
    }
    let mut line = tokio_tungstenite::accept_async(stream).await.unwrap();
    while let Some(Ok(message)) = line.next().await {
        let Ok(text) = message.to_text() else {
            continue;
        };
        let asked = Asked {
            line: format!("WS {path}"),
            headers: head.to_lowercase(),
            body: serde_json::from_str(text).unwrap_or_default(),
        };
        if asked.body.is_null() {
            continue;
        }
        log.lock().unwrap().push(asked.clone());
        let (_, body) = answer(&asked);
        if !body.is_empty() {
            let _ = line.send(body.into()).await;
        }
    }
}

/// One request for each connection.
async fn serve(mut stream: TcpStream, answer: Arc<Answer>, log: Arc<Mutex<Vec<Asked>>>) {
    let head = begins(&stream).await;
    if head.to_lowercase().contains("upgrade: websocket") {
        return converse(stream, &head, answer.as_ref(), &log).await;
    }
    let mut held = Vec::new();
    let mut piece = [0; 4096];
    let head = loop {
        if let Some(at) = held.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut piece).await {
            Ok(n) if n > 0 => held.extend_from_slice(&piece[..n]),
            _ => return,
        }
    };
    let text = String::from_utf8_lossy(&held[..head]).into_owned();
    let (line, headers) = text.split_once("\r\n").unwrap();
    let headers = headers.to_lowercase();
    let length: usize = headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "))
        .map_or(0, |n| n.trim().parse().unwrap());
    while held.len() < head + 4 + length {
        match stream.read(&mut piece).await {
            Ok(n) if n > 0 => held.extend_from_slice(&piece[..n]),
            _ => return,
        }
    }
    let asked = Asked {
        line: line.trim_end_matches(" HTTP/1.1").to_string(),
        headers,
        body: serde_json::from_slice(&held[head + 4..]).unwrap_or_default(),
    };
    log.lock().unwrap().push(asked.clone());
    let (status, body) = answer(&asked);
    let extra = if status == 302 {
        "location: http://127.0.0.1:1/elsewhere\r\n"
    } else {
        ""
    };
    let out = format!(
        "HTTP/1.1 {status} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra}connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(out.as_bytes()).await;
}
