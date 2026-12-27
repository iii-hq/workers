//! The remote driver: an executor running inside the desktop guest, reached
//! over a socket. It speaks a tiny request/response protocol: each call is a
//! JSON frame `{"command": <name>, "params": {...}}` and the reply is
//! `{"success": <bool>, ...}`. We use the WebSocket channel (`/ws`), which is
//! strictly one-reply-per-command, so the socket is held behind a mutex and
//! each command serializes send-then-recv under it.
//!
//! Transport failures (send error, server close, transport error, timeout)
//! drop the socket so every later call fails fast with a clear message rather
//! than hanging; logical failures (`success: false`) surface as errors but
//! keep the connection.
//!
//! The wire's `screenshot` takes no capture parameters, so frames are fitted
//! here, as the native driver fits its own: decoded, downscaled to
//! `max_dimension` and re-encoded as JPEG at `jpeg_quality`. Coordinates come
//! in the screenshot's pixels and go out scaled back to the guest's. An idle
//! desktop sends the same bytes capture after capture, so the last frame's fit
//! is kept and reused while the guest's bytes do not change.
//!
//! An address can hold credentials. It is dialled whole, and told, kept and
//! written about without them ([`Endpoint::told`]).

use std::net::SocketAddr;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use url::Url;

use super::{Driver, Screen, Shot, encode_jpeg, image_size, target_dims};
use crate::desktop::Address;
use crate::typed::Press;

/// The largest picture a guest may send, in pixels: two 8K screens. A few
/// hundred kilobytes can hold one that takes gigabytes to open.
const MAX_PIXELS: u64 = 2 * 7_680 * 4_320;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Where a guest executor is, as a caller gave it.
pub(crate) struct Endpoint(Url);

impl Endpoint {
    /// A full ws/wss url, an http/https one (mapped to ws/wss), or a bare
    /// `host:port` (ws assumed). `/ws` is added to the path unless it is there.
    pub fn parse(endpoint: &str) -> Result<Self, String> {
        let given = endpoint.trim();
        if given.is_empty() {
            return Err(
                "endpoint is empty: pass one to sessions::start or set default_endpoint"
                    .to_string(),
            );
        }
        let (scheme, rest) = given.split_once("://").unwrap_or(("ws", given));
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "ws" | "http" => "ws",
            "wss" | "https" => "wss",
            _ => return Err("endpoint: only ws, wss, http and https addresses work".to_string()),
        };
        // Never the address itself: it can hold a password.
        let mut url = Url::parse(&format!("{scheme}://{rest}"))
            .map_err(|e| format!("endpoint is not an address ({e})"))?;
        let mut path: Vec<&str> = url.path().split('/').filter(|p| !p.is_empty()).collect();
        if path.last() != Some(&"ws") {
            path.push("ws");
        }
        let path = path.join("/");
        url.set_path(&path);
        url.set_fragment(None);
        Ok(Self(url))
    }

    /// The address without credentials or a query (a token goes in one).
    pub fn told(&self) -> String {
        let mut told = self.0.clone();
        let _ = told.set_username("");
        let _ = told.set_password(None);
        told.set_query(None);
        told.into()
    }

    pub fn address(&self, peer: Option<SocketAddr>) -> Address {
        Address {
            host: self
                .0
                .host_str()
                .unwrap_or_default()
                .trim_end_matches('.')
                .to_string(),
            port: self.0.port_or_known_default().unwrap_or_default(),
            path: self.0.path().to_string(),
            peer,
        }
    }
}

