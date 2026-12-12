//! Optional high-resolution corroboration. Never filters or rewrites candidates.
use crate::{IntervalMatch, VisualRegion, VisualTransform};
use std::{
    collections::HashMap,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

mod motion;
mod spatial;
mod triage;
pub use motion::{LocalMotionEvidence, MotionMeasurement, MotionTransition, verify_local_motion};
pub use spatial::{Geometry, SpatialEvidence};
pub use triage::{Corroboration, ReviewHint, review_hint};

const SIDE: usize = 128;
const BYTES: usize = SIDE * SIDE * 3;
const TIMEOUT: Duration = Duration::from_secs(15);
const SAMPLES: usize = 7;

#[derive(Clone, Copy, Debug)]
pub struct DetailSample {
    pub left_time: f64,
    pub right_time: f64,
    pub rgb_mae: f64,
    pub gradient_cosine: Option<f64>,
}

#[derive(Debug)]
pub struct DetailTrial {
    pub offset_seconds: f64,
    pub calibration_cosine: Option<f64>,
    pub validation_cosine: Option<f64>,
    pub samples: Vec<DetailSample>,
}

#[derive(Debug)]
pub struct DetailEvidence {
    pub baseline: Vec<DetailSample>,
    pub baseline_cosine: Option<f64>,
    /// Independent fixed-geometry experiment on the original baseline frames.
    pub spatial: Option<SpatialEvidence>,
    pub trials: Vec<DetailTrial>,
    /// Index into trials; selected only by calibration evidence.
    pub chosen_trial: Option<usize>,
    /// Unsupported or incomplete refinement never implies a failed match.
    pub refinement_issue: Option<String>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn filter(region: VisualRegion, transform: VisualTransform) -> io::Result<String> {
    let (x, y, w, h) = (
        u32::from(region.x),
        u32::from(region.y),
        u32::from(region.width),
        u32::from(region.height),
    );
    if w == 0 || h == 0 || x + w > 64 || y + h > 64 {
        return Err(invalid("invalid detail region"));
    }
    let mut graph = if region.is_full_frame() {
        "format=rgb24,scale=128:128:flags=area,setsar=1".to_owned()
    } else {
        format!(
            "format=rgb24,scale=256:256:flags=area,crop={}:{}:{}:{},scale=128:128:flags=area,setsar=1",
            w * 4,
            h * 4,
            x * 4,
            y * 4
        )
    };
    graph.push_str(match transform {
        VisualTransform::Identity => "",
        VisualTransform::Rotate90Clockwise => ",transpose=clock",
        VisualTransform::Rotate180 => ",hflip,vflip",
        VisualTransform::Rotate270Clockwise => ",transpose=cclock",
        VisualTransform::ReflectHorizontal => ",hflip",
        VisualTransform::ReflectVertical => ",vflip",
        VisualTransform::ReflectMainDiagonal => ",transpose=clock,hflip",
        VisualTransform::ReflectAntiDiagonal => ",transpose=clock,vflip",
    });
    Ok(graph)
}

// Run-local cache only: no persisted frames or changes to fingerprint identity.
// Entries are bounded by count; when full, new keys are decoded without caching.
const MAX_CACHED_FRAMES: usize = 2048;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct FrameKey {
    path: PathBuf,
    seek: String,
    graph: String,
}

type SharedFrame = Arc<Vec<u8>>;
type FrameSlot = Arc<OnceLock<Result<SharedFrame, String>>>;

/// Share exact successful decode requests during a single verification run.
/// Simultaneous requests for the same key share one in-flight decode.
/// Failed requests are removed, so a later request can retry.
#[derive(Default)]
pub struct DetailFrameCache {
    frames: Mutex<HashMap<FrameKey, FrameSlot>>,
    requests: std::sync::atomic::AtomicUsize,
    decodes: std::sync::atomic::AtomicUsize,
    hits: std::sync::atomic::AtomicUsize,
}

#[derive(Clone, Copy, Debug)]
pub struct DetailCacheStats {
    pub requests: usize,
    pub decodes: usize,
    pub hits: usize,
    pub retained_frames: usize,
}

impl DetailFrameCache {
    pub fn stats(&self) -> DetailCacheStats {
        use std::sync::atomic::Ordering::Relaxed;
        DetailCacheStats {
            requests: self.requests.load(Relaxed),
            decodes: self.decodes.load(Relaxed),
            hits: self.hits.load(Relaxed),
            retained_frames: self.frames.lock().expect("detail cache").len(),
        }
    }

    fn get(&self, path: &Path, time: f64, graph: &str) -> io::Result<SharedFrame> {
        self.get_with(path, time, graph, frame)
    }

    fn get_with(
        &self,
        path: &Path,
        time: f64,
        graph: &str,
        decode: impl FnOnce(&Path, f64, &str) -> io::Result<Vec<u8>>,
    ) -> io::Result<SharedFrame> {
        use std::sync::atomic::Ordering::Relaxed;
        self.requests.fetch_add(1, Relaxed);
        if !time.is_finite() || time < 0.0 {
            return Err(invalid("invalid detail timestamp"));
        }
        let key = FrameKey {
            path: path.to_owned(),
            seek: seek_argument(time),
            graph: graph.to_owned(),
        };
        let slot = {
            let mut frames = self.frames.lock().expect("detail cache");
            if let Some(slot) = frames.get(&key) {
                Some(Arc::clone(slot))
            } else if frames.len() < MAX_CACHED_FRAMES {
                let slot = Arc::new(OnceLock::new());
                frames.insert(key.clone(), Arc::clone(&slot));
                Some(slot)
            } else {
                None
            }
        };
        let Some(slot) = slot else {
            self.decodes.fetch_add(1, Relaxed);
            return decode(path, time, graph).map(Arc::new);
        };
        let mut decoded = false;
        let result = slot.get_or_init(|| {
            decoded = true;
            self.decodes.fetch_add(1, Relaxed);
            decode(path, time, graph)
                .map(Arc::new)
                .map_err(|e| e.to_string())
        });
        if !decoded {
            self.hits.fetch_add(1, Relaxed);
        }
        match result {
            Ok(bytes) => Ok(Arc::clone(bytes)),
            Err(error) => {
                let mut frames = self.frames.lock().expect("detail cache");
                if frames.get(&key).is_some_and(|v| Arc::ptr_eq(v, &slot)) {
                    frames.remove(&key);
                }
                Err(io::Error::other(error.clone()))
            }
        }
    }
}

fn seek_argument(time: f64) -> String {
    format!("{:.6}", (time - 0.000002).max(0.0))
}

fn frame(path: &Path, time: f64, graph: &str) -> io::Result<Vec<u8>> {
    if !time.is_finite() || time < 0.0 || !path.is_absolute() || !path.is_file() {
        return Err(invalid("invalid detail frame source or timestamp"));
    }
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let seek = seek_argument(time);
    let mut child = command
        .args([
            "-nostdin",
            "-hide_banner",
            "-v",
            "error",
            "-filter_threads",
            "1",
            "-threads",
            "1",
            "-protocol_whitelist",
            "file",
            "-ss",
            &seek,
            "-i",
        ])
        .arg(path)
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-frames:v",
            "1",
            "-vf",
            graph,
            "-pix_fmt",
            "rgb24",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::with_capacity(BYTES);
        stdout.take((BYTES + 1) as u64).read_to_end(&mut bytes)?;
        Ok::<_, io::Error>(bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                break Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "detail decode timeout",
                ));
            }
            Err(error) => break Err(error),
        }
    };
    if status.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let bytes = reader
        .join()
        .map_err(|_| io::Error::other("detail reader failed"))??;
    if !status?.success() || bytes.len() != BYTES {
        return Err(io::Error::other("incomplete detail frame"));
    }
    Ok(bytes)
}

