//! Media comes from native pickers or digest-admitted local scan jobs.
//! Imported report paths are never used as filesystem inputs. Historical
//! identities on admitted sources are checked before preview or playback.
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};
use uncopy_review::frame;

const MAX_JPEG: usize = 512 * 1024;
const MAX_ENTRIES: usize = 512;
const PROFILE: &[u8] = b"uncopy-gallery-512x288-jpeg-q3-n12-v1";
const CANCELLED: &str = "Preview cancelled.";
const CHANGED: &str = "The selected file changed. Choose it again.";

pub static GALLERY: LazyLock<Gallery> = LazyLock::new(Gallery::default);

#[derive(Default)]
pub struct Gallery {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    next: u32,
    files: HashMap<u32, Arc<Source>>,
    active: HashMap<String, Arc<AtomicBool>>,
}

#[derive(Serialize)]
pub struct Choice {
    pub id: u32,
    pub path: String,
    pub historical_identity: bool,
}

#[derive(Deserialize)]
pub struct HistoricalBinding {
    pub source_id: u32,
    pub blake3: String,
    pub size_bytes: u64,
}

struct Source {
    path: String,
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    unix_identity: (u64, u64, i64, i64),
    digest: OnceLock<blake3::Hash>,
    expected: Option<blake3::Hash>,
}

impl Source {
    fn open(path: &Path) -> Result<Self, String> {
        if !frame::local_source(path) {
            return Err("Choose a local media file.".into());
        }
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        if !frame::local_source(&path) {
            return Err("Resolved source must be a local media file.".into());
        }
        let meta = path.metadata().map_err(|e| e.to_string())?;
        Ok(Self {
            path: path
                .into_os_string()
                .into_string()
                .map_err(|_| "Unsupported source path.")?,
            len: meta.len(),
            modified: meta.modified().map_err(|e| e.to_string())?,
            created: meta.created().ok(),
            #[cfg(unix)]
            unix_identity: unix_identity(&meta),
            digest: OnceLock::new(),
            expected: None,
        })
    }

    fn check_metadata(&self, current: &fs::Metadata) -> Result<(), String> {
        #[cfg(unix)]
        if unix_identity(current) != self.unix_identity {
            return Err(CHANGED.into());
        }
        if !current.is_file()
            || current.len() != self.len
            || current.modified().ok() != Some(self.modified)
            || current.created().ok() != self.created
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        let path = Path::new(&self.path);
        let current = path.metadata().map_err(|_| CHANGED)?;
        self.check_metadata(&current)?;
        if path.canonicalize().as_deref().ok() != Some(path) {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    /// Check the *opened file handle*, not just the current pathname. This
    /// detects replacement between open and verification, including aliases
    /// on Windows where the standard metadata fields alone are insufficient.
    fn check_opened(&self, file: &File) -> Result<(), String> {
        self.check_metadata(&file.metadata().map_err(|_| CHANGED)?)?;
        let opened = same_file::Handle::from_file(file.try_clone().map_err(|_| CHANGED)?)
            .map_err(|_| CHANGED)?;
        let current = same_file::Handle::from_path(&self.path).map_err(|_| CHANGED)?;
        if opened != current {
            return Err(CHANGED.into());
        }
        self.check()
    }

    fn verify(&self, cancelled: &impl Fn() -> bool) -> Result<blake3::Hash, String> {
        self.check()?;
        let mut file = File::open(&self.path).map_err(|e| e.to_string())?;
        self.check_opened(&file)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0u8; 1024 * 1024];
        while !cancelled() {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                self.check_opened(&file)?;
                let hash = hasher.finalize();
                if self.expected.is_some_and(|expected| expected != hash) {
                    return Err("Source bytes differ from the original scan. Locate the original recording or rescan this file.".into());
                }
                if hasher.count() != self.len || *self.digest.get_or_init(|| hash) != hash {
                    return Err(CHANGED.into());
                }
                return Ok(hash);
            }
            hasher.update(&buf[..n]);
            if hasher.count() > self.len {
                return Err(CHANGED.into());
            }
        }
        Err(CANCELLED.into())
    }

