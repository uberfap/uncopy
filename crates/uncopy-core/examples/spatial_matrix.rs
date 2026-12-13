//! Observational, reproducible raster-level descriptor and geometry benchmark.
//! All transforms are known; a fitted model is not counted as a correct hit
//! unless its mapping agrees with ground truth on an independent point grid.
use std::{path::Path, process::Command, time::Instant};
use uncopy_core::spatial_features::{
    SPATIAL_FRAME_SIZES, SpatialFrame,
    comparison::{FrameProfile, compare_frames},
    correspondence::{DescriptorProfile, Similarity, correspond_profile, estimate_similarity},
    decode_spatial_frame,
    dense_geometry::propose_dense,
    extract_oriented_spatial_features, extract_spatial_features,
    verification::verify_similarity,
};

const CASES: [(&str, f64, f64, f64, f64, f64); 9] = [
    ("identity", 1.0, 0.0, 0.0, 0.0, 0.0),
    ("brightness", 1.0, 0.0, 0.0, 0.0, 25.0),
    ("translation", 1.0, 0.0, 7.0, -5.0, 0.0),
    ("scale_075", 0.75, 0.0, 3.0, -2.0, 0.0),
    ("scale_125_crop", 1.25, 0.0, 0.0, 0.0, 0.0),
    ("rotation_12", 1.0, 12.0, 0.0, 0.0, 0.0),
    ("rotation_90", 1.0, 90.0, 0.0, 0.0, 0.0),
    ("combined", 0.82, 15.0, 4.0, -3.0, 15.0),
    ("unrelated", 1.0, 0.0, 0.0, 0.0, 0.0),
];

fn texture(size: usize, seed: u32) -> SpatialFrame {
    let mut state = seed;
    let mut noise = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        f64::from(state >> 24)
    };
    let grids: Vec<Vec<f64>> = [8, 16, 32]
        .into_iter()
        .map(|n| (0..n * n).map(|_| noise()).collect())
        .collect();
    let mut pixels = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let mut value = 20.0;
            for (grid, n, weight) in [
                (&grids[0], 8, 0.30),
                (&grids[1], 16, 0.30),
                (&grids[2], 32, 0.25),
            ] {
                let u = x as f64 * (n - 1) as f64 / size as f64;
                let v = y as f64 * (n - 1) as f64 / size as f64;
                let i = u.floor() as usize;
                let j = v.floor() as usize;
                let (fx, fy) = (u - i as f64, v - j as f64);
                let top = grid[j * n + i] * (1.0 - fx) + grid[j * n + i + 1] * fx;
                let bottom = grid[(j + 1) * n + i] * (1.0 - fx) + grid[(j + 1) * n + i + 1] * fx;
                value += weight * (top * (1.0 - fy) + bottom * fy);
            }
            pixels.push((value + noise() * 0.04).round() as u8);
        }
    }
    SpatialFrame::new(size, size, pixels).unwrap()
}

fn transform(size: usize, scale: f64, angle: f64, dx: f64, dy: f64) -> Similarity {
    let center = (size - 1) as f64 / 2.0;
    let (b, a) = angle.to_radians().sin_cos();
    let (a, b) = (a * scale, b * scale);
    Similarity {
        a,
        b,
        tx: center - a * center + b * center + dx,
        ty: center - b * center - a * center + dy,
    }
}

fn warp(source: &SpatialFrame, model: Similarity, brightness: f64) -> SpatialFrame {
    let n = source.width();
    let determinant = model.a * model.a + model.b * model.b;
    let mut pixels = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let u = x as f64 - model.tx;
            let v = y as f64 - model.ty;
            let sx = (model.a * u + model.b * v) / determinant;
            let sy = (-model.b * u + model.a * v) / determinant;
            if sx < -1e-8 || sy < -1e-8 || sx > (n - 1) as f64 + 1e-8 || sy > (n - 1) as f64 + 1e-8
            {
                pixels.push(24);
                continue;
            }
            let sx = sx.clamp(0.0, (n - 1) as f64);
            let sy = sy.clamp(0.0, (n - 1) as f64);
            let i = sx.floor() as usize;
            let j = sy.floor() as usize;
            let i1 = (i + 1).min(n - 1);
            let j1 = (j + 1).min(n - 1);
            let (fx, fy) = (sx - i as f64, sy - j as f64);
            let p = source.pixels();
            let top = f64::from(p[j * n + i]) * (1.0 - fx) + f64::from(p[j * n + i1]) * fx;
            let bottom = f64::from(p[j1 * n + i]) * (1.0 - fx) + f64::from(p[j1 * n + i1]) * fx;
            pixels.push(
                (top * (1.0 - fy) + bottom * fy + brightness)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            );
        }
    }
    SpatialFrame::new(n, n, pixels).unwrap()
}

