//! Content-addressed, versioned thumbnail store. No source media is modified.
use super::*;
use std::fs::{self, File};
use std::io::{BufWriter, Write};

const MAGIC: &[u8; 8] = b"UNCPFP01";
// Change this when decoding, spatial normalization or the stored layout changes.
const FINGERPRINT_VERSION: &[u8] = b"uncopy-rgb64-area16-border-v1";
const RECORD_BYTES: u64 = 8 + BYTES as u64;
mod inventory;
#[cfg(test)]
mod stream_reuse;

/// Source validation policy for persistent cached scans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheValidation {
    /// Hash all source bytes. Reuse a duration only after verifying the full identity.
    #[default]
    Strict,
    /// Trust a matching path and filesystem metadata to reuse source identity.
    /// This can miss changes that preserve the observed metadata.
    Fast,
}

#[derive(Debug, Default)]
pub struct FingerprintCacheStats {
    pub validation: CacheValidation,
    /// Inventory durations reused under the selected validation policy.
    pub inventory_hits: usize,
    /// Source hash attempts, including the guard after a fresh decode.
    pub source_hashes: usize,
    /// Bytes read by completed source hashing operations.
    pub source_bytes_hashed: u64,
    pub duration_probes: usize,
    pub inventory_writes: usize,
    pub hits: usize,
    pub misses: usize,
    pub decode_attempts: usize,
    pub writes: usize,
    pub bypassed: usize,
    pub segment_hits: usize,
    pub segment_decodes: usize,
    pub segment_writes: usize,
    /// Actual logical bytes of newly committed checkpoint records.
    pub segment_bytes: u64,
    /// Logical bytes of validated checkpoint records reread for border normalization.
    pub segment_replay_bytes: u64,
    /// Size those same records would occupy in the uncompressed v2 format.
    pub segment_unpacked_bytes: u64,
    /// Full-source validation batches that passed before checkpoint publication.
    pub segment_verification_batches: usize,
    /// Explicit sequential admission decisions, including warm cache hits.
    pub checkpoint_sequential: BTreeMap<PathBuf, &'static str>,
    pub bypass_reason: Option<String>,
    /// Nonfatal cache read/write failures; matching can still succeed.
    pub warnings: Vec<ScanIssue>,
}

impl FingerprintCacheStats {
    pub(super) fn merge(&mut self, other: Self) {
        self.inventory_hits += other.inventory_hits;
        self.source_hashes += other.source_hashes;
        self.source_bytes_hashed = self
            .source_bytes_hashed
            .saturating_add(other.source_bytes_hashed);
        self.duration_probes += other.duration_probes;
        self.inventory_writes += other.inventory_writes;
        self.hits += other.hits;
        self.misses += other.misses;
        self.decode_attempts += other.decode_attempts;
        self.writes += other.writes;
        self.bypassed += other.bypassed;
        self.segment_hits += other.segment_hits;
        self.segment_decodes += other.segment_decodes;
        self.segment_writes += other.segment_writes;
        self.segment_bytes = self.segment_bytes.saturating_add(other.segment_bytes);
        self.segment_replay_bytes = self
            .segment_replay_bytes
            .saturating_add(other.segment_replay_bytes);
        self.segment_unpacked_bytes = self
            .segment_unpacked_bytes
            .saturating_add(other.segment_unpacked_bytes);
        self.segment_verification_batches += other.segment_verification_batches;
        self.checkpoint_sequential
            .extend(other.checkpoint_sequential);
        self.warnings.extend(other.warnings);
    }
}

pub(super) struct Store {
    dir: PathBuf,
    decoder: blake3::Hash,
    sequential_decoder: blake3::Hash,
    inventory_decoder: blake3::Hash,
}

impl Store {
    #[cfg(test)]
    pub(super) fn open(dir: &Path, decoder: DecodeOptions) -> io::Result<Self> {
        Ok(Self::open_profiles(dir, [decoder])?.remove(0))
    }

