//! CLI output regressions; no FFmpeg required.
use std::{
    fs,
    io::{self, Write},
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

#[test]
fn audio_rejects_existing_report_before_scanning() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("audio.json");
    fs::write(&report, b"preserve me").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-audio", "--json-report"])
        .arg(&report)
        .arg(dir.path().join("missing-input"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("output already exists"));
    assert!(output.stdout.is_empty());
    assert_eq!(fs::read(report).unwrap(), b"preserve me");
}

#[test]
fn audio_closed_stdout_preserves_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("media");
    fs::create_dir(&input).unwrap();
    let report = dir.path().join("audio.json");
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-audio", "--json-report"])
        .arg(&report)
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
            .contains("\"audio_evidence_only\":true")
    );
}

#[test]
fn audio_progress_can_be_disabled_and_worker_range_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("find-audio")
            .args(args)
            .arg(dir.path())
            .output()
            .unwrap()
    };
    let normal = run(&["--workers", "0"]);
    assert!(normal.status.success());
    assert!(String::from_utf8_lossy(&normal.stderr).contains("audio Discover"));
    let quiet = run(&["--no-progress", "--workers", "1"]);
    assert!(quiet.status.success());
    assert!(quiet.stderr.is_empty());
    assert!(!run(&["--workers", "9"]).status.success());
}

#[test]
fn shard_cap_requires_local_search() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--local-shard-files", "0"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--local-search"));
}

#[test]
fn pair_export_survives_closed_pipes_and_preflights_before_hashing() {
    let dir = tempfile::tempdir().unwrap();
    let left = dir.path().join("a.mp4");
    let right = dir.path().join("b.mp4");
    let report = dir.path().join("pair.json");
    fs::write(&left, b"same content").unwrap();
    fs::copy(&left, &right).unwrap();
    let run = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_uncopy"));
        cmd.arg("analyze-pair")
            .args([&left, &right])
            .arg("--json-report")
            .arg(&report);
        cmd
    };
    let closed = || {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        Stdio::from(writer)
    };
    assert!(
        run()
            .stdout(closed())
            .stderr(closed())
            .status()
            .unwrap()
            .success()
    );
    let bytes = fs::read(&report).unwrap();
    let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(data["exact"]["evidence"]["status"], "identical_group");

    fs::remove_file(&left).unwrap();
    let output = run().output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("output already exists"), "{stderr}");
    assert!(!stderr.contains("Hash source files"));
    assert_eq!(fs::read(report).unwrap(), bytes);
}

#[test]
fn structured_visual_progress_is_opt_in_and_does_not_replace_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("media");
    fs::create_dir(&input).unwrap();
    let report = dir.path().join("evidence.json");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("find-excerpts")
            .args(args)
            .arg(&input)
            .output()
            .unwrap()
    };
    let normal = run(&[]);
    assert!(normal.status.success());
    assert!(!String::from_utf8_lossy(&normal.stderr).contains("uncopy-progress-v1 "));
    let conflict = run(&["--progress-json", "--no-progress"]);
    assert!(!conflict.status.success());

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--progress-json", "--json-report"])
        .arg(&report)
        .arg(&input)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("uncopy-progress-v1 "));
    let records: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| line.strip_prefix("uncopy-progress-v1 "))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(!records.is_empty());
    assert!(records.iter().all(|r| r["schema"] == 1));
    assert!(records.iter().any(|r| r["kind"] == "stage_finished"));
    assert!(records.iter().all(|r| r["kind"] != "job_finished"));
    let data: serde_json::Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
    assert_eq!(data["schema_version"], 1);
}

#[test]
fn desktop_worker_requires_start_authorization_before_creating_report() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("media");
    fs::create_dir(&input).unwrap();
    let report = dir.path().join("evidence.json");
    let worker = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_uncopy"));
        cmd.args([
            "find-excerpts",
            "--desktop-worker",
            "--progress-json",
            "--json-report",
        ])
        .arg(&report)
        .arg(&input);
        cmd
    };
    let stopped = worker().stdin(Stdio::null()).output().unwrap();
    assert!(!stopped.status.success());
    assert!(!report.exists());
    assert!(stopped.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&stopped.stderr)
            .contains(concat!("uncopy-worker-v1 ", env!("CARGO_PKG_VERSION")))
    );
    let mut child = worker()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"1").unwrap();
    let completed = child.wait_with_output().unwrap();
    assert!(completed.status.success());
    assert!(report.is_file());
    assert!(String::from_utf8_lossy(&completed.stderr).contains("uncopy-progress-v1 "));
}

#[test]
fn software_budget_resolves_before_scanning_and_rejects_mixed_controls() {
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.json");
    let input = dir.path().join("empty");
    fs::create_dir(&input).unwrap();
    let run = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .args([
                "find-excerpts",
                "--jobs",
                "7",
                "--no-progress",
                "--json-report",
            ])
            .arg(&report)
            .arg(&input)
            .arg("--decode-cpu-budget")
            .args(flags)
            .output()
            .unwrap()
    };
    for flags in [
        &["0"][..],
        &["257"],
        &["invalid"],
        &["auto", "--hwaccel", "cuda"],
        &["8", "--decode-jobs", "1"],
        &["8", "--decoder-threads", "1"],
    ] {
        assert!(!run(flags).status.success(), "{flags:?}");
        assert!(!report.exists());
    }
    for value in ["auto", "8"] {
        let output = run(&[value]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let data: serde_json::Value = serde_json::from_slice(&fs::read(&report).unwrap()).unwrap();
        assert_eq!(data["metrics"]["jobs"], 7);
        let workers = data["metrics"]["decode_jobs"].as_u64().unwrap();
        let threads = data["decoder"]["decoder_threads"].as_u64().unwrap();
        if value == "8" {
            assert_eq!((workers, threads), (2, 4));
        } else {
            assert!(
                workers * threads
                    <= std::thread::available_parallelism().map_or(1, |n| n.get()) as u64
            );
        }
        fs::remove_file(&report).unwrap();
    }
}
