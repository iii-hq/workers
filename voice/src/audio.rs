//! Audio decoding for the bus: base64 PCM chunks from the mic capture, and WAV
//! files (any sample rate, mono or multi-channel); `sound_file` reads every
//! other kind. Everything comes out as 16 kHz mono `f32` samples in `[-1, 1]`,
//! which is what the recognizer eats.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use sherpa_onnx::LinearResampler;

/// The recognizer's native sample rate.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

/// Decode a base64 string of little-endian signed 16-bit PCM into samples.
pub fn decode_pcm16_base64(data: &str, max_bytes: usize) -> Result<Vec<f32>, String> {
    let bytes = BASE64_STANDARD
        .decode(data.trim())
        .map_err(|e| format!("audio chunk is not valid base64: {e}"))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "audio chunk is {} bytes, over the {max_bytes}-byte cap",
            bytes.len()
        ));
    }
    if bytes.len() % 2 != 0 {
        return Err("audio chunk has an odd byte count; expected 16-bit samples".to_string());
    }
    Ok(pcm16_to_f32(&bytes))
}

/// Little-endian signed 16-bit PCM bytes to `f32` samples.
pub fn pcm16_to_f32(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0)
        .collect()
}

fn sample_to_i16(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Samples as raw 16-bit little-endian PCM.
pub fn f32_to_pcm16(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.iter().map(|&s| sample_to_i16(s).to_le_bytes());
    bytes.flatten().collect()
}

/// Decoded audio ready for the recognizer.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    /// 16 kHz mono samples.
    pub samples: Vec<f32>,
    /// Seconds of audio.
    pub duration_secs: f32,
    /// Sample rate of the source before resampling.
    pub source_sample_rate: u32,
    /// Channel count of the source before downmixing.
    pub source_channels: u16,
}

/// Decode a WAV file (PCM 8/16/24/32-bit or IEEE float) to 16 kHz mono.
pub fn decode_wav(bytes: &[u8]) -> Result<DecodedAudio, String> {
    let mut reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|e| format!("not a readable WAV file: {e}"))?;
    let spec = reader.spec();
    if spec.channels == 0 {
        return Err("WAV file declares zero channels".to_string());
    }
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => {
            let samples: Vec<f32> = reader
                .samples::<f32>()
                .collect::<Result<_, _>>()
                .map_err(|e| format!("WAV float samples: {e}"))?;
            if samples.iter().any(|sample| !sample.is_finite()) {
                return Err("WAV float samples must be finite".to_string());
            }
            samples
        }
        hound::SampleFormat::Int => {
            let scale = (1u64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / scale))
                .collect::<Result<_, _>>()
                .map_err(|e| format!("WAV integer samples: {e}"))?
        }
    };
    let mono = downmix(&interleaved, spec.channels as usize);
    let samples = resample(&mono, spec.sample_rate, TARGET_SAMPLE_RATE)?;
    Ok(DecodedAudio {
        duration_secs: samples.len() as f32 / TARGET_SAMPLE_RATE as f32,
        samples,
        source_sample_rate: spec.sample_rate,
        source_channels: spec.channels,
    })
}

/// Average interleaved channels into one.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

/// Linear resampling to the recognizer's rate. A no-op when the rates match.
pub fn resample(samples: &[f32], from_hz: u32, to_hz: u32) -> Result<Vec<f32>, String> {
    if from_hz == to_hz {
        return Ok(samples.to_vec());
    }
    Ok(resampler(from_hz, to_hz)?.resample(samples, true))
}

/// What changes the rate of samples that come in pieces.
pub fn resampler(from_hz: u32, to_hz: u32) -> Result<LinearResampler, String> {
    if from_hz == 0 {
        return Err("audio declares a zero sample rate".to_string());
    }
    LinearResampler::create(from_hz as i32, to_hz as i32)
        .ok_or_else(|| format!("cannot resample {from_hz} Hz to {to_hz} Hz"))
}

/// Encode 16 kHz mono samples as a WAV file (16-bit PCM), for handing audio
/// to an HTTP transcription endpoint.
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer =
            hound::WavWriter::new(&mut cursor, spec).map_err(|e| format!("WAV writer: {e}"))?;
        for &sample in samples {
            writer
                .write_sample(sample_to_i16(sample))
                .map_err(|e| format!("WAV write: {e}"))?;
        }
        writer
            .finalize()
            .map_err(|e| format!("WAV finalize: {e}"))?;
    }
    Ok(cursor.into_inner())
}

/// Seconds of encoded speech: a WAV by its header, an MP3 by its frames.
/// `None` for any other format.
pub fn encoded_secs(bytes: &[u8]) -> Option<f64> {
    if bytes.starts_with(b"RIFF") {
        let wav = hound::WavReader::new(Cursor::new(bytes)).ok()?;
        let spec = wav.spec();
        let frame = u64::from(spec.channels) * u64::from(spec.bits_per_sample.div_ceil(8));
        if frame == 0 || spec.sample_rate == 0 {
            return None;
        }
        // A streamed WAV declares a length it never had.
        let held = bytes.len() as u64 / frame;
        let frames = u64::from(wav.duration()).min(held);
        return Some(frames as f64 / f64::from(spec.sample_rate));
    }
    mp3_secs(bytes)
}

