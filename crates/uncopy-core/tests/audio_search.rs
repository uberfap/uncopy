//! Generated acoustic controls; no private media or downloaded recordings.
use std::{fs::File, io::Write, path::Path, process::Command};
use uncopy_core::scan_audio_intervals;

fn wav(path: &Path, seed: u32, silent: bool) {
    let count = 8000_u32 * 12;
    let mut file = File::create(path).unwrap();
    file.write_all(b"RIFF").unwrap();
    file.write_all(&(36 + count * 2).to_le_bytes()).unwrap();
    file.write_all(b"WAVEfmt ").unwrap();
    file.write_all(&16_u32.to_le_bytes()).unwrap();
    file.write_all(&1_u16.to_le_bytes()).unwrap();
    file.write_all(&1_u16.to_le_bytes()).unwrap();
    file.write_all(&8000_u32.to_le_bytes()).unwrap();
    file.write_all(&16000_u32.to_le_bytes()).unwrap();
    file.write_all(&2_u16.to_le_bytes()).unwrap();
    file.write_all(&16_u16.to_le_bytes()).unwrap();
    file.write_all(b"data").unwrap();
    file.write_all(&(count * 2).to_le_bytes()).unwrap();
    let mut state = seed;
    let mut frequencies = [0.0; 3];
    for i in 0..count {
        if i % 2000 == 0 {
            for f in &mut frequencies {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                *f = 200.0 + f64::from((state >> 16) % 140) * 15.625;
            }
        }
        let t = f64::from(i) / 8000.0;
        let signal = if silent {
            0.0
        } else {
            frequencies
                .iter()
                .zip([9000.0, 6500.0, 4000.0])
                .map(|(f, a)| (std::f64::consts::TAU * f * t).sin() * a)
                .sum()
        };
        file.write_all(&(signal as i16).to_le_bytes()).unwrap();
    }
}

#[test]
#[ignore = "requires FFmpeg with AAC encoder"]
fn acoustic_excerpt_survives_lossy_encoding_and_gain_change() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("a-source.wav");
    let excerpt = dir.path().join("b-excerpt.m4a");
    let unrelated = dir.path().join("c-unrelated.wav");
    let silence = dir.path().join("d-silence.wav");
    wav(&source, 42, false);
    wav(&unrelated, 733, false);
    wav(&silence, 1, true);
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-ss", "2.373", "-i"])
        .arg(&source)
        .args([
            "-t",
            "5.5",
            "-af",
            "volume=0.4",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
        ])
        .arg(&excerpt)
        .status()
        .unwrap();
    assert!(status.success());
    let report = scan_audio_intervals([dir.path()]);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(report.decoded_files, 4);
    assert!(
        report
            .matches
            .iter()
            .any(|m| m.left.ends_with("a-source.wav")
                && m.right.ends_with("b-excerpt.m4a")
                && (m.left_start_seconds - m.right_start_seconds - 2.373).abs() < 0.15
                && m.duration_seconds >= 3.5),
        "{:?}",
        report.matches
    );
    assert!(
        report
            .matches
            .iter()
            .all(|m| m.left.ends_with("a-source.wav") && m.right.ends_with("b-excerpt.m4a")),
        "{:?}",
        report.matches
    );
}

// Exact grid-aligned cuts establish a short-interval baseline without making
// the codec or sub-hop alignment sensitivity part of this assertion.
#[test]
#[ignore = "requires FFmpeg"]
fn short_pcm_excerpts_survive_stereo_resampling() {
    for (duration, minimum) in [("1.536", 1.15), ("3.072", 2.5)] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a-source.wav");
        let excerpt = dir.path().join("b-short.wav");
        let unrelated = dir.path().join("c-unrelated.wav");
        wav(&source, 42, false);
        wav(&unrelated, 733, false);
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-ss", "2.560", "-i"])
            .arg(&source)
            .args([
                "-t",
                duration,
                "-af",
                "volume=0.25",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&excerpt)
            .status()
            .unwrap();
        assert!(status.success());
        let report = scan_audio_intervals([dir.path()]);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert_eq!(report.decoded_files, 3);
        assert!(
            report.matches.iter().any(|m| {
                m.left.ends_with("a-source.wav")
                    && m.right.ends_with("b-short.wav")
                    && (m.left_start_seconds - m.right_start_seconds - 2.560).abs() < 0.10
                    && m.duration_seconds >= minimum
            }),
            "duration {duration}: {:?}",
            report.matches
        );
        assert!(
            report
                .matches
                .iter()
                .all(|m| m.left.ends_with("a-source.wav") && m.right.ends_with("b-short.wav")),
            "{:?}",
            report.matches
        );
    }
}

#[test]
#[ignore = "requires FFmpeg"]
fn failed_decode_is_reported_without_discarding_other_matches() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("a-source.wav");
    let copy = dir.path().join("b-copy.wav");
    let corrupt = dir.path().join("c-corrupt.wav");
    wav(&source, 42, false);
    std::fs::copy(&source, &copy).unwrap();
    std::fs::write(&corrupt, b"not a wave file").unwrap();
    let report = scan_audio_intervals([dir.path()]);
    assert_eq!(report.decoded_files, 2);
    assert_eq!(report.issues.len(), 1);
    assert!(report.issues[0].path.ends_with("c-corrupt.wav"));
    assert!(
        report.matches.iter().any(|m| {
            m.left.ends_with("a-source.wav")
                && m.right.ends_with("b-copy.wav")
                && m.duration_seconds >= 10.0
                && (m.left_start_seconds - m.right_start_seconds).abs() < 0.064
        }),
        "{:?}",
        report.matches
    );
}

