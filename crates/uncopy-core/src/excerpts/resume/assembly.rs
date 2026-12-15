//! Checkpoints require complete input. Keep the FULL thumbnails and observe
//! borders once across owned frames. Only a surviving region needs raw replay.
use super::*;

pub(super) struct Assembly {
    detector: Option<Box<BorderDetector>>,
    samples: Vec<Sample>,
    pins: Vec<blake3::Hash>,
}

impl Record {
    // Bind both passes even if a concurrent writer replaces a checkpoint
    // with another internally valid record. Include the overlap and exact
    // timestamp bits, which the CFR tolerance alone cannot distinguish.
    fn pin(&self) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        for time in &self.times {
            hash.update(&time.to_le_bytes());
        }
        hash.update(&self.raw).finalize()
    }
}

impl Assembly {
    pub(super) fn new() -> Self {
        Self {
            detector: Some(Box::new(BorderDetector::new())),
            samples: Vec::new(),
            pins: Vec::new(),
        }
    }

    pub(super) fn push(
        &mut self,
        record: &Record,
        window: Window,
        times: &mut Vec<f64>,
        stage: &Stage<'_>,
    ) -> io::Result<()> {
        let _timer = stage.fingerprint_timer();
        let start = times.len();
        record.append(window, times, |raw| {
            let grids = raw.as_chunks::<GRID_BYTES>().0;
            self.samples.reserve(grids.len());
            for (&time, grid) in record.times[window.overlap()..].iter().zip(grids) {
                if let Some(detector) = &mut self.detector {
                    detector.observe(grid);
                    if detector.rules_out_borders() {
                        self.detector = None;
                        self.pins.clear();
                    }
                }
                self.samples.push(Sample {
                    time,
                    frame: thumbnail(grid, VisualRegion::FULL),
                });
            }
            Ok(())
        })?;
        if self.samples.len() != times.len() || times.len() == start {
            return Err(invalid("incomplete assembly thumbnails"));
        }
        if self.detector.is_some() {
            self.pins.push(record.pin());
        }
        Ok(())
    }

    pub(super) fn validate(&self, times: &mut Vec<f64>) -> io::Result<()> {
        decoder::validate_samples(
            times,
            self.samples.len() as u64 * GRID_BYTES as u64,
            None,
            false,
        )?;
        Ok(())
    }

    // Only called after all pending records pass the full-source guard
    // and publication. The store verifies the source again after replay.
    pub(super) fn finish(
        mut self,
        path: &Path,
        duration: f64,
        plan: &CheckpointPlan,
        stats: &mut FingerprintCacheStats,
        stage: &Stage<'_>,
    ) -> io::Result<Decoded> {
        let _timer = stage.fingerprint_timer();
        let clip = |region, samples| Clip {
            path: path.to_owned(),
            duration,
            region,
            is_crop: false,
            samples,
        };
        self.samples.shrink_to_fit();
        let count = self.samples.len();
        let mut clips = vec![clip(VisualRegion::FULL, self.samples)];
        if let Some(region) = self.detector.and_then(|detector| detector.region()) {
            if self.pins.len() != plan.windows.len() {
                return Err(invalid("incomplete checkpoint replay plan"));
            }
            let mut samples = Vec::with_capacity(count);
            for (&window, pin) in plan.windows.iter().zip(self.pins) {
                let (record, size) =
                    read_sized_record(&checkpoint_path(&plan.root, window), plan.key, window)?;
                stats.segment_replay_bytes = stats.segment_replay_bytes.saturating_add(size);
                if record.pin() != pin {
                    return Err(invalid("checkpoint changed during border replay"));
                }
                // The pinned first pass already checked the complete overlap.
                let skip = window.overlap();
                let grids = record.raw.as_chunks::<GRID_BYTES>().0;
                for (&time, grid) in record.times[skip..].iter().zip(&grids[skip..]) {
                    samples.push(Sample {
                        time,
                        frame: thumbnail(grid, region),
                    });
                }
            }
            if samples.len() != count {
                return Err(invalid("incomplete checkpoint border replay"));
            }
            clips.push(clip(region, samples));
        }
        Ok(Decoded {
            software_fallback: false,
            timeline_recovered: false,
            partial: None,
            clips,
            crop_source: None,
        })
    }
}
