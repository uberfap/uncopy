//! Explicit, bounded local frame requests. No shell, network or media writes.
use eframe::egui;
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

const WIDTH: usize = 480;
const HEIGHT: usize = 270;
const BYTES: usize = WIDTH * HEIGHT * 3;
const TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug)]
pub struct Request {
    pub index: usize,
    pub left: String,
    pub right: String,
    pub left_time: f64,
    pub right_time: f64,
}

pub type Frames = (Result<Vec<u8>, String>, Result<Vec<u8>, String>);

fn local_source(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    // Never initiate SMB/UNC access based on an evidence report.
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(
            path.components().next(),
            Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return false;
        }
    }
    path.is_file()
}

fn frame(path: &str, seconds: f64) -> Result<Vec<u8>, String> {
    let path = Path::new(path);
    if !seconds.is_finite() || seconds < 0.0 || !local_source(path) {
        return Err("Source is not an available absolute local file.".into());
    }
    let timestamp = format!("{seconds:.6}");
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
            "-ss",
            &timestamp,
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-vf",
            "scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2,setsar=1",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not launch FFmpeg: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::with_capacity(BYTES);
        stdout.take((BYTES + 1) as u64).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => break Err("FFmpeg preview timed out.".to_owned()),
            Err(e) => break Err(e.to_string()),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let data = reader
        .join()
        .map_err(|_| "Preview reader stopped unexpectedly.".to_owned())?
        .map_err(|e| e.to_string())?;
    if !status?.success() || data.len() != BYTES {
        return Err("FFmpeg did not return a complete video frame at this time.".into());
    }
    Ok(data)
}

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
