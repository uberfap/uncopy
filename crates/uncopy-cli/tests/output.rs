//! CLI output regressions; no FFmpeg required.
use std::{
    fs, io,
    process::{Command, Stdio},
};

#[test]
fn rejects_existing_report_before_scanning_or_creating_log() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    let log = dir.path().join("scan.log");
    fs::write(&report, b"preserve me").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--json-report"])
        .arg(&report)
        .arg("--log-file")
        .arg(&log)
        .arg(dir.path().join("missing-input"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("output already exists"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!log.exists());
    assert_eq!(fs::read(report).unwrap(), b"preserve me");
}

#[test]
fn rejects_detail_collision_and_missing_output_parent() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    for (detail, message) in [
        (dir.path().join("./report.json"), "output paths collide"),
        (
            dir.path().join("missing/detail.json"),
            "could not prepare output",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .args(["find-excerpts", "--json-report"])
            .arg(&report)
            .arg("--detail-report")
            .arg(detail)
            .arg(dir.path().join("missing-input"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        assert!(output.stdout.is_empty());
        assert!(!report.exists());
    }
}

#[test]
fn closed_stdout_preserves_report_and_log() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("media");
    fs::create_dir(&input).unwrap();
    let report = dir.path().join("report.json");
    let log = dir.path().join("scan.log");
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--no-progress", "--json-report"])
        .arg(&report)
        .arg("--log-file")
        .arg(&log)
        .arg(input)
        .stdout(Stdio::from(writer))
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::read_to_string(report)
            .unwrap()
            .contains("\"schema_version\":1")
    );
    assert!(
        fs::read_to_string(log)
            .unwrap()
            .contains("JSON evidence written")
    );
}
