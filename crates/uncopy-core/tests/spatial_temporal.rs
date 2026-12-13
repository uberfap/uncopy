use uncopy_core::spatial_features::{
    SpatialFrame,
    comparison::{compare_frames, diagnose_frames},
    correspondence::Similarity,
    discovery::{
        TimedFrame, discover_multilag_excerpts, discover_paged_excerpts, discover_ranked_excerpts,
        discover_sampled_excerpts,
    },
    temporal::{AlignedPair, diagnose_motion_lags, verify_aligned_sequence},
};

fn texture(seed: u32) -> SpatialFrame {
    let mut state = seed;
    let pixels = (0..96 * 96)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 25) as u8 + 40
        })
        .collect();
    SpatialFrame::new(96, 96, pixels).unwrap()
}

fn shifted(frame: &SpatialFrame) -> SpatialFrame {
    let mut pixels = vec![24; 96 * 96];
    for y in 0..90 {
        for x in 0..88 {
            pixels[(y + 6) * 96 + x + 8] = frame.pixels()[y * 96 + x] + 15;
        }
    }
    SpatialFrame::new(96, 96, pixels).unwrap()
}

fn paired<'a>(left: &'a [SpatialFrame], right: &'a [SpatialFrame]) -> Vec<AlignedPair<'a>> {
    left.iter()
        .zip(right)
        .enumerate()
        .map(|(i, (l, r))| AlignedPair {
            left_seconds: i as f64 * 0.25,
            right_seconds: 10.0 + i as f64 * 0.25,
            left: l,
            right: r,
        })
        .collect()
}

const MODEL: Similarity = Similarity {
    a: 1.0,
    b: 0.0,
    tx: 8.0,
    ty: 6.0,
};

#[test]
fn corroborate_proposed_geometry_across_changing_frames() {
    let left: Vec<_> = (0..5).map(|i| texture(1234 + i * 99)).collect();
    let right: Vec<_> = left.iter().map(shifted).collect();
    let comparison = compare_frames(&left[0], &right[0]).unwrap().result.unwrap();
    let check =
        verify_aligned_sequence(&paired(&left, &right), comparison.geometry.transform).unwrap();
    assert!(check.accepted);
    assert_eq!(check.agreeing_transitions, 4);
    assert_eq!(check.contradictory_transitions, 0);
    assert_eq!(check.offset_seconds, 10.0);
    assert_eq!(check.sampled_span_seconds, 1.0);
}

#[test]
fn reject_frozen_and_wrong_time_sequences() {
    let frozen = vec![texture(1234); 5];
    let target: Vec<_> = frozen.iter().map(shifted).collect();
    let check = verify_aligned_sequence(&paired(&frozen, &target), MODEL).unwrap();
    assert!(check.frames.iter().all(|f| f.accepted));
    assert!(!check.accepted);
    assert_eq!(check.agreeing_transitions, 0);
    let changing: Vec<_> = (0..5).map(|i| texture(1234 + i * 99)).collect();
    let mut wrong: Vec<_> = changing.iter().map(shifted).collect();
    wrong.rotate_left(1);
    let check = verify_aligned_sequence(&paired(&changing, &wrong), MODEL).unwrap();
    assert!(!check.accepted);
}

// The static background dominates individual frame correlation. Changes
// differ independently; the motion check must still reject the sequence.
#[test]
fn reject_shared_background_with_unrelated_motion() {
    let base = texture(100);
    let changed = |seed| {
        let noise = texture(seed);
        let pixels = base
            .pixels()
            .iter()
            .zip(noise.pixels())
            .map(|(&a, &b)| (i32::from(a) + (i32::from(b) - 103) / 4) as u8)
            .collect();
        SpatialFrame::new(96, 96, pixels).unwrap()
    };
    let left: Vec<_> = (0..5).map(|i| changed(1000 + i * 10)).collect();
    let right: Vec<_> = (0..5).map(|i| shifted(&changed(9000 + i * 10))).collect();
    let check = verify_aligned_sequence(&paired(&left, &right), MODEL).unwrap();
    assert!(check.frames.iter().all(|f| f.accepted));
    assert!(!check.accepted);
    assert!(check.contradictory_transitions > 0);
}

