//! Playback length of the audio `router::speak` returns, read from container
//! headers so a provider that reports no `duration_secs` still yields one.
//! No decoding: WAV from its `fmt `/`data` chunks, raw PCM from the `rate`
//! (and `channels`) parameters of its MIME type, Ogg Opus/Vorbis from each
//! chained stream's last granule position, MP3 by walking the frame headers
//! (index frames skipped, the LAME delay and padding of an index frame at
//! the very start trimmed).
//! Anything else, or anything malformed, is `None`: the caller then reports
//! no duration rather than a wrong one.

use std::collections::HashMap;

/// Seconds of audio in `audio`, or `None` when the container is unknown or
/// its headers do not add up. `mime` breaks ties and carries the sample rate
/// for headerless PCM (`audio/pcm;rate=24000`, `audio/L16;rate=16000`).
pub fn measure(audio: &[u8], mime: &str) -> Option<f64> {
    let secs = if audio.starts_with(b"RIFF") {
        wav(audio)
    } else if audio.starts_with(b"OggS") {
        ogg(audio)
    } else if is_pcm_mime(mime) {
        pcm16(audio, mime)
    } else if audio.starts_with(b"ID3") || mp3_frame(audio, 0).is_some() || is_mp3_mime(mime) {
        mp3(audio)
    } else {
        None
    }?;
    (secs.is_finite() && secs >= 0.0).then_some(secs)
}

fn mime_essence(mime: &str) -> &str {
    mime.split(';').next().unwrap_or("").trim()
}