    /// Share tool-version probes and the primary inventory, but not payload keys.
    pub(super) fn open_profiles(
        dir: &Path,
        decoders: impl IntoIterator<Item = DecodeOptions>,
    ) -> io::Result<Vec<Self>> {
        fs::create_dir_all(dir)?;
        let mut versions = Vec::new();
        for program in ["ffmpeg", "ffprobe"] {
            let output =
                crate::media_process::capture(Command::new(program).arg("-version"), 256 * 1024)?;
            if !output.status.success() {
                return Err(io::Error::other(format!("{program} -version failed")));
            }
            versions.push((program, output.stdout));
        }
        let signature = |decoder: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            hash.update(FINGERPRINT_VERSION);
            decoder.signature(&mut hash);
            for (program, version) in &versions {
                hash.update(program.as_bytes());
                hash.update(version);
            }
            hash.finalize()
        };
        let mut stores: Vec<_> = decoders
            .into_iter()
            .map(|options| {
                let decoder = signature(options);
                Self {
                    dir: dir.to_path_buf(),
                    decoder,
                    sequential_decoder: signature(options.without_checkpoints()),
                    inventory_decoder: decoder,
                }
            })
            .collect();
        if let Some(primary) = stores.first().map(|store| store.decoder) {
            for store in &mut stores {
                store.inventory_decoder = primary;
            }
        }
        Ok(stores)
    }

    /// Resolve the source before choosing the common sampling cadence.
    pub(super) fn inspect(
        &self,
        path: &Path,
        stats: &mut FingerprintCacheStats,
    ) -> io::Result<(ContentIdentity, f64, bool)> {
        let inventory = inventory::load(self, path).unwrap_or_else(|error| {
            stats.warnings.push(ScanIssue {
                path: path.to_owned(),
                error,
            });
            None
        });
        if stats.validation == CacheValidation::Fast
            && let Some((identity, duration)) = inventory
        {
            stats.inventory_hits += 1;
            return Ok((identity, duration, true));
        }
        // Strict scans can avoid both a subprocess and a synchronous inventory
        // rewrite, but must never promote a metadata-only hit to source evidence.
        let identity = measured_identity(path, stats)?;
        if let Some((stored, duration)) = inventory
            && identity == stored
        {
            stats.inventory_hits += 1;
            return Ok((identity, duration, true));
        }
        Ok((identity, checked_duration(path, identity, stats)?, false))
    }

    /// Cache only a definitive metadata decision for strictly hashed content.
    /// The schema tag must change when the planar admission rules change.
    /// Actual hardware decoding still performs its own surface validation.
    pub(super) fn planar_admission(
        &self,
        path: &Path,
        identity: ContentIdentity,
        stats: &mut FingerprintCacheStats,
        probed: &mut bool,
    ) -> io::Result<bool> {
        debug_assert_eq!(stats.validation, CacheValidation::Strict);
        identity.check(path)?;
        let mut hash = blake3::Hasher::new();
        hash.update(b"uncopy-planar-admission-v1");
        hash.update(self.inventory_decoder.as_bytes());
        hash.update(identity.hash.as_bytes());
        let key = hash.finalize();
        let dir = self.dir.join("planar-admission-v1");
        let entry = dir.join(format!("{}.ucad", key.to_hex()));
        let read = || -> io::Result<bool> {
            let mut file = File::open(&entry)?;
            let mut bytes = [0; 65];
            file.read_exact(&mut bytes)?;
            if file.read(&mut [0])? != 0
                || &bytes[..32] != key.as_bytes()
                || &bytes[33..] != blake3::hash(&bytes[..33]).as_bytes()
            {
                return Err(invalid());
            }
            match bytes[32] {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(invalid()),
            }
        };
        match read() {
            Ok(eligible) => {
                identity.check(path)?;
                return Ok(eligible);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => stats.warnings.push(ScanIssue {
                path: entry.clone(),
                error,
            }),
        }

        *probed = true;
        let eligible = match decoder::cuda_planar_surface(path) {
            Ok(_) => true,
            Err(error) if error.kind() == io::ErrorKind::Unsupported => false,
            Err(error) => return Err(error),
        };
        identity.check(path)?;
        let write = || -> io::Result<()> {
            fs::create_dir_all(&dir)?;
            let mut bytes = [0; 65];
            bytes[..32].copy_from_slice(key.as_bytes());
            bytes[32] = u8::from(eligible);
            let checksum = blake3::hash(&bytes[..33]);
            bytes[33..].copy_from_slice(checksum.as_bytes());
            let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            temp.persist(&entry).map_err(|error| error.error)?;
            Ok(())
        };
        if let Err(error) = write() {
            stats.warnings.push(ScanIssue { path: entry, error });
        }
        Ok(eligible)
    }

    fn key(&self, content: blake3::Hash, hz: u32) -> blake3::Hash {
        self.profile_key(self.decoder, content, hz)
    }

    fn profile_key(&self, decoder: blake3::Hash, content: blake3::Hash, hz: u32) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        hash.update(decoder.as_bytes());
        hash.update(content.as_bytes());
        hash.update(&hz.to_le_bytes());
        hash.finalize()
    }

    pub(super) fn get_or_decode(
        &self,
        path: &Path,
        inspected: (ContentIdentity, bool),
        duration: f64,
        hz: u32,
        stats: &mut FingerprintCacheStats,
        context: &DecodeContext<'_, '_>,
    ) -> io::Result<Decoded> {
        let (identity, reused_inventory) = inspected;
        // A metadata-only identity can only be used to load a valid existing
        // fingerprint. A miss must rehash and probe before decoding or writing.
        identity.check(path)?;
        let mut key = self.key(identity.hash, hz);
        let mut checkpoint = None;
        let mut sequential_reason = None;
        let mut checked_checkpoint_cache = false;
        // Automatic admission is explicit. Short inputs skip the additional
        // metadata probe; unsupported metadata alone permits ordinary decoding.
        // Never catch I/O, source integrity or actual checkpoint decode errors.
        if let Some(minimum) = context.options.checkpoint_auto_min_seconds {
            if duration < f64::from(minimum) {
                sequential_reason = Some("below_minimum_duration");
            } else if let Some(seconds) = context.options.checkpoint_seconds {
                // In strict mode inspection has already hashed the entire
                // source. A valid completed entry for this exact content,
                // decoder/tool signature and cadence proves prior admission.
                // Still probe on misses/corruption; never infer admission
                // from an ordinary fingerprint or an unverified raw record.
                if stats.validation == CacheValidation::Strict {
                    if let Some(decoded) =
                        self.read_completed(path, inspected, duration, hz, key, stats)?
                    {
                        return Ok(decoded);
                    }
                    checked_checkpoint_cache = true;
                }
                match resume::CheckpointPlan::new(
                    self.dir
                        .join("raw-checkpoints-v2")
                        .join(key.to_hex().as_str()),
                    key,
                    path,
                    duration,
                    seconds,
                    hz,
                    stats,
                ) {
                    Ok(plan) => checkpoint = Some(plan),
                    Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                        sequential_reason = Some("unsupported_timeline");
                    }
                    Err(error) => return Err(error),
                }
                identity.check(path)?;
            }
        }
        if let Some(reason) = sequential_reason {
            key = self.profile_key(self.sequential_decoder, identity.hash, hz);
            stats.checkpoint_sequential.insert(path.to_owned(), reason);
        }
        let retry_key = timeline_key(key);
        if (!checked_checkpoint_cache || sequential_reason.is_some())
            && let Some(decoded) = self.read_completed(path, inspected, duration, hz, key, stats)?
        {
            return Ok(decoded);
        }
        // Never rebuild against a stale inventory duration. Strict inspection
        // already hashed the source, fast inspection still owes that read.
        let (identity, duration) = if reused_inventory {
            let fresh = match stats.validation {
                CacheValidation::Fast => measured_identity(path, stats)?,
                CacheValidation::Strict => identity,
            };
            let fresh_duration = checked_duration(path, fresh, stats)?;
            if fresh.hash != identity.hash || fresh_duration != duration {
                return Err(io::Error::other(
                    "source content changed despite matching inventory metadata; retry with strict validation",
                ));
            }
            (fresh, fresh_duration)
        } else {
            (identity, duration)
        };
        stats.misses += 1;
        stats.decode_attempts += 1;
        if checkpoint.is_none()
            && sequential_reason.is_none()
            && let Some(seconds) = context.options.checkpoint_seconds
        {
            checkpoint = Some(resume::CheckpointPlan::new(
                self.dir
                    .join("raw-checkpoints-v2")
                    .join(key.to_hex().as_str()),
                key,
                path,
                duration,
                seconds,
                hz,
                stats,
            )?);
        }
        let decoded = if let Some(plan) = &checkpoint {
            resume::decode(path, duration, plan, stats, context, identity, |stats| {
                if measured_identity(path, stats)? != identity {
                    return Err(io::Error::other("source changed during resumable decoding"));
                }
                Ok(())
            })?
        } else {
            let sequential = DecodeContext {
                options: context.options.without_checkpoints(),
                stage: context.stage,
            };
            decode(path.to_owned(), duration, hz, false, &sequential)?
        };
        // Do not publish a fingerprint under the old identity if the file
        // changed during the decode. The same guard also prevents returning it.
        if measured_identity(path, stats)? != identity {
            return Err(io::Error::other(
                "source changed during fingerprint generation",
            ));
        }
        // A partial prefix must never masquerade as a complete fingerprint.
        // CUDA and cuda-fallback share only completed CUDA results. Never
        // write a software restart into either the hardware or inventory cache.
        if decoded.partial.is_some() || decoded.software_fallback {
            return Ok(decoded);
        }
        let key = if decoded.timeline_recovered {
            retry_key
        } else {
            key
        };
        let entry = self.dir.join(format!("{}.ucfp", key.to_hex()));
        match write_entry(&self.dir, &entry, key, hz, &decoded.clips) {
            Ok(()) => {
                stats.writes += 1;
                if let Some(plan) = &checkpoint {
                    resume::cleanup(&plan.root, &plan.windows);
                }
            }
            Err(error) => stats.warnings.push(ScanIssue { path: entry, error }),
        }
        self.record(path, identity, duration, stats);
        Ok(decoded)
    }

    fn read_completed(
        &self,
        path: &Path,
        inspected: (ContentIdentity, bool),
        duration: f64,
        hz: u32,
        key: blake3::Hash,
        stats: &mut FingerprintCacheStats,
    ) -> io::Result<Option<Decoded>> {
        let (identity, reused_inventory) = inspected;
        for (key, timeline_recovered) in [(timeline_key(key), true), (key, false)] {
            let entry = self.dir.join(format!("{}.ucfp", key.to_hex()));
            match read_entry(&entry, key, path, duration, hz) {
                Ok(clips) => {
                    identity.check(path)?;
                    stats.hits += 1;
                    if !reused_inventory {
                        self.record(path, identity, duration, stats);
                    }
                    return Ok(Some(Decoded {
                        software_fallback: false,
                        timeline_recovered,
                        partial: None,
                        clips,
                        crop_source: None,
                    }));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => stats.warnings.push(ScanIssue {
                    path: entry.clone(),
                    error,
                }),
            }
        }
        Ok(None)
    }

    fn record(
        &self,
        path: &Path,
        identity: ContentIdentity,
        duration: f64,
        stats: &mut FingerprintCacheStats,
    ) {
        match inventory::save(self, path, identity, duration) {
            Ok(()) => stats.inventory_writes += 1,
            Err(error) => stats.warnings.push(ScanIssue {
                path: path.to_owned(),
                error,
            }),
        }
    }
}

