//! Experimental acoustic landmark retrieval. Times refer to decoded audio,
//! not container/video presentation timestamps.
use crate::{CacheValidation, ScanIssue, ScanReport, exact::discover};
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

mod cache;
mod secondary;
pub use cache::AudioCacheStats;
pub use secondary::SecondaryAnchorStats;

const RATE: usize = 8000;
const WINDOW: usize = 1024;
const HOP: usize = 512;
const MAX_FRAMES: usize = 4_000_000;
const MAX_WORKERS: usize = 8;
const AUTO_WORKERS: usize = 4;
const BUDGET_ERROR: &str = "audio fingerprint budget exceeded";
const MAX_POSTINGS: usize = 128;
const MAX_OFFSETS: usize = 250_000;
const MAX_HYPOTHESES: usize = 8;
const MIN_VOTES: u32 = 8;
const MIN_RUN: usize = 16;
// Experimental low-signal profile. Silence still has no spectral peaks.
const MIN_RMS: f32 = 8.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Peaks([u16; 3]);

impl Peaks {
    fn informative(self) -> bool {
        self.0[1] != 0
    }

    fn agrees(self, other: Self) -> bool {
        if !self.informative() || !other.informative() {
            return false;
        }
        let mut used = [false; 3];
        let mut count = 0;
        for a in self.0.into_iter().filter(|&p| p != 0) {
            if let Some(i) = other
                .0
                .iter()
                .enumerate()
                .position(|(i, &b)| !used[i] && b != 0 && a.abs_diff(b) <= 1)
            {
                used[i] = true;
                count += 1;
            }
        }
        count >= 2
    }
}

struct Spectrum {
    window: [f32; WINDOW],
    reverse: [usize; WINDOW],
    twiddle: [(f32, f32); WINDOW / 2],
}

impl Spectrum {
    fn new() -> Self {
        Self {
            window: std::array::from_fn(|i| {
                0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (WINDOW - 1) as f32).cos()
            }),
            reverse: std::array::from_fn(|i| i.reverse_bits() >> (usize::BITS - WINDOW.ilog2())),
            twiddle: std::array::from_fn(|i| {
                let angle = -std::f32::consts::TAU * i as f32 / WINDOW as f32;
                (angle.cos(), angle.sin())
            }),
        }
    }

    fn peaks(&self, bytes: &[u8; WINDOW * 2]) -> Peaks {
        let mut re = [0.0_f32; WINDOW];
        let mut im = [0.0_f32; WINDOW];
        let mut energy = 0.0;
        for (i, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
            let v = f32::from(i16::from_le_bytes(*pair));
            energy += v * v;
            re[self.reverse[i]] = v * self.window[i];
        }
        // Exclude silence/very quiet samples, not merely low peak counts.
        if energy / (WINDOW as f32) < MIN_RMS * MIN_RMS {
            return Peaks::default();
        }
        let mut width = 2;
        while width <= WINDOW {
            let half = width / 2;
            for start in (0..WINDOW).step_by(width) {
                for j in 0..half {
                    let a = start + j;
                    let b = a + half;
                    let (c, s) = self.twiddle[j * WINDOW / width];
                    let x = re[b] * c - im[b] * s;
                    let y = re[b] * s + im[b] * c;
                    re[b] = re[a] - x;
                    im[b] = im[a] - y;
                    re[a] += x;
                    im[a] += y;
                }
            }
            width *= 2;
        }
        let power: [f32; WINDOW / 2] = std::array::from_fn(|i| re[i] * re[i] + im[i] * im[i]);
        let mut top = [(0.0_f32, 0_usize); 3];
        // 125 Hz to 3.5 kHz; ignore near-DC and codec-sensitive high frequencies.
        for i in 16..448 {
            let p = power[i];
            if p <= power[i - 1] || p <= power[i + 1] || p <= top[2].0 {
                continue;
            }
            if let Some(slot) = top.iter().position(|&(v, _)| p > v) {
                for j in (slot + 1..3).rev() {
                    top[j] = top[j - 1];
                }
                top[slot] = (p, i);
            }
        }
        // Suppress weak leakage and keep two-bin (~15.6 Hz) frequency buckets.
        let mut result = Peaks::default();
        for (slot, (power, bin)) in top.into_iter().enumerate() {
            if power > 0.0 && power >= top[0].0 * 0.03 {
                result.0[slot] = bin.div_ceil(2) as u16;
            }
        }
        result
    }
}

fn fingerprints(mut input: impl Read, cap: usize, progress: &AtomicU64) -> io::Result<Vec<Peaks>> {
    let spectrum = Spectrum::new();
    let mut bytes = [0_u8; WINDOW * 2];
    let mut filled = 0;
    let mut frames = Vec::new();
    loop {
        match input.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(n) => {
                filled += n;
                progress.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
        if filled == bytes.len() {
            if frames.len() == cap {
                return Err(io::Error::other(BUDGET_ERROR));
            }
            frames.push(spectrum.peaks(&bytes));
            bytes.copy_within(HOP * 2.., 0);
            filled -= HOP * 2;
        }
    }
    if !filled.is_multiple_of(2) {
        return Err(io::Error::other("truncated PCM sample"));
    }
    if frames.is_empty() {
        return Err(io::Error::other(
            "audio shorter than one fingerprint window",
        ));
    }
    Ok(frames)
}

fn decode(path: &Path, cap: usize) -> io::Result<Vec<Peaks>> {
    let source = path.canonicalize()?;
    let before = source.metadata()?;
    if !before.is_file() {
        return Err(io::Error::other(format!("expected a file: {path:?}")));
    }
    let mut child = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-xerror",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(&source)
        .args([
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-threads",
            "1",
            "-c:a",
            "pcm_s16le",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let output = child.stdout.take().expect("piped audio output");
    let progress = AtomicU64::new(0);
    let (status, frames) = std::thread::scope(|scope| {
        let worker = scope.spawn(|| fingerprints(output, cap, &progress));
        let status = crate::media_process::wait_with_idle(
            &mut child,
            crate::media_process::DECODE_IDLE,
            || Ok(progress.load(Ordering::Relaxed)),
        );
        let frames = worker
            .join()
            .map_err(|_| io::Error::other("audio fingerprint worker stopped"))?;
        Ok::<_, io::Error>((status?, frames?))
    })?;
    if !status.success() {
        return Err(io::Error::other(
            "FFmpeg audio decode failed or first audio stream unavailable",
        ));
    }
    let after = path.metadata()?;
    if before.len() != after.len() || before.modified()? != after.modified()? {
        return Err(io::Error::other("source changed during audio decoding"));
    }
    Ok(frames)
}

fn audio_media(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mp4"
                    | "mkv"
                    | "mov"
                    | "avi"
                    | "webm"
                    | "m4v"
                    | "mpg"
                    | "mpeg"
                    | "ts"
                    | "mts"
                    | "m2ts"
                    | "mp3"
                    | "wav"
                    | "flac"
                    | "m4a"
                    | "aac"
                    | "ogg"
                    | "opus"
                    | "aiff"
                    | "alac"
                    | "wma"
                    | "wmv"
            )
        })
}

