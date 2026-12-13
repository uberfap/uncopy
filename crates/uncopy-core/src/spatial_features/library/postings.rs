//! Persistent bounded posting shards. Not candidate or verification evidence.
use super::super::storage::{directory, redirected};
use super::{Index, KEY_COUNT, MAX_POSTINGS, SearchTimings, Shortlist, TargetPage, build};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"UNCPPI01";
const MAX_BYTES: usize = 8 + 32 + KEY_COUNT * (1 + 2 * (MAX_POSTINGS + 1)) + 32;

/// Immutable posting shards for a private trusted cache directory.
/// Missing shards are built; corrupt shards are errors.
pub struct PostingCache {
    dir: PathBuf,
    max_bytes: Option<u64>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid spatial posting shard")
}

fn key(pages: &[TargetPage]) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(MAGIC);
    hash.update(super::super::sketches::PROFILE);
    hash.update(&(MAX_POSTINGS as u64).to_le_bytes());
    hash.update(&(KEY_COUNT as u64).to_le_bytes());
    for page in pages {
        hash.update(&page.page.key().to_bytes());
        hash.update(&(page.page.sample_count() as u64).to_le_bytes());
    }
    hash.finalize()
}

fn read(path: &Path, key: blake3::Hash, pages: &[TargetPage]) -> io::Result<Index> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if !(8 + 32 + KEY_COUNT + 32..=MAX_BYTES).contains(&bytes.len()) {
        return Err(invalid());
    }
    let (data, sum) = bytes.split_at(bytes.len() - 32);
    if &data[..8] != MAGIC || &data[8..40] != key.as_bytes() || blake3::hash(data).as_bytes() != sum
    {
        return Err(invalid());
    }
    let mut data = &data[40..];
    let mut index = Vec::with_capacity(KEY_COUNT);
    for _ in 0..KEY_COUNT {
        let mut count = [0];
        data.read_exact(&mut count)?;
        let count = count[0] as usize;
        if count > MAX_POSTINGS + 1 {
            return Err(invalid());
        }
        let mut bucket = Vec::with_capacity(count);
        for _ in 0..count {
            let mut item = [0; 2];
            data.read_exact(&mut item)?;
            let [p, i] = item;
            if pages
                .get(p as usize)
                .is_none_or(|page| i as usize >= page.page.sample_count())
                || bucket.last().is_some_and(|&prev| prev >= (p, i))
            {
                return Err(invalid());
            }
            bucket.push((p, i));
        }
        index.push(bucket);
    }
    if !data.is_empty() {
        return Err(invalid());
    }
    Ok(index)
}

fn write(path: &Path, key: blake3::Hash, pages: &[TargetPage], index: &Index) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut bytes = Vec::new();
    bytes.extend(MAGIC);
    bytes.extend(key.as_bytes());
    for bucket in index {
        bytes.push(bucket.len() as u8);
        for &(page, pos) in bucket {
            bytes.extend([page, pos]);
        }
    }
    let checksum = blake3::hash(&bytes);
    bytes.extend(checksum.as_bytes());
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            if read(path, key, pages)? == *index {
                Ok(())
            } else {
                Err(invalid())
            }
        }
        Err(error) => Err(error.error),
    }
}

// Count all direct regular files, including unrecognized and damaged files.
// A bounded writer refuses other entry types rather than claiming a quota
// over storage it cannot account for.
fn occupied(dir: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    for entry in fs::read_dir(dir)? {
        let metadata = fs::symlink_metadata(entry?.path())?;
        if !metadata.is_file() || redirected(&metadata) {
            return Err(io::Error::other("nonregular spatial posting cache entry"));
        }
        total = total.saturating_add(metadata.len());
    }
    Ok(total)
}

