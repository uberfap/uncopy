//! Local, read-only projection of schema-1 evidence. Large timestamp arrays
//! are deliberately ignored by serde rather than retained in memory.
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize)]
pub struct Interval {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub coverage: f64,
}

impl Interval {
    fn valid(self) -> bool {
        self.start_seconds.is_finite()
            && self.end_seconds.is_finite()
            && self.start_seconds >= 0.0
            && self.end_seconds > self.start_seconds
            && self.coverage.is_finite()
            && (0.0..=1.000001).contains(&self.coverage)
    }
}

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct Review {
    pub pair_rank: usize,
    pub score: f64,
    pub higher_scored_overlap: bool,
}

/// Displayed coordinates in the CLI's 64×64 grid, before orientation.
#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize)]
pub struct Region {
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
}

#[derive(Debug, Deserialize, serde::Serialize)]
pub struct Candidate {
    pub left: String,
    pub right: String,
    pub left_interval: Interval,
    pub right_interval: Interval,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_region: Option<Region>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_region: Option<Region>,
    pub transform: String,
    pub relationship: String,
    pub spatial_match: String,
    pub sampling_hz: u32,
    pub rate: f64,
    pub offset_seconds: f64,
    pub mean_rgb_error: f64,
    pub ambiguous: bool,
    #[serde(default)]
    pub motion: Option<serde_json::Value>,
    pub review: Review,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment_evidence_blake3: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Video {
    path: String,
    duration_seconds: f64,
    #[serde(default)]
    source_blake3: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Issue {
    path: String,
}

#[derive(Clone, Copy, Debug, Deserialize, serde::Serialize)]
pub struct CropAdaptiveScope {
    pub unresolved: bool,
    pub budget_limited: bool,
}
impl CropAdaptiveScope {
    pub fn limited(self) -> bool {
        self.unresolved || self.budget_limited
    }
}
// Older reports omit this field. A present null or malformed object should
// not silently remove a conservative scope warning.
fn read_crop_scope<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Option<CropAdaptiveScope>, D::Error> {
    CropAdaptiveScope::deserialize(de).map(Some)
}
#[derive(Debug, Deserialize)]
struct Raw {
    schema_version: u32,
    visual_evidence_only: bool,
    #[serde(default = "legacy_lossy_paths")]
    paths_may_be_lossy: bool,
    uncopy_version: String,
    sampling_hz: u32,
    videos: Vec<Video>,
    matches: Vec<Candidate>,
    partial_videos: Vec<Issue>,
    issues: Vec<Issue>,
    suppressed_lookups: usize,
    #[serde(default)]
    suppressed_rate_groups: usize,
    #[serde(default)]
    withheld_fine_motion_runs: usize,
    #[serde(default, deserialize_with = "read_crop_scope")]
    crop_adaptive: Option<CropAdaptiveScope>,
}

#[derive(Debug, serde::Serialize)]
pub struct Group {
    pub representative: usize,
    pub members: Vec<usize>,
    pub top_rank_count: usize,
}

#[derive(Debug, serde::Serialize)]
pub struct Pair {
    pub left: String,
    pub right: String,
    pub groups: Vec<Group>,
    pub count: usize,
    pub search: String,
}

fn usize_is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, serde::Serialize)]
pub struct Evidence {
    pub version: String,
    pub hz: u32,
    pub videos: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub source_blake3: BTreeMap<String, String>,
    pub incomplete: BTreeSet<String>,
    pub matches: Vec<Candidate>,
    pub pairs: Vec<Pair>,
    pub suppressed_lookups: usize,
    pub suppressed_rate_groups: usize,
    // Legacy WebView review discovery hashes the serialized projection. Do
    // not change that identity for old reports whose additive count is zero.
    #[serde(skip_serializing_if = "usize_is_zero")]
    pub withheld_fine_motion_runs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop_adaptive: Option<CropAdaptiveScope>,
    pub group_count: usize,
}

pub fn load(path: &Path) -> Result<Evidence, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    load_reader(BufReader::new(file))
}

pub fn load_reader(reader: impl Read) -> Result<Evidence, String> {
    let raw: Raw = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
    build(raw)
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], size: &mut [usize], a: usize, b: usize) {
    let (mut a, mut b) = (root(parent, a), root(parent, b));
    if a == b {
        return;
    }
    if size[a] < size[b] {
        std::mem::swap(&mut a, &mut b);
    }
    parent[b] = a;
    size[a] += size[b];
}