#[test]
fn reject_invalid_alignment_contract() {
    let frames = vec![texture(2); 5];
    let mut pairs = paired(&frames, &frames);
    assert!(verify_aligned_sequence(&pairs[..4], MODEL).is_err());
    pairs[2].right_seconds += 0.3;
    assert!(verify_aligned_sequence(&pairs, MODEL).is_err());
    pairs[2].right_seconds -= 0.3;
    pairs[3].left_seconds = f64::NAN;
    assert!(verify_aligned_sequence(&pairs, MODEL).is_err());
}

#[test]
#[ignore = "requires FFmpeg"]
fn encoded_changing_frames_preserve_temporal_support() {
    use std::{path::Path, process::Command};
    use uncopy_core::spatial_features::{decode_spatial_batch, decode_spatial_frame};

    fn encode(frames: &[SpatialFrame], root: &Path, quality: &str) -> Vec<SpatialFrame> {
        std::fs::create_dir(root).unwrap();
        for (i, frame) in frames.iter().enumerate() {
            let mut pgm = format!("P5\n{} {}\n255\n", frame.width(), frame.height()).into_bytes();
            pgm.extend_from_slice(frame.pixels());
            std::fs::write(root.join(format!("{i:02}.pgm")), pgm).unwrap();
        }
        let video = root.join("sequence.mp4");
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-framerate", "4", "-i"])
            .arg(root.join("%02d.pgm"))
            .args([
                "-c:v", "mpeg4", "-q:v", quality, "-pix_fmt", "yuv420p", "-threads", "1",
            ])
            .arg(&video)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let batch = decode_spatial_batch(&video, 0.0, frames.len(), 96).unwrap();
        for (i, frame) in batch.iter().enumerate() {
            let single = decode_spatial_frame(&video, i as f64 * 0.25, 96).unwrap();
            assert_eq!(frame.pixels(), single.pixels());
        }
        assert!(decode_spatial_batch(&video, 0.0, frames.len() + 8, 96).is_err());
        batch
    }

    // Block textures retain controlled, broad changes through compression.
    let originals: Vec<_> = (0..5)
        .map(|i| {
            let noise = texture(2000 + i * 99);
            let pixels = (0..96 * 96)
                .map(|j| noise.pixels()[(j / 96 / 4) * 4 * 96 + (j % 96 / 4) * 4])
                .collect();
            SpatialFrame::new(96, 96, pixels).unwrap()
        })
        .collect();
    let targets: Vec<_> = originals.iter().map(shifted).collect();
    let dir = tempfile::tempdir().unwrap();
    let left = encode(&originals, &dir.path().join("left"), "3");
    let right = encode(&targets, &dir.path().join("right"), "5");
    let check = verify_aligned_sequence(&paired(&left, &right), MODEL).unwrap();
    assert!(check.accepted, "{check:?}");
    let mut wrong = right.clone();
    wrong.rotate_left(1);
    let check = verify_aligned_sequence(&paired(&left, &wrong), MODEL).unwrap();
    assert!(!check.accepted);
    let frozen = vec![right[0].clone(); 5];
    let check = verify_aligned_sequence(&paired(&left, &frozen), MODEL).unwrap();
    assert!(!check.accepted);

    let mut embedded = vec![targets[0].clone(); 3];
    embedded.extend(targets.iter().cloned());
    embedded.extend([targets[4].clone(), targets[4].clone()]);
    let embedded = encode(&embedded, &dir.path().join("embedded"), "5");
    let search = discover_sampled_excerpts(&timed(&left, 0.0), &timed(&embedded, 0.0)).unwrap();
    assert_eq!(
        search
            .matches
            .iter()
            .map(|m| m.target_start_index)
            .collect::<Vec<_>>(),
        vec![3],
        "{search:?}"
    );
}

fn timed(frames: &[SpatialFrame], origin: f64) -> Vec<TimedFrame<'_>> {
    frames
        .iter()
        .enumerate()
        .map(|(i, frame)| TimedFrame {
            seconds: origin + i as f64 * 0.25,
            frame,
        })
        .collect()
}

