use std::{fs, process::Command};
use uncopy_core::tracks::{Kind, inspect};

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn inventory_multistream_fixture_and_source_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multiple.mkv");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=32x32:rate=4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-t",
            "1",
            "-threads",
            "1",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    let inventory = inspect(&path).unwrap();
    assert_eq!(
        inventory
            .streams()
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>(),
        vec![Kind::Video, Kind::Audio, Kind::Audio]
    );
    assert_eq!(inventory.byte_len(), fs::metadata(&path).unwrap().len());
    inventory.revalidate().unwrap();
    let copy = dir.path().join("copy.mkv");
    fs::copy(&path, &copy).unwrap();
    let copy_inventory = inspect(&copy).unwrap();
    let compared = uncopy_core::track_analysis::compare(&inventory, &copy_inventory).unwrap();
    assert!(compared.same_file_content);
    assert!(
        compared.left.iter().all(|track| {
            track.finding == uncopy_core::track_analysis::Finding::SameFileContent
        })
    );
    fs::write(&path, b"changed generated fixture").unwrap();
    assert!(inventory.revalidate().is_err());
    assert!(uncopy_core::track_analysis::compare(&inventory, &copy_inventory).is_err());
    assert!(inspect(&path).is_err());
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn decoded_audio_matches_reordered_streams_without_matching_extra_track() {
    use uncopy_core::{
        analysis::{Options, analyze},
        audio_tracks::{Outcome, compare},
    };
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mka");
    let b = dir.path().join("b.mka");
    let status = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:sample_rate=48000:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:sample_rate=48000:duration=1",
            "-map",
            "0:a",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&a)
        .status()
        .unwrap();
    assert!(status.success());
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&a)
        .args(["-map", "0:a:1", "-map", "0:a:0", "-c", "copy"])
        .arg(&b)
        .status()
        .unwrap();
    assert!(status.success());
    let report = analyze(
        &a,
        &b,
        Options {
            audio_track_limit: Some(3),
            ..Options::default()
        },
    )
    .unwrap();
    let cache = dir.path().join("audio-cache");
    let options = Options {
        audio: true,
        audio_cache: Some(&cache),
        audio_workers: 2,
        ..Options::default()
    };
    let cold = analyze(&a, &b, options).unwrap();
    let warm = analyze(&a, &b, options).unwrap();
    assert_eq!(cold.audio().unwrap().cache.misses, 2);
    assert_eq!(warm.audio().unwrap().cache.hits, 2);
    assert_eq!(warm.audio().unwrap().cache.decode_attempts, 0);
    assert_eq!(
        cold.audio().unwrap().matches.len(),
        warm.audio().unwrap().matches.len()
    );
    let audio = report.audio_tracks().unwrap().as_ref().unwrap();
    assert_eq!(
        audio
            .matches
            .iter()
            .map(|m| (m.left_index, m.right_index))
            .collect::<Vec<_>>(),
        vec![(0, 1), (1, 0)]
    );
    assert_eq!(audio.left.len(), 3);
    assert_eq!(audio.right.len(), 2);
    assert!(
        audio
            .left
            .iter()
            .all(|t| matches!(t.outcome, Outcome::Decoded(_)))
    );
    assert!(
        audio
            .right
            .iter()
            .all(|t| matches!(t.outcome, Outcome::Decoded(_)))
    );
    assert!(report.track_comparison().unwrap().is_some());
    let left = report.left_tracks().unwrap().as_ref().unwrap();
    let right = report.right_tracks().unwrap().as_ref().unwrap();
    let capped = compare(left, right, 1).unwrap();
    assert!(matches!(capped.left[1].outcome, Outcome::BudgetSkipped));
    assert!(matches!(capped.right[1].outcome, Outcome::BudgetSkipped));
    assert!(capped.matches.is_empty());
    assert!(compare(left, right, 0).is_err());
    let mut changed = fs::read(&b).unwrap();
    changed[0] ^= 1;
    fs::write(&b, changed).unwrap();
    assert!(report.track_comparison().is_err());
    assert!(compare(left, right, 3).is_err());
}