/// Who answered. One of this machine's own addresses is this machine.
fn peer(socket: &Socket) -> Option<SocketAddr> {
    let MaybeTlsStream::Plain(tcp) = socket.get_ref() else {
        return None;
    };
    let mut peer = tcp.peer_addr().ok()?;
    if tcp.local_addr().is_ok_and(|here| here.ip() == peer.ip()) {
        peer.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    Some(peer)
}

pub struct RemoteClient {
    /// The address, without what must not be told.
    endpoint: String,
    address: Address,
    socket: Mutex<Option<Socket>>,
    command_timeout: Duration,
    max_dimension: u32,
    jpeg_quality: u8,
    /// Guest pixels per screenshot pixel, from the last capture (or
    /// `screen_size`); 1:1 until either has run.
    scale: StdMutex<(f64, f64)>,
    /// The last guest frame as the wire sent it (base64), and its fit.
    last: StdMutex<Option<(String, Fitted)>>,
}

impl RemoteClient {
    /// Connect to a guest executor endpoint (see [`Endpoint::parse`]).
    pub async fn connect(
        endpoint: &str,
        connect_timeout_ms: u64,
        command_timeout_ms: u64,
        max_dimension: u32,
        jpeg_quality: u8,
    ) -> Result<Self, String> {
        let endpoint = Endpoint::parse(endpoint)?;
        let told = endpoint.told();
        let (socket, _resp) = timeout(
            Duration::from_millis(connect_timeout_ms),
            connect_async(endpoint.0.as_str()),
        )
        .await
        .map_err(|_| format!("timed out connecting to {told} after {connect_timeout_ms}ms"))?
        .map_err(|e| format!("failed to connect to {told}: {e}"))?;
        Ok(Self {
            address: endpoint.address(peer(&socket)),
            endpoint: told,
            socket: Mutex::new(Some(socket)),
            command_timeout: Duration::from_millis(command_timeout_ms),
            // The native driver's floors: a smaller frame is unreadable.
            max_dimension: max_dimension.max(320),
            jpeg_quality: jpeg_quality.clamp(1, 100),
            scale: StdMutex::new((1.0, 1.0)),
            last: StdMutex::new(None),
        })
    }

    fn set_scale(&self, guest: (u32, u32), shot: (u32, u32)) {
        *self.scale.lock().unwrap_or_else(|e| e.into_inner()) = (
            guest.0 as f64 / shot.0.max(1) as f64,
            guest.1 as f64 / shot.1.max(1) as f64,
        );
    }

    /// A screenshot coordinate in the guest's pixels.
    fn at(&self, x: i64, y: i64) -> (i64, i64) {
        let (sx, sy) = *self.scale.lock().unwrap_or_else(|e| e.into_inner());
        (
            (x as f64 * sx).round() as i64,
            (y as f64 * sy).round() as i64,
        )
    }

    /// The address, as it may be told.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub(crate) fn address(&self) -> &Address {
        &self.address
    }

    /// Send one command, read its reply. Serializes on the socket mutex; skips
    /// server-initiated ping/pong; distinguishes transport failures (drop the
    /// socket) from logical `success:false` failures (keep it).
    async fn command(&self, command: &str, params: Value) -> Result<Value, String> {
        self.send(command, params).await.map_err(|e| match e {
            CommandError::Transport(msg) | CommandError::Logical(msg) => msg,
        })
    }

    async fn send(&self, command: &str, params: Value) -> Result<Value, CommandError> {
        let mut guard = self.socket.lock().await;
        let socket = guard.as_mut().ok_or_else(|| {
            CommandError::Transport(format!("{command}: driver connection is closed"))
        })?;
        let frame = json!({ "command": command, "params": params }).to_string();

        let outcome: Result<Value, CommandError> = timeout(self.command_timeout, async {
            socket
                .send(Message::text(frame))
                .await
                .map_err(|e| CommandError::Transport(format!("{command}: send failed: {e}")))?;
            loop {
                match socket.next().await {
                    Some(Ok(Message::Text(t))) => {
                        return parse_reply(command, &t).map_err(CommandError::Logical);
                    }
                    Some(Ok(Message::Binary(b))) => {
                        return parse_reply(command, &String::from_utf8_lossy(&b))
                            .map_err(CommandError::Logical);
                    }
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => continue,
                    Some(Ok(Message::Close(_))) => {
                        return Err(CommandError::Transport(format!(
                            "{command}: server closed the connection"
                        )));
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => {
                        return Err(CommandError::Transport(format!(
                            "{command}: transport error: {e}"
                        )));
                    }
                    None => {
                        return Err(CommandError::Transport(format!(
                            "{command}: connection ended"
                        )));
                    }
                }
            }
        })
        .await
        .unwrap_or_else(|_| {
            Err(CommandError::Transport(format!(
                "{command}: timed out after {}ms",
                self.command_timeout.as_millis()
            )))
        });

        // A transport failure may leave the socket desynced; drop it so the
        // next call fails fast instead of hanging on a stale connection.
        if matches!(outcome, Err(CommandError::Transport(_))) {
            *guard = None;
        }
        outcome
    }

    /// A command whose reply carries nothing beyond success (pointer, keyboard,
    /// and file-write actions). Collapses the `.await?; Ok(())` boilerplate.
    async fn command_ok(&self, command: &str, params: Value) -> Result<(), String> {
        self.command(command, params).await.map(|_| ())
    }

    /// A command that types. A guest that refuses it can say what it could not
    /// type, so its words stop here: see [`crate::typed`].
    async fn typed(&self, command: &str, params: Value) -> Result<(), String> {
        match self.send(command, params).await {
            Ok(_) => Ok(()),
            Err(CommandError::Transport(msg)) => Err(msg),
            Err(CommandError::Logical(_)) => Err(format!(
                "{command}: the desktop refused it (what it said is not repeated: it can hold \
                 the text)"
            )),
        }
    }
}

/// A guest frame fitted to `max_dim` and re-encoded as JPEG.
struct Fitted {
    jpeg: Vec<u8>,
    /// The guest's own frame size.
    guest: (u32, u32),
    /// The size sent on, what the model's coordinates are in.
    shot: (u32, u32),
}

fn fit(bytes: &[u8], max_dim: u32, quality: u8) -> Result<Fitted, String> {
    let size = image_size(bytes).ok_or("screenshot: undecodable image")?;
    if u64::from(size.width) * u64::from(size.height) > MAX_PIXELS {
        return Err(format!(
            "screenshot: a picture of {} × {} is larger than any screen",
            size.width, size.height
        ));
    }
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("screenshot: undecodable image: {e}"))?;
    let guest = (img.width(), img.height());
    let shot = target_dims(guest.0, guest.1, max_dim);
    Ok(Fitted {
        jpeg: encode_jpeg(img, shot.0, shot.1, quality)?,
        guest,
        shot,
    })
}