#[test]
fn discover_five_second_query_twice_and_reject_single_frame_decoy() {
    let query: Vec<_> = (0..21).map(|i| texture(7000 + i * 99)).collect();
    let mut target: Vec<_> = (0..82).map(|i| texture(90000 + i * 77)).collect();
    let transformed: Vec<_> = query.iter().map(shifted).collect();
    target[7..28].clone_from_slice(&transformed);
    target[58..79].clone_from_slice(&transformed);
    // This visually identical middle anchor has no supporting sequence.
    target[43] = transformed[10].clone();
    let report = discover_sampled_excerpts(&timed(&query, 0.0), &timed(&target, 100.0)).unwrap();
    let starts: Vec<_> = report
        .matches
        .iter()
        .map(|m| m.target_start_index)
        .collect();
    assert_eq!(starts, vec![7, 58]);
    assert_eq!(report.candidate_offsets, 62);
    assert!(report.anchor_comparisons <= 3 * report.candidate_offsets);
    assert!(report.frame_proposals >= 3);
    let ranked = discover_ranked_excerpts(&timed(&query, 0.0), &timed(&target, 100.0), 16).unwrap();
    assert_eq!(ranked.matches, report.matches);
    assert_eq!(ranked.selected_offsets, 16);
    assert!(ranked.anchor_comparisons < report.anchor_comparisons);
    let full = discover_ranked_excerpts(&timed(&query, 0.0), &timed(&target, 100.0), 256).unwrap();
    assert_eq!(full, report);
    assert!(discover_ranked_excerpts(&timed(&query, 0.0), &timed(&target, 100.0), 0).is_err());
    println!(
        "ranked offsets={}, anchors={}, exhaustive anchors={}",
        ranked.selected_offsets, ranked.anchor_comparisons, report.anchor_comparisons
    );
    for hit in &report.matches {
        assert_eq!(hit.query_last_sample_seconds, 5.0);
        assert_eq!(
            hit.target_start_seconds,
            100.0 + hit.target_start_index as f64 * 0.25
        );
        assert_eq!(
            hit.target_last_sample_seconds - hit.target_start_seconds,
            5.0
        );
        assert!(hit.sequence.accepted);
    }
    println!(
        "five-second repeated excerpt: offsets={}, anchors={}, proposals={}, verified={}, hits={}",
        report.candidate_offsets,
        report.anchor_comparisons,
        report.frame_proposals,
        report.verified_sequences,
        report.matches.len()
    );
}

#[test]
fn discover_rejects_bad_sample_contract_and_frozen_target() {
    let frames = vec![texture(2); 5];
    let left = timed(&frames, 0.0);
    let mut right = timed(&frames, 10.0);
    assert!(
        discover_sampled_excerpts(&left, &right)
            .unwrap()
            .matches
            .is_empty()
    );
    assert_eq!(
        discover_sampled_excerpts(&left, &right[..4])
            .unwrap()
            .candidate_offsets,
        0
    );
    assert!(discover_sampled_excerpts(&left[..4], &right).is_err());
    right[2].seconds += 0.01;
    assert!(discover_sampled_excerpts(&left, &right).is_err());
    let oversized = vec![left[0]; 257];
    assert!(discover_sampled_excerpts(&left, &oversized).is_err());
}

#[test]
fn discover_accepts_first_and_last_possible_start() {
    let query: Vec<_> = (0..5).map(|i| texture(4321 + i * 99)).collect();
    let transformed: Vec<_> = query.iter().map(shifted).collect();
    let mut target = transformed.clone();
    target.extend((0..3).map(|i| texture(9000 + i * 57)));
    target.extend(transformed);
    let result = discover_sampled_excerpts(&timed(&query, 20.0), &timed(&target, 0.0)).unwrap();
    assert_eq!(
        result
            .matches
            .iter()
            .map(|m| m.target_start_index)
            .collect::<Vec<_>>(),
        vec![0, 8]
    );
    assert_eq!(result.matches[0].sequence.offset_seconds, -20.0);
}