fn is_mp3_mime(mime: &str) -> bool {
    let essence = mime_essence(mime);
    essence.eq_ignore_ascii_case("audio/mpeg") || essence.eq_ignore_ascii_case("audio/mp3")
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn i64_le(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

// ── WAV ───────────────────────────────────────────────────────────────────

fn wav(b: &[u8]) -> Option<f64> {
    if b.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut byte_rate = None;
    while at + 8 <= b.len() {
        let id = &b[at..at + 4];
        let size = u32_le(b, at + 4)? as usize;
        let body = at + 8;
        if id == b"fmt " {
            let sample_rate = u32_le(b, body + 4)?;
            let block_align = u16_le(b, body + 12)?;
            let declared = u32_le(b, body + 8)?;
            let rate = if declared > 0 {
                declared
            } else {
                sample_rate.checked_mul(u32::from(block_align))?
            };
            byte_rate = Some(rate).filter(|r| *r > 0);
        } else if id == b"data" {
            let remaining = b.len() - body;
            // A streamed WAV leaves the size 0 (or 0xFFFFFFFF, which like
            // any overstated size is capped): the bytes present are what plays.
            let len = if size == 0 {
                remaining
            } else {
                size.min(remaining)
            };
            return Some(len as f64 / f64::from(byte_rate?));
        }
        at = body.checked_add(size)?.checked_add(size & 1)?;
    }
    None
}

// ── raw PCM ───────────────────────────────────────────────────────────────

fn is_pcm_mime(mime: &str) -> bool {
    let essence = mime_essence(mime);
    essence.eq_ignore_ascii_case("audio/pcm") || essence.eq_ignore_ascii_case("audio/l16")
}

fn mime_param(mime: &str, name: &str) -> Option<u32> {
    mime.split(';').skip(1).find_map(|param| {
        let (key, value) = param.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"').parse().ok())?
    })
}

/// 16-bit samples; the rate must come from the MIME type since raw PCM
/// carries no header.
fn pcm16(b: &[u8], mime: &str) -> Option<f64> {
    let rate = mime_param(mime, "rate").filter(|r| *r > 0)?;
    let channels = mime_param(mime, "channels").unwrap_or(1).max(1);
    Some(b.len() as f64 / (f64::from(rate) * f64::from(channels) * 2.0))
}

// ── Ogg (Opus, Vorbis) ────────────────────────────────────────────────────

/// One Ogg page header: where its payload starts, how long it is, its
/// stream serial and granule position, and whether it begins a stream.
struct OggPage {
    payload: usize,
    payload_len: usize,
    serial: u32,
    granule: i64,
    first_of_stream: bool,
}

fn ogg_page(b: &[u8], at: usize) -> Option<OggPage> {
    if b.get(at..at + 4)? != b"OggS" || *b.get(at + 4)? != 0 {
        return None;
    }
    let segments = usize::from(*b.get(at + 26)?);
    let table = b.get(at + 27..at + 27 + segments)?;
    let payload_len = table.iter().map(|l| usize::from(*l)).sum();
    Some(OggPage {
        payload: at + 27 + segments,
        payload_len,
        serial: u32_le(b, at + 14)?,
        granule: i64_le(b, at + 6)?,
        first_of_stream: *b.get(at + 5)? & 0x02 != 0,
    })
}

/// One logical stream of a (possibly chained) Ogg file.
struct OggStream {
    rate: f64,
    pre_skip: i64,
    last_granule: Option<i64>,
}

/// The rate and pre-skip a stream's first packet declares. Opus granules
/// count 48 kHz samples including the encoder's pre-skip (RFC 7845 §4);
/// Vorbis granules count samples at the stream's own rate.
fn ogg_codec(head: &[u8]) -> Option<(f64, i64)> {
    if head.starts_with(b"OpusHead") {
        Some((48_000.0, i64::from(u16_le(head, 10)?)))
    } else if head.starts_with(b"\x01vorbis") {
        Some((f64::from(u32_le(head, 12).filter(|r| *r > 0)?), 0))
    } else {
        None
    }
}

/// Whether `rest` is the start of a well-formed page that the data ends
/// inside of, as when audio is cut off; anything else is corruption.
fn ogg_cut_short(rest: &[u8]) -> bool {
    if rest.len() < 4 {
        return b"OggS".starts_with(rest);
    }
    if !rest.starts_with(b"OggS") || rest.get(4).is_some_and(|v| *v != 0) {
        return false;
    }
    let Some(&segments) = rest.get(26) else {
        return true;
    };
    let header = 27 + usize::from(segments);
    match rest.get(27..header) {
        Some(table) => header + table.iter().map(|l| usize::from(*l)).sum::<usize>() > rest.len(),
        None => true,
    }
}

/// Chained streams (pieces joined end to end) play one after another, so
/// their lengths add up. A stream in a codec this module does not read
/// makes the whole file unknown.
fn ogg(b: &[u8]) -> Option<f64> {
    let mut streams: Vec<OggStream> = Vec::new();
    // Serial to its latest stream, so hostile input with many streams stays
    // linear.
    let mut by_serial: HashMap<u32, usize> = HashMap::new();
    let mut at = 0;
    while let Some(page) = ogg_page(b, at) {
        // A page whose payload is cut short has not been delivered whole: its
        // granule overstates what plays.
        if page.payload + page.payload_len > b.len() {
            break;
        }
        if page.first_of_stream {
            let head = b.get(page.payload..page.payload + page.payload_len)?;
            let (rate, pre_skip) = ogg_codec(head)?;
            by_serial.insert(page.serial, streams.len());
            streams.push(OggStream {
                rate,
                pre_skip,
                last_granule: None,
            });
        } else if let Some(&index) = by_serial.get(&page.serial)
            // -1 marks a page on which no packet ends.
            && page.granule >= 0
        {
            streams[index].last_granule = Some(page.granule);
        }
        at = page.payload + page.payload_len;
    }
    // The walk stops at the end, at a last page cut short, or at something
    // that is not a page; then the pages after it were never read.
    if streams.is_empty() || (at < b.len() && !ogg_cut_short(&b[at..])) {
        return None;
    }
    let secs: f64 = streams
        .iter()
        .map(|s| (s.last_granule.unwrap_or(s.pre_skip) - s.pre_skip).max(0) as f64 / s.rate)
        .sum();
    // No codec here spends less than a byte on a second of audio: a larger
    // figure comes from a corrupt granule.
    (secs <= b.len() as f64).then_some(secs)
}

// ── MP3 ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct Mp3Frame {
    len: usize,
    samples: u32,
    sample_rate: u32,
    /// Bytes from the frame start to the Xing/Info tag (Layer III only).
    xing_at: Option<usize>,
}

const BITRATES_V1: [[u32; 15]; 3] = [
    [
        0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
    ],
    [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ],
    [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ],
];
const BITRATES_V2: [[u32; 15]; 3] = [
    [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
    ],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

fn mp3_frame(b: &[u8], at: usize) -> Option<Mp3Frame> {
    let h = b.get(at..at + 4)?;
    if h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let version = (h[1] >> 3) & 3; // 0 = 2.5, 2 = 2, 3 = 1
    let layer = (h[1] >> 1) & 3; // 1 = III, 2 = II, 3 = I
    let bitrate_index = usize::from(h[2] >> 4);
    let rate_index = usize::from((h[2] >> 2) & 3);
    if version == 1 || layer == 0 || bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
        return None;
    }
    let mpeg1 = version == 3;
    let layer_row = usize::from(3 - layer); // 0 = I, 1 = II, 2 = III
    let kbps = if mpeg1 {
        BITRATES_V1[layer_row][bitrate_index]
    } else {
        BITRATES_V2[layer_row][bitrate_index]
    };
    let sample_rate = [44_100, 48_000, 32_000][rate_index]
        >> match version {
            3 => 0,
            2 => 1,
            _ => 2,
        };
    let padding = u32::from((h[2] >> 1) & 1);
    let bps = kbps * 1000;
    let (len, samples) = match layer {
        3 => ((12 * bps / sample_rate + padding) * 4, 384),
        2 => (144 * bps / sample_rate + padding, 1152),
        _ if mpeg1 => (144 * bps / sample_rate + padding, 1152),
        _ => (72 * bps / sample_rate + padding, 576),
    };
    let mono = h[3] >> 6 == 3;
    let xing_at = (layer == 1).then_some(
        4 + match (mpeg1, mono) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        },
    );
    Some(Mp3Frame {
        len: len as usize,
        samples,
        sample_rate,
        xing_at,
    })
}

