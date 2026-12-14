use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub const WIDTH: usize = 480;
pub const HEIGHT: usize = 270;
pub const BYTES: usize = WIDTH * HEIGHT * 3;
pub const TIMEOUT: Duration = Duration::from_secs(12);

pub fn local_source(path: &Path) -> bool {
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

pub fn frame(path: &str, seconds: f64) -> Result<Vec<u8>, String> {
    let scale = "scale=480:270:force_original_aspect_ratio=decrease,pad=480:270:(ow-iw)/2:(oh-ih)/2,setsar=1";
    decode(
        path,
        seconds,
        1,
        scale,
        &["-pix_fmt", "rgb24", "-f", "rawvideo"],
        BYTES,
        true,
    )
}

pub fn input(path: &str, seconds: f64) -> Result<Command, String> {
    let mut command = media_input(path, seconds)?;
    command.args(["-map", "0:v:0", "-an", "-sn", "-dn"]);
    Ok(command)
}

pub fn media_input(path: &str, seconds: f64) -> Result<Command, String> {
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
    command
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

pub fn decode(
    path: &str,
    seconds: f64,
    count: usize,
    filter: &str,
    output: &[&str],
    limit: usize,
    exact: bool,
) -> Result<Vec<u8>, String> {
    let mut command = input(path, seconds)?;
    command
        .args(["-frames:v", &count.to_string(), "-vf", filter])
        .args(output);
    capture(command, limit, exact)
}

pub fn capture(command: Command, limit: usize, exact: bool) -> Result<Vec<u8>, String> {
    capture_cancellable(command, limit, exact, || false)
}

/// Cancel a stale preview without leaving a decoder process or reader running.
pub fn capture_cancellable(
    mut command: Command,
    limit: usize,
    exact: bool,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<u8>, String> {
    if cancelled() {
        return Err("Preview cancelled.".into());
    }
    let mut child = command
        .arg("pipe:1")
        .spawn()
        .map_err(|e| format!("Could not launch FFmpeg: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::with_capacity(limit.min(4 << 20));
        stdout.take((limit + 1) as u64).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if cancelled() => break Err("Preview cancelled.".to_owned()),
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
    if !status?.success() || data.is_empty() || data.len() > limit || (exact && data.len() != limit)
    {
        return Err("FFmpeg did not return complete media data at this time.".into());
    }
    Ok(data)
}