// The retry changes the sample phase for some inputs. Keep its artifacts
// distinct from the original profile while reusing the source inventory.
fn timeline_key(reference: blake3::Hash) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(b"uncopy-preserve-playback-timeline-v1");
    hash.update(reference.as_bytes());
    hash.finalize()
}

fn measured_identity(
    path: &Path,
    stats: &mut FingerprintCacheStats,
) -> io::Result<ContentIdentity> {
    stats.source_hashes += 1;
    let identity = content_identity(path)?;
    stats.source_bytes_hashed = stats.source_bytes_hashed.saturating_add(identity.len);
    Ok(identity)
}

fn checked_duration(
    path: &Path,
    identity: ContentIdentity,
    stats: &mut FingerprintCacheStats,
) -> io::Result<f64> {
    stats.duration_probes += 1;
    let duration = probe_duration(path)?;
    identity.check(path)?;
    Ok(duration)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ContentIdentity {
    hash: blake3::Hash,
    len: u64,
    modified: std::time::SystemTime,
    stamp: blake3::Hash,
}

impl ContentIdentity {
    pub(crate) fn hash_key(self) -> [u8; 32] {
        *self.hash.as_bytes()
    }

    pub(crate) fn byte_len(self) -> u64 {
        self.len
    }

    pub(crate) fn check(self, path: &Path) -> io::Result<()> {
        let metadata = path.metadata()?;
        if metadata.len() != self.len
            || metadata.modified()? != self.modified
            || inventory::metadata_stamp(&metadata)? != self.stamp
        {
            return Err(io::Error::other("source changed during cached scan"));
        }
        Ok(())
    }
}

pub(crate) fn content_identity(path: &Path) -> io::Result<ContentIdentity> {
    content_snapshot(path).map(|(identity, _)| identity)
}

// Keep the descriptor metadata for pair analysis. This is only constructed
// after reading the complete file, never from a cached inventory hint.
pub(crate) fn content_snapshot(path: &Path) -> io::Result<(ContentIdentity, fs::Metadata)> {
    let mut file = File::open(path)?;
    let before = file.metadata()?;
    let mut hash = blake3::Hasher::new();
    let bytes = io::copy(&mut file, &mut hash)?;
    let after = path.metadata()?;
    if bytes != before.len()
        || before.len() != after.len()
        || before.modified()? != after.modified()?
        || inventory::metadata_stamp(&before)? != inventory::metadata_stamp(&after)?
    {
        return Err(io::Error::other("source changed while hashing"));
    }
    let identity = ContentIdentity {
        hash: hash.finalize(),
        len: before.len(),
        modified: before.modified()?,
        stamp: inventory::metadata_stamp(&before)?,
    };
    Ok((identity, before))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid fingerprint cache entry",
    )
}