    fn render(&self, root: &Path, cancelled: impl Fn() -> bool) -> Result<Vec<u8>, String> {
        let digest = self.verify(&cancelled)?;
        let key = cache_key(digest);
        if let Some(bytes) = cached(root, &key) {
            self.check()?;
            return Ok(bytes);
        }
        // Select a representative frame among the first twelve, including
        // short files. Downscale before buffering the selection window.
        let mut command = frame::input(&self.path, 0.0)?;
        command.args([
            "-frames:v", "1", "-vf",
            "scale=512:288:force_original_aspect_ratio=decrease:force_divisible_by=2,thumbnail=12,setsar=1",
            "-c:v", "mjpeg", "-threads", "1", "-q:v", "3", "-f", "image2pipe",
        ]);
        let data = frame::capture_cancellable(command, MAX_JPEG, false, &cancelled)?;
        self.verify(&cancelled)?;
        if !is_jpeg(&data) {
            return Err("Incomplete thumbnail.".into());
        }
        // Cache storage is optional. Never replace existing or corrupt entries.
        let _ = store(root, &key, &data);
        Ok(data)
    }
}

#[cfg(unix)]
fn unix_identity(meta: &fs::Metadata) -> (u64, u64, i64, i64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

#[cfg(windows)]
fn local_disk(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    use std::path::{Component, Prefix};
    matches!(
        path.components().next(),
        Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

#[cfg(not(windows))]
fn local_disk(path: &Path) -> bool {
    path.is_absolute()
}

fn cache_key(digest: blake3::Hash) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(PROFILE).update(digest.as_bytes());
    hasher.finalize().to_hex().to_string()
}

fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9])
}

fn checksum(key: &str, data: &[u8]) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(key.as_bytes()).update(data);
    hash.finalize()
}

fn cached(root: &Path, key: &str) -> Option<Vec<u8>> {
    let path = root.join(format!("{key}.ucth"));
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > (MAX_JPEG + 32) as u64 {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut expected = [0; 32];
    file.read_exact(&mut expected).ok()?;
    let mut data = Vec::new();
    file.take(MAX_JPEG as u64 + 1).read_to_end(&mut data).ok()?;
    (data.len() <= MAX_JPEG && is_jpeg(&data) && checksum(key, &data).as_bytes() == &expected)
        .then_some(data)
}

fn store(root: &Path, key: &str, data: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    let guard = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("writer.lock"))?;
    guard.try_lock().map_err(std::io::Error::from)?;
    if fs::read_dir(root)?
        .filter_map(Result::ok)
        .filter(|f| f.path().extension().is_some_and(|ext| ext == "ucth"))
        .take(MAX_ENTRIES)
        .count()
        >= MAX_ENTRIES
    {
        return Ok(());
    }
    let mut temp = tempfile::NamedTempFile::new_in(root)?;
    temp.write_all(checksum(key, data).as_bytes())?;
    temp.write_all(data)?;
    temp.persist_noclobber(root.join(format!("{key}.ucth")))?;
    Ok(())
}

impl Gallery {
    pub fn register(&self, paths: Vec<PathBuf>) -> Result<Vec<Choice>, String> {
        let sources = paths
            .into_iter()
            .map(|p| Source::open(&p))
            .collect::<Result<Vec<_>, _>>()?;
        self.register_sources(sources)
    }

    /// The caller must pass the digest-validated report of an admitted
    /// app-owned scan job and its original native-picker roots.
    pub fn register_scan(
        &self,
        roots: &[PathBuf],
        report: &uncopy_review::model::Evidence,
    ) -> Result<Vec<Choice>, String> {
        let roots: Vec<_> = roots
            .iter()
            .filter(|root| local_disk(root))
            .filter_map(|root| root.canonicalize().ok())
            .filter(|root| local_disk(root))
            .collect();
        let in_scope = |path: &Path| {
            roots
                .iter()
                .any(|root| path == root || (root.is_dir() && path.starts_with(root)))
        };
        let mut sources = Vec::new();
        for path in report.videos.keys() {
            let path = Path::new(path);
            // Reject nonlocal and out-of-scope paths before any filesystem
            // operation on the reported source. Reject moved/repointed links.
            if !local_disk(path) || !in_scope(path) {
                continue;
            }
            let Ok(mut source) = Source::open(path) else {
                continue;
            };
            let canonical = Path::new(&source.path);
            if canonical != path || !in_scope(canonical) {
                continue;
            }
            if let Some(expected) = report.source_blake3.get(&source.path) {
                source.expected =
                    Some(blake3::Hash::from_hex(expected).map_err(|e| e.to_string())?);
            }
            sources.push(source);
        }
        self.register_sources(sources)
    }

