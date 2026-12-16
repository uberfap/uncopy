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
fn cuda_planar_refuses_unsupported_inputs_and_isolates_cache_without_gpu() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let shim = |name: &str, body: &str| {
        let path = root.join(name);
        fs::write(&path, format!("#!/bin/sh\nset -eu\nif [ \"$1\" = -version ]; then echo fixture; exit 0; fi\n{body}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    shim(
        "ffprobe",
        r#"
case " $* " in
    *" stream=codec_name,pix_fmt:"*)
        case "$MODE" in
            unsupported) printf 'codec_name=mpeg4\npix_fmt=yuv420p\n' ;;
            rotated) printf 'codec_name=h264\npix_fmt=yuv420p\nside_data_type=Display Matrix\n' ;;
            *) printf 'codec_name=h264\npix_fmt=yuv420p\n' ;;
        esac ;;
    *) echo 2 ;;
esac
"#,
    );
    shim(
        "ffmpeg",
        r#"
if [ "$MODE" = unsupported ] || [ "$MODE" = rotated ]; then
    touch "$UNEXPECTED"
    exit 2
fi
case " $* " in
    *" -hwaccel cuda -hwaccel_output_format cuda "*)
        case " $* " in
            *"select="*"hwdownload,format=nv12,format=yuv420p,format=rgb24,scale=64:64:flags=area"*) ;;
            *) exit 2 ;;
        esac
        if [ "$MODE" = fail ]; then
            echo "[h264 @ 0xbeef] No decoder surfaces left" >&2
            exit 1
        fi ;;
    *)
        [ "$MODE" = reference ] ;;
esac
dd if=/dev/zero bs=12288 count=9 2>/dev/null
i=0
while [ "$i" -lt 9 ]; do
    echo "[showinfo] n: $i pts_time: 0.$i" >&2
    i=$((i + 1))
done
"#,
    );
    let source = root.join("source.mp4");
    let unexpected = root.join("unexpected");
    fs::write(&source, b"immutable fixture").unwrap();
    let cache = root.join("cache");
    let run = |label: &str, mode: &str, profile: &str, ok: bool| {
        let destination = root.join(format!("{label}.json"));
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .env("MODE", mode)
            .env("UNEXPECTED", &unexpected)
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .args([
                "find-excerpts",
                "--sampling",
                "dense",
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
    let ordinary = run("ordinary", "reference", "software", true);
    assert_eq!(ordinary["metrics"]["decoder_processes"], 1);
    for mode in ["unsupported", "rotated"] {
        let report = run(mode, mode, "cuda-planar", false);
        assert!(report["videos"].as_array().unwrap().is_empty());
        assert_eq!(
            report["decoder"]["software_fallbacks"],
            serde_json::json!([])
        );
        assert!(!unexpected.exists());
    }
    let failure = run("failure", "fail", "cuda-planar", false);
    assert!(failure["videos"].as_array().unwrap().is_empty());
    assert_eq!(
        failure["decoder"]["software_fallbacks"],
        serde_json::json!([])
    );
    let clean = run("clean", "good", "cuda-planar", true);
    assert_eq!(clean["decoder"]["hardware_requested"], "cuda-planar");
    assert_eq!(clean["metrics"]["decoder_processes"], 1);
    assert_eq!(clean["metrics"]["fingerprint_samples"], 9);
    assert_eq!(clean["videos"], ordinary["videos"]);
    let warm = run("warm", "fail", "cuda-planar", true);
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["videos"], clean["videos"]);
    assert_eq!(fs::read(source).unwrap(), b"immutable fixture");
}

#[test]
fn cuda_fixed_origin_restart_preserves_payload_and_warm_cache() {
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
    shim(
        "ffprobe",
        r#"
case " $* " in
    *" stream=codec_name,pix_fmt:"*) printf 'codec_name=h264\npix_fmt=yuv420p\n' ;;
    *) echo 2 ;;
esac
"#,
    );
    shim(
        "ffmpeg",
        r#"
case " $* " in
    *" -frames:v 1 -f null "*)
        echo '[showinfo] config in time_base: 1/1000, frame_rate: 30/1' >&2
        echo '[showinfo] n:0 pts:23 pts_time:0.023' >&2
        exit 0 ;;
    *" -hwaccel cuda "*"setpts=PTS-(23),"*)
        dd if=/dev/zero bs=12288 count=10 2>/dev/null
        echo '[showinfo] config in time_base: 1/1000' >&2
        echo '[showinfo] n:0 pts:0 pts_time:0' >&2
        echo '[showinfo] n:1 pts:125 pts_time:0.125' >&2
        echo '[showinfo] n:2 pts:250 pts_time:0.25' >&2
        echo '[showinfo] config in time_base: 1/1000' >&2
        echo '[showinfo] n:0 pts:280 pts_time:0.28' >&2
        echo '[showinfo] n:1 pts:375 pts_time:0.375' >&2
        echo '[showinfo] n:2 pts:500 pts_time:0.5' >&2
        echo '[showinfo] n:3 pts:625 pts_time:0.625' >&2
        echo '[showinfo] n:4 pts:750 pts_time:0.75' >&2
        echo '[showinfo] n:5 pts:875 pts_time:0.875' >&2
        echo '[showinfo] n:6 pts:1000 pts_time:1' >&2
        exit 0 ;;
    *" -hwaccel cuda "*)
        dd if=/dev/zero bs=12288 count=3 2>/dev/null
        echo '[showinfo] n:0 pts_time:0' >&2
        echo '[showinfo] n:1 pts_time:0.125' >&2
        echo '[showinfo] n:0 pts_time:0' >&2
        exit 0 ;;
