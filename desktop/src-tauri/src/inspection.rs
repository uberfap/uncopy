use crate::frame;

// Keep original presentation times even when seeking between frames. The
// wrapped-frame encoder exposes timestamps without encoding video pixels.
pub fn frame_times(path: &str, seconds: f64) -> Result<Vec<f64>, String> {
    let mut command = frame::input(path, seconds)?;
    command.args([
        "-copyts",
        "-start_at_zero",
        "-frames:v",
        "300",
        "-c:v",
        "wrapped_avframe",
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        "1:1000000",
        "-f",
        "framecrc",
    ]);
    let bytes = frame::capture(command, 128 << 10, false)?;
    let data = String::from_utf8_lossy(&bytes);
    if !data.lines().any(|line| line.trim() == "#tb 0: 1/1000000") {
        return Err("Unexpected frame time base.".into());
    }
    let mut times = Vec::new();
    for line in data
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
    {
        let pts = line
            .split(',')
            .nth(2)
            .and_then(|value| value.trim().parse::<i64>().ok())
            .ok_or("Malformed native frame timestamp.")?;
        let seconds = pts as f64 / 1_000_000.0;
        if seconds < 0.0 || times.last().is_some_and(|last| seconds < *last) {
            return Err("Native presentation timestamps are out of order.".into());
        }
        times.push(seconds);
    }
    if times.is_empty() {
        return Err("No presentation timestamps available.".into());
    }
    Ok(times)
}

// A small mono audition buffer is sufficient for comparing timing and edits.
// Fill leading gaps so a delayed audio track keeps its video-relative offset.
pub fn audio_clip(path: &str, seconds: f64, duration: f64) -> Result<Vec<u8>, String> {
    if !duration.is_finite() || duration <= 0.0 || duration > 16.001 {
        return Err("Invalid audio window.".into());
    }
    let mut command = frame::media_input(path, seconds)?;
    command.args([
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-t",
        &format!("{duration:.6}"),
        "-af",
        "aresample=24000:async=1:first_pts=0",
        "-ac",
        "1",
        "-ar",
        "24000",
        "-f",
        "f32le",
    ]);
    frame::capture(command, 17 * 24000 * 4, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "requires FFmpeg on PATH"]
    fn generated_variable_frame_rate_and_audio() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("irregular.mkv");
        let audio = dir.path().join("tone.wav");
        let make = |args: &[&str], path: &std::path::Path| {
            assert!(
                Command::new("ffmpeg")
                    .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
                    .args(args)
                    .arg(path)
                    .status()
                    .unwrap()
                    .success()
            );
        };
        make(
            &[
                "testsrc2=size=128x72:rate=25:duration=2",
                "-vf",
                "select='not(mod(n,3))+eq(mod(n,3),1)'",
                "-fps_mode",
                "vfr",
                "-c:v",
                "ffv1",
            ],
            &video,
        );
        let path = video.to_str().unwrap();
        let pts = frame_times(path, 0.13).unwrap();
        assert_eq!(&pts[..4], &[0.16, 0.24, 0.28, 0.36]);
        assert!(audio_clip(path, 0.0, 1.0).is_err());
        make(&["sine=frequency=440:duration=2:sample_rate=48000"], &audio);
        let path = audio.to_str().unwrap();
        let samples = audio_clip(path, 0.5, 1.0).unwrap();
        assert_eq!(samples.len(), 24000 * 4);
        assert!(samples.iter().any(|&v| v != 0));
        assert!(audio_clip(path, 0.0, 17.0).is_err());
    }
}
