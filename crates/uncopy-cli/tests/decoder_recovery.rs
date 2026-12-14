//! Exercise the real child process, cache and report boundary without GPU hardware.
#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn software_restarts_are_explicit_bounded_and_never_poison_cuda_entries() {
    for streaming in [false, true] {
        exercise_restarts(streaming);
    }
}

fn exercise_restarts(streaming: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shim = |name: &str, body: &str| {
        let path = root.join(name);
        fs::write(&path, format!("#!/bin/sh\nset -eu\nif [ \"$1\" = -version ]; then echo fixture; exit 0; fi\n{body}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    shim("ffprobe", "echo 2");
    shim(
        "ffmpeg",
        r#"
frames() {
    dd if=/dev/zero bs=12288 count="$1" 2>/dev/null
    i=0
    while [ "$i" -lt "$1" ]; do
        echo "[showinfo] n: $i pts_time: 0.$i" >&2
        i=$((i + 1))
    done
}
case " $* " in
    *" -hwaccel cuda "*)
        case "$MODE" in
            good) frames 9; exit 0 ;;
            truncated) frames 9; printf x; exit 0 ;;
            nal) frames 8; echo "Invalid NAL unit" >&2; exit 1 ;;
        esac
        frames 8
        echo "[h264 @ 0xbeef] No decoder surfaces left" >&2
        exit 1 ;;
    *)
        if [ "$MODE" = both ]; then echo "software failure" >&2; exit 1; fi
        frames 10 ;;
esac
"#,
    );
    let source = root.join("fixture.mp4");
    fs::write(&source, b"unchanged").unwrap();
    let cache = root.join("cache");
    let run = |label: &str, profile: &str, mode: &str, ok: bool| {
        let destination = root.join(format!("{label}.json"));
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .env("MODE", mode)
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .arg("find-excerpts")
            .args(streaming.then_some("--stream-grids"))
            .args([
                "--sampling",
                "dense",
                "--recover-partial",
                "--no-progress",
                "--summary",
                "--hwaccel",
                profile,
                "--cache-dir",
            ])
            .arg(&cache)
            .arg("--json-report")
            .arg(&destination)
            .arg(&source)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            ok,
            "{label}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&fs::read(destination).unwrap()).unwrap()
    };
    let recovered = run("recovered", "cuda-fallback", "surface", true);
    assert_eq!(recovered["metrics"]["decoder_processes"], 2);
    assert_eq!(recovered["metrics"]["fingerprint_samples"], 10);
    assert_eq!(recovered["metrics"]["decoded_samples"], 18);
    assert_eq!(recovered["partial_videos"], serde_json::json!([]));
    assert_eq!(
        recovered["decoder"],
        serde_json::json!({
            "hardware_requested":"cuda-fallback","scale_first":false,"decoder_threads":1,"stream_grids":streaming,
            "software_fallbacks":[{"path":source,"reason":"cuda_surface_exhaustion","cached":false}]
        })
    );
    assert!(
        !fs::read_dir(&cache).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|s| s == "ucfp"))
    );
    for (profile, mode) in [
        ("cuda", "surface"),
        ("cuda-thumbnail", "surface"),
        ("cuda-fallback", "nal"),
    ] {
        let report = run(&format!("{profile}-{mode}"), profile, mode, false);
        assert_eq!(report["metrics"]["decoder_processes"], 1);
        assert_eq!(report["partial_videos"][0]["samples"], 8);
        assert_eq!(
            report["decoder"]["software_fallbacks"],
            serde_json::json!([])
        );
    }
    let truncated = run("truncated", "cuda", "truncated", false);
    assert_eq!(truncated["partial_videos"], serde_json::json!([]));
    assert!(
        truncated["issues"][0]["error"]
            .as_str()
            .unwrap()
            .contains("trailing bytes")
    );
    let failed = run("both", "cuda-fallback", "both", false);
    assert_eq!(failed["metrics"]["decoder_processes"], 2);
    assert_eq!(failed["videos"], serde_json::json!([]));
    let reason = failed["issues"][0]["error"].as_str().unwrap();
    assert!(reason.contains("No decoder surfaces left") && reason.contains("software failure"));
    let clean = run("hardware", "cuda-fallback", "good", true);
    assert_eq!(clean["metrics"]["fingerprint_samples"], 9);
    assert_eq!(clean["metrics"]["decoder_processes"], 1);
    let warm = run("strict", "cuda", "surface", true);
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["metrics"]["fingerprint_samples"], 9);
    assert_eq!(fs::read(source).unwrap(), b"unchanged");
}

#[test]
fn mixed_lanes_keep_content_groups_and_profile_caches_separate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shim = |name: &str, body: &str| {
        let path = root.join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\nset -eu\nif [ \"$1\" = -version ]; then echo fixture; exit 0; fi\n{body}"),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    shim("ffprobe", "echo 6");
    shim(
        "ffmpeg",
        r#"
case " $* " in
    *" -hwaccel cuda "*) profile=cuda ;;
    *" -hwaccel qsv "*) profile=qsv ;;
    *) profile=software ;;
esac
printf '%s\n' "$profile" >> "$CALLS"
if [ "$MODE" = qsv-failure ] && [ "$profile" = qsv ]; then
    echo "device unavailable" >&2
    exit 1