esac
dd if=/dev/zero bs=12288 count=9 2>/dev/null
for row in '0 0' '1 0.125' '2 0.25' '3 0.375' '4 0.5' '5 0.625' '6 0.75' '7 0.875' '8 1'; do
    set -- $row
    echo "[showinfo] n:$1 pts_time:$2" >&2
done
"#,
    );
    let source = root.join("source.mp4");
    fs::write(&source, b"immutable fixture").unwrap();
    let run = |label: &str, profile: &str, cache: &std::path::Path| {
        let destination = root.join(format!("{label}.json"));
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .args([
                "find-excerpts",
                "--sampling",
                "dense",
                "--no-progress",
                "--summary",
                "--stream-grids",
                "--hwaccel",
                profile,
                "--cache-dir",
            ])
            .arg(cache)
            .arg("--json-report")
            .arg(&destination)
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{label}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&fs::read(destination).unwrap()).unwrap()
    };
    let software = root.join("software-cache");
    let cuda = root.join("cuda-cache");
    let reference = run("software", "software", &software);
    let repaired = run("cuda", "cuda-planar", &cuda);
    assert_eq!(reference["metrics"]["fingerprint_samples"], 9);
    assert_eq!(repaired["metrics"]["fingerprint_samples"], 9);
    assert_eq!(repaired["metrics"]["decoder_processes"], 3);
    assert_eq!(repaired["metrics"]["decoded_samples"], 14);
    assert_eq!(repaired["timeline_recovered"].as_array().unwrap().len(), 1);
    let payload = |cache: &std::path::Path| {
        let entries: Vec<_> = fs::read_dir(cache)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "ucfp"))
            .collect();
        assert_eq!(entries.len(), 1);
        let bytes = fs::read(&entries[0]).unwrap();
        bytes[40..bytes.len() - 32].to_vec()
    };
    assert_eq!(payload(&software), payload(&cuda));
    let warm = run("warm", "cuda-planar", &cuda);
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["metrics"]["fingerprint_samples"], 9);
    assert_eq!(warm["timeline_recovered"], repaired["timeline_recovered"]);
    assert_eq!(payload(&software), payload(&cuda));
}

#[test]
fn raw_checkpoint_restart_survives_process_termination_and_corruption() {
    use std::{
        path::{Path, PathBuf},
        process::Stdio,
        time::{Duration, Instant},
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source.mp4");
    fs::write(&source, b"immutable source bytes").unwrap();
    let shim = |name: &str, body: &str| {
        let path = root.join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\nset -eu\nif [ \"$1\" = -version ]; then echo fixture; exit 0; fi\n{body}"),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    shim(
        "ffprobe",
        r#"
case " $* " in
    *" stream=codec_name,"*)
        if [ "$MODE" = probe-failure ]; then
            echo "probe failure" >&2
            exit 1
        fi
        cat <<'EOF'
[STREAM]
codec_name=h264
r_frame_rate=24/1
avg_frame_rate=24/1
time_base=1/24
start_time=0.000000
duration=12.000000
duration_ts=288
nb_frames=288
[/STREAM]
[FORMAT]
format_name=mov,mp4,m4a,3gp,3g2,mj2
start_time=0.000000
duration=12.000000
[/FORMAT]
EOF
        ;;
    *) echo 12 ;;
esac
"#,
    );
    shim(
        "ffmpeg",
        r#"
start=
input_threads=
output_threads=
while [ "$#" -gt 0 ]; do
    if [ "$1" = -ss ]; then
        shift
        start=$1
    elif [ "$1" = -vf ]; then
        shift
        end=${1#*end=}
        end=${end%%,*}
    elif [ "$1" = -threads ]; then
        shift
        if [ -z "$input_threads" ]; then
            input_threads=$1
        else
            output_threads=$1
        fi
    fi
    shift
done
[ "$input_threads" = "$EXPECTED_THREADS" ]
[ "$output_threads" = 1 ]
case "$start" in
    0) count=40 ;;
    4) count=48 ;;
    9) count=24 ;;
    *) exit 2 ;;
