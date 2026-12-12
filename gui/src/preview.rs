//! Explicit, bounded local frame requests. No shell, network or media writes.
use decoder::{HEIGHT, WIDTH, frame};
use eframe::egui;
use std::sync::mpsc::{self, Receiver};
use uncopy_review::frame as decoder;
#[cfg(test)]
use {
    decoder::{BYTES, local_source},
    std::{path::Path, process::Command},
};
#[derive(Clone, Debug)]
pub struct Request {
    pub index: usize,
    pub left: String,
    pub right: String,
    pub left_time: f64,
    pub right_time: f64,
}

pub type Frames = (Result<Vec<u8>, String>, Result<Vec<u8>, String>);

// Both source frames are produced concurrently, with at most one pair
// in flight per GUI. The caller ignores results from stale selections.
pub fn start(request: Request, ctx: &egui::Context) -> Receiver<(Request, Frames)> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let frames = std::thread::scope(|scope| {
            let left = scope.spawn(|| frame(&request.left, request.left_time));
            let right = frame(&request.right, request.right_time);
            (
                left.join()
                    .unwrap_or_else(|_| Err("Left preview worker failed.".into())),
                right,
            )
        });
        let _ = tx.send((request, frames));
        ctx.request_repaint();
    });
    rx
}

pub fn texture(ctx: &egui::Context, name: &str, data: &[u8]) -> egui::TextureHandle {
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgb([WIDTH, HEIGHT], data),
        egui::TextureOptions::LINEAR,
    )
}

// Restrict the scrubber to the intersection of the reported interval and
// the inverse time map of the right-hand interval, including negative rates.
pub fn bounds(
    left: crate::model::Interval,
    right: crate::model::Interval,
    rate: f64,
    offset: f64,
) -> Option<(f64, f64)> {
    let a = (right.start_seconds - offset) / rate;
    let b = (right.end_seconds - offset) / rate;
    let start = left.start_seconds.max(a.min(b));
    let end = left.end_seconds.min(a.max(b));
    (start.is_finite() && end.is_finite() && start < end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Interval;

    fn interval(a: f64, b: f64) -> Interval {
        Interval {
            start_seconds: a,
            end_seconds: b,
            coverage: 1.0,
        }
    }

    #[test]
    fn affine_bounds_include_forward_and_reverse_rates() {
        assert_eq!(
            bounds(interval(0.0, 10.0), interval(8.0, 12.0), 2.0, 4.0),
            Some((2.0, 4.0))
        );
        assert_eq!(
            bounds(interval(0.0, 10.0), interval(8.0, 12.0), -2.0, 20.0),
            Some((4.0, 6.0))
        );
        assert_eq!(
            bounds(interval(0.0, 1.0), interval(10.0, 12.0), 1.0, 0.0),
            None
        );
    }

    #[test]
    fn rejects_urls_and_relative_paths() {
        assert!(!local_source(Path::new("https://example.com/a.mp4")));
        assert!(!local_source(Path::new("a.mp4")));
    }

    #[test]
    #[ignore = "requires FFmpeg"]
    fn generated_frame_preview() {
        let path = std::env::temp_dir().join(format!("uncopy-preview-{}.mp4", std::process::id()));
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-n",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=8:duration=1",
                "-c:v",
                "mpeg4",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let result = frame(path.to_str().unwrap(), 0.25);
        let _ = std::fs::remove_file(path);
        assert_eq!(result.unwrap().len(), BYTES);
    }
}
