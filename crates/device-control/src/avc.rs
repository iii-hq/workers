//! H.264 as a file has it (Annex B: start codes, and the parameter sets before a
//! whole picture), turned into what a page's decoder takes (avcC: a description,
//! and a length before each unit). It goes there in frames: a length (4 bytes,
//! big-endian, counting the tag), a tag, and what belongs to it.

use serde_json::json;

pub const META: u8 = 0x05;
pub const DESCRIPTION: u8 = 0x01;
pub const KEY: u8 = 0x02;
pub const DELTA: u8 = 0x03;

const PICTURE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Says only that a picture begins, as each frame does by itself.
const DELIMITER: u8 = 9;

pub fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.extend((payload.len() as u32 + 1).to_be_bytes());
    out.push(tag);
    out.extend_from_slice(payload);
    out
}

/// The first frame: H.264 pictures of this size follow.
pub fn meta(width: u32, height: u32) -> Vec<u8> {
    let meta = json!({ "codec": "h264", "width": width, "height": height });
    frame(META, meta.to_string().as_bytes())
}

/// The units between the start codes.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<usize> = data
        .windows(3)
        .enumerate()
        .filter_map(|(at, code)| (code == [0, 0, 1]).then_some(at))
        .collect();
    let ends = starts.iter().skip(1).copied().chain([data.len()]);
    let units = starts.iter().zip(ends).map(|(start, end)| {
        let unit = &data[start + 3..end];
        // No unit ends with a zero: it belongs to the longer start code after it.
        let zeros = unit.iter().rev().take_while(|b| **b == 0).count();
        &unit[..unit.len() - zeros]
    });
    units.filter(|unit| !unit.is_empty()).collect()
}

fn kind(unit: &[u8]) -> u8 {
    unit[0] & 0x1f
}

/// `None` for sets no decoder could read.
fn description(sps: &[u8], pps: &[u8]) -> Option<Vec<u8>> {
    let [_, profile, limits, level, ..] = *sps else {
        return None;
    };
    // Lengths of four bytes, one set of each kind.
    let mut out = vec![1, profile, limits, level, 0xff, 0xe1];
    out.extend(u16::try_from(sps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend(u16::try_from(pps.len()).ok()?.to_be_bytes());
    out.extend_from_slice(pps);
    Some(out)
}

/// One stream on its way from packets to frames.
pub struct Turning {
    size: (u32, u32),
    /// The description the frames now follow. Before it, nothing can be shown.
    description: Option<Vec<u8>>,
}

impl Turning {
    pub fn new(size: (u32, u32)) -> Self {
        Self {
            size,
            description: None,
        }
    }

    /// The device was turned or folded: another picture begins.
    pub fn resized(&mut self, size: (u32, u32)) {
        self.size = size;
        self.description = None;
    }

    /// The frames a packet makes: none until a first whole picture is there.
    /// `key` is whether the source calls it a whole picture, if it says so.
    pub fn turn(&mut self, key: Option<bool>, data: &[u8]) -> Vec<u8> {
        let units = units(data);
        let find = |wanted| units.iter().copied().find(|u| kind(u) == wanted);
        let mut out = Vec::new();
        if let (Some(sps), Some(pps)) = (find(SPS), find(PPS))
            && let Some(sets) = description(sps, pps)
            && self.description.as_ref() != Some(&sets)
        {
            out.extend(meta(self.size.0, self.size.1));
            out.extend(frame(DESCRIPTION, &sets));
            self.description = Some(sets);
        }
        if self.description.is_none() {
            return out;
        }
        let mut picture = Vec::with_capacity(data.len());
        for unit in &units {
            if !matches!(kind(unit), SPS | PPS | DELIMITER) {
                picture.extend((unit.len() as u32).to_be_bytes());
                picture.extend_from_slice(unit);
            }
        }
        if !picture.is_empty() {
            let key = key.unwrap_or_else(|| find(PICTURE).is_some());
            out.extend(frame(if key { KEY } else { DELTA }, &picture));
        }
        out
    }
}

/// Frames cut apart again, for tests.
#[cfg(test)]
pub(crate) fn cut(mut stream: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut frames = Vec::new();
    while let Some((head, rest)) = stream.split_first_chunk::<4>() {
        let (frame, after) = rest.split_at(u32::from_be_bytes(*head) as usize);
        frames.push((frame[0], frame[1..].to_vec()));
        stream = after;
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETS: &[u8] = &[
        0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xaa, 0, 0, 0, 1, 0x68, 0xce, 0x3c,
    ];

    #[test]
    fn packets_become_what_the_page_decodes() {
        let idr: &[u8] = &[0, 0, 1, 0x65, 1, 2, 0, 0, 3, 1];
        let change: &[u8] = &[0, 0, 0, 1, 0x41, 7, 0, 0, 1, 0x41, 8];
        for says in [true, false] {
            let key = |it: bool| says.then_some(it);
            let mut turning = Turning::new((1080, 2400));
            // Joined in the middle: nothing to show it on.
            assert!(turning.turn(key(false), change).is_empty());
            let whole = [SETS, idr].concat();
            let mut stream = turning.turn(key(true), &whole);
            stream.extend(turning.turn(key(false), change));
            // The same sets again are no news.
            stream.extend(turning.turn(key(true), &whole));
            let picture = vec![0, 0, 0, 7, 0x65, 1, 2, 0, 0, 3, 1];
            let sets = vec![
                1, 0x42, 0xc0, 0x1f, 0xff, 0xe1, 0, 5, 0x67, 0x42, 0xc0, 0x1f, 0xaa, 1, 0, 3, 0x68,
                0xce, 0x3c,
            ];
            assert_eq!(
                cut(&stream),
                [
                    (META, meta(1080, 2400)[5..].to_vec()),
                    (DESCRIPTION, sets),
                    (KEY, picture.clone()),
                    (DELTA, vec![0, 0, 0, 2, 0x41, 7, 0, 0, 0, 2, 0x41, 8]),
                    (KEY, picture),
                ]
            );
        }
    }

    #[test]
    fn a_turned_device_begins_another_picture() {
        let mut turning = Turning::new((1080, 2400));
        let key = [SETS, &[0, 0, 1, 0x65, 1]].concat();
        turning.turn(None, &key);
        turning.resized((2400, 1080));
        assert!(turning.turn(None, &[0, 0, 1, 0x41, 1]).is_empty());
        let frames = cut(&turning.turn(None, &key));
        assert_eq!(frames[0], (META, meta(2400, 1080)[5..].to_vec()));
    }

    #[test]
    fn what_is_no_video_makes_no_picture() {
        let mut turning = Turning::new((1, 1));
        for bytes in [&b""[..], b"<html>", &[0, 0, 1], &[0; 40]] {
            assert!(turning.turn(None, bytes).is_empty(), "{bytes:?}");
        }
        let short = [0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 1];
        assert!(turning.turn(None, &short).is_empty());
    }
}
