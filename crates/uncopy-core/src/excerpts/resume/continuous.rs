//! Experimental one-session suffix transport, isolated from segmented keys.
//! The temporary transport spool is bounded by the validated timeline. It
//! deliberately duplicates the assembly spool until a pipe implementation
//! can establish equivalent cancellation and backpressure guarantees.
use super::*;
use std::io::BufRead;

/// Independent reader/writer file offsets. Remove the temporary name before
/// the child starts, so abrupt scanner termination cannot strand a named
/// session spool. The OS releases storage after the last open handle closes.
fn anonymous_pair() -> io::Result<(File, File)> {
    let temporary = tempfile::NamedTempFile::new()?;
    let reader = temporary.reopen()?;
    let writer = temporary.reopen()?;
    temporary.close()?;
    Ok((reader, writer))
}

/// A growing file may end in a partial diagnostic line. Leave that line
/// unread until the next poll; after exit an incomplete line is an error.
fn drain_diagnostics(
    reader: &mut BufReader<File>,
    validator: &mut WindowTimes,
    finished: bool,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    loop {
        let position = reader.stream_position()?;
        buffer.clear();
        let size = (&mut *reader)
            .take(64 * 1024 + 1)
            .read_until(b'\n', &mut buffer)?;
        if size == 0 {
            return Ok(());
        }
        if size > 64 * 1024 {
            return Err(invalid("continuous diagnostic line exceeds limit"));
        }
        if !buffer.ends_with(b"\n") {
            if finished {
                // FFmpeg can terminate a non-frame diagnostic without a newline.
                // Never accept a partially written showinfo sample.
                if buffer.windows(8).any(|part| part == b"showinfo") {
                    return Err(invalid("incomplete continuous timestamp line"));
                }
                return Ok(());
            }
            reader.seek(SeekFrom::Start(position))?;
            return Ok(());
        }
        validator.accept(&buffer)?;
    }
}

fn run_session(
    path: &Path,
    window: Window,
    duration: f64,
    context: &DecodeContext<'_, '_>,
    mut consume: impl FnMut(f64, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    // Independent offsets, with no persistent temporary name.
    let (raw_reader, raw_writer) = anonymous_pair()?;
    let (diagnostic_reader, diagnostic_writer) = anonymous_pair()?;
    let mut raw = BufReader::with_capacity(GRID_BYTES * 8, raw_reader);
    let mut diagnostics = BufReader::new(diagnostic_reader);
    let expected = window.count();
    let raw_limit = expected as u64 * GRID_BYTES as u64;
    let diagnostic_limit = expected as u64 * 2048 + 256 * 1024;
    let mut validator = WindowTimes::new(window);
    let mut consumed = 0;
    let mut grid = [0; GRID_BYTES];
    let _timer = context.stage.decoder_timer();
    let mut child = window_command(path, window)
        .stdout(Stdio::from(raw_writer))
        .stderr(Stdio::from(diagnostic_writer))
        .spawn()?;
    context.stage.video_attempt(path, duration);
    let mut pump = |finished| -> io::Result<u64> {
        let bytes = raw.get_ref().metadata()?.len();
        let diagnostics_bytes = diagnostics.get_ref().metadata()?.len();
        if bytes > raw_limit || diagnostics_bytes > diagnostic_limit {
            return Err(invalid("continuous decoder output exceeds planned bound"));
        }
        drain_diagnostics(&mut diagnostics, &mut validator, finished)?;
        let before = consumed;
        while consumed < validator.times.len() && (consumed as u64 + 1) * GRID_BYTES as u64 <= bytes
        {
            raw.read_exact(&mut grid)?;
            consume(validator.times[consumed], &grid)?;
            consumed += 1;
        }
        // Only paired frames reset the idle watchdog. Cache restoration,
        // source hashing and diagnostic noise are not sampled-frame work.
        if consumed != before {
            context.stage.video_progress(
                path,
                duration,
                consumed as f64 / f64::from(window.hz),
                consumed,
            );
        }
        if finished && (consumed != expected || bytes != raw_limit) {
            return Err(invalid("incomplete continuous decoder output"));
        }
        Ok(consumed as u64)
    };
    let status = crate::media_process::wait_with_idle(
        &mut child,
        crate::media_process::DECODE_IDLE,
        || pump(false),
    )?;
    if !status.success() {
        return Err(invalid("continuous FFmpeg session failed"));
    }
    pump(true)?;
    validator.finish()?;
    context.stage.record_spool(raw_limit);
    Ok(())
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
