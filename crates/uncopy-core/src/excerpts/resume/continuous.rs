//! Experimental one-session suffix transport, isolated from segmented keys.
//! Two bounded pipe readers pair exact validated PTS with complete RGB grids.
//! The durable replay assembly spool remains independent of this transport.
use super::*;
use std::io::{BufRead, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};

const RAW_QUEUE: usize = 8;
const TIMESTAMP_QUEUE: usize = 64;
const MAX_DIAGNOSTIC_LINE: u64 = 64 * 1024;

/// Read exactly the planned number of complete RGB frames. A bounded queue
/// applies backpressure to FFmpeg without retaining a full-file raw spool.
fn produce_raw(
    mut input: impl Read,
    expected: usize,
    sender: SyncSender<io::Result<Option<Vec<u8>>>>,
) {
    let result = (|| -> io::Result<()> {
        for _ in 0..expected {
            let mut grid = vec![0; GRID_BYTES];
            input.read_exact(&mut grid)?;
            if sender.send(Ok(Some(grid))).is_err() {
                return Ok(());
            }
        }
        let mut extra = [0; 1];
        if input.read(&mut extra)? != 0 {
            return Err(invalid("extra continuous decoder RGB bytes"));
        }
        Ok(())
    })();
    let _ = sender.send(result.map(|()| None));
}

/// Independently drain stderr so a full diagnostic pipe cannot block stdout.
/// Only fully parsed and integer-PTS-validated samples enter the small queue.
fn produce_times(
    input: impl Read,
    window: Window,
    sender: SyncSender<io::Result<Option<f64>>>,
) {
    let result = (|| -> io::Result<()> {
        let mut reader = BufReader::new(input);
        let mut validator = WindowTimes::new(window);
        let mut line = Vec::new();
        loop {
            line.clear();
            let size = (&mut reader)
                .take(MAX_DIAGNOSTIC_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if size == 0 {
                break;
            }
            if size as u64 > MAX_DIAGNOSTIC_LINE {
                return Err(invalid("continuous diagnostic line exceeds limit"));
            }
            if !line.ends_with(b"\n") {
                if line.windows(8).any(|part| part == b"showinfo") {
                    return Err(invalid("incomplete continuous timestamp line"));
                }
                break;
            }
            let before = validator.times.len();
            validator.accept(&line)?;
            if validator.times.len() > before
                && sender
                    .send(Ok(Some(validator.times[before])))
                    .is_err()
            {
                return Ok(());
            }
        }
        validator.finish()?;
        Ok(())
    })();
    let _ = sender.send(result.map(|()| None));
}

fn receive<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    missing: &'static str,
) -> io::Result<Option<T>> {
    match reader.recv_timeout(crate::media_process::DECODE_IDLE) {
        Ok(value) => value,
        Err(RecvTimeoutError::Timeout) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "continuous decoder made no paired sample progress",
        )),
        Err(RecvTimeoutError::Disconnected) => Err(invalid(missing)),
    }
}

fn receive_sample<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    missing: &'static str,
) -> io::Result<T> {
    receive(reader, missing)?.ok_or_else(|| invalid(missing))
}

fn receive_end<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    extra: &'static str,
) -> io::Result<()> {
    if receive(reader, "continuous decoder stream disconnected")?.is_some() {
        return Err(invalid(extra));
    }
    Ok(())
}

