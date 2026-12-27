use std::{fs, process::Command};

#[test]
fn explicit_pair_preview_without_media_tools() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.mp4");
    let b = dir.path().join("b.mp4");
    fs::write(&a, b"same bytes").unwrap();
    fs::copy(&a, &b).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("analyze-pair")
        .args([&a, &b])
        .output()
        .unwrap();
    assert!(result.status.success());
    let progress = String::from_utf8_lossy(&result.stderr);
    assert!(progress.contains("Hash source files"));
    assert!(progress.contains("Exact comparison"));
    assert!(progress.contains("Revalidate source files"));
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("IdenticalGroup"));
    assert!(text.contains("Visual scope: NotAnalyzed"));
    assert!(text.contains("Decoded audio track comparison: not requested"));
    assert!(text.contains("No deletion advice."));
    assert_eq!(fs::read(&a).unwrap(), b"same bytes");
    assert_eq!(fs::read(&b).unwrap(), b"same bytes");

    let invalid = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["analyze-pair", "--audio-tracks", "0"])
        .args([&a, &b])
        .output()
        .unwrap();
    assert!(!invalid.status.success());

    for flags in [
        vec!["--probe-audio-edges", "--audio"],
        vec!["--probe-audio-edges", "--json-report", "unused.json"],
    ] {
        let missing_requirement = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("analyze-pair")
            .args([&a, &b])
            .args(flags)
            .output()
            .unwrap();
        assert!(!missing_requirement.status.success());
        assert!(String::from_utf8_lossy(&missing_requirement.stderr).contains("required"));
    }

    let same = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("analyze-pair")
        .args([&a, &a])
        .output()
        .unwrap();
    assert!(!same.status.success());
}

