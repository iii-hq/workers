//! Playback length of the audio `router::speak` returns, read from container
//! headers so a provider that reports no `duration_secs` still yields one.
//! No decoding: WAV from its `fmt `/`data` chunks, raw PCM from the `rate`
//! (and `channels`) parameters of its MIME type, Ogg Opus from each
//! chained stream's granule positions, MP3 by walking the frame headers
//! (index frames skipped, the LAME delay and padding of an index frame at
//! the very start trimmed).
//! Anything else, or anything malformed, is `None`: the caller then reports
//! no duration rather than a wrong one.

mod ogg;

/// Seconds of audio in `audio`, or `None` when the container is unknown or
/// its headers do not add up. `mime` breaks ties and carries the sample rate
/// for headerless PCM (`audio/pcm;rate=24000`, `audio/L16;rate=16000`).
pub fn measure(audio: &[u8], mime: &str) -> Option<f64> {
    let secs = if audio.starts_with(b"RIFF") {
        wav(audio)
    } else if audio.starts_with(b"OggS") {
        ogg::duration(audio)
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

/// Only fixed-width samples make block alignment a per-sample size.
/// Compressed WAV can store a whole codec frame in a block.
fn wav_byte_rate(fmt: &[u8]) -> Option<u32> {
    const SUBTYPE_SUFFIX: &[u8] = &[0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113];
    let tag = match u16_le(fmt, 0)? {
        // WAVE_FORMAT_EXTENSIBLE stores the format in a subtype GUID.
        0xfffe if u16_le(fmt, 16)? >= 22 && fmt.get(28..40)? == SUBTYPE_SUFFIX => u32_le(fmt, 24)?,
        tag => u32::from(tag),
    };
    if !matches!(tag, 1 | 3) {
        return None;
    }
    let channels = u16_le(fmt, 2)?;
    let block = u16_le(fmt, 12)?;
    let bits = u16_le(fmt, 14)?;
    if block == 0 || channels.checked_mul(bits.div_ceil(8))? != block {
        return None;
    }
    let rate = u32_le(fmt, 4)?.checked_mul(u32::from(block))?;
    (rate > 0).then_some(rate)
}

fn wav(b: &[u8]) -> Option<f64> {
    if b.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut chunks = &b[12..];
    let mut byte_rate = None;
    while let Some((header, body)) = chunks.split_at_checked(8) {
        let id = &header[..4];
        let size = u32_le(header, 4)? as usize;
        if id == b"fmt " {
            byte_rate = Some(wav_byte_rate(body.get(..size)?)?);
        } else if id == b"data" {
            // A zero data size is empty unless the RIFF length is also
            // unknown. A finalized file can have metadata after the audio.
            let len = if size == 0 && matches!(u32_le(b, 4)?, 0 | u32::MAX) {
                body.len()
            } else {
                size.min(body.len())
            };
            return Some(len as f64 / f64::from(byte_rate?));
        }
        chunks = body.get(size.checked_add(size & 1)?..)?;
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

#[derive(Default)]
struct Mp3Index {
    frames: Option<u32>,
    delay: u32,
    padding: u32,
}

impl Mp3Index {
    fn trim(&self, frames: u64) -> u64 {
        // A cut stream still loses the decoder delay at the front. Normally
        // those 529 samples are compensated by trimming less at the end.
        let padding = if self.frames.is_some_and(|n| frames < u64::from(n)) {
            self.padding.min(529)
        } else {
            self.padding
        };
        u64::from(self.delay + padding)
    }
}

/// Xing, Info and VBRI are index frames, not audio. Read only within
/// this frame so a short index cannot borrow a tag from the next one.
fn mp3_index(b: &[u8], frame: &Mp3Frame) -> Option<Mp3Index> {
    let tag_at = |off: usize| b.get(off..off + 4);
    if let Some(off) = frame.xing_at
        && tag_at(off).is_some_and(|t| t == b"Xing" || t == b"Info")
    {
        let flags = u32_be(b, off + 4).unwrap_or(0);
        let frames = if flags & 1 != 0 {
            u32_be(b, off + 8).filter(|n| *n > 0)
        } else {
            None
        };
        // Frame count, byte count, table of contents, quality: skipped to
        // reach the encoder tag that follows them.
        let lame_at = off
            + 8
            + [(1, 4), (2, 4), (4, 100), (8, 4)]
                .iter()
                .filter(|(bit, _)| flags & bit != 0)
                .map(|(_, len)| len)
                .sum::<usize>();
        let (delay, padding) = lame_gapless(b, lame_at).unwrap_or_default();
        return Some(Mp3Index {
            frames,
            delay,
            padding,
        });
    }
    tag_at(36)
        .is_some_and(|t| t == b"VBRI")
        .then(Mp3Index::default)
}

/// Delay plus padding from the LAME tag at `at` (also written by ffmpeg),
/// whose 9-byte encoder name starts with an alphanumeric vendor id.
fn lame_gapless(b: &[u8], at: usize) -> Option<(u32, u32)> {
    let vendor = b.get(at..at + 4)?;
    if !vendor.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let d = b.get(at + 21..at + 24)?;
    let delay = (u32::from(d[0]) << 4) | (u32::from(d[1]) >> 4);
    let padding = (u32::from(d[1] & 0x0F) << 8) | u32::from(d[2]);
    Some((delay, padding))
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
    let (mut samples, mut covered, mut frames) = (0u64, 0usize, 0u64);
    let mut index = Mp3Index::default();
    while at < b.len() {
        let whole = |f: &Mp3Frame| f.sample_rate == first.sample_rate && at + f.len <= b.len();
        match mp3_frame(b, at).filter(whole) {
            Some(frame) => {
                match mp3_index(&b[at..at + frame.len], &frame) {
                    // The stream's start only: a later piece's index frame
                    // is the middle of the stream to a decoder.
                    Some(tag) if at == start => index = tag,
                    Some(_) => {}
                    None => {
                        samples += u64::from(frame.samples);
                        frames += 1;
                    }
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
    let samples = samples.saturating_sub(index.trim(frames));
    Some(samples as f64 / f64::from(first.sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn close(actual: Option<f64>, expected: f64) {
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
    fn wav_rejects_a_chunk_that_would_wrap_the_next_header_on_32_bit() {
        let b = b"RIFF\x0c\0\0\0WAVEJUNK\xe6\xff\xff\xff";
        assert_eq!(measure(b, "audio/wav"), None);
    }

    #[test]
    fn empty_wav_data_excludes_trailing_metadata() {
        let mut b = wav_bytes(0, 16_000, 1);
        b.extend_from_slice(b"LIST\x0c\0\0\0INFOINAM\0\0\0\0");
        let riff_len = (b.len() - 8) as u32;
        b[4..8].copy_from_slice(&riff_len.to_le_bytes());
        close(measure(&b, "audio/wav"), 0.0);
    }

    #[test]
    fn streamed_wav_with_unknown_riff_and_data_lengths_uses_present_audio() {
        let mut b = wav_bytes(16_000, 16_000, 1);
        b[40..44].fill(0);
        for placeholder in [0, 0xff] {
            b[4..8].fill(placeholder);
            close(measure(&b, "audio/wav"), 0.5);
        }
    }

    #[test]
    fn wav_duration_comes_from_the_data_chunk_and_byte_rate() {
        close(measure(&wav_bytes(32_000, 16_000, 1), "audio/wav"), 1.0);
        close(measure(&wav_bytes(48_000, 24_000, 2), "audio/wav"), 0.5);
    }

    #[test]
    fn wav_accepts_fixed_width_samples_but_never_guesses_a_compressed_rate() {
        let mut b = wav_bytes(5760, 24_000, 1);
        b[28..32].fill(0);
        close(measure(&b, "audio/wav"), 0.12);
        b[20..22].copy_from_slice(&3u16.to_le_bytes());
        b[32..34].copy_from_slice(&4u16.to_le_bytes());
        b[34..36].copy_from_slice(&32u16.to_le_bytes());
        close(measure(&b, "audio/wav"), 0.06);
        // An MP3-in-WAV header can give a block size of 576.
        b[20..22].copy_from_slice(&0x55u16.to_le_bytes());
        b[32..34].copy_from_slice(&576u16.to_le_bytes());
        b[34..36].fill(0);
        for rate in [0u32, 4000] {
            b[28..32].copy_from_slice(&rate.to_le_bytes());
            assert_eq!(measure(&b, "audio/wav"), None);
        }
    }

    #[test]
    fn extensible_wav_requires_a_known_subtype_guid() {
        let mut fmt = wav_bytes(0, 24_000, 2)[20..36].to_vec();
        fmt[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
        fmt.extend_from_slice(&[22, 0, 16, 0, 3, 0, 0, 0]);
        fmt.extend_from_slice(&[1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
        assert_eq!(wav_byte_rate(&fmt), Some(96_000));
        fmt[39] = 0;
        assert_eq!(wav_byte_rate(&fmt), None);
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
    fn truncated_indexed_mp3_keeps_samples_before_the_missing_tail() {
        // Two complete frames and the index. FFmpeg decodes 576 samples at 24 kHz.
        let bytes = include_bytes!("../tests/fixtures/audio/vbr.mp3");
        close(measure(&bytes[..597], "audio/mpeg"), 576.0 / 24_000.0);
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