fn mapping_error(size: usize, expected: Similarity, actual: Similarity) -> f64 {
    let mut max_error: f64 = 0.0;
    for x in [0.2, 0.5, 0.8] {
        for y in [0.2, 0.5, 0.8] {
            let p = (x * size as f64, y * size as f64);
            let a = expected.map(p.0, p.1);
            let b = actual.map(p.0, p.1);
            max_error = max_error.max((a.0 - b.0).hypot(a.1 - b.1));
        }
    }
    max_error
}

// Encode a generated raster as a one-second constant-frame video, then
// decode through the actual spatial decoder. This measures codec and decode
// effects, not temporal repeatability or PTS accuracy.
fn encode_decode(frame: &SpatialFrame, root: &Path, name: &str, quality: &str) -> SpatialFrame {
    let image = root.join(format!("{name}.pgm"));
    let video = root.join(format!("{name}.mp4"));
    let mut pgm = format!("P5\n{} {}\n255\n", frame.width(), frame.height()).into_bytes();
    pgm.extend_from_slice(frame.pixels());
    std::fs::write(&image, pgm).unwrap();
    let result = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-loop",
            "1",
            "-framerate",
            "8",
            "-i",
        ])
        .arg(image)
        .args([
            "-t", "1", "-c:v", "mpeg4", "-q:v", quality, "-pix_fmt", "yuv420p", "-threads", "1",
        ])
        .arg(&video)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    decode_spatial_frame(&video, 0.5, frame.width()).unwrap()
}

fn run_cascade(encoded: bool) {
    let root = tempfile::tempdir().unwrap();
    println!(
        "seed,size,case,encoded,attempts,profile,inliers,max_grid_error_px,correct,pixel_correlation,elapsed_us"
    );
    for seed in [42, 91, 173] {
        for size in SPATIAL_FRAME_SIZES {
            let original = texture(size, seed);
            let source = if encoded {
                encode_decode(&original, root.path(), "source", "3")
            } else {
                original.clone()
            };
            for (name, scale, angle, dx, dy, brightness) in CASES {
                let truth = transform(size, scale, angle, dx, dy);
                let target = if name == "unrelated" {
                    texture(size, seed + 1000)
                } else {
                    warp(&original, truth, brightness)
                };
                let target = if encoded {
                    encode_decode(&target, root.path(), "target", "6")
                } else {
                    target
                };
                let start = Instant::now();
                let result = compare_frames(&source, &target).unwrap();
                let elapsed = start.elapsed().as_micros();
                let error = result
                    .result
                    .as_ref()
                    .map(|m| mapping_error(size, truth, m.geometry.transform));
                let correct = if name == "unrelated" {
                    result.result.is_none()
                } else {
                    error.is_some_and(|e| e <= 3.0)
                };
                let (profile, inliers, error, correlation) =
                    result
                        .result
                        .map_or(("", 0, String::new(), String::new()), |m| {
                            (
                                match m.profile {
                                    FrameProfile::Upright => "upright",
                                    FrameProfile::GradientOriented => "oriented",
                                },
                                m.geometry.inliers.len(),
                                format!("{:.3}", error.unwrap()),
                                m.pixels
                                    .correlation
                                    .map_or(String::new(), |c| format!("{c:.5}")),
                            )
                        });
                println!(
                    "{seed},{size},{name},{encoded},{},{profile},{inliers},{error},{correct},{correlation},{elapsed}",
                    result.attempts
                );
            }
        }
    }
}