#[test]
fn unified_report_is_versioned_lossless_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("é-a.mp4");
    let b = dir.path().join("b.mp4");
    let report = dir.path().join("pair.json");
    fs::write(&a, b"same bytes").unwrap();
    fs::copy(&a, &b).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("analyze-pair")
            .args([&a, &b])
            .arg("--json-report")
            .arg(&report)
            .output()
            .unwrap()
    };
    let first = run();
    assert!(first.status.success(), "{first:?}");
    let bytes = fs::read(&report).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["format"], "uncopy.pair-analysis");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(
        value["left"]["path"],
        a.canonicalize().unwrap().to_str().unwrap()
    );
    assert_eq!(value["left"]["size_bytes"], 10);
    assert_eq!(value["left"]["blake3"], value["right"]["blake3"]);
    assert_eq!(value["exact"]["evidence"]["status"], "identical_group");
    assert_eq!(value["exact"]["evidence"]["group_index"], 0);
    assert_eq!(value["visual"]["status"], "not_requested");
    assert_eq!(
        value["coverage"]["left"]["visual"]["scope"],
        "not_requested"
    );
    assert!(value["coverage"]["left"]["visual"]["observed_fraction"].is_null());
    assert_eq!(value["decoded_audio_tracks"]["status"], "not_requested");
    assert!(!run().status.success());
    assert_eq!(fs::read(&report).unwrap(), bytes);
    assert_eq!(fs::read(&a).unwrap(), b"same bytes");
    assert_eq!(fs::read(&b).unwrap(), b"same bytes");
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn spatial_json_keeps_native_assignments_and_explicit_scope() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("left.mkv");
    let right = dir.path().join("right.mkv");
    let mut raw = Vec::new();
    for frame in 0..32_u32 {
        let seed = if (8..28).contains(&frame) {
            1000 + (frame - 8) * 937
        } else {
            95000 + frame * 127
        };
        let mut state = seed;
        let blocks: Vec<_> = (0..256)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        raw.extend((0..128 * 128).map(|i| blocks[(i / 128 / 8) * 16 + (i % 128 / 8)]));
    }
    let raw_left = dir.path().join("left.gray");
    let raw_right = dir.path().join("right.gray");
    fs::write(&raw_left, &raw[8 * 128 * 128..28 * 128 * 128]).unwrap();
    fs::write(&raw_right, &raw).unwrap();
    // A native 128-frame target budget cannot span the 20-sample query
    // when the target is 32 fps. Keep the 4 Hz query and use a high-rate
    // target to exercise the CLI's enlarged, still bounded default.
    for (input, output, fps) in [(&raw_left, &left, "4"), (&raw_right, &right, "32")] {
        let result = Command::new("ffmpeg")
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
            .arg(input)
            .args([
                "-vf",
                &format!("fps={fps}"),
                "-threads",
                "1",
                "-c:v",
                "ffv1",
            ])
            .arg(output)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    }
    // Reproduce the former frame-cap failure before checking the fix.
    // The pair visual cache is the same strict cache used by the library scan.
    let visual_cache = dir.path().join("visual-cache");
    let run_visual = |name| {
        let destination = dir.path().join(name);
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("analyze-pair")
            .args([&left, &right])
            .args(["--visual", "--jobs", "2", "--visual-cache"])
            .arg(&visual_cache)
            .arg("--json-report")
            .arg(&destination)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&fs::read(destination).unwrap()).unwrap()
    };
    let cold = run_visual("visual-cold.json");
    let warm = run_visual("visual-warm.json");
    assert_eq!(cold["visual"]["execution"]["cache"]["misses"], 2);
    assert_eq!(warm["visual"]["execution"]["cache"]["hits"], 2);
    assert_eq!(warm["visual"]["execution"]["cache"]["decode_attempts"], 0);
    assert_eq!(
        cold["visual"]["evidence"]["matches"],
        warm["visual"]["evidence"]["matches"]
    );
    assert_eq!(cold["coverage"], warm["coverage"]);
    let capped_destination = dir.path().join("capped.json");
    let capped_output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("analyze-pair")
        .args([&left, &right])
        .arg("--spatial-cache")
        .arg(dir.path().join("cache"))
        .args([
            "--spatial-target-samples",
            "32",
            "--spatial-target-frames",
            "128",
            "--json-report",
        ])
        .arg(&capped_destination)
        .output()
        .unwrap();
    assert!(capped_output.status.success(), "{capped_output:?}");
    let capped: serde_json::Value =
        serde_json::from_slice(&fs::read(capped_destination).unwrap()).unwrap();
    assert_eq!(capped["spatial"]["request"]["target_frame_limit"], 128);
    assert_eq!(capped["spatial"]["stats"]["verified"], 0);
    assert!(capped["spatial"]["stats"]["unaligned"].as_u64().unwrap() > 0);
    assert_eq!(capped["spatial"]["stats"]["failed"], 0);

    let destination = dir.path().join("pair.json");
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("analyze-pair")
        .args([&left, &right])
        .arg("--spatial-cache")
        .arg(dir.path().join("cache"))
        .args(["--spatial-target-samples", "32", "--json-report"])
        .arg(&destination)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(destination).unwrap()).unwrap();
    let spatial = &report["spatial"];
    assert_eq!(spatial["status"], "reported_profile");
    assert_eq!(spatial["continuous_coverage"], false);
    assert_eq!(spatial["request"]["target_frame_limit"], 256);
    assert_eq!(spatial["query_times"].as_array().unwrap().len(), 20);
    assert_eq!(
        report["coverage"]["left"]["visual"]["scope"],
        "not_requested"
    );
    let hit = spatial["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["outcome"]["status"] == "verified")
        .unwrap();
    let assignment = &hit["outcome"]["best"]["assignment"];
    assert!((assignment["offset_seconds"].as_f64().unwrap() - 2.0).abs() <= 0.125);
    let indices = assignment["paired_target_indices"].as_array().unwrap();
    assert_eq!(indices.len(), 20);
    let target_count = hit["outcome"]["target_times"].as_array().unwrap().len();
    assert!(
        indices
            .iter()
            .all(|i| i.as_u64().unwrap() < target_count as u64)
    );
}