fn run_session(
    path: &Path,
    window: Window,
    duration: f64,
    context: &DecodeContext<'_, '_>,
    mut consume: impl FnMut(f64, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let expected = window.count();
    let _timer = context.stage.decoder_timer();
    let mut child = window_command(path, window)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    context.stage.video_attempt(path, duration);
    let stdout = child.stdout.take().expect("piped continuous stdout");
    let stderr = child.stderr.take().expect("piped continuous stderr");
    let (raw_sender, raw_reader) = mpsc::sync_channel(RAW_QUEUE);
    let (time_sender, time_reader) = mpsc::sync_channel(TIMESTAMP_QUEUE);

    std::thread::scope(|scope| {
        let raw_worker = scope.spawn(move || produce_raw(stdout, expected, raw_sender));
        let time_worker = scope.spawn(move || produce_times(stderr, window, time_sender));

        let paired = (|| -> io::Result<()> {
            for index in 0..expected {
                let grid = receive_sample(&raw_reader, "missing continuous RGB grid")?;
                let time = receive_sample(&time_reader, "missing continuous timestamp")?;
                consume(time, &grid)?;
                context.stage.video_progress(
                    path,
                    duration,
                    (index + 1) as f64 / f64::from(window.hz),
                    index + 1,
                );
            }
            receive_end(&raw_reader, "extra continuous RGB grids")?;
            receive_end(&time_reader, "extra continuous timestamps")?;
            Ok(())
        })();

        // On consumer/validation/timeout errors, first terminate the producer
        // before waiting for its pipe readers. Dropping receivers unblocks
        // any producer stopped on bounded-channel backpressure.
        if paired.is_err() {
            let _ = child.kill();
        }
        let status = if paired.is_err() {
            child.wait()
        } else {
            crate::media_process::wait_with_idle(
                &mut child,
                crate::media_process::DECODE_IDLE,
                || Ok(expected as u64),
            )
        };
        drop(raw_reader);
        drop(time_reader);
        raw_worker
            .join()
            .map_err(|_| invalid("continuous raw reader panicked"))?;
        time_worker
            .join()
            .map_err(|_| invalid("continuous timestamp reader panicked"))?;
        paired?;
        if !status?.success() {
            return Err(invalid("continuous FFmpeg session failed"));
        }
        Ok(())
    })
}

pub(super) fn decode(
    path: &Path,
    duration: f64,
    plan: &CheckpointPlan,
    stats: &mut FingerprintCacheStats,
    context: &DecodeContext<'_, '_>,
    identity: ContentIdentity,
    mut check_source: impl FnMut(&mut FingerprintCacheStats) -> io::Result<()>,
) -> io::Result<Decoded> {
    let windows = &plan.windows;
    let batch_limit = usize::from(context.options.checkpoint_batch_windows.unwrap_or(1));
    check_source(stats)?;
    let mut spool = tempfile::tempfile()?;
    let mut times = Vec::new();
    let mut previous: Option<Record> = None;
    let mut next = 0;
    context.stage.video_coverage(path, duration, 0.0);
    // Restore only a contiguous, verified prefix. Later records after a
    // missing or corrupt boundary cannot bypass the continuous suffix.
    for &window in windows {
        identity.check(path)?;
        let record = match read_record(&checkpoint_path(&plan.root, window), plan.key, window) {
            Ok(record) => record,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    stats.warnings.push(ScanIssue {
                        path: checkpoint_path(&plan.root, window),
                        error,
                    });
                }
                break;
            }
        };
        if let Some(previous) = &previous
            && !record.matches_overlap(previous, window)
        {
            return Err(invalid("continuous restored checkpoint overlap mismatch"));
        }
        record.append(window, &mut times, &mut spool)?;
        previous = Some(record.tail(window.hz));
        stats.segment_hits += 1;
        next += 1;
        context
            .stage
            .video_coverage(path, duration, times.len() as f64 / f64::from(window.hz));
    }
    let mut pending = PendingBatch::default();
    if let Some(&first) = windows.get(next) {
        let session = Window {
            end: windows.last().unwrap().end,
            ..first
        };
        let mut current = Record {
            times: Vec::with_capacity(first.count()),
            raw: Vec::with_capacity(first.count() * GRID_BYTES),
        };
        run_session(path, session, duration, context, |time, grid| {
            let window = *windows
                .get(next)
                .ok_or_else(|| invalid("extra continuous decoder samples"))?;
            current.times.push(time);
            current.raw.extend_from_slice(grid);
            if current.times.len() != window.count() {
                return Ok(());
            }
            identity.check(path)?;
            current.validate(window)?;
            if let Some(previous) = &previous
                && !current.matches_overlap(previous, window)
            {
                return Err(invalid(
                    "continuous decoded overlap differs from saved prefix",
                ));
            }
            if pending.would_exceed(window) {
                pending.flush(plan, stats, &mut check_source)?;
            }
            current.append(window, &mut times, &mut spool)?;
            context
                .stage
                .video_coverage(path, duration, times.len() as f64 / f64::from(window.hz));
            // Within one continuous session, the next record inherits its
            // exact lookbehind from this record. The first resumed record
            // instead receives the overlap from the actual seek/decode.
            let tail = current.tail(window.hz);
            previous = Some(Record {
                times: tail.times.clone(),
                raw: tail.raw.clone(),
            });
            let complete = std::mem::replace(&mut current, tail);
            stats.segment_decodes += 1;
            pending.push(window, complete);
            if pending.windows.len() >= batch_limit {
                pending.flush(plan, stats, &mut check_source)?;
            }
            next += 1;
            Ok(())
        })?;
    }
    if next != windows.len() || times.len() != windows[0].timeline.samples(windows[0].hz) as usize {
        return Err(invalid("incomplete continuous checkpoint assembly"));
    }
    let bytes = spool.metadata()?.len();
    decoder::validate_samples(&mut times, bytes, None, false)?;
    pending.flush(plan, stats, &mut check_source)?;
    context.stage.record_spool(bytes);
    check_source(stats)?;
    replay_grids(
        path.to_owned(),
        duration,
        false,
        context,
        GridReplay {
            spool,
            named: None,
            times,
            partial: None,
            preserve_timeline: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn anonymous_pair_has_independent_offsets_and_remains_readable() {
        let (mut reader, mut writer) = anonymous_pair().unwrap();
        writer.write_all(b"first").unwrap();
        writer.flush().unwrap();
        let mut bytes = [0; 5];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"first");
        writer.write_all(b"again").unwrap();
        writer.flush().unwrap();
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"again");
        assert_eq!(reader.metadata().unwrap().len(), 10);
    }

    #[test]
    fn growing_diagnostic_line_is_not_accepted_until_complete() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut writer = file.reopen().unwrap();
        let mut reader = BufReader::new(file.reopen().unwrap());
        let timeline = Timeline::new(24, 1, 24).unwrap();
        let window = Window {
            start: 0,
            end: 1,
            hz: 4,
            timeline,
        };
        let mut validator = WindowTimes::new(window);
        writer
            .write_all(b"[showinfo] config in time_base: 1/24, frame_rate: 24/1\n")
            .unwrap();
        writer
            .write_all(b"[showinfo] n: 0 pts: 0 pts_time:")
            .unwrap();
        writer.flush().unwrap();
        drain_diagnostics(&mut reader, &mut validator, false).unwrap();
        assert!(validator.times.is_empty());
        writer.write_all(b"0\n").unwrap();
        writer.flush().unwrap();
        drain_diagnostics(&mut reader, &mut validator, false).unwrap();
        assert_eq!(validator.times, [0.0]);
        writer
            .write_all(b"[showinfo] n: 1 pts: 6 pts_time:")
            .unwrap();
        writer.flush().unwrap();
        assert!(drain_diagnostics(&mut reader, &mut validator, true).is_err());
    }
}
