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
    assert!(
        value["coverage"]["left"]["visual"]["observed_fraction"].is_null()
    );
    assert_eq!(value["decoded_audio_tracks"]["status"], "not_requested");
    assert!(!run().status.success());
    assert_eq!(fs::read(&report).unwrap(), bytes);
    assert_eq!(fs::read(&a).unwrap(), b"same bytes");
    assert_eq!(fs::read(&b).unwrap(), b"same bytes");
}
