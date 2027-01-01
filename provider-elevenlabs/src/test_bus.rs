//! A local engine: it answers what the router and the state keep for this
//! provider, and is the other end of its streams.

use std::sync::{Arc, Mutex};

use futures::{SinkExt, StreamExt};
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

pub struct Bus {
    /// Where the service is, and its key.
    pub api_url: Mutex<String>,
    pub config: Mutex<Value>,
    pub key: Mutex<Option<&'static str>>,
    /// What a stream that is read from here holds.
    pub sound: Vec<u8>,
    /// Functions that were called.
    asked: Mutex<Vec<String>>,
    /// Messages of the stream that is written here.
    pub words: Mutex<Vec<Value>>,
    pub words_ended: tokio::sync::Notify,
    /// The end of the stream that is read from here was read.
    pub sound_ended: tokio::sync::Notify,
    /// Whoever reads that stream is told to go away.
    pub reader_leaves: tokio::sync::Notify,
    /// Held, whoever reads that stream takes nothing: it is slow.
    pub reads: tokio::sync::Mutex<()>,
    /// What who comes to write that stream is answered, in place of it.
    pub refuses_words: Mutex<Option<&'static str>>,
}

impl Bus {
    pub async fn start(api_url: &str, sound: Vec<u8>) -> (Arc<Self>, IIIClient) {
        let bus = Arc::new(Self {
            api_url: Mutex::new(api_url.into()),
            config: Mutex::default(),
            key: Mutex::new(Some("test-key")),
            sound,
            asked: Mutex::default(),
            words: Mutex::default(),
            words_ended: tokio::sync::Notify::new(),
            sound_ended: tokio::sync::Notify::new(),
            reader_leaves: tokio::sync::Notify::new(),
            reads: tokio::sync::Mutex::new(()),
            refuses_words: Mutex::default(),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let all = bus.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(all.clone().serve(tcp));
            }
        });
        (bus, register_worker(&url, InitOptions::default()))
    }

    pub fn asked(&self, function_id: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|id| *id == function_id).count()
    }

    /// Whether `tcp` was refused the words. It hung up by then, so it knows.
    async fn refused_words(&self, tcp: &mut TcpStream) -> bool {
        const WORDS: &[u8] = b"GET /ws/channels/words";
        const WORDS_LEN: usize = WORDS.len();
        let Some(status) = *self.refuses_words.lock().unwrap() else {
            return false;
        };
        let mut request = [0; 4096];
        while let Ok(1..WORDS_LEN) = tcp.peek(&mut request).await {
            tokio::task::yield_now().await;
        }
        if !request.starts_with(WORDS) {
            return false;
        }
        let _ = tcp.read(&mut request).await;
        let no = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
        let _ = tcp.write_all(no.as_bytes()).await;
        while let Ok(1..) = tcp.read(&mut request).await {}
        self.words_ended.notify_one();
        true
    }

    async fn serve(self: Arc<Self>, mut tcp: TcpStream) {
        if self.refused_words(&mut tcp).await {
            return;
        }
        let mut path = String::new();
        #[allow(clippy::result_large_err)]
        let shake = |request: &Request, response: Response| {
            path = request.uri().path().to_string();
            Ok(response)
        };
        let Ok(mut ws) = accept_hdr_async(tcp, shake).await else {
            return;
        };
        match path.as_str() {
            "/ws/channels/words" => {
                loop {
                    let message = tokio::select! {
                        message = ws.next() => message,
                        // The engine closes it at once then.
                        () = self.reader_leaves.notified() => {
                            let _ = ws.close(None).await;
                            break;
                        }
                    };
                    drop(self.reads.lock().await);
                    let text = match message {
                        Some(Ok(Message::Text(text))) => text,
                        Some(Ok(Message::Binary(_))) => continue,
                        _ => break,
                    };
                    let message = serde_json::from_str(&text).unwrap();
                    self.words.lock().unwrap().push(message);
                }
                self.words_ended.notify_one();
            }
            "/ws/channels/sound" => {
                let _ = ws.send(Message::binary(self.sound.clone())).await;
                let _ = ws.close(None).await;
                while let Some(Ok(_)) = ws.next().await {}
                self.sound_ended.notify_one();
            }
            _ => self.answer(ws).await,
        }
    }

    async fn answer(&self, mut ws: WebSocketStream<TcpStream>) {
        let hello = json!({ "type": "workerregistered", "worker_id": "test" });
        let _ = ws.send(Message::text(hello.to_string())).await;
        while let Some(Ok(message)) = ws.next().await {
            let Message::Text(text) = message else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["type"] != "invokefunction" || !frame["invocation_id"].is_string() {
                continue;
            }
            let id = frame["function_id"].as_str().unwrap();
            self.asked.lock().unwrap().push(id.to_string());
            let result = match id {
                "state::get" => json!("token"),
                "configuration::get" => json!({ "value": *self.config.lock().unwrap() }),
                "router::provider::resolve" => json!({
                    "configured": true,
                    "source": "config",
                    "api_url": *self.api_url.lock().unwrap(),
                    "credential": self.key.lock().unwrap().map(|key| json!({ "type": "api_key", "key": key })),
                }),
                other => panic!("{other} is not here"),
            };
            let answer = json!({
                "type": "invocationresult",
                "invocation_id": frame["invocation_id"],
                "function_id": id,
                "result": result,
            });
            let _ = ws.send(Message::text(answer.to_string())).await;
        }
    }
}
