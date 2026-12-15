//! Generated-media regression suite. Run explicitly with FFmpeg and ffprobe.
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process::Command,
};

use uncopy_core::{
    ExcerptOptions, ExcerptSampling, SpatialMatch, VisualRegion, VisualRelationship,
    VisualTransform, scan_excerpts, scan_excerpts_with_options, scan_excerpts_with_sampling,
};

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

fn write_scenes(root: &Path, segments: &[(u32, usize)], frames_per_scene: usize) {
    // At 8 fps, each scene occupies the requested number of frames.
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
            for _ in 0..frames_per_scene {
                raw.write_all(&frame).unwrap();
            }
        }
    }
    raw.flush().unwrap();
}

fn source(root: &Path) {
    write_scenes(root, &[(42, 180)], 4);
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
    write_scenes(root, segments, 4);
    // Each scene is four frames at 8 Hz. Bound both streams explicitly:
    // -shortest with an unbounded audio input can leave scheduler-dependent
    // audio tails, changing container duration and coverage assertions.
    let seconds = segments.iter().map(|&(_, count)| count).sum::<usize>() as f64 / 2.0;
    let duration = seconds.to_string();
    let tone = format!("sine=frequency=440:sample_rate=48000:duration={duration}");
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
        &tone,
        "-t",
        &duration,
        "-c:a",
        "aac",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        root.join(name).to_str().unwrap(),
    ]);
    let measured = ffprobe(
        &root.join(name),
        &["-show_entries", "format=duration", "-of", "csv=p=0"],
    );
    let measured: f64 = measured.trim().parse().unwrap();
    assert!(
        (measured - seconds).abs() <= 0.05,
        "{name}: expected {seconds}s, measured {measured}s"
    );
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
    episode(root, "unrelated.mp4", &[(501, 28)]);
    // Copy the same encoded audio stream, rather than relying on separate
    // AAC encoders and -shortest to generate exactly equal PCM lengths.
    ffmpeg(&[
        "-i",
        root.join("unrelated.mp4").to_str().unwrap(),
        "-i",
        root.join("a.mp4").to_str().unwrap(),
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-c",
        "copy",
        root.join("c.mp4").to_str().unwrap(),
    ]);
    std::fs::remove_file(root.join("unrelated.mp4")).unwrap();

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
        assert_eq!(m.relationship, VisualRelationship::RightExcerpt, "{m:?}");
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

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn micro_sampling_finds_subsecond_rotated_excerpt_without_changing_dense() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_scenes(root, &[(1237, 80)], 1);
    let source = root.join("a-source.mp4");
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
        "2",
        source.to_str().unwrap(),
    ]);
    let excerpt = root.join("b-micro.mp4");
    ffmpeg(&[
        "-ss",
        "2.0",
        "-i",
        source.to_str().unwrap(),
        "-frames:v",
        "6",
        "-vf",
        "transpose=clock",
        "-c:v",
        "mpeg4",
        "-q:v",
        "2",
        excerpt.to_str().unwrap(),
    ]);
    let dense = scan_excerpts_with_sampling([&source, &excerpt], ExcerptSampling::Dense);
    assert!(dense.issues.is_empty(), "{:?}", dense.issues);
    assert!(dense.matches.is_empty(), "{:?}", dense.matches);
    let micro = scan_excerpts_with_sampling([&source, &excerpt], ExcerptSampling::Micro);
    assert!(micro.issues.is_empty(), "{:?}", micro.issues);
    assert_eq!(micro.sampling_hz, 8);
    assert!(
        micro.matches.iter().any(|m| {
            m.transform == VisualTransform::Rotate270Clockwise
                && m.left_interval.coverage >= 0.9
                && (m.right_interval.start_seconds - 2.0).abs() <= 0.125
                && (4..8).contains(&m.aligned_positions.len())
        }),
        "{:?}",
        micro.matches
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn adaptive_sampling_finds_one_second_and_other_short_excerpts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Distinct scenes at every decoded frame make the one-second fixture
    // informative; this does not imply all one-second clips are matchable.
    write_scenes(root, &[(1237, 208)], 1);
    let source = root.join("a-source.mp4");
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
        source.to_str().unwrap(),
    ]);
    let cases: [(f64, f64, &str, VisualTransform); 6] = [
        (
            1.0,
            0.125,
            "transpose=clock,hflip",
            VisualTransform::ReflectMainDiagonal,
        ),
        (
            1.5,
            2.375,
            "transpose=clock,vflip",
            VisualTransform::ReflectAntiDiagonal,
        ),
        (2.0, 5.125, "hflip", VisualTransform::ReflectHorizontal),
        (
            3.5,
            9.375,
            "transpose=clock",
            VisualTransform::Rotate270Clockwise,
        ),
        (5.0, 14.125, "null", VisualTransform::Identity),
        (6.0, 19.875, "hflip,vflip", VisualTransform::Rotate180),
    ];
    for (i, (duration, start, filter, _)) in cases.iter().enumerate() {
        ffmpeg(&[
            "-ss",
            &start.to_string(),
            "-i",
            source.to_str().unwrap(),
            "-t",
            &duration.to_string(),
            "-vf",
            filter,
            "-c:v",
            "mpeg4",
            "-q:v",
            "3",
            root.join(format!("b-{i}.mp4")).to_str().unwrap(),
        ]);
    }

    let begin = std::time::Instant::now();
    let report = scan_excerpts([root]);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(report.sampling_hz, 8);
    assert_eq!(report.matches.len(), cases.len(), "{:?}", report.matches);
    let mut maximum_boundary_error = 0.0_f64;
    for (i, (duration, start, _, transform)) in cases.into_iter().enumerate() {
        let name = format!("b-{i}.mp4");
        let matches: Vec<_> = report
            .matches
            .iter()
            .filter(|m| m.left.ends_with(&name))
            .collect();
        assert_eq!(matches.len(), 1, "{name}: {matches:?}");
        let m = matches[0];
        assert_eq!(m.right, source.canonicalize().unwrap());
        assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
        assert_eq!(m.transform, transform);
        assert!(!m.ambiguous);
        assert!(m.left_interval.coverage >= 0.875);
        for error in [
            m.left_interval.start_seconds.abs(),
            (m.left_interval.end_seconds - duration).abs(),
            (m.right_interval.start_seconds - start).abs(),
            (m.right_interval.end_seconds - start - duration).abs(),
        ] {
            maximum_boundary_error = maximum_boundary_error.max(error);
            assert!(error <= 0.25, "{name}: boundary error {error}s");
        }
        assert!(m.aligned_positions.len() >= 8);
    }
    eprintln!(
        "6 dense excerpts, {} reported, maximum boundary error {:.3}s, scan {:?}",
        report.matches.len(),
        maximum_boundary_error,
        begin.elapsed()
    );

    let one_second = root.join("b-0.mp4");
    let standard = scan_excerpts_with_sampling([&source, &one_second], ExcerptSampling::Standard);
    assert_eq!(standard.sampling_hz, 4);
    assert!(standard.issues.is_empty());
    assert!(standard.matches.is_empty());
    let dense = scan_excerpts_with_sampling([&source, &one_second], ExcerptSampling::Dense);
    assert_eq!(dense.sampling_hz, 8);
    assert!(dense.issues.is_empty());
    assert_eq!(dense.matches.len(), 1);

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--sampling", "dense"])
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Target visual sampling: 8 Hz"));
    assert!(text.contains("ReflectMainDiagonal"));
    assert!(text.contains("ReflectAntiDiagonal"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn dense_sampling_preserves_four_fps_matches_in_mixed_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "temporary.mp4", &[(7891, 16)]);
    let a = root.join("a.mp4");
    let b = root.join("b.mp4");
    let c = root.join("c.mp4");
    ffmpeg(&[
        "-i",
        root.join("temporary.mp4").to_str().unwrap(),
        "-vf",
        "fps=4",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        "-an",
        a.to_str().unwrap(),
    ]);
    std::fs::remove_file(root.join("temporary.mp4")).unwrap();
    ffmpeg(&[
        "-i",
        a.to_str().unwrap(),
        "-vf",
        "scale=72:48",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        b.to_str().unwrap(),
    ]);
    episode(root, "c.mp4", &[(9991, 2)]);

    let standard = scan_excerpts_with_sampling([&a, &b, &c], ExcerptSampling::Standard);
    assert!(standard.issues.is_empty());
    assert_eq!(standard.matches.len(), 1);
    let adaptive = scan_excerpts([root]);
    assert!(adaptive.issues.is_empty(), "{:?}", adaptive.issues);
    assert_eq!(adaptive.sampling_hz, 8);
    assert_eq!(adaptive.matches.len(), 1, "{:?}", adaptive.matches);
    let m = &adaptive.matches[0];
    assert_eq!(m.left, b.canonicalize().unwrap());
    assert_eq!(m.right, a.canonicalize().unwrap());
    assert_eq!(m.sampling_hz, 4);
    assert_eq!(m.transform, VisualTransform::Identity);
    assert_eq!(
        m.relationship,
        VisualRelationship::FullLengthVisualCandidate
    );
    assert!(!m.ambiguous);
    assert!(m.left_interval.coverage >= 0.9);
    assert!(m.right_interval.coverage >= 0.9);
}

