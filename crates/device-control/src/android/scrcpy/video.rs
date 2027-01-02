//! The video: a byte that says somebody is there, the codec, then packets. Each
//! has a header of 12 bytes: when it is shown, with three flags in front, and how
//! long it is; or, with the first flag, the size of the pictures from here on.

use std::io::{Error, ErrorKind, Result};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::time::{Duration, Instant};

use crate::avc::Turning;

const H264: u32 = u32::from_be_bytes(*b"h264");
const HEADER: usize = 12;
const SESSION: u64 = 1 << 63;
const KEY: u64 = 1 << 61;
/// A packet larger than this is none.
const MOST: usize = 8 * 1024 * 1024;
const LONGEST_EDGE: u32 = 16_384;
/// What comes from the device is a stranger's: more than this in one second is no
/// video of a screen either.
const MOST_PACKETS: u32 = 400;
const MOST_BYTES: usize = 32 * 1024 * 1024;

/// Reads the server's first stream.
pub struct Video<R> {
    from: R,
    held: Vec<u8>,
    begun: bool,
    turning: Turning,
    /// Since when this second counts, and its packets and bytes.
    second: (Instant, u32, usize),
}

impl<R: AsyncRead + Unpin> Video<R> {
    pub fn new(from: R) -> Self {
        Self {
            from,
            held: Vec::new(),
            begun: false,
            turning: Turning::new((0, 0)),
            second: (Instant::now(), 0, 0),
        }
    }

    /// The next frames for the page (see [`crate::avc`]), one or more. `None` once
    /// the server has ended. Stopped half way, it goes on where it was.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            while let Some(frames) = self.packet()? {
                if !frames.is_empty() {
                    return Ok(Some(frames));
                }
            }
            let read = self.from.read_buf(&mut self.held).await?;
            self.count(0, read)?;
            if read == 0 {
                return match self.held.is_empty() && self.begun {
                    true => Ok(None),
                    false => Err(ErrorKind::UnexpectedEof.into()),
                };
            }
        }
    }

    fn count(&mut self, packets: u32, bytes: usize) -> Result<()> {
        if self.second.0.elapsed() >= Duration::from_secs(1) {
            self.second = (Instant::now(), 0, 0);
        }
        self.second.1 += packets;
        self.second.2 += bytes;
        if self.second.1 > MOST_PACKETS || self.second.2 > MOST_BYTES {
            return Err(wrong("the device sends more than a screen can show"));
        }
        Ok(())
    }

    /// The frames of one whole packet, none for one that shows nothing yet.
    /// `None` when more has to be read.
    fn packet(&mut self) -> Result<Option<Vec<u8>>> {
        if !self.begun {
            let Some([_, codec @ ..]) = self.held.first_chunk::<5>() else {
                return Ok(None);
            };
            // 0 and 1 mean that it can't show this screen.
            if u32::from_be_bytes(*codec) != H264 {
                return Err(wrong("the device sends no H.264"));
            }
            self.held.drain(..5);
            self.begun = true;
        }
        let Some(header) = self.held.first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let [a, b, c, d, rest @ ..] = *header;
        let [e, f, g, h, i, j, k, l] = rest;
        let flags = u64::from_be_bytes([a, b, c, d, e, f, g, h]);
        let last = u32::from_be_bytes([i, j, k, l]);
        if flags & SESSION != 0 {
            let size = (u32::from_be_bytes([e, f, g, h]), last);
            let fits = |edge| (1..=LONGEST_EDGE).contains(&edge);
            if !fits(size.0) || !fits(size.1) {
                return Err(wrong("the device named no size for its picture"));
            }
            self.turning.resized(size);
            self.held.drain(..HEADER);
            self.count(1, 0)?;
            return Ok(Some(Vec::new()));
        }
        let length = last as usize;
        if length > MOST {
            return Err(wrong("the device sent something that is no video"));
        }
        let Some(data) = self.held.get(HEADER..HEADER + length) else {
            return Ok(None);
        };
        let frames = self.turning.turn(Some(flags & KEY != 0), data);
        self.held.drain(..HEADER + length);
        self.count(1, 0)?;
        Ok(Some(frames))
    }
}

fn wrong(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what)
}