fn keys(frames: &[Peaks], i: usize) -> impl Iterator<Item = u32> + '_ {
    let anchor = frames[i];
    [2_usize, 4].into_iter().flat_map(move |lag| {
        frames
            .get(i + lag)
            .copied()
            .into_iter()
            .flat_map(move |target| {
                target.0.into_iter().take(2).filter_map(move |p| {
                    (anchor.informative() && target.informative() && p != 0).then_some(
                        (u32::from(anchor.0[0]) << 10) | (u32::from(p) << 2) | u32::from(lag == 4),
                    )
                })
            })
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Posting {
    key: u32,
    clip: u32,
    frame: u32,
}

// The acoustic key occupies a bounded integer space (anchor bucket <= 224).
// The index has at most four postings per retained frame, so u32 ranges fit.
struct PostingLookup {
    ranges: Vec<(u32, u32)>,
}

impl PostingLookup {
    fn new(index: &[Posting]) -> Self {
        let mut ranges = vec![(0, 0); index.last().map_or(0, |p| p.key as usize + 1)];
        let mut start = 0;
        while start < index.len() {
            let key = index[start].key;
            let mut end = start + 1;
            while end < index.len() && index[end].key == key {
                end += 1;
            }
            ranges[key as usize] = (start as u32, end as u32);
            start = end;
        }
        Self { ranges }
    }

    fn postings<'a>(&self, index: &'a [Posting], key: u32) -> &'a [Posting] {
        let (start, end) = self.ranges.get(key as usize).copied().unwrap_or_default();
        &index[start as usize..end as usize]
    }
}

#[derive(Default)]
struct Vote {
    count: u32,
    last: Option<usize>,
}

/// A shared audio interval, measured from the first decoded PCM sample.
/// Does not imply matching video, audio channel equality or provenance.
#[derive(Debug)]
pub struct AudioIntervalMatch {
    pub left: PathBuf,
    pub right: PathBuf,
    pub left_start_seconds: f64,
    pub right_start_seconds: f64,
    pub duration_seconds: f64,
    pub matching_frames: usize,
    pub compared_frames: usize,
    pub landmark_votes: u32,
}

/// Retrieval limits are observable; an empty report is not proof of uniqueness.
#[derive(Debug, Default)]
pub struct AudioSearchReport {
    pub matches: Vec<AudioIntervalMatch>,
    pub issues: Vec<ScanIssue>,
    pub decoded_files: usize,
    pub fingerprint_frames: usize,
    pub indexed_landmarks: usize,
    pub suppressed_lookups: usize,
    pub suppressed_offsets: usize,
    pub suppressed_hypotheses: usize,
    /// Wall-clock stage timings; search includes verification.
    pub discovery_ms: u128,
    pub decode_ms: u128,
    pub index_ms: u128,
    pub search_ms: u128,
    pub verification_ms: u128,
    /// Allocated vector payload bytes, not total process memory or RSS.
    pub fingerprint_capacity_bytes: usize,
    pub index_capacity_bytes: usize,
    pub lookup_capacity_bytes: usize,
    pub peak_query_offsets: usize,
    pub verified_hypotheses: usize,
    pub cache: AudioCacheStats,
    pub decode_workers: usize,
    pub verification_workers: usize,
    pub cache_setup_ms: u128,
    pub signal_aware: bool,
    pub consolidate: bool,
    pub min_duration_seconds: f64,
    pub filtered_short_matches: usize,
    pub redundant_matches: usize,
    pub recover_frequent_keys: bool,
    pub recovered_lookups: usize,
    /// None for ordinary scans; bounded proposal costs when requested.
    pub secondary_anchors: Option<SecondaryAnchorStats>,
}

/// Stage-local progress; counts files, not media duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioStage {
    Discover,
    Decode,
    Index,
    Search,
}

#[derive(Clone, Copy, Debug)]
pub struct AudioProgress {
    pub stage: AudioStage,
    pub completed: usize,
    pub total: usize,
    pub elapsed: Duration,
}

/// A zero worker count selects up to four available logical CPUs.
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioSearchOptions<'a> {
    pub cache_dir: Option<&'a Path>,
    pub workers: usize,
    pub validation: CacheValidation,
    /// Verification concurrency; zero or one keeps serial verification.
    pub verification_workers: usize,
    /// Experimental sparse-signal verification pass.
    pub signal_aware: bool,
    /// Remove redundant, nearly identical interval reports.
    pub consolidate: bool,
    /// Output duration filter only; zero disables it.
    pub min_duration_seconds: f64,
    /// Recover bounded, less-frequent per-file postings from common keys.
    pub recover_frequent_keys: bool,
}

fn emit(
    progress: &mut impl FnMut(AudioProgress),
    stage: AudioStage,
    completed: usize,
    total: usize,
    started: Instant,
) {
    progress(AudioProgress {
        stage,
        completed,
        total,
        elapsed: started.elapsed(),
    });
}