#[test]
fn paged_search_recovers_boundary_and_final_window() {
    let query: Vec<_> = (0..5).map(|i| texture(7000 + i * 99)).collect();
    let transformed: Vec<_> = query.iter().map(shifted).collect();
    let flat = SpatialFrame::new(96, 96, vec![100; 96 * 96]).unwrap();
    let mut target = vec![flat; 280];
    target[254..259].clone_from_slice(&transformed);
    target[275..280].clone_from_slice(&transformed);
    let report = discover_paged_excerpts(&timed(&query, 0.0), &timed(&target, 25.0)).unwrap();
    assert_eq!(report.pages, 2);
    assert_eq!(report.candidate_offsets, 276);
    assert_eq!(
        report
            .matches
            .iter()
            .map(|m| m.target_start_index)
            .collect::<Vec<_>>(),
        vec![254, 275]
    );
    assert_eq!(report.matches[0].target_start_seconds, 88.5);
    assert_eq!(report.matches[1].target_last_sample_seconds, 94.75);
}

#[test]
fn diagnose_distinguishes_empty_features_and_successful_geometry() {
    let source = texture(1234);
    let target = shifted(&source);
    let diagnostics = diagnose_frames(&source, &target).unwrap();
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().any(|d| {
        d.correspondences >= 6
            && d.geometry.is_some()
            && d.pixels.as_ref().is_some_and(|p| p.accepted)
    }));
    let flat = SpatialFrame::new(96, 96, vec![100; 96 * 96]).unwrap();
    let diagnostics = diagnose_frames(&source, &flat).unwrap();
    assert!(diagnostics.iter().all(|d| {
        d.right_features == 0
            && d.correspondences == 0
            && d.geometry.is_none()
            && d.pixels.is_none()
    }));
}

fn portrait(seed: u32) -> SpatialFrame {
    let source = texture(seed);
    SpatialFrame::new(44, 96, source.pixels()[..44 * 96].to_vec()).unwrap()
}

fn local_change(frame: &SpatialFrame, amplitude: i32) -> SpatialFrame {
    let mut pixels = frame.pixels().to_vec();
    // Confine contrast changes to one tile on a narrow portrait raster.
    for y in 2..20 {
        for x in 2..11 {
            let sign = if (x / 2 + y / 2) % 2 == 0 { 1 } else { -1 };
            let p = &mut pixels[y * 44 + x];
            *p = (i32::from(*p) + sign * amplitude).clamp(0, 255) as u8;
        }
    }
    SpatialFrame::new(44, 96, pixels).unwrap()
}

const IDENTITY: Similarity = Similarity {
    a: 1.0,
    b: 0.0,
    tx: 0.0,
    ty: 0.0,
};

#[test]
fn matching_local_motion_is_neutral_not_contradictory() {
    let mut frames: Vec<_> = (0..4).map(|i| portrait(500 + i * 99)).collect();
    let last = frames[3].clone();
    frames.extend([
        local_change(&last, 40),
        last.clone(),
        local_change(&last, 40),
    ]);
    let check = verify_aligned_sequence(&paired(&frames, &frames), IDENTITY).unwrap();
    assert!(check.frames.iter().all(|f| f.accepted));
    assert_eq!(check.agreeing_transitions, 3);
    assert_eq!(check.contradictory_transitions, 0);
    assert!(check.accepted, "{check:?}");
    assert!(
        check.transitions[3..]
            .iter()
            .all(|t| { t.informative && !t.accepted && !t.contradictory })
    );
    // Local agreement cannot by itself satisfy broad-motion requirements.
    let local = vec![
        last.clone(),
        local_change(&last, 40),
        last.clone(),
        local_change(&last, 40),
        last.clone(),
    ];
    let check = verify_aligned_sequence(&paired(&local, &local), IDENTITY).unwrap();
    assert_eq!(check.contradictory_transitions, 0);
    assert!(!check.accepted);
    // One-sided motion after agreeing broad changes must still veto.
    let mut frozen = frames.clone();
    frozen[4..].fill(last);
    let check = verify_aligned_sequence(&paired(&frames, &frozen), IDENTITY).unwrap();
    assert_eq!(check.agreeing_transitions, 3);
    assert_eq!(check.contradictory_transitions, 3);
    assert!(!check.accepted);
}

