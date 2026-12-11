//! Exact comparison of normalized audio from local files.
use std::{io, path::Path, process::Command};

/// Compare the first audio stream of each file as 48 kHz mono signed 16-bit PCM.
/// Container metadata, video, and other tracks are outside this comparison.
/// Requires ffmpeg on PATH. Missing streams and decode failures return errors.
pub fn compare_audio(left: &Path, right: &Path) -> io::Result<bool> {
    Ok(audio_hash(left)? == audio_hash(right)?)
}

fn audio_hash(path: &Path) -> io::Result<String> {
    let source = path.canonicalize()?;
    if !source.is_file() {
        return Err(io::Error::other(format!("expected a file: {path:?}")));
    }
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&source)
        .args([
            "-map",
            "0:a:0",
            "-ar",
            "48000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
            "-f",
            "hash",
            "-hash",
            "sha256",
            "-",
        ])
        .output()
        .map_err(|e| io::Error::new(e.kind(), format!("could not run ffmpeg: {e}")))?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{path:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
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