esac
case "$MODE" in
    continuous-*)
        count=$(((end - start) * 8))
        if [ "$MODE" = continuous-stop ]; then
            [ "$start" = 0 ]
            count=80
        fi
        ;;
esac
if [ "$MODE" = stop ] && [ "$start" = 9 ]; then
    touch "$READY"
    # Bound orphan lifetime even if the test runner itself is interrupted.
    i=0
    while [ ! -f "$RELEASE" ] && [ "$i" -lt 100 ]; do
        sleep 0.1
        i=$((i + 1))
    done
    exit 1
fi
case "$MODE" in
    continuous-*)
        # The real showinfo filter emits timestamps alongside sampled frames.
        # An all-stdout-then-all-stderr shim can deadlock any bounded pipe,
        # so exercise live interleaved output rather than a file-spool mock.
        echo "[showinfo] config in time_base: 1/24, frame_rate: 24/1" >&2
        i=0
        while [ "$i" -lt "$count" ]; do
            if [ "$MODE" = continuous-mismatch ]; then
                yes x | head -c 12288
            else
                dd if=/dev/zero bs=12288 count=1 2>/dev/null
            fi
            bucket=$((start * 8 + i))
            time=$(printf '%d.%03d' "$((bucket / 8))" "$(((bucket % 8) * 125))")
            echo "[showinfo] n: $i pts: $((bucket * 3)) pts_time: $time" >&2
            i=$((i + 1))
        done
        ;;
    *)
        if [ "$MODE" = mismatch ] && [ "$start" = 4 ]; then
            yes x | head -c "$((count * 12288))"
        else
            dd if=/dev/zero bs=12288 count="$count" 2>/dev/null
        fi
        echo "[showinfo] config in time_base: 1/24, frame_rate: 24/1" >&2
        i=0
        while [ "$i" -lt "$count" ]; do
            bucket=$((start * 8 + i))
            time=$(printf '%d.%03d' "$((bucket / 8))" "$(((bucket % 8) * 125))")
            echo "[showinfo] n: $i pts: $((bucket * 3)) pts_time: $time" >&2
            i=$((i + 1))
        done
        ;;
esac
if [ "$MODE" = continuous-stop ]; then
    touch "$READY"
    i=0
    while [ ! -f "$RELEASE" ] && [ "$i" -lt 100 ]; do
        sleep 0.1
        i=$((i + 1))
    done
    exit 1
