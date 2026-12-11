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

fn write_scenes(root: &Path, segments: &[(u32, usize)]) {
    // At 8 fps, every four frames form an independent asymmetric scene.
    // Separate seeds and segment boundaries make shared material reproducible.
    let mut raw = BufWriter::new(File::create(root.join("source.rgb")).unwrap());
    for &(mut state, count) in segments {
        for _ in 0..count {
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
    }
    raw.flush().unwrap();
}

fn source(root: &Path) {
    write_scenes(root, &[(42, 180)]);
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

// This separate fixture set deliberately uses different seeds, durations,
// segment layouts and audio. It is not representative of natural footage.
fn episode(root: &Path, name: &str, segments: &[(u32, usize)]) {
    write_scenes(root, segments);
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
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000",
        "-shortest",
        "-c:a",
        "aac",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        root.join(name).to_str().unwrap(),
    ]);
}

fn ffprobe(path: &Path, args: &[&str]) -> String {
    let output = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(args)
        .arg(path)
        .output()
        .expect("ffprobe is required for the media regression suite");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn compare_pair(root: &Path, left: &str, right: &str) -> uncopy_core::ExcerptReport {
    let report = scan_excerpts([root.join(left), root.join(right)]);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    report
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

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn display_rotation_and_variable_frame_rate_use_displayed_pixels_and_pts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(101, 12)]);
    let a = root.join("a.mp4");
    let b = root.join("b.mp4");
    let c = root.join("c.mp4");
    let d = root.join("d.mp4");
    // Use FFmpeg's explicit input display transform, which is preserved
    // during stream copy. A rotate tag alone is not reliable in FFmpeg 7+.
    ffmpeg(&[
        "-display_rotation",
        "90",
        "-i",
        a.to_str().unwrap(),
        "-c",
        "copy",
        b.to_str().unwrap(),
    ]);
    assert_eq!(
        ffprobe(
            &b,
            &[
                "-show_entries",
                "stream_side_data=rotation",
                "-of",
                "default=nw=1:nk=1",
            ],
        )
        .trim(),
        "90"
    );
    ffmpeg(&[
        "-i",
        a.to_str().unwrap(),
        "-vf",
        "transpose=cclock",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        "-c:a",
        "copy",
        c.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-i",
        a.to_str().unwrap(),
        "-vf",
        "select='not(eq(mod(n,5),1))'",
        "-fps_mode",
        "vfr",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        "-c:a",
        "copy",
        d.to_str().unwrap(),
    ]);
    let timestamps: Vec<f64> = ffprobe(
        &d,
        &[
            "-show_entries",
            "frame=best_effort_timestamp_time",
            "-of",
            "csv=p=0",
        ],
    )
    .lines()
    .map(|line| line.trim().parse().unwrap())
    .collect();
    // Assert the fixture itself is variable-rate, rather than merely trusting
    // the encoding command's flag.
    assert!(timestamps.windows(2).any(|w| w[1] - w[0] > 0.2));
    assert!(timestamps.windows(2).any(|w| w[1] - w[0] < 0.15));

    for (left, right, transform) in [
        ("b.mp4", "a.mp4", VisualTransform::Rotate90Clockwise),
        ("c.mp4", "b.mp4", VisualTransform::Identity),
        ("d.mp4", "a.mp4", VisualTransform::Identity),
    ] {
        let report = compare_pair(root, left, right);
        assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
        let m = &report.matches[0];
        assert_eq!(m.transform, transform);
        assert_eq!(
            m.relationship,
            VisualRelationship::FullLengthVisualCandidate
        );
        assert!(!m.ambiguous);
        assert!(m.left_interval.coverage >= 0.9);
        assert!(m.right_interval.coverage >= 0.9);
        assert!(
            m.aligned_positions
                .iter()
                .all(|(a, b)| (a - b).abs() <= 0.25)
        );
        if left == "d.mp4" {
            // At least one real PTS is off the synthetic quarter-second grid.
            assert!(
                m.aligned_positions
                    .iter()
                    .any(|(a, _)| (a * 4.0 - (a * 4.0).round()).abs() > 0.1)
            );
        }
    }
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn shared_intros_and_repeated_material_do_not_imply_duplicate_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(201, 12), (301, 16)]);
    episode(root, "b.mp4", &[(201, 12), (401, 16)]);
    episode(root, "c.mp4", &[(501, 28)]);

    let report = compare_pair(root, "a.mp4", "b.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.relationship, VisualRelationship::SharedMaterial);
    assert_eq!(m.transform, VisualTransform::Identity);
    assert!(!m.ambiguous);
    for interval in [m.left_interval, m.right_interval] {
        assert!(interval.start_seconds <= 0.25);
        assert!((interval.end_seconds - 6.0).abs() <= 0.5);
        assert!((interval.coverage - 6.0 / 14.0).abs() <= 0.05);
    }
    assert!(uncopy_core::compare_audio(&root.join("a.mp4"), &root.join("c.mp4")).unwrap());
    assert!(compare_pair(root, "a.mp4", "c.mp4").matches.is_empty());

    episode(root, "d.mp4", &[(101, 12)]);
    episode(root, "e.mp4", &[(101, 12), (601, 8), (101, 12)]);
    let report = compare_pair(root, "d.mp4", "e.mp4");
    assert_eq!(report.matches.len(), 2, "{:?}", report.matches);
    let mut starts = Vec::new();
    for m in report.matches {
        assert_eq!(m.relationship, VisualRelationship::RightExcerpt);
        assert!(m.ambiguous);
        assert_eq!(m.transform, VisualTransform::Identity);
        assert!(m.right_interval.coverage >= 0.9);
        starts.push(m.left_interval.start_seconds);
    }
    starts.sort_by(f64::total_cmp);
    assert!(starts[0].abs() <= 0.25);
    assert!((starts[1] - 10.0).abs() <= 0.5);

    episode(root, "f.mp4", &[(701, 1); 12]);
    std::fs::copy(root.join("f.mp4"), root.join("g.mp4")).unwrap();
    // An informative but static picture is not temporal evidence.
    assert!(compare_pair(root, "f.mp4", "g.mp4").matches.is_empty());
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn detects_both_diagonal_reflections_of_rectangular_video() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(911, 12)]);
    for (name, filter, transform) in [
        (
            "b.mp4",
            "transpose=clock,hflip",
            VisualTransform::ReflectMainDiagonal,
        ),
        (
            "c.mp4",
            "transpose=clock,vflip",
            VisualTransform::ReflectAntiDiagonal,
        ),
    ] {
        ffmpeg(&[
            "-i",
            root.join("a.mp4").to_str().unwrap(),
            "-vf",
            filter,
            "-c:v",
            "mpeg4",
            "-q:v",
            "3",
            "-c:a",
            "copy",
            root.join(name).to_str().unwrap(),
        ]);
        let report = compare_pair(root, "a.mp4", name);
        assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
        let m = &report.matches[0];
        assert_eq!(m.transform, transform);
        assert_eq!(
            m.relationship,
            VisualRelationship::FullLengthVisualCandidate
        );
        assert!(!m.ambiguous);
        assert!(m.left_interval.coverage >= 0.9);
        assert!(m.right_interval.coverage >= 0.9);
    }
}