/// One MPEG audio layer III frame header: its length in bytes and seconds.
fn mp3_frame(header: &[u8]) -> Option<(usize, f64)> {
    const BITRATES_V1: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const BITRATES_V2: [u32; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];
    let [sync, kind, rates, ..] = *header else {
        return None;
    };
    if sync != 0xFF || kind & 0xE0 != 0xE0 || (kind >> 1) & 3 != 1 {
        return None;
    }
    let (v1, divisor) = match (kind >> 3) & 3 {
        3 => (true, 1),
        2 => (false, 2),
        0 => (false, 4),
        _ => return None,
    };
    let table = if v1 { BITRATES_V1 } else { BITRATES_V2 };
    let bitrate = table[usize::from(rates >> 4)] * 1_000;
    let rate = [44_100, 48_000, 32_000]
        .get(usize::from((rates >> 2) & 3))
        .map(|rate: &u32| rate / divisor)?;
    if bitrate == 0 {
        return None;
    }
    let samples: u32 = if v1 { 1_152 } else { 576 };
    let padding = u32::from((rates >> 1) & 1);
    let length = samples / 8 * bitrate / rate + padding;
    Some((length as usize, f64::from(samples) / f64::from(rate)))
}

fn mp3_secs(bytes: &[u8]) -> Option<f64> {
    let mut at = 0;
    if let [b'I', b'D', b'3', _, _, _, size @ ..] = bytes
        && size.len() >= 4
    {
        // An ID3v2 tag's size spends seven bits of each byte.
        at = size[..4]
            .iter()
            .fold(0usize, |n, b| n << 7 | usize::from(b & 0x7F))
            + 10;
    }
    let first = at;
    let mut secs = 0.0;
    while let Some((length, frame_secs)) = bytes.get(at..).and_then(mp3_frame) {
        let frame = &bytes[at..bytes.len().min(at + length)];
        // The first frame may only describe the others.
        let describes = at == first
            && frame
                .windows(4)
                .take(48)
                .any(|w| w == b"Xing" || w == b"Info");
        if !describes {
            secs += frame_secs;
        }
        at += length;
    }
    (secs > 0.0).then_some(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_round_trips_through_base64() {
        let bytes: Vec<u8> = [0i16, 16384, -16384, 32767, -32768]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let encoded = BASE64_STANDARD.encode(&bytes);
        let samples = decode_pcm16_base64(&encoded, 1024).expect("decodes");
        assert_eq!(samples.len(), 5);
        assert!((samples[1] - 0.5).abs() < 1e-4);
        assert!((samples[2] + 0.5).abs() < 1e-4);
        assert!(samples[4] <= -0.999);
    }

    #[test]
    fn oversized_and_odd_chunks_are_rejected() {
        let encoded = BASE64_STANDARD.encode([0u8; 10]);
        assert!(
            decode_pcm16_base64(&encoded, 4)
                .unwrap_err()
                .contains("cap")
        );
        let odd = BASE64_STANDARD.encode([0u8; 3]);
        assert!(decode_pcm16_base64(&odd, 64).unwrap_err().contains("odd"));
    }

    #[test]
    fn wav_decodes_downmixes_and_resamples() {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
            for i in 0..48_000 {
                let v = ((i as f32 / 48.0).sin() * 10_000.0) as i16;
                writer.write_sample(v).unwrap();
                writer.write_sample(v).unwrap();
            }
            writer.finalize().unwrap();
        }
        let decoded = decode_wav(&cursor.into_inner()).expect("decodes");
        assert_eq!(decoded.source_sample_rate, 48_000);
        assert_eq!(decoded.source_channels, 2);
        assert!(
            (decoded.duration_secs - 1.0).abs() < 0.05,
            "{}",
            decoded.duration_secs
        );
        assert!(decoded.samples.iter().all(|s| s.abs() <= 1.0));
    }

    #[test]
    fn encode_wav_is_readable_again() {
        let samples: Vec<f32> = (0..1600).map(|i| (i as f32 / 10.0).sin() * 0.5).collect();
        let bytes = encode_wav(&samples, TARGET_SAMPLE_RATE).expect("encodes");
        let decoded = decode_wav(&bytes).expect("decodes");
        assert_eq!(decoded.samples.len(), 1600);
        assert!((decoded.samples[10] - samples[10]).abs() < 1e-3);
    }

    #[test]
    fn float_wav_rejects_non_finite_samples() {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: TARGET_SAMPLE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut cursor = Cursor::new(Vec::new());
            let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
            writer.write_sample(value).unwrap();
            writer.finalize().unwrap();
            assert_eq!(
                decode_wav(&cursor.into_inner()).unwrap_err(),
                "WAV float samples must be finite"
            );
        }
    }

    #[test]
    fn garbage_is_not_a_wav() {
        assert!(decode_wav(b"definitely not audio").is_err());
    }

    #[test]
    fn encoded_speech_tells_its_length() {
        let wav = encode_wav(&vec![0.1; 24_000], 16_000).unwrap();
        assert_eq!(encoded_secs(&wav), Some(1.5));
        // A streamed header claims more than the file holds.
        let mut streamed = wav.clone();
        streamed[40..44].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
        let secs = encoded_secs(&streamed).unwrap();
        assert!((1.5..1.51).contains(&secs), "{secs}");

        // MPEG-2 layer III at 64 kbit/s and 24 kHz: 192 bytes, 24 ms.
        let mut frame = vec![0u8; 192];
        frame[..4].copy_from_slice(&[0xFF, 0xF3, 0x84, 0xC4]);
        let mut info = frame.clone();
        info[13..17].copy_from_slice(b"Info");
        let mut mp3 = b"ID3\x04\x00\x00\x00\x00\x00\x05tag..".to_vec();
        mp3.extend(info);
        for _ in 0..50 {
            mp3.extend(&frame);
        }
        let secs = encoded_secs(&mp3).unwrap();
        assert!((secs - 1.2).abs() < 1e-9, "{secs}");

        assert_eq!(encoded_secs(b"OggS...."), None);
        assert_eq!(encoded_secs(b""), None);
    }
}
