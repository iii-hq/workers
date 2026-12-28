//! A stand-in for a Simlock pool: answers over HTTP as version 0.12.0 does, by
//! its own route declarations, and keeps what it was asked.

#![allow(dead_code)] // Each test uses a part of it.

use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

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

/// One request for each connection.
async fn serve(mut stream: TcpStream, answer: Arc<Answer>, log: Arc<Mutex<Vec<Asked>>>) {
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