fn auto_workers(available: usize) -> usize {
    available.clamp(1, AUTO_WORKERS)
}

#[derive(Debug)]
struct Run {
    left: usize,
    right: usize,
    frames: usize,
    support: usize,
}

fn verify(left: &[Peaks], right: &[Peaks], offset: i32) -> Vec<Run> {
    let strict = verify_runs(left, right, offset, false, false);
    let mut bridged = verify_runs(left, right, offset, true, false);
    // Keep original evidence unless a valid extended run covers it completely.
    // The additional pass cannot erase a strict detection when extension fails.
    let retained = strict
        .into_iter()
        .filter(|run| {
            let i = bridged.partition_point(|b| b.left <= run.left);
            i == 0 || bridged[i - 1].left + bridged[i - 1].frames < run.left + run.frames
        })
        .collect::<Vec<_>>();
    bridged.extend(retained);
    bridged.sort_unstable_by_key(|r| (r.left, r.frames));
    bridged
}

fn verify_signal_aware(left: &[Peaks], right: &[Peaks], offset: i32) -> Vec<Run> {
    let mut runs = verify(left, right, offset);
    for candidate in verify_runs(left, right, offset, true, true) {
        if !runs.iter().any(|r| {
            r.left <= candidate.left && r.left + r.frames >= candidate.left + candidate.frames
        }) {
            runs.push(candidate);
        }
    }
    runs.sort_unstable_by_key(|r| (r.left, r.frames));
    runs
}

fn verify_runs(
    left: &[Peaks],
    right: &[Peaks],
    offset: i32,
    bridge: bool,
    signal_aware: bool,
) -> Vec<Run> {
    let mut a = (-i64::from(offset)).max(0) as usize;
    let mut b = (a as i64 + i64::from(offset)) as usize;
    let mut result = Vec::new();
    let mut start = None;
    let mut last = 0;
    let mut support = 0;
    let mut gap_has_disagreement = false;
    let mut patterns = [Peaks::default(); 5];
    let mut pattern_count = 0;
    let finish =
        |start: usize, last: usize, support: usize, pattern_count: usize, result: &mut Vec<Run>| {
            let frames = last - start + 1;
            let dense = support >= MIN_RUN && support * 4 >= frames * 3 && pattern_count >= 4;
            let sparse = if signal_aware
                && support >= 10
                && frames >= 12
                && pattern_count >= 5
                && support * 2 >= frames
            {
                let right_start = (start as i64 + i64::from(offset)) as usize;
                let jointly_informative = left[start..=last]
                    .iter()
                    .zip(&right[right_start..right_start + frames])
                    .filter(|(a, b)| a.informative() && b.informative())
                    .count();
                jointly_informative < frames && support * 10 >= jointly_informative * 9
            } else {
                false
            };
            if dense || sparse {
                result.push(Run {
                    left: start,
                    right: (start as i64 + i64::from(offset)) as usize,
                    frames,
                    support,
                });
            }
        };
    while a < left.len() && b < right.len() {
        if left[a].agrees(right[b]) {
            if let Some(s) = start
                && a - last > 3
                && !(bridge && a - last <= 9 && !gap_has_disagreement)
            {
                finish(s, last, support, pattern_count, &mut result);
                start = None;
                support = 0;
                pattern_count = 0;
            }
            start.get_or_insert(a);
            gap_has_disagreement = false;
            last = a;
            support += 1;
            // Constant tones are not enough evidence. The sparse pass
            // requires one additional distinct pattern.
            if pattern_count < if signal_aware { 5 } else { 4 } {
                let mut pattern = left[a];
                pattern.0.sort_unstable();
                if !patterns[..pattern_count].contains(&pattern) {
                    patterns[pattern_count] = pattern;
                    pattern_count += 1;
                }
            }
        } else if left[a].informative() && right[b].informative() {
            gap_has_disagreement = true;
        }
        a += 1;
        b += 1;
    }
    if let Some(s) = start {
        finish(s, last, support, pattern_count, &mut result);
    }
    result
}

