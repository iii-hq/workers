//! `serve-emu`'s video packets, brought into Simlock's frames. It sends H.264 as
//! a file has it (Annex B: start codes, and the parameter sets before a whole
//! picture); the page's decoder takes it as a container has it (avcC: a
//! description, and a length before each unit).

use crate::frames::{DELTA, DESCRIPTION, KEY, frame, meta};

const MAGIC: &[u8] = b"SEMU";
/// Version 1 of the header, which the socket sends, and version 2.
const HEADERS: [(u8, usize); 2] = [(1, 16), (2, 24)];
const IS_KEY: u8 = 1;

const PICTURE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
/// Says only that a picture begins, as each frame does by itself.
const DELIMITER: u8 = 9;

/// A packet without its header, and whether that calls it a whole picture.
fn packet(bytes: &[u8]) -> (Option<bool>, &[u8]) {
    if let Some([version, flags, ..]) = bytes.strip_prefix(MAGIC)
        && let Some((_, header)) = HEADERS.iter().find(|(v, _)| v == version)
        && let Some(data) = bytes.get(*header..)
    {
        return (Some(flags & IS_KEY != 0), data);
    }
    (None, bytes)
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
pub(super) struct Turning {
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
    pub fn turn(&mut self, bytes: &[u8]) -> Vec<u8> {
        let (key, data) = packet(bytes);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{Frame, Splitter};

    const SETS: &[u8] = &[
        0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1f, 0xaa, 0, 0, 0, 1, 0x68, 0xce, 0x3c,
    ];

    fn semu(version: u8, flags: u8, data: &[&[u8]]) -> Vec<u8> {
        let header = if version == 1 { 16 } else { 24 };
        let mut out = b"SEMU".to_vec();
        out.extend([version, flags]);
        out.resize(header, 0);
        out.extend(data.concat());
        out
    }

    #[test]
    fn packets_become_what_the_page_decodes() {
        let idr: &[u8] = &[0, 0, 1, 0x65, 1, 2, 0, 0, 3, 1];
        let change: &[u8] = &[0, 0, 0, 1, 0x41, 7, 0, 0, 1, 0x41, 8];
        for version in [1, 2] {
            let mut turning = Turning::new((1080, 2400));
            // Joined in the middle: nothing to show it on.
            assert!(turning.turn(&semu(version, 0, &[change])).is_empty());
            let mut stream = turning.turn(&semu(version, 1, &[SETS, idr]));
            stream.extend(turning.turn(&semu(version, 0, &[change])));
            // The same sets again are no news.
            stream.extend(turning.turn(&semu(version, 1, &[SETS, idr])));
            let frames = Splitter::default().push(&stream).unwrap();
            assert_eq!(frames.len(), 5);
            assert!(matches!(&frames[0], Frame::Meta(m) if (m.width, m.height) == (1080, 2400)));
            let sets = [
                1, 0x42, 0xc0, 0x1f, 0xff, 0xe1, 0, 5, 0x67, 0x42, 0xc0, 0x1f, 0xaa, 1, 0, 3, 0x68,
                0xce, 0x3c,
            ];
            assert_eq!(frames[1], Frame::Description(sets.to_vec()));
            let whole = vec![0, 0, 0, 7, 0x65, 1, 2, 0, 0, 3, 1];
            assert_eq!(frames[2], Frame::Key(whole.clone()));
            let changed = vec![0, 0, 0, 2, 0x41, 7, 0, 0, 0, 2, 0x41, 8];
            assert_eq!(frames[3], Frame::Delta(changed));
            assert_eq!(frames[4], Frame::Key(whole));
        }
    }

    #[test]
    fn a_turned_device_begins_another_picture() {
        let mut turning = Turning::new((1080, 2400));
        let key = semu(1, 1, &[SETS, &[0, 0, 1, 0x65, 1]]);
        turning.turn(&key);
        turning.resized((2400, 1080));
        assert!(turning.turn(&semu(1, 0, &[&[0, 0, 1, 0x41, 1]])).is_empty());
        let frames = Splitter::default().push(&turning.turn(&key)).unwrap();
        assert!(matches!(&frames[0], Frame::Meta(m) if m.width == 2400));
    }

    #[test]
    fn what_is_no_video_makes_no_picture() {
        let mut turning = Turning::new((1, 1));
        for bytes in [
            &b""[..],
            b"SEMU",
            b"SEMU\x01",
            b"<html>",
            &[0, 0, 1],
            &[0; 40],
        ] {
            assert!(turning.turn(bytes).is_empty(), "{bytes:?}");
        }
        assert!(
            turning
                .turn(&[0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 1])
                .is_empty()
        );
    }
}
