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
    pub(super) fn decoded_bytes(&self) -> io::Result<u64> {
        match self {
            Self::Replay(file) => Ok(file.metadata()?.len()),
            Self::Full(samples) => Ok(samples.len() as u64 * GRID_BYTES as u64),
        }
    }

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
pub(super) struct Collector {
    detector: BorderDetector,
    prefix: Vec<GridFrame>,
    samples: Vec<Sample>,
    replay: Option<BufWriter<File>>,
    complete_only: bool,
}

impl Collector {
    pub(super) fn new() -> Self {
        Self {
            detector: BorderDetector::new(),
            prefix: Vec::with_capacity(WINDOW),
            samples: Vec::new(),
            replay: None,
            complete_only: false,
        }
    }

    /// Only checkpoint assembly can use later observations: it rejects
    /// incomplete input and cannot return a recoverable shorter prefix.
    pub(super) fn complete() -> Self {
        Self {
            complete_only: true,
            ..Self::new()
        }
    }

    pub(super) fn push(&mut self, grid: &GridFrame, stage: &Stage<'_>) -> io::Result<()> {
        if self.replay.is_some() {
            if self.complete_only {
                let _timer = stage.fingerprint_timer();
                self.detector.observe(grid);
                if self.detector.rules_out_borders() {
                    let mut spool = self.replay.take().unwrap();
                    spool.flush()?;
                    let bytes = spool.get_ref().metadata()?.len();
                    if !bytes.is_multiple_of(GRID_BYTES as u64) {
                        return Err(io::Error::other("incomplete assembly spool"));
                    }
                    // Convert the already spooled prefix exactly once; stop
                    // writing raw grids as soon as both axes are excluded.
                    let file = spool.into_inner().map_err(|e| e.into_error())?;
                    let mut reader = BufReader::with_capacity(GRID_BYTES * 64, file);
                    reader.rewind()?;
                    let mut previous = [0; GRID_BYTES];
                    for _ in 0..bytes / GRID_BYTES as u64 {
                        reader.read_exact(&mut previous)?;
                        self.samples.push(full(&previous));
                    }
                    self.samples.push(full(grid));
                    // Count writes even though the temporary file is dropped.
                    stage.record_spool(bytes);
                    return Ok(());
                }
            }
            return self.replay.as_mut().unwrap().write_all(grid);
        }
        let _timer = stage.fingerprint_timer();
        if !self.samples.is_empty() {
            self.samples.push(full(grid));
            return Ok(());
        }
        self.detector.observe(grid);
        self.prefix.push(*grid);
        if self.detector.rules_out_borders() {
            self.samples
                .extend(self.prefix.drain(..).map(|frame| full(&frame)));
        } else if self.prefix.len() == WINDOW {
            let mut file = BufWriter::with_capacity(GRID_BYTES * 8, tempfile::tempfile()?);
            for frame in &self.prefix {
                file.write_all(frame)?;
            }
            self.prefix.clear();
            self.replay = Some(file);
        }
        Ok(())
    }

    pub(super) fn push_bytes(&mut self, raw: &[u8], stage: &Stage<'_>) -> io::Result<()> {
        let (grids, remainder) = raw.as_chunks::<GRID_BYTES>();
        if !remainder.is_empty() {
            return Err(io::Error::other("incomplete assembly RGB grid"));
        }
        for grid in grids {
            self.push(grid, stage)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, stage: &Stage<'_>) -> io::Result<Grids> {
        if let Some(mut file) = self.replay {
            file.flush()?;
            return Ok(Grids::Replay(
                file.into_inner().map_err(|e| e.into_error())?,
            ));
        }
        // Fewer than the minimum observations cannot form a border.
        let _timer = stage.fingerprint_timer();
        self.samples.extend(self.prefix.iter().map(full));
        Ok(Grids::Full(self.samples))
    }
}

pub(super) fn drain(
    mut input: impl Read,
    bytes: &AtomicU64,
    stage: &Stage<'_>,
) -> io::Result<Grids> {
    let mut collector = Collector::new();
    let mut grid = [0; GRID_BYTES];
    loop {
        let mut filled = 0;
        while filled < GRID_BYTES {
            match input.read(&mut grid[filled..]) {
                // All bytes including a short final grid are counted. The
                // common timestamp validator rejects any trailing bytes.
                Ok(0) => return collector.finish(stage),
                Ok(n) => {
                    bytes.fetch_add(n as u64, Ordering::Relaxed);
                    filled += n;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        collector.push(&grid, stage)?;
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
    fn record_chunks_skip_spool_only_after_border_exclusion() {
        let stage = Stage::new("fixture", 1, None);
        let mut collector = Collector::new();
        assert!(collector.push_bytes(&[0; 3], &stage).is_err());
        let bright = vec![255; 3 * GRID_BYTES];
        collector.push_bytes(&bright, &stage).unwrap();
        let other = vec![42; 9 * GRID_BYTES];
        collector.push_bytes(&other, &stage).unwrap();
        let assembled = collector.finish(&stage).unwrap();
        assert_eq!(assembled.spool_bytes().unwrap(), 0);
        assert_eq!(assembled.decoded_bytes().unwrap(), 12 * GRID_BYTES as u64);
        let Grids::Full(samples) = assembled else {
            panic!()
        };
        assert_eq!(samples[0].frame, [255; BYTES]);
        assert_eq!(samples[11].frame, [42; BYTES]);

        let mut raw = vec![255; 12 * GRID_BYTES];
        for grid in raw.as_chunks_mut::<GRID_BYTES>().0 {
            grid[..64 * 8 * 3].fill(0);
            grid[64 * 56 * 3..].fill(0);
        }
        let mut collector = Collector::new();
        for chunk in raw.chunks(3 * GRID_BYTES) {
            collector.push_bytes(chunk, &stage).unwrap();
        }
        let assembled = collector.finish(&stage).unwrap();
        assert_eq!(assembled.spool_bytes().unwrap(), raw.len() as u64);
        assert_eq!(assembled.decoded_bytes().unwrap(), raw.len() as u64);
        let Grids::Replay(mut file) = assembled else {
            panic!()
        };
        file.rewind().unwrap();
        let mut recovered = Vec::new();
        file.read_to_end(&mut recovered).unwrap();
        assert_eq!(recovered, raw);
    }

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
    fn complete_assembly_discards_spool_after_late_border_exclusion() {
        let stage = Stage::new("fixture", 1, None);
        let mut raw = vec![255; GRID_BYTES * 20];
        for grid in raw.as_chunks_mut::<GRID_BYTES>().0.iter_mut().take(12) {
            grid[..64 * 8 * 3].fill(0);
            grid[64 * 56 * 3..].fill(0);
        }
        let mut collector = Collector::complete();
        collector.push_bytes(&raw, &stage).unwrap();
        let assembled = collector.finish(&stage).unwrap();
        assert_eq!(assembled.spool_bytes().unwrap(), 0);
        assert_eq!(stage.spool_bytes(), 12 * GRID_BYTES as u64);
        assert_eq!(assembled.decoded_bytes().unwrap(), raw.len() as u64);
        let Grids::Full(samples) = assembled else {
            panic!()
        };
        for (sample, grid) in samples.iter().zip(raw.as_chunks::<GRID_BYTES>().0) {
            assert_eq!(sample.frame, full(grid).frame);
        }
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
