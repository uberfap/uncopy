//! Generated-media regression suite. Run explicitly with FFmpeg and ffprobe.
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    process::Command,
};

use uncopy_core::{VisualRelationship, VisualTransform, scan_excerpts};

fn ffmpeg(args: &[&str]) {
    let result = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-hide_banner",
            "-v",
            "error",
            "-y",
            "-filter_threads",
            "1",
        ])
        .args(args)
        .output()
        .expect("FFmpeg is required for the media regression suite");
    assert!(
        result.status.success(),
        "FFmpeg failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn source(root: &Path) {
    // At 8 fps, every four frames form an independent asymmetric scene.
    // The fixed PRNG seed makes the fixture reproducible without media assets.
    let mut raw = BufWriter::new(File::create(root.join("source.rgb")).unwrap());
    let mut state = 42_u32;
    for _ in 0..180 {
        let mut cells = [[0_u8; 3]; 24];
        for cell in &mut cells {
            for channel in cell {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *channel = 16 + ((state >> 24) % 224) as u8;
            }
        }
        let mut frame = Vec::with_capacity(96 * 64 * 3);
        for y in 0..64 {
            for x in 0..96 {
                frame.extend_from_slice(&cells[(y / 16) * 6 + x / 16]);
            }
        }
        for _ in 0..4 {
            raw.write_all(&frame).unwrap();
        }
    }
    raw.flush().unwrap();
    drop(raw);
    ffmpeg(&[
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgb24",
        "-video_size",
        "96x64",
        "-framerate",
        "8",
        "-i",
        root.join("source.rgb").to_str().unwrap(),
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        root.join("a-source.mp4").to_str().unwrap(),
    ]);
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn discovers_disjoint_short_excerpts_with_orientation_and_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    source(root);
    // The .375 offsets are deliberately between quarter-second sample bins.
    // Distinct clips have no shared source time, so must not be linked.
    let cases: [(u32, f64, &str, VisualTransform); 7] = [
        (
            5,
            0.375,
            "transpose=clock",
            VisualTransform::Rotate270Clockwise,
        ),
        (6, 9.375, "hflip", VisualTransform::ReflectHorizontal),
        (9, 19.375, "hflip,vflip", VisualTransform::Rotate180),
        (
            10,
            32.375,
            "transpose=cclock",
            VisualTransform::Rotate90Clockwise,
        ),
        (11, 45.375, "vflip", VisualTransform::ReflectVertical),
        (
            12,
            59.375,
            "transpose=clock",
            VisualTransform::Rotate270Clockwise,
        ),
        (15, 74.375, "null", VisualTransform::Identity),
    ];
    for (duration, start, filter, _) in cases {
        let size = if filter.starts_with("transpose") {
            "48:72"
        } else {
            "72:48"
        };
        ffmpeg(&[
            "-ss",
            &start.to_string(),
            "-i",
            root.join("a-source.mp4").to_str().unwrap(),
            "-t",
            &duration.to_string(),
            "-vf",
            &format!("{filter},scale={size}"),
            "-c:v",
            "mpeg4",
            "-q:v",
            "6",
            root.join(format!("b-{duration:02}.mp4")).to_str().unwrap(),
        ]);
    }

    let begin = std::time::Instant::now();
    let report = scan_excerpts([root]);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    // No false links between excerpts; every reported pair must involve source.
    assert!(
        report
            .matches
            .iter()
            .all(|m| m.right.ends_with("a-source.mp4")),
        "{:?}",
        report.matches
    );
    let mut maximum_boundary_error = 0.0_f64;
    for (duration, start, _, transform) in cases {
        let name = format!("b-{duration:02}.mp4");
        let matches: Vec<_> = report
            .matches
            .iter()
            .filter(|m| m.left.ends_with(&name))
            .collect();
        assert_eq!(matches.len(), 1, "{name}: {matches:?}");
        let m = matches[0];
        assert_eq!(m.transform, transform);
        assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
        assert!(!m.ambiguous);
        assert!(m.left_interval.coverage >= 0.9);
        assert!((m.right_interval.coverage - f64::from(duration) / 90.0).abs() <= 0.01);
        for error in [
            m.left_interval.start_seconds.abs(),
            (m.left_interval.end_seconds - f64::from(duration)).abs(),
            (m.right_interval.start_seconds - start).abs(),
            (m.right_interval.end_seconds - start - f64::from(duration)).abs(),
        ] {
            maximum_boundary_error = maximum_boundary_error.max(error);
            assert!(error <= 0.5, "{name}: boundary error {error}s");
        }
        assert!(m.aligned_positions.len() >= duration as usize * 3);
        assert!(
            m.aligned_positions
                .iter()
                .all(|(a, b)| (b - a - start).abs() <= 0.5)
        );
    }
    eprintln!(
        "7 expected excerpts, {} reported, maximum boundary error {:.3}s, scan {:?}",
        report.matches.len(),
        maximum_boundary_error,
        begin.elapsed()
    );

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("find-excerpts")
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    for (duration, _, _, _) in cases {
        assert!(text.contains(&format!("b-{duration:02}.mp4")));
    }
    assert!(text.contains("LeftExcerpt"));
    assert!(text.contains("Rotate270Clockwise"));
    assert!(text.contains("coverage"));
    assert!(text.contains("Visual evidence only"));
}
