use std::process::Command;
use uncopy_core::{QualityReport, inspect_quality};

#[test]
#[ignore = "requires FFmpeg on PATH"]
fn generated_quality_controls() {
    let dir = tempfile::tempdir().unwrap();
    let sample = |filter: &str, codec: &[&str]| -> QualityReport {
        let path = dir.path().join("control.mkv");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=480x288:rate=24:duration=1",
                "-vf",
                filter,
            ])
            .args(codec)
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let report = inspect_quality(&path, 0.0, 1.0).unwrap();
        eprintln!("{filter} {codec:?}: {report:?}");
        report
    };
    let lossless = &["-c:v", "ffv1"];
    let native = sample("null", lossless);
    assert_eq!(native.detail_grid(), None);
    assert_eq!(native.repeated, 0);
    let blurred = sample("gblur=sigma=2", lossless);
    assert!(blurred.sharpness < native.sharpness);
    assert_eq!(blurred.detail_grid(), None);
    for method in ["bilinear", "bicubic", "neighbor"] {
        let scaled = sample(&format!("scale=960:576:flags={method}"), lossless);
        assert_eq!(scaled.detail_grid(), Some((480, 288)));
    }
    let doubled = sample("fps=48", lossless);
    assert!(doubled.repeated * 3 >= doubled.transitions);
    assert!(doubled.repeated * 3 <= doubled.transitions * 2);
    let decent = sample("gblur=sigma=1.5", &["-c:v", "mpeg4", "-q:v", "2"]);
    let degraded = sample("gblur=sigma=1.5", &["-c:v", "mpeg4", "-q:v", "28"]);
    assert!(degraded.block_edges > decent.block_edges);
}

#[test]
#[ignore = "requires FFmpeg on PATH"]
fn relative_detail_controls() {
    use uncopy_core::{
        DetailCorrection, DetailSource, DetailVerdict::*, VisualRegion, VisualTransform,
        compare_detail,
    };
    let dir = tempfile::tempdir().unwrap();
    let generate = |name: &str, filter: &str| {
        let path = dir.path().join(format!("{name}.mkv"));
        assert!(
            Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=480x288:rate=24:duration=1",
                    "-vf",
                    filter,
                    "-c:v",
                    "ffv1"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        path
    };
    let original = generate("original", "null");
    let blurred = generate("blurred", "gblur=sigma=2,scale=960:576:flags=bicubic");
    let enlarged = generate("enlarged", "scale=960:576:flags=bicubic");
    let unrelated = generate("other", "hflip,vflip");
    let rotated = generate("rotated", "crop=360:288:60:0,transpose=clock");
    let flat = generate("flat", "drawbox=color=black:t=fill");
    let a = DetailSource {
        path: &original,
        from: 0.,
        to: 1.,
        region: VisualRegion::FULL,
        transform: VisualTransform::Identity,
    };
    let reversed = generate("reverse", "reverse");
    let shifted = generate("shifted", "pad=496:288:16:0,crop=480:288:0:0");
    let noisy = generate("noise", "noise=alls=18:allf=t+u");
    let contrast = generate("contrast", "eq=contrast=0.8");

    for (name, left, right, expected) in [
        (
            "larger blur",
            a,
            DetailSource {
                path: &blurred,
                ..a
            },
            Left,
        ),
        (
            "swapped",
            DetailSource {
                path: &blurred,
                ..a
            },
            a,
            Right,
        ),
        (
            "resized",
            a,
            DetailSource {
                path: &enlarged,
                ..a
            },
            Similar,
        ),
        (
            "brightness and contrast",
            a,
            DetailSource {
                path: &contrast,
                ..a
            },
            Similar,
        ),
        (
            "added noise",
            a,
            DetailSource { path: &noisy, ..a },
            Similar,
        ),
        (
            "reversed timing",
            a,
            DetailSource {
                path: &reversed,
                from: 1.0,
                to: 0.0,
                ..a
            },
            Similar,
        ),
        (
            "mismatched",
            a,
            DetailSource {
                path: &unrelated,
                ..a
            },
            Inconclusive,
        ),
        (
            "no structure",
            DetailSource { path: &flat, ..a },
            DetailSource { path: &flat, ..a },
            Inconclusive,
        ),
        (
            "crop and rotate",
            DetailSource {
                region: VisualRegion {
                    x: 8,
                    y: 0,
                    width: 48,
                    height: 64,
                },
                transform: VisualTransform::Rotate90Clockwise,
                ..a
            },
            DetailSource {
                path: &rotated,
                ..a
            },
            Similar,
        ),
    ] {
        let result = compare_detail(left, right, DetailCorrection::default()).unwrap();
        eprintln!("{name}: {:?} {:?}", result.verdict(), result.samples);
        assert_eq!(result.verdict(), expected, "{name}");
    }

    let aligned = compare_detail(
        a,
        DetailSource {
            path: &shifted,
            ..a
        },
        DetailCorrection {
            dx: -60.,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(aligned.verdict(), Similar);
}
