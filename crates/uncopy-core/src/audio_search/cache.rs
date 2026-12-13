//! Independent, content-addressed acoustic fingerprint storage.
use super::{MAX_FRAMES, Peaks, decode};
use crate::CacheValidation;
mod inventory;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Instant, SystemTime},
};

const MAGIC: &[u8; 8] = b"UNCPAF01";
const PROFILE: &[u8] = b"uncopy-audio-peaks-8k-1024-512-rms8-v1";
const HEADER: usize = 8 + 32 + 4;
const TRAILER: usize = 32;
const RECORD: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    hash: blake3::Hash,
    len: u64,
    modified: SystemTime,
    stamp: blake3::Hash,
}

impl Identity {
    fn check(self, path: &Path) -> io::Result<()> {
        let metadata = path.metadata()?;
        if metadata.len() != self.len
            || metadata.modified()? != self.modified
            || inventory::metadata_stamp(&metadata)? != self.stamp
        {
            return Err(io::Error::other("source changed during cached audio scan"));
        }
        Ok(())
    }
}

fn identity(path: &Path) -> io::Result<Identity> {
    let mut file = File::open(path)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(io::Error::other("expected a local audio file"));
    }
    let mut hash = blake3::Hasher::new();
    let bytes = io::copy(&mut file, &mut hash)?;
    if bytes != before.len() {
        return Err(io::Error::other("source changed while hashing audio"));
    }
    let id = Identity {
        hash: hash.finalize(),
        len: before.len(),
        modified: before.modified()?,
        stamp: inventory::metadata_stamp(&before)?,
    };
    id.check(path)?;
    Ok(id)
}

/// Cache telemetry; warnings do not invalidate otherwise usable evidence.
#[derive(Debug, Default)]
pub struct AudioCacheStats {
    pub validation: CacheValidation,
    pub inventory_hits: usize,
    pub inventory_writes: usize,
    pub hits: usize,
    pub misses: usize,
    pub writes: usize,
    pub warnings: usize,
    pub source_hashes: usize,
    pub source_bytes_hashed: u64,
    pub decode_attempts: usize,
    /// Summed worker durations, not wall-clock stages.
    pub worker_us: u128,
    pub inventory_read_us: u128,
    pub fingerprint_read_us: u128,
    pub source_hash_us: u128,
}

impl AudioCacheStats {
    pub(super) fn merge(&mut self, other: Self) {
        self.inventory_hits += other.inventory_hits;
        self.inventory_writes += other.inventory_writes;
        self.hits += other.hits;
        self.misses += other.misses;
        self.writes += other.writes;
        self.warnings += other.warnings;
        self.source_hashes += other.source_hashes;
        self.source_bytes_hashed = self
            .source_bytes_hashed
            .saturating_add(other.source_bytes_hashed);
        self.decode_attempts += other.decode_attempts;
        self.worker_us += other.worker_us;
        self.inventory_read_us += other.inventory_read_us;
        self.fingerprint_read_us += other.fingerprint_read_us;
        self.source_hash_us += other.source_hash_us;
    }
}

fn measured_identity(path: &Path, stats: &mut AudioCacheStats) -> io::Result<Identity> {
    stats.source_hashes += 1;
    let started = Instant::now();
    let result = identity(path);
    stats.source_hash_us += started.elapsed().as_micros();
    let id = result?;
    stats.source_bytes_hashed = stats.source_bytes_hashed.saturating_add(id.len);
    Ok(id)
}

pub(super) struct Store {
    dir: PathBuf,
    decoder: blake3::Hash,
    validation: CacheValidation,
}