    fn register_sources(&self, sources: Vec<Source>) -> Result<Vec<Choice>, String> {
        let mut state = self.state.lock().map_err(|_| "Gallery unavailable")?;
        let count = u32::try_from(sources.len()).map_err(|_| "Too many selections")?;
        state.next.checked_add(count).ok_or("Too many selections")?;
        let mut choices = Vec::new();
        for source in sources {
            let id = state.next.checked_add(1).ok_or("Too many selections")?;
            state.next = id;
            choices.push(Choice {
                id,
                path: source.path.clone(),
                historical_identity: source.expected.is_some(),
            });
            state.files.insert(id, Arc::new(source));
        }
        Ok(choices)
    }

    /// Bind already picker-admitted IDs to reported historical content.
    /// Verify every replacement before publishing any of them, so an incorrect
    /// relocation cannot discard a user's earlier working recording. Hashing
    /// runs outside the registry lock; revocation/rebinding during the hash
    /// invalidates the batch.
    pub fn constrain_historical(&self, identities: &[(u32, String)]) -> Result<(), String> {
        let replacements = {
            let state = self.state.lock().map_err(|_| "Gallery unavailable")?;
            let mut replacements = Vec::new();
            let mut seen = HashSet::new();
            for (id, digest) in identities {
                if !seen.insert(*id) {
                    return Err("Duplicate source identity.".into());
                }
                let expected = blake3::Hash::from_hex(digest).map_err(|e| e.to_string())?;
                let source = state.files.get(id).ok_or("Choose this local file first.")?;
                if source.expected.is_some_and(|hash| hash != expected)
                    || source.digest.get().is_some_and(|hash| *hash != expected)
                {
                    return Err("Conflicting historical source identity.".into());
                }
                replacements.push((
                    *id,
                    source.clone(),
                    Arc::new(Source {
                        path: source.path.clone(),
                        len: source.len,
                        modified: source.modified,
                        created: source.created,
                        #[cfg(unix)]
                        unix_identity: source.unix_identity,
                        digest: source.digest.clone(),
                        expected: Some(expected),
                    }),
                ));
            }
            replacements
        };
        for (_, _, source) in &replacements {
            source.verify(&|| false)?;
        }
        let mut state = self.state.lock().map_err(|_| "Gallery unavailable")?;
        for (id, previous, source) in &replacements {
            if !state
                .files
                .get(id)
                .is_some_and(|current| Arc::ptr_eq(current, previous))
            {
                return Err(CHANGED.into());
            }
            source.check()?;
        }
        for (id, _, source) in replacements {
            state.files.insert(id, source);
        }
        Ok(())
    }

    pub fn forget(&self, ids: &[u32]) {
        if let Ok(mut state) = self.state.lock() {
            for id in ids {
                state.files.remove(id);
            }
        }
    }

    fn source(&self, id: u32) -> Result<Arc<Source>, String> {
        self.state
            .lock()
            .map_err(|_| "Gallery unavailable")?
            .files
            .get(&id)
            .cloned()
            .ok_or_else(|| "Choose this local file first.".into())
    }

    /// Admit a pair-report recording only after the picker and a successful
    /// historical byte check. No ID is allocated for a failed verification.
    pub fn register_pair(&self, path: &Path, digest: &str, len: u64) -> Result<Choice, String> {
        let mut source = Source::open(path)?;
        if source.len != len {
            return Err("Selected file size does not match the report.".into());
        }
        source.expected = Some(blake3::Hash::from_hex(digest).map_err(|e| e.to_string())?);
        source.verify(&|| false)?;
        self.register_sources(vec![source])?
            .pop()
            .ok_or_else(|| "No selected source.".into())
    }

    pub fn revalidate_pair_sources(
        &self,
        bindings: [&HistoricalBinding; 2],
    ) -> Result<[String; 2], String> {
        let ids = bindings.map(|binding| binding.source_id);
        let sources = [self.source(ids[0])?, self.source(ids[1])?];
        for (binding, source) in bindings.into_iter().zip(&sources) {
            let expected = blake3::Hash::from_hex(&binding.blake3).map_err(|e| e.to_string())?;
            if source.expected != Some(expected) || source.len != binding.size_bytes {
                return Err("Selected source identity does not match this report.".into());
            }
        }
        self.playback_sources(ids, sources)
    }

    fn ensure_current(&self, id: u32, source: &Arc<Source>) -> Result<(), String> {
        if !Arc::ptr_eq(&self.source(id)?, source) {
            return Err(CHANGED.into());
        }
        source.check()
    }

