//! Candidate discovery for full-length re-encodes with similar timing.
use crate::{ScanIssue, ScanReport, exact::discover};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
};

const SAMPLES: usize = 6;
const PIXELS: usize = 16 * 16;
type Frame = [u8; PIXELS];

#[derive(Debug)]
pub struct VisualMatch {
    pub left: PathBuf,
    pub right: PathBuf,
    /// Pairs of matching playback positions in seconds, one per file.
    pub matched_positions: Vec<(f64, f64)>,
}

#[derive(Debug, Default)]
pub struct VideoReport {
    pub matches: Vec<VisualMatch>,
    pub issues: Vec<ScanIssue>,
}

struct Clip {
    path: PathBuf,
    duration: f64,
    frames: Vec<Frame>,
}

fn timestamp(duration: f64, index: usize) -> f64 {
    duration * ((index as f64 + 0.5) / SAMPLES as f64)
}

fn output(command: &mut Command) -> io::Result<Vec<u8>> {
    let result = crate::media_process::capture(command, 4096)
        .map_err(|e| io::Error::new(e.kind(), format!("{:?}: {e}", command.get_program())))?;
    if result.status.success() {
        Ok(result.stdout)
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&result.stderr).trim().to_owned(),
        ))
    }
}

fn duration(path: &Path) -> io::Result<f64> {
    let value = output(
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-show_entries",
                "format=duration",
                "-of",
                "default=nw=1:nk=1",
            ])
            .arg(path),
    )?;
    String::from_utf8_lossy(&value)
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| io::Error::other("unknown duration"))
}

fn sample(path: &Path, duration: f64) -> io::Result<Vec<Frame>> {
    (0..SAMPLES)
        .map(|i| {
            let bytes = output(
                Command::new("ffmpeg")
                    .args([
                        "-nostdin",
                        "-v",
                        "error",
                        "-protocol_whitelist",
                        "file",
                        "-ss",
                        &format!("{:.6}", timestamp(duration, i)),
                        "-i",
                    ])
                    .arg(path)
                    .args([
                        "-map",
                        "0:V:0",
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale=16:16:flags=area,format=gray",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ]),
            )?;
            bytes
                .try_into()
                .map_err(|_| io::Error::other("missing video frame at sample position"))
        })
        .collect()
}

fn distance(a: &Frame, b: &Frame) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum()
}

fn positions(a: &Clip, b: &Clip) -> Vec<(f64, f64)> {
    let mut matches = Vec::new();
    let mut first = None;
    let mut varied = false;
    for (i, (x, y)) in a.frames.iter().zip(&b.frames).enumerate() {
        // Blank title cards and a repeated static picture provide weak evidence.
        if x.iter().max().unwrap() - x.iter().min().unwrap() < 32
            || distance(x, y) > 10 * PIXELS as u32
        {
            continue;
        }
        let reference = *first.get_or_insert(x);
        varied |= distance(reference, x) >= 3 * PIXELS as u32;
        matches.push((timestamp(a.duration, i), timestamp(b.duration, i)));
    }
    if varied && matches.len() >= 5 {
        matches
    } else {
        Vec::new()
    }
}

/// Find likely visual duplicates. Requires ffprobe and ffmpeg on PATH.
pub fn scan_videos(roots: impl IntoIterator<Item = impl AsRef<Path>>) -> VideoReport {
    let mut discovery = ScanReport::default();
    let paths = discover(
        roots,
        |path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "mp4"
                            | "mkv"
                            | "mov"
                            | "avi"
                            | "webm"
                            | "m4v"
                            | "mpg"
                            | "mpeg"
                            | "ts"
                            | "mts"
                    )
                })
        },
        &mut discovery,
    );
    let mut report = VideoReport {
        issues: discovery.issues,
        ..Default::default()
    };
    let mut clips = Vec::new();
    for path in paths {
        match duration(&path) {
            Ok(seconds) => clips.push(Clip {
                path,
                duration: seconds,
                frames: Vec::new(),
            }),
            Err(error) => report.issues.push(ScanIssue { path, error }),
        }
    }
    clips.sort_by(|a, b| a.duration.total_cmp(&b.duration));
    // Sorted durations bound the search. Only sample clips with a nearby candidate.
    for i in 0..clips.len() {
        let d = clips[i].duration;
        let tolerance = 0.5_f64.min(d * 0.025);
        if !(i > 0 && d - clips[i - 1].duration <= tolerance
            || i + 1 < clips.len() && clips[i + 1].duration - d <= tolerance)
        {
            continue;
        }
        match sample(&clips[i].path, d) {
            Ok(frames) => clips[i].frames = frames,
            Err(error) => report.issues.push(ScanIssue {
                path: clips[i].path.clone(),
                error,
            }),
        }
    }
    for (i, a) in clips.iter().enumerate() {
        for b in clips[i + 1..]
            .iter()
            .take_while(|b| b.duration - a.duration <= 0.5_f64.min(a.duration * 0.025))
        {
            let matched_positions = positions(a, b);
            if !matched_positions.is_empty() {
                report.matches.push(VisualMatch {
                    left: a.path.clone(),
                    right: b.path.clone(),
                    matched_positions,
                });
            }
        }
    }
    report
}
