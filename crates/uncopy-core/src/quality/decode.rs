use std::{
    io::{self, Read},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_PIXELS: usize = 4096 * 2160;
const THUMB: usize = 160 * 90;

fn read(path: &Path, time: f64, length: f64, args: &[&str], cap: usize) -> io::Result<Vec<u8>> {
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-ss",
            &format!("{time:.6}"),
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-t",
            &format!("{length:.6}"),
            "-pix_fmt",
            "gray",
            "-fps_mode",
            "passthrough",
            "-threads",
            "1",
        ])
        .args(args)
        .arg("pipe:1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped quality output");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take((cap + 1) as u64).read_to_end(&mut bytes)?;
        Ok::<_, io::Error>(bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < Duration::from_secs(12) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Ok(None) => break Err(io::Error::other("quality decode timed out")),
            Err(error) => break Err(error),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let bytes = reader
        .join()
        .map_err(|_| io::Error::other("quality reader stopped"))??;
    if bytes.len() > cap {
        return Err(io::Error::other("quality sample exceeds pixel limit"));
    }
    if !status?.success() || bytes.is_empty() {
        return Err(io::Error::other(format!(
            "no complete quality sample at {time:.3}s"
        )));
    }
    Ok(bytes)
}

pub(super) fn picture(path: &Path, time: f64, length: f64) -> io::Result<(usize, usize, Vec<u8>)> {
    // PGM carries dimensions alongside the untouched 8-bit luma raster.
    let mut bytes = read(
        path,
        time,
        length,
        &["-frames:v", "1", "-c:v", "pgm", "-f", "image2pipe"],
        MAX_PIXELS + 128,
    )?;
    let bad = || io::Error::other("invalid native quality frame");
    let mut fields = bytes.splitn(4, |&b| b == b'\n');
    if fields.next() != Some(&b"P5"[..]) {
        return Err(bad());
    }
    let mut size = std::str::from_utf8(fields.next().ok_or_else(bad)?)
        .map_err(|_| bad())?
        .split_whitespace()
        .map(|n| n.parse::<usize>());
    let width = size.next().ok_or_else(bad)?.map_err(|_| bad())?;
    let height = size.next().ok_or_else(bad)?.map_err(|_| bad())?;
    if fields.next() != Some(&b"255"[..]) {
        return Err(bad());
    }
    let len = fields.next().ok_or_else(bad)?.len();
    if width < 48 || height < 48 || len > MAX_PIXELS || width.checked_mul(height) != Some(len) {
        return Err(io::Error::other(
            "quality analysis requires at least 48 pixels per side and at most 4096 × 2160 pixels total",
        ));
    }
    bytes.drain(..bytes.len() - len);
    Ok((width, height, bytes))
}

pub(super) fn burst(path: &Path, time: f64, length: f64) -> io::Result<(usize, usize)> {
    let bytes = read(
        path,
        time,
        length,
        &[
            "-frames:v",
            "16",
            "-vf",
            "scale=160:90:flags=area",
            "-f",
            "rawvideo",
        ],
        16 * THUMB,
    )?;
    if !bytes.len().is_multiple_of(THUMB) {
        return Err(io::Error::other("truncated quality burst"));
    }
    let frames = bytes.as_chunks::<THUMB>().0;
    let pairs = frames.len() - 1;
    let repeats = frames.windows(2).filter(|pair| pair[0] == pair[1]).count();
    Ok((pairs, repeats))
}