    /// The media IPC surface accepts only an admitted, already verified ID.
    /// Check the selected file's identity/metadata before and after each
    /// bounded decode; discard results after unlinking or file replacement.
    /// This does not rehash the entire recording for every video frame.
    pub fn use_verified<T>(
        &self,
        id: u32,
        work: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<T, String> {
        let source = self.source(id)?;
        if source.digest.get().is_none() {
            return Err("Verify the selected recording before playback.".into());
        }
        self.ensure_current(id, &source)?;
        let result = work(&source.path);
        self.ensure_current(id, &source)?;
        result
    }

    pub fn playback(&self, ids: [u32; 2]) -> Result<[String; 2], String> {
        self.playback_sources(ids, [self.source(ids[0])?, self.source(ids[1])?])
    }

    fn playback_sources(
        &self,
        ids: [u32; 2],
        [a, b]: [Arc<Source>; 2],
    ) -> Result<[String; 2], String> {
        if a.path == b.path || same_file::is_same_file(&a.path, &b.path).map_err(|_| CHANGED)? {
            return Err("Choose two distinct source recordings, not two paths to one file.".into());
        }
        a.verify(&|| false)?;
        b.verify(&|| false)?;
        self.ensure_current(ids[0], &a)?;
        self.ensure_current(ids[1], &b)?;
        // Recheck identity after both full reads, in case the second was slow.
        if same_file::is_same_file(&a.path, &b.path).map_err(|_| CHANGED)? {
            return Err(CHANGED.into());
        }
        Ok([a.path.clone(), b.path.clone()])
    }

    pub fn thumbnail(&self, id: u32, job: String, root: &Path) -> Result<Vec<u8>, String> {
        let file = self.source(id)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut state = self.state.lock().map_err(|_| "Gallery unavailable")?;
            if state.active.len() >= 2 || state.active.contains_key(&job) {
                return Err("Gallery busy. Retry this preview.".into());
            }
            state.active.insert(job.clone(), cancelled.clone());
        }
        let result = file.render(root, || cancelled.load(Ordering::Relaxed));
        self.state
            .lock()
            .map_err(|_| "Gallery unavailable")?
            .active
            .remove(&job);
        if cancelled.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        self.ensure_current(id, &file)?;
        result
    }

