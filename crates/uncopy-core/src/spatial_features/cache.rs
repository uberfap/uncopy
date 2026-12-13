//! Independent content-addressed cache for complete scheduled spatial rasters.
//! This is not a native-PTS cache, a descriptor index or accepted evidence.
use super::{
    MAX_EXTENDED_SPATIAL_BATCH, SPATIAL_FRAME_SIZES, SpatialFrame, decode_spatial_extended_batch,
    discovery::MAX_PAGED_TARGET_SAMPLES,
};
use crate::excerpts::{ContentIdentity, content_identity};
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const MAGIC: &[u8; 8] = b"UNCPSR01";
const PROFILE: &[u8] = b"uncopy-spatial-scheduled-gray-area-fps4-v1";
const HEADER: usize = 8 + 32 + 4;
const TRAILER: usize = 32;

/// One complete scheduled window. Batch boundaries are part of its identity:
/// separate FFmpeg seeks can produce different rasters.
#[derive(Clone, Copy, Debug)]
pub struct ScheduledWindow {
    pub(super) start: f64,
    pub(super) count: usize,
    size: usize,
    batch_size: usize,
}

impl ScheduledWindow {
    pub fn new(start: f64, count: usize, size: usize, batch_size: usize) -> io::Result<Self> {
        if !start.is_finite()
            || start < 0.0
            || !(1..=MAX_PAGED_TARGET_SAMPLES).contains(&count)
            || !SPATIAL_FRAME_SIZES.contains(&size)
            || !(1..=MAX_EXTENDED_SPATIAL_BATCH).contains(&batch_size)
        {
            return Err(io::Error::other("invalid scheduled spatial window"));
        }
        Ok(Self {
            start,
            count,
            size,
            batch_size,
        })
    }

