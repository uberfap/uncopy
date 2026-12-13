use uncopy_core::spatial_features::{
    SpatialFrame,
    comparison::compare_frames,
    correspondence::Similarity,
    temporal::{AlignedPair, verify_aligned_sequence},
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
    let check = verify_aligned_sequence(&paired(&left, &right), comparison.geometry.transform)
        .unwrap();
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