fi
"#,
    );
    let ready = root.join("ready");
    let release = root.join("release");
    let command = |cache: &Path, mode: &str, label: &str, batch: Option<u8>| {
        let destination = root.join(format!("{label}.json"));
        let threads = if label.contains("-threaded-") {
            "4"
        } else {
            "1"
        };
        let mut command = Command::new(env!("CARGO_BIN_EXE_uncopy"));
        command
            .env("EXPECTED_THREADS", threads)
            .env("MODE", mode)
            .env("READY", &ready)
            .env("RELEASE", &release)
            .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
            .args([
                "find-excerpts",
                "--sampling",
                "dense",
                "--jobs",
                "1",
                "--checkpoint-seconds",
                "5",
                "--no-progress",
                "--summary",
                "--cache-dir",
            ])
            .arg(cache)
            .arg("--json-report")
            .arg(&destination)
            .arg(&source);
        if let Some(batch) = batch {
            command
                .arg("--checkpoint-batch-windows")
                .arg(batch.to_string());
        }
        if label.starts_with("auto-") {
            command.args(["--checkpoint-auto-min-seconds", "10"]);
        }
        if label.starts_with("continuous-") {
            command.arg("--checkpoint-continuous");
        }
        command.args(["--decoder-threads", threads]);
        (command, destination)
    };
    let records = |cache: &Path| -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let directory = match fs::read_dir(cache.join("raw-checkpoints-v2")) {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return paths,
            Err(error) => panic!("{error}"),
        };
        for entry in directory {
            for file in fs::read_dir(entry.unwrap().path()).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_some_and(|ext| ext == "ucrg") {
                    paths.push(path);
                }
            }
        }
        paths.sort();
        paths
    };
    let interrupted = |cache: &Path, label: &str, batch: Option<u8>, expected: usize| {
        let _ = fs::remove_file(&ready);
        let _ = fs::remove_file(&release);
        let mode = if label.starts_with("continuous-") {
            "continuous-stop"
        } else {
            "stop"
        };
        let (mut command, destination) = command(cache, mode, label, batch);
        let mut child = command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while (!ready.exists() || records(cache).len() != expected)
            && start.elapsed() < Duration::from_secs(8)
            && child.try_wait().unwrap().is_none()
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        let reached = ready.exists() && records(cache).len() == expected;
        // Only terminate the child we own, never a PID inferred from a log.
        let _ = child.kill();
        fs::write(&release, b"exit").unwrap();
        child.wait().unwrap();
        assert!(reached, "scanner never reached its third window");
        assert!(!destination.exists());
        assert_eq!(records(cache).len(), expected);
        assert!(!fs::read_dir(cache).unwrap().any(|entry| {
            entry
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "ucfp")
        }));
    };
    let run = |cache: &Path, mode: &str, label: &str, success: bool, batch: Option<u8>| {
        let (mut command, destination) = command(cache, mode, label, batch);
        let output = command.output().unwrap();
        assert_eq!(
            output.status.success(),
            success,
            "{label}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&fs::read(destination).unwrap()).unwrap()
    };

    let cache = root.join("cache");
    interrupted(&cache, "aborted", None, 2);
    let resumed = run(&cache, "good", "resumed", true, None);
    assert_eq!(resumed["checkpoint"]["hits"], 2);
    assert_eq!(resumed["checkpoint"]["decodes"], 1);
    assert!(
        resumed["checkpoint"]["bytes_written"].as_u64().unwrap()
            < resumed["checkpoint"]["unpacked_bytes"].as_u64().unwrap()
    );
    assert_eq!(resumed["metrics"]["decoder_processes"], 1);
    assert_eq!(resumed["metrics"]["fingerprint_samples"], 96);
    assert_eq!(resumed["videos"].as_array().unwrap().len(), 1);
    assert!(records(&cache).is_empty());
    let warm = run(&cache, "good", "warm", true, Some(4));
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["videos"], resumed["videos"]);

    let damaged = root.join("damaged");
    interrupted(&damaged, "aborted-damaged", None, 2);
    fs::write(&records(&damaged)[0], b"truncated").unwrap();
    let repaired = run(&damaged, "good", "repaired", true, None);
    assert_eq!(repaired["checkpoint"]["hits"], 1);
    assert_eq!(repaired["checkpoint"]["decodes"], 2);
    assert_eq!(repaired["videos"], resumed["videos"]);

    let mismatch = root.join("mismatch");
    let failed = run(&mismatch, "mismatch", "overlap-failed", false, None);
    assert_eq!(failed["videos"], serde_json::json!([]));
    assert_eq!(failed["checkpoint"]["writes"], 1);
    assert!(
        failed["issues"][0]["error"]
            .as_str()
            .unwrap()
            .contains("overlap")
    );
    assert_eq!(records(&mismatch).len(), 1);

    // A verified group of two survives termination. A group of three is
    // still pending when the third decoder starts, so none may be reused.
    let pair = root.join("pair-batch");
    interrupted(&pair, "aborted-pair", Some(2), 2);
    let restored = run(&pair, "good", "restored-pair", true, Some(2));
    assert_eq!(restored["checkpoint"]["hits"], 2);
    assert_eq!(restored["checkpoint"]["verification_batches"], 1);

    let triple = root.join("triple-batch");
    interrupted(&triple, "aborted-triple", Some(3), 0);
    let restored = run(&triple, "good", "restored-triple", true, Some(3));
    assert_eq!(restored["checkpoint"]["hits"], 0);
    assert_eq!(restored["checkpoint"]["decodes"], 3);
    assert_eq!(restored["checkpoint"]["writes"], 3);
    assert_eq!(restored["checkpoint"]["verification_batches"], 1);
    assert_eq!(restored["videos"], resumed["videos"]);

    let mismatch_batch = root.join("mismatch-batch");
    let failed = run(
        &mismatch_batch,
        "mismatch",
        "batched-overlap",
        false,
        Some(3),
    );
    assert_eq!(failed["checkpoint"]["writes"], 0);
    assert!(records(&mismatch_batch).is_empty());
    let auto_probe = root.join("auto-probe");
    let failed = run(
        &auto_probe,
        "probe-failure",
        "auto-probe-failure",
        false,
        None,
    );
    assert_eq!(failed["metrics"]["decoder_processes"], 0);
    assert_eq!(
        failed["decoder"]["checkpoint_sequential"],
        serde_json::json!([])
    );
    // A verified, content-addressed completed checkpoint can be loaded
    // without probing admission again. Corruption must restore that guard.
    let auto_warm = root.join("auto-warm");
    let prime = run(&auto_warm, "good", "auto-prime", true, None);
    assert_eq!(prime["metrics"]["decoder_processes"], 3);
    let warm = run(&auto_warm, "probe-failure", "auto-cached", true, None);
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["videos"], prime["videos"]);
    assert_eq!(
        warm["decoder"]["checkpoint_sequential"],
        serde_json::json!([])
    );
    let entry = fs::read_dir(&auto_warm)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ucfp"))
        .unwrap();
    fs::write(entry, b"corrupt completed fingerprint").unwrap();
    let failed = run(&auto_warm, "probe-failure", "auto-corrupt", false, None);
    assert_eq!(failed["metrics"]["decoder_processes"], 0);
    assert_eq!(failed["videos"], serde_json::json!([]));
    assert_eq!(
        failed["decoder"]["checkpoint_sequential"],
        serde_json::json!([])
    );
    let auto_overlap = root.join("auto-overlap");
    let failed = run(
        &auto_overlap,
        "mismatch",
        "auto-overlap-failure",
        false,
        None,
    );
    assert_eq!(failed["metrics"]["decoder_processes"], 2);
    assert_eq!(failed["videos"], serde_json::json!([]));
    assert_eq!(
        failed["decoder"]["checkpoint_sequential"],
        serde_json::json!([])
    );
    let continuous = root.join("continuous");
    interrupted(&continuous, "continuous-aborted", None, 2);
    let restored = run(
        &continuous,
        "continuous-good",
        "continuous-resumed",
        true,
        None,
    );
    assert_eq!(restored["decoder"]["checkpoint_continuous"], true);
    assert_eq!(restored["checkpoint"]["hits"], 2);
    assert_eq!(restored["checkpoint"]["decodes"], 1);
    assert_eq!(restored["metrics"]["decoder_processes"], 1);
    assert_eq!(restored["metrics"]["decoded_samples"], 24);
    assert_eq!(restored["videos"], resumed["videos"]);

    let continuous_fresh = root.join("continuous-fresh");
    let fresh = run(
        &continuous_fresh,
        "continuous-good",
        "continuous-fresh",
        true,
        Some(3),
    );
    assert_eq!(fresh["metrics"]["decoder_processes"], 1);
    assert_eq!(fresh["metrics"]["decoded_samples"], 96);
    assert_eq!(fresh["checkpoint"]["decodes"], 3);
    assert_eq!(fresh["checkpoint"]["verification_batches"], 1);
    assert_eq!(fresh["videos"], resumed["videos"]);
    let warm = run(
        &continuous_fresh,
        "continuous-good",
        "continuous-warm",
        true,
        None,
    );
    assert_eq!(warm["metrics"]["decoder_processes"], 0);

    let continuous_damaged = root.join("continuous-damaged");
    interrupted(&continuous_damaged, "continuous-aborted-damaged", None, 2);
    fs::write(&records(&continuous_damaged)[0], b"truncated").unwrap();
    // The first window has no left neighbor. Only the saved right
    // boundary can detect a decoder returning different pixels here.
    let failed = run(
        &continuous_damaged,
        "continuous-mismatch",
        "continuous-right-mismatch",
        false,
        None,
    );
    assert_eq!(failed["videos"], serde_json::json!([]));
    assert_eq!(failed["checkpoint"]["writes"], 0);
    assert!(
        failed["issues"][0]["error"]
            .as_str()
            .unwrap()
            .contains("saved suffix")
    );
    assert_eq!(records(&continuous_damaged).len(), 2);
    let repaired = run(
        &continuous_damaged,
        "continuous-good",
        "continuous-repaired",
        true,
        None,
    );
    assert_eq!(repaired["checkpoint"]["hits"], 1);
    assert_eq!(repaired["checkpoint"]["decodes"], 2);
    assert_eq!(repaired["metrics"]["decoder_processes"], 2);
    assert_eq!(repaired["metrics"]["decoded_samples"], 40 + 24);
    assert_eq!(repaired["videos"], resumed["videos"]);

    let continuous_mismatch = root.join("continuous-mismatch");
    interrupted(&continuous_mismatch, "continuous-aborted-mismatch", None, 2);
    let failed = run(
        &continuous_mismatch,
        "continuous-mismatch",
        "continuous-failed",
        false,
        None,
    );
    assert_eq!(failed["videos"], serde_json::json!([]));
    assert_eq!(failed["checkpoint"]["writes"], 0);
    assert!(
        failed["issues"][0]["error"]
            .as_str()
            .unwrap()
            .contains("overlap")
    );
    // Interrupted four-thread sessions must resume only under the same
    // profile. The one-thread scan cannot consume their checkpoint files.
    let threaded = root.join("threaded");
    interrupted(&threaded, "continuous-threaded-aborted", None, 2);
    let separate = run(
        &threaded,
        "continuous-good",
        "continuous-reference-fresh",
        true,
        Some(3),
    );
    assert_eq!(separate["checkpoint"]["hits"], 0);
    assert_eq!(separate["checkpoint"]["decodes"], 3);
    assert_eq!(records(&threaded).len(), 2);
    let restored = run(
        &threaded,
        "continuous-good",
        "continuous-threaded-resumed",
        true,
        None,
    );
    assert_eq!(restored["decoder"]["decoder_threads"], 4);
    assert_eq!(restored["checkpoint"]["hits"], 2);
    assert_eq!(restored["checkpoint"]["decodes"], 1);
    assert_eq!(restored["metrics"]["decoded_samples"], 24);
    assert_eq!(restored["videos"], resumed["videos"]);
    assert!(records(&threaded).is_empty());
    let warm = run(
        &threaded,
        "continuous-good",
        "continuous-threaded-warm",
        true,
        Some(3),
    );
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["videos"], restored["videos"]);
    assert_eq!(fs::read(source).unwrap(), b"immutable source bytes");
}

