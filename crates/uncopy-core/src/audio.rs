//! Exact comparison of normalized audio from local files.
use std::{
    io::{self, BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

/// Compare the first audio stream of each file as 48 kHz mono signed 16-bit PCM.
/// Container metadata, video, and other tracks are outside this comparison.
/// Requires ffmpeg on PATH. Missing streams and decode failures return errors.
pub fn compare_audio(left: &Path, right: &Path) -> io::Result<bool> {
    Ok(audio_hash(left)? == audio_hash(right)?)
}

fn audio_hash(path: &Path) -> io::Result<String> {
    decoded_hash(path, "0:a:0", true)
}

/// Compare decoded samples without intentional downmixing or resampling.
/// Preserve the caller's separately probed sample rate and channel metadata.
pub(crate) fn track_hash(path: &Path, index: u32) -> io::Result<String> {
    decoded_hash(path, &format!("0:{index}"), false)
}

fn decoded_hash(path: &Path, mapping: &str, normalize: bool) -> io::Result<String> {
    let source = path.canonicalize()?;
    if !source.is_file() {
        return Err(io::Error::other(format!("expected a file: {path:?}")));
    }
    let stdout = tempfile::tempfile()?;
    let mut command = Command::new("ffmpeg");
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-nostats",
            "-progress",
            "pipe:2",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(&source)
        .args(["-map", mapping]);
    if normalize {
        command.args(["-ar", "48000", "-ac", "1", "-c:a", "pcm_s16le"]);
    } else {
        command.args(["-c:a", "pcm_f64le"]);
    }
    let mut child = command
        .args([
            "-f",
            "hash",
            "-hash",
            "sha256",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("could not run ffmpeg: {e}")))?;
    let progress = AtomicU64::new(0);
    let stderr = child.stderr.take().expect("piped audio progress");
    let (status, diagnostics) = std::thread::scope(|scope| {
        let reader = scope.spawn(|| collect_progress(BufReader::new(stderr), &progress));
        let status = crate::media_process::wait_with_idle(
            &mut child,
            crate::media_process::DECODE_IDLE,
            || Ok(progress.load(Ordering::Relaxed)),
        );
        let diagnostics = reader
            .join()
            .map_err(|_| io::Error::other("audio progress reader stopped"))?;
        Ok::<_, io::Error>((status?, diagnostics?))
    })?;
    if !status.success() {
        return Err(io::Error::other(format!("{path:?}: {diagnostics}")));
    }
    let bytes = crate::media_process::read_bounded(stdout, 4096)?;
    let stdout = String::from_utf8_lossy(&bytes);
    let digest = stdout
        .trim()
        .strip_prefix("SHA256=")
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::other("unexpected ffmpeg hash output"))?;
    // The hash muxer emits the SHA-256 of empty input for an empty stream.
    if digest == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855" {
        return Err(io::Error::other(format!(
            "{path:?}: no decoded audio samples"
        )));
    }
    Ok(digest.to_owned())
}

fn collect_progress(mut input: impl BufRead, progress: &AtomicU64) -> io::Result<String> {
    let mut tail = std::collections::VecDeque::new();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim();
        if let Some(value) = line.strip_prefix("out_time_us=") {
            if let Ok(value) = value.parse::<u64>() {
                progress.fetch_max(value, Ordering::Relaxed);
            }
        } else {
            if tail.len() == 32 {
                tail.pop_front();
            }
            tail.push_back(line.to_owned());
        }
    }
    Ok(tail.into_iter().collect::<Vec<_>>().join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_ignores_repeated_invalid_and_backward_timestamps() {
        let progress = AtomicU64::new(0);
        let diagnostics = collect_progress(
            &b"out_time_us=100\nout_time_us=100\nout_time_us=N/A\nout_time_us=-20\nwarning\nout_time_us=50\n"[..],
            &progress,
        ).unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 100);
        assert!(diagnostics.contains("warning"));
    }
}