fn gradient_metrics(a: &[u8], b: &[u8]) -> (f64, Option<f64>) {
    debug_assert_eq!(a.len(), BYTES);
    debug_assert_eq!(b.len(), BYTES);
    let rgb = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum::<u64>() as f64
        / BYTES as f64;
    let luma = |v: &[u8]| {
        v.as_chunks::<3>()
            .0
            .iter()
            .map(|p| 77 * i64::from(p[0]) + 150 * i64::from(p[1]) + 29 * i64::from(p[2]))
            .collect::<Vec<_>>()
    };
    let (a, b) = (luma(a), luma(b));
    let (mut aa, mut bb, mut ab) = (0_i64, 0_i64, 0_i64);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = y * SIDE + x;
            for j in [
                (x + 1 < SIDE).then_some(i + 1),
                (y + 1 < SIDE).then_some(i + SIDE),
            ]
            .into_iter()
            .flatten()
            {
                let (u, v) = (a[j] - a[i], b[j] - b[i]);
                aa += u * u;
                bb += v * v;
                ab += u * v;
            }
        }
    }
    let cosine = if aa == 0 || bb == 0 {
        None
    } else {
        Some((ab as f64 / ((aa as f64) * (bb as f64)).sqrt()).clamp(-1.0, 1.0))
    };
    (rgb, cosine)
}