struct CheckedReader<R> {
    inner: R,
    hash: blake3::Hasher,
}

impl<R: Read> CheckedReader<R> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut data = [0; N];
        self.inner.read_exact(&mut data)?;
        self.hash.update(&data);
        Ok(data)
    }
}

struct CheckedWriter<W> {
    inner: W,
    hash: blake3::Hasher,
}

impl<W: Write> CheckedWriter<W> {
    fn put(&mut self, data: &[u8]) -> io::Result<()> {
        self.inner.write_all(data)?;
        self.hash.update(data);
        Ok(())
    }
}

fn read_entry(
    entry: &Path,
    key: blake3::Hash,
    source: &Path,
    duration: f64,
    hz: u32,
) -> io::Result<Vec<Clip>> {
    let file = File::open(entry)?;
    let size = file.metadata()?.len();
    let mut reader = CheckedReader {
        inner: BufReader::new(file),
        hash: blake3::Hasher::new(),
    };
    if reader.take::<8>()? != *MAGIC
        || reader.take::<32>()? != *key.as_bytes()
        || u32::from_le_bytes(reader.take()?) != hz
        || f64::from_le_bytes(reader.take()?) != duration
    {
        return Err(invalid());
    }
    let variants = reader.take::<1>()?[0];
    if !(1..=2).contains(&variants) {
        return Err(invalid());
    }
    // Header (53 bytes), variant headers (12 each), checksum (32 bytes).
    // Validate the physical length before accepting any sample count.
    let overhead = 85 + u64::from(variants) * 12;
    let payload = size.checked_sub(overhead).ok_or_else(invalid)?;
    let per_frame = RECORD_BYTES * u64::from(variants);
    if payload == 0 || !payload.is_multiple_of(per_frame) {
        return Err(invalid());
    }
    let count = payload / per_frame;
    // At most one sample per time bucket, plus boundary rounding allowance.
    // Container duration can differ slightly from the final decoded PTS.
    if count as f64 > (duration + 2.0) * f64::from(hz) + 2.0 {
        return Err(invalid());
    }
    let mut clips: Vec<Clip> = Vec::new();
    for variant in 0..variants {
        let [x, y, width, height] = reader.take()?;
        let region = VisualRegion {
            x,
            y,
            width,
            height,
        };
        if width == 0
            || height == 0
            || u16::from(x) + u16::from(width) > 64
            || u16::from(y) + u16::from(height) > 64
            || region.is_full_frame() != (variant == 0)
            || u64::from_le_bytes(reader.take()?) != count
        {
            return Err(invalid());
        }
        let mut samples: Vec<Sample> = Vec::new();
        samples
            .try_reserve_exact(usize::try_from(count).map_err(|_| invalid())?)
            .map_err(io::Error::other)?;
        for i in 0..count {
            let time = f64::from_le_bytes(reader.take()?);
            if !time.is_finite()
                || time < 0.0
                || samples.last().is_some_and(|s| s.time >= time)
                || (variant != 0 && clips[0].samples[i as usize].time != time)
            {
                return Err(invalid());
            }
            samples.push(Sample {
                time,
                frame: reader.take()?,
            });
        }
        clips.push(Clip {
            path: source.to_path_buf(),
            duration,
            region,
            is_crop: false,
            samples,
        });
    }
    let expected = reader.hash.finalize();
    let mut checksum = [0; 32];
    reader.inner.read_exact(&mut checksum)?;
    if checksum != *expected.as_bytes() || reader.inner.read(&mut [0])? != 0 {
        return Err(invalid());
    }
    Ok(clips)
}

