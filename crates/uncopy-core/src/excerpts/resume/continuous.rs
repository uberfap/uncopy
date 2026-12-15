//! Experimental one-session-per-gap transport, isolated from segmented keys.
//! Two bounded pipe readers pair exact validated PTS with complete RGB grids.
//! Verified records supply any second pass needed for border normalization.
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
fn produce_times(input: impl Read, window: Window, sender: SyncSender<io::Result<Option<f64>>>) {
    let result = (|| -> io::Result<()> {
        let mut reader = BufReader::new(input);
        let mut validator = WindowTimes::new(window);
        let mut line = Vec::new();
        let limit = window.count() as u64 * 2048 + 256 * 1024;
        let mut total_bytes = 0_u64;
        loop {
            line.clear();
            let size = (&mut reader)
                .take(MAX_DIAGNOSTIC_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if size == 0 {
                break;
            }
            total_bytes += size as u64;
            if size as u64 > MAX_DIAGNOSTIC_LINE || total_bytes > limit {
                return Err(invalid(
                    "continuous diagnostic output exceeds planned bound",
                ));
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
                && sender.send(Ok(Some(validator.times[before]))).is_err()
            {
                return Ok(());
            }
        }
        validator.finish()?;
        Ok(())
    })();
    let _ = sender.send(result.map(|()| None));
}

fn receive_with_timeout<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    missing: &'static str,
    idle: std::time::Duration,
) -> io::Result<Option<T>> {
    match reader.recv_timeout(idle) {
        Ok(value) => value,
        Err(RecvTimeoutError::Timeout) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "continuous decoder made no paired sample progress",
        )),
        Err(RecvTimeoutError::Disconnected) => Err(invalid(missing)),
    }
}

fn receive<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    missing: &'static str,
) -> io::Result<Option<T>> {
    receive_with_timeout(reader, missing, crate::media_process::DECODE_IDLE)
}

fn receive_sample<T>(
    reader: &Receiver<io::Result<Option<T>>>,
    missing: &'static str,
) -> io::Result<T> {
    receive(reader, missing)?.ok_or_else(|| invalid(missing))
}

