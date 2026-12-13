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
