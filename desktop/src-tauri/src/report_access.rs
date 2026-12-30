//! Native-issued handles for opened library evidence. The WebView may display
//! a path label, but can never select an archive source by sending a pathname.
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const MAX_OPENED: usize = 1024;
#[derive(Default)]
pub struct ReportAccess {
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    next: u32,
    opened: HashMap<u32, (PathBuf, String, String, ReportKind)>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportKind {
    Library,
    Pair,
}
pub static REPORTS: LazyLock<ReportAccess> = LazyLock::new(ReportAccess::default);

fn digest_valid(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
impl ReportAccess {
    pub fn register(&self, path: &Path, digest: &str, session_key: &str) -> Result<u32, String> {
        self.register_kind(path, digest, session_key, ReportKind::Library)
    }
    pub fn register_pair(&self, path: &Path, digest: &str) -> Result<u32, String> {
        self.register_kind(path, digest, digest, ReportKind::Pair)
    }
    fn register_kind(
        &self,
        path: &Path,
        digest: &str,
        session_key: &str,
        kind: ReportKind,
    ) -> Result<u32, String> {
        if !path.is_absolute() || !digest_valid(digest) || !digest_valid(session_key) {
            return Err("Invalid opened report identity.".into());
        }
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        if !fs::metadata(&path).map_err(|e| e.to_string())?.is_file() {
            return Err("Expected a regular opened evidence file.".into());
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        if state.opened.len() >= MAX_OPENED {
            return Err("Too many open report handles. Reopen Uncopy.".into());
        }
        let id = state
            .next
            .checked_add(1)
            .ok_or("Report handle limit reached.")?;
        state.next = id;
        state
            .opened
            .insert(id, (path, digest.into(), session_key.into(), kind));
        Ok(id)
    }
    pub fn resolve(&self, id: u32, expected: &str) -> Result<PathBuf, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let (source, digest, _, kind) = state
            .opened
            .get(&id)
            .ok_or("Open the evidence report first.")?;
        if digest != expected || *kind != ReportKind::Library {
            return Err("Opened report identity differs. Reopen the evidence report.".into());
        }
        Ok(source.clone())
    }
    pub fn session_key(&self, id: u32, kind: ReportKind) -> Result<String, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let (_, _, key, actual_kind) = state
            .opened
            .get(&id)
            .ok_or("Open the evidence report first.")?;
        if *actual_kind != kind {
            return Err("Opened report kind does not match the review.".into());
        }
        Ok(key.clone())
    }
    pub fn forget(&self, id: u32) {
        if let Ok(mut state) = self.state.lock() {
            state.opened.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_sources_are_native_handle_scoped_and_digest_bound() {
        let registry = ReportAccess::default();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("archive-source.json");
        fs::write(&path, b"evidence").unwrap();
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        assert!(registry.resolve(1, &digest).is_err());
        assert!(registry.session_key(1, ReportKind::Library).is_err());
        assert!(
            registry
                .register(Path::new("relative.json"), &digest, &digest)
                .is_err()
        );
        assert!(registry.register(&path, "bad digest", &digest).is_err());
        assert!(registry.register(&path, &digest, "invalid key").is_err());
        let id = registry.register(&path, &digest, &"c".repeat(64)).unwrap();
        let second = registry.register(&path, &digest, &"c".repeat(64)).unwrap();
        assert_ne!(id, second);
        assert!(registry.resolve(id, &"f".repeat(64)).is_err());
        assert_eq!(
            registry.resolve(id, &digest).unwrap(),
            path.canonicalize().unwrap()
        );
        assert_eq!(
            registry.session_key(id, ReportKind::Library).unwrap(),
            "c".repeat(64)
        );
        registry.forget(id);
        assert!(registry.session_key(id, ReportKind::Library).is_err());
        assert!(registry.resolve(id, &digest).is_err());
        assert!(registry.resolve(second, &digest).is_ok());
    }
    #[test]
    fn pair_and_library_handles_have_disjoint_native_scopes() {
        let registry = ReportAccess::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("picked.json");
        fs::write(&path, b"evidence").unwrap();
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        let library = registry.register(&path, &digest, &digest).unwrap();
        let pair = registry.register_pair(&path, &digest).unwrap();
        assert_ne!(library, pair);
        assert!(registry.resolve(pair, &digest).is_err());
        assert!(registry.session_key(pair, ReportKind::Library).is_err());
        assert!(registry.session_key(library, ReportKind::Pair).is_err());
        assert_eq!(
            registry.session_key(pair, ReportKind::Pair).unwrap(),
            digest
        );
        registry.forget(pair);
        assert!(registry.session_key(pair, ReportKind::Pair).is_err());
        assert!(registry.resolve(library, &digest).is_ok());
    }
    #[test]
    fn archive_handle_requires_exact_opened_bytes_and_never_clobbers() {
        let registry = ReportAccess::default();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("picked.json");
        let archive = temp.path().join("copy.json.gz");
        fs::write(&source, b"original report bytes").unwrap();
        let digest = blake3::hash(b"original report bytes").to_hex().to_string();
        let id = registry.register(&source, &digest, &digest).unwrap();
        let admitted = registry.resolve(id, &digest).unwrap();
        fs::write(&source, b"replacement report").unwrap();
        assert!(crate::library_input::compress(&admitted, &archive, &digest).is_err());
        assert!(!archive.exists());
        fs::write(&source, b"original report bytes").unwrap();
        assert!(crate::library_input::compress(&admitted, &archive, &digest).is_ok());
        let bytes = fs::read(&archive).unwrap();
        assert!(crate::library_input::compress(&admitted, &archive, &digest).is_err());
        assert_eq!(fs::read(archive).unwrap(), bytes);
        assert_eq!(fs::read(source).unwrap(), b"original report bytes");
    }
}
