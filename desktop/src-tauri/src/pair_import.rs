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
    let value: Value = crate::strict_json::parse(&bytes)?;
    if value["format"] != "uncopy.pair-analysis"
        || value["schema_version"].as_u64() != Some(1)
        || value["paths_may_be_lossy"].as_bool() != Some(false)
    {
        return Err("Unsupported unified pair report format or version.".into());
    }
    Ok((value, blake3::hash(&bytes).to_hex().to_string()))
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
