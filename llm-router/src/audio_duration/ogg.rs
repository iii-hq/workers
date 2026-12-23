//! Playback duration of chained Ogg Opus streams.

use super::{i64_le, u16_le, u32_le};

/// One Ogg page header: where its payload starts, how long it is, its
/// stream serial and granule position, and whether it begins a stream.
struct OggPage {
    payload: usize,
    payload_len: usize,
    serial: u32,
    granule: i64,
    continued: bool,
    first_of_stream: bool,
    last_of_stream: bool,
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
        continued: b[at + 5] & 0x01 != 0,
        first_of_stream: b[at + 5] & 0x02 != 0,
        last_of_stream: b[at + 5] & 0x04 != 0,
    })
}

/// One logical stream of a (possibly chained) Ogg file.
struct OggStream {
    serial: u32,
    pre_skip: i64,
    last_granule: Option<i64>,
    origin: i64,
    opus_start: Option<OpusStart>,
}

/// Opus starts with a mandatory comment packet ending on its own page.
/// Until the first audio packet ends, keep its duration across page breaks.
#[derive(Default)]
struct OpusStart {
    tags_done: bool,
    pending_samples: Option<i64>,
}

/// RFC 6716 §§3.1–3.2. The TOC selects the duration of one frame and
/// the frame count coding. An Opus packet spans at most 120 ms.
fn opus_samples(packet: &[u8]) -> Option<i64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let samples = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
        12..=15 => [480, 960][usize::from(config % 2)],
        _ => [120, 240, 480, 960][usize::from(config % 4)],
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => i64::from(*packet.get(1)? & 0x3f),
    };
    let total = count * samples;
    (1..=5760).contains(&total).then_some(total)
}

impl OggStream {
    fn seconds(&self) -> Option<f64> {
        let samples = self.last_granule? - self.origin - self.pre_skip;
        Some(samples.max(0) as f64 / 48_000.0)
    }