/// The bytes here are made after the format as scrcpy 5.2's `Streamer.java`
/// writes it. None of them is a recording.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::avc::{DELTA, DESCRIPTION, KEY as WHOLE, META, cut, meta};
    use tokio::io::AsyncWriteExt;

    const BEGIN: &[u8] = b"\0h264";
    const SETS: &[u8] = &[0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0, 0, 0, 1, 0x68, 0xce];
    const CONFIG: u64 = 1 << 62;

    fn session(width: u32, height: u32) -> Vec<u8> {
        let edges = [width.to_be_bytes(), height.to_be_bytes()].concat();
        [&[0x80, 0, 0, 0][..], &edges].concat()
    }

    fn packet(flags: u64, data: &[u8]) -> Vec<u8> {
        let length = (data.len() as u32).to_be_bytes();
        [&flags.to_be_bytes()[..], &length, data].concat()
    }

    fn stream() -> Vec<u8> {
        [
            BEGIN,
            &session(720, 1600),
            &packet(CONFIG, SETS),
            &packet(KEY | 5_000, &[0, 0, 0, 1, 0x65, 9]),
            &packet(21_000, &[0, 0, 0, 1, 0x41, 8]),
            // The phone is turned.
            &session(1600, 720),
            &packet(CONFIG, SETS),
            &packet(KEY | 40_000, &[0, 0, 0, 1, 0x65, 7]),
        ]
        .concat()
    }

    async fn all(bytes: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
        let mut video = Video::new(bytes);
        let mut frames = Vec::new();
        while let Some(more) = video.next().await? {
            frames.extend(cut(&more));
        }
        Ok(frames)
    }

    #[tokio::test]
    async fn the_video_becomes_frames_and_begins_anew_when_the_phone_is_turned() {
        let frames = all(&stream()).await.unwrap();
        let tags: Vec<u8> = frames.iter().map(|(tag, _)| *tag).collect();
        let first = [META, DESCRIPTION, WHOLE, DELTA];
        assert_eq!(tags, [&first[..], &first[..3]].concat());
        assert_eq!(frames[0].1, meta(720, 1600)[5..]);
        assert_eq!(frames[2].1, [0, 0, 0, 2, 0x65, 9]);
        assert_eq!(frames[4].1, meta(1600, 720)[5..]);
    }

    #[tokio::test]
    async fn it_may_come_in_any_pieces_and_be_stopped_half_way() {
        let (mut device, ours) = tokio::io::duplex(64);
        let mut video = Video::new(ours);
        let mut frames = Vec::new();
        for byte in stream() {
            device.write_all(&[byte]).await.unwrap();
            // Whoever waits is stopped again and again, as in a `select!`.
            let asked = tokio::time::timeout(std::time::Duration::ZERO, video.next());
            if let Ok(more) = asked.await {
                frames.extend(cut(&more.unwrap().unwrap()));
            }
        }
        drop(device);
        while let Some(more) = video.next().await.unwrap() {
            frames.extend(cut(&more));
        }
        assert_eq!(frames, all(&stream()).await.unwrap());
    }

    #[tokio::test]
    async fn a_flood_is_an_error() {
        let turns = [BEGIN, &session(720, 1600).repeat(401)].concat();
        assert!(all(&turns).await.is_err());
        let large = packet(0, &vec![0; 7 * 1024 * 1024]);
        assert!(all(&[BEGIN, &large.repeat(5)].concat()).await.is_err());
        // A second later it counts anew.
        tokio::time::pause();
        let (mut device, ours) = tokio::io::duplex(1 << 20);
        let mut video = Video::new(ours);
        device.write_all(BEGIN).await.unwrap();
        for _ in 0..3 {
            device
                .write_all(&session(720, 1600).repeat(300))
                .await
                .unwrap();
            let waits = tokio::time::timeout(Duration::from_secs(2), video.next());
            assert!(waits.await.is_err(), "nothing to show, and nothing wrong");
        }
    }

    #[tokio::test]
    async fn what_is_no_video_is_an_error_and_never_a_picture() {
        let long = [&0u64.to_be_bytes()[..], &u32::MAX.to_be_bytes()].concat();
        for bytes in [
            &b""[..],
            b"\0h26",
            b"\0\0\0\0\0",
            b"\0\0\0\0\x01",
            b"\0h265",
            &[BEGIN, &session(0, 1600)].concat(),
            &[BEGIN, &session(720, 1 << 20)].concat(),
            &[BEGIN, &long].concat(),
            &stream()[..stream().len() - 1],
        ] {
            assert!(all(bytes).await.is_err(), "{bytes:?}");
        }
        assert_eq!(all(BEGIN).await.unwrap(), []);
    }
}
