use uncopy_core::spatial_features::{
    SpatialFrame, correspondence::Similarity, verification::verify_similarity,
};

const IDENTITY: Similarity = Similarity {
    a: 1.0,
    b: 0.0,
    tx: 0.0,
    ty: 0.0,
};

fn texture(seed: u32) -> SpatialFrame {
    let mut state = seed;
    let pixels = (0..96 * 96)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 25) as u8 + 32
        })
        .collect();
    SpatialFrame::new(96, 96, pixels).unwrap()
}

#[test]
fn pixel_check_accepts_translated_brightness_and_rejects_wrong_fit() {
    let source = texture(42);
    let mut pixels = vec![0; 96 * 96];
    for y in 0..90 {
        for x in 0..88 {
            pixels[(y + 6) * 96 + x + 8] = source.pixels()[y * 96 + x] + 30;
        }
    }
    let target = SpatialFrame::new(96, 96, pixels).unwrap();
    let model = Similarity {
        tx: 8.0,
        ty: 6.0,
        ..IDENTITY
    };
    let check = verify_similarity(&source, &target, model).unwrap();
    assert!(check.accepted);
    assert_eq!(check.agreeing_tiles, check.informative_tiles);
    assert!(check.correlation.unwrap() > 0.999);
    assert!(
        !verify_similarity(&source, &target, IDENTITY)
            .unwrap()
            .accepted
    );
    assert!(
        !verify_similarity(&source, &texture(91), model)
            .unwrap()
            .accepted
    );
}

#[test]
fn reject_flat_small_overlap_and_single_copied_tile() {
    let source = texture(42);
    let flat = SpatialFrame::new(96, 96, vec![120; 96 * 96]).unwrap();
    assert!(!verify_similarity(&flat, &flat, IDENTITY).unwrap().accepted);
    let model = Similarity {
        tx: 85.0,
        ..IDENTITY
    };
    assert!(!verify_similarity(&source, &source, model).unwrap().accepted);
    let mut pixels = texture(91).pixels().to_vec();
    for y in 0..24 {
        pixels[y * 96..y * 96 + 24].copy_from_slice(&source.pixels()[y * 96..y * 96 + 24]);
    }
    let copy = SpatialFrame::new(96, 96, pixels).unwrap();
    assert!(
        !verify_similarity(&source, &copy, IDENTITY)
            .unwrap()
            .accepted
    );
}

#[test]
fn invalid_geometry_is_an_error() {
    let source = texture(42);
    for model in [
        Similarity { a: 0.0, ..IDENTITY },
        Similarity {
            tx: f64::NAN,
            ..IDENTITY
        },
    ] {
        assert!(verify_similarity(&source, &source, model).is_err());
    }
}
