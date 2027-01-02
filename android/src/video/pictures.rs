//! A viewer needs a whole picture and every change since. Keep at most
//! 8 MiB or three seconds at 60 fps. After that, join at the next key.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream;
use iii_device_control::avc::{DELTA, DESCRIPTION, KEY, META};
use iii_sdk::InputStream;
use tokio::sync::{broadcast, watch};
use tokio::time::Instant;

pub(super) type Size = (u16, u16);
/// How long a full check of the lock counts.
const FRESH: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Group {
    header: Vec<u8>,
    pictures: VecDeque<Bytes>,
    bytes: usize,
}

pub(super) struct Pictures {
    group: Mutex<Group>,
    live: broadcast::Sender<Bytes>,
    open: watch::Sender<Instant>,
}

impl Pictures {
    pub fn new() -> Self {
        Self {
            group: Mutex::default(),
            live: broadcast::channel(16).0,
            open: watch::channel(Instant::now()).0,
        }
    }

    fn group(&self) -> MutexGuard<'_, Group> {
        self.group.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn checked(&self) {
        self.open.send_replace(Instant::now());
    }

    /// Whether the last full check is young enough for a picture to go out.
    pub fn fresh(&self) -> bool {
        self.open.borrow().elapsed() < FRESH
    }

    pub async fn empty(&self) {
        self.live.closed().await;
    }

    pub fn join(&self, end: watch::Receiver<Option<String>>) -> Viewer {
        // No picture can arrive between the replay and the subscription.
        let group = self.group();
        Viewer {
            replay: group.pictures.clone(),
            live: self.live.subscribe(),
            open: self.open.subscribe(),
            end,
        }
    }

    /// The client gives whole frames, sometimes several in one packet.
    pub fn send(&self, packet: Vec<u8>) -> Result<Option<Size>, String> {
        let mut bytes = Bytes::from(packet);
        let mut group = self.group();
        let mut resized = None;
        while !bytes.is_empty() {
            let length = u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize;
            let frame = bytes.split_to(4 + length);
            let picture = match frame[4] {
                META => {
                    #[derive(serde::Deserialize)]
                    struct Meta {
                        width: u16,
                        height: u16,
                    }
                    let meta: Meta =
                        serde_json::from_slice(&frame[5..]).map_err(|_| "missing video size")?;
                    resized = Some((meta.width, meta.height));
                    *group = Group::default();
                    group.header.extend_from_slice(&frame);
                    continue;
                }
                DESCRIPTION => {
                    group.header.extend_from_slice(&frame);
                    continue;
                }
                KEY => {
                    group.pictures.clear();
                    group.bytes = 0;
                    Bytes::from([&group.header[..], &frame].concat())
                }
                DELTA => frame,
                _ => return Err("unexpected video frame".into()),
            };
            if picture[4] == META || !group.pictures.is_empty() {
                group.bytes += picture.len();
                if group.bytes > 8 * 1024 * 1024 || group.pictures.len() >= 180 {
                    group.pictures.clear();
                } else {
                    group.pictures.push_back(picture.clone());
                }
            }
            let _ = self.live.send(picture);
        }
        Ok(resized)
    }
}

pub(super) struct Viewer {
    replay: VecDeque<Bytes>,
    live: broadcast::Receiver<Bytes>,
    open: watch::Receiver<Instant>,
    end: watch::Receiver<Option<String>>,
}

impl Viewer {
    fn reason(&self) -> Option<String> {
        self.end.borrow().clone().or_else(|| {
            (self.open.borrow().elapsed() >= FRESH).then(|| super::guard::UNKNOWN.into())
        })
    }

    async fn next(&mut self) -> Option<Bytes> {
        if self.reason().is_some() {
            return None;
        }
        if let Some(bytes) = self.replay.pop_front() {
            return Some(bytes);
        }
        tokio::select! {
            biased;
            _ = self.end.changed() => None,
            // A viewer that missed a change needs to start again.
            result = self.live.recv() => result.ok().filter(|_| self.reason().is_none()),
        }
    }

    pub async fn picture(mut self) -> Result<InputStream, String> {
        while let Some(first) = self.next().await {
            if first[4] == META {
                self.replay.push_front(first);
                return Ok(InputStream::from_stream(stream::unfold(
                    Some(self),
                    |state| async {
                        let mut viewer = state?;
                        // The SDK notices a reader leaving only on a write.
                        // An empty chunk checks that even while the screen rests.
                        let piece = tokio::time::timeout(Duration::from_secs(2), viewer.next())
                            .await
                            .unwrap_or_else(|_| Some(Bytes::new()));
                        if let Some(piece) = piece {
                            return Some((Ok::<_, String>(piece), Some(viewer)));
                        }
                        let why = viewer.reason()?;
                        if !super::TOLD.iter().any(|told| why.starts_with(told)) {
                            return None;
                        }
                        let ended = iii_device_control::avc::frame(7, why.as_bytes());
                        Some((Ok(Bytes::from(ended)), None))
                    },
                )));
            }
        }
        Err(self.reason().unwrap_or_else(|| "the video ended".into()))
    }
}