fn writer_lock(dir: &Path) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    directory(dir)?;
    let path = dir.join(".admission.lock");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() || redirected(&meta) => {
            return Err(io::Error::other("invalid posting admission lock"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

fn account_hit(index: &Index, report: &mut Shortlist, timings: &mut SearchTimings) {
    let stored = index.iter().map(Vec::len).sum();
    report.peak_stored_postings = report.peak_stored_postings.max(stored);
    report.suppressed_buckets += index
        .iter()
        .filter(|bucket| bucket.len() > MAX_POSTINGS)
        .count();
    timings.posting_cache_hits += 1;
}

impl PostingCache {
    pub fn open(root: &Path) -> Self {
        Self {
            dir: root.join("spatial-postings-v1"),
            max_bytes: None,
        }
    }

    /// Limit logical bytes of direct regular files in the posting namespace.
    /// A miss that would exceed this cap is built in memory but not stored.
    /// Existing entries remain readable; no files are evicted. Cooperating
    /// writers use the same lock, but older clients and external changes
    /// are outside the guarantee. All writers must use the same cap.
    pub fn bounded(root: &Path, max_bytes: u64) -> Self {
        Self {
            max_bytes: Some(max_bytes),
            ..Self::open(root)
        }
    }

    pub(super) fn get(
        &self,
        pages: &[TargetPage],
        report: &mut Shortlist,
        timings: &mut SearchTimings,
    ) -> io::Result<Index> {
        let key = key(pages);
        let path = self.dir.join(format!("{}.ucpi", key.to_hex()));
        directory(&self.dir)?;
        match read(&path, key, pages) {
            Ok(index) => {
                account_hit(&index, report, timings);
                return Ok(index);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // Serialize publication (including unbounded writers). Recheck
        // after acquiring the lock: another process may have published it.
        let _lock = writer_lock(&self.dir)?;
        match read(&path, key, pages) {
            Ok(index) => {
                account_hit(&index, report, timings);
                return Ok(index);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let index = build(pages, report);
        timings.posting_cache_misses += 1;
        let size = (8 + 32 + KEY_COUNT + 32 + 2 * index.iter().map(Vec::len).sum::<usize>()) as u64;
        if let Some(cap) = self.max_bytes
            && occupied(&self.dir)?.saturating_add(size) > cap
        {
            timings.posting_cache_skipped += 1;
            return Ok(index);
        }
        write(&path, key, pages, &index)?;
        timings.posting_cache_writes += 1;
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::{SpatialFrame, sketches::SketchPage};

    fn page(id: u64) -> TargetPage {
        let pixels = (0..1024).map(|i| ((i * 13 + id) % 251) as u8).collect();
        let frames = vec![SpatialFrame::new(32, 32, pixels).unwrap(); 5];
        TargetPage {
            file: id,
            page: SketchPage::extract(0.0, &frames).unwrap(),
        }
    }

    fn fetch(cache: &PostingCache, page: TargetPage) -> (Index, SearchTimings) {
        let mut report = Shortlist::default();
        let mut times = SearchTimings::default();
        let index = cache.get(&[page], &mut report, &mut times).unwrap();
        (index, times)
    }

    #[test]
    fn cap_skips_publication_but_preserves_index_and_existing_hits() {
        let root = tempfile::tempdir().unwrap();
        let cache = PostingCache::bounded(root.path(), 0);
        let (expected, times) = fetch(&cache, page(1));
        assert_eq!(times.posting_cache_skipped, 1);
        assert_eq!(times.posting_cache_writes, 0);
        assert_eq!(occupied(&cache.dir).unwrap(), 0);
        let size =
            (8 + 32 + KEY_COUNT + 32 + 2 * expected.iter().map(Vec::len).sum::<usize>()) as u64;
        let unrelated = cache.dir.join("keep.txt");
        fs::write(&unrelated, b"x").unwrap();
        let cache = PostingCache::bounded(root.path(), size);
        let (actual, times) = fetch(&cache, page(1));
        assert_eq!(actual, expected);
        assert_eq!(times.posting_cache_skipped, 1);
        let cache = PostingCache::bounded(root.path(), size + 1);
        let (actual, times) = fetch(&cache, page(1));
        assert_eq!(actual, expected);
        assert_eq!(times.posting_cache_writes, 1);
        assert_eq!(occupied(&cache.dir).unwrap(), size + 1);
        let cache = PostingCache::bounded(root.path(), 0);
        let (actual, times) = fetch(&cache, page(1));
        assert_eq!(actual, expected);
        assert_eq!(times.posting_cache_hits, 1);
        assert_eq!(fs::read(unrelated).unwrap(), b"x");
    }

    #[test]
    fn cooperating_writers_share_capacity_and_do_not_duplicate_publications() {
        let root = tempfile::tempdir().unwrap();
        let cache = PostingCache::bounded(root.path(), 0);
        let (index, _) = fetch(&cache, page(1));
        let size = (8 + 32 + KEY_COUNT + 32 + 2 * index.iter().map(Vec::len).sum::<usize>()) as u64;
        let cache = PostingCache::bounded(root.path(), size);
        let barrier = std::sync::Barrier::new(2);
        let run = || {
            barrier.wait();
            fetch(&cache, page(1)).1
        };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(run);
            let b = scope.spawn(run);
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!(a.posting_cache_writes + b.posting_cache_writes, 1);
        assert_eq!(a.posting_cache_hits + b.posting_cache_hits, 1);
        let (_, times) = fetch(&cache, page(2));
        assert_eq!(times.posting_cache_skipped, 1);
        assert_eq!(occupied(&cache.dir).unwrap(), size);
    }
}