fn receive_end<T>(reader: &Receiver<io::Result<Option<T>>>, extra: &'static str) -> io::Result<()> {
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
    let mut child = window_command(path, window, context.options.effective_decoder_threads())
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
            // Progress observation allocates a path and locks shared state.
            // Avoid doing that once for every sample in a large media library.
            let mut last_report = std::time::Instant::now();
            for index in 0..expected {
                let grid = receive_sample(&raw_reader, "missing continuous RGB grid")?;
                let time = receive_sample(&time_reader, "missing continuous timestamp")?;
                consume(time, &grid)?;
                if index == 0
                    || index + 1 == expected
                    || last_report.elapsed() >= std::time::Duration::from_millis(100)
                {
                    context.stage.video_progress(
                        path,
                        duration,
                        (index + 1) as f64 / f64::from(window.hz),
                        index + 1,
                    );
                    last_report = std::time::Instant::now();
                }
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

fn restore(
    plan: &CheckpointPlan,
    window: Window,
    stats: &mut FingerprintCacheStats,
) -> Option<Record> {
    let path = checkpoint_path(&plan.root, window);
    match read_record(&path, plan.key, window) {
        Ok(record) => Some(record),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                stats.warnings.push(ScanIssue { path, error });
            }
            None
        }
    }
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
    let mut assembly = Assembly::new();
    let mut times = Vec::new();
    let mut previous: Option<Record> = None;
    let mut next = 0;
    context.stage.video_coverage(path, duration, 0.0);
    let mut pending = PendingBatch::default();
    // Scan each path once, retaining at most one validated record beyond
    // a gap. Cold scans still run one child. A hit is counted only after
    // checking the join against the actual preceding record.
    let mut saved = None;
    while let Some(&first) = windows.get(next) {
        identity.check(path)?;
        if let Some(record) = saved.take().or_else(|| restore(plan, first, stats)) {
            if let Some(previous) = &previous
                && !record.matches_overlap(previous, first)
            {
                return Err(invalid("continuous restored checkpoint overlap mismatch"));
            }
            assembly.push(&record, first, &mut times, context.stage)?;
            previous = Some(record.tail(first.hz));
            stats.segment_hits += 1;
            next += 1;
            context
                .stage
                .video_coverage(path, duration, times.len() as f64 / f64::from(first.hz));
            continue;
        }
        let mut stop = next + 1;
        while let Some(&window) = windows.get(stop) {
            if let Some(record) = restore(plan, window, stats) {
                saved = Some(record);
                break;
            }
            stop += 1;
        }
        let session = Window {
            end: windows[stop - 1].end,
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
            // Refuse to publish the repaired boundary if even one byte
            // of the following saved lookbehind disagrees with this run.
            if next + 1 == stop
                && let Some(right) = &saved
                && !right.matches_overlap(&current, windows[stop])
            {
                return Err(invalid(
                    "continuous decoded overlap differs from saved suffix",
                ));
            }
            assembly.push(&current, window, &mut times, context.stage)?;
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
            pending.enqueue(
                window,
                complete,
                batch_limit,
                plan,
                stats,
                &mut check_source,
            )?;
            next += 1;
            Ok(())
        })?;
        if next != stop {
            return Err(invalid("incomplete continuous checkpoint gap"));
        }
    }
    if next != windows.len() || times.len() != windows[0].timeline.samples(windows[0].hz) as usize {
        return Err(invalid("incomplete continuous checkpoint assembly"));
    }
    assembly.validate(&mut times)?;
    pending.flush(plan, stats, &mut check_source)?;
    assembly.finish(path, duration, plan, stats, context.stage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn test_window() -> Window {
        Window {
            start: 0,
            end: 1,
            hz: 4,
            timeline: Timeline::new(24, 1, 24).unwrap(),
        }
    }

    fn raw_results(data: Vec<u8>, count: usize) -> Vec<io::Result<Option<Vec<u8>>>> {
        let (sender, receiver) = mpsc::sync_channel(8);
        produce_raw(Cursor::new(data), count, sender);
        receiver.try_iter().collect()
    }

    #[test]
    fn raw_pipe_accepts_complete_frames_and_exact_eof() {
        let data = vec![42; GRID_BYTES * 2];
        let results = raw_results(data, 2);
        assert_eq!(results.len(), 3);
        assert_eq!(
            results[0].as_ref().unwrap().as_ref().unwrap().len(),
            GRID_BYTES
        );
        assert_eq!(results[0].as_ref().unwrap().as_ref().unwrap()[0], 42);
        assert!(results[2].as_ref().unwrap().is_none());
    }

    #[test]
    fn raw_pipe_rejects_truncation_and_extra_output() {
        let short = raw_results(vec![7; GRID_BYTES + 1], 2);
        assert_eq!(short.len(), 2);
        assert_eq!(
            short[1].as_ref().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );

        let extra = raw_results(vec![7; GRID_BYTES + 1], 1);
        assert_eq!(extra.len(), 2);
        assert!(extra[1].is_err());
    }

    #[test]
    fn raw_pipe_backpressure_drains_without_deadlock() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let producer = std::thread::spawn(move || {
            produce_raw(Cursor::new(vec![9; GRID_BYTES * 12]), 12, sender);
        });
        for _ in 0..12 {
            let frame = receive_sample(&receiver, "missing test grid").unwrap();
            assert_eq!(frame.len(), GRID_BYTES);
            assert_eq!(frame[0], 9);
        }
        receive_end(&receiver, "extra test grids").unwrap();
        producer.join().unwrap();
    }

    fn valid_diagnostics() -> Vec<u8> {
        let mut lines = String::from("[showinfo] config in time_base: 1/24, frame_rate: 24/1\n");
        for (i, time) in ["0", "0.25", "0.5", "0.75"].iter().enumerate() {
            lines.push_str(&format!(
                "[showinfo] n: {i} pts: {} pts_time:{time}\n",
                i * 6
            ));
        }
        lines.into_bytes()
    }

    #[test]
    fn diagnostic_pipe_emits_only_complete_validated_samples() {
        let (sender, receiver) = mpsc::sync_channel(8);
        produce_times(Cursor::new(valid_diagnostics()), test_window(), sender);
        let times: Vec<_> = (0..4)
            .map(|_| receive_sample(&receiver, "missing test timestamp").unwrap())
            .collect();
        assert_eq!(times, [0.0, 0.25, 0.5, 0.75]);
        receive_end(&receiver, "extra test timestamps").unwrap();
    }

    #[test]
    fn diagnostic_pipe_rejects_partial_showinfo_and_displaced_pts() {
        let mut incomplete = valid_diagnostics();
        incomplete.extend_from_slice(b"[showinfo] n: 4 pts: 24 pts_time:");
        let (sender, receiver) = mpsc::sync_channel(8);
        produce_times(Cursor::new(incomplete), test_window(), sender);
        for _ in 0..4 {
            receive_sample(&receiver, "missing test timestamp").unwrap();
        }
        assert!(receive_end(&receiver, "extra test timestamp").is_err());

        let (sender, receiver) = mpsc::sync_channel(8);
        produce_times(
            Cursor::new(b"[showinfo] config in time_base: 1/24, frame_rate: 24/1\n[showinfo] n: 0 pts: 6 pts_time:0\n"),
            test_window(),
            sender,
        );
        assert!(receive_sample(&receiver, "missing test timestamp").is_err());
    }

    #[test]
    fn diagnostic_pipe_rejects_excess_total_output() {
        let (sender, receiver) = mpsc::sync_channel(8);
        let mut text = vec![b'x'; 60 * 1024];
        text.push(b'\n');
        let mut input = Vec::new();
        for _ in 0..5 {
            input.extend_from_slice(&text);
        }
        produce_times(Cursor::new(input), test_window(), sender);
        let error = receive_sample(&receiver, "missing test timestamp").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn stalled_diagnostic_pipe_times_out_and_raw_backpressure_unblocks() {
        let (raw_sender, raw_reader) = mpsc::sync_channel(1);
        let (time_sender, time_reader) = mpsc::sync_channel::<io::Result<Option<f64>>>(1);
        let producer = std::thread::spawn(move || {
            // Simulate a misbehaving child writing RGB ahead of all stderr.
            produce_raw(Cursor::new(vec![3; GRID_BYTES * 8]), 8, raw_sender);
        });
        assert_eq!(
            receive_sample(&raw_reader, "missing test grid").unwrap()[0],
            3
        );
        let error = receive_with_timeout(
            &time_reader,
            "missing test timestamp",
            std::time::Duration::from_millis(50),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(raw_reader);
        drop(time_reader);
        drop(time_sender);
        producer.join().unwrap();
    }

    #[test]
    fn disconnected_pipe_is_refused() {
        let (sender, receiver) = mpsc::sync_channel::<io::Result<Option<f64>>>(1);
        drop(sender);
        assert!(receive_sample(&receiver, "missing test timestamp").is_err());
    }
}