/// Whether a failed command left the socket usable. Transport failures drop the
/// connection; logical `success:false` failures keep it.
enum CommandError {
    Transport(String),
    Logical(String),
}

/// Parse an executor reply. `success:true` returns the whole object (so
/// callers can read `image_data`, `stdout`, etc.); `success:false` maps to a
/// readable error, preferring an `error` string and falling back to the
/// `return_code`/`stderr` composite the wire uses for shell failures.
fn parse_reply(command: &str, text: &str) -> Result<Value, String> {
    let v: Value =
        serde_json::from_str(text).map_err(|e| format!("{command}: invalid reply json: {e}"))?;
    if v.get("success").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(v);
    }
    if let Some(err) = v.get("error").and_then(Value::as_str) {
        return Err(format!("{command}: {err}"));
    }
    if let Some(rc) = v.get("return_code").or_else(|| v.get("returncode")) {
        let stderr = v.get("stderr").and_then(Value::as_str).unwrap_or("");
        return Err(format!("{command}: failed (return_code={rc}) {stderr}"));
    }
    Err(format!("{command}: driver returned success=false"))
}

#[async_trait]
impl Driver for RemoteClient {
    async fn screen_size(&self) -> Result<Screen, String> {
        let v = self.command("get_screen_size", json!({})).await?;
        // Some builds nest under `size`, others return width/height flat.
        let obj = v.get("size").unwrap_or(&v);
        let width = obj
            .get("width")
            .and_then(Value::as_u64)
            .ok_or("get_screen_size: reply missing width")?;
        let height = obj
            .get("height")
            .and_then(Value::as_u64)
            .ok_or("get_screen_size: reply missing height")?;
        // The size the model sees: screenshots are fitted the same way.
        let guest = (width as u32, height as u32);
        let (tw, th) = target_dims(guest.0, guest.1, self.max_dimension);
        self.set_scale(guest, (tw, th));
        Ok(Screen {
            width: tw,
            height: th,
        })
    }

    async fn screenshot(&self) -> Result<Shot, String> {
        let mut v = self.command("screenshot", json!({})).await?;
        let Some(Value::String(b64)) = v.get_mut("image_data").map(Value::take) else {
            return Err("screenshot: reply missing image_data".to_string());
        };
        if let Some((wire, fitted)) = &*self.last.lock().unwrap_or_else(|e| e.into_inner())
            && *wire == b64
        {
            self.set_scale(fitted.guest, fitted.shot);
            return Ok(Shot::new(fitted.jpeg.clone()));
        }
        let bytes = STANDARD
            .decode(&b64)
            .map_err(|e| format!("screenshot: invalid base64: {e}"))?;
        if bytes.is_empty() {
            return Err("screenshot: driver returned an empty image".to_string());
        }
        let (max_dim, quality) = (self.max_dimension, self.jpeg_quality);
        let fitted = tokio::task::spawn_blocking(move || fit(&bytes, max_dim, quality))
            .await
            .map_err(|e| format!("screenshot: encode task failed: {e}"))??;
        self.set_scale(fitted.guest, fitted.shot);
        let shot = Shot::new(fitted.jpeg.clone());
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some((b64, fitted));
        Ok(shot)
    }

    async fn left_click(&self, x: i64, y: i64) -> Result<(), String> {
        let (x, y) = self.at(x, y);
        self.command_ok("left_click", json!({ "x": x, "y": y }))
            .await
    }

