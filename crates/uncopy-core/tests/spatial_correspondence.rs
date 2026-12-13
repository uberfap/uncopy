use uncopy_core::spatial_features::{
    SpatialFeature, SpatialFrame,
    correspondence::{
        Correspondence, DescriptorProfile, correspond, correspond_profile, estimate_similarity,
    },
    extract_spatial_features,
};

fn feature(x: u16, y: u16, seed: u32) -> SpatialFeature {
    let mut state = seed;
    SpatialFeature {
        x,
        y,
        radius: 4,
        response: 1000,
        descriptor: std::array::from_fn(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            ((state >> 27) as i8 - 16) * 2
        }),
    }
}

#[test]
fn mutual_retrieval_rejects_ties_and_bounds_inputs() {
    let a = vec![feature(20, 20, 1), feature(40, 40, 2), feature(60, 60, 3)];
    let mut b = a.clone();
    b.reverse();
    b.push(feature(80, 80, 1));
    let matches = correspond(&a, &b).unwrap();
    assert_eq!(
        matches,
        vec![
            Correspondence {
                left: 1,
                right: 1,
                distance: 0,
            },
            Correspondence {
                left: 2,
                right: 0,
                distance: 0,
            },
        ]
    );
    assert!(correspond(&a, &b[..1]).unwrap().is_empty());
    assert!(correspond(&vec![a[0].clone(); 193], &b).is_err());
    let mut invalid = a.clone();
    invalid[0].x = 128;
    assert!(correspond(&invalid, &b).is_err());
}

#[test]
fn continuous_similarity_with_outliers_and_quantized_coordinates() {
    let coordinates = [
        (14, 14),
        (34, 15),
        (58, 18),
        (18, 38),
        (37, 45),
        (62, 42),
        (24, 67),
        (51, 65),
        (78, 71),
        (79, 19),
        (16, 86),
        (65, 85),
    ];
    let (a, b, tx, ty) = (0.78, 0.31, 28.0, 5.0);
    let mut left = Vec::new();
    let mut right = Vec::new();
    for (i, (x, y)) in coordinates.into_iter().enumerate() {
        let f = feature(x, y, i as u32 + 17);
        let mut r = f.clone();
        if i < 9 {
            r.x = (a * f64::from(x) - b * f64::from(y) + tx).round() as u16;
            r.y = (b * f64::from(x) + a * f64::from(y) + ty).round() as u16;
        } else {
            r.x = 100;
            r.y = (i * 3) as u16;
        }
        left.push(f);
        right.push(r);
    }
    let matches = correspond(&left, &right).unwrap();
    assert_eq!(matches.len(), 12);
    let fit = estimate_similarity(&left, &right, &matches)
        .unwrap()
        .unwrap();
    assert_eq!(fit.inliers, (0..9).collect::<Vec<_>>());
    assert!((fit.transform.a - a).abs() < 0.02);
    assert!((fit.transform.b - b).abs() < 0.02);
    assert!((fit.transform.tx - tx).abs() < 1.0);
    assert!((fit.transform.ty - ty).abs() < 1.0);
    assert!(fit.rms_pixels < 0.6);
    assert!(fit.tested_hypotheses <= 66);
    assert_eq!(
        Some(fit),
        estimate_similarity(&left, &right, &matches).unwrap()
    );
}

#[test]
fn reject_collinear_and_duplicate_location_support() {
    let left: Vec<_> = (0..12)
        .map(|i| feature(10 + i * 8, 24, u32::from(i)))
        .collect();
    let matches = correspond(&left, &left).unwrap();
    assert!(
        estimate_similarity(&left, &left, &matches)
            .unwrap()
            .is_none()
    );
    let clustered: Vec<_> = (0..12)
        .map(|i| feature(20 + i % 2, 20 + i / 2 % 2, u32::from(i)))
        .collect();
    let matches = correspond(&clustered, &clustered).unwrap();
    assert!(
        estimate_similarity(&clustered, &clustered, &matches)
            .unwrap()
            .is_none()
    );
    let invalid = vec![
        Correspondence {
            left: 0,
            right: 0,
            distance: 0
        };
        2
    ];
    assert!(estimate_similarity(&left, &left, &invalid).is_err());
}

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
fn extracted_features_recover_brightness_and_translation() {
    let source = texture(1234);
    let mut pixels = vec![0; 96 * 96];
    for y in 0..90 {
        for x in 0..88 {
            pixels[(y + 6) * 96 + x + 8] = source.pixels()[y * 96 + x] + 30;
        }
    }
    let target = SpatialFrame::new(96, 96, pixels).unwrap();
    let left = extract_spatial_features(&source);
    let right = extract_spatial_features(&target);
    let matches = correspond(&left, &right).unwrap();
    let fit = estimate_similarity(&left, &right, &matches)
        .unwrap()
        .unwrap();
    assert!((fit.transform.a - 1.0).abs() < 0.02);
    assert!(fit.transform.b.abs() < 0.02);
    assert!((fit.transform.tx - 8.0).abs() < 1.0);
    assert!((fit.transform.ty - 6.0).abs() < 1.0);
    let negative = extract_spatial_features(&texture(9876));
    let matches = correspond(&left, &negative).unwrap();
    assert!(
        estimate_similarity(&left, &negative, &matches)
            .unwrap()
            .is_none()
    );
}

#[test]
fn quarter_turn_profile_preserves_rotated_descriptor_matches() {
    let a: Vec<_> = (0..8)
        .map(|i| feature(10 + 15 * (i % 4), 20 + 20 * (i / 4), u32::from(i + 100)))
        .collect();
    let b: Vec<_> = a
        .iter()
        .map(|f| {
            let mut r = f.clone();
            r.x = 100 - f.y;
            r.y = f.x;
            r.descriptor = std::array::from_fn(|i| f.descriptor[(7 - i % 8) * 8 + i / 8]);
            r
        })
        .collect();
    let matches = correspond_profile(&a, &b, DescriptorProfile::QuarterTurns).unwrap();
    assert_eq!(matches.len(), a.len());
    assert!(matches.iter().all(|m| m.distance == 0));
    let fit = estimate_similarity(&a, &b, &matches).unwrap().unwrap();
    assert_eq!(fit.inliers.len(), a.len());
    assert!((fit.transform.rotation_radians().to_degrees() - 90.0).abs() < 0.001);
}
