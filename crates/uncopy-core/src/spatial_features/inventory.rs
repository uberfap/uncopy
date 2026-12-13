//! Strict, immutable source-to-page inventory for explicit scheduled windows.
//! An inventory hit skips scheduled raster loading, not source validation.
use super::{
    cache::{CachedSpatialWindow, ScheduledSpatialCache, ScheduledWindow, SourceDigest},
    sketches::{self, PageKey, SketchPage},
};
use crate::excerpts::{ContentIdentity, content_identity};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAGIC: &[u8; 8] = b"UNCPSI01";
const PAGE_SIZE: usize = 256;

/// A complete, validated page list for one source window. No match verdict.
#[derive(Debug)]
pub struct InventoryEntry {
    pub source: SourceDigest,
    pub pages: Vec<PageKey>,
    pub hit: bool,
    pub sketch_hits: usize,
    pub frames_decoded: usize,
    /// Full source bytes hashed during preparation, excluding later native work.
    pub source_bytes_hashed: u64,
}

/// Content-addressed records do not store source paths. Renames and duplicate
/// content can share records; every caller still supplies and validates its source.
/// The cache directory must be private and trusted.
pub struct SpatialInventory {
    root: PathBuf,
    cache: ScheduledSpatialCache,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid spatial inventory record",
    )
}

fn ranges(grid: ScheduledWindow, query_count: usize) -> io::Result<Vec<Range<usize>>> {
    if !(5..=32).contains(&query_count) || grid.count < query_count {
        return Err(io::Error::other("invalid inventory query length"));
    }
    let mut result = Vec::new();
    let mut start = 0;
    while start + query_count <= grid.count {
        let end = (start + PAGE_SIZE).min(grid.count);
        result.push(start..end);
        start = end - query_count + 1;
    }
    Ok(result)
}

fn key(
    cache: &ScheduledSpatialCache,
    grid: ScheduledWindow,
    source: SourceDigest,
    query_count: usize,
) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(MAGIC);
    hash.update(sketches::PROFILE);
    hash.update(cache.window_key(grid, source).as_bytes());
    hash.update(&(query_count as u64).to_le_bytes());
    hash.finalize()
}

fn location(root: &Path, key: blake3::Hash) -> PathBuf {
    root.join("spatial-inventory-v1")
        .join(format!("{}.ucsi", key.to_hex()))
}

fn read_record(path: &Path, key: blake3::Hash, count: usize) -> io::Result<Vec<PageKey>> {
    // The expected page count comes from the already bounded schedule, never
    // from an untrusted on-disk length or allocation request.
    let size = 8 + 32 + 32 * count + 32;
    let mut bytes = Vec::new();
    File::open(path)?
        .take(size as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() != size
        || &bytes[..8] != MAGIC
        || &bytes[8..40] != key.as_bytes()
        || &bytes[size - 32..] != blake3::hash(&bytes[..size - 32]).as_bytes()
    {
        return Err(invalid());
    }
    Ok(bytes[40..size - 32]
        .as_chunks::<32>()
        .0
        .iter()
        .map(|&part| PageKey::from_bytes(part))
        .collect())
}

fn write_record(path: &Path, key: blake3::Hash, pages: &[PageKey]) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut bytes = Vec::new();
    bytes.extend(MAGIC);
    bytes.extend(key.as_bytes());
    for page in pages {
        bytes.extend(page.to_bytes());
    }
    let checksum = blake3::hash(&bytes);
    bytes.extend(checksum.as_bytes());
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    match temp.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            if read_record(path, key, pages.len())? == pages {
                Ok(())
            } else {
                Err(invalid())
            }
        }
        Err(error) => Err(error.error),
    }
}

fn check_page(page: &SketchPage, grid: ScheduledWindow, range: &Range<usize>) -> io::Result<()> {
    if page.origin_seconds() != grid.start + range.start as f64 * 0.25
        || page.sample_count() != range.len()
    {
        return Err(invalid());
    }
    Ok(())
}

impl SpatialInventory {
    pub fn open(root: &Path) -> io::Result<Self> {
        Ok(Self {
            root: root.to_path_buf(),
            cache: ScheduledSpatialCache::open(root)?,
        })
    }

    /// Strictly validate the supplied file and obtain all pages for this
    /// schedule. A missing record may be built; damaged records or missing
    /// referenced pages are errors, never silently accepted or overwritten.
    pub fn prepare(
        &self,
        path: &Path,
        grid: ScheduledWindow,
        query_count: usize,
    ) -> io::Result<InventoryEntry> {
        self.prepare_with(path, grid, query_count, |source, hashing| {
            self.cache.get_grid_identified(path, grid, source, hashing)
        })
    }

    /// Reuse one page layout for all query lengths from 5 to 32 samples.
    /// Search these pages with `library::shortlist_fixed`.
    pub fn prepare_fixed(&self, path: &Path, grid: ScheduledWindow) -> io::Result<InventoryEntry> {
        self.prepare(path, grid, grid.count.min(32))
    }