// Reconstruct the CLI's strict >0.25s overlap components for both old and
// new reports. Do not trust exported membership indices from untrusted JSON.
fn groups(matches: &[Candidate], indices: &[usize]) -> Vec<Group> {
    let mut parent: Vec<_> = (0..indices.len()).collect();
    let mut size = vec![1; indices.len()];
    let mut order = parent.clone();
    for left in [true, false] {
        let span = |i: usize| {
            let m = &matches[indices[i]];
            if left {
                m.left_interval
            } else {
                m.right_interval
            }
        };
        order.sort_unstable_by(|&a, &b| {
            span(a)
                .start_seconds
                .total_cmp(&span(b).start_seconds)
                .then(a.cmp(&b))
        });
        let mut farthest: Option<(usize, f64)> = None;
        for &i in &order {
            let v = span(i);
            let end = v.end_seconds - 0.25;
            if end <= v.start_seconds {
                continue;
            }
            if let Some((owner, previous_end)) = farthest
                && v.start_seconds < previous_end
            {
                join(&mut parent, &mut size, owner, i);
                if end > previous_end {
                    farthest = Some((i, end));
                }
            } else {
                farthest = Some((i, end));
            }
        }
    }
    let mut parts = BTreeMap::<usize, Vec<usize>>::new();
    for (i, &index) in indices.iter().enumerate() {
        parts.entry(root(&mut parent, i)).or_default().push(index);
    }
    let rank = |i: usize| (matches[i].review.pair_rank, i);
    let mut groups: Vec<_> = parts
        .into_values()
        .map(|mut members| {
            members.sort_unstable_by_key(|&i| rank(i));
            let representative = members[0];
            let top_rank_count = members
                .iter()
                .take_while(|&&i| rank(i).0 == rank(representative).0)
                .count();
            Group {
                representative,
                members,
                top_rank_count,
            }
        })
        .collect();
    groups.sort_unstable_by_key(|g| rank(g.representative));
    groups
}

fn legacy_lossy_paths() -> bool {
    true
}

