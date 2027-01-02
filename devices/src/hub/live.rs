//! A device's live picture from the hub, brought into Simlock's frames.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{Bytes, Message};

use super::avc::Turning;
use super::{Hub, TIMEOUT, away, fine, refused};
use crate::frames::{ALIVE, frame, meta, whole};
use crate::models::Platform;
use crate::source::{Failure, Picture, Socket, other};

/// A screen on which nothing moves sends nothing. After this long we make sure
/// that somebody is there.
const STILL_FOR: Duration = Duration::from_secs(10);
/// The first picture of an emulator that wasn't looked at yet takes a while.
const FIRST_WITHIN: Duration = Duration::from_secs(60);
/// Frames on their way to a page. A slow one holds the hub back, which then
/// leaves out pictures by itself.
const WAITING: usize = 16;

type Out = mpsc::Sender<Result<Vec<u8>, String>>;

const BROKE: &str = "the picture broke off";

#[derive(Deserialize)]
struct Size {
    width: f64,
    height: f64,
}

impl Size {
    fn whole(&self) -> Option<(u32, u32)> {
        let side = |s: f64| (1.0..=16_384.0).contains(&s).then_some(s as u32);
        side(self.width).zip(side(self.height))
    }
}

// ── iPhones ─────────────────────────────────────────────────────────────

/// serve-sim has Simlock's frames already, but for the first one.
pub(super) async fn sim(hub: &Hub, device: &str) -> Result<Picture, Failure> {
    let mut answer = open(hub, device).await?;
    let first = tokio::time::timeout(TIMEOUT, answer.chunk()).await;
    let Ok(Ok(Some(first))) = first else {
        return Err(away());
    };
    // It knows the size once it captures, and that began with this stream.
    let url = hub.of(Platform::Ios, &["helper", device, "config"]);
    let size: Size = hub.json(hub.http.get(url), TIMEOUT).await?;
    let (width, height) = size.whole().ok_or_else(refused)?;
    let (out, pieces) = mpsc::channel(WAITING);
    let _ = out.send(Ok(meta(width, height))).await;
    tokio::spawn(carry_sim(
        hub.clone(),
        device.to_string(),
        answer,
        first.to_vec(),
        out,
    ));
    Ok(Picture::Pieces(pieces))
}

async fn open(hub: &Hub, device: &str) -> Result<Response, Failure> {
    let url = hub.of(Platform::Ios, &["helper", device, "stream.avcc"]);
    // No limit on the whole: it lasts as long as somebody watches.
    let answer = hub.send(hub.http.get(url));
    let answer = tokio::time::timeout(TIMEOUT, answer)
        .await
        .map_err(|_| away())??;
    if answer.status() == StatusCode::CONFLICT {
        return Err(other("this device shows its picture over WebRTC only"));
    }
    fine(answer)
}

async fn carry_sim(hub: Hub, device: String, mut answer: Response, mut held: Vec<u8>, out: Out) {
    let mut heard = true;
    loop {
        match whole(&mut held) {
            Ok(frames) if frames.is_empty() => {}
            Ok(frames) => {
                if out.send(Ok(frames)).await.is_err() {
                    return;
                }
            }
            Err(why) => return tell(&out, why).await,
        }
        let piece = tokio::select! {
            () = out.closed() => return,
            piece = tokio::time::timeout(STILL_FOR, answer.chunk()) => piece,
        };
        match piece {
            Ok(Ok(Some(piece))) => {
                heard = true;
                held.extend_from_slice(&piece);
            }
            // The stream can stay open though its helper stopped. A new one
            // begins with a whole picture, so nobody sees the change.
            Err(_) if heard => match open(&hub, &device).await {
                Ok(again) => {
                    answer = again;
                    held.clear();
                    heard = false;
                }
                Err(_) => return tell(&out, BROKE.into()).await,
            },
            _ => return tell(&out, BROKE.into()).await,
        }
    }
}

// ── Android ─────────────────────────────────────────────────────────────

pub(super) async fn emu(hub: &Hub, device: &str) -> Result<Picture, Failure> {
    #[derive(Deserialize)]
    struct Health {
        size: Size,
    }
    let url = hub.of_device(Platform::Android, &["health"], device);
    let health: Health = hub.json(hub.http.get(url), FIRST_WITHIN).await?;
    let size = health.size.whole().ok_or_else(refused)?;
    let socket = hub
        .connect(Platform::Android, &["ws"], device, "frame-meta=1")
        .await?;
    let (out, pieces) = mpsc::channel(WAITING);
    let turning = Turning::new(size);
    tokio::spawn(carry_emu(
        hub.clone(),
        device.to_string(),
        socket,
        turning,
        out,
    ));
    Ok(Picture::Pieces(pieces))
}

async fn carry_emu(hub: Hub, device: String, mut socket: Socket, mut turning: Turning, out: Out) {
    let mut asked = false;
    loop {
        let heard = tokio::select! {
            () = out.closed() => break,
            heard = tokio::time::timeout(STILL_FOR, socket.next()) => heard,
        };
        let frames = match heard {
            Ok(Some(Ok(message))) => {
                asked = false;
                match message {
                    Message::Binary(packet) => turning.turn(&packet),
                    Message::Text(text) => {
                        if let Some(size) = another_size(&text) {
                            turning.resized(size);
                            hub.turned(&device, size);
                        }
                        Vec::new()
                    }
                    Message::Pong(_) => frame(ALIVE, b""),
                    Message::Close(_) => return tell(&out, BROKE.into()).await,
                    _ => Vec::new(),
                }
            }
            Err(_) if !asked => {
                asked = true;
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    return tell(&out, BROKE.into()).await;
                }
                Vec::new()
            }
            _ => return tell(&out, BROKE.into()).await,
        };
        if !frames.is_empty() && out.send(Ok(frames)).await.is_err() {
            break;
        }
    }
    let _ = socket.close(None).await;
}

/// `{"type":"video-session","size":{…}}`: the device was turned or folded.
fn another_size(text: &str) -> Option<(u32, u32)> {
    let said: Value = serde_json::from_str(text).ok()?;
    if said["type"] != "video-session" {
        return None;
    }
    serde_json::from_value::<Size>(said["size"].clone())
        .ok()?
        .whole()
}

async fn tell(out: &Out, why: String) {
    let _ = out.send(Err(why)).await;
}
