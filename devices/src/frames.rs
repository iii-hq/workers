//! Simlock's picture stream, which every source's is brought into, cut into frames: a length (4 bytes, big-endian,
//! counting the tag), a tag, and what belongs to it. The first frame says what
//! kind of picture follows.

use serde::Deserialize;
use serde_json::json;

/// A frame larger than this is none (Simlock's own limit).
const MAX_FRAME: usize = 8 * 1024 * 1024;
/// The length and the tag.
const HEAD: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// What the picture is from here on: at the start, after a turn or a fold.
    Meta(Meta),
    /// How to decode what follows: H.264's parameter sets.
    Description(Vec<u8>),
    /// A whole picture.
    Key(Vec<u8>),
    /// A change of the picture before.
    Delta(Vec<u8>),
    /// A still picture to show until the first whole one is there.
    Seed(Vec<u8>),
    /// Nothing new to see.
    Alive,
    /// The lease ended, and why: the last frame.
    Ended(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Meta {
    /// `h264` or `mjpeg`.
    pub codec: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
}

const NO_PICTURE: &str = "the source sent something that is no picture";

pub(crate) const META: u8 = 0x05;
pub(crate) const DESCRIPTION: u8 = 0x01;
pub(crate) const KEY: u8 = 0x02;
pub(crate) const DELTA: u8 = 0x03;
pub(crate) const ALIVE: u8 = 0x06;

/// One frame, for a source that doesn't send Simlock's.
pub(crate) fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEAD + payload.len());
    out.extend((payload.len() as u32 + 1).to_be_bytes());
    out.push(tag);
    out.extend_from_slice(payload);
    out
}

/// The first frame: H.264 pictures of this size follow.
pub(crate) fn meta(width: u32, height: u32) -> Vec<u8> {
    let meta = json!({ "codec": "h264", "width": width, "height": height });
    frame(META, meta.to_string().as_bytes())
}

/// Take out of `held` what is whole, so that something can follow it.
pub(crate) fn whole(held: &mut Vec<u8>) -> Result<Vec<u8>, String> {
    let mut at = 0;
    while let Some(head) = held[at..].first_chunk::<4>() {
        let length = u32::from_be_bytes(*head) as usize;
        if length == 0 || length > MAX_FRAME {
            return Err(NO_PICTURE.into());
        }
        if held.len() < at + 4 + length {
            break;
        }
        at += 4 + length;
    }
    Ok(held.drain(..at).collect())
}

/// Puts the pieces the network delivers together again.
#[derive(Debug, Default)]
pub struct Splitter {
    held: Vec<u8>,
    started: bool,
}

impl Splitter {
    /// The frames that are whole now. An error ends the stream.
    pub fn push(&mut self, piece: &[u8]) -> Result<Vec<Frame>, String> {
        self.held.extend_from_slice(piece);
        let mut frames = Vec::new();
        let mut at = 0;
        while let Some(head) = self.held[at..].first_chunk::<HEAD>() {
            let [a, b, c, d, tag] = *head;
            let length = u32::from_be_bytes([a, b, c, d]) as usize;
            if length == 0 || length > MAX_FRAME {
                return Err(NO_PICTURE.into());
            }
            let end = at + HEAD + length - 1;
            let Some(payload) = self.held.get(at + HEAD..end) else {
                break;
            };
            if let Some(frame) = read(tag, payload)? {
                let is_meta = matches!(frame, Frame::Meta(_));
                if !self.started && !is_meta && !matches!(frame, Frame::Ended(_)) {
                    return Err(NO_PICTURE.into());
                }
                self.started |= is_meta;
                frames.push(frame);
            }
            at = end;
        }
        self.held.drain(..at);
        Ok(frames)
    }
}

/// `None` for a tag of a later version, which is no reason to stop.
fn read(tag: u8, payload: &[u8]) -> Result<Option<Frame>, String> {
    let bytes = || payload.to_vec();
    Ok(Some(match tag {
        0x01 => Frame::Description(bytes()),
        0x02 => Frame::Key(bytes()),
        0x03 => Frame::Delta(bytes()),
        0x04 => Frame::Seed(bytes()),
        0x05 => {
            let meta: Meta = serde_json::from_slice(payload).map_err(|_| NO_PICTURE)?;
            let fits = |side: u32| (1..=16_384).contains(&side);
            if !fits(meta.width)
                || !fits(meta.height)
                || !matches!(meta.codec.as_str(), "h264" | "mjpeg")
            {
                return Err(NO_PICTURE.into());
            }
            Frame::Meta(meta)
        }
        0x06 => Frame::Alive,
        0x07 => {
            #[derive(Deserialize)]
            struct End {
                reason: String,
            }
            let end: Option<End> = serde_json::from_slice(payload).ok();
            Frame::Ended(end.map(|e| e.reason).unwrap_or_default())
        }
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turned(width: u32) -> Vec<u8> {
        let json = format!(r#"{{"codec":"h264","width":{width},"height":2622,"fps":30}}"#);
        frame(0x05, json.as_bytes())
    }

    #[test]
    fn what_is_whole_goes_on_and_the_rest_waits() {
        let (one, two) = (frame(KEY, b"picture"), frame(DELTA, b"change"));
        let mut held = [one.clone(), two.clone()].concat();
        let rest = held.split_off(one.len() + 3);
        assert_eq!(whole(&mut held).unwrap(), one);
        assert_eq!(whole(&mut held).unwrap(), b"");
        held.extend(rest);
        assert_eq!(whole(&mut held).unwrap(), two);
        assert!(held.is_empty());
        assert!(whole(&mut b"<html>".to_vec()).is_err());
    }

    #[test]
    fn frames_come_out_whole_however_they_were_cut() {
        let mut stream = turned(1206);
        stream.extend(frame(0x01, b"sets"));
        stream.extend(frame(0x02, &[7; 1_000]));
        stream.extend(frame(0x06, b""));
        stream.extend(frame(0x03, b"change"));
        stream.extend(frame(0x07, br#"{"reason":"expired"}"#));
        for size in [1, 4, 5, 6, 333, stream.len()] {
            let mut splitter = Splitter::default();
            let frames: Vec<Frame> = stream
                .chunks(size)
                .flat_map(|piece| splitter.push(piece).unwrap())
                .collect();
            assert_eq!(frames.len(), 6, "in pieces of {size}");
            assert!(matches!(&frames[0], Frame::Meta(m) if m.width == 1206 && m.fps == 30));
            assert_eq!(frames[2], Frame::Key(vec![7; 1_000]));
            assert_eq!(frames[4], Frame::Delta(b"change".to_vec()));
            assert_eq!(frames[5], Frame::Ended("expired".into()));
        }
    }

    #[test]
    fn what_is_no_picture_ends_the_stream() {
        for stream in [
            frame(0x02, b"a picture before anybody said what kind"),
            b"<html><body>a sign-in page".to_vec(),
            vec![0, 0, 0, 0, 5],
            frame(0x05, br#"{"codec":"h264","width":0,"height":10}"#),
            frame(0x05, br#"{"codec":"av1","width":10,"height":10}"#),
            frame(0x05, b"not json"),
        ] {
            assert!(Splitter::default().push(&stream).is_err(), "{stream:?}");
        }
    }

    #[test]
    fn a_tag_of_a_later_version_is_passed_over() {
        let mut stream = turned(10);
        stream.extend(frame(0x44, b"?"));
        stream.extend(frame(0x06, b""));
        let frames = Splitter::default().push(&stream).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1], Frame::Alive);
    }
}
