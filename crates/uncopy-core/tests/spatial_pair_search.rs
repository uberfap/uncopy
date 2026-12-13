use std::{fs, path::Path, process::Command};
use uncopy_core::{
    analysis::{Options, SpatialOptions, analyze},
    spatial_features::{
        library_verification::{Outcome, Verdict},
        pair_search::{Profile, Request},
    },
};

fn texture(mut seed: u32) -> Vec<u8> {
    let grid: Vec<_> = (0..256)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    (0..128 * 128)
        .map(|i| grid[(i / 128 / 8) * 16 + (i % 128 / 8)])
        .collect()
}

fn encode(root: &Path, name: &str, frames: &[Vec<u8>]) -> std::path::PathBuf {
    let raw = root.join(format!("{name}.gray"));
    let video = root.join(format!("{name}.mkv"));
    fs::write(&raw, frames.concat()).unwrap();
    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "gray",
            "-video_size",
            "128x128",
            "-framerate",
            "4",
            "-i",
        ])
        .arg(&raw)
        .args(["-threads", "1", "-c:v", "ffv1"])
        .arg(&video)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    video
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn integrated_pair_preserves_native_assignments_and_rejects_stale_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let query: Vec<_> = (0..20).map(|i| texture(1000 + i * 937)).collect();
    let mut target: Vec<_> = (0..32).map(|i| texture(95000 + i * 127)).collect();
    target[8..28].clone_from_slice(&query);
    let a = encode(root, "query", &query);
    let b = encode(root, "target", &target);
    let cache = root.join("cache");
    let report = analyze(
        &a,
        &b,
        Options {
            tracks: true,
            spatial: Some(SpatialOptions {
                cache: &cache,
                request: Request {
                    query_start: 0.0,
                    query_samples: 20,
                    target_start: 0.0,
                    target_samples: 32,
                    raster_size: 64,
                    attempts: 4,
                    target_frames: 128,
                    profile: Profile::SequenceDense,
                },
            }),
            ..Options::default()
        },
    )
    .unwrap();
    let spatial = report.spatial().unwrap().as_ref().unwrap();
    assert_eq!(
        (spatial.query_digest(), spatial.target_digest()),
        report.digests()
    );
    assert_eq!(spatial.query_times.len(), 20);
    assert_eq!(spatial.attempts.len(), spatial.shortlist.candidates.len());
    let mut found = false;
    for attempt in &spatial.attempts {
        if let Outcome::Checked(window) = &attempt.outcome
            && window.verdict() == Verdict::Verified
        {
            let hit = window.refinement.best.as_ref().unwrap();
            assert!((hit.refinement.offset_seconds - 2.0).abs() <= 0.125);
            assert_eq!(hit.refinement.paired_target_indices.len(), 20);
            assert!(hit.refinement.sequence.accepted);
            found = true;
        }
    }
    assert!(found, "{spatial:?}");
    assert!(report.pair().unwrap().left.visual.spans.is_empty());
    assert!(report.track_comparison().unwrap().is_some());
    fs::write(&b, b"changed").unwrap();
    assert!(report.pair().is_err());
    assert!(spatial.revalidate().is_err());
}