fi
# Non-flat, time-varying RGB grids exercise actual alignment evidence.
LC_ALL=C awk 'BEGIN {
    for (i=0;i<48;i++)
        for (y=0;y<64;y++)
            for (x=0;x<64;x++)
                printf "%c%c%c", (x*3+y*2+i*11)%256, (y*5+x+i*19)%256, (x*7+y*13+i*29)%256
}'
i=0
while [ "$i" -lt 48 ]; do
    echo "[showinfo] n: $i pts_time: $(printf '%d.%03d' "$((i / 8))" "$(((i % 8) * 125))")" >&2
    i=$((i + 1))
done
"#,
    );
    let inputs = [
        root.join("a.mp4"),
        root.join("b.mp4"),
        root.join("c.mp4"),
        root.join("d.mp4"),
    ];
    for (path, bytes) in inputs.iter().zip([b"first", b"first", b"third", b"other"]) {
        fs::write(path, bytes).unwrap();
    }
    let calls = root.join("calls");
    let cache = root.join("cache");
    let run = |label: &str, mode: &str, mixed: bool, cache_dir: Option<&std::path::Path>| {
        let report = root.join(format!("{label}.json"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_uncopy"));
        command
            .env("CALLS", &calls)
            .env("MODE", mode)
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .args([
                "find-excerpts",
                "--sampling",
                "dense",
                "--jobs",
                "4",
                "--decode-jobs",
                "1",
                "--no-progress",
                "--summary",
                "--hwaccel",
                if mixed { "cuda" } else { "software" },
            ]);
        if mixed {
            command.args(["--software-decode-jobs", "1", "--qsv-decode-jobs", "1"]);
        }
        if let Some(cache_dir) = cache_dir {
            command.arg("--cache-dir").arg(cache_dir);
        }
        let output = command
            .arg("--json-report")
            .arg(&report)
            .args(&inputs)
            .output()
            .unwrap();
        assert_eq!(
            output.status.success(),
            mode != "qsv-failure",
            "{label}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&fs::read(report).unwrap()).unwrap()
    };
    let cold = run("mixed-cold", "good", true, Some(&cache));
    assert_eq!(cold["metrics"]["jobs"], 4);
    assert_eq!(cold["metrics"]["decode_jobs"], 3);
    assert_eq!(cold["metrics"]["decoder_processes"], 3);
    assert!(!cold["matches"].as_array().unwrap().is_empty());
    assert_eq!(cold["decoder"]["hardware_requested"], "mixed");
    assert_eq!(cold["decoder"]["lanes"].as_array().unwrap().len(), 3);
    let assignments = cold["decoder"]["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 4);
    assert_eq!(assignments[0]["hardware_requested"], "cuda");
    assert_eq!(assignments[1]["hardware_requested"], "cuda");
    assert_eq!(assignments[2]["hardware_requested"], "software");
    assert_eq!(assignments[3]["hardware_requested"], "qsv");
    let mut observed = fs::read_to_string(&calls)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    observed.sort();
    assert_eq!(observed, ["cuda", "qsv", "software"]);

    let warm = run("mixed-warm", "good", true, Some(&cache));
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(
        warm["decoder"]["assignments"],
        cold["decoder"]["assignments"]
    );
    assert_eq!(warm["matches"], cold["matches"]);
    assert_eq!(warm["videos"], cold["videos"]);

    // Only the content previously assigned to software can reuse that
    // profile's entry. CUDA and QSV records must not leak into software.
    let software = run("software", "good", false, Some(&cache));
    assert_eq!(software["metrics"]["decoder_processes"], 2);
    assert_eq!(software["matches"], cold["matches"]);
    assert_eq!(software["videos"], cold["videos"]);

    let failed = run("mixed-failure", "qsv-failure", true, None);
    assert_eq!(failed["issues"].as_array().unwrap().len(), 1);
    assert_eq!(failed["videos"].as_array().unwrap().len(), 3);
    assert_eq!(
        failed["decoder"]["software_fallbacks"],
        serde_json::json!([])
    );

    // A failed lane must not publish a reusable fingerprint. Successful
    // sibling lanes are retained and only the failed group is recomputed.
    let recovery_cache = root.join("recovery-cache");
    let failed_cached = run(
        "mixed-cached-failure",
        "qsv-failure",
        true,
        Some(&recovery_cache),
    );
    assert_eq!(failed_cached["issues"].as_array().unwrap().len(), 1);
    let recovered = run("mixed-recovered", "good", true, Some(&recovery_cache));
    assert_eq!(recovered["metrics"]["decoder_processes"], 1);
    assert_eq!(recovered["videos"], cold["videos"]);
    assert_eq!(recovered["matches"], cold["matches"]);
}

#[test]
fn invalid_mixed_budgets_are_refused_before_scanning() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("input.mp4");
    fs::write(&source, b"not a video").unwrap();
    for args in [
        vec!["--software-decode-jobs", "1"],
        vec!["--hwaccel", "cuda-fallback", "--qsv-decode-jobs", "1"],
        vec![
            "--hwaccel",
            "cuda",
            "--decode-jobs",
            "32",
            "--qsv-decode-jobs",
            "1",
        ],
        vec![
            "--hwaccel",
            "cuda",
            "--software-decode-jobs",
            "1",
            "--fast-cache",
        ],
    ] {
        let destination = dir.path().join("report.json");
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .arg("find-excerpts")
            .args(args)
            .arg("--cache-dir")
            .arg(dir.path().join("cache"))
            .arg("--json-report")
            .arg(&destination)
            .arg(&source)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!destination.exists());
        assert!(String::from_utf8_lossy(&output.stderr).contains("uncopy:"));
    }
}