    async fn right_click(&self, x: i64, y: i64) -> Result<(), String> {
        let (x, y) = self.at(x, y);
        self.command_ok("right_click", json!({ "x": x, "y": y }))
            .await
    }

    async fn double_click(&self, x: i64, y: i64) -> Result<(), String> {
        let (x, y) = self.at(x, y);
        self.command_ok("double_click", json!({ "x": x, "y": y }))
            .await
    }

    async fn move_cursor(&self, x: i64, y: i64) -> Result<(), String> {
        let (x, y) = self.at(x, y);
        self.command_ok("move_cursor", json!({ "x": x, "y": y }))
            .await
    }

    async fn scroll(&self, x: i64, y: i64, scroll_x: i64, scroll_y: i64) -> Result<(), String> {
        let (x, y) = self.at(x, y);
        self.command_ok(
            "scroll",
            json!({ "x": x, "y": y, "scroll_x": scroll_x, "scroll_y": scroll_y }),
        )
        .await
    }

    async fn drag(&self, from: (i64, i64), to: (i64, i64), button: &str) -> Result<(), String> {
        let (from, to) = (self.at(from.0, from.1), self.at(to.0, to.1));
        self.command_ok(
            "drag",
            json!({ "path": [[from.0, from.1], [to.0, to.1]], "button": button }),
        )
        .await
    }

    async fn type_text(&self, text: &str) -> Result<(), String> {
        self.typed("type_text", json!({ "text": text })).await
    }

    async fn keypress(&self, keys: &[String]) -> Result<(), String> {
        let params = json!({ "keys": keys });
        match Press::of(keys) {
            Press::Keys(_) => self.command_ok("hotkey", params).await,
            Press::Characters(_) => self.typed("hotkey", params).await,
        }
    }

