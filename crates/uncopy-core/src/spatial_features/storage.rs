//! Read-only logical byte accounting. A matching header does not authorize removal.
use std::{
    fs::{self, File, Metadata},
    io::{self, Read},
    path::Path,
};

/// Index into the fixed-size report from `inspect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Namespace {
    Rasters,
    Sketches,
    Inventory,
    Postings,
}

const SPECS: [(&str, &str, &[u8; 8]); 4] = [
    ("spatial-scheduled-v1", ".ucsr", b"UNCPSR01"),
    ("spatial-sketches-v1", ".ucsk", b"UNCPSK01"),
    ("spatial-inventory-v1", ".ucsi", b"UNCPSI01"),
    ("spatial-postings-v1", ".ucpi", b"UNCPPI01"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Regular entries with the expected name and matching magic/key header.
    pub records: u64,
    /// Logical file lengths; not physical allocated blocks.
    pub record_bytes: u64,
    /// Regular entries with an expected name but invalid/truncated header.
    pub invalid_records: u64,
    /// Other names, nonregular files, links and nested directories.
    pub other_entries: u64,
}

pub(super) fn redirected(metadata: &Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Reject junctions and other reparse points, not just symlinks.
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    false
}

pub(super) fn directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !redirected(&meta) => Ok(true),
        Ok(_) => Err(io::Error::other("expected real spatial cache directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn name_key(name: &str, suffix: &str) -> Option<blake3::Hash> {
    let stem = name.strip_suffix(suffix)?;
    if stem.len() != 64
        || !stem
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    blake3::Hash::from_hex(stem).ok()
}

/// Inspect only the four known direct namespaces in a private trusted root.
/// No recursive traversal or writes. Headers do not validate payloads;
/// concurrent changes can invalidate the snapshot. Other I/O errors propagate.
pub fn inspect(root: &Path) -> io::Result<[Usage; 4]> {
    let mut report = [Usage::default(); 4];
    if !directory(root)? {
        return Ok(report);
    }
    for ((name, suffix, magic), usage) in SPECS.into_iter().zip(&mut report) {
        let dir = root.join(name);
        if !directory(&dir)? {
            continue;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            let key = entry
                .file_name()
                .to_str()
                .and_then(|name| name_key(name, suffix));
            let Some(key) = key.filter(|_| meta.is_file() && !redirected(&meta)) else {
                usage.other_entries += 1;
                continue;
            };
            let mut header = [0; 40];
            if meta.len() < 72 {
                usage.invalid_records += 1;
                continue;
            }
            match File::open(entry.path())?.read_exact(&mut header) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                    usage.invalid_records += 1;
                    continue;
                }
                Err(error) => return Err(error),
            }
            if &header[..8] != magic || &header[8..] != key.as_bytes() {
                usage.invalid_records += 1;
                continue;
            }
            usage.records += 1;
            usage.record_bytes = usage.record_bytes.saturating_add(meta.len());
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial_features::{SpatialFrame, sketches::SketchPage};

    #[test]
    fn counts_known_headers_without_touching_unrelated_data() {
        let root = tempfile::tempdir().unwrap();
        let frames = vec![SpatialFrame::new(8, 8, vec![17; 64]).unwrap(); 5];
        let page = SketchPage::extract(0.0, &frames).unwrap();
        let bytes = page.save(root.path()).unwrap();
        let dir = root.path().join("spatial-sketches-v1");
        let unrelated = dir.join("private.mp4");
        fs::write(&unrelated, b"private").unwrap();
        fs::create_dir(dir.join("nested")).unwrap();
        let damaged = dir.join(format!("{}.ucsk", blake3::hash(b"bad").to_hex()));
        fs::write(&damaged, [0; 80]).unwrap();
        let report = inspect(root.path()).unwrap();
        assert_eq!(
            report[Namespace::Sketches as usize],
            Usage {
                records: 1,
                record_bytes: bytes as u64,
                invalid_records: 1,
                other_entries: 2,
            }
        );
        assert_eq!(report[Namespace::Rasters as usize], Usage::default());
        assert_eq!(fs::read(unrelated).unwrap(), b"private");
        assert_eq!(fs::read(damaged).unwrap(), [0; 80]);
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links_or_redirected_namespaces() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let dir = root.path().join("spatial-sketches-v1");
        fs::create_dir(&dir).unwrap();
        let source = outside.path().join("source");
        fs::write(&source, b"private").unwrap();
        symlink(
            &source,
            dir.join(format!("{}.ucsk", blake3::hash(b"link").to_hex())),
        )
        .unwrap();
        let report = inspect(root.path()).unwrap();
        assert_eq!(report[Namespace::Sketches as usize].other_entries, 1);
        assert_eq!(report[Namespace::Sketches as usize].records, 0);
        symlink(outside.path(), root.path().join("spatial-postings-v1")).unwrap();
        assert!(inspect(root.path()).is_err());
        assert_eq!(fs::read(source).unwrap(), b"private");
    }
}
