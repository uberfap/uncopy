//! Generated-only cost and parity experiment. No production lookup path,
//! persistent directory, external media, or reusable cross-source mapping.
use super::*;
use std::time::Instant;

const NAMES: [&str; 8] = [
    "source.mp4",
    "audio.mp4",
    "audio2.mp4",
    "audio3.mp4",
    "rotated.mp4",
    "shifted.mp4",
    "remux.mkv",
    "other.mp4",
];

fn fixture_tool(root: &Path, script: &str) -> Vec<u8> {
    let output = Command::new("python3")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools"))
        .args(["-c", script])
        .arg(root)
        .args(NAMES)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "generated stream control failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn scan(files: &[PathBuf], cache: &Path) -> ExcerptReport {
    let report = scan_excerpts_cached(
        files,
        ExcerptOptions {
            sampling: ExcerptSampling::Dense,
            ..Default::default()
        },
        cache,
    );
    assert!(report.issues.is_empty() && report.partial_videos.is_empty());
    assert!(report.software_fallbacks.is_empty() && report.timeline_recovered.is_empty());
    assert!(report.cache.as_ref().unwrap().warnings.is_empty());
    assert_eq!(report.source_blake3.len(), files.len());
    assert!(!report.matches.is_empty());
    report
}

#[test]
#[ignore = "requires repository tools, Python and FFmpeg on Linux"]
fn generated_stream_reuse_matches_every_source_entry_and_alignment() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fixture_tool(
        root,
        r#"
from pathlib import Path
import sys
from decoder_stream_screen import generated_files, encode
root = Path(sys.argv[1])
source = generated_files(root, 36, "1280:720")[0]
for i in [2, 3]:
    encode(root / f"audio{i}.mp4", "-i", source, "-f", "lavfi", "-i",
           f"sine=frequency={375*i}:duration=36", "-map", "0:v:0",
           "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac")
"#,
    );
    let files = NAMES.map(|name| root.join(name));
    let baseline_dir = root.join("exhaustive");
    let started = Instant::now();
    let baseline = scan(&files, &baseline_dir);
    let baseline_time = started.elapsed();
    assert_eq!(baseline.metrics.decoder_processes, files.len());

    let started = Instant::now();
    let cache_dir = root.join("scratch");
    let store = Store::open(&cache_dir, DecodeOptions::default()).unwrap();
    let mut stats = FingerprintCacheStats::default();
    let before = files.each_ref().map(|path| content_identity(path).unwrap());
    // Require the real screen to admit only the planted audio variants. A miss,
    // a rotation/time shift collision or an extra proposal fails this test.
    let screen = Instant::now();
    let proposals = fixture_tool(
        root,
        r#"
from pathlib import Path
import sys
from decoder_stream_screen import screen
paths = [Path(sys.argv[1]) / name for name in sys.argv[2:]]
_, groups = screen(paths)
for group in groups:
    print(*sorted(paths.index(path) for path, _ in group))
"#,
    );
    let screening_time = screen.elapsed();
    assert_eq!(proposals, b"0 1 2 3\n");
    let source = &files[0];
    let duration = checked_duration(source, before[0], &mut stats).unwrap();
    // Equal video proposals do not collapse source identity or audio evidence.
    let distinct: HashSet<_> = before.iter().map(|id| id.hash_key()).collect();
    assert_eq!(distinct.len(), files.len());

    // One ordinary cold decode followed by an isolated test-only alias.
    // Read through the checksummed reader. Each entry keeps its own key.
    let stage = Stage::new("Generated reuse", 1, None);
    let decoded = store
        .get_or_decode(
            source,
            (before[0], false),
            duration,
            DENSE_HZ,
            &mut stats,
            &DecodeContext {
                options: DecodeOptions::default(),
                stage: &stage,
            },
        )
        .unwrap();
    assert!(decoded.partial.is_none() && !decoded.timeline_recovered && !decoded.software_fallback);
    assert_eq!(stage.decode_work().1, 1);
    let key = |id: ContentIdentity| store.key(id.hash, DENSE_HZ);
    let name = |id: ContentIdentity| format!("{}.ucfp", key(id).to_hex());
    for i in 1..4 {
        let variant = &files[i];
        let id = before[i];
        assert_eq!(checked_duration(variant, id, &mut stats).unwrap(), duration);
        let clips = read_entry(
            &cache_dir.join(name(before[0])),
            key(before[0]),
            variant,
            duration,
            DENSE_HZ,
        )
        .unwrap();
        assert!(content_identity(source).unwrap() == before[0]);
        assert!(content_identity(variant).unwrap() == id);
        write_entry(
            &cache_dir,
            &cache_dir.join(name(id)),
            key(id),
            DENSE_HZ,
            &clips,
        )
        .unwrap();
        store.record(variant, id, duration, &mut stats);
    }
    assert!(stats.warnings.is_empty());

    let candidate = scan(&files, &cache_dir);
    let candidate_time = started.elapsed();
    let launches = stage.decode_work().1 + candidate.metrics.decoder_processes;
    let samples = stage.decode_work().2 + candidate.metrics.decoded_samples;
    assert_eq!(launches, files.len() - 3);
    assert_eq!(
        baseline.metrics.decoded_samples - samples,
        3 * 36 * DENSE_HZ as usize
    );
    assert_eq!(candidate.cache.as_ref().unwrap().hits, 4);
    assert_eq!(candidate.matches, baseline.matches);
    assert_eq!(candidate.video_durations, baseline.video_durations);
    assert!(candidate.source_blake3 == baseline.source_blake3);
    assert_eq!(candidate.suppressed_lookups, baseline.suppressed_lookups);
    assert_eq!(
        candidate.suppressed_rate_groups,
        baseline.suppressed_rate_groups
    );
    assert_eq!(
        candidate.metrics.fingerprint_samples,
        baseline.metrics.fingerprint_samples
    );
    for (path, id) in files.iter().zip(before) {
        assert!(content_identity(path).unwrap() == id);
        // Includes key, cadence, duration, regions, exact timestamp bits,
        // every thumbnail and checksum. A permuted multiset is insufficient.
        assert!(
            fs::read(baseline_dir.join(name(id))).unwrap()
                == fs::read(cache_dir.join(name(id))).unwrap()
        );
    }
    let warm = scan(&files, &cache_dir);
    assert_eq!(warm.metrics.decoder_processes, 0);
    assert_eq!(warm.matches, baseline.matches);
    println!(
        "Generated stream reuse: decoders {} -> {launches}, samples {} -> {samples}, matches {}, exhaustive {baseline_time:.3?}, candidate {candidate_time:.3?}, screen {screening_time:.3?}",
        baseline.metrics.decoder_processes,
        baseline.metrics.decoded_samples,
        baseline.matches.len()
    );
}
