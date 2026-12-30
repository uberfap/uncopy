//! Local, portable report sessions. No source media or evidence is modified.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

const MAX_SESSION_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RECOVERY_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_SAFE_REVISION: u64 = (1u64 << 53) - 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct Stored {
    pub revision: u64,
    pub data: Value,
}

pub struct HashReader<R> {
    inner: R,
    hash: Sha256,
    evidence_hash: blake3::Hasher,
}

impl<R> HashReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            hash: Sha256::new(),
            evidence_hash: blake3::Hasher::new(),
        }
    }

    pub fn finish(self) -> (String, String) {
        (
            self.hash
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
            self.evidence_hash.finalize().to_hex().to_string(),
        )
    }
}

impl<R: Read> Read for HashReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        self.evidence_hash.update(&buf[..n]);
        Ok(n)
    }
}

fn location(root: &Path, key: &str) -> Result<PathBuf, String> {
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Invalid report session key.".into());
    }
    Ok(root.join(format!("{key}.json")))
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    read_file(File::open(path).map_err(|e| e.to_string())?)
}

fn read_file(file: File) -> Result<Value, String> {
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_SESSION_BYTES {
        return Err("Expected a regular review file of at most 64 MiB.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_SESSION_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SESSION_BYTES {
        return Err("Review JSON exceeds the 64 MiB limit.".into());
    }
    crate::strict_json::parse(&bytes)
}

pub fn read(root: &Path, key: &str) -> Result<Option<Stored>, String> {
    let path = location(root, key)?;
    match File::open(path) {
        Ok(file) => serde_json::from_value(read_file(file)?)
            .map(Some)
            .map_err(|e| format!("Saved review session could not be read: {e}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn save(root: &Path, key: &str, expected: u64, data: Value) -> Result<u64, String> {
    save_with_timeout(root, key, expected, data, Duration::from_secs(3))
}
fn save_with_timeout(
    root: &Path,
    key: &str,
    expected: u64,
    data: Value,
    timeout: Duration,
) -> Result<u64, String> {
    save_validated(root, key, expected, data, timeout, |_| Ok(()))
}
pub fn save_checked(
    root: &Path,
    key: &str,
    expected: u64,
    data: Value,
    check: impl FnOnce(&Stored) -> Result<(), String>,
) -> Result<u64, String> {
    save_validated(root, key, expected, data, Duration::from_secs(3), check)
}
fn save_validated(
    root: &Path,
    key: &str,
    expected: u64,
    data: Value,
    timeout: Duration,
    check: impl FnOnce(&Stored) -> Result<(), String>,
) -> Result<u64, String> {
    let path = location(root, key)?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    // Serialize writes across dev/packaged instances and reject stale edits.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|e| e.to_string())?;
    // A hung secondary instance must not leave the UI in an unbounded
    // "saving" state or prevent exporting the still-local unsaved edits.
    let started = Instant::now();
    loop {
        match lock.try_lock(){
            Ok(())=>break,
            Err(fs::TryLockError::WouldBlock) if started.elapsed()<timeout=>{
                thread::sleep(Duration::from_millis(20).min(timeout.saturating_sub(started.elapsed())));
            }
            Err(fs::TryLockError::WouldBlock)=>return Err("Another instance is still saving this review. Retry or export your unsaved changes.".into()),
            Err(error)=>return Err(error.to_string())
        }
    }
    let saved = read(root, key)?;
    if let Some(record) = saved.as_ref() {
        check(record).map_err(|error|format!("Saved review became unavailable; export unsaved changes and reopen evidence. {error}"))?;
    }
    let revision = saved.map_or(0, |s| s.revision);
    if revision != expected {
        return Err(
            "Review changed in another instance. Export unsaved edits before reopening.".into(),
        );
    }
    let revision = revision
        .checked_add(1)
        .filter(|&n| n <= MAX_SAFE_REVISION)
        .ok_or("Session revision exceeds the exact review revision limit.")?;
    let mut temporary = NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(&Stored { revision, data }).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SESSION_BYTES {
        return Err("Review session exceeds the 64 MiB limit.".into());
    }
    temporary.write_all(&bytes).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary.persist(path).map_err(|e| e.to_string())?;
    Ok(revision)
}

// Exact opaque backup, even when the saved session is not valid UTF-8 or
// JSON. Only app-owned session keys and an explicitly chosen new destination
// reach this function; the original file is never rewritten or removed.
pub fn copy_recovery(root: &Path, key: &str, destination: &Path) -> Result<u64, String> {
    if destination.try_exists().map_err(|e| e.to_string())? {
        return Err("Choose a new recovery file; destination already exists.".into());
    }
    let path = location(root, key)?;
    let named = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !named.file_type().is_file() || named.len() > MAX_RECOVERY_BYTES {
        return Err("Recovery requires a regular saved review of at most 512 MiB.".into());
    }
    let source = File::open(&path).map_err(|e| e.to_string())?;
    let before = source.metadata().map_err(|e| e.to_string())?;
    if !before.is_file()
        || before.len() > MAX_RECOVERY_BYTES
        || !fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_file()
    {
        return Err("Saved review changed before recovery copy.".into());
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut reader = HashReader::new((&source).take(MAX_RECOVERY_BYTES + 1));
    let copied = io::copy(&mut reader, temporary.as_file_mut()).map_err(|e| e.to_string())?;
    let expected = reader.finish();
    let after = source.metadata().map_err(|e| e.to_string())?;
    if copied > MAX_RECOVERY_BYTES
        || copied != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err("Saved review changed while copying. Retry recovery.".into());
    }
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary
        .as_file_mut()
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut verifier = HashReader::new(temporary.as_file_mut());
    let verified = io::copy(&mut verifier, &mut io::sink()).map_err(|e| e.to_string())?;
    if verified != copied || verifier.finish() != expected {
        return Err("Recovery copy verification failed.".into());
    }
    temporary
        .persist_noclobber(destination)
        .map_err(|e| format!("Could not create recovery file (existing files protected): {e}"))?;
    Ok(copied)
}

pub fn export(path: &Path, data: &Value) -> Result<(), String> {
    // Only publish complete exports that the importer can reopen.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    if bytes.len() as u64 + 1 > MAX_SESSION_BYTES {
        return Err("Review export exceeds the 64 MiB import limit.".into());
    }
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    file.write_all(b"\n").map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist_noclobber(path)
        .map_err(|e| format!("Could not create export (existing files are protected): {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn report_key_depends_on_content_not_path() {
        let mut a = HashReader::new(&b"abc"[..]);
        let mut b = HashReader::new(&b"abc"[..]);
        let mut out = Vec::new();
        a.read_to_end(&mut out).unwrap();
        b.read_to_end(&mut out).unwrap();
        assert_eq!(
            a.finish(),
            (
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
                blake3::hash(b"abc").to_hex().to_string()
            )
        );
        assert_eq!(
            b.finish(),
            (
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
                blake3::hash(b"abc").to_hex().to_string()
            )
        );
    }

    #[test]
    fn exact_recovery_copy_preserves_invalid_bytes_and_never_clobbers() {
        let dir = tempfile::tempdir().unwrap();
        let key = "e".repeat(64);
        let source = location(dir.path(), &key).unwrap();
        let invalid = b"{not json\x00\xff";
        fs::write(&source, invalid).unwrap();
        assert!(read(dir.path(), &key).is_err());
        let target = dir.path().join("review-backup.bak");
        assert_eq!(
            copy_recovery(dir.path(), &key, &target).unwrap(),
            invalid.len() as u64
        );
        assert_eq!(fs::read(&target).unwrap(), invalid);
        assert_eq!(fs::read(&source).unwrap(), invalid);
        assert!(copy_recovery(dir.path(), &key, &target).is_err());
        assert!(copy_recovery(dir.path(), &key, &source).is_err());
        assert!(copy_recovery(dir.path(), "../not-session", &dir.path().join("unsafe")).is_err());
        assert!(!dir.path().join("unsafe").exists());
    }
    #[cfg(unix)]
    #[test]
    fn recovery_refuses_session_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let key = "f".repeat(64);
        let data = dir.path().join("other.json");
        fs::write(&data, b"other").unwrap();
        std::os::unix::fs::symlink(&data, location(dir.path(), &key).unwrap()).unwrap();
        let target = dir.path().join("copy.bak");
        assert!(copy_recovery(dir.path(), &key, &target).is_err());
        assert!(!target.exists());
    }
    #[test]
    fn bounded_save_lock_contention_preserves_saved_bytes_and_allows_retry() {
        let dir = tempfile::tempdir().unwrap();
        let key = "d".repeat(64);
        assert_eq!(
            save(dir.path(), &key, 0, json!({"note":"original"})).unwrap(),
            1
        );
        let path = location(dir.path(), &key).unwrap();
        let original = fs::read(&path).unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path.with_extension("lock"))
            .unwrap();
        lock.lock().unwrap();
        let started = Instant::now();
        let result = save_with_timeout(
            dir.path(),
            &key,
            1,
            json!({"note":"another instance"}),
            Duration::from_millis(60),
        );
        assert!(
            result
                .unwrap_err()
                .contains("Another instance is still saving")
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(read(dir.path(), &key).unwrap().unwrap().revision, 1);
        drop(lock);
        assert_eq!(
            save(dir.path(), &key, 1, json!({"note":"another instance"})).unwrap(),
            2
        );
        assert_eq!(
            read(dir.path(), &key).unwrap().unwrap().data["note"],
            "another instance"
        );
    }

    #[test]
    fn saves_restores_clears_and_rejects_stale_revision() {
        let dir = tempfile::tempdir().unwrap();
        let key = "a".repeat(64);
        assert!(read(dir.path(), &key).unwrap().is_none());
        let data = json!({"decisions":{"0":{"verdict":"confirmed","note":"keep"}}});
        assert_eq!(save(dir.path(), &key, 0, data.clone()).unwrap(), 1);
        assert_eq!(read(dir.path(), &key).unwrap().unwrap().data, data);
        assert!(save(dir.path(), &key, 0, json!({})).is_err());
        assert_eq!(
            save(dir.path(), &key, 1, json!({"decisions":{}})).unwrap(),
            2
        );
        assert_eq!(
            read(dir.path(), &key).unwrap().unwrap().data,
            json!({"decisions":{}})
        );
        assert!(read(dir.path(), "../review").is_err());
        assert!(read(dir.path(), &"b".repeat(64)).unwrap().is_none());
    }

    #[test]
    fn corrupt_state_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let key = "a".repeat(64);
        let path = location(dir.path(), &key).unwrap();
        fs::write(&path, "broken").unwrap();
        assert!(save(dir.path(), &key, 0, json!({})).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken");
    }

    #[test]
    fn ambiguous_saved_reviews_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let key = "a".repeat(64);
        let path = location(dir.path(), &key).unwrap();
        let bytes = br#"{"revision":1,"data":{"decisions":{"1":{},"1":{}}}}"#;
        fs::write(&path, bytes).unwrap();
        assert!(read_json(&path).is_err());
        assert!(save(dir.path(), &key, 1, json!({})).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn exports_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.json");
        export(&path, &json!({"note":"original"})).unwrap();
        assert!(export(&path, &json!({})).is_err());
        assert_eq!(read_json(&path).unwrap(), json!({"note":"original"}));
    }
}
