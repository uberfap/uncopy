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