#[test]
fn multi_lag_diagnostics_tolerate_isolated_sample_errors_not_unrelated_motion() {
    let base = texture(100);
    let changing = |seed| {
        let noise = texture(seed);
        let pixels = base
            .pixels()
            .iter()
            .zip(noise.pixels())
            .map(|(&a, &b)| (i32::from(a) + (i32::from(b) - 103) / 4) as u8)
            .collect();
        SpatialFrame::new(96, 96, pixels).unwrap()
    };
    let left: Vec<_> = (0..20).map(|i| changing(1000 + i * 99)).collect();
    let exact = diagnose_motion_lags(&paired(&left, &left), IDENTITY).unwrap();
    assert!(exact.strict.accepted);
    assert!(exact.corroborated);
    assert_eq!(
        exact.lags.iter().map(|l| l.agreeing()).collect::<Vec<_>>(),
        vec![19, 18, 16]
    );
    let mut jittered = left.clone();
    jittered[8] = left[7].clone();
    let diagnostic = diagnose_motion_lags(&paired(&left, &jittered), IDENTITY).unwrap();
    assert!(!diagnostic.strict.accepted);
    assert!(diagnostic.corroborated, "{diagnostic:?}");
    let query = timed(&left, 0.0);
    let mut target = vec![texture(444); 7];
    target.extend(jittered);
    target.extend(left.iter().cloned());
    target.extend(vec![texture(555); 7]);
    let target = timed(&target, 10.0);
    let strict = discover_paged_excerpts(&query, &target).unwrap();
    let multi = discover_multilag_excerpts(&query, &target, None).unwrap();
    assert_eq!(
        strict
            .matches
            .iter()
            .map(|m| m.target_start_index)
            .collect::<Vec<_>>(),
        vec![27]
    );
    assert_eq!(
        multi
            .matches
            .iter()
            .map(|m| m.target_start_index)
            .collect::<Vec<_>>(),
        vec![7, 27]
    );
    assert!(!multi.matches[0].sequence.accepted);
    assert!(multi.matches[0].experimental_motion_lags.is_some());
    assert_eq!(multi.matches[1], strict.matches[0]);
    assert_eq!(
        discover_multilag_excerpts(&query, &target, Some(256)).unwrap(),
        multi
    );
    let other: Vec<_> = (0..20).map(|i| changing(9000 + i * 99)).collect();
    let negative = diagnose_motion_lags(&paired(&left, &other), IDENTITY).unwrap();
    assert!(negative.strict.frames.iter().all(|f| f.accepted));
    assert!(!negative.corroborated);
    let frozen = vec![left[0].clone(); 20];
    assert!(
        !diagnose_motion_lags(&paired(&left, &frozen), IDENTITY)
            .unwrap()
            .corroborated
    );
    let mut wrong = left.clone();
    wrong.rotate_left(1);
    assert!(
        !diagnose_motion_lags(&paired(&left, &wrong), IDENTITY)
            .unwrap()
            .corroborated
    );
}