fn filtered_copy(root: &Path, input: &str, output: &str, filter: &str) {
    ffmpeg(&[
        "-i",
        root.join(input).to_str().unwrap(),
        "-vf",
        filter,
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        "-an",
        root.join(output).to_str().unwrap(),
    ]);
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn stable_black_borders_report_matched_spatial_regions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Different seeds from the temporal regression suite.
    episode(root, "a.mp4", &[(8161, 24)]);
    let cases = [
        (
            "b.mp4",
            "pad=96:96:0:16:black",
            VisualRegion {
                x: 0,
                y: 10,
                width: 64,
                height: 44,
            },
            VisualTransform::Identity,
        ),
        (
            "c.mp4",
            "pad=192:64:48:0:black",
            VisualRegion {
                x: 16,
                y: 0,
                width: 32,
                height: 64,
            },
            VisualTransform::Identity,
        ),
        (
            "d.mp4",
            "transpose=clock,pad=128:96:32:0:black",
            VisualRegion {
                x: 16,
                y: 0,
                width: 32,
                height: 64,
            },
            VisualTransform::Rotate270Clockwise,
        ),
        (
            "e.mp4",
            "pad=128:96:16:16:black",
            VisualRegion {
                x: 8,
                y: 10,
                width: 48,
                height: 44,
            },
            VisualTransform::Identity,
        ),
        (
            "f.mp4",
            "scale=128:72",
            VisualRegion::FULL,
            VisualTransform::Identity,
        ),
    ];
    let begin = std::time::Instant::now();
    for (name, filter, expected, transform) in cases {
        filtered_copy(root, "a.mp4", name, filter);
        let report = compare_pair(root, "a.mp4", name);
        assert_eq!(report.matches.len(), 1, "{name}: {:?}", report.matches);
        let m = &report.matches[0];
        assert_eq!(m.transform, transform);
        assert_eq!(
            m.relationship,
            VisualRelationship::FullLengthVisualCandidate
        );
        assert!(!m.ambiguous);
        assert!(m.left_interval.coverage >= 0.9);
        assert!(m.right_interval.coverage >= 0.9);
        assert_eq!(m.right_region, VisualRegion::FULL);
        // Downsampling a padded edge to the normalized grid may straddle
        // a pixel; allow one grid cell of error at each boundary.
        for (observed, expected) in [
            (m.left_region.x, expected.x),
            (m.left_region.y, expected.y),
            (
                m.left_region.x + m.left_region.width,
                expected.x + expected.width,
            ),
            (
                m.left_region.y + m.left_region.height,
                expected.y + expected.height,
            ),
        ] {
            assert!(observed.abs_diff(expected) <= 1, "{name}: {m:?}");
        }
        assert_eq!(
            m.left_region.is_full_frame(),
            expected.is_full_frame(),
            "{name}: {m:?}"
        );
    }

    // Exercise an actual short rotated and padded excerpt at a nonzero offset.
    ffmpeg(&[
        "-ss",
        "2.375",
        "-i",
        root.join("a.mp4").to_str().unwrap(),
        "-t",
        "5",
        "-vf",
        "transpose=clock,pad=128:96:32:0:black",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        "-an",
        root.join("g.mp4").to_str().unwrap(),
    ]);
    let report = compare_pair(root, "a.mp4", "g.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
    assert_eq!(m.transform, VisualTransform::Rotate270Clockwise);
    assert!(!m.ambiguous);
    assert!(!m.left_region.is_full_frame());
    assert!(m.right_region.is_full_frame());
    assert!(m.left_interval.coverage >= 0.9);
    assert!((m.right_interval.start_seconds - 2.375).abs() <= 0.5);
    assert!((m.right_interval.end_seconds - 7.375).abs() <= 0.5);
    eprintln!(
        "5 spatial full-length cases and 1 rotated 5s excerpt passed; fixture generation and scans {:?}",
        begin.elapsed()
    );

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("find-excerpts")
        .arg(root.join("a.mp4"))
        .arg(root.join("g.mp4"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Black-border normalization"));
    assert!(text.contains("64x64 grid"));
    assert!(text.contains("Excluded regions were not compared"));
    assert!(text.contains("LeftExcerpt"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn border_hypotheses_do_not_replace_full_frame_or_link_unrelated_material() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(7161, 12)]);
    episode(root, "unrelated.mp4", &[(7261, 12)]);
    filtered_copy(root, "a.mp4", "b.mp4", "pad=96:128:0:32:black");
    filtered_copy(root, "unrelated.mp4", "c.mp4", "pad=96:128:0:32:black");
    assert!(compare_pair(root, "b.mp4", "c.mp4").matches.is_empty());
    assert!(compare_pair(root, "a.mp4", "c.mp4").matches.is_empty());

    // Identical framing should keep the larger full-frame evidence rather
    // than return duplicate raw/normalized pairs or spurious ambiguity.
    std::fs::copy(root.join("b.mp4"), root.join("d.mp4")).unwrap();
    let report = compare_pair(root, "b.mp4", "d.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert!(!m.ambiguous);
    assert!(m.left_region.is_full_frame());
    assert!(m.right_region.is_full_frame());

    // A bright mark inside one bar invalidates that opposing strip.
    filtered_copy(
        root,
        "a.mp4",
        "e.mp4",
        "pad=96:128:0:32:black,drawbox=x=12:y=8:w=24:h=12:color=white:t=fill",
    );
    let report = compare_pair(root, "a.mp4", "e.mp4");
    assert!(
        report
            .matches
            .iter()
            .all(|m| m.left_region.is_full_frame() && m.right_region.is_full_frame()),
        "{:?}",
        report.matches
    );

    // A single padded input has no pairwise match, even though its raw
    // and normalized spatial views are both present in the index.
    let report = scan_excerpts([root.join("b.mp4")]);
    assert!(report.issues.is_empty());
    assert!(report.matches.is_empty());
}

fn crop_pair(root: &Path, a: &str, b: &str) -> uncopy_core::ExcerptReport {
    let report = scan_excerpts_with_options(
        [root.join(a), root.join(b)],
        ExcerptOptions {
            sampling: ExcerptSampling::Standard,
            crop_search: true,
            ..Default::default()
        },
    );
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    report
}

fn assert_region_near(observed: VisualRegion, expected: VisualRegion, tolerance: u8) {
    for (a, b) in [
        (observed.x, expected.x),
        (observed.y, expected.y),
        (observed.x + observed.width, expected.x + expected.width),
        (observed.y + observed.height, expected.y + expected.height),
    ] {
        assert!(a.abs_diff(b) <= tolerance, "{observed:?} vs {expected:?}");
    }
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn asymmetric_crops_are_localized_and_refined() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a-source.mp4", &[(6831, 16)]);
    filtered_copy(
        root,
        "a-source.mp4",
        "b-crop.mp4",
        "crop=72:44:12:10,scale=96:64",
    );
    let begin = std::time::Instant::now();
    let report = crop_pair(root, "a-source.mp4", "b-crop.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.spatial_match, SpatialMatch::Crop);
    assert_eq!(m.transform, VisualTransform::Identity);
    assert_eq!(
        m.relationship,
        VisualRelationship::FullLengthVisualCandidate
    );
    assert!(m.left_region.is_full_frame());
    assert!(m.left_interval.coverage >= 0.9);
    assert!(m.right_interval.coverage >= 0.9);
    assert_region_near(
        m.right_region,
        VisualRegion {
            x: 8,
            y: 10,
            width: 48,
            height: 44,
        },
        2,
    );
    assert!(m.mean_rgb_error < 12.0, "{m:?}");
    eprintln!(
        "Asymmetric crop: {:?}, mean RGB error {:.2}, scan {:?}",
        m.right_region,
        m.mean_rgb_error,
        begin.elapsed()
    );

    // Reversing the source's path order must preserve geometry and invert
    // the orientation in the final, canonical pair.
    std::fs::rename(root.join("a-source.mp4"), root.join("z-source.mp4")).unwrap();
    ffmpeg(&[
        "-ss",
        "1.5",
        "-i",
        root.join("z-source.mp4").to_str().unwrap(),
        "-t",
        "5",
        "-vf",
        "crop=60:40:24:16,transpose=clock",
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        "-an",
        root.join("c-rotated.mp4").to_str().unwrap(),
    ]);
    let report = crop_pair(root, "z-source.mp4", "c-rotated.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert!(m.left.ends_with("z-source.mp4"));
    assert_eq!(m.spatial_match, SpatialMatch::Crop);
    assert_eq!(m.transform, VisualTransform::Rotate90Clockwise);
    assert_eq!(m.relationship, VisualRelationship::RightExcerpt);
    assert!(m.right_region.is_full_frame());
    assert!(m.right_interval.coverage >= 0.9);
    assert!((m.left_interval.start_seconds - 1.5).abs() <= 0.5);
    assert!((m.left_interval.end_seconds - 6.5).abs() <= 0.5);
    assert_region_near(
        m.left_region,
        VisualRegion {
            x: 16,
            y: 16,
            width: 40,
            height: 40,
        },
        2,
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn crop_search_rejects_unrelated_videos_and_preserves_full_frame_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(9931, 12)]);
    episode(root, "unrelated.mp4", &[(11231, 12)]);
    filtered_copy(root, "unrelated.mp4", "b-crop.mp4", "crop=72:48:12:8");
    assert!(crop_pair(root, "a.mp4", "b-crop.mp4").matches.is_empty());
    filtered_copy(root, "a.mp4", "c-copy.mp4", "scale=72:48");
    let report = crop_pair(root, "a.mp4", "c-copy.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    assert_eq!(report.matches[0].spatial_match, SpatialMatch::FullFrame);
    assert!(report.matches[0].left_region.is_full_frame());
    assert!(report.matches[0].right_region.is_full_frame());
    assert!(!report.matches[0].ambiguous);
}

fn overlay_pair(root: &Path, a: &str, b: &str) -> uncopy_core::ExcerptReport {
    let report = scan_excerpts_with_options(
        [root.join(a), root.join(b)],
        ExcerptOptions {
            overlay_search: true,
            ..Default::default()
        },
    );
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    report
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn overlays_preserve_temporal_and_oriented_spatial_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a-source.mp4", &[(19721, 20)]);
    // A deliberately substantial subtitle strip changes every bottom tile.
    // The full-frame matcher cannot reliably admit this amount of RGB error.
    filtered_copy(
        root,
        "a-source.mp4",
        "b-subtitles.mp4",
        "drawbox=x=0:y=48:w=96:h=16:color=black:t=fill,drawtext=text=FIRST:fontsize=10:fontcolor=white:x=30:y=50:enable='lt(t,5)',drawtext=text=SECOND:fontsize=10:fontcolor=white:x=26:y=50:enable='gte(t,5)'",
    );
    let begin = std::time::Instant::now();
    let report = overlay_pair(root, "a-source.mp4", "b-subtitles.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(
        m.relationship,
        VisualRelationship::FullLengthVisualCandidate
    );
    assert_eq!(m.transform, VisualTransform::Identity);
    assert!(m.left_interval.coverage >= 0.9 && m.right_interval.coverage >= 0.9);
    assert!(!m.ambiguous);
    let overlay = m.overlay.expect("localized subtitle differences");
    assert_eq!(overlay.differing_tiles, 0xf000, "{m:?}");
    assert_eq!(overlay.retained_fraction(), 0.75);
    assert!(overlay.retained_mean_rgb_error < 8.0, "{m:?}");
    assert!(m.mean_rgb_error > overlay.retained_mean_rgb_error);
    eprintln!(
        "Subtitle strip: retained {:.1}% area, raw RGB error {:.2}, retained error {:.2}, scan {:?}",
        overlay.retained_fraction() * 100.0,
        m.mean_rgb_error,
        overlay.retained_mean_rgb_error,
        begin.elapsed()
    );

    // Add a logo before rotating a five-second excerpt; the mask must
    // be reported in the unrotated source coordinates on the right.
    ffmpeg(&[
        "-ss",
        "1.5",
        "-i",
        root.join("a-source.mp4").to_str().unwrap(),
        "-t",
        "5",
        "-vf",
        "drawbox=x=0:y=0:w=24:h=16:color=white:t=fill,drawtext=text=TV:fontsize=11:fontcolor=black:x=4:y=2,transpose=clock",
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        "-an",
        root.join("c-logo.mp4").to_str().unwrap(),
    ]);
    let report = overlay_pair(root, "a-source.mp4", "c-logo.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
    assert_eq!(m.transform, VisualTransform::Rotate270Clockwise);
    assert!(!m.ambiguous);
    assert!(m.left_interval.coverage >= 0.9);
    assert!((m.right_interval.start_seconds - 1.5).abs() <= 0.5);
    assert!((m.right_interval.end_seconds - 6.5).abs() <= 0.5);
    let overlay = m.overlay.expect("localized logo difference");
    assert_eq!(overlay.differing_tiles, 1, "{m:?}");
    assert_eq!(overlay.retained_fraction(), 0.9375);

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--overlay-search"])
        .arg(root.join("a-source.mp4"))
        .arg(root.join("c-logo.mp4"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Localized visual differences"));
    assert!(text.contains("X..."));
    assert!(text.contains("not proof of an overlay or safe deletion"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn overlay_search_rejects_shared_logos_and_excessive_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(23111, 12)]);
    episode(root, "unrelated.mp4", &[(24121, 12)]);
    let logo = "drawbox=x=0:y=0:w=24:h=16:color=white:t=fill,drawtext=text=TV:fontsize=11:fontcolor=black:x=4:y=2";
    filtered_copy(root, "a.mp4", "b.mp4", logo);
    filtered_copy(root, "unrelated.mp4", "c.mp4", logo);
    assert!(overlay_pair(root, "b.mp4", "c.mp4").matches.is_empty());

    filtered_copy(
        root,
        "a.mp4",
        "d.mp4",
        "drawbox=x=0:y=0:w=96:h=32:color=white:t=fill",
    );
    assert!(overlay_pair(root, "a.mp4", "d.mp4").matches.is_empty());

    filtered_copy(root, "a.mp4", "e.mp4", "scale=72:48");
    let report = overlay_pair(root, "a.mp4", "e.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    assert!(report.matches[0].overlay.is_none());
    assert!(!report.matches[0].ambiguous);
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn translucent_watermark_on_dense_short_excerpt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a-source.mp4", &[(31711, 16)]);
    ffmpeg(&[
        "-ss",
        "2",
        "-i",
        root.join("a-source.mp4").to_str().unwrap(),
        "-t",
        "1.5",
        "-vf",
        "drawbox=x=72:y=48:w=24:h=16:color=white@0.7:t=fill,drawtext=text=TV:fontsize=10:fontcolor=black@0.7:x=78:y=50",
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        "-an",
        root.join("b-watermark.mp4").to_str().unwrap(),
    ]);
    let report = overlay_pair(root, "a-source.mp4", "b-watermark.mp4");
    assert_eq!(report.sampling_hz, 8);
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.sampling_hz, 8);
    assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
    assert_eq!(m.transform, VisualTransform::Identity);
    assert!(!m.ambiguous);
    assert!(m.left_interval.coverage >= 0.9);
    assert!((m.right_interval.start_seconds - 2.0).abs() <= 0.25);
    assert!((m.right_interval.end_seconds - 3.5).abs() <= 0.25);
    let overlay = m.overlay.expect("localized translucent watermark");
    assert_eq!(overlay.differing_tiles, 1 << 15, "{m:?}");
    assert_eq!(overlay.retained_fraction(), 0.9375);
    eprintln!(
        "1.5-second watermark: {} aligned samples, retained {:.1}% area, raw RGB error {:.2}, retained error {:.2}",
        m.aligned_positions.len(),
        overlay.retained_fraction() * 100.0,
        m.mean_rgb_error,
        overlay.retained_mean_rgb_error,
    );
}

fn rate_pair(root: &Path, a: &str, b: &str) -> uncopy_core::ExcerptReport {
    let report = scan_excerpts_with_options(
        [root.join(a), root.join(b)],
        ExcerptOptions {
            rate_search: true,
            ..Default::default()
        },
    );
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    report
}

fn rate_copy(root: &Path, name: &str, start: f64, duration: f64, rate: f64, filter: &str) {
    // Trim before scaling timestamps, and preserve the encoder time base.
    // Input seeking plus the default encoder cadence can produce a
    // different timeline from the intended constant-rate fixture.
    let filter = format!(
        "trim=start={start}:end={},settb=1/1200,setpts=(PTS-STARTPTS)/{rate},{filter}",
        start + duration * rate
    );
    ffmpeg(&[
        "-i",
        root.join("a-source.mp4").to_str().unwrap(),
        "-an",
        "-vf",
        &filter,
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        "1:1200",
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        root.join(name).to_str().unwrap(),
    ]);
    // Independently verify the decoded PTS cadence, not the header's
    // nominal frame rate or the filter expression.
    let pts = ffprobe(
        &root.join(name),
        &[
            "-show_entries",
            "frame=best_effort_timestamp_time",
            "-of",
            "csv=p=0",
        ],
    );
    let times: Vec<f64> = pts
        .lines()
        .filter_map(|line| line.split(',').next()?.parse().ok())
        .collect();
    assert!(times.len() >= 8);
    assert!(times[0].abs() < 0.001);
    assert!(
        times
            .windows(2)
            .all(|w| { ((w[1] - w[0]) - 0.125 / rate).abs() <= 0.002 }),
        "{name}: {times:?}"
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn constant_rates_find_short_rotated_and_nonstandard_speed_excerpts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Distinct content changes every source frame, independently of the
    // held-scene fixtures. A faster clip may skip frames, not invent them.
    write_scenes(root, &[(59171, 160)], 1);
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
    let cases = [
        (
            "b-fast.mp4",
            2.0,
            1.5,
            "transpose=clock",
            2.0,
            VisualTransform::Rotate270Clockwise,
        ),
        (
            "c-slow.mp4",
            6.0,
            6.0,
            "null",
            0.5,
            VisualTransform::Identity,
        ),
        (
            "d-nonstandard.mp4",
            10.0,
            5.0,
            "hflip",
            1.37,
            VisualTransform::ReflectHorizontal,
        ),
    ];
    let begin = std::time::Instant::now();
    for (name, start, duration, filter, rate, transform) in cases {
        rate_copy(root, name, start, duration, rate, filter);
        let report = rate_pair(root, "a-source.mp4", name);
        let expected = report.matches.iter().find(|m| {
            m.transform == transform
                && m.left_interval.coverage >= 0.85
                && (m.temporal.rate - rate).abs() <= 0.12
        });
        let m = expected.unwrap_or_else(|| panic!("{name}: {:?}", report.matches));
        assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);

        assert!(
            (m.right_interval.start_seconds - start).abs() <= 0.5,
            "{m:?}"
        );
        assert!(
            (m.right_interval.end_seconds - (start + duration * rate)).abs() <= 0.6,
            "{m:?}"
        );
        assert!((m.temporal.right_time(0.0) - start).abs() <= 0.35, "{m:?}");
        assert!(!m.ambiguous, "{:?}", report.matches);
        assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
        eprintln!(
            "{name}: estimated {:.4}x (expected {rate}), offset {:.3}s, {} samples",
            m.temporal.rate,
            m.temporal.offset_seconds,
            m.aligned_positions.len()
        );
    }
    eprintln!("Three speed fixtures passed in {:?}", begin.elapsed());

    // Canonical output ordering must invert the time map and transform.
    std::fs::rename(root.join("a-source.mp4"), root.join("z-source.mp4")).unwrap();
    let report = rate_pair(root, "z-source.mp4", "b-fast.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.relationship, VisualRelationship::RightExcerpt);
    assert_eq!(m.transform, VisualTransform::Rotate90Clockwise);
    assert!((m.temporal.rate - 0.5).abs() <= 0.06, "{m:?}");
    assert!((m.temporal.right_time(2.0)).abs() <= 0.25, "{m:?}");

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--rate-search"])
        .arg(root.join("z-source.mp4"))
        .arg(root.join("b-fast.mp4"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Time map: right ="));
    assert!(text.contains("Left playback speed relative to right"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn rate_search_preserves_fixed_speed_and_rejects_unrelated_or_reversed_content() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(66171, 16)]);
    episode(root, "b-unrelated.mp4", &[(67171, 16)]);
    assert!(
        rate_pair(root, "a.mp4", "b-unrelated.mp4")
            .matches
            .is_empty()
    );
    filtered_copy(root, "a.mp4", "c-reversed.mp4", "reverse");
    assert!(
        rate_pair(root, "a.mp4", "c-reversed.mp4")
            .matches
            .is_empty()
    );
    filtered_copy(root, "a.mp4", "d-copy.mp4", "scale=72:48");
    let report = rate_pair(root, "a.mp4", "d-copy.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    assert_eq!(report.matches[0].temporal.rate, 1.0);
    assert!(!report.matches[0].ambiguous);
}

fn rate_fixture_source(root: &Path, segments: &[(u32, usize)]) {
    write_scenes(root, segments, 1);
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
fn rate_search_extends_across_windows_and_preserves_repeated_locations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    rate_fixture_source(root, &[(89171, 512)]);
    rate_copy(root, "b-long.mp4", 19.5, 25.0, 1.17, "hflip");
    let begin = std::time::Instant::now();
    let report = rate_pair(root, "a-source.mp4", "b-long.mp4");
    assert_eq!(report.matches.len(), 1, "{:?}", report.matches);
    let m = &report.matches[0];
    assert_eq!(m.transform, VisualTransform::ReflectHorizontal);
    assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
    assert!(m.left_interval.coverage >= 0.9);
    assert!((m.temporal.rate - 1.17).abs() <= 0.02, "{m:?}");
    assert!((m.temporal.offset_seconds - 19.5).abs() <= 0.25, "{m:?}");
    assert!((m.right_interval.start_seconds - 19.5).abs() <= 0.25);
    assert!((m.right_interval.end_seconds - 48.75).abs() <= 0.5);
    assert!(m.max_time_residual_seconds() <= 0.25);
    assert!(!m.ambiguous);
    eprintln!(
        "25-second late excerpt: {:.4}x, offset {:.3}s, residual {:.3}s, scan {:?}",
        m.temporal.rate,
        m.temporal.offset_seconds,
        m.max_time_residual_seconds(),
        begin.elapsed()
    );

    // Two copies of the same eight-second sequence, separated by unrelated
    // footage. Both genuine temporal locations must survive coalescing.
    rate_fixture_source(root, &[(99171, 64), (99271, 32), (99171, 64)]);
    rate_copy(root, "c-repeat.mp4", 1.0, 3.0, 2.0, "null");
    let report = rate_pair(root, "a-source.mp4", "c-repeat.mp4");
    assert_eq!(report.matches.len(), 2, "{:?}", report.matches);
    let mut offsets: Vec<_> = report
        .matches
        .iter()
        .map(|m| {
            assert!(m.ambiguous, "{m:?}");
            assert_eq!(m.relationship, VisualRelationship::LeftExcerpt);
            assert!((m.temporal.rate - 2.0).abs() <= 0.06);
            m.temporal.offset_seconds
        })
        .collect();
    offsets.sort_by(f64::total_cmp);
    assert!((offsets[0] - 1.0).abs() <= 0.25);
    assert!((offsets[1] - 13.0).abs() <= 0.25);
}

fn timeline_pair(root: &Path, a: &str, b: &str) -> uncopy_core::TimelineReport {
    let report = uncopy_core::scan_timelines([root.join(a), root.join(b)]);
    assert!(
        report.evidence.issues.is_empty(),
        "{:?}",
        report.evidence.issues
    );
    assert_eq!(report.pairs.len(), 1);
    report
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn edited_timelines_reconstruct_insertions_deletions_and_reordering() {
    use uncopy_core::{TimelineOrder, TimelineStatus};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Independently generated scenes, with distinct content on every
    // decoded frame. Source A(4s), B(1.5s), C(5s), D(3s).
    rate_fixture_source(root, &[(50171, 32), (50271, 12), (50371, 40), (50471, 24)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("a-original.mp4")).unwrap();
    // Alternate cut C(5s), new X(2s), A(4s), B(1.5s), with D removed.
    // The short B segment is present inside two long inputs.
    rate_fixture_source(root, &[(50371, 40), (50571, 16), (50171, 32), (50271, 12)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("b-edit.mp4")).unwrap();
    let begin = std::time::Instant::now();
    let report = timeline_pair(root, "a-original.mp4", "b-edit.mp4");
    assert_eq!(report.evidence.sampling_hz, 8);
    let pair = &report.pairs[0];
    assert_eq!(
        pair.order,
        TimelineOrder::Reordered,
        "{:?}",
        report.evidence.matches
    );
    assert!(!pair.has_ambiguity, "{:?}", report.evidence.matches);
    assert_eq!(pair.match_indices.len(), 2, "{:?}", report.evidence.matches);
    assert!(
        (pair.left.matched_seconds() - 10.5).abs() <= 0.25,
        "{pair:?}"
    );
    assert!(
        (pair.right.matched_seconds() - 10.5).abs() <= 0.25,
        "{pair:?}"
    );
    assert!(
        (pair.left.unmatched_seconds() - 2.0).abs() <= 0.25,
        "{pair:?}"
    );
    assert!(
        (pair.right.unmatched_seconds() - 3.0).abs() <= 0.25,
        "{pair:?}"
    );
    assert_eq!(pair.left.ambiguous_seconds(), 0.0);
    assert!((pair.left.unambiguous_full_frame_seconds() - 10.5).abs() <= 0.25);
    for side in [&pair.left, &pair.right] {
        assert!(
            (side.matched_seconds() + side.unmatched_seconds() - side.duration_seconds).abs()
                < 1e-8
        );
        assert!(
            side.spans
                .windows(2)
                .all(|s| s[0].end_seconds == s[1].start_seconds)
        );
    }
    let gap = pair
        .left
        .spans
        .iter()
        .find(|s| s.status == TimelineStatus::Unmatched)
        .unwrap();
    assert!((gap.start_seconds - 5.0).abs() <= 0.25);
    assert!((gap.end_seconds - 7.0).abs() <= 0.25);
    eprintln!(
        "Reordered cut: left {:.3}s matched / {:.3}s unmatched, right {:.3}s matched / {:.3}s unmatched; scan {:?}",
        pair.left.matched_seconds(),
        pair.left.unmatched_seconds(),
        pair.right.matched_seconds(),
        pair.right.unmatched_seconds(),
        begin.elapsed(),
    );

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .arg("compare-timelines")
        .arg(root.join("a-original.mp4"))
        .arg(root.join("b-edit.mp4"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Reordered"));
    assert!(text.contains("Unmatched"));
    assert!(text.contains("not proven unique"));
    assert!(text.contains("#1"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn edited_timelines_detect_short_isolated_segments_and_repeated_occurrences() {
    use uncopy_core::{TimelineOrder, TimelineStatus};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // A 1.5s shared segment embedded in much longer unrelated material.
    rate_fixture_source(root, &[(61171, 40), (61271, 12), (61371, 40)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("a-original.mp4")).unwrap();
    rate_fixture_source(root, &[(61471, 32), (61271, 12), (61571, 32)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("b-edit.mp4")).unwrap();
    let report = timeline_pair(root, "a-original.mp4", "b-edit.mp4");
    let pair = &report.pairs[0];
    assert_eq!(
        pair.order,
        TimelineOrder::SingleInterval,
        "{:?}",
        report.evidence.matches
    );
    assert_eq!(pair.match_indices.len(), 1);
    assert!((pair.left.matched_seconds() - 1.5).abs() <= 0.125);
    assert!((pair.right.matched_seconds() - 1.5).abs() <= 0.125);
    let m = &report.evidence.matches[pair.match_indices[0]];
    assert_eq!(m.sampling_hz, 8);
    assert!((m.left_interval.start_seconds - 4.0).abs() <= 0.125);
    assert!((m.right_interval.start_seconds - 5.0).abs() <= 0.125);

    // Repeated occurrence on one side must not double-count the other.
    rate_fixture_source(root, &[(61271, 12), (61671, 16), (61271, 12)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("c-repeat.mp4")).unwrap();
    let report = timeline_pair(root, "a-original.mp4", "c-repeat.mp4");
    let pair = &report.pairs[0];
    assert_eq!(
        pair.order,
        TimelineOrder::Undetermined,
        "{:?}",
        report.evidence.matches
    );
    assert!(pair.has_ambiguity);
    assert_eq!(pair.match_indices.len(), 2);
    assert!((pair.left.matched_seconds() - 3.0).abs() <= 0.125);
    assert!((pair.right.matched_seconds() - 1.5).abs() <= 0.125);
    assert!((pair.right.ambiguous_seconds() - 1.5).abs() <= 0.125);
    let shared = pair
        .right
        .spans
        .iter()
        .find(|s| s.status == TimelineStatus::Ambiguous)
        .unwrap();
    assert_eq!(shared.match_indices.len(), 2);
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn compilation_coverage_combines_direct_peers_without_transitive_links() {
    use uncopy_core::{TimelineOrder, build_library_timelines};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Two independent sources; the compilation retains only a portion of
    // each, has an unrelated insert, and uses the sources in reverse order.
    rate_fixture_source(root, &[(75171, 40), (75271, 16)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("a-first.mp4")).unwrap();
    rate_fixture_source(root, &[(75371, 32), (75471, 24)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("b-second.mp4")).unwrap();
    rate_fixture_source(root, &[(75371, 32), (75571, 16), (75171, 40)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("c-compilation.mp4")).unwrap();
    rate_fixture_source(root, &[(75671, 40)]);
    std::fs::rename(root.join("a-source.mp4"), root.join("d-isolated.mp4")).unwrap();

    let report = uncopy_core::scan_timelines([root]);
    assert!(report.evidence.issues.is_empty());
    assert_eq!(report.pairs.len(), 2, "{:?}", report.evidence.matches);
    assert!(report.pairs.iter().all(|p| {
        p.left.path.ends_with("c-compilation.mp4")
            && p.order == TimelineOrder::SingleInterval
            && !p.has_ambiguity
    }));
    let library = build_library_timelines(&report.evidence);
    assert_eq!(library.len(), 4);
    let compilation = library
        .iter()
        .find(|side| side.path.ends_with("c-compilation.mp4"))
        .unwrap();
    assert!((compilation.matched_seconds() - 9.0).abs() <= 0.25);
    assert!((compilation.unmatched_seconds() - 2.0).abs() <= 0.25);
    assert_eq!(compilation.ambiguous_seconds(), 0.0);
    let isolated = library
        .iter()
        .find(|side| side.path.ends_with("d-isolated.mp4"))
        .unwrap();
    assert_eq!(isolated.matched_seconds(), 0.0);
    assert_eq!(isolated.unmatched_seconds(), isolated.duration_seconds);
    eprintln!(
        "Compilation: {:.3}s matched across two independent peers, {:.3}s unmatched; isolated file remains unmatched",
        compilation.matched_seconds(),
        compilation.unmatched_seconds()
    );

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["compare-timelines", "--library-summary"])
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Library-wide direct evidence (not transitive)"));
    assert!(text.contains("Across peers:"));
    assert!(text.contains("d-isolated.mp4"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn persistent_fingerprints_reuse_content_and_recover_corrupt_entries() {
    use uncopy_core::{scan_excerpts_cached, scan_timelines_cached};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache_dir = root.join("cache");
    rate_fixture_source(root, &[(85171, 48)]);
    let a = root.join("a-source.mp4");
    let b = root.join("b-copy.mp4");
    std::fs::copy(&a, &b).unwrap();
    let options = ExcerptOptions {
        sampling: ExcerptSampling::Dense,
        ..Default::default()
    };
    let cold = scan_excerpts_cached([&a, &b], options, &cache_dir);
    assert!(cold.issues.is_empty(), "{:?}", cold.issues);
    let stats = cold.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.hits,
            stats.misses,
            stats.decode_attempts,
            stats.writes
        ),
        (1, 1, 1, 1)
    );
    assert!(stats.warnings.is_empty(), "{:?}", stats.warnings);
    assert_eq!(cold.matches.len(), 1);
    let baseline = scan_excerpts_with_options([&a, &b], options);
    assert!(baseline.source_blake3.is_empty());
    let expected_hash = blake3::hash(&std::fs::read(&a).unwrap())
        .to_hex()
        .to_string();
    assert_eq!(cold.source_blake3.len(), 2);
    assert!(
        cold.source_blake3
            .values()
            .all(|hash| hash == &expected_hash)
    );
    assert_eq!(
        format!("{:?}", cold.matches),
        format!("{:?}", baseline.matches)
    );

    let begin = std::time::Instant::now();
    let warm = scan_excerpts_cached([&a, &b], options, &cache_dir);
    let stats = warm.cache.as_ref().unwrap();
    assert!(warm.issues.is_empty());
    assert_eq!((stats.hits, stats.misses, stats.decode_attempts), (2, 0, 0));
    assert_eq!(format!("{:?}", warm.matches), format!("{:?}", cold.matches));
    eprintln!(
        "Warm scan: {} hits, {} decodes, {:?}",
        stats.hits,
        stats.decode_attempts,
        begin.elapsed()
    );

    assert_eq!(warm.source_blake3, cold.source_blake3);
    let export = |name: &str, fast: bool| {
        let path = root.join(name);
        let mut command = Command::new(env!("CARGO_BIN_EXE_uncopy"));
        command
            .args(["find-excerpts", "--sampling", "dense", "--cache-dir"])
            .arg(&cache_dir)
            .arg("--json-report")
            .arg(&path);
        if fast {
            command.arg("--fast-cache");
        }
        let output = command.args([&a, &b]).output().unwrap();
        assert!(output.status.success(), "{:?}", output);
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(path).unwrap()).unwrap()
    };
    let first = export("strict-a.json", false);
    let second = export("strict-b.json", false);
    assert_eq!(first["videos"][0]["source_blake3"], expected_hash);
    assert_eq!(first["videos"][1]["source_blake3"], expected_hash);
    let identity = first["matches"][0]["alignment_evidence_blake3"]
        .as_str()
        .unwrap();
    assert_eq!(identity.len(), 64);
    assert_eq!(first["matches"], second["matches"]);
    let fast = export("fast.json", true);
    assert!(fast["videos"][0].get("source_blake3").is_none());
    assert!(
        fast["matches"][0]
            .get("alignment_evidence_blake3")
            .is_none()
    );
    let renamed = root.join("z-renamed.mp4");
    std::fs::rename(&b, &renamed).unwrap();
    let report = scan_timelines_cached([&a, &renamed], options, &cache_dir);
    assert!(report.evidence.issues.is_empty());
    let stats = report.evidence.cache.as_ref().unwrap();
    assert_eq!((stats.hits, stats.decode_attempts), (2, 0));
    assert_eq!(report.pairs.len(), 1);
    assert_eq!(report.pairs[0].left.path, renamed.canonicalize().unwrap());

    // A changed file at the same path must not use its old fingerprint.
    rate_fixture_source(root, &[(85271, 48)]);
    let changed = scan_excerpts_cached([&a, &renamed], options, &cache_dir);
    assert!(changed.issues.is_empty(), "{:?}", changed.issues);
    let stats = changed.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.hits,
            stats.misses,
            stats.decode_attempts,
            stats.writes
        ),
        (1, 1, 1, 1)
    );
    assert!(changed.matches.is_empty(), "{:?}", changed.matches);

    // Every corrupt entry must be treated as a miss, not stale evidence.
    for entry in std::fs::read_dir(&cache_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ucfp") {
            std::fs::write(path, b"truncated").unwrap();
        }
    }
    let recovered = scan_excerpts_cached([&a, &renamed], options, &cache_dir);
    assert!(recovered.issues.is_empty());
    let stats = recovered.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.hits,
            stats.misses,
            stats.decode_attempts,
            stats.writes
        ),
        (0, 2, 2, 2)
    );
    assert_eq!(stats.warnings.len(), 2);
    assert!(recovered.matches.is_empty());
    let warm_again = scan_excerpts_cached([&a, &renamed], options, &cache_dir);
    assert_eq!(warm_again.cache.as_ref().unwrap().hits, 2);

    let standard = scan_excerpts_cached(
        [&a, &renamed],
        ExcerptOptions {
            sampling: ExcerptSampling::Standard,
            ..Default::default()
        },
        &cache_dir,
    );
    assert!(standard.issues.is_empty());
    let stats = standard.cache.as_ref().unwrap();
    assert_eq!((stats.hits, stats.misses, stats.decode_attempts), (0, 2, 2));

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--sampling", "dense", "--cache-dir"])
        .arg(&cache_dir)
        .arg(&a)
        .arg(&renamed)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("2 hits, 0 misses, 0 decode attempts")
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn persistent_cache_preserves_border_variants_and_has_safe_fallbacks() {
    use uncopy_core::scan_excerpts_cached;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "a.mp4", &[(86271, 12)]);
    filtered_copy(root, "a.mp4", "b.mp4", "pad=96:128:0:32:black");
    let paths = [root.join("a.mp4"), root.join("b.mp4")];
    let cache_dir = root.join("cache");
    let options = ExcerptOptions::default();
    let cold = scan_excerpts_cached(&paths, options, &cache_dir);
    assert!(cold.issues.is_empty(), "{:?}", cold.issues);
    assert_eq!(cold.matches.len(), 1);
    assert_eq!(cold.matches[0].spatial_match, SpatialMatch::BlackBorder);
    assert_eq!(cold.cache.as_ref().unwrap().writes, 2);
    let warm = scan_excerpts_cached(&paths, options, &cache_dir);
    assert_eq!(warm.cache.as_ref().unwrap().hits, 2);
    assert_eq!(format!("{:?}", warm.matches), format!("{:?}", cold.matches));

    let invalid_dir = root.join("not-a-directory");
    std::fs::write(&invalid_dir, b"not a directory").unwrap();
    let fallback = scan_excerpts_cached(&paths, options, &invalid_dir);
    assert!(fallback.issues.is_empty());
    let stats = fallback.cache.as_ref().unwrap();
    assert_eq!(stats.bypassed, 2);
    assert_eq!(stats.decode_attempts, 2);
    assert_eq!(stats.warnings.len(), 1);
    assert_eq!(
        format!("{:?}", fallback.matches),
        format!("{:?}", cold.matches)
    );

    let bypass = scan_excerpts_cached(
        &paths,
        ExcerptOptions {
            crop_search: true,
            ..Default::default()
        },
        &cache_dir,
    );
    assert!(bypass.issues.is_empty());
    let stats = bypass.cache.as_ref().unwrap();
    assert_eq!(
        (stats.hits, stats.bypassed, stats.decode_attempts),
        (0, 2, 2)
    );
    assert!(stats.bypass_reason.is_some());
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn incremental_inventory_skips_hashes_and_probes_and_recovers() {
    use uncopy_core::{CacheValidation, scan_excerpts_cached_with_validation};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache_dir = root.join("cache");
    rate_fixture_source(root, &[(87171, 48)]);
    let a = root.join("a-source.mp4");
    let b = root.join("b-copy.mp4");
    std::fs::copy(&a, &b).unwrap();
    let options = ExcerptOptions {
        sampling: ExcerptSampling::Dense,
        ..Default::default()
    };
    let scan = |paths: &[&Path], validation| {
        let report = scan_excerpts_cached_with_validation(paths, options, &cache_dir, validation);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        report
    };
    let strict = scan(&[&a, &b], CacheValidation::Strict);
    let stats = strict.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.inventory_hits,
            stats.source_hashes,
            stats.duration_probes
        ),
        (0, 3, 2)
    );
    assert_eq!(stats.inventory_writes, 2);

    let verified = scan(&[&a, &b], CacheValidation::Strict);
    let stats = verified.cache.as_ref().unwrap();
    assert_eq!(
        (stats.inventory_hits, stats.source_hashes, stats.hits),
        (2, 2, 2)
    );
    assert_eq!(
        (
            stats.duration_probes,
            stats.inventory_writes,
            stats.decode_attempts
        ),
        (0, 0, 0)
    );
    assert_eq!(verified.source_blake3.len(), 2);
    assert_eq!(verified.source_blake3, strict.source_blake3);
    assert_eq!(
        format!("{:?}", verified.matches),
        format!("{:?}", strict.matches)
    );

    let begin = std::time::Instant::now();
    let fast = scan(&[&a, &b], CacheValidation::Fast);
    let stats = fast.cache.as_ref().unwrap();
    assert_eq!(
        (stats.inventory_hits, stats.hits, stats.decode_attempts),
        (2, 2, 0)
    );
    assert_eq!(
        (
            stats.source_hashes,
            stats.source_bytes_hashed,
            stats.duration_probes
        ),
        (0, 0, 0)
    );
    assert_eq!(
        format!("{:?}", fast.matches),
        format!("{:?}", strict.matches)
    );
    eprintln!(
        "Fast inventory warm scan: {} inventory hits, {} source bytes hashed, {} probes, {} decodes, {:?}",
        stats.inventory_hits,
        stats.source_bytes_hashed,
        stats.duration_probes,
        stats.decode_attempts,
        begin.elapsed()
    );

    let renamed = root.join("z-renamed.mp4");
    std::fs::rename(&b, &renamed).unwrap();
    let report = scan(&[&a, &renamed], CacheValidation::Fast);
    let stats = report.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.inventory_hits,
            stats.source_hashes,
            stats.duration_probes,
            stats.hits,
            stats.decode_attempts
        ),
        (1, 1, 1, 2, 0)
    );

    rate_fixture_source(root, &[(87271, 56)]);
    let changed = scan(&[&a, &renamed], CacheValidation::Fast);
    let stats = changed.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.inventory_hits,
            stats.source_hashes,
            stats.duration_probes,
            stats.decode_attempts
        ),
        (1, 2, 1, 1)
    );
    assert!(changed.matches.is_empty());

    for entry in std::fs::read_dir(cache_dir.join("inventory-v1")).unwrap() {
        std::fs::write(entry.unwrap().path(), b"broken inventory").unwrap();
    }
    let recovered = scan(&[&a, &renamed], CacheValidation::Fast);
    let stats = recovered.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.inventory_hits,
            stats.source_hashes,
            stats.duration_probes,
            stats.hits,
            stats.decode_attempts
        ),
        (0, 2, 2, 2, 0)
    );
    assert_eq!(stats.warnings.len(), 2);

    // A missing thumbnail entry must rehash and probe before rebuilding,
    // even if the inventory was otherwise valid.
    for entry in std::fs::read_dir(&cache_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "ucfp") {
            std::fs::remove_file(path).unwrap();
        }
    }
    let rebuilt = scan(&[&a, &renamed], CacheValidation::Fast);
    let stats = rebuilt.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.inventory_hits,
            stats.source_hashes,
            stats.duration_probes,
            stats.decode_attempts
        ),
        (2, 4, 2, 2)
    );

    // Inventory records do not resurrect deleted inputs or add files
    // outside the requested roots.
    std::fs::remove_file(&renamed).unwrap();
    let only = scan(&[root], CacheValidation::Fast);
    assert_eq!(only.video_durations.len(), 1);
    assert!(only.matches.is_empty());
    assert_eq!(only.cache.as_ref().unwrap().inventory_hits, 1);

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--sampling",
            "dense",
            "--fast-cache",
            "--cache-dir",
        ])
        .arg(&cache_dir)
        .arg(&a)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("1 inventory hits, 0 source hashes, 0 bytes hashed, 0 duration probes"));
    assert!(text.contains("Fast cache trusts file metadata"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn parallel_scan_preserves_evidence_and_cache_reuse() {
    use std::sync::Mutex;
    use uncopy_core::{CacheValidation, ScanExecution, ScanProgress, scan_excerpts_with_execution};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    rate_fixture_source(root, &[(97171, 48)]);
    let a = root.join("a-source.mp4");
    let b = root.join("b-copy.mp4");
    let c = root.join("c-rotated.mp4");
    std::fs::copy(&a, &b).unwrap();
    filtered_copy(root, "a-source.mp4", "c-rotated.mp4", "transpose=clock");
    let paths = [&a, &b, &c];
    let options = ExcerptOptions {
        sampling: ExcerptSampling::Dense,
        ..Default::default()
    };
    let baseline = scan_excerpts_with_options(paths, options);
    assert!(baseline.issues.is_empty(), "{:?}", baseline.issues);
    assert_eq!(baseline.matches.len(), 3);

    let events = Mutex::new(Vec::new());
    let observe = |event| events.lock().unwrap().push(event);
    let cache_dir = root.join("cache");
    let parallel = scan_excerpts_with_execution(
        paths,
        options,
        Some(&cache_dir),
        CacheValidation::Strict,
        ScanExecution {
            jobs: 4,
            progress: Some(&observe),
        },
    );
    assert!(parallel.issues.is_empty(), "{:?}", parallel.issues);
    assert_eq!(
        format!("{:?}", parallel.matches),
        format!("{:?}", baseline.matches)
    );
    assert_eq!(parallel.metrics.jobs, 4);
    assert_eq!(parallel.metrics.discovered_files, 3);
    assert_eq!(parallel.metrics.matching.len(), 2);
    for (serial, concurrent) in baseline
        .metrics
        .matching
        .iter()
        .zip(&parallel.metrics.matching)
    {
        assert_eq!(serial.query_samples, concurrent.query_samples);
        assert_eq!(serial.rgb_comparisons, concurrent.rgb_comparisons);
        assert_eq!(serial.posting_candidates, concurrent.posting_candidates);
        assert_eq!(serial.tree_nodes_tested, concurrent.tree_nodes_tested);
        assert_eq!(serial.tree_nodes_pruned, concurrent.tree_nodes_pruned);
        assert_eq!(
            serial.tree_leaf_memberships,
            concurrent.tree_leaf_memberships
        );
        assert_eq!(
            serial.tree_pruned_memberships,
            concurrent.tree_pruned_memberships
        );
        assert_eq!(
            serial.lower_bound_rejections,
            concurrent.lower_bound_rejections
        );
        assert_eq!(
            concurrent.posting_candidates,
            concurrent.rgb_comparisons + concurrent.lower_bound_rejections
        );
        assert_eq!(serial.offset_candidates, concurrent.offset_candidates);
        assert_eq!(serial.suppressed_lookups, concurrent.suppressed_lookups);
    }
    assert!(parallel.metrics.fingerprint_bytes > 0);
    let stats = parallel.cache.as_ref().unwrap();
    assert_eq!((stats.hits, stats.decode_attempts, stats.writes), (1, 2, 2));

    let events = events.into_inner().unwrap();
    assert!(events.iter().any(|e| matches!(
        e,
        ScanProgress::MatchProgress {
            phase: "retrieve",
            ..
        }
    )));
    assert!(events.iter().any(|e| matches!(
        e,
        ScanProgress::MatchProgress {
            phase: "verify",
            ..
        }
    )));
    for stage in [
        "Inspect/hash/probe",
        "Load/decode fingerprints",
        "Match 4 Hz",
        "Match 8 Hz",
    ] {
        let completed: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                ScanProgress::FileFinished {
                    stage: name,
                    completed,
                    total,
                    ..
                } if *name == stage => {
                    assert_eq!(*total, 3);
                    Some(*completed)
                }
                _ => None,
            })
            .collect();
        assert_eq!(completed, vec![1, 2, 3]);
    }

    let warm = scan_excerpts_with_execution(
        paths,
        options,
        Some(&cache_dir),
        CacheValidation::Fast,
        ScanExecution {
            jobs: 4,
            progress: None,
        },
    );
    assert!(warm.issues.is_empty(), "{:?}", warm.issues);
    let stats = warm.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.hits,
            stats.inventory_hits,
            stats.source_hashes,
            stats.decode_attempts
        ),
        (3, 3, 0, 0)
    );
    assert_eq!(
        format!("{:?}", warm.matches),
        format!("{:?}", baseline.matches)
    );
    eprintln!(
        "Parallel fixture: 3 paths, 2 cold decodes, 0 warm decodes; scan wall times sequential {:.3}s, cold cached {:.3}s, warm cached {:.3}s",
        baseline.metrics.elapsed.as_secs_f64(),
        parallel.metrics.elapsed.as_secs_f64(),
        warm.metrics.elapsed.as_secs_f64(),
    );

    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--jobs",
            "4",
            "--sampling",
            "dense",
            "--cache-dir",
        ])
        .arg(&cache_dir)
        .arg("--fast-cache")
        .args(paths)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("Scan statistics: 4 workers, 3 discovered"));
    assert!(stdout.contains("Fingerprint buffers:"));
    assert!(stderr.contains("Load/decode fingerprints"));
    assert!(stderr.contains("3/3"));
    let quiet = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "compare-timelines",
            "--jobs",
            "2",
            "--no-progress",
            "--cache-dir",
        ])
        .arg(&cache_dir)
        .arg("--fast-cache")
        .args(paths)
        .output()
        .unwrap();
    assert!(quiet.status.success(), "{:?}", quiet);
    assert!(quiet.stderr.is_empty(), "{:?}", quiet);
    assert!(String::from_utf8_lossy(&quiet.stdout).contains("Reconstruct timelines"));
    let json = root.join("evidence.json");
    let summary = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--sampling", "dense", "--cache-dir"])
        .arg(&cache_dir)
        .args(["--fast-cache", "--summary", "--json-report"])
        .arg(&json)
        .args(paths)
        .output()
        .unwrap();
    assert!(summary.status.success(), "{:?}", summary);
    let stdout = String::from_utf8_lossy(&summary.stdout);
    assert!(stdout.contains("3 directly evidenced file pairs; 3 interval candidates"));
    assert!(stdout.contains("union coverage"));
    assert!(stdout.contains("3 review groups across all direct pairs; every candidate retained."));
    let data = std::fs::read_to_string(&json).unwrap();
    assert!(data.contains("\"schema_version\":1"));
    assert!(data.contains("\"aligned_positions\":["));
    assert!(data.contains("\"relative_error\":"));
    assert!(data.contains("\"lower_bound_rejections\":"));
    assert!(data.contains("\"partial_videos\":["));
    assert!(data.contains("\"half_second\":"));
    assert!(data.contains("\"one_second\":"));
    assert!(data.contains("\"pair_rank\":1"));
    assert!(data.contains("\"higher_scored_overlap\":false"));
    assert!(data.contains("\"review_groups\":["));
    assert!(data.contains("\"representative_match_index\":0"));
    assert!(data.contains("\"member_match_indices\":[0]"));
    assert!(data.contains("\"member_match_indices\":[1]"));
    assert!(data.contains("\"member_match_indices\":[2]"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn decoder_profiles_isolate_cache_and_report_timestamp_progress() {
    use std::sync::Mutex;
    use uncopy_core::{
        CacheValidation, DecodeOptions, ScanExecution, ScanProgress, scan_excerpts_with_decoder,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    rate_fixture_source(root, &[(98171, 48)]);
    filtered_copy(root, "a-source.mp4", "b-rotated.mp4", "transpose=clock");
    let paths = [root.join("a-source.mp4"), root.join("b-rotated.mp4")];
    let cache_dir = root.join("cache");
    let options = ExcerptOptions {
        sampling: ExcerptSampling::Dense,
        ..Default::default()
    };
    let events = Mutex::new(Vec::new());
    let observe = |event| events.lock().unwrap().push(event);
    let scan = |decoder| {
        scan_excerpts_with_decoder(
            &paths,
            options,
            Some(&cache_dir),
            CacheValidation::Strict,
            ScanExecution {
                jobs: 2,
                progress: Some(&observe),
            },
            decoder,
        )
    };
    let reference = scan(DecodeOptions::default());
    assert!(reference.issues.is_empty(), "{:?}", reference.issues);
    assert_eq!(reference.matches.len(), 1);
    assert_eq!(reference.cache.as_ref().unwrap().decode_attempts, 2);
    assert!((reference.metrics.source_video_seconds - 12.0).abs() <= 0.1);
    assert!(reference.metrics.decoded_video_seconds > 11.0);
    assert!(!reference.metrics.decoder_worker_time.is_zero());
    assert!(!reference.metrics.fingerprint_worker_time.is_zero());
    assert_eq!(reference.metrics.decode_jobs, 2);

    events.lock().unwrap().clear();
    let limited_cold = scan_excerpts_with_decoder(
        &paths,
        options,
        Some(&root.join("limited-cache")),
        CacheValidation::Strict,
        ScanExecution {
            jobs: 2,
            progress: Some(&observe),
        },
        DecodeOptions {
            decode_jobs: Some(1),
            ..Default::default()
        },
    );
    assert!(limited_cold.issues.is_empty(), "{:?}", limited_cold.issues);
    assert_eq!(limited_cold.metrics.decode_jobs, 1);
    assert_eq!(limited_cold.cache.as_ref().unwrap().decode_attempts, 2);
    assert_eq!(
        format!("{:?}", limited_cold.matches),
        format!("{:?}", reference.matches)
    );
    {
        let events = events.lock().unwrap();
        let mut active = 0;
        let mut peak = 0;
        for event in events.iter() {
            match event {
                ScanProgress::FileStarted {
                    stage: "Load/decode fingerprints",
                    ..
                } => {
                    active += 1;
                    peak = peak.max(active);
                }
                ScanProgress::FileFinished {
                    stage: "Load/decode fingerprints",
                    ..
                } => active -= 1,
                _ => {}
            }
        }
        assert_eq!((active, peak), (0, 1));
    }

    let limited = scan(DecodeOptions {
        decode_jobs: Some(1),
        ..Default::default()
    });
    assert!(limited.issues.is_empty(), "{:?}", limited.issues);
    assert_eq!(limited.metrics.jobs, 2);
    assert_eq!(limited.metrics.decode_jobs, 1);
    assert_eq!(limited.cache.as_ref().unwrap().hits, 2);
    assert_eq!(limited.metrics.decoder_processes, 0);
    assert_eq!(
        format!("{:?}", limited.matches),
        format!("{:?}", reference.matches)
    );

    let threaded = scan(DecodeOptions {
        decoder_threads: 2,
        ..Default::default()
    });
    assert!(threaded.issues.is_empty(), "{:?}", threaded.issues);
    assert_eq!(threaded.cache.as_ref().unwrap().decode_attempts, 2);
    assert_eq!(
        format!("{:?}", threaded.matches),
        format!("{:?}", reference.matches)
    );
    let threaded_warm = scan(DecodeOptions {
        decoder_threads: 2,
        ..Default::default()
    });
    assert_eq!(threaded_warm.cache.as_ref().unwrap().hits, 2);
    assert_eq!(threaded_warm.metrics.decoder_processes, 0);
    assert_eq!(
        format!("{:?}", threaded_warm.matches),
        format!("{:?}", reference.matches)
    );

    let scaled = DecodeOptions {
        scale_first: true,
        ..Default::default()
    };
    let experimental = scan(scaled);
    assert!(experimental.issues.is_empty(), "{:?}", experimental.issues);
    assert_eq!(experimental.cache.as_ref().unwrap().decode_attempts, 2);
    assert_eq!(experimental.matches.len(), 1, "{:?}", experimental.matches);
    assert_eq!(
        experimental.matches[0].transform,
        reference.matches[0].transform
    );
    assert_eq!(
        experimental.matches[0].aligned_positions,
        reference.matches[0].aligned_positions
    );
    assert_eq!(experimental.metrics.decoder, scaled);
    let warm = scan(scaled);
    assert_eq!(warm.cache.as_ref().unwrap().hits, 2);
    assert_eq!(warm.metrics.decoded_video_seconds, 0.0);
    assert!(warm.metrics.decoder_worker_time.is_zero());
    assert!(warm.metrics.fingerprint_worker_time.is_zero());
    let original = scan(DecodeOptions {
        recover_partial: true,
        ..Default::default()
    });
    assert!(original.partial_videos.is_empty());
    assert!(original.issues.is_empty());
    assert_eq!(original.cache.as_ref().unwrap().hits, 2);
    assert_eq!(
        format!("{:?}", original.matches),
        format!("{:?}", reference.matches)
    );

    let events = events.into_inner().unwrap();
    assert!(
        events.iter().any(
            |e| matches!(e, ScanProgress::VideoPlan { total_seconds } if *total_seconds > 11.0)
        )
    );
    assert!(events.iter().any(|e| matches!(e, ScanProgress::VideoProgress { seconds, samples, .. } if *seconds > 5.0 && *samples >= 40)));
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--sampling",
            "dense",
            "--scale-first",
            "--cache-dir",
        ])
        .arg(&cache_dir)
        .args(&paths)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("scale_first: true"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("100.0% duration-weighted work"));
}

#[cfg(unix)]
#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn partial_decode_is_reported_but_never_cached_as_complete() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    rate_fixture_source(root, &[(98171, 48)]);
    let source = root.join("a-source.mp4");
    let copy = root.join("b-copy.mp4");
    std::fs::copy(&source, &copy).unwrap();
    let cache = root.join("cache");
    let wrapper = root.join("ffmpeg");
    std::fs::write(
        &wrapper,
        r#"#!/bin/sh
if [ "$1" = "-version" ]; then
    exec "$UNCOPY_TEST_FFMPEG" "$@"
fi
"$UNCOPY_TEST_FFMPEG" "$@" || exit $?
echo "injected decoder failure after output" >&2
exit 1
"#,
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ffmpeg = Command::new("sh")
        .args(["-c", "command -v ffmpeg"])
        .output()
        .unwrap();
    assert!(ffmpeg.status.success());
    let ffmpeg = String::from_utf8(ffmpeg.stdout).unwrap();
    let old_path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(root.to_path_buf()).chain(std::env::split_paths(&old_path)),
    )
    .unwrap();
    let json = root.join("partial.json");
    let result = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args([
            "find-excerpts",
            "--sampling",
            "dense",
            "--recover-partial",
            "--summary",
            "--cache-dir",
        ])
        .arg(&cache)
        .arg("--json-report")
        .arg(&json)
        .args([&source, &copy])
        .env("PATH", path)
        .env("UNCOPY_TEST_FFMPEG", ffmpeg.trim())
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        stdout.contains("0 successfully analyzed, 1 interval matches"),
        "{stdout}"
    );
    assert!(stdout.contains("Partial decodes: 2"), "{stdout}");
    assert!(stdout.contains("0 writes"), "{stdout}");
    let evidence = std::fs::read_to_string(json).unwrap();
    assert!(evidence.contains("\"partial_videos\":["));
    assert!(evidence.contains("injected decoder failure after output"));
    assert!(!std::fs::read_dir(&cache).unwrap().any(|entry| {
        entry
            .unwrap()
            .path()
            .extension()
            .is_some_and(|ext| ext == "ucfp")
    }));
    let complete = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--sampling", "dense", "--cache-dir"])
        .arg(&cache)
        .args([&source, &copy])
        .output()
        .unwrap();
    assert!(complete.status.success(), "{complete:?}");
    let stdout = String::from_utf8_lossy(&complete.stdout);
    assert!(
        stdout.contains("2 successfully analyzed, 1 interval matches"),
        "{stdout}"
    );
    assert!(stdout.contains("1 writes"), "{stdout}");
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn filter_graph_reinitialization_preserves_timestamps_and_cache() {
    use uncopy_core::{CacheValidation, scan_excerpts_cached_with_validation};

    for (second_scale, second_format, gap) in
        [("160:96", "yuv420p", false), ("96:64", "yuv444p", true)]
    {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (seed, name, scale, format) in [
            (521_u32, "first.ts", "96:64", "yuv420p"),
            (873_u32, "second.ts", second_scale, second_format),
        ] {
            write_scenes(root, &[(seed, 24)], 1);
            let filter = format!("scale={scale}");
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
                "-vf",
                &filter,
                "-c:v",
                "libx264",
                "-threads",
                "1",
                "-pix_fmt",
                format,
                "-f",
                "mpegts",
                root.join(name).to_str().unwrap(),
            ]);
        }
        let manifest = if gap {
            "file first.ts\nduration 5.0\nfile second.ts\n"
        } else {
            "file first.ts\nfile second.ts\n"
        };
        std::fs::write(root.join("concat.txt"), manifest).unwrap();
        let source = root.join("a-change.mkv");
        ffmpeg(&[
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            root.join("concat.txt").to_str().unwrap(),
            "-c",
            "copy",
            source.to_str().unwrap(),
        ]);
        let copy = root.join("b-copy.mkv");
        std::fs::copy(&source, &copy).unwrap();
        let cache = root.join("cache");
        let paths = [&source, &copy];
        let options = ExcerptOptions {
            sampling: ExcerptSampling::Dense,
            ..Default::default()
        };
        let report =
            scan_excerpts_cached_with_validation(paths, options, &cache, CacheValidation::Strict);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert_eq!(report.timeline_recovered.len(), 2);
        assert_eq!(report.metrics.decoder_processes, 2);
        assert_eq!(report.metrics.decoded_samples, 96);
        assert!(report.partial_videos.is_empty());
        assert_eq!(report.video_durations.len(), 2);
        assert_eq!(report.metrics.fingerprint_samples, 96);
        assert_eq!(report.cache.as_ref().unwrap().writes, 1);
        assert_eq!(report.cache.as_ref().unwrap().hits, 1);
        let streamed = uncopy_core::scan_excerpts_with_decoder(
            paths,
            options,
            Some(&cache),
            CacheValidation::Strict,
            Default::default(),
            uncopy_core::DecodeOptions {
                stream_grids: true,
                ..Default::default()
            },
        );
        assert_eq!(streamed.timeline_recovered, report.timeline_recovered);
        assert_eq!(streamed.metrics.decoder_processes, 2);
        assert_eq!(
            format!("{:?}", streamed.matches),
            format!("{:?}", report.matches)
        );
        let last = if gap { 7.875 } else { 5.875 };
        assert!(
            report.matches.iter().any(|m| m
                .aligned_positions
                .iter()
                .any(|&(a, b)| { (a - last).abs() < 0.001 && (b - last).abs() < 0.001 })),
            "{:?}",
            report.matches
        );
        if gap {
            assert!(
                report.matches.iter().all(|m| {
                    m.left_interval.end_seconds <= 3.01 || m.left_interval.start_seconds >= 4.99
                }),
                "matches must not bridge the unsampled gap"
            );
        }
        let warm =
            scan_excerpts_cached_with_validation(paths, options, &cache, CacheValidation::Fast);
        assert!(warm.issues.is_empty(), "{:?}", warm.issues);
        assert_eq!(warm.timeline_recovered, report.timeline_recovered);
        assert_eq!(warm.cache.as_ref().unwrap().hits, 2);
        assert_eq!(warm.cache.as_ref().unwrap().decode_attempts, 0);
        assert_eq!(warm.metrics.decoder_processes, 0);
        assert_eq!(warm.metrics.decoded_samples, 0);
        assert_eq!(
            format!("{:?}", warm.matches),
            format!("{:?}", report.matches)
        );
        let log = root.join("native.log");
        let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .args(["find-excerpts", "--sampling", "dense", "--cache-dir"])
            .arg(&cache)
            .args(["--fast-cache", "--summary", "--json-report"])
            .arg(root.join("recovered.json"))
            .arg("--log-file")
            .arg(&log)
            .args(paths)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("Timeline-preserving decodes: 2"));
        let evidence = std::fs::read_to_string(root.join("recovered.json")).unwrap();
        let recovered = evidence.split_once("\"timeline_recovered\":[").unwrap().1;
        let recovered = recovered.split_once(']').unwrap().0;
        assert!(recovered.contains("a-change.mkv"));
        assert!(recovered.contains("b-copy.mkv"));
        let native = std::fs::read_to_string(&log).unwrap();
        assert!(native.contains("uncopy: Discovery"));
        assert!(native.contains("Timeline-preserving decodes: 2"));
        assert!(native.contains("Buffers:"));
        assert!(native.contains("Worker elapsed sums:"));
        assert!(evidence.contains("\"retrieve_worker_seconds\":"));
        assert!(evidence.contains("\"verify_worker_seconds\":"));
        assert!(native.contains("JSON evidence written"));
        let refused = Command::new(env!("CARGO_BIN_EXE_uncopy"))
            .args(["find-excerpts", "--log-file"])
            .arg(&log)
            .args(paths)
            .output()
            .unwrap();
        assert!(!refused.status.success());
        assert_eq!(std::fs::read_to_string(log).unwrap(), native);
    }
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn native_detail_verifies_identical_video_frames() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    episode(root, "detail-a.mp4", &[(731, 20)]);
    std::fs::copy(root.join("detail-a.mp4"), root.join("detail-b.mp4")).unwrap();
    let report = compare_pair(root, "detail-a.mp4", "detail-b.mp4");
    let m = report
        .matches
        .iter()
        .min_by_key(|m| m.review.pair_rank)
        .unwrap();
    let detail = uncopy_core::verify_detail(m, report.video_durations[&m.right]).unwrap();
    assert_eq!(detail.baseline.len(), 7);
    assert!(detail.baseline_cosine.unwrap() > 0.99);
    assert!(detail.baseline.iter().all(|s| s.rgb_mae == 0.0));
    assert!(detail.trials.is_empty());
    let json = root.join("evidence.json");
    let sidecar = root.join("detail.json");
    let output = Command::new(env!("CARGO_BIN_EXE_uncopy"))
        .args(["find-excerpts", "--json-report"])
        .arg(&json)
        .arg("--detail-report")
        .arg(&sidecar)
        .arg(root.join("detail-a.mp4"))
        .arg(root.join("detail-b.mp4"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let evidence = std::fs::read_to_string(json).unwrap();
    let detail = std::fs::read_to_string(sidecar).unwrap();
    assert!(evidence.contains("\"matches\":["));
    assert!(detail.contains("\"selection\":\"highest_ranked_per_direct_pair\""));
    assert!(detail.contains("\"match_index\":0"));
    assert!(detail.contains("\"local_motion\":{"));
    assert!(detail.contains("\"review_hint\":{"));
    assert!(detail.contains("\"complete\":true"));
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn streaming_preserves_every_thumbnail_and_timestamp_with_borders_and_vfr() {
    use uncopy_core::{CacheValidation, DecodeOptions, scan_excerpts_with_decoder};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    rate_fixture_source(root, &[(88171, 48)]);
    filtered_copy(
        root,
        "a-source.mp4",
        "b-padded.mp4",
        "pad=128:64:16:0:black",
    );
    ffmpeg(&[
        "-i",
        root.join("a-source.mp4").to_str().unwrap(),
        "-vf",
        r"select=not(eq(mod(n\,4)\,1)),transpose=clock",
        "-fps_mode",
        "vfr",
        "-c:v",
        "mpeg4",
        "-q:v",
        "3",
        root.join("c-turn.mkv").to_str().unwrap(),
    ]);
    let scan = |stream_grids, crop_search| {
        let cache = root.join(if stream_grids { "pipe" } else { "direct" });
        let result = scan_excerpts_with_decoder(
            [root],
            ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                crop_search,
                ..Default::default()
            },
            Some(&cache),
            CacheValidation::Strict,
            Default::default(),
            DecodeOptions {
                stream_grids,
                recover_partial: true,
                ..Default::default()
            },
        );
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert!(!result.matches.is_empty());
        result
    };
    let direct = scan(false, false);
    let piped = scan(true, false);
    assert_eq!(
        format!("{:?}", direct.matches),
        format!("{:?}", piped.matches)
    );
    assert!(piped.metrics.grid_spool_bytes > 0);
    assert!(piped.metrics.grid_spool_bytes < direct.metrics.grid_spool_bytes);
    let payloads = |dir: &str| {
        let mut data = Vec::new();
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|x| x == "ucfp") {
                let bytes = std::fs::read(path).unwrap();
                // Only the profile-dependent key and checksum may differ.
                data.push(bytes[40..bytes.len() - 32].to_vec());
            }
        }
        assert_eq!(data.len(), 3);
        data.sort();
        data
    };
    assert_eq!(payloads("pipe"), payloads("direct"));
    let warm = scan(true, false);
    assert_eq!(warm.metrics.decoder_processes, 0);
    assert_eq!(warm.metrics.grid_spool_bytes, 0);
    let crop = scan(true, true);
    assert_eq!(
        crop.metrics.grid_spool_bytes,
        direct.metrics.grid_spool_bytes
    );
    assert_eq!(
        format!("{:?}", crop.matches),
        format!("{:?}", scan(false, true).matches)
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn resumable_software_profile_replays_full_and_padded_fingerprints_exactly() {
    use uncopy_core::{CacheValidation, DecodeOptions, scan_excerpts_with_decoder};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    // 96 distinct scenes repeated three times at 24 fps = 12 seconds.
    write_scenes(root, &[(88171, 96)], 3);
    for (name, filter) in [
        ("a-source.mp4", "setsar=1"),
        ("b-padded.mp4", "pad=128:64:16:0:black,setsar=1"),
    ] {
        ffmpeg(&[
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "96x64",
            "-framerate",
            "24",
            "-i",
            root.join("source.rgb").to_str().unwrap(),
            "-vf",
            filter,
            "-c:v",
            "libx264",
            "-threads",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "48",
            "-bf",
            "3",
            "-sc_threshold",
            "0",
            root.join(name).to_str().unwrap(),
        ]);
    }
    let inputs = [root.join("a-source.mp4"), root.join("b-padded.mp4")];
    let scan = |checkpoint_seconds, checkpoint_batch_windows, checkpoint_continuous, dir: &str| {
        scan_excerpts_with_decoder(
            &inputs,
            ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                ..Default::default()
            },
            Some(&root.join(dir)),
            CacheValidation::Strict,
            Default::default(),
            DecodeOptions {
                checkpoint_seconds,
                checkpoint_batch_windows,
                checkpoint_continuous,
                ..Default::default()
            },
        )
    };
    let reference = scan(None, None, false, "reference");
    assert!(reference.issues.is_empty(), "{:?}", reference.issues);
    assert!(!reference.matches.is_empty());
    let resumed = scan(Some(5), None, false, "resumable");
    assert!(resumed.issues.is_empty(), "{:?}", resumed.issues);
    assert_eq!(resumed.metrics.decoder_processes, 6);
    let stats = resumed.cache.as_ref().unwrap();
    assert_eq!(
        (
            stats.segment_hits,
            stats.segment_decodes,
            stats.segment_writes
        ),
        (0, 6, 6)
    );
    assert!(stats.segment_bytes > 0);
    assert_eq!(
        format!("{:?}", reference.matches),
        format!("{:?}", resumed.matches)
    );
    assert_eq!(
        reference.metrics.fingerprint_samples,
        resumed.metrics.fingerprint_samples
    );
    let payloads = |dir: &str| {
        let mut data = Vec::new();
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|x| x == "ucfp") {
                let bytes = std::fs::read(path).unwrap();
                data.push(bytes[40..bytes.len() - 32].to_vec());
            }
        }
        assert_eq!(data.len(), 2);
        data.sort();
        data
    };
    assert_eq!(payloads("reference"), payloads("resumable"));
    let batched = scan(Some(5), Some(3), false, "batched");
    assert!(batched.issues.is_empty(), "{:?}", batched.issues);
    assert_eq!(payloads("reference"), payloads("batched"));
    assert_eq!(
        format!("{:?}", reference.matches),
        format!("{:?}", batched.matches)
    );
    let batch_stats = batched.cache.as_ref().unwrap();
    assert_eq!(stats.segment_verification_batches, 6);
    assert_eq!(batch_stats.segment_verification_batches, 2);
    assert_eq!(stats.source_hashes - batch_stats.source_hashes, 4);
    // Inspection and the final post-assembly cache guard remain. The only
    // extra non-batch hash is the pre-decoding verification for each source.
    let reference_hashes = reference.cache.as_ref().unwrap().source_hashes;
    assert_eq!(
        stats.source_hashes,
        reference_hashes + 2 + stats.segment_verification_batches
    );
    assert_eq!(
        batch_stats.source_hashes,
        reference_hashes + 2 + batch_stats.segment_verification_batches
    );
    assert_eq!(
        std::fs::read_dir(root.join("resumable/raw-checkpoints-v2"))
            .unwrap()
            .count(),
        0
    );
    let continuous = scan(Some(5), Some(3), true, "continuous");
    assert!(continuous.issues.is_empty(), "{:?}", continuous.issues);
    assert_eq!(continuous.metrics.decoder_processes, 2);
    assert_eq!(continuous.metrics.decoded_samples, 192);
    assert_eq!(continuous.cache.as_ref().unwrap().segment_decodes, 6);
    assert_eq!(payloads("reference"), payloads("continuous"));
    assert_eq!(
        format!("{:?}", reference.matches),
        format!("{:?}", continuous.matches)
    );
    let continuous_warm = scan(Some(5), Some(3), true, "continuous");
    assert!(continuous_warm.issues.is_empty());
    assert_eq!(continuous_warm.metrics.decoder_processes, 0);
    let warm = scan(Some(5), Some(3), false, "resumable");
    assert!(warm.issues.is_empty());
    assert_eq!(warm.metrics.decoder_processes, 0);
    assert_eq!(warm.cache.as_ref().unwrap().hits, 2);
    assert_eq!(
        format!("{:?}", warm.matches),
        format!("{:?}", reference.matches)
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn rational_cfr_checkpoints_preserve_fractional_tail_and_exact_fingerprints() {
    use uncopy_core::{CacheValidation, DecodeOptions, scan_excerpts_with_decoder};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_scenes(root, &[(22811, 150)], 3);
    for (rate, frames) in [
        ("25", "181"),
        ("30", "217"),
        ("24000/1001", "174"),
        ("30000/1001", "217"),
        ("60000/1001", "434"),
    ] {
        let work = root.join(rate.replace('/', "-"));
        std::fs::create_dir(&work).unwrap();
        let source = work.join("source.mp4");
        ffmpeg(&[
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "96x64",
            "-framerate",
            rate,
            "-i",
            root.join("source.rgb").to_str().unwrap(),
            "-frames:v",
            frames,
            "-vf",
            if rate == "30" {
                "setsar=1"
            } else {
                "pad=128:64:16:0:black,setsar=1"
            },
            "-c:v",
            "libx264",
            "-threads",
            "1",
            "-g",
            "48",
            "-bf",
            "3",
            "-sc_threshold",
            "0",
            "-pix_fmt",
            "yuv420p",
            source.to_str().unwrap(),
        ]);
        let duplicate = work.join("duplicate.mp4");
        std::fs::copy(&source, &duplicate).unwrap();
        for sampling in [ExcerptSampling::Standard, ExcerptSampling::Dense] {
            let reference_cache = work.join(format!("{sampling:?}-reference"));
            let resume_cache = work.join(format!("{sampling:?}-resume"));
            let scan =
                |checkpoint_seconds, checkpoint_continuous, decoder_threads, cache: &Path| {
                    scan_excerpts_with_decoder(
                        [&source, &duplicate],
                        ExcerptOptions {
                            sampling,
                            ..Default::default()
                        },
                        Some(cache),
                        CacheValidation::Strict,
                        Default::default(),
                        DecodeOptions {
                            checkpoint_seconds,
                            checkpoint_continuous,
                            decoder_threads,
                            ..Default::default()
                        },
                    )
                };
            let reference = scan(None, false, 1, &reference_cache);
            let resumed = scan(Some(5), false, 1, &resume_cache);
            assert!(
                reference.issues.is_empty(),
                "{rate}: {:?}",
                reference.issues
            );
            assert!(resumed.issues.is_empty(), "{rate}: {:?}", resumed.issues);
            assert!(!reference.matches.is_empty(), "{rate}");
            assert_eq!(resumed.metrics.decoder_processes, 2);
            assert_eq!(
                format!("{:?}", reference.matches),
                format!("{:?}", resumed.matches)
            );
            let payload = |cache: &Path| {
                let paths: Vec<_> = std::fs::read_dir(cache)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == "ucfp"))
                    .collect();
                assert_eq!(paths.len(), 1);
                let bytes = std::fs::read(&paths[0]).unwrap();
                bytes[40..bytes.len() - 32].to_vec()
            };
            assert_eq!(payload(&reference_cache), payload(&resume_cache), "{rate}");
            let warm = scan(Some(5), false, 1, &resume_cache);
            assert!(warm.issues.is_empty());
            assert_eq!(warm.metrics.decoder_processes, 0);

            let continuous_cache = work.join(format!("{sampling:?}-continuous"));
            let continuous = scan(Some(5), true, 1, &continuous_cache);
            assert!(
                continuous.issues.is_empty(),
                "{rate}: {:?}",
                continuous.issues
            );
            assert_eq!(continuous.metrics.decoder_processes, 1);
            assert_eq!(continuous.metrics.grid_spool_bytes, 0);
            for scan in [&resumed, &continuous] {
                let stats = scan.cache.as_ref().unwrap();
                // Only padded controls need to reread the published records.
                assert_eq!(
                    stats.segment_replay_bytes,
                    if rate == "30" { 0 } else { stats.segment_bytes }
                );
            }
            assert_eq!(continuous.cache.as_ref().unwrap().segment_decodes, 2);
            assert_eq!(
                payload(&reference_cache),
                payload(&continuous_cache),
                "{rate}"
            );
            assert_eq!(
                format!("{:?}", reference.matches),
                format!("{:?}", continuous.matches)
            );
            let warm = scan(Some(5), true, 1, &continuous_cache);
            assert!(warm.issues.is_empty());
            assert_eq!(warm.metrics.decoder_processes, 0);

            // Exercise B-frame seeking with both integral and fractional CFR.
            // Compare across thread counts, not merely against the same profile.
            if sampling == ExcerptSampling::Dense && matches!(rate, "30" | "30000/1001") {
                for threads in [2, 4, 8] {
                    for continuous in [false, true] {
                        let cache = work.join(format!("threaded-{threads}-{continuous}"));
                        let threaded = scan(Some(5), continuous, threads, &cache);
                        assert!(
                            threaded.issues.is_empty(),
                            "{rate} T{threads}: {:?}",
                            threaded.issues
                        );
                        assert_eq!(
                            threaded.metrics.decoder_processes,
                            if continuous { 1 } else { 2 }
                        );
                        assert_eq!(payload(&reference_cache), payload(&cache), "{rate}");
                        assert_eq!(
                            format!("{:?}", reference.matches),
                            format!("{:?}", threaded.matches)
                        );
                        let warm = scan(Some(5), continuous, threads, &cache);
                        assert!(warm.issues.is_empty());
                        assert_eq!(warm.metrics.decoder_processes, 0);
                        assert_eq!(
                            format!("{:?}", reference.matches),
                            format!("{:?}", warm.matches)
                        );
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires FFmpeg and ffprobe; run explicitly"]
fn automatic_checkpoints_keep_short_and_unsupported_sources_in_ordinary_cache() {
    use uncopy_core::{CacheValidation, DecodeOptions, scan_excerpts_with_decoder};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_scenes(root, &[(7719, 96)], 3);
    let inputs = [
        root.join("long.mp4"),
        root.join("short.mp4"),
        root.join("unsupported.mp4"),
    ];
    for (path, frames, codec) in [
        (&inputs[0], "288", "libx264"),
        (&inputs[1], "96", "libx264"),
        (&inputs[2], "288", "mpeg4"),
    ] {
        ffmpeg(&[
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgb24",
            "-video_size",
            "96x64",
            "-framerate",
            "24",
            "-i",
            root.join("source.rgb").to_str().unwrap(),
            "-frames:v",
            frames,
            "-c:v",
            codec,
            "-threads",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-g",
            "48",
            path.to_str().unwrap(),
        ]);
    }
    let scan = |inputs: &[PathBuf], cache: &Path, decoder| {
        scan_excerpts_with_decoder(
            inputs,
            ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                ..Default::default()
            },
            Some(cache),
            CacheValidation::Strict,
            Default::default(),
            decoder,
        )
    };
    let reference = scan(&inputs, &root.join("reference"), DecodeOptions::default());
    assert!(reference.issues.is_empty(), "{:?}", reference.issues);
    assert!(!reference.matches.is_empty());
    let cache = root.join("mixed-cache");
    let prime = scan(&inputs[1..], &cache, DecodeOptions::default());
    assert!(prime.issues.is_empty(), "{:?}", prime.issues);
    assert_eq!(prime.metrics.decoder_processes, 2);

    let decoder = DecodeOptions {
        checkpoint_seconds: Some(5),
        checkpoint_auto_min_seconds: Some(10),
        ..Default::default()
    };
    let mixed = scan(&inputs, &cache, decoder);
    assert!(mixed.issues.is_empty(), "{:?}", mixed.issues);
    let stats = mixed.cache.as_ref().unwrap();
    assert_eq!(stats.hits, 2);
    assert_eq!(stats.segment_decodes, 3);
    assert_eq!(mixed.metrics.decoder_processes, 3);
    assert_eq!(stats.checkpoint_sequential.len(), 2);
    assert_eq!(
        stats.checkpoint_sequential[&inputs[1]],
        "below_minimum_duration"
    );
    assert_eq!(
        stats.checkpoint_sequential[&inputs[2]],
        "unsupported_timeline"
    );
    assert_eq!(
        format!("{:?}", reference.matches),
        format!("{:?}", mixed.matches)
    );
    let payloads = |cache: &Path| {
        let mut data = Vec::new();
        for entry in std::fs::read_dir(cache).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "ucfp") {
                let bytes = std::fs::read(path).unwrap();
                data.push(bytes[40..bytes.len() - 32].to_vec());
            }
        }
        assert_eq!(data.len(), 3);
        data.sort();
        data
    };
    assert_eq!(payloads(&root.join("reference")), payloads(&cache));

    let warm = scan(&inputs, &cache, decoder);
    assert!(warm.issues.is_empty(), "{:?}", warm.issues);
    assert_eq!(warm.metrics.decoder_processes, 0);
    let warm_stats = warm.cache.as_ref().unwrap();
    assert_eq!(warm_stats.hits, 3);
    // Strict source hashes still run for all three files. Only the long
    // unsupported source needs another eligibility probe.
    assert_eq!(warm_stats.source_hashes, 3);
    assert_eq!(warm_stats.duration_probes, 1);
    assert_eq!(
        warm_stats.checkpoint_sequential,
        stats.checkpoint_sequential
    );
    assert_eq!(
        format!("{:?}", warm.matches),
        format!("{:?}", reference.matches)
    );

    // An ordinary scan can reuse only the two ordinary entries, never the
    // separate checkpoint fingerprint for the admitted long source.
    let ordinary = scan(&inputs, &cache, DecodeOptions::default());
    assert!(ordinary.issues.is_empty(), "{:?}", ordinary.issues);
    assert_eq!(ordinary.metrics.decoder_processes, 1);
    assert_eq!(ordinary.cache.as_ref().unwrap().hits, 2);
    assert_eq!(
        format!("{:?}", ordinary.matches),
        format!("{:?}", reference.matches)
    );
}

#[test]
#[ignore = "requires FFmpeg and ffprobe"]
fn continuous_repair_reuses_a_verified_island_across_a_short_match() {
    use std::fs;
    use uncopy_core::{
        CacheValidation, DecodeOptions, ScanExecution, ScanProgress, scan_excerpts_with_decoder,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("long.mp4");
    let short = root.join("short.mp4");
    write_scenes(root, &[(5789, 212)], 3);
    ffmpeg(&[
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgb24",
        "-video_size",
        "96x64",
        "-framerate",
        "24",
        "-i",
        root.join("source.rgb").to_str().unwrap(),
        "-vf",
        "pad=128:64:16:0:black,setsar=1",
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-g",
        "192",
        "-bf",
        "3",
        "-sc_threshold",
        "0",
        "-pix_fmt",
        "yuv420p",
        source.to_str().unwrap(),
    ]);
    // 5.5 s straddling the join at 15 s, re-encoded with a different GOP.
    ffmpeg(&[
        "-i",
        source.to_str().unwrap(),
        "-ss",
        "13",
        "-t",
        "5.5",
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-g",
        "12",
        "-pix_fmt",
        "yuv420p",
        short.to_str().unwrap(),
    ]);
    let cold = root.join("cold");
    let repair = root.join("repair");
    let snapshot = |event| {
        if let ScanProgress::VideoCoverage { path, seconds, .. } = event
            && path == source
            && seconds > 25.0
        {
            // The sixth record is still pending. Copy the first five as
            // if the process stopped, then damage two adjacent windows.
            let records = "raw-checkpoints-v2";
            for entry in fs::read_dir(cold.join(records)).unwrap() {
                let entry = entry.unwrap();
                let dest = repair.join(records).join(entry.file_name());
                for file in fs::read_dir(entry.path()).unwrap() {
                    let file = file.unwrap();
                    let name = file.file_name();
                    fs::create_dir_all(&dest).unwrap();
                    if name == "00005-00010.ucrg" {
                        continue;
                    } else if name == "00010-00015.ucrg" {
                        fs::write(dest.join(name), b"truncated").unwrap();
                    } else {
                        fs::copy(file.path(), dest.join(name)).unwrap();
                    }
                }
            }
        }
    };
    let scan = |cache: &Path, capture: bool| {
        scan_excerpts_with_decoder(
            [&source, &short],
            ExcerptOptions {
                sampling: ExcerptSampling::Dense,
                ..Default::default()
            },
            Some(cache),
            CacheValidation::Strict,
            ScanExecution {
                jobs: 1,
                progress: capture.then_some(&snapshot),
            },
            DecodeOptions {
                checkpoint_seconds: Some(5),
                checkpoint_continuous: true,
                checkpoint_batch_windows: Some(if capture { 1 } else { 4 }),
                decoder_threads: 2,
                ..Default::default()
            },
        )
    };
    let reference = scan(&cold, true);
    assert!(reference.issues.is_empty(), "{:?}", reference.issues);
    assert!(!reference.matches.is_empty());
    let repaired = scan(&repair, false);
    assert!(repaired.issues.is_empty(), "{:?}", repaired.issues);
    let stats = repaired.cache.as_ref().unwrap();
    assert_eq!(stats.warnings.len(), 1);
    assert_eq!((stats.segment_hits, stats.segment_decodes), (3, 5));
    // [4,15) and [24,26.5) on the long source plus the entire short clip.
    assert_eq!(repaired.metrics.decoder_processes, 3);
    assert_eq!(repaired.metrics.decoded_samples, 88 + 20 + 44);
    assert_eq!(repaired.metrics.grid_spool_bytes, 0);
    assert!(stats.segment_replay_bytes > stats.segment_bytes);
    assert_eq!(
        format!("{:?}", repaired.matches),
        format!("{:?}", reference.matches)
    );
    let fingerprints = |dir: &Path| {
        let mut files: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "ucfp"))
            .map(|p| fs::read(p).unwrap())
            .collect();
        assert_eq!(files.len(), 2);
        files.sort();
        files
    };
    assert_eq!(fingerprints(&cold), fingerprints(&repair));
    let warm = scan(&repair, false);
    assert!(warm.issues.is_empty());
    assert_eq!(warm.metrics.decoder_processes, 0);
    assert_eq!(warm.cache.unwrap().segment_replay_bytes, 0);
}