// Diagnostic oracle: the generated ground-truth mapping is never used to
// accept a real match. It separates descriptor/geometry failures from
// cases where even exact geometry cannot satisfy the pixel verifier.
fn run_encoded_diagnostics() {
    let root = tempfile::tempdir().unwrap();
    println!(
        "seed,size,case,quality,profile,left_features,right_features,matches,truth_consistent_matches,fit_inliers,fit_error_px,fit_pixel_accepted,fit_correlation,oracle_pixel_accepted,oracle_correlation"
    );
    for seed in [42, 91, 173] {
        for size in SPATIAL_FRAME_SIZES {
            let original = texture(size, seed);
            let source = encode_decode(&original, root.path(), "source", "3");
            for (name, scale, angle, dx, dy, brightness) in CASES {
                if !matches!(name, "combined" | "unrelated") {
                    continue;
                }
                let truth = transform(size, scale, angle, dx, dy);
                let target = if name == "unrelated" {
                    texture(size, seed + 1000)
                } else {
                    warp(&original, truth, brightness)
                };
                for quality in ["3", "6", "12"] {
                    let decoded = encode_decode(&target, root.path(), "target", quality);
                    let oracle = verify_similarity(&source, &decoded, truth).unwrap();
                    for (profile, extract) in [
                        (
                            "upright",
                            extract_spatial_features as fn(&SpatialFrame) -> Vec<_>,
                        ),
                        ("oriented", extract_oriented_spatial_features),
                    ] {
                        let left = extract(&source);
                        let right = extract(&decoded);
                        let pairs =
                            correspond_profile(&left, &right, DescriptorProfile::Upright).unwrap();
                        let true_matches = pairs
                            .iter()
                            .filter(|pair| {
                                let (l, r) = (&left[pair.left], &right[pair.right]);
                                let (x, y) = truth.map(f64::from(l.x), f64::from(l.y));
                                (x - f64::from(r.x)).hypot(y - f64::from(r.y)) <= 2.5
                            })
                            .count();
                        let fit = estimate_similarity(&left, &right, &pairs).unwrap();
                        let (inliers, error, accepted, correlation) =
                            fit.map_or((0, String::new(), false, String::new()), |fit| {
                                let pixels =
                                    verify_similarity(&source, &decoded, fit.transform).unwrap();
                                (
                                    fit.inliers.len(),
                                    format!("{:.3}", mapping_error(size, truth, fit.transform)),
                                    pixels.accepted,
                                    pixels
                                        .correlation
                                        .map_or(String::new(), |v| format!("{v:.5}")),
                                )
                            });
                        println!(
                            "{seed},{size},{name},{quality},{profile},{},{},{},{true_matches},{inliers},{error},{accepted},{correlation},{},{}",
                            left.len(),
                            right.len(),
                            pairs.len(),
                            oracle.accepted,
                            oracle
                                .correlation
                                .map_or(String::new(), |v| format!("{v:.5}"))
                        );
                    }
                }
            }
        }
    }
}

