//! Generated media controls for the separate spatial frame prototype.
use std::{path::Path, process::Command, time::Instant};
use uncopy_core::spatial_features::{
    SPATIAL_FRAME_SIZES, decode_spatial_frame, extract_spatial_features,
};

fn fixture(path: &Path, filter: &str) {
    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            filter,
            "-t",
            "2",
            "-c:v",
            "mpeg4",
            "-threads",
            "1",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires FFmpeg"]
fn generated_spatial_frames_preserve_pixel_aspect_and_bound_features() {
    let dir = tempfile::tempdir().unwrap();
    for (name, filter, landscape, flat) in [
        ("wide", "testsrc2=size=192x108:rate=8", true, false),
        ("tall", "testsrc2=size=108x192:rate=8", false, false),
        ("flat", "color=c=gray:size=192x108:rate=8", true, true),
    ] {
        let path = dir.path().join(format!("{name}.mp4"));
        fixture(&path, filter);
        for size in SPATIAL_FRAME_SIZES {
            let start = Instant::now();
            let frame = decode_spatial_frame(&path, 0.5, size).unwrap();
            let decode_seconds = start.elapsed().as_secs_f64();
            let dimensions = if landscape {
                (size, size * 9 / 16)
            } else {
                (size * 9 / 16, size)
            };
            assert_eq!((frame.width(), frame.height()), dimensions);
            assert_eq!(frame.pixels().len(), dimensions.0 * dimensions.1);
            let start = Instant::now();
            let features = extract_spatial_features(&frame);
            let feature_seconds = start.elapsed().as_secs_f64();
            assert!(features.len() <= 192);
            assert_eq!(features.is_empty(), flat);
            assert_eq!(
                features,
                extract_spatial_features(&decode_spatial_frame(&path, 0.5, size).unwrap())
            );
            println!(
                "{name} {size}: {}x{} raster_bytes={} features={} decode_s={decode_seconds:.6} extract_s={feature_seconds:.6}",
                frame.width(),
                frame.height(),
                frame.pixels().len(),
                features.len()
            );
        }
    }
}