#[test]
fn checkpoint_options_refuse_incompatible_scans_before_report_creation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source.mp4");
    let report = root.join("report.json");
    let cache = root.join("cache");
    fs::write(&source, b"not a video").unwrap();
    for flags in [
        vec!["--fast-cache"],
        vec!["--hwaccel", "cuda"],
        vec!["--recover-partial"],
        vec!["--stream-grids"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .args(["find-excerpts", "--checkpoint-seconds", "5"])
            .args(flags)
            .arg("--cache-dir")
            .arg(&cache)
            .arg("--json-report")
            .arg(&report)
            .arg(&source)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!report.exists());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--checkpoint-seconds",
            "5",
            "--json-report",
        ])
        .arg(&report)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!report.exists());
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
    shim(
        "ffprobe",
        r#"
case " $* " in
    *" stream=codec_name,pix_fmt"*)
        for arg do :; done
        case "$MODE:$arg" in
            unsupported:*/a.mp4|unsupported:*/b.mp4|unsupported-no-software:*/a.mp4|unsupported-no-software:*/b.mp4)
                printf 'codec_name=mpeg4\npix_fmt=yuv420p\n' ;;
            warm-no-admission:*|probe-failure:*/a.mp4)
                echo 'metadata probe failed' >&2
                exit 1 ;;
            *) printf 'codec_name=h264\npix_fmt=yuv420p\n' ;;
        esac ;;
    *) echo 6 ;;