fn valid_path(path: &str, potentially_lossy: bool) -> bool {
    !path.is_empty() && !path.contains('\0') && !(potentially_lossy && path.contains('\u{fffd}'))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn build(raw: Raw) -> Result<Evidence, String> {
    if raw.schema_version != 1 || !raw.visual_evidence_only {
        return Err("Unsupported evidence format (expected visual schema 1).".into());
    }
    // Older reports could replace native path bytes with U+FFFD. Never
    // guess which real file such a string names, including incomplete inputs.
    if raw
        .videos
        .iter()
        .map(|v| v.path.as_str())
        .chain(
            raw.partial_videos
                .iter()
                .chain(&raw.issues)
                .map(|i| i.path.as_str()),
        )
        .chain(
            raw.matches
                .iter()
                .flat_map(|m| [m.left.as_str(), m.right.as_str()]),
        )
        .any(|p| !valid_path(p, raw.paths_may_be_lossy))
    {
        return Err("Invalid or potentially lossy source path. Re-export using a lossless report and valid Unicode filenames.".into());
    }
    let mut videos = BTreeMap::new();
    let mut source_blake3 = BTreeMap::new();
    for v in raw.videos {
        if let Some(hash) = v.source_blake3 {
            if !valid_digest(&hash) || raw.paths_may_be_lossy {
                return Err("Invalid historical source identity.".into());
            }
            source_blake3.insert(v.path.clone(), hash);
        }
        if !v.duration_seconds.is_finite()
            || v.duration_seconds <= 0.0
            || videos.insert(v.path, v.duration_seconds).is_some()
        {
            return Err("Invalid or duplicate video record.".into());
        }
    }
    let mut by_pair = BTreeMap::<(String, String), Vec<usize>>::new();
    for (i, m) in raw.matches.iter().enumerate() {
        if m.left == m.right
            || !videos.contains_key(&m.left)
            || !videos.contains_key(&m.right)
            || !m.left_interval.valid()
            || !m.right_interval.valid()
            || m.left_interval.end_seconds > videos[&m.left] + 0.001
            || m.right_interval.end_seconds > videos[&m.right] + 0.001
            || !m.rate.is_finite()
            || m.rate == 0.0
            || !m.offset_seconds.is_finite()
            || !m.mean_rgb_error.is_finite()
            || !(0.0..=255.0).contains(&m.mean_rgb_error)
            || !m.review.score.is_finite()
            || m.review.pair_rank == 0
            || m.sampling_hz == 0
            || m.alignment_evidence_blake3.as_ref().is_some_and(|digest| {
                !valid_digest(digest)
                    || !source_blake3.contains_key(&m.left)
                    || !source_blake3.contains_key(&m.right)
            })
        {
            return Err(format!("Invalid match record #{}.", i + 1));
        }
        by_pair
            .entry((m.left.clone(), m.right.clone()))
            .or_default()
            .push(i);
    }
    let pairs: Vec<_> = by_pair
        .into_iter()
        .map(|((left, right), indices)| Pair {
            groups: groups(&raw.matches, &indices),
            count: indices.len(),
            search: format!("{left} {right}").to_lowercase(),
            left,
            right,
        })
        .collect();
    let group_count = pairs.iter().map(|p| p.groups.len()).sum();
    Ok(Evidence {
        version: raw.uncopy_version,
        hz: raw.sampling_hz,
        videos,
        source_blake3,
        incomplete: raw
            .partial_videos
            .into_iter()
            .chain(raw.issues)
            .map(|i| i.path)
            .collect(),
        matches: raw.matches,
        pairs,
        suppressed_lookups: raw.suppressed_lookups,
        suppressed_rate_groups: raw.suppressed_rate_groups,
        withheld_fine_motion_runs: raw.withheld_fine_motion_runs,
        crop_adaptive: raw.crop_adaptive,
        group_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn candidate(left: [f64; 2], right: [f64; 2], rank: usize) -> serde_json::Value {
        let span = |v: [f64; 2]| json!({"start_seconds":v[0],"end_seconds":v[1],"coverage":0.1});
        json!({
            "left":"a.mp4","right":"b.mp4",
            "left_interval":span(left),"right_interval":span(right),
            "transform":"Identity","relationship":"SharedMaterial","spatial_match":"FullFrame",
            "sampling_hz":8,"rate":1,"offset_seconds":0,"mean_rgb_error":1,"ambiguous":true,
            "review":{"pair_rank":rank,"score":1,"higher_scored_overlap":false},
            "aligned_positions":[[0,0],[1,1]]
        })
    }

    fn fixture() -> serde_json::Value {
        json!({
            "schema_version":1,"visual_evidence_only":true,"uncopy_version":"test","sampling_hz":8,
            "videos":[{"path":"a.mp4","duration_seconds":40},{"path":"b.mp4","duration_seconds":40}],
            "matches":[candidate([0.,2.],[0.,2.],2),candidate([1.,3.],[10.,12.],1),
                       candidate([20.,22.],[11.,13.],1),candidate([21.75,23.],[30.,31.],4)],
            "partial_videos":[{"path":"a.mp4"}],"issues":[],"suppressed_lookups":2,
            "review_groups":[{"member_match_indices":[9999]}]
        })
    }

    #[test]
    fn migration_identity_is_optional_and_validated() {
        let mut value = fixture();
        value["paths_may_be_lossy"] = json!(false);
        let legacy = build(serde_json::from_value(value.clone()).unwrap()).unwrap();
        assert!(legacy.source_blake3.is_empty());
        assert!(legacy.matches[0].alignment_evidence_blake3.is_none());
        let hash = "a".repeat(64);
        value["videos"][0]["source_blake3"] = json!(hash);
        value["videos"][1]["source_blake3"] = json!("b".repeat(64));
        value["matches"][0]["alignment_evidence_blake3"] = json!("c".repeat(64));
        let report = build(serde_json::from_value(value.clone()).unwrap()).unwrap();
        assert_eq!(report.source_blake3["a.mp4"], "a".repeat(64));
        assert_eq!(
            report.matches[0].alignment_evidence_blake3.as_deref(),
            Some("c".repeat(64).as_str())
        );
        value["videos"][0]["source_blake3"] = json!("bad");
        assert!(build(serde_json::from_value(value).unwrap()).is_err());
    }

    #[test]
    fn withheld_motion_diagnostic_is_optional_and_preserved() {
        let mut v = fixture();
        assert_eq!(
            build(serde_json::from_value(v.clone()).unwrap())
                .unwrap()
                .withheld_fine_motion_runs,
            0
        );
        v["withheld_fine_motion_runs"] = json!(27);
        let e = build(serde_json::from_value(v.clone()).unwrap()).unwrap();
        assert_eq!(e.withheld_fine_motion_runs, 27);
        assert_eq!(e.matches.len(), 4);
        assert_eq!(
            serde_json::to_value(e).unwrap()["withheld_fine_motion_runs"],
            27
        );
        v["withheld_fine_motion_runs"] = json!(-1);
        assert!(serde_json::from_value::<Raw>(v).is_err());
    }

    #[test]
    fn zero_motion_diagnostic_preserves_legacy_projection_identity() {
        let mut v = fixture();
        let old = build(serde_json::from_value(v.clone()).unwrap()).unwrap();
        let old_bytes = serde_json::to_string(&old).unwrap();
        let old_json = serde_json::to_value(old).unwrap();
        assert!(old_json.get("withheld_fine_motion_runs").is_none());
        assert!(old_json.get("crop_adaptive").is_none());
        v["withheld_fine_motion_runs"] = json!(0);
        let zero = build(serde_json::from_value(v.clone()).unwrap()).unwrap();
        assert_eq!(serde_json::to_string(&zero).unwrap(), old_bytes);
        v["withheld_fine_motion_runs"] = json!(1);
        let positive = build(serde_json::from_value(v).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(positive).unwrap()["withheld_fine_motion_runs"],
            1
        );
    }

    #[test]
    fn adaptive_crop_scope_is_optional_strict_and_preserved() {
        let mut v = fixture();
        assert!(
            build(serde_json::from_value(v.clone()).unwrap())
                .unwrap()
                .crop_adaptive
                .is_none()
        );
        for (unresolved, budget_limited) in
            [(false, false), (true, false), (true, true), (false, true)]
        {
            v["crop_adaptive"] =
                json!({"unresolved":unresolved,"budget_limited":budget_limited,"added_matches":7});
            let e = build(serde_json::from_value(v.clone()).unwrap()).unwrap();
            assert_eq!(
                e.crop_adaptive.unwrap().limited(),
                unresolved || budget_limited
            );
            let projected = serde_json::to_value(e).unwrap();
            assert_eq!(projected["crop_adaptive"]["unresolved"], unresolved);
            assert_eq!(projected["crop_adaptive"]["budget_limited"], budget_limited);
        }
        for bad in [
            json!(null),
            json!({}),
            json!({"unresolved":"true","budget_limited":false}),
            json!({"unresolved":true}),
        ] {
            v["crop_adaptive"] = bad;
            assert!(serde_json::from_value::<Raw>(v.clone()).is_err());
        }
    }

    #[test]
    fn groups_reconstruct_from_original_records() {
        let e = build(serde_json::from_value(fixture()).unwrap()).unwrap();
        assert_eq!(e.matches.len(), 4);
        assert_eq!(e.group_count, 2);
        let g = &e.pairs[0].groups[0];
        assert_eq!(g.members, vec![1, 2, 0]);
        assert_eq!(g.representative, 1);
        assert_eq!(g.top_rank_count, 2);
        assert!(e.incomplete.contains("a.mp4"));
    }

    #[test]
    fn rejects_invalid_schema_and_interval() {
        let mut v = fixture();
        v["schema_version"] = json!(2);
        assert!(build(serde_json::from_value(v).unwrap()).is_err());
        let mut v = fixture();
        v["matches"][0]["left_interval"]["end_seconds"] = json!(100);
        assert!(build(serde_json::from_value(v).unwrap()).is_err());
    }

    #[test]
    fn rejects_duplicate_video_identities() {
        let mut v = fixture();
        let duplicate = v["videos"][0].clone();
        v["videos"].as_array_mut().unwrap().push(duplicate);
        assert!(build(serde_json::from_value(v).unwrap()).is_err());
    }

    #[test]
    fn old_lossy_report_with_replacement_character_is_rejected() {
        let mut v = fixture();
        v["issues"] = json!([{"path":"ambiguous-\u{fffd}.mp4"}]);
        assert!(build(serde_json::from_value(v.clone()).unwrap()).is_err());
        v["paths_may_be_lossy"] = json!(true);
        assert!(build(serde_json::from_value(v.clone()).unwrap()).is_err());
        v["paths_may_be_lossy"] = json!(false);
        assert!(build(serde_json::from_value(v).unwrap()).is_ok());
    }

    #[test]
    fn lossless_unicode_video_identity_is_accepted() {
        let mut v = fixture();
        v["paths_may_be_lossy"] = json!(false);
        v["videos"][0]["path"] = json!("a-\u{fffd}.mp4");
        for m in v["matches"].as_array_mut().unwrap() {
            m["left"] = json!("a-\u{fffd}.mp4");
        }
        let e = build(serde_json::from_value(v.clone()).unwrap()).unwrap();
        assert!(e.videos.contains_key("a-\u{fffd}.mp4"));
        v["paths_may_be_lossy"] = json!(true);
        assert!(build(serde_json::from_value(v).unwrap()).is_err());
    }

    #[test]
    fn empty_report_is_valid() {
        let mut v = fixture();
        v["matches"] = json!([]);
        let e = build(serde_json::from_value(v).unwrap()).unwrap();
        assert!(e.pairs.is_empty());
    }
}