// Compare the optional direct registration proposal with alpha.8's
// original cascade, with the same independent pixel verification.
fn run_dense() {
    let root = tempfile::tempdir().unwrap();
    println!(
        "seed,size,case,baseline_correct,dense_correct,dense_wrong,proposals,coarse_evals,refine_evals,best_error_px,elapsed_us"
    );
    for seed in [42, 91, 173] {
        for size in SPATIAL_FRAME_SIZES {
            let original = texture(size, seed);
            let source = encode_decode(&original, root.path(), "source", "3");
            for (name, scale, angle, dx, dy, brightness) in CASES {
                let truth = transform(size, scale, angle, dx, dy);
                let target = if name == "unrelated" {
                    texture(size, seed + 1000)
                } else {
                    warp(&original, truth, brightness)
                };
                let target = encode_decode(&target, root.path(), "target", "6");
                let baseline = compare_frames(&source, &target).unwrap();
                let baseline_correct = name != "unrelated"
                    && baseline.result.is_some_and(|hit| {
                        mapping_error(size, truth, hit.geometry.transform) <= 3.0
                    });
                let started = Instant::now();
                let dense = propose_dense(&source, &target);
                let elapsed = started.elapsed().as_micros();
                let mut correct = false;
                let mut wrong = false;
                let mut best_error = f64::INFINITY;
                for proposal in &dense.proposals {
                    let check = verify_similarity(&source, &target, proposal.model).unwrap();
                    let error = mapping_error(size, truth, proposal.model);
                    best_error = best_error.min(error);
                    if check.accepted {
                        if name != "unrelated" && error <= 3.0 {
                            correct = true;
                        } else {
                            wrong = true;
                        }
                    }
                }
                println!(
                    "{seed},{size},{name},{baseline_correct},{correct},{wrong},{},{},{},{best_error:.3},{elapsed}",
                    dense.proposals.len(),
                    dense.coarse_evaluations,
                    dense.refinement_evaluations
                );
            }
        }
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--dense") {
        run_dense();
        return;
    }
    if std::env::args().any(|arg| arg == "--encoded-diagnostics") {
        run_encoded_diagnostics();
        return;
    }
    if std::env::args().any(|arg| arg == "--cascade") {
        run_cascade(std::env::args().any(|arg| arg == "--encoded"));
        return;
    }
    let oriented = std::env::args().any(|arg| arg == "--oriented");
    let extract = if oriented {
        extract_oriented_spatial_features
    } else {
        extract_spatial_features
    };
    let profiles = [
        ("upright", DescriptorProfile::Upright),
        ("quarter_turns", DescriptorProfile::QuarterTurns),
    ];
    let oriented_profiles = [("oriented", DescriptorProfile::Upright)];
    let profiles = if oriented {
        &oriented_profiles[..]
    } else {
        &profiles[..]
    };
    println!(
        "seed,size,case,profile,left_features,right_features,correspondences,inliers,scale,rotation_deg,max_grid_error_px,correct,extract_us,retrieve_us,geometry_us,pixel_accepted,pixel_correlation,pixel_tiles,pixel_agreeing,pixel_us"
    );
    for seed in [42, 91, 173] {
        for size in SPATIAL_FRAME_SIZES {
            let source = texture(size, seed);
            let start = Instant::now();
            let left = extract(&source);
            let left_time = start.elapsed();
            for (name, scale, angle, dx, dy, brightness) in CASES {
                let truth = transform(size, scale, angle, dx, dy);
                let target = if name == "unrelated" {
                    texture(size, seed + 1000)
                } else {
                    warp(&source, truth, brightness)
                };
                let start = Instant::now();
                let right = extract(&target);
                let extraction = left_time + start.elapsed();
                for &(profile_name, profile) in profiles {
                    let start = Instant::now();
                    let matches = correspond_profile(&left, &right, profile).unwrap();
                    let retrieve = start.elapsed();
                    let start = Instant::now();
                    let fit = estimate_similarity(&left, &right, &matches).unwrap();
                    let geometry = start.elapsed();
                    let error = fit
                        .as_ref()
                        .map(|f| mapping_error(size, truth, f.transform));
                    let correct = if name == "unrelated" {
                        fit.is_none()
                    } else {
                        error.is_some_and(|e| e <= 3.0)
                    };
                    let start = Instant::now();
                    let pixels = fit
                        .as_ref()
                        .map(|f| verify_similarity(&source, &target, f.transform).unwrap());
                    let pixel_time = start.elapsed();
                    let (accepted, correlation, tiles, agreeing) =
                        pixels.map_or((false, String::new(), 0, 0), |p| {
                            (
                                p.accepted,
                                p.correlation.map_or(String::new(), |c| format!("{c:.5}")),
                                p.informative_tiles,
                                p.agreeing_tiles,
                            )
                        });
                    let (inliers, scale, angle, error) =
                        fit.map_or((0, String::new(), String::new(), String::new()), |f| {
                            (
                                f.inliers.len(),
                                format!("{:.5}", f.transform.scale()),
                                format!("{:.3}", f.transform.rotation_radians().to_degrees()),
                                format!("{:.3}", error.unwrap()),
                            )
                        });
                    println!(
                        "{seed},{size},{name},{profile_name},{},{},{},{inliers},{scale},{angle},{error},{correct},{},{},{},{accepted},{correlation},{tiles},{agreeing},{}",
                        left.len(),
                        right.len(),
                        matches.len(),
                        extraction.as_micros(),
                        retrieve.as_micros(),
                        geometry.as_micros(),
                        pixel_time.as_micros()
                    );
                }
            }
        }
    }
}
