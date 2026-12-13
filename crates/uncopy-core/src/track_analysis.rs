//! Directional stream inventory assessment. A counterpart of the same
//! type does not establish a match. Missing same-kind streams are a
//! metadata finding, not proof that the content cannot exist elsewhere.
use crate::tracks::{Inventory, Kind, Stream};
use std::io;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Finding {
    /// Whole-file content digests and lengths agree.
    SameFileContent,
    /// The other inventory has no stream of this known kind and role.
    NoSameKindStreamReported,
    /// At least one potential counterpart exists, but content is unverified.
    CounterpartsUnverified(Vec<u32>),
    /// Unknown stream type cannot support a missing-counterpart finding.
    UnknownKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackFinding<'a> {
    pub stream: &'a Stream,
    pub finding: Finding,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comparison<'a> {
    pub left: Vec<TrackFinding<'a>>,
    pub right: Vec<TrackFinding<'a>>,
    pub same_file_content: bool,
}

fn findings<'a>(own: &'a [Stream], other: &[Stream], same: bool) -> Vec<TrackFinding<'a>> {
    own.iter()
        .map(|stream| {
            let finding = if same {
                Finding::SameFileContent
            } else if stream.kind == Kind::Unknown {
                Finding::UnknownKind
            } else {
                let candidates: Vec<_> = other
                    .iter()
                    .filter(|s| {
                        s.kind == stream.kind && s.attached_picture == stream.attached_picture
                    })
                    .map(|s| s.index)
                    .collect();
                if candidates.is_empty() {
                    Finding::NoSameKindStreamReported
                } else {
                    Finding::CounterpartsUnverified(candidates)
                }
            };
            TrackFinding { stream, finding }
        })
        .collect()
}

/// Revalidate both source inventories before comparing them. Equal whole
/// content digests are byte identity evidence, not proof that distinct
/// filesystem storage will be reclaimed. For nonidentical files, even
/// equal codec/duration/index metadata never proves matching content.
/// This method neither matches tracks nor recommends deleting a file.
pub fn compare<'a>(left: &'a Inventory, right: &'a Inventory) -> io::Result<Comparison<'a>> {
    left.revalidate()?;
    right.revalidate()?;
    let same = left.digest() == right.digest() && left.byte_len() == right.byte_len();
    if same && left.streams() != right.streams() {
        return Err(io::Error::other(
            "inconsistent inventories for identical bytes",
        ));
    }
    Ok(Comparison {
        left: findings(left.streams(), right.streams(), same),
        right: findings(right.streams(), left.streams(), same),
        same_file_content: same,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(index: u32, kind: Kind, attached_picture: bool) -> Stream {
        Stream {
            index,
            kind,
            codec: None,
            duration_seconds: None,
            attached_picture,
            sample_rate: None,
            channels: None,
            channel_layout: None,
        }
    }

    #[test]
    fn separate_tracks_do_not_collapse_to_a_single_counterpart() {
        let left = [
            stream(0, Kind::Video, false),
            stream(1, Kind::Audio, false),
            stream(2, Kind::Audio, false),
            stream(3, Kind::Subtitle, false),
            stream(4, Kind::Video, true),
            stream(5, Kind::Unknown, false),
        ];
        let right = [stream(7, Kind::Video, false), stream(8, Kind::Audio, false)];
        let result = findings(&left, &right, false);
        assert_eq!(result[0].finding, Finding::CounterpartsUnverified(vec![7]));
        assert_eq!(result[1].finding, Finding::CounterpartsUnverified(vec![8]));
        assert_eq!(result[2].finding, Finding::CounterpartsUnverified(vec![8]));
        assert_eq!(result[3].finding, Finding::NoSameKindStreamReported);
        assert_eq!(result[4].finding, Finding::NoSameKindStreamReported);
        assert_eq!(result[5].finding, Finding::UnknownKind);
        assert_eq!(
            findings(&right, &left, false)[1].finding,
            Finding::CounterpartsUnverified(vec![1, 2])
        );
    }

    #[test]
    fn whole_byte_identity_is_separate_from_metadata_similarity() {
        let tracks = [stream(0, Kind::Video, false)];
        assert_eq!(
            findings(&tracks, &tracks, false)[0].finding,
            Finding::CounterpartsUnverified(vec![0])
        );
        assert_eq!(
            findings(&tracks, &tracks, true)[0].finding,
            Finding::SameFileContent
        );
    }
}