fn median(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let mut values: Vec<_> = values.collect::<Option<Vec<_>>>()?;
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    Some((values[(n - 1) / 2] + values[n / 2]) / 2.0)
}

fn positions(positions: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = positions.len().min(SAMPLES);
    (0..n)
        .map(|i| positions[((2 * i + 1) * positions.len()) / (2 * n)])
        .collect()
}

fn sample(a: &[u8], b: &[u8], left_time: f64, right_time: f64) -> DetailSample {
    let (rgb_mae, gradient_cosine) = gradient_metrics(a, b);
    DetailSample {
        left_time,
        right_time,
        rgb_mae,
        gradient_cosine,
    }
}

fn trial(offset_seconds: f64, samples: Vec<DetailSample>) -> DetailTrial {
    DetailTrial {
        offset_seconds,
        calibration_cosine: median(samples.iter().step_by(2).map(|s| s.gradient_cosine)),
        validation_cosine: median(samples.iter().skip(1).step_by(2).map(|s| s.gradient_cosine)),
        samples,
    }
}

fn choose(trials: &[DetailTrial]) -> Option<usize> {
    if trials.iter().any(|t| t.calibration_cosine.is_none()) {
        return None;
    }
    (0..trials.len()).max_by(|&a, &b| {
        let (a, b) = (&trials[a], &trials[b]);
        a.calibration_cosine
            .unwrap()
            .total_cmp(&b.calibration_cosine.unwrap())
            .then_with(|| b.offset_seconds.abs().total_cmp(&a.offset_seconds.abs()))
            .then_with(|| b.offset_seconds.total_cmp(&a.offset_seconds))
    })
}

/// Re-decode up to seven stratified recorded timestamp pairs at 128x128.
/// When baseline edge agreement is weak, measure five shared right-time
/// corrections using alternating calibration and held-out samples.
/// Seeks are approximate; results are corroboration, not calibrated confidence.
pub fn verify_detail(m: &IntervalMatch, right_duration: f64) -> io::Result<DetailEvidence> {
    verify_detail_cached(m, right_duration, &DetailFrameCache::default())
}