#[test]
#[ignore = "requires FFmpeg"]
fn acoustic_cache_reuses_content_and_rejects_corruption() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("media");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&media).unwrap();
    let source = media.join("a.wav");
    let copy = media.join("b.wav");
    wav(&source, 42, false);
    std::fs::copy(&source, &copy).unwrap();
    let cold = uncopy_core::scan_audio_intervals_cached([&media], &cache);
    assert!(cold.issues.is_empty(), "{:?}", cold.issues);
    assert_eq!(
        (cold.cache.misses, cold.cache.hits, cold.cache.writes),
        (1, 1, 1)
    );
    let warm = uncopy_core::scan_audio_intervals_cached([&media], &cache);
    assert!(warm.issues.is_empty(), "{:?}", warm.issues);
    assert_eq!((warm.cache.hits, warm.cache.decode_attempts), (2, 0));
    assert!(!cold.matches.is_empty());
    assert_eq!(format!("{:?}", cold.matches), format!("{:?}", warm.matches));
    let entry = std::fs::read_dir(&cache)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&entry, b"corrupt").unwrap();
    let recovered = uncopy_core::scan_audio_intervals_cached([&media], &cache);
    assert!(recovered.issues.is_empty(), "{:?}", recovered.issues);
    assert_eq!(recovered.cache.decode_attempts, 2);
    assert!(recovered.cache.warnings >= 2);
    assert_eq!(
        format!("{:?}", warm.matches),
        format!("{:?}", recovered.matches)
    );
    assert_eq!(std::fs::read(entry).unwrap(), b"corrupt");
}

#[test]
#[ignore = "requires FFmpeg"]
fn parallel_acoustic_decoding_preserves_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("media");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&media).unwrap();
    let source = media.join("a.wav");
    wav(&source, 42, false);
    std::fs::copy(&source, media.join("b.wav")).unwrap();
    wav(&media.join("c.wav"), 733, false);
    std::fs::write(media.join("d.wav"), b"bad input").unwrap();
    let serial = scan_audio_intervals([&media]);
    let parallel = uncopy_core::scan_audio_intervals_with_workers([&media], Some(&cache), 4);
    let warm = uncopy_core::scan_audio_intervals_with_workers([&media], Some(&cache), 4);
    assert_eq!(parallel.decode_workers, 4);
    assert_eq!(serial.decoded_files, 3);
    assert_eq!(serial.issues.len(), 1);
    assert!(!serial.matches.is_empty());
    for report in [&parallel, &warm] {
        assert_eq!(report.decoded_files, serial.decoded_files);
        assert_eq!(report.fingerprint_frames, serial.fingerprint_frames);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(
            format!("{:?}", report.matches),
            format!("{:?}", serial.matches)
        );
        assert_eq!(report.cache.warnings, 0);
    }
    assert_eq!(parallel.cache.writes, 2);
    assert_eq!(warm.cache.hits, 3);
    assert_eq!(warm.cache.decode_attempts, 1); // The corrupt input is retried.
}

#[test]
#[ignore = "requires FFmpeg"]
fn fast_acoustic_cache_skips_hashes_and_revalidates_changes() {
    use uncopy_core::{CacheValidation, scan_audio_intervals_with_validation};
    let dir = tempfile::tempdir().unwrap();
    let media = dir.path().join("media");
    let cache = dir.path().join("cache");
    std::fs::create_dir(&media).unwrap();
    let source = media.join("a.wav");
    let copy = media.join("b.wav");
    wav(&source, 42, false);
    std::fs::copy(&source, &copy).unwrap();
    let strict =
        scan_audio_intervals_with_validation([&media], Some(&cache), 1, CacheValidation::Strict);
    let scan = || {
        scan_audio_intervals_with_validation([&media], Some(&cache), 2, CacheValidation::Fast)
    };
    let prime = scan();
    assert!(prime.issues.is_empty(), "{:?}", prime.issues);
    assert_eq!(prime.cache.source_hashes, 2);
    assert_eq!(prime.cache.inventory_writes, 2);
    let warm = scan();
    assert!(warm.issues.is_empty(), "{:?}", warm.issues);
    assert_eq!(warm.cache.inventory_hits, 2);
    assert_eq!(warm.cache.source_hashes, 0);
    assert_eq!(warm.cache.decode_attempts, 0);
    assert_eq!(
        format!("{:?}", strict.matches),
        format!("{:?}", warm.matches)
    );
    // Replace one source with silence and change its length.
    wav(&copy, 1, true);
    std::fs::OpenOptions::new()
        .append(true)
        .open(&copy)
        .unwrap()
        .write_all(&[0, 0])
        .unwrap();
    let changed = scan();
    assert!(changed.issues.is_empty(), "{:?}", changed.issues);
    assert_eq!(changed.cache.inventory_hits, 1);
    assert_eq!(changed.cache.source_hashes, 2);
    assert_eq!(changed.cache.decode_attempts, 1);
    assert!(changed.matches.is_empty());
    let entry = std::fs::read_dir(&cache)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ucaf"))
        .unwrap();
    std::fs::write(entry, b"corrupt").unwrap();
    let recovered = scan();
    assert!(recovered.issues.is_empty(), "{:?}", recovered.issues);
    assert_eq!(recovered.cache.inventory_hits, 1);
    assert_eq!(recovered.cache.source_hashes, 2);
    assert_eq!(recovered.cache.decode_attempts, 1);
    assert!(recovered.cache.warnings > 0);
    assert!(recovered.matches.is_empty());
}
