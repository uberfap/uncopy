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