fn retrieve(
    clips: &[(PathBuf, Vec<Peaks>)],
    report: &mut AudioSearchReport,
    progress: &mut impl FnMut(AudioProgress),
) {
    let index_started = Instant::now();
    emit(progress, AudioStage::Index, 0, clips.len(), index_started);
    let mut index = Vec::new();
    for (clip, (_, frames)) in clips.iter().enumerate() {
        for i in 0..frames.len() {
            index.extend(keys(frames, i).map(|key| Posting {
                key,
                clip: clip as u32,
                frame: i as u32,
            }));
        }
    }
    index.sort_unstable();
    let lookup = PostingLookup::new(&index);
    report.lookup_capacity_bytes = lookup.ranges.capacity() * std::mem::size_of::<(u32, u32)>();
    report.indexed_landmarks = index.len();
    report.index_capacity_bytes = index.capacity() * std::mem::size_of::<Posting>();
    report.index_ms = index_started.elapsed().as_millis();
    emit(
        progress,
        AudioStage::Index,
        clips.len(),
        clips.len(),
        index_started,
    );
    let search_started = Instant::now();
    emit(progress, AudioStage::Search, 0, clips.len(), search_started);
    let mut verification_time = Duration::ZERO;
    let verification_workers = report.verification_workers.max(1);
    let signal_aware = report.signal_aware;
    let seconds = |i: usize| i as f64 * HOP as f64 / RATE as f64;
    for (left, (left_path, frames)) in clips.iter().enumerate() {
        // Admission remains in deterministic posting traversal order. The
        // hash map's iteration order is irrelevant: hypotheses are sorted
        // by pair, vote count and offset before verification.
        let mut votes = HashMap::<(u32, i32), Vote>::new();
        for i in 0..frames.len() {
            for key in keys(frames, i) {
                let postings = lookup.postings(&index, key);
                let frequent = postings.len() > MAX_POSTINGS;
                if frequent && (!report.recover_frequent_keys || postings.len() > 512) {
                    report.suppressed_lookups += 1;
                    continue;
                }
                if frequent {
                    report.recovered_lookups += 1;
                }
                let mut skip_clip = None;
                for p in postings {
                    if frequent {
                        if skip_clip == Some(p.clip) {
                            continue;
                        }
                        let lo = postings.partition_point(|entry| entry.clip < p.clip);
                        let hi = postings.partition_point(|entry| entry.clip <= p.clip);
                        if hi - lo > MAX_POSTINGS {
                            skip_clip = Some(p.clip);
                            continue;
                        }
                    }
                    if p.clip as usize <= left {
                        continue;
                    }
                    let id = (p.clip, p.frame as i32 - i as i32);
                    let v = if votes.len() >= MAX_OFFSETS {
                        let Some(v) = votes.get_mut(&id) else {
                            report.suppressed_offsets += 1;
                            continue;
                        };
                        v
                    } else {
                        votes.entry(id).or_default()
                    };
                    if v.last != Some(i) {
                        v.count += 1;
                        v.last = Some(i);
                    }
                }
            }
        }
        report.peak_query_offsets = report.peak_query_offsets.max(votes.len());
        let mut candidates = BTreeMap::<u32, Vec<(i32, u32)>>::new();
        for ((right, offset), v) in votes {
            if v.count >= MIN_VOTES {
                candidates.entry(right).or_default().push((offset, v.count));
            }
        }
        let mut hypotheses = Vec::new();
        for (right, mut offsets) in candidates {
            offsets.sort_unstable_by_key(|&(offset, count)| {
                (std::cmp::Reverse(count), offset.unsigned_abs(), offset)
            });
            report.suppressed_hypotheses += offsets.len().saturating_sub(MAX_HYPOTHESES);
            hypotheses.extend(
                offsets
                    .into_iter()
                    .take(MAX_HYPOTHESES)
                    .map(|(offset, votes)| (right, offset, votes)),
            );
        }
        if let Some(stats) = &mut report.secondary_anchors {
            hypotheses.extend(secondary::proposals(
                left,
                clips,
                &lookup,
                &index,
                &hypotheses,
                stats,
            ));
        }
        report.verified_hypotheses += hypotheses.len();
        let started = Instant::now();
        let verify_one = |&(right, offset, votes): &(u32, i32, u32)| {
            let (right_path, right_frames) = &clips[right as usize];
            let runs = if signal_aware {
                verify_signal_aware(frames, right_frames, offset)
            } else {
                verify(frames, right_frames, offset)
            };
            runs.into_iter()
                .map(|run| AudioIntervalMatch {
                    left: left_path.clone(),
                    right: right_path.clone(),
                    left_start_seconds: seconds(run.left),
                    right_start_seconds: seconds(run.right),
                    duration_seconds: seconds(run.frames - 1) + WINDOW as f64 / RATE as f64,
                    matching_frames: run.support,
                    compared_frames: run.frames,
                    landmark_votes: votes,
                })
                .collect::<Vec<_>>()
        };
        // Bounded query-local parallelism. Contiguous chunks and ordered
        // joins preserve the exact hypothesis and interval ordering.
        if verification_workers > 1 && hypotheses.len() >= 16 {
            let chunk_size = hypotheses.len().div_ceil(verification_workers);
            std::thread::scope(|scope| {
                let handles: Vec<_> = hypotheses
                    .chunks(chunk_size)
                    .map(|chunk| {
                        let verify_one = &verify_one;
                        scope.spawn(move || chunk.iter().flat_map(verify_one).collect::<Vec<_>>())
                    })
                    .collect();
                for handle in handles {
                    report
                        .matches
                        .extend(handle.join().expect("verification worker"));
                }
            });
        } else {
            report
                .matches
                .extend(hypotheses.iter().flat_map(verify_one));
        }
        verification_time += started.elapsed();
        emit(
            progress,
            AudioStage::Search,
            left + 1,
            clips.len(),
            search_started,
        );
    }
    report.search_ms = search_started.elapsed().as_millis();
    report.verification_ms = verification_time.as_millis();
}

/// Find approximate shared acoustic intervals in first audio tracks.
/// Decodes sequentially to 8 kHz mono PCM; retains compact spectral peaks only.
/// No audio samples, source files, caches or visual evidence are modified.
/// A bounded global budget of four million windows (~71 decoded audio hours)
/// limits fingerprint storage. Highly frequent keys and excess offsets are
/// skipped and counted. Times are not video PTS; verify audiovisual alignment
/// separately. Constant-speed audio only; silence, short/tonal clips, pitch
/// shifts, mixes and repetitive sound can be missed or ambiguous.
pub fn scan_audio_intervals(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
) -> AudioSearchReport {
    scan_audio_intervals_with_workers(roots, None, 1)
}

/// Use a separate, strictly content-addressed acoustic fingerprint cache.
pub fn scan_audio_intervals_cached(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    cache_dir: &Path,
) -> AudioSearchReport {
    scan_audio_intervals_with_workers(roots, Some(cache_dir), 1)
}

/// Decode or load fingerprints concurrently, preserving discovery order and the
/// retained-frame budget. Worker count is clamped to 1..=8.
pub fn scan_audio_intervals_with_workers(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    cache_dir: Option<&Path>,
    workers: usize,
) -> AudioSearchReport {
    scan_audio_intervals_with_validation(roots, cache_dir, workers, CacheValidation::Strict)
}

/// Select strict hashing or opt-in metadata-only reuse of valid fingerprints.
/// A fast cache hit may miss source edits that preserve observed metadata.
pub fn scan_audio_intervals_with_validation(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    cache_dir: Option<&Path>,
    workers: usize,
    validation: CacheValidation,
) -> AudioSearchReport {
    scan_audio_intervals_with_progress(
        roots,
        AudioSearchOptions {
            cache_dir,
            workers: workers.clamp(1, MAX_WORKERS),
            validation,
            ..Default::default()
        },
        |_| {},
    )
}

