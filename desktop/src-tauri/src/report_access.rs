//! Native-issued handles for exact opened evidence and permitted annotation
//! indices. The WebView cannot select a session or archive by sending a path.
use crate::review_scope::ReviewScope;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

const MAX_OPENED: usize = 32;
const MAX_SCOPE_ENTRIES: usize = 8_000_000;
struct OpenReport {
    source: PathBuf,
    digest: String,
    key: String,
    kind: ReportKind,
    scope: Arc<ReviewScope>,
    writable: bool,
}
#[derive(Default)]
pub struct ReportAccess {
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    next: u32,
    opened: HashMap<u32, OpenReport>,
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
    pub fn register(
        &self,
        path: &Path,
        digest: &str,
        session_key: &str,
        scope: ReviewScope,
    ) -> Result<u32, String> {
        if !matches!(scope, ReviewScope::Library { .. }) {
            return Err("Expected library annotation scope.".into());
        }
        self.register_kind(path, digest, session_key, ReportKind::Library, scope)
    }
    pub fn register_pair(
        &self,
        path: &Path,
        digest: &str,
        scope: ReviewScope,
    ) -> Result<u32, String> {
        if !matches!(scope, ReviewScope::Pair { .. }) {
            return Err("Expected pair annotation scope.".into());
        }
        self.register_kind(path, digest, digest, ReportKind::Pair, scope)
    }
    fn register_kind(
        &self,
        path: &Path,
        digest: &str,
        session_key: &str,
        kind: ReportKind,
        scope: ReviewScope,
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
        let already = state
            .opened
            .values()
            .map(|report| report.scope.entries())
            .sum::<usize>();
        if scope.entries() > MAX_SCOPE_ENTRIES.saturating_sub(already) {
            return Err(
                "Too many retained annotation indices. Close other evidence reports.".into(),
            );
        }
        let id = state
            .next
            .checked_add(1)
            .ok_or("Report handle limit reached.")?;
        state.next = id;
        state.opened.insert(
            id,
            OpenReport {
                source: path,
                digest: digest.into(),
                key: session_key.into(),
                kind,
                scope: Arc::new(scope),
                writable: true,
            },
        );
        Ok(id)
    }
    pub fn resolve(&self, id: u32, expected: &str) -> Result<PathBuf, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let opened = state
            .opened
            .get(&id)
            .ok_or("Open the evidence report first.")?;
        if opened.digest != expected || opened.kind != ReportKind::Library {
            return Err("Opened report identity differs. Reopen the evidence report.".into());
        }
        Ok(opened.source.clone())
    }
    pub fn session_key(&self, id: u32, kind: ReportKind) -> Result<String, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let opened = state
            .opened
            .get(&id)
            .ok_or("Open the evidence report first.")?;
        if opened.kind != kind {
            return Err("Opened report kind does not match the review.".into());
        }
        Ok(opened.key.clone())
    }
    pub fn save_review(
        &self,
        root: &Path,
        id: u32,
        kind: ReportKind,
        revision: u64,
        data: serde_json::Value,
    ) -> Result<u64, String> {
        let (key, scope) = {
            let state = self
                .state
                .lock()
                .map_err(|_| "Report access unavailable.")?;
            let opened = state
                .opened
                .get(&id)
                .ok_or("Open the evidence report first.")?;
            if opened.kind != kind {
                return Err("Opened report kind does not match the review.".into());
            }
            if !opened.writable {
                return Err("This evidence has a preserved unavailable review. Save a recovery copy and reopen after resolving it.".into());
            }
            (opened.key.clone(), Arc::clone(&opened.scope))
        };
        // Validate every exact record identity before acquiring the disk
        // revision lock or writing anything. A stale revision still fails.
        scope.validate(&key, &data)?;
        crate::sessions::save_checked(root, &key, revision, data, |stored| {
            scope.validate(&key, &stored.data)
        })
    }
    pub fn restrict_writes(&self, id: u32) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let opened = state
            .opened
            .get_mut(&id)
            .ok_or("Open the evidence report first.")?;
        opened.writable = false;
        Ok(())
    }
    pub fn recovery_key(&self, id: u32, kind: ReportKind) -> Result<String, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Report access unavailable.")?;
        let opened = state
            .opened
            .get(&id)
            .ok_or("Open the evidence report first.")?;
        if opened.kind != kind || opened.writable {
            return Err("Open the evidence with an unavailable saved review first.".into());
        }
        Ok(opened.key.clone())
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
    fn library() -> ReviewScope {
        ReviewScope::Library {
            record_pairs: vec![0, 0],
            pair_count: 1,
        }
    }
    fn pair() -> ReviewScope {
        ReviewScope::Pair {
            records: vec![0, 2],
        }
    }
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
                .register(Path::new("relative.json"), &digest, &digest, library())
                .is_err()
        );
        assert!(
            registry
                .register(&path, "bad digest", &digest, library())
                .is_err()
        );
        assert!(
            registry
                .register(&path, &digest, "invalid key", library())
                .is_err()
        );
        let id = registry
            .register(&path, &digest, &"c".repeat(64), library())
            .unwrap();
        let second = registry
            .register(&path, &digest, &"c".repeat(64), library())
            .unwrap();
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
        let library = registry
            .register(&path, &digest, &digest, library())
            .unwrap();
        let pair = registry.register_pair(&path, &digest, pair()).unwrap();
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
    fn native_review_write_is_handle_scoped_and_invalid_data_never_overwrites() {
        use serde_json::json;
        let registry = ReportAccess::default();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("evidence.json");
        fs::write(&source, b"evidence").unwrap();
        let root = dir.path().join("reviews");
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        let key = "d".repeat(64);
        let id = registry
            .register(&source, &digest, &key, library())
            .unwrap();
        let valid = json!({"schema":1,"selected":0,"decisions":{"0":{"verdict":"confirmed"}},"unrelated":{}});
        assert_eq!(
            registry
                .save_review(&root, id, ReportKind::Library, 0, valid.clone())
                .unwrap(),
            1
        );
        let saved = fs::read(root.join(format!("{key}.json"))).unwrap();
        let mut bad = valid.clone();
        bad["decisions"]["2"] = json!({"verdict":"confirmed"});
        assert!(
            registry
                .save_review(&root, id, ReportKind::Library, 1, bad)
                .is_err()
        );
        assert!(
            registry
                .save_review(&root, id, ReportKind::Pair, 1, valid.clone())
                .is_err()
        );
        assert!(
            registry
                .save_review(&root, id, ReportKind::Library, 0, valid.clone())
                .is_err()
        );
        registry.forget(id);
        assert!(
            registry
                .save_review(&root, id, ReportKind::Library, 1, valid)
                .is_err()
        );
        assert_eq!(fs::read(root.join(format!("{key}.json"))).unwrap(), saved);
        let pair_id = registry.register_pair(&source, &digest, pair()).unwrap();
        let wrong = json!({"schema":1,"report_hash":key,"decisions":{"2":{"verdict":"confirmed"}}});
        assert!(
            registry
                .save_review(&root, pair_id, ReportKind::Pair, 0, wrong)
                .is_err()
        );
        let valid =
            json!({"schema":1,"report_hash":digest,"decisions":{"2":{"verdict":"confirmed"}}});
        assert_eq!(
            registry
                .save_review(&root, pair_id, ReportKind::Pair, 0, valid)
                .unwrap(),
            1
        );
        assert_eq!(fs::read(root.join(format!("{key}.json"))).unwrap(), saved);
    }
    #[test]
    fn protected_save_refuses_same_revision_content_corruption_after_open() {
        use serde_json::json;
        let registry = ReportAccess::default();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("evidence.json");
        fs::write(&source, b"evidence").unwrap();
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        let key = "a".repeat(64);
        let root = dir.path().join("reviews");
        let id = registry
            .register(&source, &digest, &key, library())
            .unwrap();
        let valid = json!({"schema":1,"selected":0,"decisions":{},"unrelated":{}});
        registry
            .save_review(&root, id, ReportKind::Library, 0, valid.clone())
            .unwrap();
        let path = root.join(format!("{key}.json"));
        let corrupt =
            json!({"revision":1,"data":{"schema":1,"selected":99,"decisions":{},"unrelated":{}}});
        let bytes = serde_json::to_vec(&corrupt).unwrap();
        fs::write(&path, &bytes).unwrap();
        let error = registry
            .save_review(&root, id, ReportKind::Library, 1, valid)
            .unwrap_err();
        assert!(error.contains("became unavailable"));
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    #[test]
    fn view_only_report_cannot_overwrite_saved_review_and_recovery_key_is_scoped() {
        use serde_json::json;
        let registry = ReportAccess::default();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("evidence.json");
        fs::write(&source, b"evidence").unwrap();
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        let key = "c".repeat(64);
        let root = dir.path().join("reviews");
        let id = registry
            .register(&source, &digest, &key, library())
            .unwrap();
        let valid = json!({"schema":1,"selected":0,"decisions":{},"unrelated":{}});
        registry
            .save_review(&root, id, ReportKind::Library, 0, valid.clone())
            .unwrap();
        assert!(registry.recovery_key(id, ReportKind::Library).is_err());
        registry.restrict_writes(id).unwrap();
        assert!(
            registry
                .save_review(&root, id, ReportKind::Library, 1, valid)
                .is_err()
        );
        assert_eq!(registry.recovery_key(id, ReportKind::Library).unwrap(), key);
        assert!(registry.recovery_key(id, ReportKind::Pair).is_err());
        assert!(
            registry.resolve(id, &digest).is_ok(),
            "immutable evidence can still be archived"
        );
        assert_eq!(
            crate::sessions::read(&root, &key)
                .unwrap()
                .unwrap()
                .revision,
            1
        );
        registry.forget(id);
        assert!(registry.recovery_key(id, ReportKind::Library).is_err());
    }
    #[test]
    fn retained_handle_limit_releases_capacity_on_close() {
        let registry = ReportAccess::default();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("picked.json");
        fs::write(&source, b"evidence").unwrap();
        let digest = blake3::hash(b"evidence").to_hex().to_string();
        let ids = (0..MAX_OPENED)
            .map(|_| {
                registry
                    .register(&source, &digest, &digest, library())
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert!(
            registry
                .register(&source, &digest, &digest, library())
                .is_err()
        );
        registry.forget(ids[0]);
        assert!(
            registry
                .register(&source, &digest, &digest, library())
                .is_ok()
        );
    }
    #[test]
    fn archive_handle_requires_exact_opened_bytes_and_never_clobbers() {
        let registry = ReportAccess::default();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("picked.json");
        let archive = temp.path().join("copy.json.gz");
        fs::write(&source, b"original report bytes").unwrap();
        let digest = blake3::hash(b"original report bytes").to_hex().to_string();
        let id = registry
            .register(&source, &digest, &digest, library())
            .unwrap();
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