    /// RFC 7845 §4.5. An excerpt can retain the original file's granules.
    /// Recover the offset when the first playable packet ends.
    fn observe(&mut self, b: &[u8], at: usize, page: &OggPage) -> Option<()> {
        if let Some(start) = &mut self.opus_start {
            if !start.tags_done {
                match page.granule {
                    -1 => return Some(()),
                    0 => start.tags_done = true,
                    _ => return None,
                }
                return Some(());
            }
            // An excerpt can start mid-packet. Skip its tail unless we
            // already read the TOC on a preceding page (RFC 7845 §3).
            let orphan = page.continued && start.pending_samples.is_none();
            let mut skip_tail = orphan;
            let mut decoded = 0;
            let mut pos = page.payload;
            for &len in &b[at + 27..page.payload] {
                let end = pos + usize::from(len);
                if skip_tail {
                    skip_tail = len == 255;
                    pos = end;
                    continue;
                }
                if start.pending_samples.is_none() {
                    start.pending_samples = Some(opus_samples(&b[pos..end])?);
                }
                if len < 255 {
                    decoded += start.pending_samples.take()?;
                }
                pos = end;
            }
            if decoded == 0 {
                if orphan && !skip_tail && page.granule >= self.origin && !page.last_of_stream {
                    // The orphan ended here. Keep its boundary for end
                    // trimming, but wait for a playable packet (RFC 7845 §4.4).
                    self.origin = page.granule;
                    return Some(());
                }
                return (page.granule == -1).then_some(());
            }
            // Only an end-of-stream page can trim the decoded samples.
            let available = page.granule.checked_sub(self.origin)?;
            if available < decoded && (!page.last_of_stream || available < self.pre_skip) {
                return None;
            }
            self.origin = (page.granule - decoded).max(self.origin);
            self.opus_start = None;
        }
        if page.granule >= 0 {
            if self.last_granule.is_some_and(|prev| page.granule < prev) {
                return None;
            }
            self.last_granule = Some(page.granule);
        }
        Some(())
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

/// Add consecutive streams only. Interleaved tracks need a playback
/// selection, and codecs such as Vorbis need their own origin calculation.
pub(super) fn duration(b: &[u8]) -> Option<f64> {
    let mut current: Option<OggStream> = None;
    let mut seconds = 0.0;
    let mut at = 0;
    while let Some(page) = ogg_page(b, at) {
        let end = page.payload + page.payload_len;
        if end > b.len() {
            break;
        }
        if page.first_of_stream {
            let head = b.get(page.payload..end)?;
            if current.is_some() || !head.starts_with(b"OpusHead") {
                return None;
            }
            current = Some(OggStream {
                serial: page.serial,
                pre_skip: i64::from(u16_le(head, 10)?),
                last_granule: None,
                origin: 0,
                opus_start: Some(OpusStart::default()),
            });
        } else {
            let stream = current.as_mut()?;
            if page.serial != stream.serial {
                return None;
            }
            stream.observe(b, at, &page)?;
        }
        if page.last_of_stream {
            seconds += current.take()?.seconds()?;
        }
        at = end;
    }
    if at < b.len() && !ogg_cut_short(&b[at..]) {
        return None;
    }
    // If the last page was cut off, use the last complete audio page.
    if let Some(stream) = current {
        seconds += stream.seconds()?;
    }
    (seconds > 0.0 && seconds <= b.len() as f64).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::super::measure;
    use super::super::tests::close;
    use super::*;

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
        let mut last = ogg_page_bytes(false, serial, pre + secs * 48_000, &[0; 40]);
        last[5] = 4;
        [
            ogg_page_bytes(true, serial, 0, &opus_head(pre_skip)),
            ogg_page_bytes(false, serial, 0, b"OpusTags"),
            ogg_page_bytes(false, serial, 960, &[0x08]),
            // A page on which no packet ends does not move the end.
            ogg_page_bytes(false, serial, -1, &[0; 40]),
            last,
        ]
        .concat()
    }

    #[test]
    fn ogg_opus_duration_accounts_for_pre_skip() {
        close(measure(&opus_stream(7, 312, 2), "audio/ogg"), 2.0);
    }

    #[test]
    fn chained_ogg_streams_add_up() {
        let b = [opus_stream(7, 312, 2), opus_stream(8, 120, 3)].concat();
        close(measure(&b, "audio/ogg"), 5.0);
    }

    #[test]
    fn simultaneous_tracks_are_not_chained() {
        let mut first = opus_stream(7, 312, 2);
        let second = opus_stream(8, 120, 3);
        let head_len = 28 + opus_head(312).len();
        first.splice(head_len..head_len, second);
        assert_eq!(duration(&first), None);
    }

    #[test]
    fn unsupported_codecs_have_no_measured_duration() {
        let mut head = b"\x01vorbis".to_vec();
        head.extend_from_slice(&0u32.to_le_bytes());
        head.push(1);
        head.extend_from_slice(&48_000u32.to_le_bytes());
        let b = [
            ogg_page_bytes(true, 1, 0, &head),
            ogg_page_bytes(false, 1, 545_760, &[0; 8]),
        ]
        .concat();
        assert_eq!(measure(&b, "audio/ogg"), None);
        let flac = ogg_page_bytes(true, 1, 0, b"\x7fFLAC");
        assert_eq!(measure(&flac, "audio/ogg"), None);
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

    #[test]
    fn opus_excerpt_with_nonzero_initial_position() {
        let mut b = include_bytes!("../../tests/fixtures/audio/tone.opus").to_vec();
        let mut at = 0;
        while let Some(page) = ogg_page(&b, at) {
            if page.granule > 0 {
                // Shift both audio pages by 10 seconds. The parser reads
                // granules and packet headers only, ignoring page CRCs.
                b[at + 6..at + 14].copy_from_slice(&(page.granule + 480_000).to_le_bytes());
            }
            at = page.payload + page.payload_len;
        }
        close(duration(&b), 1.37);
    }

    #[test]
    fn first_audio_page_can_also_be_the_trimmed_last_page() {
        let mut page = ogg_page_bytes(false, 1, 800, &[0x08]);
        page[5] = 4;
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(312)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            page,
        ]
        .concat();
        close(duration(&b), (800.0 - 312.0) / 48_000.0);
    }

    #[test]
    fn opus_excerpt_skips_a_continued_packet_with_no_known_start() {
        // The orphaned tail spans two segments. Only the following
        // complete 20 ms packet has a TOC we can use.
        let mut page = ogg_page_bytes(false, 1, 48_960, &[]);
        page[5] = 0x05;
        page.truncate(26);
        page.extend_from_slice(&[3, 255, 1, 1]);
        page.extend_from_slice(&[0x18; 256]);
        page.push(0x08);
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(120)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            page,
        ]
        .concat();
        close(duration(&b), 840.0 / 48_000.0);
    }

