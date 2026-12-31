use super::*;

const WAV: &[u8] = include_bytes!("../../tests/fixtures/why-five-tries.wav");

macro_rules! sound {
    ($name:literal) => {
        include_bytes!(concat!("../../tests/fixtures/sounds/", $name)) as &[u8]
    };
}

/// The spoken sentence of [`WAV`] in every form, with its rate and channels.
const SOUNDS: [(&str, &[u8], u32, u16); 7] = [
    ("aac.m4a", sound!("aac.m4a"), 44_100, 2),
    ("lossless.m4a", sound!("lossless.m4a"), 24_000, 1),
    ("speech.mp3", sound!("speech.mp3"), 44_100, 1),
    ("speech.flac", sound!("speech.flac"), 16_000, 1),
    ("opus.ogg", sound!("opus.ogg"), 48_000, 1),
    ("opus.webm", sound!("opus.webm"), 48_000, 1),
    ("opus.mp4", sound!("opus.mp4"), 48_000, 1),
];

fn sound(name: &str) -> Vec<u8> {
    let found = SOUNDS.iter().find(|sound| sound.0 == name);
    found.expect("a sound of the list").1.to_vec()
}

/// How alike two recordings are, from 0 to 1, wherever the second one starts:
/// an encoder puts some silence in front.
fn likeness(said: &[f32], heard: &[f32]) -> f32 {
    const SHIFT: usize = 1_600;
    let part = &said[SHIFT..][..12_000];
    let power = |samples: &[f32]| samples.iter().map(|s| s * s).sum::<f32>().sqrt();
    (0..2 * SHIFT)
        .filter_map(|at| heard.get(at..at + part.len()))
        .map(|there| {
            let both: f32 = part.iter().zip(there).map(|(a, b)| a * b).sum();
            both / (power(part) * power(there))
        })
        .fold(0.0, f32::max)
}

#[test]
fn every_form_of_a_recording_sounds_like_its_wav() {
    let said = decode(WAV.to_vec()).expect("the WAV decodes");
    for (name, bytes, rate, channels) in SOUNDS {
        let heard = decode(bytes.to_vec()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            (heard.source_sample_rate, heard.source_channels),
            (rate, channels),
            "{name}"
        );
        let longer = heard.duration_secs - said.duration_secs;
        assert!(longer.abs() < 0.12, "{name} is {longer} s longer");
        let alike = likeness(&said.samples, &heard.samples);
        assert!(alike > 0.9, "{name} is alike by {alike}");
    }
}

#[test]
fn a_recording_that_stops_in_the_middle_is_read_up_to_there() {
    for name in ["speech.mp3", "speech.flac", "opus.ogg", "opus.webm"] {
        let mut bytes = sound(name);
        bytes.truncate(bytes.len() / 2);
        let heard = decode(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let secs = heard.duration_secs;
        assert!((0.5..2.0).contains(&secs), "{name} has {secs} s");
    }
}

#[test]
fn what_is_no_recording_says_what_can_be_read() {
    let mut cut = sound("aac.m4a");
    // An M4A lists its sound at its end: without that nobody finds it.
    cut.truncate(cut.len() / 2);
    // A WAV with packed sound (ADPCM).
    let mut packed = WAV.to_vec();
    packed[20] = 2;
    for bytes in [
        b"words, not sound".to_vec(),
        vec![0; 4_096],
        cut,
        packed,
        vec![],
    ] {
        let refused = decode(bytes).unwrap_err();
        assert!(
            refused.contains(r#""code":"unreadable_sound""#) && refused.contains("M4A, MP3, FLAC"),
            "{refused}"
        );
    }
}

#[test]
fn a_recording_over_the_limit_is_refused() {
    for name in ["speech.mp3", "opus.ogg"] {
        let refused = decode_compressed(sound(name), 1).unwrap_err();
        assert!(refused.contains("longer than"), "{name}: {refused}");
    }
}

#[test]
fn only_a_large_compressed_recording_waits_for_its_turn() {
    let mut bytes = vec![0; 3 * 1024 * 1024];
    assert!(is_large(&bytes));
    bytes[..4].copy_from_slice(b"RIFF");
    assert!(!is_large(&bytes));
    assert!(!is_large(&sound("aac.m4a")));
}

/// The boxes of an MP4 with one of them, found by its path, holding `content`.
fn with_box(boxes: &[u8], path: &[&[u8; 4]], content: &[u8]) -> Vec<u8> {
    let (mut out, mut rest) = (Vec::new(), boxes);
    while let Some((size, _)) = rest.split_first_chunk::<4>() {
        let (one, after) = rest.split_at(u32::from_be_bytes(*size) as usize);
        let (name, inner) = one[4..].split_at(4);
        let inner = match path {
            [last] if name == *last => content.to_vec(),
            [first, deeper @ ..] if name == *first => with_box(inner, deeper, content),
            _ => inner.to_vec(),
        };
        out.extend((inner.len() as u32 + 8).to_be_bytes());
        out.extend(name);
        out.extend(inner);
        rest = after;
    }
    out
}

/// The index of an MP4 can name the same bytes again and again: a small file
/// that never ends.
#[test]
fn a_file_that_lists_more_than_it_holds_is_refused() {
    const TIMES: u32 = 20_000;
    let table = |fields: &[u32]| -> Vec<u8> {
        let fields = [0].iter().chain(fields);
        fields.flat_map(|field| field.to_be_bytes()).collect()
    };
    // The sound comes before the index, so it stays where it is.
    let start = 44;
    let places: Vec<u32> = [TIMES]
        .into_iter()
        .chain((0..TIMES).map(|_| start))
        .collect();
    let mut bytes = sound("opus.mp4");
    for (name, content) in [
        (b"stts", table(&[1, TIMES, 960])),
        (b"stsc", table(&[1, 1, 1, 1])),
        (b"stsz", table(&[1_000, TIMES])),
        (b"stco", table(&places)),
    ] {
        let path = [b"moov", b"trak", b"mdia", b"minf", b"stbl", name];
        bytes = with_box(&bytes, &path, &content);
    }
    let refused = decode(bytes).unwrap_err();
    assert!(refused.contains("more sound than it holds"), "{refused}");
}

/// Any byte of a file may be wrong. Whatever comes of it, it comes back.
#[test]
fn broken_bytes_never_take_the_worker_down() {
    let mut random = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    let rounds = std::env::var("VOICE_TEST_BROKEN_FILES").map_or(20, |n| n.parse().unwrap());
    for _ in 0..rounds {
        for (_, bytes, ..) in SOUNDS {
            let mut bytes = bytes.to_vec();
            // The lengths and tables are at the start or the end.
            let (head, tail) = (next(2) == 0, bytes.len().min(1_024));
            for _ in 0..=next(8) {
                let at = if head { next(tail) } else { next(bytes.len()) };
                bytes[at] = next(256) as u8;
            }
            let _ = decode(bytes);
        }
    }
}
