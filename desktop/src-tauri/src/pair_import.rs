//! Explicit read-only import of a unified pair report. Paths inside the
//! report are untrusted metadata: importing never opens either source.
use serde_json::Value;
use std::{fs::File, io::Read, path::Path};

const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;

pub fn load(path: &Path) -> Result<(Value, String), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_REPORT_BYTES {
        return Err("Expected a regular pair report of at most 64 MiB.".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_REPORT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_REPORT_BYTES {
        return Err("Pair report exceeds the 64 MiB limit.".into());
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if value["format"] != "uncopy.pair-analysis"
        || value["schema_version"].as_u64() != Some(1)
        || value["paths_may_be_lossy"].as_bool() != Some(false)
    {
        return Err("Unsupported unified pair report format or version.".into());
    }
    Ok((value, blake3::hash(&bytes).to_hex().to_string()))
}

/// Only called with a path explicitly chosen by the user. A returned path
/// records verification at this instant, not an everlasting media lease.
pub fn verify_source(
    path: &Path,
    expected_hash: &str,
    expected_bytes: u64,
) -> Result<String, String> {
    let digest = blake3::Hash::from_hex(expected_hash).map_err(|e| e.to_string())?;
    if !uncopy_review::frame::local_source(path) {
        return Err("Choose an available absolute local source file.".into());
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !uncopy_review::frame::local_source(&canonical) {
        return Err("Resolved source is not an available local file.".into());
    }
    let mut file = File::open(&canonical).map_err(|e| e.to_string())?;
    let before = file.metadata().map_err(|e| e.to_string())?;
    let modified = before.modified().map_err(|e| e.to_string())?;
    if !before.is_file() || before.len() != expected_bytes {
        return Err("Selected file size does not match the report.".into());
    }
    let mut hash = blake3::Hasher::new();
    let mut total = 0u64;
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total = total.checked_add(n as u64).ok_or("Source size overflow.")?;
        if total > expected_bytes {
            return Err("Selected source grew during verification.".into());
        }
        hash.update(&buffer[..n]);
    }
    let after = file.metadata().map_err(|e| e.to_string())?;
    let current = canonical.metadata().map_err(|e| e.to_string())?;
    if total != expected_bytes
        || after.len() != expected_bytes
        || current.len() != expected_bytes
        || after.modified().map_err(|e| e.to_string())? != modified
        || current.modified().map_err(|e| e.to_string())? != modified
    {
        return Err("Source changed during verification.".into());
    }
    if hash.finalize() != digest {
        return Err("Selected file content does not match the report.".into());
    }
    canonical
        .into_os_string()
        .into_string()
        .map_err(|_| "Source path is not lossless UTF-8.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn import_does_not_open_report_source_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pair.json");
        let value = serde_json::json!({
            "format": "uncopy.pair-analysis",
            "schema_version": 1,
            "paths_may_be_lossy": false,
            "left": {"path": "unavailable-left.mp4"},
            "right": {"path": "unavailable-right.mp4"},
        });
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let (loaded, key) = load(&path).unwrap();
        assert_eq!(loaded, value);
        let moved = dir.path().join("moved.json");
        fs::copy(&path, &moved).unwrap();
        assert_eq!(load(&moved).unwrap().1, key);
        fs::write(&moved, format!("{} ", value)).unwrap();
        assert_ne!(load(&moved).unwrap().1, key);
        fs::write(&path, b"{\"schema_version\":2}").unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn chosen_relocated_sources_require_size_and_digest_equality() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("renamed.mp4");
        let bytes = b"fixture content";
        fs::write(&path, bytes).unwrap();
        let digest = blake3::hash(bytes).to_hex().to_string();
        let verified = verify_source(&path, &digest, bytes.len() as u64).unwrap();
        assert_eq!(Path::new(&verified), path.canonicalize().unwrap());
        assert!(verify_source(&path, &digest, 0).is_err());
        assert!(verify_source(&path, "invalid", bytes.len() as u64).is_err());
        fs::write(&path, b"changed content").unwrap();
        assert!(verify_source(&path, &digest, bytes.len() as u64).is_err());
    }

    #[test]
    fn oversized_reports_fail_before_json_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("large.json");
        File::create(&path)
            .unwrap()
            .set_len(MAX_REPORT_BYTES + 1)
            .unwrap();
        assert!(load(&path).is_err());
    }
}