    pub fn cancel(&self, job: &str) {
        if let Ok(state) = self.state.lock()
            && let Some(flag) = state.active.get(job)
        {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_decode_requires_verified_live_handles_and_discards_changed_results() {
        let gallery = Gallery::default();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mp4");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        assert!(gallery.use_verified(999, |_| Ok(())).is_err());
        let choices = gallery.register(vec![a.clone(), b.clone()]).unwrap();
        let ids = [choices[0].id, choices[1].id];
        assert!(gallery.use_verified(ids[0], |_| Ok(())).is_err());
        gallery.playback(ids).unwrap();
        assert_eq!(
            gallery
                .use_verified(ids[0], |p| fs::read(p).map_err(|e| e.to_string()))
                .unwrap(),
            b"first"
        );
        assert!(
            gallery
                .use_verified(ids[0], |_| {
                    fs::write(&a, b"new first").unwrap();
                    Ok(())
                })
                .is_err()
        );
        assert!(gallery.use_verified(ids[0], |_| Ok(())).is_err());
        assert!(
            gallery
                .use_verified(ids[1], |_| {
                    gallery.forget(&[ids[1]]);
                    Ok(())
                })
                .is_err()
        );
        assert!(gallery.use_verified(ids[1], |_| Ok(())).is_err());
    }

    #[test]
    fn pair_selection_allocates_verified_id_only_for_matching_bytes() {
        let gallery = Gallery::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chosen.mp4");
        fs::write(&path, b"expected").unwrap();
        let digest = blake3::hash(b"expected").to_hex().to_string();
        assert!(gallery.register_pair(&path, &digest, 3).is_err());
        assert!(gallery.register_pair(&path, &"f".repeat(64), 8).is_err());
        let selected = gallery.register_pair(&path, &digest, 8).unwrap();
        assert_eq!(selected.id, 1);
        assert!(selected.historical_identity);
        let other_path = dir.path().join("other.mp4");
        fs::write(&other_path, b"expected").unwrap();
        let other = gallery.register_pair(&other_path, &digest, 8).unwrap();
        let binding = |id, blake3: String| HistoricalBinding {
            source_id: id,
            blake3,
            size_bytes: 8,
        };
        let first = binding(selected.id, digest.clone());
        let second = binding(other.id, digest.clone());
        assert!(gallery.revalidate_pair_sources([&first, &second]).is_ok());
        assert!(
            gallery
                .revalidate_pair_sources([&first, &binding(other.id, "f".repeat(64))])
                .is_err()
        );
        let alias_path = dir.path().join("alias.mp4");
        fs::hard_link(&path, &alias_path).unwrap();
        // Linking changes Unix ctime of the originally selected file. Re-admit
        // both picker results to test physical alias refusal independently.
        let original = gallery.register_pair(&path, &digest, 8).unwrap();
        let alias = gallery.register_pair(&alias_path, &digest, 8).unwrap();
        assert!(
            gallery
                .revalidate_pair_sources([
                    &binding(original.id, digest.clone()),
                    &binding(alias.id, digest.clone())
                ])
                .unwrap_err()
                .contains("one file")
        );
        assert!(gallery.use_verified(original.id, |_| Ok(())).is_ok());
        fs::write(&path, b"changed!").unwrap();
        assert!(gallery.use_verified(original.id, |_| Ok(())).is_err());
    }

    #[test]
    fn opened_handle_must_identify_the_selected_path_not_identical_bytes_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("selected-a.mp4");
        let b = dir.path().join("selected-b.mp4");
        fs::write(&a, b"identical").unwrap();
        fs::write(&b, b"identical").unwrap();
        let source = Source::open(&a).unwrap();
        assert!(source.check_opened(&File::open(&a).unwrap()).is_ok());
        assert!(source.check_opened(&File::open(&b).unwrap()).is_err());
    }

    #[test]
    fn two_hardlinks_are_not_two_distinct_playback_sources() {
        let gallery = Gallery::default();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("first.mp4");
        let b = dir.path().join("alias.mp4");
        fs::write(&a, b"same object").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let chosen = gallery.register(vec![a, b]).unwrap();
        let ids = [chosen[0].id, chosen[1].id];
        assert!(gallery.playback(ids).unwrap_err().contains("one file"));
    }

    #[test]
    fn only_explicit_local_selections_survive_until_revoked_or_changed() {
        let gallery = Gallery::default();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp4");
        let b = dir.path().join("b.mp4");
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"two").unwrap();
        assert!(gallery.thumbnail(1, "job".into(), dir.path()).is_err());
        assert!(gallery.register(vec![dir.path().to_owned()]).is_err());
        let choices = gallery.register(vec![a.clone(), b.clone()]).unwrap();
        let ids = [choices[0].id, choices[1].id];
        assert!(gallery.playback(ids).is_ok());
        assert!(gallery.playback([ids[0]; 2]).is_err());
        fs::write(&a, b"replacement").unwrap();
        assert!(gallery.playback(ids).is_err());
        gallery.forget(&ids);
        assert!(gallery.source(ids[1]).is_err());
    }

