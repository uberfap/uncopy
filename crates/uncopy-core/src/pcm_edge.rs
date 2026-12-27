//! Bounded ordinal PCM comparison near a caller-supplied acoustic boundary.
//! This is not a timeline alignment, an audio matcher, or removal advice.
use crate::{
    media_process,
    tracks::{self, Kind, Stream},
};
use std::{io, path::Path, process::Command};

/// Exclusive upper bound on the decoded ordinal horizon.
pub const MAX_DECODE_SECONDS: u32 = 30;
const OFFSET_SAMPLE_TOLERANCE: f64 = 0.000_001;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmEdgeOutcome {
    Difference { first_different_sample: u64 },
    NoDifference { end_sample_exclusive: u64 },
    Inconclusive(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PcmEdgeProbe {
    pub sample_rate: Option<u32>,
    pub left_stream: Option<u32>,
    pub right_stream: Option<u32>,
    pub start_sample: Option<u64>,
    pub outcome: PcmEdgeOutcome,
}

/// A paired native PCM comparison with explicitly supplied decoded-ordinal
/// alignment. Outcome sample ordinals belong to the requested left side.
/// The right-side ordinal is obtained by adding the same relative index
/// to the right window start. No relationship to container PTS is implied.
#[derive(Clone, Debug, PartialEq)]
pub struct PcmPairEdgeProbe {
    pub sample_rate: Option<u32>,
    pub left_stream: Option<u32>,
    pub right_stream: Option<u32>,
    pub left_start_sample: Option<u64>,
    pub right_start_sample: Option<u64>,
    pub outcome: PcmEdgeOutcome,
}

fn valid_time(seconds: f64) -> bool {
    seconds.is_finite() && (0.25..=f64::from(MAX_DECODE_SECONDS) - 0.25).contains(&seconds)
}

fn paired_windows(left_seconds: f64, right_seconds: f64, rate: u32) -> Option<[(u64, u64); 2]> {
    if !valid_time(left_seconds) || !valid_time(right_seconds) {
        return None;
    }
    let left = left_seconds * f64::from(rate);
    let right = right_seconds * f64::from(rate);
    let offset = right - left;
    // Do not infer a native sample correspondence by rounding a
    // fractional-sample offset from the approximate acoustic matcher.
    if (offset - offset.round()).abs() > OFFSET_SAMPLE_TOLERANCE {
        return None;
    }
    // Canonicalize rounding by choosing the earlier center first. Even
    // values close to a half-sample tie produce the same windows when
    // the caller reverses the files.
    let low = left.min(right).round() as u64;
    let high = low.checked_add(offset.round().abs() as u64)?;
    let (left_center, right_center) = if offset < 0.0 {
        (high, low)
    } else {
        (low, high)
    };
    let half = u64::from(rate / 4);
    let max = u64::from(rate) * u64::from(MAX_DECODE_SECONDS);
    let window = |center: u64| {
        let start = center.checked_sub(half)?;
        let end = center.checked_add(half)?;
        (end <= max).then_some((start, end))
    };
    Some([window(left_center)?, window(right_center)?])
}

fn single_pcm(streams: &[Stream]) -> Option<(&Stream, u32)> {
    let mut audio = streams.iter().filter(|s| s.kind == Kind::Audio);
    let stream = audio.next()?;
    let rate = stream.sample_rate?;
    if audio.next().is_some()
        || stream.codec.as_deref() != Some("pcm_s16le")
        || stream.channels != Some(1)
        || !(8_000..=192_000).contains(&rate)
    {
        return None;
    }
    Some((stream, rate))
}

fn decode(path: &Path, stream: u32, start: u64, end: u64) -> io::Result<Vec<u8>> {
    let selector = format!("0:{stream}");
    let filter = format!("atrim=start_sample={start}:end_sample={end}");
    let expected = 2 * (end - start) as usize;
    let mut ffmpeg = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        ffmpeg.creation_flags(0x08000000);
    }
    let output = media_process::capture(
        ffmpeg
            .args([
                "-nostdin",
                "-v",
                "error",
                "-xerror",
                "-protocol_whitelist",
                "file",
                "-t",
                "31",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                &selector,
                "-vn",
                "-sn",
                "-dn",
                "-af",
                &filter,
                "-c:a",
                "pcm_s16le",
                "-f",
                "s16le",
                "pipe:1",
            ]),
        expected,
    )?;
    if !output.status.success() || !output.stderr.is_empty() || output.stdout.len() != expected {
        return Err(io::Error::other(
            "bounded PCM window did not decode completely",
        ));
    }
    Ok(output.stdout)
}

fn compare(start: u64, rate: u32, a: &[u8], b: &[u8]) -> PcmEdgeOutcome {
    let prefix = (rate / 32) as usize;
    if a.len() != b.len() || a.len() % 2 == 1 || a.len() / 2 <= prefix {
        return PcmEdgeOutcome::Inconclusive("incomplete_sample_window");
    }
    let anchor = &a[..2 * prefix];
    if anchor != &b[..2 * prefix] {
        return PcmEdgeOutcome::Inconclusive("equal_anchor_missing");
    }
    let mut min = i16::MAX;
    let mut max = i16::MIN;
    for s in anchor.as_chunks::<2>().0 {
        let v = i16::from_le_bytes(*s);
        min = min.min(v);
        max = max.max(v);
    }
    if i32::from(max) - i32::from(min) < 16 {
        return PcmEdgeOutcome::Inconclusive("anchor_silent_or_uninformative");
    }
    match a
        .as_chunks::<2>()
        .0
        .iter()
        .zip(b.as_chunks::<2>().0)
        .position(|(a, b)| a != b)
    {
        Some(i) => PcmEdgeOutcome::Difference {
            first_different_sample: start + i as u64,
        },
        None => PcmEdgeOutcome::NoDifference {
            end_sample_exclusive: start + (a.len() / 2) as u64,
        },
    }
}

/// Compare paired decoded sample ordinals in a half-second window near the
/// supplied boundary. Both files need exactly one mono PCM signed-16-bit
/// little-endian stream at the same sample rate. No seeking, mixing or
/// resampling is used; candidates beyond the first 30 seconds are excluded.
/// This does not establish container timing or infer a nonzero offset.
pub fn probe_aligned_pcm_edge(
    left: &Path,
    right: &Path,
    at_seconds: f64,
) -> io::Result<PcmEdgeProbe> {
    if !valid_time(at_seconds) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PCM probe time must be in [0.25, 29.75] seconds",
        ));
    }
    let paired = probe_paired_pcm_edge(left, right, at_seconds, at_seconds)?;
    Ok(PcmEdgeProbe {
        sample_rate: paired.sample_rate,
        left_stream: paired.left_stream,
        right_stream: paired.right_stream,
        start_sample: paired.left_start_sample,
        outcome: paired.outcome,
    })
}