fn write_entry(
    dir: &Path,
    entry: &Path,
    key: blake3::Hash,
    hz: u32,
    clips: &[Clip],
) -> io::Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    {
        let mut writer = CheckedWriter {
            inner: BufWriter::new(temp.as_file_mut()),
            hash: blake3::Hasher::new(),
        };
        writer.put(MAGIC)?;
        writer.put(key.as_bytes())?;
        writer.put(&hz.to_le_bytes())?;
        writer.put(&clips[0].duration.to_le_bytes())?;
        writer.put(&[clips.len() as u8])?;
        for clip in clips {
            let region = clip.region;
            writer.put(&[region.x, region.y, region.width, region.height])?;
            writer.put(&(clip.samples.len() as u64).to_le_bytes())?;
            for sample in &clip.samples {
                writer.put(&sample.time.to_le_bytes())?;
                writer.put(&sample.frame)?;
            }
        }
        writer.inner.write_all(writer.hash.finalize().as_bytes())?;
        writer.inner.flush()?;
    }
    temp.as_file().sync_all()?;
    // Atomic replacement in the same directory; an interrupted writer
    // cannot leave a partial entry under the final content-addressed name.
    temp.persist(entry).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_size_and_mtime_do_not_hide_content_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"old content").unwrap();
        let old = content_identity(&path).unwrap();
        fs::write(&path, b"new content").unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(old.modified))
            .unwrap();
        let new = content_identity(&path).unwrap();
        assert_eq!(old.len, new.len);
        assert_eq!(old.modified, new.modified);
        assert_ne!(old.hash, new.hash);

        let store = Store {
            dir: dir.path().to_owned(),
            decoder: blake3::hash(b"decoder A"),
            sequential_decoder: blake3::hash(b"decoder A"),
            inventory_decoder: blake3::hash(b"decoder A"),
        };
        let other = Store {
            dir: dir.path().to_owned(),
            decoder: blake3::hash(b"decoder B"),
            sequential_decoder: blake3::hash(b"decoder B"),
            inventory_decoder: blake3::hash(b"decoder B"),
        };
        assert_ne!(store.key(old.hash, 4), store.key(new.hash, 4));
        assert_ne!(store.key(old.hash, 4), store.key(old.hash, 8));
        assert_ne!(store.key(old.hash, 4), other.key(old.hash, 4));
    }

    #[test]
    fn versioned_entry_round_trip_and_corruption_rejection() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("entry");
        let key = blake3::hash(b"key");
        let clips = vec![Clip {
            path: "old.mp4".into(),
            duration: 2.0,
            region: VisualRegion::FULL,
            is_crop: false,
            samples: (0..8)
                .map(|i| Sample {
                    time: f64::from(i) / 4.0,
                    frame: [i as u8; BYTES],
                })
                .collect(),
        }];
        write_entry(dir.path(), &entry, key, 4, &clips).unwrap();
        let decoded = read_entry(&entry, key, Path::new("renamed.mp4"), 2.0, 4).unwrap();
        assert_eq!(decoded[0].path, Path::new("renamed.mp4"));
        assert_eq!(decoded[0].samples[7].frame, [7; BYTES]);
        assert!(read_entry(&entry, key, Path::new("x"), 2.0, 8).is_err());
        assert!(read_entry(&entry, blake3::hash(b"other"), Path::new("x"), 2.0, 4).is_err());
        let mut bytes = fs::read(&entry).unwrap();
        bytes[100] ^= 1;
        fs::write(&entry, &bytes).unwrap();
        assert!(read_entry(&entry, key, Path::new("x"), 2.0, 4).is_err());
        fs::write(&entry, &bytes[..100]).unwrap();
        assert!(read_entry(&entry, key, Path::new("x"), 2.0, 4).is_err());
    }
}