impl Store {
    pub(super) fn open(dir: &Path, validation: CacheValidation) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let output =
            crate::media_process::capture(Command::new("ffmpeg").arg("-version"), 256 * 1024)?;
        if !output.status.success() {
            return Err(io::Error::other("ffmpeg -version failed"));
        }
        let mut signature = blake3::Hasher::new();
        signature.update(PROFILE);
        signature.update(&output.stdout);
        Ok(Self {
            dir: dir.to_owned(),
            decoder: signature.finalize(),
            validation,
        })
    }

    fn key(&self, source: blake3::Hash) -> blake3::Hash {
        let mut hash = blake3::Hasher::new();
        hash.update(self.decoder.as_bytes());
        hash.update(source.as_bytes());
        hash.finalize()
    }

    pub(super) fn get(
        &self,
        path: &Path,
        cap: usize,
        stats: &mut AudioCacheStats,
    ) -> io::Result<Vec<Peaks>> {
        if self.validation == CacheValidation::Fast {
            let started = Instant::now();
            let hint = inventory::load(self, path);
            stats.inventory_read_us += started.elapsed().as_micros();
            match hint {
                Ok(Some(source)) => {
                    let key = self.key(source.hash);
                    let entry = self.dir.join(format!("{}.ucaf", key.to_hex()));
                    match measured_read(&entry, key, cap, stats) {
                        Ok(frames) => {
                            source.check(path)?;
                            stats.inventory_hits += 1;
                            stats.hits += 1;
                            return Ok(frames);
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(_) => stats.warnings += 1,
                    }
                }
                Ok(None) => {}
                Err(_) => stats.warnings += 1,
            }
        }
        // A metadata-only identity is never used for decoding or publishing.
        let source = measured_identity(path, stats)?;
        let key = self.key(source.hash);
        let entry = self.dir.join(format!("{}.ucaf", key.to_hex()));
        match measured_read(&entry, key, cap, stats) {
            Ok(frames) => {
                source.check(path)?;
                stats.hits += 1;
                self.record(path, source, stats);
                return Ok(frames);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => stats.warnings += 1,
        }
        stats.misses += 1;
        stats.decode_attempts += 1;
        let frames = decode(path, cap)?;
        if measured_identity(path, stats)? != source {
            return Err(io::Error::other(
                "source changed during acoustic fingerprinting",
            ));
        }
        match write_entry(&self.dir, &entry, key, &frames) {
            Ok(()) => stats.writes += 1,
            // Another worker may have published the same valid content.
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    && read_entry(&entry, key, cap).is_ok_and(|cached| cached == frames) => {}
            // Never replace an existing file, including a corrupt entry.
            Err(_) => stats.warnings += 1,
        }
        self.record(path, source, stats);
        Ok(frames)
    }

    fn record(&self, path: &Path, source: Identity, stats: &mut AudioCacheStats) {
        if self.validation == CacheValidation::Fast {
            match inventory::save(self, path, source) {
                Ok(()) => stats.inventory_writes += 1,
                Err(_) => stats.warnings += 1,
            }
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid acoustic cache entry")
}

fn measured_read(
    entry: &Path,
    key: blake3::Hash,
    cap: usize,
    stats: &mut AudioCacheStats,
) -> io::Result<Vec<Peaks>> {
    let started = Instant::now();
    let result = read_entry(entry, key, cap);
    stats.fingerprint_read_us += started.elapsed().as_micros();
    result
}

fn read_entry(entry: &Path, key: blake3::Hash, cap: usize) -> io::Result<Vec<Peaks>> {
    let file = File::open(entry)?;
    let size = usize::try_from(file.metadata()?.len()).map_err(|_| invalid())?;
    let payload = size.checked_sub(HEADER + TRAILER).ok_or_else(invalid)?;
    if payload == 0 || !payload.is_multiple_of(RECORD) || payload / RECORD > cap.min(MAX_FRAMES) {
        return Err(invalid());
    }
    let mut data = Vec::with_capacity(size);
    file.take(size as u64 + 1).read_to_end(&mut data)?;
    if data.len() != size
        || &data[..8] != MAGIC
        || &data[8..40] != key.as_bytes()
        || u32::from_le_bytes(data[40..44].try_into().unwrap()) as usize != payload / RECORD
        || blake3::hash(&data[..size - TRAILER]).as_bytes() != &data[size - TRAILER..]
    {
        return Err(invalid());
    }
    let mut frames = Vec::with_capacity(payload / RECORD);
    for record in data[HEADER..size - TRAILER].as_chunks::<RECORD>().0 {
        let peaks = std::array::from_fn(|i| u16::from_le_bytes([record[2 * i], record[2 * i + 1]]));
        if peaks.iter().any(|&p| p > 224)
            || (peaks[0] == 0 && peaks[1] != 0)
            || (peaks[1] == 0 && peaks[2] != 0)
        {
            return Err(invalid());
        }
        frames.push(Peaks(peaks));
    }
    Ok(frames)
}

fn write_entry(dir: &Path, entry: &Path, key: blake3::Hash, frames: &[Peaks]) -> io::Result<()> {
    if frames.is_empty() || frames.len() > MAX_FRAMES {
        return Err(invalid());
    }
    let mut data = Vec::with_capacity(HEADER + frames.len() * RECORD + TRAILER);
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(key.as_bytes());
    data.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    for frame in frames {
        for peak in frame.0 {
            data.extend_from_slice(&peak.to_le_bytes());
        }
    }
    let checksum = blake3::hash(&data);
    data.extend_from_slice(checksum.as_bytes());
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(entry).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trip_bounds_and_checksum() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("entry.ucaf");
        let key = blake3::hash(b"key");
        let frames = vec![Peaks([20, 40, 60]), Peaks::default()];
        write_entry(dir.path(), &entry, key, &frames).unwrap();
        assert_eq!(read_entry(&entry, key, 2).unwrap(), frames);
        assert!(read_entry(&entry, key, 1).is_err());
        assert!(read_entry(&entry, blake3::hash(b"wrong"), 2).is_err());
        assert!(write_entry(dir.path(), &entry, key, &frames).is_err());
        let mut bytes = fs::read(&entry).unwrap();
        bytes[HEADER] ^= 1;
        fs::write(&entry, bytes).unwrap();
        assert!(read_entry(&entry, key, 2).is_err());
    }
}
