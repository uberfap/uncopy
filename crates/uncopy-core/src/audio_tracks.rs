//! Full decoded audio sample equality, separately from approximate excerpts.
//! No assertion of packet, metadata, timing, layout or container identity.
use crate::{
    audio::track_hash,
    tracks::{Inventory, Kind, Stream},
};
use std::io;

pub const MAX_TRACKS_PER_SIDE: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decoded {
    pub sha256: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub channel_layout: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Decoded(Decoded),
    UnsupportedMetadata,
    Failed(String),
    BudgetSkipped,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    pub index: u32,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Equality {
    /// Equal sample bytes in the decoded f64 representation, rate, count
    /// of channels and reported channel layout. Not timestamp equality.
    SamplesAndReportedLayout,
    /// Equal samples, rate and channel count; layout is not established.
    SamplesLayoutUnknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Match {
    pub left_index: u32,
    pub right_index: u32,
    pub equality: Equality,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub left: Vec<Track>,
    pub right: Vec<Track>,
    pub matches: Vec<Match>,
}

fn fingerprint(stream: &Stream, inventory: &Inventory) -> Outcome {
    let (Some(sample_rate), Some(channels)) = (stream.sample_rate, stream.channels) else {
        return Outcome::UnsupportedMetadata;
    };
    match track_hash(inventory.path(), stream.index) {
        Ok(sha256) => Outcome::Decoded(Decoded {
            sha256,
            sample_rate,
            channels,
            channel_layout: stream.channel_layout.clone(),
        }),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

fn collect(inventory: &Inventory, limit: usize) -> Vec<Track> {
    inventory
        .streams()
        .iter()
        .filter(|s| s.kind == Kind::Audio)
        .enumerate()
        .map(|(i, stream)| Track {
            index: stream.index,
            outcome: if i < limit {
                fingerprint(stream, inventory)
            } else {
                Outcome::BudgetSkipped
            },
        })
        .collect()
}

fn equality(left: &Decoded, right: &Decoded) -> Option<Equality> {
    if left.sha256 != right.sha256
        || left.sample_rate != right.sample_rate
        || left.channels != right.channels
    {
        return None;
    }
    match (&left.channel_layout, &right.channel_layout) {
        (Some(a), Some(b)) if a == b => Some(Equality::SamplesAndReportedLayout),
        (Some(_), Some(_)) => None,
        _ => Some(Equality::SamplesLayoutUnknown),
    }
}

fn matches(left: &[Track], right: &[Track]) -> Vec<Match> {
    let mut result = Vec::new();
    for a in left {
        let Outcome::Decoded(ad) = &a.outcome else {
            continue;
        };
        for b in right {
            let Outcome::Decoded(bd) = &b.outcome else {
                continue;
            };
            if let Some(equality) = equality(ad, bd) {
                result.push(Match {
                    left_index: a.index,
                    right_index: b.index,
                    equality,
                });
            }
        }
    }
    result
}

/// Decode each admitted audio stream once, using its absolute stream index.
/// Compare complete interleaved f64 PCM sample hashes at native rate and
/// channel count. No intentional resampling/downmixing; representation
/// conversion and FFmpeg channel ordering still apply. This does not
/// compare start PTS, gaps, metadata, encoded packets or lossy similarity.
/// Missing equality is not proof of unrelated audio. Budget omissions and
/// decoder errors remain explicit. Source identities are rechecked.
pub fn compare(left: &Inventory, right: &Inventory, limit: usize) -> io::Result<Report> {
    if !(1..=MAX_TRACKS_PER_SIDE).contains(&limit) {
        return Err(io::Error::other("invalid audio track budget"));
    }
    left.revalidate()?;
    right.revalidate()?;
    let a = collect(left, limit);
    let b = collect(right, limit);
    left.revalidate()?;
    right.revalidate()?;
    Ok(Report {
        matches: matches(&a, &b),
        left: a,
        right: b,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded() -> Decoded {
        Decoded {
            sha256: "sample digest".into(),
            sample_rate: 48000,
            channels: 2,
            channel_layout: Some("stereo".into()),
        }
    }

    #[test]
    fn identical_hash_alone_is_not_enough() {
        let a = decoded();
        let mut b = a.clone();
        assert_eq!(equality(&a, &b), Some(Equality::SamplesAndReportedLayout));
        b.sample_rate = 44100;
        assert_eq!(equality(&a, &b), None);
        b = a.clone();
        b.channels = 1;
        assert_eq!(equality(&a, &b), None);
        b = a.clone();
        b.channel_layout = Some("unknown alternate".into());
        assert_eq!(equality(&a, &b), None);
        b.channel_layout = None;
        assert_eq!(equality(&a, &b), Some(Equality::SamplesLayoutUnknown));
    }

    #[test]
    fn keep_all_equal_counterparts_without_using_failed_tracks() {
        let track = |index| Track {
            index,
            outcome: Outcome::Decoded(decoded()),
        };
        let left = [track(1), track(3)];
        let right = [
            track(8),
            Track {
                index: 9,
                outcome: Outcome::BudgetSkipped,
            },
        ];
        let result = matches(&left, &right);
        assert_eq!(result.len(), 2);
        assert_eq!((result[0].left_index, result[0].right_index), (1, 8));
        assert_eq!((result[1].left_index, result[1].right_index), (3, 8));
    }
}
