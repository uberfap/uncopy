//! Raw grid transport. Never wait for stderr while draining stdout.
use super::*;
use crate::spatial::GridFrame;
use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::atomic::{AtomicU64, Ordering},
};

// Never decide after the shortest recoverable prefix. A shorter EOF
// must also be too short to establish a border.
const WINDOW: usize = decoder::MIN_RECOVERY_SAMPLES;
const _: () = assert!(WINDOW <= crate::spatial::MIN_BORDER_FRAMES);

pub(super) enum Grids {
    Replay(File),
    Full(Vec<Sample>),
}

impl Grids {
    pub(super) fn spool_bytes(&self) -> io::Result<u64> {
        match self {
            Self::Replay(file) => Ok(file.metadata()?.len()),
            Self::Full(_) => Ok(0),
        }
    }
}

/// Keep only a short initial window of raw grids in RAM. Occupied border
/// cells never become empty again. If both axes are ruled out within this
/// window, even the shortest recoverable prefix has no border hypothesis.
/// Otherwise spill the entire sequence and let the reference code inspect
/// exactly the validated prefix, never the untrusted tail.
pub(super) fn drain(
    mut input: impl Read,
    bytes: &AtomicU64,
    stage: &Stage<'_>,
) -> io::Result<Grids> {
    let mut detector = BorderDetector::new();
    let mut prefix = Vec::<GridFrame>::with_capacity(WINDOW);
    let mut samples = Vec::new();
    let mut replay: Option<BufWriter<File>> = None;
    let mut grid = [0; GRID_BYTES];
    loop {
        let mut filled = 0;
        while filled < GRID_BYTES {
            match input.read(&mut grid[filled..]) {
                // All bytes including a short final grid are counted. The
                // common timestamp validator rejects any trailing bytes.
                Ok(0) => {
                    if let Some(mut file) = replay {
                        file.flush()?;
                        return Ok(Grids::Replay(
                            file.into_inner().map_err(|e| e.into_error())?,
                        ));
                    }
                    // Fewer than the minimum observations cannot form a border.
                    let _timer = stage.fingerprint_timer();
                    samples.extend(prefix.iter().map(full));
                    return Ok(Grids::Full(samples));
                }
                Ok(n) => {
                    bytes.fetch_add(n as u64, Ordering::Relaxed);
                    filled += n;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        if let Some(file) = &mut replay {
            file.write_all(&grid)?;
            continue;
        }
        let _timer = stage.fingerprint_timer();
        if !samples.is_empty() {
            samples.push(full(&grid));
            continue;
        }
        detector.observe(&grid);
        prefix.push(grid);
        if detector.rules_out_borders() {
            samples.extend(prefix.drain(..).map(|frame| full(&frame)));
        } else if prefix.len() == WINDOW {
            let mut file = BufWriter::with_capacity(GRID_BYTES * 8, tempfile::tempfile()?);
            for frame in &prefix {
                file.write_all(frame)?;
            }
            prefix.clear();
            replay = Some(file);
        }
    }
}

fn full(grid: &GridFrame) -> Sample {
    // The owner assigns timestamps only after validating the exact count.
    Sample {
        time: f64::NAN,
        frame: thumbnail(grid, VisualRegion::FULL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_fragmented_grids_and_counts_incomplete_tails() {
        let stage = Stage::new("fixture", 1, None);
        let mut raw = vec![255; GRID_BYTES * 10 + 3];
        raw[GRID_BYTES..GRID_BYTES * 2].fill(42);
        let bytes = AtomicU64::new(0);
        struct Fragmented<'a>(&'a [u8]);
        impl Read for Fragmented<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = buf.len().min(37);
                self.0.read(&mut buf[..n])
            }
        }
        let input = Fragmented(&raw);
        let Grids::Full(samples) = drain(input, &bytes, &stage).unwrap() else {
            panic!()
        };
        assert_eq!(samples.len(), 10);
        assert_eq!(samples[1].frame, [42; BYTES]);
        assert_eq!(bytes.load(Ordering::Relaxed), raw.len() as u64);
        let mut times = (0..10).map(f64::from).collect();
        assert!(decoder::validate_samples(&mut times, bytes.into_inner(), None, true).is_err());
    }

    #[test]
    fn later_bright_frames_must_not_erase_a_recoverable_border() {
        let stage = Stage::new("fixture", 1, None);
        let mut raw = vec![255; GRID_BYTES * 10];
        for grid in raw.as_chunks_mut::<GRID_BYTES>().0.iter_mut().take(8) {
            grid[..64 * 8 * 3].fill(0);
            grid[64 * 56 * 3..].fill(0);
        }
        let Grids::Replay(mut file) = drain(&raw[..], &AtomicU64::new(0), &stage).unwrap() else {
            panic!()
        };
        file.rewind().unwrap();
        let mut recovered = Vec::new();
        file.read_to_end(&mut recovered).unwrap();
        assert_eq!(raw, recovered);
    }
}