#[test]
#[ignore = "requires FFmpeg"]
fn native_pts_probe_preserves_fractional_seek_and_sparse_frames() {
    use std::process::Command;
    use uncopy_core::spatial_features::timestamps::decode_timestamped_spatial_batch;

    let dir = tempfile::tempdir().unwrap();
    for (rate, seek) in [(30, 1.125), (2, 0.0)] {
        let path = dir.path().join(format!("native-{rate}.mp4"));
        let input = format!("testsrc2=size=128x96:rate={rate}:duration=5");
        let output = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(input)
            .args(["-c:v", "mpeg4", "-threads", "1"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let frames = decode_timestamped_spatial_batch(&path, seek, 5, 96).unwrap();
        assert_eq!(frames.len(), 5);
        assert!(frames.windows(2).all(|w| w[0].seconds() < w[1].seconds()));
        assert!(
            frames
                .iter()
                .all(|f| f.frame.width() == 96 && f.frame.height() == 72)
        );
        if rate == 30 {
            assert!((frames[0].seconds() - 34.0 / 30.0).abs() < 1e-6);
            assert!((frames[1].seconds() - 38.0 / 30.0).abs() < 1e-6);
        } else {
            for (i, frame) in frames.iter().enumerate() {
                assert!((frame.seconds() - i as f64 * 0.5).abs() < 1e-6);
            }
        }
        assert!(decode_timestamped_spatial_batch(&path, 4.9, 5, 96).is_err());
    }
}

#[test]
fn refine_native_identity_preserves_initial_gap_and_rejects_wrong_offset() {
    use uncopy_core::spatial_features::timestamps::{TimestampedFrame, refine_native_identity};

    let frame = |pts, seed| TimestampedFrame {
        pts,
        time_base_num: 1,
        time_base_den: 1000,
        frame: texture(seed),
    };
    // Query has no available frame before 1060 ms, and a 250 ms cadence.
    let query: Vec<_> = (0..8)
        .map(|i| frame(1060 + i * 250, 1000 + i as u32 * 99))
        .collect();
    let mut target = Vec::new();
    for (i, q) in query.iter().enumerate() {
        target.push(frame(q.pts + 549_022 - 33, 9000 + i as u32));
        target.push(frame(q.pts + 549_022, 1000 + i as u32 * 99));
        target.push(frame(q.pts + 549_022 + 33, 10000 + i as u32));
    }
    let result = refine_native_identity(&query, &target, 549.0)
        .unwrap()
        .unwrap();
    assert!((result.offset_seconds - 549.022).abs() < 1e-8);
    assert_eq!(result.supporting_queries, 8);
    assert_eq!(result.exact_pairs, 8);
    assert!(result.sequence.accepted);
    assert!(
        refine_native_identity(&query, &target, 548.0)
            .unwrap()
            .is_none()
    );
    let mut ambiguous = target.clone();
    for q in &query {
        ambiguous.push(TimestampedFrame {
            pts: q.pts + 549_044,
            time_base_num: 1,
            time_base_den: 1000,
            frame: q.frame.clone(),
        });
    }
    ambiguous.sort_by_key(|f| f.pts);
    assert!(
        refine_native_identity(&query, &ambiguous, 549.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn refine_native_similarity_recovers_translated_nonidentical_rasters() {
    use uncopy_core::spatial_features::timestamps::{TimestampedFrame, refine_native_similarity};
    let frame = |pts, frame| TimestampedFrame {
        pts,
        time_base_num: 1,
        time_base_den: 1000,
        frame,
    };
    let query: Vec<_> = (0..8)
        .map(|i| frame(1060 + i * 250, texture(1000 + i as u32 * 99)))
        .collect();
    let mut target = Vec::new();
    for (i, q) in query.iter().enumerate() {
        target.push(frame(
            q.pts + 549_022 - 33,
            shifted(&texture(9000 + i as u32)),
        ));
        target.push(frame(q.pts + 549_022, shifted(&q.frame)));
        target.push(frame(
            q.pts + 549_022 + 33,
            shifted(&texture(10000 + i as u32)),
        ));
    }
    let report = refine_native_similarity(&query, &target, 549.0, MODEL).unwrap();
    let best = report.best.unwrap();
    assert!(best.sequence.accepted);
    assert_eq!(report.strict_passing_alignments, 1);
    assert!((best.offset_seconds - 549.022).abs() < 1e-8);
    assert!(best.max_time_error_seconds < 1e-8);
    assert_eq!(
        best.paired_target_indices,
        vec![1, 4, 7, 10, 13, 16, 19, 22]
    );
    assert!(
        refine_native_similarity(&query, &target, 548.0, MODEL)
            .unwrap()
            .best
            .is_none()
    );
    assert!(
        refine_native_similarity(&query, &target, 549.0, IDENTITY)
            .unwrap()
            .best
            .is_none()
    );

    let frozen_query: Vec<_> = query
        .iter()
        .map(|q| frame(q.pts, query[0].frame.clone()))
        .collect();
    let frozen_target: Vec<_> = target
        .iter()
        .map(|t| frame(t.pts, shifted(&query[0].frame)))
        .collect();
    let negative = refine_native_similarity(&frozen_query, &frozen_target, 549.0, MODEL).unwrap();
    assert!(negative.pixel_passing_alignments > 0);
    assert_eq!(negative.max_passing_prefix, frozen_query.len());
    assert!(negative.best.is_none());
    let rejected = negative.best_rejected.unwrap();
    assert!(!rejected.sequence.accepted);
    assert_eq!(rejected.sequence.agreeing_transitions, 0);
}

#[test]
fn automatic_native_refinement_recovers_geometry_and_offset() {
    use uncopy_core::spatial_features::{
        native_refinement::refine_native_auto, timestamps::TimestampedFrame,
    };
    let frame = |pts, frame| TimestampedFrame {
        pts,
        time_base_num: 1,
        time_base_den: 1000,
        frame,
    };
    let query: Vec<_> = (0..8)
        .map(|i| frame(1060 + i * 250, texture(1000 + i as u32 * 99)))
        .collect();
    let mut target = Vec::new();
    for (i, q) in query.iter().enumerate() {
        target.push(frame(
            q.pts + 549_022 - 33,
            shifted(&texture(9000 + i as u32)),
        ));
        target.push(frame(q.pts + 549_022, shifted(&q.frame)));
        target.push(frame(
            q.pts + 549_022 + 33,
            shifted(&texture(10000 + i as u32)),
        ));
    }
    let report = refine_native_auto(&query, &target, 549.0).unwrap();
    let best = report.best.unwrap();
    assert!(best.anchor.is_some());
    assert!(best.refinement.sequence.accepted);
    assert!((best.refinement.offset_seconds - 549.022).abs() < 1e-8);
    assert!((best.model.tx - MODEL.tx).abs() < 0.5);
    assert!((best.model.ty - MODEL.ty).abs() < 0.5);
    assert!(report.tested_models <= 9);
    assert_eq!(report.models.len(), report.tested_models);
    assert!(report.compared_anchor_pairs <= 27);
    assert!(
        refine_native_auto(&query, &target, 548.0)
            .unwrap()
            .best
            .is_none()
    );

    let frozen_query: Vec<_> = query
        .iter()
        .map(|q| frame(q.pts, query[0].frame.clone()))
        .collect();
    let frozen_target: Vec<_> = target
        .iter()
        .map(|t| frame(t.pts, shifted(&query[0].frame)))
        .collect();
    assert!(
        refine_native_auto(&frozen_query, &frozen_target, 549.0)
            .unwrap()
            .best
            .is_none()
    );
}

#[test]
fn scheduled_proposals_feed_native_verification_without_motion_gate() {
    use uncopy_core::spatial_features::{
        discovery::{audit_sampled_offsets, propose_sampled_offsets},
        native_refinement::refine_native_auto,
        timestamps::TimestampedFrame,
    };

    let query: Vec<_> = (0..8).map(|i| texture(1000 + i * 99)).collect();
    let mut scheduled = vec![texture(444); 7];
    scheduled.extend(query.iter().map(shifted));
    scheduled.extend(vec![texture(555); 7]);
    // Repeat a sample: strict scheduled motion must reject this alignment.
    scheduled[10] = scheduled[9].clone();
    let q = timed(&query, 0.0);
    let t = timed(&scheduled, 10.0);
    let proposals = propose_sampled_offsets(&q, &t, 256, 8).unwrap();
    let best = &proposals.proposals[0];
    assert_eq!(best.target_start_index, 7);
    assert_eq!(best.passing_frames, 7);
    assert_eq!(best.approximate_offset_seconds, 11.75);
    let audit = audit_sampled_offsets(&q, &t, 256, &[7]).unwrap();
    assert!(audit[0].selected_by_index);
    assert_eq!(audit[0].proposal.as_ref(), Some(best));
    assert!(discover_paged_excerpts(&q, &t).unwrap().matches.is_empty());

    let native = |pts, frame| TimestampedFrame {
        pts,
        time_base_num: 1,
        time_base_den: 1000,
        frame,
    };
    let left: Vec<_> = query
        .iter()
        .enumerate()
        .map(|(i, f)| native(i as i64 * 250, f.clone()))
        .collect();
    let right: Vec<_> = query
        .iter()
        .enumerate()
        .map(|(i, f)| native(i as i64 * 250 + 11772, shifted(f)))
        .collect();
    let result = refine_native_auto(&left, &right, best.approximate_offset_seconds).unwrap();
    assert!(result.best.unwrap().refinement.sequence.accepted);
    assert!(propose_sampled_offsets(&q, &t, 0, 8).is_err());
}

#[test]
#[ignore = "requires FFmpeg"]
fn extended_scheduled_batches_match_reference_on_four_hz_fixture() {
    use std::process::Command;
    use uncopy_core::spatial_features::{decode_spatial_batch, decode_spatial_extended_batch};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("batch-seams.mp4");
    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=128x96:rate=4:duration=40",
            "-c:v",
            "mpeg4",
            "-threads",
            "1",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let large = decode_spatial_extended_batch(&path, 0.0, 144, 64).unwrap();
    let mut reference = Vec::new();
    for (seek, count) in [(0.0, 64), (16.0, 64), (32.0, 16)] {
        reference.extend(decode_spatial_batch(&path, seek, count, 64).unwrap());
    }
    assert_eq!(large.len(), reference.len());
    for (a, b) in large.iter().zip(&reference) {
        assert_eq!(
            (a.width(), a.height(), a.pixels()),
            (b.width(), b.height(), b.pixels())
        );
    }
    assert!(decode_spatial_batch(&path, 0.0, 65, 64).is_err());
    assert!(decode_spatial_extended_batch(&path, 0.0, 257, 64).is_err());
    assert!(decode_spatial_extended_batch(&path, 0.0, 200, 64).is_err());
}

#[test]
#[ignore = "requires FFmpeg"]
fn reusable_grid_preserves_fractional_batch_seams_and_short_tail() {
    use std::{fs, process::Command};
    use uncopy_core::spatial_features::cache::{ScheduledSpatialCache, ScheduledWindow};

    let dir = tempfile::tempdir().unwrap();
    let cache = ScheduledSpatialCache::open(dir.path()).unwrap();
    for (i, rate) in ["4", "2", "30000/1001"].iter().enumerate() {
        let path = dir.path().join(format!("seams-{i}.mp4"));
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=128x96:rate={rate}:duration=20"))
            .args(["-threads", "1", "-c:v", "mpeg4"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = path.metadata().unwrap().len();
        let grid = ScheduledWindow::new(0.125, 69, 64, 16).unwrap();
        let expected = grid.decode(&path).unwrap();
        let single = ScheduledWindow::new(0.125, 69, 64, 128).unwrap();
        let continuous = single.decode(&path).unwrap();
        let differences: Vec<_> = (0..69).filter(|&j| expected[j] != continuous[j]).collect();
        println!("rate={rate} separate_seek_differences={differences:?}");

        let first = cache.get_range(&path, grid, 7..31).unwrap();
        assert_eq!(first.frames, expected[7..31]);
        assert_eq!((first.entries_read, first.entries_decoded), (0, 2));
        assert_eq!(first.frames_decoded, 32);
        assert_eq!(first.source_bytes_hashed, bytes * 2);
        let overlap = cache.get_range(&path, grid, 25..69).unwrap();
        assert_eq!(overlap.frames, expected[25..]);
        assert_eq!((overlap.entries_read, overlap.entries_decoded), (1, 3));
        assert_eq!(overlap.frames_decoded, 37);
        assert_eq!(overlap.source_bytes_hashed, bytes * 2);
        let warm = cache.get_range(&path, grid, 0..69).unwrap();
        assert!(warm.hit);
        assert_eq!(warm.entries_read, 5);
        assert_eq!(warm.frames, expected);
        assert_eq!(warm.source_bytes_hashed, bytes);
        let separate = cache.get_range(&path, single, 0..69).unwrap();
        assert!(!separate.hit);
        assert_eq!(separate.frames, continuous);

        let records = || {
            fs::read_dir(dir.path().join("spatial-scheduled-v1"))
                .unwrap()
                .count()
        };
        let before = records();
        let beyond = ScheduledWindow::new(0.0, 96, 64, 32).unwrap();
        assert!(cache.get_range(&path, beyond, 0..70).is_err());
        assert_eq!(records(), before);
    }
}