/// Progress callbacks run on the calling thread, never decoder workers.
/// Decode heartbeats report finalized files; search progress counts queries.
pub fn scan_audio_intervals_with_progress(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: AudioSearchOptions<'_>,
    progress: impl FnMut(AudioProgress),
) -> AudioSearchReport {
    scan_audio_intervals_with_secondary_anchors(roots, options, false, progress)
}

/// Optionally query the ordinary landmark index using the second strongest
/// peak as an additional anchor. This changes neither decoding nor the
/// underlying interval verification. Limits are reported separately.
pub fn scan_audio_intervals_with_secondary_anchors(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    options: AudioSearchOptions<'_>,
    secondary_anchors: bool,
    mut progress: impl FnMut(AudioProgress),
) -> AudioSearchReport {
    let AudioSearchOptions {
        cache_dir,
        workers,
        validation,
        verification_workers,
        signal_aware,
        consolidate,
        min_duration_seconds,
        recover_frequent_keys,
    } = options;
    let workers = if workers == 0 {
        auto_workers(std::thread::available_parallelism().map_or(1, usize::from))
    } else {
        workers.clamp(1, MAX_WORKERS)
    };
    let discovery_started = Instant::now();
    emit(&mut progress, AudioStage::Discover, 0, 0, discovery_started);
    let mut discovery = ScanReport::default();
    let paths: Vec<PathBuf> = discover(roots, audio_media, &mut discovery)
        .into_iter()
        .collect();
    let mut report = AudioSearchReport {
        issues: discovery.issues,
        secondary_anchors: secondary_anchors.then(SecondaryAnchorStats::default),
        discovery_ms: discovery_started.elapsed().as_millis(),
        decode_workers: workers.min(paths.len()),
        verification_workers: verification_workers.clamp(1, MAX_WORKERS),
        signal_aware,
        consolidate,
        min_duration_seconds: if min_duration_seconds.is_finite() {
            min_duration_seconds.max(0.0)
        } else {
            0.0
        },
        recover_frequent_keys,
        cache: AudioCacheStats {
            validation,
            ..Default::default()
        },
        ..Default::default()
    };
    emit(
        &mut progress,
        AudioStage::Discover,
        paths.len(),
        paths.len(),
        discovery_started,
    );
    let decode_started = Instant::now();
    emit(
        &mut progress,
        AudioStage::Decode,
        0,
        paths.len(),
        decode_started,
    );
    let setup_started = Instant::now();
    let store = cache_dir.and_then(|dir| match cache::Store::open(dir, validation) {
        Ok(store) => Some(store),
        Err(_) => {
            report.cache.warnings += 1;
            None
        }
    });
    report.cache_setup_ms = setup_started.elapsed().as_millis();
    let mut clips = Vec::new();
    let mut completed = 0;
    for batch in paths.chunks(workers) {
        // Split the remaining budget across speculative workers. A file that
        // needs more can retry in discovery order with the full remaining cap.
        let cap = (MAX_FRAMES - report.fingerprint_frames) / batch.len();
        let outcomes = std::thread::scope(|scope| {
            let (sender, receiver) = std::sync::mpsc::channel();
            let handles: Vec<_> = batch
                .iter()
                .enumerate()
                .map(|(i, path)| {
                    let store = store.as_ref();
                    let sender = sender.clone();
                    scope.spawn(move || {
                        let outcome = load_audio(path, cap, store);
                        let _ = sender.send((i, outcome));
                    })
                })
                .collect();
            drop(sender);
            let mut outcomes: Vec<_> = (0..batch.len()).map(|_| None).collect();
            loop {
                match receiver.recv_timeout(Duration::from_secs(2)) {
                    Ok((i, outcome)) => outcomes[i] = Some(outcome),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        emit(
                            &mut progress,
                            AudioStage::Decode,
                            completed,
                            paths.len(),
                            decode_started,
                        );
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            for handle in handles {
                let _ = handle.join();
            }
            outcomes
                .into_iter()
                .map(|outcome| {
                    outcome.unwrap_or_else(|| {
                        (
                            Err(io::Error::other("acoustic decode worker stopped")),
                            AudioCacheStats::default(),
                        )
                    })
                })
                .collect::<Vec<_>>()
        });
        for (path, (mut result, stats)) in batch.iter().zip(outcomes) {
            report.cache.merge(stats);
            let remaining = MAX_FRAMES - report.fingerprint_frames;
            if remaining > cap
                && result
                    .as_ref()
                    .is_err_and(|error| error.to_string() == BUDGET_ERROR)
            {
                let (retry, stats) = load_audio(path, remaining, store.as_ref());
                result = retry;
                report.cache.merge(stats);
            }
            match result {
                Ok(frames) if frames.len() <= remaining => {
                    report.fingerprint_frames += frames.len();
                    report.fingerprint_capacity_bytes +=
                        frames.capacity() * std::mem::size_of::<Peaks>();
                    report.decoded_files += 1;
                    clips.push((path.clone(), frames));
                }
                Ok(_) => report.issues.push(ScanIssue {
                    path: path.clone(),
                    error: io::Error::other(BUDGET_ERROR),
                }),
                Err(error) => report.issues.push(ScanIssue {
                    path: path.clone(),
                    error,
                }),
            }
            completed += 1;
            emit(
                &mut progress,
                AudioStage::Decode,
                completed,
                paths.len(),
                decode_started,
            );
        }
    }
    report.decode_ms = decode_started.elapsed().as_millis();
    retrieve(&clips, &mut report, &mut progress);
    apply_reporting_filters(&mut report);
    report
}

// Remove only a near-duplicate that is almost entirely covered in both
// timelines by a stronger candidate. Do not invent a combined interval.
fn apply_reporting_filters(report: &mut AudioSearchReport) {
    let before = report.matches.len();
    report
        .matches
        .retain(|m| m.duration_seconds >= report.min_duration_seconds);
    report.filtered_short_matches = before - report.matches.len();
    if !report.consolidate {
        return;
    }
    let mut pairs = BTreeMap::<(&Path, &Path), Vec<usize>>::new();
    for (i, m) in report.matches.iter().enumerate() {
        pairs.entry((&m.left, &m.right)).or_default().push(i);
    }
    let mut keep = vec![true; report.matches.len()];
    let overlap = |a: f64, n: f64, b: f64, k: f64| (a + n).min(b + k) - a.max(b);
    for indices in pairs.values_mut() {
        indices.sort_unstable_by(|&a, &b| {
            let x = &report.matches[a];
            let y = &report.matches[b];
            y.matching_frames
                .cmp(&x.matching_frames)
                .then_with(|| y.duration_seconds.total_cmp(&x.duration_seconds))
                .then_with(|| y.landmark_votes.cmp(&x.landmark_votes))
                .then_with(|| a.cmp(&b))
        });
        // Bound comparisons by grouping into one-hop offset bins.
        let mut accepted = BTreeMap::<i64, Vec<usize>>::new();
        for &i in indices.iter() {
            let m = &report.matches[i];
            let offset = m.right_start_seconds - m.left_start_seconds;
            let bin = (offset * RATE as f64 / HOP as f64).round() as i64;
            let redundant = accepted
                .range(bin - 1..=bin + 1)
                .flat_map(|(_, group)| group.iter())
                .any(|&j| {
                    let k = &report.matches[j];
                    let other = k.right_start_seconds - k.left_start_seconds;
                    (offset - other).abs() <= HOP as f64 / RATE as f64 + 1e-8
                        && overlap(
                            m.left_start_seconds,
                            m.duration_seconds,
                            k.left_start_seconds,
                            k.duration_seconds,
                        ) >= 0.90 * m.duration_seconds
                        && overlap(
                            m.right_start_seconds,
                            m.duration_seconds,
                            k.right_start_seconds,
                            k.duration_seconds,
                        ) >= 0.90 * m.duration_seconds
                });
            if redundant {
                keep[i] = false;
            } else {
                accepted.entry(bin).or_default().push(i);
            }
        }
    }
    drop(pairs);
    let mut i = 0;
    report.matches.retain(|_| {
        let retained = keep[i];
        i += 1;
        retained
    });
    report.redundant_matches = keep.iter().filter(|&&value| !value).count();
}

fn load_audio(
    path: &Path,
    cap: usize,
    store: Option<&cache::Store>,
) -> (io::Result<Vec<Peaks>>, AudioCacheStats) {
    let started = Instant::now();
    let mut stats = AudioCacheStats::default();
    let result = if let Some(store) = store {
        store.get(path, cap, &mut stats)
    } else {
        stats.decode_attempts += 1;
        decode(path, cap)
    };
    stats.worker_us = started.elapsed().as_micros();
    (result, stats)
}

/// Diagnostic at a supplied constant offset, independent of the global index.
/// This is an oracle probe, not a discovery result.
#[derive(Debug)]
pub struct AudioOffsetProbe {
    pub offset_frames: i32,
    pub offset_seconds: f64,
    pub overlapping_frames: usize,
    pub left_informative: usize,
    pub right_informative: usize,
    pub jointly_informative: usize,
    pub agreeing_frames: usize,
    pub landmark_votes: usize,
    pub pair_rank: Option<usize>,
    pub verified_runs: Vec<AudioIntervalMatch>,
}

fn probe_offsets(left: &[Peaks], right: &[Peaks], expected: i32) -> Vec<AudioOffsetProbe> {
    let mut index = BTreeMap::<u32, Vec<usize>>::new();
    for j in 0..right.len() {
        for key in keys(right, j) {
            index.entry(key).or_default().push(j);
        }
    }
    let mut votes = BTreeMap::<i32, Vote>::new();
    for i in 0..left.len() {
        for key in keys(left, i) {
            if let Some(postings) = index.get(&key) {
                for &j in postings {
                    let offset = j as i32 - i as i32;
                    let v = votes.entry(offset).or_default();
                    if v.last != Some(i) {
                        v.count += 1;
                        v.last = Some(i);
                    }
                }
            }
        }
    }
    let mut ranked: Vec<_> = votes
        .iter()
        .filter(|(_, v)| v.count >= MIN_VOTES)
        .map(|(&offset, v)| (offset, v.count))
        .collect();
    ranked.sort_unstable_by_key(|&(offset, count)| {
        (std::cmp::Reverse(count), offset.unsigned_abs(), offset)
    });
    let seconds = |i: usize| i as f64 * HOP as f64 / RATE as f64;
    (expected - 1..=expected + 1)
        .map(|offset| {
            let start = (-i64::from(offset)).max(0) as usize;
            let right_start = (start as i64 + i64::from(offset)) as usize;
            let n = left
                .len()
                .saturating_sub(start)
                .min(right.len().saturating_sub(right_start));
            let mut probe = AudioOffsetProbe {
                offset_frames: offset,
                offset_seconds: f64::from(offset) * HOP as f64 / RATE as f64,
                overlapping_frames: n,
                left_informative: 0,
                right_informative: 0,
                jointly_informative: 0,
                agreeing_frames: 0,
                landmark_votes: votes.get(&offset).map_or(0, |v| v.count as usize),
                pair_rank: ranked.iter().position(|&(o, _)| o == offset).map(|i| i + 1),
                verified_runs: Vec::new(),
            };
            for i in 0..n {
                let a = left[start + i];
                let b = right[right_start + i];
                probe.left_informative += usize::from(a.informative());
                probe.right_informative += usize::from(b.informative());
                probe.jointly_informative += usize::from(a.informative() && b.informative());
                probe.agreeing_frames += usize::from(a.agrees(b));
            }
            for run in verify(left, right, offset) {
                probe.verified_runs.push(AudioIntervalMatch {
                    left: PathBuf::new(),
                    right: PathBuf::new(),
                    left_start_seconds: seconds(run.left),
                    right_start_seconds: seconds(run.right),
                    duration_seconds: seconds(run.frames - 1) + WINDOW as f64 / RATE as f64,
                    matching_frames: run.support,
                    compared_frames: run.frames,
                    landmark_votes: probe.landmark_votes as u32,
                });
            }
            probe
        })
        .collect()
}

/// Inspect three adjacent hop offsets around a known audio time map.
/// The offset is right time minus left time, in decoded PCM seconds.
/// Pair-local ranks ignore the global posting and offset limits. This deliberately
/// bypasses discovery when verifying, to distinguish retrieval from verification.
/// Restricted to short diagnostic inputs (at most 1024 windows per file).
pub fn probe_audio_alignment(
    left: &Path,
    right: &Path,
    offset_seconds: f64,
) -> io::Result<Vec<AudioOffsetProbe>> {
    if !offset_seconds.is_finite() || offset_seconds.abs() > 65.0 {
        return Err(io::Error::other(
            "diagnostic offset must be within 65 seconds",
        ));
    }
    let a = decode(&left.canonicalize()?, 1024)?;
    let b = decode(&right.canonicalize()?, 1024)?;
    let expected = (offset_seconds * RATE as f64 / HOP as f64).round() as i32;
    Ok(probe_offsets(&a, &b, expected))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varied(n: usize) -> Vec<Peaks> {
        (0..n)
            .map(|i| Peaks([20 + (i * 13 % 173) as u16, 25 + (i * 19 % 171) as u16, 220]))
            .collect()
    }

    #[test]
    fn sparse_verification_recovers_informative_gaps_without_matching_tones() {
        let a = varied(24);
        let mut b = a.clone();
        b[4..8].fill(Peaks::default());
        b[12..17].fill(Peaks::default());
        assert!(verify(&a, &b, 0).is_empty());
        let runs = verify_signal_aware(&a, &b, 0);
        assert!(runs.iter().any(|r| r.frames == 24 && r.support == 15));
        let tone = vec![Peaks([20, 40, 60]); 24];
        assert!(verify_signal_aware(&tone, &tone, 0).is_empty());
        b[4..8].fill(Peaks([1, 2, 3]));
        b[12..17].fill(Peaks([1, 2, 3]));
        assert!(verify_signal_aware(&a, &b, 0).is_empty());
    }

    #[test]
    fn reporting_filters_preserve_distinct_offsets_and_separate_intervals() {
        let candidate = |a: f64, b: f64, n: f64, support: usize| AudioIntervalMatch {
            left: "a".into(),
            right: "b".into(),
            left_start_seconds: a,
            right_start_seconds: b,
            duration_seconds: n,
            matching_frames: support,
            compared_frames: support,
            landmark_votes: 10,
        };
        let mut report = AudioSearchReport {
            matches: vec![
                candidate(0.0, 4.0, 3.0, 40),
                candidate(0.064, 4.128, 2.8, 35),
                candidate(0.0, 8.0, 3.0, 40),
                candidate(10.0, 14.0, 3.0, 40),
                candidate(20.0, 24.0, 1.0, 15),
            ],
            consolidate: true,
            min_duration_seconds: 1.5,
            ..Default::default()
        };
        apply_reporting_filters(&mut report);
        assert_eq!(report.matches.len(), 3);
        assert_eq!(report.filtered_short_matches, 1);
        assert_eq!(report.redundant_matches, 1);
        assert_eq!(report.matches[1].right_start_seconds, 8.0);
    }

    #[test]
    fn parallel_verification_preserves_order_and_counters() {
        let source = varied(120);
        let clips: Vec<_> = (0..20)
            .map(|i| (PathBuf::from(format!("clip-{i}")), source.clone()))
            .collect();
        let mut serial = AudioSearchReport::default();
        let mut parallel = AudioSearchReport {
            verification_workers: 4,
            ..Default::default()
        };
        retrieve(&clips, &mut serial, &mut |_| {});
        retrieve(&clips, &mut parallel, &mut |_| {});
        assert!(serial.verified_hypotheses >= 16);
        assert_eq!(
            format!("{:?}", serial.matches),
            format!("{:?}", parallel.matches)
        );
        assert_eq!(serial.verified_hypotheses, parallel.verified_hypotheses);
        assert_eq!(serial.suppressed_hypotheses, parallel.suppressed_hypotheses);
    }

    #[test]
    fn posting_lookup_matches_binary_search() {
        let frames = varied(120);
        let mut index: Vec<_> = (0..frames.len())
            .flat_map(|i| {
                keys(&frames, i).map(move |key| Posting {
                    key,
                    clip: 0,
                    frame: i as u32,
                })
            })
            .collect();
        index.sort_unstable();
        let lookup = PostingLookup::new(&index);
        for key in 0..=(225 << 10) {
            let start = index.partition_point(|p| p.key < key);
            let end = index.partition_point(|p| p.key <= key);
            assert_eq!(lookup.postings(&index, key), &index[start..end]);
        }
        assert!(PostingLookup::new(&[]).postings(&[], 3).is_empty());
    }

    #[test]
    fn auto_worker_selection_is_bounded() {
        for (available, expected) in [(0, 1), (1, 1), (2, 2), (4, 4), (32, 4)] {
            assert_eq!(auto_workers(available), expected);
        }
    }

    #[test]
    fn empty_scan_reports_all_stages() {
        let dir = tempfile::tempdir().unwrap();
        let mut events = Vec::new();
        let report = scan_audio_intervals_with_progress(
            [dir.path()],
            AudioSearchOptions::default(),
            |event| events.push(event),
        );
        assert!(report.issues.is_empty());
        assert_eq!(report.decode_workers, 0);
        assert_eq!(
            events.iter().map(|e| e.stage).collect::<Vec<_>>(),
            [
                AudioStage::Discover,
                AudioStage::Discover,
                AudioStage::Decode,
                AudioStage::Index,
                AudioStage::Index,
                AudioStage::Search,
            ]
        );
        assert!(events.iter().all(|e| e.completed == 0 && e.total == 0));
    }

    #[test]
    fn retrieves_excerpt_and_rejects_unrelated_or_silence() {
        let a = varied(120);
        let b = a[33..81].to_vec();
        let clips = vec![
            ("source".into(), a),
            ("excerpt".into(), b),
            ("unrelated".into(), vec![Peaks([4, 8, 12]); 100]),
            ("silence".into(), vec![Peaks::default(); 100]),
        ];
        let mut report = AudioSearchReport::default();
        retrieve(&clips, &mut report, &mut |_| {});
        assert!(report.matches.iter().any(|m| m.left == Path::new("source")
            && m.right == Path::new("excerpt")
            && (m.left_start_seconds - 33.0 * 0.064).abs() < 1e-8
            && m.matching_frames == 48));
        assert!(
            report
                .matches
                .iter()
                .all(|m| m.right == Path::new("excerpt"))
        );
    }

    #[test]
    fn frequent_landmark_suppression_is_observable() {
        let tone = vec![Peaks([20, 40, 60]); 200];
        let clips = vec![("a".into(), tone.clone()), ("b".into(), tone)];
        let mut report = AudioSearchReport::default();
        retrieve(&clips, &mut report, &mut |_| {});
        assert!(report.indexed_landmarks > MAX_POSTINGS);
        assert!(report.suppressed_lookups > 0);
        assert!(
            report.index_capacity_bytes
                >= report.indexed_landmarks * std::mem::size_of::<Posting>()
        );
        assert_eq!(report.peak_query_offsets, 0);
        assert_eq!(report.verified_hypotheses, 0);
        assert!(report.matches.is_empty());
    }

    #[test]
    fn short_exact_intervals_respect_minimum_support() {
        let source = varied(120);
        for n in [MIN_RUN - 1, MIN_RUN, 24, 48] {
            let excerpt = source[33..33 + n].to_vec();
            let runs = verify(&source, &excerpt, -33);
            if n < MIN_RUN {
                assert!(runs.is_empty());
            } else {
                assert_eq!(runs.len(), 1);
                assert_eq!((runs[0].left, runs[0].right, runs[0].support), (33, 0, n));
            }
        }
    }

    #[test]
    fn oracle_distinguishes_landmarks_from_verification() {
        let source = varied(120);
        let excerpt = source[33..81].to_vec();
        let probes = probe_offsets(&excerpt, &source, 33);
        let exact = &probes[1];
        assert_eq!(exact.overlapping_frames, 48);
        assert_eq!(exact.agreeing_frames, 48);
        assert!(exact.landmark_votes >= MIN_VOTES as usize);
        assert_eq!(exact.pair_rank, Some(1));
        assert_eq!(exact.verified_runs[0].matching_frames, 48);
        let quiet = probe_offsets(&[Peaks::default(); 48], &source, 33);
        assert_eq!(quiet[1].jointly_informative, 0);
        assert_eq!(quiet[1].pair_rank, None);
        assert!(quiet[1].verified_runs.is_empty());
    }

    #[test]
    fn verifies_negative_offset_and_splits_large_gaps() {
        let mut a = varied(80);
        let mut b = vec![Peaks::default(); 8];
        b.extend_from_slice(&a);
        a[25..40].fill(Peaks::default());
        let runs = verify(&b, &a, -8);
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].left, runs[0].right, runs[0].support), (8, 0, 25));
        assert_eq!((runs[1].left, runs[1].right, runs[1].support), (48, 40, 40));
    }

    #[test]
    fn bridges_short_unobservable_gap_without_relaxing_density() {
        let mut a = varied(44);
        let b = a.clone();
        a[19..25].fill(Peaks::default());
        let runs = verify(&a, &b, 0);
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].left, runs[0].frames, runs[0].support), (0, 44, 38));
        // A jointly informative disagreement prohibits the longer bridge.
        a[22] = Peaks([1, 2, 3]);
        let runs = verify(&a, &b, 0);
        assert_eq!(runs.len(), 2);
        // Even a short bridge cannot turn sparse matching into dense evidence.
        let mut a = varied(32);
        let b = a.clone();
        a[8..16].fill(Peaks::default());
        a[16..24].fill(Peaks([1, 2, 3]));
        assert!(verify(&a, &b, 0).is_empty());
    }

    #[test]
    fn preserves_strict_runs_when_extended_density_is_too_low() {
        let mut a = varied(40);
        let b = a.clone();
        a[16..24].fill(Peaks::default());
        a[26..28].fill(Peaks::default());
        a[30..32].fill(Peaks::default());
        a[34..36].fill(Peaks::default());
        let runs = verify(&a, &b, 0);
        assert!(
            runs.iter()
                .any(|r| r.left == 0 && r.frames == 16 && r.support == 16)
        );
    }

    #[test]
    fn rejects_constant_tones_and_counts_budget() {
        let tone = vec![Peaks([20, 40, 60]); 100];
        assert!(verify(&tone, &tone, 0).is_empty());
        assert!(fingerprints(&[0_u8; WINDOW * 2][..], 0, &AtomicU64::new(0)).is_err());
        assert_eq!(
            fingerprints(&[0_u8; WINDOW * 2][..], 1, &AtomicU64::new(0)).unwrap(),
            vec![Peaks::default()]
        );
    }

    #[test]
    fn spectrum_finds_two_tones_and_ignores_gain() {
        let make = |gain: f32| {
            let mut bytes = [0_u8; WINDOW * 2];
            for i in 0..WINDOW {
                let angle = std::f32::consts::TAU * i as f32 / WINDOW as f32;
                let v = ((32.0 * angle).sin() * 8000.0 + (90.0 * angle).sin() * 5000.0) * gain;
                bytes[2 * i..2 * i + 2].copy_from_slice(&(v as i16).to_le_bytes());
            }
            Spectrum::new().peaks(&bytes)
        };
        let a = make(1.0);
        assert_eq!(a.0[..2], [16, 45]);
        assert!(a.agrees(make(0.5)));
        // Gain reduction below the former 32-PCM RMS floor must not erase
        // the spectral pattern. Very weak and silent windows remain empty.
        let quiet = make(0.002);
        assert!(quiet.informative());
        assert!(a.agrees(quiet));
        assert_eq!(make(0.0001), Peaks::default());
        assert_eq!(make(0.0), Peaks::default());
    }
}
