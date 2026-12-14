//! Bounded local media subprocess execution.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    process::{Child, Command, ExitStatus, Output, Stdio},
    time::{Duration, Instant},
};

/// Allow arbitrarily long decodes while useful output advances.
pub(crate) const DECODE_IDLE: Duration = Duration::from_secs(120);
/// Metadata probes and single-frame requests are bounded operations.
pub(crate) const SHORT_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(20);

/// The caller supplies a monotonically increasing measure of useful work.
/// Repeated status lines, warnings or unchanged progress do not reset the clock.
/// On failure, terminate and reap the direct child before returning.
pub(crate) fn wait_with_idle(
    child: &mut Child,
    idle: Duration,
    mut progress: impl FnMut() -> io::Result<u64>,
) -> io::Result<ExitStatus> {
    let mut last = Instant::now();
    let mut high_water = 0;
    let result = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(error) => break Err(error),
        }
        match progress() {
            Ok(value) if value > high_water => {
                high_water = value;
                last = Instant::now();
            }
            Ok(_) => {}
            Err(error) => break Err(error),
        }
        if last.elapsed() >= idle {
            break Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "media subprocess made no progress for {} seconds",
                    idle.as_secs_f64()
                ),
            ));
        }
        std::thread::sleep(POLL.min(idle));
    };
    if result.is_err() {
        let _ = child.kill();
        child.wait()?;
    }
    result
}

pub(crate) fn read_bounded(mut file: File, cap: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > cap {
        return Err(io::Error::other("media subprocess output exceeds limit"));
    }
    Ok(bytes)
}

/// Capture small outputs in temporary files, avoiding pipe deadlocks.
/// The timeout is absolute for short requests. Limits are checked while
/// running and again when reading, so excessive output cannot fill RAM.
pub(crate) fn capture(command: &mut Command, cap: usize) -> io::Result<Output> {
    const ERR_CAP: usize = 256 * 1024;
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stderr.try_clone()?))
        .spawn()?;
    let status = wait_with_idle(&mut child, SHORT_TIMEOUT, || {
        if stdout.metadata()?.len() > cap as u64 || stderr.metadata()?.len() > ERR_CAP as u64 {
            return Err(io::Error::other("media subprocess output exceeds limit"));
        }
        Ok(0)
    })?;
    Ok(Output {
        status,
        stdout: read_bounded(stdout, cap)?,
        stderr: read_bounded(stderr, ERR_CAP)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, path::Path};

    // Keep the child active for 1.5 idle periods. A one-second margin can
    // expire during a scheduler pause on a busy CI runner.
    const PROGRESS_STEPS: u64 = 60;
    const PROGRESS_IDLE: Duration = Duration::from_secs(4);

    // Invoke the test binary itself, not a platform shell or external tool.
    #[test]
    #[ignore = "subprocess fixture invoked by watchdog tests"]
    fn fixture_child() {
        let Some(path) = std::env::var_os("UNCOPY_WATCHDOG_FIXTURE") else {
            return;
        };
        let mut file = File::create(path).unwrap();
        if std::env::var_os("UNCOPY_WATCHDOG_ADVANCE").is_some() {
            for _ in 0..PROGRESS_STEPS {
                file.write_all(b"x").unwrap();
                file.flush().unwrap();
                std::thread::sleep(Duration::from_millis(100));
            }
        } else {
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    fn fixture(path: &Path, advance: bool) -> Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "media_process::tests::fixture_child",
            ])
            .env("UNCOPY_WATCHDOG_FIXTURE", path)
            .env_remove("UNCOPY_WATCHDOG_ADVANCE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if advance {
            command.env("UNCOPY_WATCHDOG_ADVANCE", "1");
        }
        command.spawn().unwrap()
    }

    #[test]
    fn stalled_child_is_killed_and_reaped() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = fixture(&dir.path().join("idle"), false);
        let error = wait_with_idle(&mut child, Duration::from_millis(300), || Ok(0)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn useful_progress_extends_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("progress");
        let mut child = fixture(&path, true);
        let started = Instant::now();
        let idle = PROGRESS_IDLE;
        let status = wait_with_idle(&mut child, idle, || match path.metadata() {
            Ok(metadata) => Ok(metadata.len()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
            Err(error) => Err(error),
        })
        .unwrap();
        assert!(status.success());
        assert!(started.elapsed() > idle);
        assert_eq!(path.metadata().unwrap().len(), PROGRESS_STEPS);
    }

    #[test]
    fn progress_read_failure_also_reaps_child() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = fixture(&dir.path().join("error"), false);
        let error = wait_with_idle(&mut child, DECODE_IDLE, || {
            Err(io::Error::other("fixture failure"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "fixture failure");
        assert!(child.try_wait().unwrap().is_some());
    }

    #[test]
    fn bounded_capture_read_rejects_excess_output() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"12345").unwrap();
        assert!(read_bounded(file, 4).is_err());
    }
}