/// A frame header at or after `from` that ends exactly at the end of the
/// data or is followed by another header, so a stray sync pattern in a tag
/// or in junk is not taken for a frame.
fn first_mp3_frame(b: &[u8], from: usize) -> Option<(usize, Mp3Frame)> {
    (from..b.len().saturating_sub(3)).find_map(|at| {
        let frame = mp3_frame(b, at)?;
        let next = at + frame.len;
        (next == b.len() || mp3_frame(b, next).is_some()).then_some((at, frame))
    })
}

fn id3v2_len(b: &[u8]) -> usize {
    if !b.starts_with(b"ID3") || b.len() < 10 {
        return 0;
    }
    let size = b[6..10]
        .iter()
        .fold(0usize, |acc, x| (acc << 7) | usize::from(x & 0x7F));
    let footer = if b[5] & 0x10 != 0 { 10 } else { 0 };
    10 + size + footer
}

/// `Some(gapless samples)` when the frame at `at` is an index frame (Xing,
/// Info or VBRI: metadata in a frame's clothing, no audio), with the encoder
/// delay plus end padding its LAME-style tag records (0 without one).
/// `None` for an audio frame.
fn index_frame_gapless(b: &[u8], at: usize, frame: &Mp3Frame) -> Option<u32> {
    let tag_at = |off: usize| b.get(at + off..at + off + 4);
    if let Some(off) = frame.xing_at
        && tag_at(off).is_some_and(|t| t == b"Xing" || t == b"Info")
    {
        let flags = u32_be(b, at + off + 4).unwrap_or(0);
        // Frame count, byte count, table of contents, quality: skipped to
        // reach the encoder tag that follows them.
        let lame_at = at
            + off
            + 8
            + [(1, 4), (2, 4), (4, 100), (8, 4)]
                .iter()
                .filter(|(bit, _)| flags & bit != 0)
                .map(|(_, len)| len)
                .sum::<usize>();
        return Some(lame_gapless(b, lame_at).unwrap_or(0));
    }
    tag_at(36).is_some_and(|t| t == b"VBRI").then_some(0)
}