/// Reuse exact frame requests across candidates in the same scan.
pub fn verify_detail_cached(
    m: &IntervalMatch,
    right_duration: f64,
    cache: &DetailFrameCache,
) -> io::Result<DetailEvidence> {
    if m.overlay.is_some() {
        return Err(invalid(
            "overlay exclusions are not supported by detail verification",
        ));
    }
    if m.sampling_hz == 0 || !right_duration.is_finite() || right_duration <= 0.0 {
        return Err(invalid("invalid cadence or source duration"));
    }
    let lf = filter(m.left_region, m.transform)?;
    let rf = filter(m.right_region, VisualTransform::Identity)?;
    let times = positions(&m.aligned_positions);
    if times.is_empty() {
        return Err(invalid("no aligned timestamps"));
    }
    let mut left = Vec::with_capacity(times.len());
    let mut right = Vec::with_capacity(times.len());
    let mut baseline = Vec::with_capacity(times.len());
    for &(a, b) in &times {
        let image = cache.get(&m.left, a, &lf)?;
        let other = cache.get(&m.right, b, &rf)?;
        baseline.push(sample(&image, &other, a, b));
        left.push(image);
        right.push(other);
    }
    let baseline_cosine = median(baseline.iter().map(|s| s.gradient_cosine));
    let mut result = DetailEvidence {
        baseline,
        baseline_cosine,
        spatial: None,
        trials: Vec::new(),
        chosen_trial: None,
        refinement_issue: None,
    };
    if baseline_cosine.is_none_or(|v| v >= 0.6) {
        return Ok(result);
    }
    result.spatial = spatial::register(&left, &right);
    let step = 1.0 / f64::from(m.sampling_hz);
    let common: Vec<_> = times
        .iter()
        .enumerate()
        .filter_map(|(i, &(_, b))| (b - step >= 0.0 && b + step < right_duration).then_some(i))
        .collect();
    if common.len() < 4 {
        result.refinement_issue = Some("insufficient common samples".into());
        return Ok(result);
    }
    for k in -2..=2 {
        let shift = f64::from(k) * step / 2.0;
        let mut samples = Vec::with_capacity(common.len());
        for &i in &common {
            let (a, b) = times[i];
            if k == 0 {
                samples.push(result.baseline[i]);
            } else {
                match cache.get(&m.right, b + shift, &rf) {
                    Ok(other) => samples.push(sample(&left[i], &other, a, b + shift)),
                    Err(error) => {
                        result.refinement_issue = Some(error.to_string());
                        result.trials.clear();
                        return Ok(result);
                    }
                }
            }
        }
        result.trials.push(trial(shift, samples));
    }
    result.chosen_trial = choose(&result.trials);
    if result
        .chosen_trial
        .is_none_or(|i| result.trials[i].validation_cosine.is_none())
        || result.trials[2].validation_cosine.is_none()
    {
        result.chosen_trial = None;
        result.refinement_issue = Some("undefined edge agreement".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_requests_share_frames_but_distinct_geometry_does_not() {
        let cache = DetailFrameCache::default();
        let path = Path::new("fixture");
        let a = cache
            .get_with(path, 1.0, "a", |_, _, _| Ok(vec![42]))
            .unwrap();
        let b = cache
            .get_with(path, 1.0, "a", |_, _, _| panic!("duplicate decode"))
            .unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        let c = cache
            .get_with(path, 1.0, "b", |_, _, _| Ok(vec![43]))
            .unwrap();
        assert_eq!(*c, vec![43]);
        let stats = cache.stats();
        assert_eq!(
            (
                stats.requests,
                stats.decodes,
                stats.hits,
                stats.retained_frames
            ),
            (3, 2, 1, 2)
        );
    }

    #[test]
    fn failed_requests_are_retryable() {
        let cache = DetailFrameCache::default();
        let path = Path::new("fixture");
        assert!(
            cache
                .get_with(path, 1.0, "a", |_, _, _| Err(io::Error::other("failure")))
                .is_err()
        );
        assert_eq!(cache.stats().retained_frames, 0);
        assert!(
            cache
                .get_with(path, 1.0, "a", |_, _, _| Ok(vec![1]))
                .is_ok()
        );
        assert_eq!(cache.stats().decodes, 2);
    }

    #[test]
    fn concurrent_duplicate_requests_decode_once() {
        let cache = DetailFrameCache::default();
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        cache
                            .get_with(Path::new("fixture"), 1.0, "a", |_, _, _| {
                                std::thread::sleep(Duration::from_millis(5));
                                Ok(vec![42])
                            })
                            .unwrap()
                    })
                })
                .collect();
            for thread in threads {
                assert_eq!(*thread.join().unwrap(), vec![42]);
            }
        });
        let stats = cache.stats();
        assert_eq!((stats.requests, stats.decodes, stats.hits), (8, 1, 7));
    }

    #[test]
    fn signed_edges_discriminate_equal_coarse_averages() {
        let a: Vec<_> = (0..BYTES)
            .map(|i| if i / 3 % 2 == 0 { 32 } else { 224 })
            .collect();
        let b: Vec<_> = a.iter().map(|&v| 255 - v).collect();
        assert_eq!(gradient_metrics(&a, &a), (0.0, Some(1.0)));
        assert_eq!(gradient_metrics(&a, &b), (192.0, Some(-1.0)));
        assert_eq!(gradient_metrics(&vec![0; BYTES], &a).1, None);
    }

    #[test]
    fn selection_uses_calibration_only_and_prefers_zero_on_ties() {
        let t = |offset_seconds, calibration_cosine, validation_cosine| DetailTrial {
            offset_seconds,
            calibration_cosine: Some(calibration_cosine),
            validation_cosine: Some(validation_cosine),
            samples: vec![],
        };
        assert_eq!(choose(&[t(0.0, 0.5, 0.9), t(0.125, 0.8, 0.1)]), Some(1));
        assert_eq!(choose(&[t(-0.125, 0.8, 0.1), t(0.0, 0.8, 0.1)]), Some(1));
        assert_eq!(median([Some(0.3), None].into_iter()), None);
    }

    #[test]
    fn stratified_positions_preserve_short_support() {
        let p: Vec<_> = (0..14).map(|i| (f64::from(i), f64::from(i + 1))).collect();
        assert_eq!(positions(&p[..3]), p[..3]);
        assert_eq!(
            positions(&p),
            p.iter().skip(1).step_by(2).copied().collect::<Vec<_>>()
        );
    }
}