    #[test]
    fn admitted_scan_links_only_in_scope_and_checks_historical_hash() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("selected");
        fs::create_dir(&inside).unwrap();
        let a = inside.join("a.mp4");
        let b = dir.path().join("outside.mp4");
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"outside").unwrap();
        let a = a.canonicalize().unwrap().to_str().unwrap().to_owned();
        let b = b.canonicalize().unwrap().to_str().unwrap().to_owned();
        let value = serde_json::json!({
            "schema_version": 1, "visual_evidence_only": true,
            "paths_may_be_lossy": false, "uncopy_version": "test", "sampling_hz": 8,
            "videos": [
                {"path":a,"duration_seconds":1.0,"source_blake3":blake3::hash(b"one").to_hex().to_string()},
                {"path":b,"duration_seconds":1.0}
            ],
            "matches": [], "partial_videos": [], "issues": [], "suppressed_lookups": 0
        });
        let bytes = serde_json::to_vec(&value).unwrap();
        let report = uncopy_review::model::load_reader(&bytes[..]).unwrap();
        let gallery = Gallery::default();
        let choices = gallery
            .register_scan(std::slice::from_ref(&inside), &report)
            .unwrap();
        assert_eq!(choices.len(), 1);
        assert!(choices[0].historical_identity);
        assert_eq!(choices[0].path, a);
        assert!(
            gallery
                .source(choices[0].id)
                .unwrap()
                .verify(&|| false)
                .is_ok()
        );
        fs::write(&a, b"replacement").unwrap();
        let choices = gallery.register_scan(&[inside], &report).unwrap();
        assert_eq!(choices.len(), 1);
        assert!(
            gallery
                .source(choices[0].id)
                .unwrap()
                .verify(&|| false)
                .is_err()
        );
    }

    #[test]
    fn picker_admitted_identity_is_atomic_and_enforced_for_previews_and_playback() {
        let gallery = Gallery::default();
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("moved-a.mp4");
        let b = dir.path().join("wrong-b.mp4");
        fs::write(&a, b"one").unwrap();
        fs::write(&b, b"wrong bytes").unwrap();
        let choices = gallery.register(vec![a, b]).unwrap();
        let ids = [choices[0].id, choices[1].id];
        let expected_a = blake3::hash(b"one").to_hex().to_string();
        let expected_b = blake3::hash(b"original b").to_hex().to_string();
        assert!(
            gallery
                .constrain_historical(&[
                    (ids[0], expected_a.clone()),
                    (u32::MAX, expected_b.clone())
                ])
                .is_err()
        );
        assert!(gallery.source(ids[0]).unwrap().expected.is_none());
        assert!(
            gallery
                .constrain_historical(&[
                    (ids[0], expected_a.clone()),
                    (ids[1], "invalid hash".into())
                ])
                .is_err()
        );
        assert!(gallery.source(ids[0]).unwrap().expected.is_none());
        let before = gallery.source(ids[0]).unwrap();
        assert!(
            gallery
                .constrain_historical(&[(ids[0], expected_a.clone()), (ids[1], expected_b)])
                .unwrap_err()
                .contains("Source bytes differ")
        );
        // Correct first selection must not be published if the second fails.
        assert!(Arc::ptr_eq(&before, &gallery.source(ids[0]).unwrap()));
        assert!(gallery.source(ids[0]).unwrap().expected.is_none());
        assert!(gallery.source(ids[0]).unwrap().digest.get().is_none());
        assert!(gallery.source(ids[1]).unwrap().expected.is_none());
        gallery
            .constrain_historical(&[
                (ids[0], expected_a.clone()),
                (ids[1], blake3::hash(b"wrong bytes").to_hex().to_string()),
            ])
            .unwrap();
        assert!(gallery.source(ids[0]).unwrap().digest.get().is_some());
        assert!(gallery.playback(ids).is_ok());
        assert!(
            gallery
                .constrain_historical(&[(ids[0], blake3::hash(b"other").to_hex().to_string())])
                .is_err()
        );
        assert!(gallery.source(ids[0]).unwrap().verify(&|| false).is_ok());
        gallery.forget(&ids);
        assert!(
            gallery
                .constrain_historical(&[(ids[0], expected_a)])
                .is_err()
        );
    }

    #[test]
    fn cached_data_is_content_bound_and_corruption_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let key = cache_key(blake3::hash(b"one"));
        let other = cache_key(blake3::hash(b"two"));
        let data = [255, 216, 1, 2, 255, 217];
        store(dir.path(), &key, &data).unwrap();
        assert_eq!(cached(dir.path(), &key).unwrap(), data);
        let file = dir.path().join(format!("{key}.ucth"));
        fs::copy(&file, dir.path().join(format!("{other}.ucth"))).unwrap();
        assert!(cached(dir.path(), &other).is_none());
        fs::write(&file, b"broken").unwrap();
        assert!(cached(dir.path(), &key).is_none());
        assert!(store(dir.path(), &key, &data).is_err());
        assert_eq!(fs::read(file).unwrap(), b"broken");
    }

    #[test]
    fn cancelled_work_stops_before_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fixture");
        fs::write(&file, b"test").unwrap();
        let source = Source::open(&file).unwrap();
        assert_eq!(source.render(dir.path(), || true).unwrap_err(), CANCELLED);
    }

    #[test]
    #[ignore = "requires FFmpeg"]
    fn generated_gallery_preview_is_reused_after_relocation() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("portrait.mp4");
        assert!(
            std::process::Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=128x192:rate=8:duration=1",
                    "-c:v",
                    "mpeg4"
                ])
                .arg(&file)
                .status()
                .unwrap()
                .success()
        );
        let source = Source::open(&file).unwrap();
        let cache = dir.path().join("cache");
        let first = source.render(&cache, || false).unwrap();
        assert!(is_jpeg(&first));
        let moved = dir.path().join("moved.mp4");
        fs::rename(&file, &moved).unwrap();
        assert!(source.check().is_err());
        let relocated = Source::open(&moved).unwrap();
        let key = cache_key(relocated.verify(&|| false).unwrap());
        assert_eq!(cached(&cache, &key).unwrap(), first);
        assert_eq!(relocated.render(&cache, || false).unwrap(), first);
    }
}