/// Delay plus padding from the LAME tag at `at` (also written by ffmpeg),
/// whose 9-byte encoder name starts with an alphanumeric vendor id.
fn lame_gapless(b: &[u8], at: usize) -> Option<u32> {
    let vendor = b.get(at..at + 4)?;
    if !vendor.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let d = b.get(at + 21..at + 24)?;
    let delay = (u32::from(d[0]) << 4) | (u32::from(d[1]) >> 4);
    let padding = (u32::from(d[1] & 0x0F) << 8) | u32::from(d[2]);
    Some(delay + padding)
}

/// Every whole audio frame is counted, so a truncated file or a stale index
/// count measures what is actually there. Only an index frame at the very
/// start gives a gapless trim: for pieces joined end to end, decoders trim
/// the stream's start, not each piece's. Frames at another sample rate than the
/// first are taken for false syncs, and frames must cover nearly all the
/// bytes, so other data labelled `audio/mpeg` that happens to hold a few
/// sync patterns is unknown rather than a few milliseconds long.
fn mp3(b: &[u8]) -> Option<f64> {
    // A trailing ID3v1 tag is 128 bytes starting with `TAG`.
    let end = match b.len().checked_sub(128) {
        Some(tag) if b[tag..].starts_with(b"TAG") => tag,
        _ => b.len(),
    };
    let b = &b[..end];
    let audio_start = id3v2_len(b);
    let (start, first) = first_mp3_frame(b, audio_start)?;
    let mut at = start;
    let (mut samples, mut covered, mut trim) = (0u64, 0usize, 0u64);
    while at < b.len() {
        let whole = |f: &Mp3Frame| f.sample_rate == first.sample_rate && at + f.len <= b.len();
        match mp3_frame(b, at).filter(whole) {
            Some(frame) => {
                match index_frame_gapless(b, at, &frame) {
                    // The stream's start only: a later piece's index frame
                    // is the middle of the stream to a decoder.
                    Some(gapless) if at == start => trim = u64::from(gapless),
                    Some(_) => {}
                    None => samples += u64::from(frame.samples),
                }
                covered += frame.len;
                at += frame.len;
            }
            None => match first_mp3_frame(b, at + 1) {
                Some((next, _)) => at = next,
                None => break,
            },
        }
    }
    let payload = b.len().saturating_sub(audio_start);
    if samples == 0 || covered * 10 < payload * 9 {
        return None;
    }
    let samples = samples.saturating_sub(trim);
    Some(samples as f64 / f64::from(first.sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("a duration");
        assert!(
            (actual - expected).abs() < 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    fn wav_bytes(pcm_len: usize, sample_rate: u32, channels: u16) -> Vec<u8> {
        let block = channels * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + pcm_len as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * u32::from(block)).to_le_bytes());
        out.extend_from_slice(&block.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(pcm_len as u32).to_le_bytes());
        out.extend(std::iter::repeat_n(0u8, pcm_len));
        out
    }

    #[test]
    fn wav_duration_comes_from_the_data_chunk_and_byte_rate() {
        close(measure(&wav_bytes(32_000, 16_000, 1), "audio/wav"), 1.0);
        close(measure(&wav_bytes(48_000, 24_000, 2), "audio/wav"), 0.5);
    }

    #[test]
    fn wav_skips_extra_chunks_and_trusts_bytes_present_over_a_streamed_size() {
        let mut b = wav_bytes(16_000, 16_000, 1);
        // Insert an odd-sized LIST chunk (padded to even) before `data`.
        let list = [b"LIST".as_slice(), &3u32.to_le_bytes(), b"abc\0"].concat();
        b.splice(36..36, list);
        close(measure(&b, "audio/wav"), 0.5);
        // A streamed WAV leaves the data size at 0xFFFFFFFF.
        let data_size_at = b.len() - 16_000 - 4;
        b[data_size_at..data_size_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        close(measure(&b, "audio/wav"), 0.5);
    }

    #[test]
    fn raw_pcm_needs_its_rate_in_the_mime_type() {
        let pcm = vec![0u8; 48_000];
        close(measure(&pcm, "audio/pcm;rate=24000"), 1.0);
        close(measure(&pcm, "audio/L16; rate=24000; channels=2"), 0.5);
        assert_eq!(measure(&pcm, "audio/pcm"), None);
    }

    /// One Ogg page; `head` marks the first page of a stream.
    fn ogg_page_bytes(head: bool, serial: u32, granule: i64, payload: &[u8]) -> Vec<u8> {
        assert!(payload.len() < 255);
        let mut out = b"OggS\0".to_vec();
        out.push(if head { 0x02 } else { 0 });
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&serial.to_le_bytes());
        out.extend_from_slice(&[0; 8]); // sequence + CRC (not checked)
        out.push(1);
        out.push(payload.len() as u8);
        out.extend_from_slice(payload);
        out
    }

    fn opus_head(pre_skip: u16) -> Vec<u8> {
        let mut head = b"OpusHead\x01\x01".to_vec();
        head.extend_from_slice(&pre_skip.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        head
    }

    /// An Opus stream of `secs` (a whole number of 20 ms packets apart).
    fn opus_stream(serial: u32, pre_skip: u16, secs: i64) -> Vec<u8> {
        let pre = i64::from(pre_skip);
        [
            ogg_page_bytes(true, serial, 0, &opus_head(pre_skip)),
            ogg_page_bytes(false, serial, 0, b"OpusTags"),
            ogg_page_bytes(false, serial, pre + 24_000, &[0; 40]),
            // A page on which no packet ends does not move the end.
            ogg_page_bytes(false, serial, -1, &[0; 40]),
            ogg_page_bytes(false, serial, pre + secs * 48_000, &[0; 40]),
        ]
        .concat()
    }

    #[test]
    fn ogg_opus_duration_is_the_last_granule_less_pre_skip() {
        close(measure(&opus_stream(7, 312, 2), "audio/ogg"), 2.0);
    }

    #[test]
    fn chained_ogg_streams_add_up() {
        let b = [opus_stream(7, 312, 2), opus_stream(8, 120, 3)].concat();
        close(measure(&b, "audio/ogg"), 5.0);
    }

    #[test]
    fn ogg_vorbis_uses_the_stream_rate_and_unknown_codecs_are_none() {
        let mut head = b"\x01vorbis".to_vec();
        head.extend_from_slice(&0u32.to_le_bytes());
        head.push(1);
        head.extend_from_slice(&22_050u32.to_le_bytes());
        let b = [
            ogg_page_bytes(true, 1, 0, &head),
            ogg_page_bytes(false, 1, 44_100, &[0; 8]),
        ]
        .concat();
        close(measure(&b, "audio/ogg"), 2.0);
        let flac = ogg_page_bytes(true, 1, 0, b"\x7fFLAC");
        assert_eq!(measure(&flac, "audio/ogg"), None);
    }

    /// MPEG-1 Layer III, 128 kbps, 44.1 kHz, stereo, no padding: 417 bytes.
    fn mp3_frame_bytes() -> Vec<u8> {
        let mut f = vec![0xFF, 0xFB, 0x90, 0x00];
        f.resize(417, 0);
        f
    }

    const FRAME_SECS: f64 = 1152.0 / 44_100.0;

    /// An Info index frame claiming `frames`, with a LAME tag recording
    /// `delay` and `padding`.
    fn info_frame(frames: u32, delay: u16, padding: u16) -> Vec<u8> {
        let mut f = mp3_frame_bytes();
        f[36..40].copy_from_slice(b"Info");
        f[40..44].copy_from_slice(&1u32.to_be_bytes()); // frame count present
        f[44..48].copy_from_slice(&frames.to_be_bytes());
        f[48..57].copy_from_slice(b"LAME3.100");
        let (d, p) = (u32::from(delay), u32::from(padding));
        f[48 + 21] = (d >> 4) as u8;
        f[48 + 22] = (((d & 0x0F) << 4) | (p >> 8)) as u8;
        f[48 + 23] = (p & 0xFF) as u8;
        f
    }

    fn mp3_frames(n: usize) -> Vec<u8> {
        (0..n).flat_map(|_| mp3_frame_bytes()).collect()
    }

    #[test]
    fn mp3_without_an_index_frame_is_walked_frame_by_frame() {
        let mut b = b"ID3\x04\0\0\0\0\0\x05hello".to_vec();
        b.extend(mp3_frames(10));
        close(measure(&b, "audio/mpeg"), 10.0 * FRAME_SECS);
    }

    #[test]
    fn a_trailing_id3v1_tag_is_not_audio_even_when_it_looks_like_a_frame() {
        let mut b = mp3_frames(10);
        let mut tag = b"TAG".to_vec();
        tag.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        tag.resize(128, 0);
        b.extend(tag);
        close(measure(&b, "audio/mpeg"), 10.0 * FRAME_SECS);
    }

    #[test]
    fn index_frames_are_skipped_and_their_gapless_trim_applied() {
        let mut b = info_frame(10, 576, 1152);
        b.extend(mp3_frames(10));
        close(
            measure(&b, "audio/mpeg"),
            (10.0 * 1152.0 - 576.0 - 1152.0) / 44_100.0,
        );
    }

    #[test]
    fn a_stale_index_count_is_not_trusted() {
        // Written before the encoder knew the count (0), or cut short (1000).
        for claimed in [0, 1000] {
            let mut b = info_frame(claimed, 0, 0);
            b.extend(mp3_frames(10));
            close(measure(&b, "audio/mpeg"), 10.0 * FRAME_SECS);
        }
    }

    #[test]
    fn mp3_pieces_joined_end_to_end_add_up_trimmed_once() {
        let piece = [info_frame(10, 576, 1152), mp3_frames(10)].concat();
        let b = [piece.clone(), piece].concat();
        close(
            measure(&b, "audio/mpeg"),
            (20.0 * 1152.0 - 576.0 - 1152.0) / 44_100.0,
        );
    }

    #[test]
    fn a_later_index_frame_alone_does_not_trim() {
        // A piece without an index frame, then one with a LAME tag.
        let b = [mp3_frames(10), info_frame(10, 576, 1152), mp3_frames(10)].concat();
        close(measure(&b, "audio/mpeg"), 20.0 * FRAME_SECS);
    }

    #[test]
    fn a_cut_short_last_frame_is_not_counted() {
        let mut b = mp3_frames(10);
        b.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        b.resize(b.len() + 20, 0);
        close(measure(&b, "audio/mpeg"), 10.0 * FRAME_SECS);
    }

    /// Bytes from a fixed-seed generator, so the test is repeatable.
    fn noise(seed: u64, len: usize) -> Vec<u8> {
        let mut x = seed;
        (0..len)
            .map(|_| {
                x = x
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (x >> 33) as u8
            })
            .collect()
    }

    #[test]
    fn other_data_labelled_mpeg_is_unknown_not_a_few_milliseconds() {
        for seed in 0..50 {
            assert_eq!(
                measure(&noise(seed, 256 * 1024), "audio/mpeg"),
                None,
                "seed {seed}"
            );
        }
        // Two frames lined up inside otherwise foreign data.
        let mut b = noise(7, 64 * 1024);
        b.splice(1000..1000, mp3_frames(2));
        assert_eq!(measure(&b, "audio/mpeg"), None);
    }

    #[test]
    fn ogg_with_junk_between_pages_or_an_absurd_granule_is_unknown() {
        let b = [
            opus_stream(7, 312, 2),
            b"junkjunk".to_vec(),
            opus_stream(8, 0, 3),
        ]
        .concat();
        assert_eq!(measure(&b, "audio/ogg"), None);
        // A whole page that is not version 0, mid-file, is corruption too.
        let mut bad = ogg_page_bytes(false, 7, 0, &[0; 8]);
        bad[4] = 1;
        let b = [opus_stream(7, 312, 2), bad, opus_stream(8, 0, 3)].concat();
        assert_eq!(measure(&b, "audio/ogg"), None);
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(0)),
            ogg_page_bytes(false, 1, i64::MAX, &[0; 8]),
        ]
        .concat();
        assert_eq!(measure(&b, "audio/ogg"), None);
        // A last page cut short is tolerated, and does not count: neither
        // in its header nor in its payload.
        let mut b = opus_stream(7, 312, 2);
        b.extend_from_slice(b"OggS\0");
        close(measure(&b, "audio/ogg"), 2.0);
        let mut b = opus_stream(7, 312, 2);
        let last = ogg_page_bytes(false, 7, 312 + 4 * 48_000, &[0; 200]);
        b.extend_from_slice(&last[..last.len() - 100]);
        close(measure(&b, "audio/ogg"), 2.0);
    }

    /// Real encoder output (ffmpeg 9.1, a 1.37 s tone). Each expected value is
    /// the length of the file decoded to PCM by ffmpeg: CBR and VBR MP3 with
    /// an index frame and a LAME tag (delay and padding trimmed), MP3 with no
    /// index frame (walked, untrimmed), and Ogg Opus (pre-skip trimmed).
    /// Two copies of the CBR file joined decode in ffmpeg to 2.847 s; the
    /// router trims the first piece's delay and padding and nothing else,
    /// which is 17 ms (ffmpeg keeps the end padding) under that.
    #[test]
    fn real_encoder_output_measures_to_its_decoded_length() {
        let fixture = |name: &str| {
            let path = format!("{}/tests/fixtures/audio/{name}", env!("CARGO_MANIFEST_DIR"));
            std::fs::read(path).expect("fixture")
        };
        let near = |name: &str, mime: &str, expected: f64| {
            let got = measure(&fixture(name), mime).expect(name);
            assert!(
                (got - expected).abs() < 1e-4,
                "{name}: expected {expected}, got {got}"
            );
        };
        near("cbr.mp3", "audio/mpeg", 1.394_014);
        near("vbr.mp3", "audio/mpeg", 1.392_042);
        near("noxing.mp3", "audio/mpeg", 1.44);
        near("tone.opus", "audio/ogg", 1.37);
        let joined = [fixture("cbr.mp3"), fixture("cbr.mp3")].concat();
        let got = measure(&joined, "audio/mpeg").expect("joined");
        assert!((got - 2.847_347).abs() < 0.02, "joined: {got}");
    }

    #[test]
    fn unknown_or_empty_audio_has_no_duration() {
        assert_eq!(measure(b"", "audio/mpeg"), None);
        assert_eq!(measure(b"fLaC\0\0\0\x22", "audio/flac"), None);
        assert_eq!(measure(b"RIFF\0\0\0\0WAVE", "audio/wav"), None);
    }
}