    /// Persist only sketches and the inventory on a miss, not source rasters.
    /// Both modes share the same inventory identity and seek schedule.
    /// A missing inventory must decode again rather than reuse raster entries.
    pub fn prepare_fixed_sketch_only(
        &self,
        path: &Path,
        grid: ScheduledWindow,
    ) -> io::Result<InventoryEntry> {
        self.prepare_with(path, grid, grid.count.min(32), |source, hashing| {
            ScheduledSpatialCache::decode_grid_identified(path, grid, source, hashing)
        })
    }

    fn prepare_with(
        &self,
        path: &Path,
        grid: ScheduledWindow,
        query_count: usize,
        load: impl FnOnce(ContentIdentity, Duration) -> io::Result<CachedSpatialWindow>,
    ) -> io::Result<InventoryEntry> {
        let ranges = ranges(grid, query_count)?;
        if !path.metadata()?.is_file() {
            return Err(io::Error::other("expected regular spatial source"));
        }
        let started = Instant::now();
        let identity = content_identity(path)?;
        let hashing = started.elapsed();
        let source = SourceDigest(identity.hash_key());
        let hash = key(&self.cache, grid, source, query_count);
        let record = location(&self.root, hash);
        match read_record(&record, hash, ranges.len()) {
            Ok(pages) => {
                for (&page, range) in pages.iter().zip(&ranges) {
                    check_page(&SketchPage::load(&self.root, page)?, grid, range)?;
                }
                identity.check(path)?;
                return Ok(InventoryEntry {
                    source,
                    sketch_hits: pages.len(),
                    pages,
                    hit: true,
                    frames_decoded: 0,
                    source_bytes_hashed: identity.byte_len(),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }

        let data = load(identity, hashing)?;
        if data.source != source || data.frames.len() != grid.count {
            return Err(io::Error::other(
                "spatial inventory source or extent changed",
            ));
        }
        identity.check(path)?;
        let mut pages = Vec::with_capacity(ranges.len());
        let mut sketch_hits = 0;
        for range in &ranges {
            let origin = grid.start + range.start as f64 * 0.25;
            let frames = &data.frames[range.clone()];
            let page_key = SketchPage::identify(origin, frames)?;
            let page = match SketchPage::load(&self.root, page_key) {
                Ok(page) => {
                    sketch_hits += 1;
                    page
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let page = SketchPage::extract(origin, frames)?;
                    page.save(&self.root)?;
                    page
                }
                Err(error) => return Err(error),
            };
            check_page(&page, grid, range)?;
            pages.push(page_key);
        }
        identity.check(path)?;
        write_record(&record, hash, &pages)?;
        identity.check(path)?;
        Ok(InventoryEntry {
            source,
            pages,
            hit: false,
            sketch_hits,
            frames_decoded: data.frames_decoded,
            source_bytes_hashed: data.source_bytes_hashed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::SpatialFrame;

    fn store(root: &Path, decoder: &[u8]) -> SpatialInventory {
        SpatialInventory {
            root: root.to_path_buf(),
            cache: ScheduledSpatialCache::test_with_decoder(root, blake3::hash(decoder)),
        }
    }

    fn fake(path: &Path, count: usize, value: u8) -> io::Result<CachedSpatialWindow> {
        let identity = content_identity(path)?;
        Ok(CachedSpatialWindow {
            source: SourceDigest(identity.hash_key()),
            frames: vec![SpatialFrame::new(8, 8, vec![value; 64])?; count],
            hit: false,
            entries_read: 0,
            entries_decoded: 1,
            frames_decoded: count,
            source_bytes_hashed: identity.byte_len(),
            timings: Default::default(),
        })
    }

    #[test]
    fn complete_ranges_cover_each_eligible_start_once() {
        let grid = ScheduledWindow::new(0.125, 8192, 64, 16).unwrap();
        for query in 5..=32 {
            let ranges = ranges(grid, query).unwrap();
            assert!(ranges.len() <= 37);
            let starts: Vec<_> = ranges
                .iter()
                .flat_map(|r| r.start..=r.end - query)
                .collect();
            assert_eq!(starts, (0..=8192 - query).collect::<Vec<_>>());
        }
        assert!(ranges(grid, 4).is_err());
        assert!(ranges(grid, 33).is_err());
    }

    #[test]
    fn restart_rename_duplicate_and_invalidation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("cache");
        let path = dir.path().join("source");
        fs::write(&path, b"source A").unwrap();
        let grid = ScheduledWindow::new(0.125, 260, 64, 16).unwrap();
        let inventory = store(&root, b"decoder A");
        let cold = inventory
            .prepare_with(&path, grid, 20, |_, _| fake(&path, 260, 7))
            .unwrap();
        assert!(!cold.hit);
        assert_eq!(cold.pages.len(), 2);
        drop(inventory);
        let inventory = store(&root, b"decoder A");
        let warm = inventory
            .prepare_with(&path, grid, 20, |_, _| panic!("warm raster load"))
            .unwrap();
        assert!(warm.hit);
        assert_eq!(warm.pages, cold.pages);
        assert_eq!(warm.source_bytes_hashed, 8);
        let renamed = dir.path().join("renamed");
        fs::rename(&path, &renamed).unwrap();
        fs::copy(&renamed, &path).unwrap();
        for source in [&path, &renamed] {
            let entry = inventory
                .prepare_with(source, grid, 20, |_, _| panic!("duplicate raster load"))
                .unwrap();
            assert_eq!(entry.pages, cold.pages);
        }
        let other = store(&root, b"decoder B");
        assert!(
            !other
                .prepare_with(&path, grid, 20, |_, _| fake(&path, 260, 7))
                .unwrap()
                .hit
        );
        assert!(
            !inventory
                .prepare_with(&path, grid, 21, |_, _| fake(&path, 260, 7))
                .unwrap()
                .hit
        );
        fs::write(&path, b"source B").unwrap();
        let changed = inventory
            .prepare_with(&path, grid, 20, |_, _| fake(&path, 260, 8))
            .unwrap();
        assert!(!changed.hit);
        assert_ne!(changed.source, cold.source);
        assert_ne!(changed.pages, cold.pages);
        fs::remove_file(&path).unwrap();
        assert!(
            inventory
                .prepare_with(&path, grid, 20, |_, _| panic!("missing source"))
                .is_err()
        );
    }

    #[test]
    fn incomplete_corrupt_and_missing_pages_are_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"source").unwrap();
        let inventory = store(dir.path(), b"decoder");
        let grid = ScheduledWindow::new(0.0, 5, 64, 16).unwrap();
        assert!(
            inventory
                .prepare_with(&path, grid, 5, |_, _| fake(&path, 4, 7))
                .is_err()
        );
        let entry = inventory
            .prepare_with(&path, grid, 5, |_, _| fake(&path, 5, 7))
            .unwrap();
        let hash = key(&inventory.cache, grid, entry.source, 5);
        let record = location(dir.path(), hash);
        let original = fs::read(&record).unwrap();
        fs::write(&record, &original[..original.len() - 1]).unwrap();
        assert!(
            inventory
                .prepare_with(&path, grid, 5, |_, _| panic!("corrupt record"))
                .is_err()
        );
        assert_eq!(fs::read(&record).unwrap(), original[..original.len() - 1]);
        fs::write(&record, original).unwrap();
        fs::remove_dir_all(dir.path().join("spatial-sketches-v1")).unwrap();
        assert!(
            inventory
                .prepare_with(&path, grid, 5, |_, _| panic!("missing page"))
                .is_err()
        );
    }

    #[test]
    fn changed_source_during_preparation_cannot_publish_inventory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"source").unwrap();
        let inventory = store(dir.path(), b"decoder");
        let grid = ScheduledWindow::new(0.0, 5, 64, 16).unwrap();
        let old = SourceDigest(content_identity(&path).unwrap().hash_key());
        assert!(
            inventory
                .prepare_with(&path, grid, 5, |_, _| {
                    let data = fake(&path, 5, 7)?;
                    fs::write(&path, b"changed source")?;
                    Ok(data)
                })
                .is_err()
        );
        assert!(!location(dir.path(), key(&inventory.cache, grid, old, 5)).exists());
    }

    #[test]
    fn concurrent_publishers_agree_on_complete_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"source").unwrap();
        let inventory = store(dir.path(), b"decoder");
        let grid = ScheduledWindow::new(0.0, 5, 64, 16).unwrap();
        let barrier = std::sync::Barrier::new(2);
        let prepare = || {
            inventory
                .prepare_with(&path, grid, 5, |_, _| {
                    barrier.wait();
                    fake(&path, 5, 7)
                })
                .unwrap()
        };
        let (a, b) = std::thread::scope(|scope| {
            let first = scope.spawn(prepare);
            let second = scope.spawn(prepare);
            (first.join().unwrap(), second.join().unwrap())
        });
        assert!(!a.hit);
        assert!(!b.hit);
        assert_eq!(a.pages, b.pages);
        let warm = inventory
            .prepare_with(&path, grid, 5, |_, _| panic!("warm raster load"))
            .unwrap();
        assert_eq!(warm.pages, a.pages);
    }

    #[test]
    fn fixed_inventory_layout_covers_every_supported_query() {
        let grid = ScheduledWindow::new(0.0, 8192, 64, 64).unwrap();
        let fixed = ranges(grid, 32).unwrap();
        for n in 5..=32 {
            let starts: Vec<_> = fixed
                .iter()
                .enumerate()
                .flat_map(|(i, r)| {
                    let end = if i + 1 == fixed.len() {
                        r.end - n + 1
                    } else {
                        r.end - 31
                    };
                    r.start..end
                })
                .collect();
            assert_eq!(starts, (0..=8192 - n).collect::<Vec<_>>());
        }
    }
}