    fn key(self, decoder: blake3::Hash, source: blake3::Hash) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        hash.update(decoder.as_bytes());
        hash.update(source.as_bytes());
        hash.update(&self.start.to_bits().to_le_bytes());
        for value in [self.count, self.size, self.batch_size] {
            hash.update(&(value as u64).to_le_bytes());
        }
        hash.finalize()
    }

    /// Decode the exact schedule without consulting any cache.
    pub fn decode(self, path: &Path) -> io::Result<Vec<SpatialFrame>> {
        let mut frames = Vec::with_capacity(self.count);
        while frames.len() < self.count {
            let offset = frames.len();
            frames.extend(decode_spatial_extended_batch(
                path,
                self.start + offset as f64 * 0.25,
                (self.count - offset).min(self.batch_size),
                self.size,
            )?);
        }
        Ok(frames)
    }

    fn validate(self, frames: &[SpatialFrame]) -> io::Result<()> {
        if frames.len() != self.count
            || frames
                .iter()
                .any(|frame| frame.width().max(frame.height()) > self.size)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

/// Wall times for successful cache operations. Reads include miss probes.
/// Writing includes sync and validation of any concurrent winner.
#[derive(Clone, Copy, Debug, Default)]
pub struct CacheTimings {
    pub hashing: Duration,
    pub reading: Duration,
    pub decoding: Duration,
    pub writing: Duration,
}

/// Content identity observed by the raster cache. Recheck after a separate
/// native pass before reporting any evidence for the original source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceDigest(pub(super) [u8; 32]);

impl SourceDigest {
    pub fn revalidate(self, path: &Path) -> io::Result<()> {
        if !path.metadata()?.is_file() || content_identity(path)?.hash_key() != self.0 {
            return Err(io::Error::other("spatial source content changed"));
        }
        Ok(())
    }
}

/// Result of loading one complete scheduled window. A miss includes decoding
/// and a second source hash; a hit still hashes the source before reading.
#[derive(Debug)]
pub struct CachedSpatialWindow {
    pub source: SourceDigest,
    pub frames: Vec<SpatialFrame>,
    /// True only when every required entry was already present.
    pub hit: bool,
    pub entries_read: usize,
    pub entries_decoded: usize,
    /// Includes unused edges of any decoded grid batches.
    pub frames_decoded: usize,
    pub source_bytes_hashed: u64,
    pub timings: CacheTimings,
}

/// Separate v1 store. Callers explicitly opt in; corrupt entries and storage
/// failures are errors, never accepted rasters or silently replaced files.
/// Cache files contain downsampled source images, not merely hashes.
pub struct ScheduledSpatialCache {
    dir: PathBuf,
    decoder: blake3::Hash,
}

impl ScheduledSpatialCache {
    pub fn open(root: &Path) -> io::Result<Self> {
        let output =
            crate::media_process::capture(Command::new("ffmpeg").arg("-version"), 256 * 1024)?;
        if !output.status.success() {
            return Err(io::Error::other("ffmpeg -version failed"));
        }
        let mut signature = blake3::Hasher::new();
        signature.update(PROFILE);
        signature.update(&output.stdout);
        let dir = root.join("spatial-scheduled-v1");
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            decoder: signature.finalize(),
        })
    }

    pub(super) fn window_key(
        &self,
        request: ScheduledWindow,
        source: SourceDigest,
    ) -> blake3::Hash {
        request.key(self.decoder, source.0.into())
    }

    #[cfg(test)]
    pub(super) fn test_with_decoder(root: &Path, decoder: blake3::Hash) -> Self {
        Self {
            dir: root.join("spatial-scheduled-v1"),
            decoder,
        }
    }

    pub fn get(&self, path: &Path, request: ScheduledWindow) -> io::Result<CachedSpatialWindow> {
        self.get_with(path, request, || request.decode(path))
    }

    /// Return a nonempty sample range of a fixed 4 Hz schedule. This is a
    /// slice of grid.decode(path), including its seek boundaries. A fresh
    /// seek to the first requested sample can produce different rasters.
    /// The caller specifies the usable extent, including any short tail.
    /// An incomplete intersecting batch is an error, even for a shorter slice.
    pub fn get_range(
        &self,
        path: &Path,
        grid: ScheduledWindow,
        range: Range<usize>,
    ) -> io::Result<CachedSpatialWindow> {
        self.get_range_inner(path, grid, range, None)
    }

    pub(super) fn get_grid_identified(
        &self,
        path: &Path,
        grid: ScheduledWindow,
        source: ContentIdentity,
        hashing: Duration,
    ) -> io::Result<CachedSpatialWindow> {
        self.get_range_inner(path, grid, 0..grid.count, Some((source, hashing)))
    }

    // Identical seek schedule, without reading or persisting downsampled
    // source images. Full source identity is checked before and after.
    pub(super) fn decode_grid_identified(
        path: &Path,
        grid: ScheduledWindow,
        source: ContentIdentity,
        hashing: Duration,
    ) -> io::Result<CachedSpatialWindow> {
        source.check(path)?;
        let started = Instant::now();
        let frames = grid.decode(path)?;
        grid.validate(&frames)?;
        let decoding = started.elapsed();
        let started = Instant::now();
        if content_identity(path)? != source {
            return Err(io::Error::other(
                "source changed during spatial window decoding",
            ));
        }
        let timings = CacheTimings {
            hashing: hashing + started.elapsed(),
            decoding,
            ..Default::default()
        };
        source.check(path)?;
        Ok(CachedSpatialWindow {
            source: SourceDigest(source.hash_key()),
            frames,
            hit: false,
            entries_read: 0,
            entries_decoded: 0,
            frames_decoded: grid.count,
            source_bytes_hashed: source.byte_len().saturating_mul(2),
            timings,
        })
    }

    fn get_range_inner(
        &self,
        path: &Path,
        grid: ScheduledWindow,
        range: Range<usize>,
        identified: Option<(ContentIdentity, Duration)>,
    ) -> io::Result<CachedSpatialWindow> {
        if range.is_empty() || range.end > grid.count {
            return Err(io::Error::other("invalid spatial grid range"));
        }
        let first = range.start / grid.batch_size * grid.batch_size;
        let batches = (first..range.end)
            .step_by(grid.batch_size)
            .map(|offset| ScheduledWindow {
                start: grid.start + offset as f64 * 0.25,
                count: grid.batch_size.min(grid.count - offset),
                ..grid
            });
        let mut result = match identified {
            Some((source, hashing)) => {
                self.load_identified(path, batches, |batch| batch.decode(path), source, hashing)?
            }
            None => self.load(path, batches, |batch| batch.decode(path))?,
        };
        let skip = range.start - first;
        result.frames.truncate(skip + range.len());
        result.frames.drain(..skip);
        Ok(result)
    }

    fn get_with(
        &self,
        path: &Path,
        request: ScheduledWindow,
        mut decode: impl FnMut() -> io::Result<Vec<SpatialFrame>>,
    ) -> io::Result<CachedSpatialWindow> {
        self.load(path, [request], |_| decode())
    }

    fn load(
        &self,
        path: &Path,
        requests: impl IntoIterator<Item = ScheduledWindow>,
        decode: impl FnMut(ScheduledWindow) -> io::Result<Vec<SpatialFrame>>,
    ) -> io::Result<CachedSpatialWindow> {
        let started = Instant::now();
        if !path.metadata()?.is_file() {
            return Err(io::Error::other("expected regular spatial source"));
        }
        let source = content_identity(path)?;
        self.load_identified(path, requests, decode, source, started.elapsed())
    }

    fn load_identified(
        &self,
        path: &Path,
        requests: impl IntoIterator<Item = ScheduledWindow>,
        mut decode: impl FnMut(ScheduledWindow) -> io::Result<Vec<SpatialFrame>>,
        source: ContentIdentity,
        hashing: Duration,
    ) -> io::Result<CachedSpatialWindow> {
        source.check(path)?;
        let mut timings = CacheTimings {
            hashing,
            ..Default::default()
        };
        let mut frames = Vec::new();
        let mut pending = Vec::new();
        let mut entries_read = 0;
        let mut frames_decoded = 0;
        for request in requests {
            let key = request.key(self.decoder, source.hash_key().into());
            let entry = self.dir.join(format!("{}.ucsr", key.to_hex()));
            let started = Instant::now();
            let cached = read_entry(&entry, key, request);
            timings.reading += started.elapsed();
            match cached {
                Ok(data) => {
                    entries_read += 1;
                    frames.extend(data);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let started = Instant::now();
                    let data = decode(request)?;
                    timings.decoding += started.elapsed();
                    request.validate(&data)?;
                    frames_decoded += data.len();
                    pending.push((entry, key, request, frames.len()));
                    frames.extend(data);
                }
                Err(error) => return Err(error),
            }
        }
        // Validate the entire read set before publishing any misses. Keep
        // offsets into the output buffer, never a second full raster copy.
        let entries_decoded = pending.len();
        let mut source_bytes_hashed = source.byte_len();
        if !pending.is_empty() {
            let started = Instant::now();
            if content_identity(path)? != source {
                return Err(io::Error::other(
                    "source changed during spatial window decoding",
                ));
            }
            timings.hashing += started.elapsed();
            source_bytes_hashed = source_bytes_hashed.saturating_mul(2);
            let started = Instant::now();
            for (entry, key, request, start) in pending {
                let data = &frames[start..start + request.count];
                match write_entry(&self.dir, &entry, key, request, data) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        if read_entry(&entry, key, request)? != data {
                            return Err(invalid());
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
            timings.writing = started.elapsed();
        }
        source.check(path)?;
        Ok(CachedSpatialWindow {
            source: SourceDigest(source.hash_key()),
            frames,
            hit: entries_decoded == 0,
            entries_read,
            entries_decoded,
            frames_decoded,
            source_bytes_hashed,
            timings,
        })
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid scheduled spatial cache entry",
    )
}

fn read_entry(
    entry: &Path,
    key: blake3::Hash,
    request: ScheduledWindow,
) -> io::Result<Vec<SpatialFrame>> {
    let file = File::open(entry)?;
    let len = file.metadata()?.len();
    let min = HEADER + TRAILER + request.count * 3;
    let max = HEADER + TRAILER + request.count * (2 + request.size * request.size);
    if !(min as u64..=max as u64).contains(&len) {
        return Err(invalid());
    }
    let mut reader = BufReader::new(file);
    let mut hash = blake3::Hasher::new();
    let mut header = [0; HEADER];
    reader.read_exact(&mut header)?;
    if &header[..8] != MAGIC
        || &header[8..40] != key.as_bytes()
        || header[40..44] != (request.count as u32).to_le_bytes()
    {
        return Err(invalid());
    }
    hash.update(&header);
    let mut frames = Vec::with_capacity(request.count);
    for _ in 0..request.count {
        let mut dims = [0; 2];
        reader.read_exact(&mut dims)?;
        let [width, height] = dims.map(usize::from);
        if width == 0 || height == 0 || width.max(height) > request.size {
            return Err(invalid());
        }
        let mut pixels = vec![0; width * height];
        reader.read_exact(&mut pixels)?;
        hash.update(&dims);
        hash.update(&pixels);
        frames.push(SpatialFrame::new(width, height, pixels)?);
    }
    let mut checksum = [0; TRAILER];
    reader.read_exact(&mut checksum)?;
    if hash.finalize().as_bytes() != &checksum || reader.read(&mut [0])? != 0 {
        return Err(invalid());
    }
    Ok(frames)
}

fn write_entry(
    dir: &Path,
    entry: &Path,
    key: blake3::Hash,
    request: ScheduledWindow,
    frames: &[SpatialFrame],
) -> io::Result<()> {
    request.validate(frames)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    {
        let mut writer = BufWriter::new(&mut file);
        let mut hash = blake3::Hasher::new();
        let mut put = |bytes: &[u8]| -> io::Result<()> {
            writer.write_all(bytes)?;
            hash.update(bytes);
            Ok(())
        };
        put(MAGIC)?;
        put(key.as_bytes())?;
        put(&(request.count as u32).to_le_bytes())?;
        for frame in frames {
            put(&[frame.width() as u8, frame.height() as u8])?;
            put(frame.pixels())?;
        }
        writer.write_all(hash.finalize().as_bytes())?;
        writer.flush()?;
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(entry).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> ScheduledWindow {
        ScheduledWindow::new(0.25, 2, 64, 64).unwrap()
    }

    fn frames() -> Vec<SpatialFrame> {
        vec![
            SpatialFrame::new(64, 48, vec![17; 64 * 48]).unwrap(),
            SpatialFrame::new(64, 48, vec![42; 64 * 48]).unwrap(),
        ]
    }

    #[test]
    fn window_keys_include_every_decode_parameter() {
        let decoder = blake3::hash(b"decoder");
        let source = blake3::hash(b"source");
        let key = request().key(decoder, source);
        for other in [
            ScheduledWindow::new(0.5, 2, 64, 64).unwrap(),
            ScheduledWindow::new(0.25, 3, 64, 64).unwrap(),
            ScheduledWindow::new(0.25, 2, 96, 64).unwrap(),
            ScheduledWindow::new(0.25, 2, 64, 256).unwrap(),
        ] {
            assert_ne!(key, other.key(decoder, source));
        }
        assert_ne!(key, request().key(blake3::hash(b"other"), source));
        assert_ne!(key, request().key(decoder, blake3::hash(b"other")));
        assert!(ScheduledWindow::new(f64::NAN, 2, 64, 64).is_err());
        assert!(ScheduledWindow::new(0.0, 8193, 64, 64).is_err());
        assert!(ScheduledWindow::new(0.0, 2, 65, 64).is_err());
        assert!(ScheduledWindow::new(0.0, 2, 64, 257).is_err());
    }

    #[test]
    fn entry_rejects_corruption_and_never_replaces_files() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("entry.ucsr");
        let key = blake3::hash(b"key");
        write_entry(dir.path(), &entry, key, request(), &frames()).unwrap();
        assert_eq!(read_entry(&entry, key, request()).unwrap(), frames());
        assert!(read_entry(&entry, blake3::hash(b"wrong"), request()).is_err());
        assert!(write_entry(dir.path(), &entry, key, request(), &frames()).is_err());
        let original = fs::read(&entry).unwrap();
        let mut bytes = original.clone();
        bytes[HEADER + 2] ^= 1;
        fs::write(&entry, bytes).unwrap();
        assert!(read_entry(&entry, key, request()).is_err());
        fs::write(&entry, &original[..original.len() - 1]).unwrap();
        assert!(read_entry(&entry, key, request()).is_err());
        let mut bytes = original;
        bytes.push(0);
        fs::write(&entry, bytes).unwrap();
        assert!(read_entry(&entry, key, request()).is_err());
    }

    #[test]
    fn cold_warm_source_change_and_partial_decode() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::write(&source, b"source").unwrap();
        let store = ScheduledSpatialCache {
            dir: dir.path().to_owned(),
            decoder: blake3::hash(b"decoder"),
        };
        let cold = store.get_with(&source, request(), || Ok(frames())).unwrap();
        assert!(!cold.hit);
        assert_eq!(cold.source_bytes_hashed, 12);
        let warm = store
            .get_with(&source, request(), || panic!("warm decode"))
            .unwrap();
        assert!(warm.hit);
        assert_eq!(warm.source_bytes_hashed, 6);
        assert_eq!(warm.frames, cold.frames);
        warm.source.revalidate(&source).unwrap();
        fs::write(&source, b"change").unwrap();
        assert!(warm.source.revalidate(&source).is_err());
        assert!(store.get_with(&source, request(), || Ok(vec![])).is_err());
        let fresh = store.get_with(&source, request(), || Ok(frames())).unwrap();
        assert!(!fresh.hit);
        assert_eq!(fresh.frames, cold.frames);
        fs::write(&source, b"third!").unwrap();
        assert!(
            store
                .get_with(&source, request(), || {
                    fs::write(&source, b"fourth")?;
                    Ok(frames())
                })
                .is_err()
        );
        assert_eq!(
            fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|item| item.path().extension().is_some_and(|ext| ext == "ucsr"))
                .count(),
            2
        );
    }

    #[test]
    fn interrupted_decode_and_replacement_leave_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        fs::write(&source, b"before").unwrap();
        let store = ScheduledSpatialCache {
            dir: dir.path().to_owned(),
            decoder: blake3::hash(b"decoder"),
        };
        let interrupted =
            store.get_with(
                &source,
                request(),
                || Err(io::ErrorKind::Interrupted.into()),
            );
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let old_time = source.metadata().unwrap().modified().unwrap();
        let replaced = store.get_with(&source, request(), || {
            fs::remove_file(&source)?;
            let mut file = File::create(&source)?;
            file.write_all(b"after!")?;
            file.set_modified(old_time)?;
            Ok(frames())
        });
        assert!(replaced.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(
            store
                .get_with(dir.path(), request(), || unreachable!())
                .is_err()
        );
    }

    #[test]
    fn simultaneous_writers_must_agree() {
        for conflict in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("source");
            fs::write(&source, b"stable").unwrap();
            let store = ScheduledSpatialCache {
                dir: dir.path().to_owned(),
                decoder: blake3::hash(b"decoder"),
            };
            let barrier = std::sync::Barrier::new(2);
            let write = |reverse: bool| {
                store.get_with(&source, request(), || {
                    let mut data = frames();
                    if reverse {
                        data.reverse();
                    }
                    barrier.wait();
                    Ok(data)
                })
            };
            let (a, b) = std::thread::scope(|scope| {
                let first = scope.spawn(|| write(false));
                let second = write(conflict);
                (first.join().unwrap(), second)
            });
            assert_eq!(
                a.is_err() as usize + b.is_err() as usize,
                usize::from(conflict)
            );
            let hit = store
                .get_with(&source, request(), || unreachable!())
                .unwrap();
            assert!(hit.hit);
            assert_eq!(hit.frames, a.or(b).unwrap().frames);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn failed_last_batch_does_not_publish_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let store = ScheduledSpatialCache {
            dir: dir.path().to_owned(),
            decoder: blake3::hash(b"decoder"),
        };
        let path = dir.path().join("media");
        fs::write(&path, b"source").unwrap();
        let later = ScheduledWindow::new(0.75, 2, 64, 64).unwrap();
        let result = store.load(&path, [request(), later], |batch| {
            if batch.start == later.start {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            Ok(frames())
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(store.get_range(&path, later, 1..1).is_err());
        assert!(store.get_range(&path, later, 1..3).is_err());
    }
}