    #[test]
    fn opus_excerpt_can_start_playing_on_the_page_after_an_orphaned_tail() {
        let mut tail = ogg_page_bytes(false, 1, 48_000, &[0x18]);
        tail[5] = 0x01;
        let mut b = [
            ogg_page_bytes(true, 1, 0, &opus_head(120)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            tail,
        ]
        .concat();
        assert_eq!(duration(&b), None);
        let start = b.len();
        let mut last = ogg_page_bytes(false, 1, 48_960, &[0x08]);
        last[5] = 0x04;
        b.extend(last);
        close(duration(&b), 840.0 / 48_000.0);

        // The final page can trim the packet, but cannot go backwards.
        b[start + 6..start + 14].copy_from_slice(&48_800i64.to_le_bytes());
        close(duration(&b), 680.0 / 48_000.0);
        b[start + 6..start + 14].copy_from_slice(&47_999i64.to_le_bytes());
        assert_eq!(duration(&b), None);
    }

    #[test]
    fn an_orphaned_tail_cannot_move_the_opus_start_backwards() {
        let mut tail = ogg_page_bytes(false, 1, 48_000, &[0x18]);
        tail[5] = 0x01;
        let mut earlier = ogg_page_bytes(false, 1, 47_000, &[0x18]);
        earlier[5] = 0x01;
        let mut last = ogg_page_bytes(false, 1, 47_960, &[0x08]);
        last[5] = 0x04;
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(0)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            tail,
            earlier,
            last,
        ]
        .concat();
        assert_eq!(duration(&b), None);
    }

    #[test]
    fn continued_tail_alone_cannot_establish_an_opus_origin() {
        let mut page = ogg_page_bytes(false, 1, 48_960, &[0x08]);
        page[5] = 0x05;
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(0)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            page,
        ]
        .concat();
        assert_eq!(duration(&b), None);
    }

    #[test]
    fn first_audio_packet_can_cross_a_page_boundary() {
        let mut first = ogg_page_bytes(false, 1, -1, &[0x08]);
        first[27] = 255;
        first.resize(28 + 255, 0);
        let mut last = ogg_page_bytes(false, 1, 48_960, &[0]);
        last[5] = 5;
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(120)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            first,
            last,
        ]
        .concat();
        close(duration(&b), 840.0 / 48_000.0);
    }

    #[test]
    fn a_backward_granule_after_a_large_offset_is_invalid() {
        let b = [
            ogg_page_bytes(true, 1, 0, &opus_head(312)),
            ogg_page_bytes(false, 1, 0, b"OpusTags"),
            ogg_page_bytes(false, 1, i64::MAX, &[0x80]),
            ogg_page_bytes(false, 1, 0, &[0x80]),
        ]
        .concat();
        assert_eq!(duration(&b), None);
    }

    #[test]
    fn opus_packet_duration_uses_the_toc_and_frame_count() {
        assert_eq!(opus_samples(&[0x18]), Some(2880));
        assert_eq!(opus_samples(&[0x61]), Some(960));
        assert_eq!(opus_samples(&[0x82]), Some(240));
        assert_eq!(opus_samples(&[0x9b, 6]), Some(5760));
        assert_eq!(opus_samples(&[0x9b, 7]), None);
        assert_eq!(opus_samples(&[0x9b]), None);
    }
}
