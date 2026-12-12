use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub(crate) const WIDTH: usize = 480;
pub(crate) const HEIGHT: usize = 270;
pub(crate) const BYTES: usize = WIDTH * HEIGHT * 3;
pub(crate) const TIMEOUT: Duration = Duration::from_secs(12);

pub(crate) fn local_source(path: &Path) -> bool {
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

pub(crate) fn frame(path: &str, seconds: f64) -> Result<Vec<u8>, String> {
    frames(path, seconds, 1, 1.0)
}

pub(crate) fn frames(path: &str, seconds: f64, count: usize, step: f64) -> Result<Vec<u8>, String> {
    if !(1..=12).contains(&count) || !(0.001..=2.0).contains(&step) {
        return Err("Invalid preview cadence.".into());
    }
    let expected = count * BYTES;
    let scale = "scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2,setsar=1";
    let filter = if count == 1 {
        scale.to_owned()
    } else {
        format!("fps={:.9}:start_time=0:round=near,{scale}", 1.0 / step)
    };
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
            &count.to_string(),
            "-vf",
            &filter,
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
        let mut bytes = Vec::with_capacity(expected);
        stdout.take((expected + 1) as u64).read_to_end(&mut bytes)?;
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
    if !status?.success() || data.len() != expected {
        return Err("FFmpeg did not return a complete video frame at this time.".into());
    }
    Ok(data)
}