esac
"#,
    );
    shim(
        "ffmpeg",
        r#"
case " $* " in
    *" -hwaccel cuda "*) profile=cuda ;;
    *" -hwaccel qsv "*) profile=qsv ;;
    *) profile=software ;;
esac
case " $* " in
    *" -threads 4 "*) [ "$profile" = software ] ;;
    *) [ "$profile" != software ] ;;
esac
case "$profile" in
    cuda|qsv)
        case " $* " in
            *"select="*"hwdownload,format=nv12,format=yuv420p,format=rgb24,scale=64:64:flags=area"*) ;;
            *) exit 2 ;;
        esac ;;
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
                if mixed { "cuda-planar" } else { "software" },
            ]);
        if mixed {
            command.args(["--qsv-decode-jobs", "1"]);
            if mode == "weighted" {
                command.args(["--decode-lane-weights", "1,2,1"]);
            }
            if mode != "unsupported-no-software" {
                command.args([
                    "--software-decode-jobs",
                    "1",
                    "--software-decode-threads",
                    "4",
                ]);
            }
        } else {
            command.args(["--decoder-threads", "4"]);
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
            !matches!(
                mode,
                "qsv-failure" | "probe-failure" | "unsupported-no-software"
            ),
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
    assert_eq!(cold["decoder"]["admission_probes"], 3);
    let work = cold["decoder"]["lane_work"].as_array().unwrap();
    assert_eq!(work.len(), 3);
    for lane in work {
        assert_eq!(lane["fresh_attempts"], 1);
        assert_eq!(lane["completed_sources"], 1);
        assert_eq!(lane["completed_source_seconds"], 6.0);
        assert!(lane["completed_worker_seconds"].as_f64().unwrap() > 0.0);
    }
    assert_eq!(work[0]["cache_hits"], 1);
    assert_eq!(work[1]["cache_hits"], 0);
    assert_eq!(work[2]["cache_hits"], 0);
    assert_eq!(cold["decoder"]["software_only"], serde_json::json!([]));
    assert!(!cold["matches"].as_array().unwrap().is_empty());
    assert_eq!(cold["decoder"]["hardware_requested"], "mixed");
    assert_eq!(cold["decoder"]["lanes"].as_array().unwrap().len(), 3);
    let assignments = cold["decoder"]["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 4);
    assert_eq!(assignments[0]["hardware_requested"], "cuda-planar");
    assert_eq!(assignments[1]["hardware_requested"], "cuda-planar");
    assert_eq!(assignments[2]["hardware_requested"], "software");
    assert_eq!(assignments[3]["hardware_requested"], "qsv");
    assert_eq!(assignments[0]["decoder_threads"], 1);
    assert_eq!(assignments[2]["decoder_threads"], 4);
    assert_eq!(assignments[3]["decoder_threads"], 1);
    let mut observed = fs::read_to_string(&calls)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    observed.sort();
    assert_eq!(observed, ["cuda", "qsv", "software"]);

    let warm = run("mixed-warm", "warm-no-admission", true, Some(&cache));
    assert_eq!(warm["decoder"]["admission_probes"], 0);
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    let warm_work = warm["decoder"]["lane_work"].as_array().unwrap();
    for lane in warm_work {
        assert_eq!(lane["fresh_attempts"], 0);
        assert_eq!(lane["completed_sources"], 0);
        assert_eq!(lane["completed_source_seconds"], 0.0);
        assert_eq!(lane["completed_worker_seconds"], 0.0);
    }
    assert_eq!(warm_work[0]["cache_hits"], 2);
    assert_eq!(warm_work[1]["cache_hits"], 1);
    assert_eq!(warm_work[2]["cache_hits"], 1);
    assert_eq!(
        warm["decoder"]["assignments"],
        cold["decoder"]["assignments"]
    );
    assert_eq!(warm["matches"], cold["matches"]);
    assert_eq!(warm["videos"], cold["videos"]);

    // A corrupt decision must be reprobed, even with completed fingerprints.
    let admission_dir = cache.join("planar-admission-v1");
    let entries: Vec<_> = fs::read_dir(&admission_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(entries.len(), 3);
    fs::write(&entries[0], b"corrupt").unwrap();
    let repaired = run("mixed-repaired", "good", true, Some(&cache));
    assert_eq!(repaired["decoder"]["admission_probes"], 1);
    assert_eq!(repaired["metrics"]["decoder_processes"], 0);
    assert_eq!(
        repaired["decoder"]["assignments"],
        cold["decoder"]["assignments"]
    );
    assert_eq!(repaired["matches"], cold["matches"]);

    // Only the content previously assigned to software can reuse that
    // profile's entry. CUDA and QSV records must not leak into software.
    let software = run("software", "good", false, Some(&cache));
    assert_eq!(software["metrics"]["decoder_processes"], 2);
    assert_eq!(software["matches"], cold["matches"]);
    assert_eq!(software["videos"], cold["videos"]);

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
    assert_eq!(failed_cached["videos"].as_array().unwrap().len(), 3);
    assert_eq!(
        failed_cached["decoder"]["software_fallbacks"],
        serde_json::json!([])
    );
    let recovered = run("mixed-recovered", "good", true, Some(&recovery_cache));
    assert_eq!(recovered["metrics"]["decoder_processes"], 1);
    assert_eq!(recovered["videos"], cold["videos"]);
    assert_eq!(recovered["matches"], cold["matches"]);

    // Reserve the byte-identical unsupported group for software before
    // distributing the two eligible groups. Do not retry a GPU failure.
    let restricted_cache = root.join("restricted-cache");
    let restricted = run("restricted", "unsupported", true, Some(&restricted_cache));
    assert_eq!(restricted["decoder"]["admission_probes"], 3);
    assert_eq!(restricted["metrics"]["decoder_processes"], 3);
    let assignments = restricted["decoder"]["assignments"].as_array().unwrap();
    assert_eq!(assignments[0]["hardware_requested"], "software");
    assert_eq!(assignments[1]["hardware_requested"], "software");
    assert_eq!(assignments[2]["hardware_requested"], "cuda-planar");
    assert_eq!(assignments[3]["hardware_requested"], "qsv");
    let software_only = restricted["decoder"]["software_only"].as_array().unwrap();
    assert_eq!(software_only.len(), 2);
    assert_eq!(software_only[0]["path"], assignments[0]["path"]);
    assert_eq!(software_only[1]["path"], assignments[1]["path"]);
    assert_eq!(software_only[0]["reason"], "unsupported_planar_metadata");
    assert_eq!(restricted["matches"], cold["matches"]);
    let warm = run(
        "restricted-warm",
        "unsupported",
        true,
        Some(&restricted_cache),
    );
    assert_eq!(warm["metrics"]["decoder_processes"], 0);
    assert_eq!(warm["decoder"]["admission_probes"], 0);
    assert_eq!(
        warm["decoder"]["assignments"],
        restricted["decoder"]["assignments"]
    );
    assert_eq!(
        warm["decoder"]["software_only"],
        restricted["decoder"]["software_only"]
    );

    let unavailable = run(
        "no-software",
        "unsupported-no-software",
        true,
        Some(&root.join("no-software-cache")),
    );
    assert_eq!(unavailable["issues"].as_array().unwrap().len(), 2);
    assert_eq!(unavailable["videos"].as_array().unwrap().len(), 2);
    assert_eq!(unavailable["metrics"]["decoder_processes"], 2);
    assert_eq!(
        unavailable["decoder"]["assignments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let failed_probe = run(
        "failed-probe",
        "probe-failure",
        true,
        Some(&root.join("failed-probe-cache")),
    );
    assert_eq!(failed_probe["issues"].as_array().unwrap().len(), 2);
    assert_eq!(failed_probe["videos"].as_array().unwrap().len(), 2);
    assert_eq!(failed_probe["metrics"]["decoder_processes"], 2);
    assert_eq!(
        failed_probe["decoder"]["software_only"],
        serde_json::json!([])
    );
    // Transient probe errors are never memoized. Retry only the failed group.
    let retried = run(
        "retried-probe",
        "good",
        true,
        Some(&root.join("failed-probe-cache")),
    );
    assert_eq!(retried["decoder"]["admission_probes"], 1);
    assert_eq!(retried["matches"], cold["matches"]);

    // Unequal weights can leave a configured lane idle. Preserve evidence
    // and repeat exactly the same profile assignments on the warm pass.
    let weighted_cache = root.join("weighted-cache");
    let weighted = run("weighted-cold", "weighted", true, Some(&weighted_cache));
    assert_eq!(
        weighted["decoder"]["lane_weights"],
        serde_json::json!([1, 2, 1])
    );
    let assignments = weighted["decoder"]["assignments"].as_array().unwrap();
    assert_eq!(assignments[0]["hardware_requested"], "software");
    assert_eq!(assignments[1]["hardware_requested"], "software");
    assert_eq!(assignments[2]["hardware_requested"], "cuda-planar");
    assert_eq!(assignments[3]["hardware_requested"], "software");
    assert_eq!(weighted["metrics"]["decoder_processes"], 3);
    assert_eq!(weighted["matches"], cold["matches"]);
    let weighted_warm = run("weighted-warm", "weighted", true, Some(&weighted_cache));
    assert_eq!(weighted_warm["decoder"]["admission_probes"], 0);
    assert_eq!(weighted_warm["metrics"]["decoder_processes"], 0);
    assert_eq!(
        weighted_warm["decoder"]["assignments"],
        weighted["decoder"]["assignments"]
    );
    assert_eq!(weighted_warm["matches"], weighted["matches"]);

    // Even a same-length content change invalidates the admission key.
    fs::write(&inputs[3], b"newer").unwrap();
    let changed = run("changed-content", "good", true, Some(&cache));
    assert_eq!(changed["decoder"]["admission_probes"], 1);
}

#[test]
fn invalid_mixed_budgets_are_refused_before_scanning() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("input.mp4");
    fs::write(&source, b"not a video").unwrap();
    let cases = [
        vec!["--software-decode-jobs", "1"],
        vec!["--hwaccel", "cuda-fallback", "--qsv-decode-jobs", "1"],
        vec![
            "--hwaccel",
            "cuda-planar",
            "--decode-jobs",
            "32",
            "--qsv-decode-jobs",
            "1",
        ],
        vec![
            "--hwaccel",
            "cuda-planar",
            "--software-decode-jobs",
            "1",
            "--fast-cache",
        ],
        vec![
            "--hwaccel",
            "cuda-planar",
            "--software-decode-jobs",
            "1",
            "--checkpoint-seconds",
            "5",
        ],
        vec!["--software-decode-threads", "4"],
        vec!["--decode-lane-weights", "1,2,1"],
        vec![
            "--hwaccel",
            "cuda-planar",
            "--software-decode-jobs",
            "1",
            "--recover-partial",
        ],
    ];
    for args in cases {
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
    let destination = dir.path().join("uncached.json");
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--hwaccel",
            "cuda-planar",
            "--software-decode-jobs",
            "1",
            "--json-report",
        ])
        .arg(&destination)
        .arg(&source)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!destination.exists());
}