/// Compare two half-second windows near caller-supplied decoded ordinal
/// boundary estimates. Both native streams must be uncompressed s16le,
/// single-channel and same-rate, with a known integer native-sample
/// offset. Neither seeking, resampling, mixing nor alignment search is
/// performed. A fractional native-sample offset is inconclusive.
pub fn probe_paired_pcm_edge(
    left: &Path,
    right: &Path,
    left_seconds: f64,
    right_seconds: f64,
) -> io::Result<PcmPairEdgeProbe> {
    if !valid_time(left_seconds) || !valid_time(right_seconds) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PCM probe times must be in [0.25, 29.75] seconds",
        ));
    }
    let a = tracks::inspect(left)?;
    let b = tracks::inspect(right)?;
    let mut probe = PcmPairEdgeProbe {
        sample_rate: None,
        left_stream: None,
        right_stream: None,
        left_start_sample: None,
        right_start_sample: None,
        outcome: PcmEdgeOutcome::Inconclusive(
            "requires_one_same_rate_mono_pcm_s16le_stream_per_file",
        ),
    };
    let (Some((a_stream, rate)), Some((b_stream, b_rate))) =
        (single_pcm(a.streams()), single_pcm(b.streams()))
    else {
        return Ok(probe);
    };
    if rate != b_rate {
        return Ok(probe);
    }
    probe.sample_rate = Some(rate);
    probe.left_stream = Some(a_stream.index);
    probe.right_stream = Some(b_stream.index);
    let Some([(a_start, a_end), (b_start, b_end)]) =
        paired_windows(left_seconds, right_seconds, rate)
    else {
        probe.outcome = PcmEdgeOutcome::Inconclusive("offset_not_exact_native_samples");
        return Ok(probe);
    };
    probe.left_start_sample = Some(a_start);
    probe.right_start_sample = Some(b_start);
    let left = decode(a.path(), a_stream.index, a_start, a_end);
    let right = decode(b.path(), b_stream.index, b_start, b_end);
    a.revalidate()?;
    b.revalidate()?;
    probe.outcome = match (left, right) {
        (Ok(a), Ok(b)) => compare(a_start, rate, &a, &b),
        _ => PcmEdgeOutcome::Inconclusive("bounded_pcm_decode_incomplete"),
    };
    Ok(probe)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn signal(n: usize) -> Vec<u8> {
        (0..n).flat_map(|i| (i as i16 * 3).to_le_bytes()).collect()
    }
    #[test]
    fn shifted_windows_require_exact_native_sample_offsets_and_stay_bounded() {
        assert_eq!(
            paired_windows(7.04, 8.064, 48_000),
            Some([(325_920, 349_920), (375_072, 399_072)])
        );
        assert_eq!(
            paired_windows(8.064, 7.04, 48_000),
            Some([(375_072, 399_072), (325_920, 349_920)])
        );
        // A 64 ms acoustic hop is not an integer sample offset at 44.1 kHz.
        assert_eq!(paired_windows(7.04, 7.104, 44_100), None);
        assert!(paired_windows(0.25, 29.75, 48_000).is_some());
        assert_eq!(paired_windows(0.25, 29.751, 48_000), None);
        assert_eq!(paired_windows(f64::NAN, 1.0, 48_000), None);
        let a = 1.5;
        let b = a + 1.0 / 8001.0;
        let forward = paired_windows(a, b, 8001).unwrap();
        let backward = paired_windows(b, a, 8001).unwrap();
        assert_eq!(forward, [backward[1], backward[0]]);
    }
    #[test]
    fn first_difference_is_an_exact_sample_ordinal() {
        let a = signal(2048);
        let mut b = a.clone();
        b[600] ^= 1;
        for (l, r) in [(&a, &b), (&b, &a)] {
            assert_eq!(
                compare(6000, 8000, l, r),
                PcmEdgeOutcome::Difference {
                    first_different_sample: 6300
                }
            );
        }
        assert_eq!(
            compare(6000, 8000, &a, &a),
            PcmEdgeOutcome::NoDifference {
                end_sample_exclusive: 8048
            }
        );
    }

    #[test]
    fn silence_different_anchor_and_short_decode_are_inconclusive() {
        let a = signal(2048);
        let silence = vec![0; a.len()];
        assert_eq!(
            compare(0, 8000, &silence, &silence),
            PcmEdgeOutcome::Inconclusive("anchor_silent_or_uninformative")
        );
        assert_eq!(
            compare(0, 8000, &a, &silence),
            PcmEdgeOutcome::Inconclusive("equal_anchor_missing")
        );
        assert_eq!(
            compare(0, 8000, &a, &a[..8]),
            PcmEdgeOutcome::Inconclusive("incomplete_sample_window")
        );
    }
}