    async fn close(&self) -> Result<(), String> {
        let mut guard = self.socket.lock().await;
        if let Some(mut socket) = guard.take() {
            let _ = socket.close(None).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_dialled_whole_and_told_without_its_secrets() {
        let given = "http://mira:pa55word@Desk.acme.test:8901/?token=k3y#part";
        let endpoint = Endpoint::parse(given).unwrap();
        // `/ws` goes on the path, not on the query.
        assert_eq!(
            endpoint.0.as_str(),
            "ws://mira:pa55word@desk.acme.test:8901/ws?token=k3y"
        );
        assert_eq!(endpoint.told(), "ws://desk.acme.test:8901/ws");
        for bad in ["ftp://mira:pa55word@desk", "ws://mira:pa55word@:99999"] {
            let error = Endpoint::parse(bad).err().unwrap();
            assert!(!error.contains("pa55word"), "{error}");
        }
    }

    #[tokio::test]
    async fn a_failed_connection_tells_no_secret() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let secret = format!("ws://mira:pa55word@127.0.0.1:{port}/ws?token=k3y");
        let error = RemoteClient::connect(&secret, 1_000, 1_000, 1_280, 80)
            .await
            .err()
            .unwrap();
        assert!(
            !error.contains("pa55word") && !error.contains("k3y"),
            "{error}"
        );
        assert!(
            error.contains(&format!("ws://127.0.0.1:{port}/ws")),
            "{error}"
        );
    }

    /// A PNG's header alone says it is `width` × `height`.
    fn png_of(width: u32, height: u32) -> Vec<u8> {
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(image::GrayImage::new(1, 1))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png[16..20].copy_from_slice(&width.to_be_bytes());
        png[20..24].copy_from_slice(&height.to_be_bytes());
        // The header's own checksum.
        let crc = png[12..29].iter().fold(!0u32, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1))
            })
        });
        png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        png
    }

    #[test]
    fn a_picture_larger_than_any_screen_is_never_opened() {
        let error = fit(&png_of(22_000, 22_000), 1_280, 80).err().unwrap();
        assert!(error.contains("22000 × 22000"), "{error}");
        // One of a real size gets past that (and fails: it has no pixels).
        let error = fit(&png_of(7_680, 4_320), 1_280, 80).err().unwrap();
        assert!(error.contains("undecodable"), "{error}");
    }

    #[test]
    fn ws_url_normalizes_schemes_and_path() {
        let ws_url = |given: &str| Endpoint::parse(given).map(|e| String::from(e.0));
        assert_eq!(ws_url("127.0.0.1:8000").unwrap(), "ws://127.0.0.1:8000/ws");
        assert_eq!(ws_url("http://host:8000").unwrap(), "ws://host:8000/ws");
        assert_eq!(ws_url("https://host:8443").unwrap(), "wss://host:8443/ws");
        assert_eq!(ws_url("ws://host:8000/ws").unwrap(), "ws://host:8000/ws");
        assert_eq!(ws_url("ws://host:8000/ws/").unwrap(), "ws://host:8000/ws");
        assert_eq!(ws_url("wss://host/ws").unwrap(), "wss://host/ws");
        assert!(ws_url("   ").is_err());
    }

    #[test]
    fn parse_reply_ok_returns_object() {
        let v = parse_reply("screenshot", r#"{"success":true,"image_data":"abc"}"#).unwrap();
        assert_eq!(v["image_data"], "abc");
    }

    #[test]
    fn parse_reply_surfaces_error_string() {
        let err =
            parse_reply("left_click", r#"{"success":false,"error":"no display"}"#).unwrap_err();
        assert!(err.contains("no display"), "{err}");
    }

    #[test]
    fn parse_reply_surfaces_return_code_composite() {
        let err = parse_reply(
            "run_command",
            r#"{"success":false,"return_code":2,"stderr":"boom"}"#,
        )
        .unwrap_err();
        assert!(err.contains("return_code=2"), "{err}");
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn parse_reply_rejects_invalid_json() {
        assert!(parse_reply("x", "not json").is_err());
    }

    /// A guest executor on a loopback port: a 2560x1600 desktop whose
    /// screenshots are PNGs of `frames`' sizes in turn (the last repeats);
    /// every pointer command's params are recorded.
    async fn fake_guest(
        frames: &[(u32, u32)],
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        let mut shots: Vec<String> = frames
            .iter()
            .map(|&(w, h)| {
                let mut png = Vec::new();
                image::DynamicImage::ImageRgba8(image::RgbaImage::new(w, h))
                    .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                    .unwrap();
                STANDARD.encode(png)
            })
            .collect();
        shots.reverse();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let frame: Value = serde_json::from_str(&text).unwrap();
                let reply = match frame["command"].as_str() {
                    Some("get_screen_size") => {
                        json!({ "success": true, "size": { "width": 2560, "height": 1600 } })
                    }
                    Some("screenshot") => {
                        let shot = if shots.len() > 1 {
                            shots.pop().unwrap()
                        } else {
                            shots[0].clone()
                        };
                        json!({ "success": true, "image_data": shot })
                    }
                    _ => {
                        log.lock().unwrap().push(
                            json!({ "command": frame["command"], "params": frame["params"] }),
                        );
                        json!({ "success": true })
                    }
                };
                ws.send(Message::text(reply.to_string())).await.unwrap();
            }
        });
        (addr, seen)
    }

    #[tokio::test]
    async fn guest_frames_are_fitted_and_coordinates_scaled_back() {
        let (addr, seen) = fake_guest(&[(2560, 1600)]).await;
        let client = RemoteClient::connect(&addr, 2_000, 2_000, 1280, 60)
            .await
            .unwrap();

        let screen = client.screen_size().await.unwrap();
        assert_eq!(
            (screen.width, screen.height),
            (1280, 800),
            "the size the model sees"
        );
        let shot = client.screenshot().await.unwrap();
        assert_eq!(shot.mime, "image/jpeg");
        let back = image::load_from_memory(&shot.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (1280, 800));

        client.left_click(100, 50).await.unwrap();
        client.drag((10, 10), (640, 400), "left").await.unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(
            seen[0],
            json!({ "command": "left_click", "params": { "x": 200, "y": 100 } })
        );
        assert_eq!(seen[1]["params"]["path"], json!([[20, 20], [1280, 800]]));
    }

    #[tokio::test]
    async fn an_unchanged_guest_frame_reuses_its_fit_and_a_new_one_is_fitted_again() {
        let (addr, seen) = fake_guest(&[(2560, 1600), (2560, 1600), (1920, 1080)]).await;
        let client = RemoteClient::connect(&addr, 2_000, 2_000, 1280, 60)
            .await
            .unwrap();

        client.screenshot().await.unwrap();
        // A refit of the same frame would give the same bytes too: mark the
        // cached fit so only a reuse can return it.
        if let Some((_, fitted)) = &mut *client.last.lock().unwrap() {
            fitted.jpeg = b"cached".to_vec();
        }
        let again = client.screenshot().await.unwrap();
        assert_eq!(again.bytes, b"cached");
        client.left_click(100, 50).await.unwrap();

        let resized = client.screenshot().await.unwrap();
        let back = image::load_from_memory(&resized.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (1280, 720));
        client.left_click(100, 50).await.unwrap();

        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen[0]["params"], json!({ "x": 200, "y": 100 }));
        assert_eq!(seen[1]["params"], json!({ "x": 150, "y": 75 }));
    }
}
