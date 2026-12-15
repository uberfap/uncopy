use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// Paths with the same length and BLAKE3 content hash.
#[derive(Debug)]
pub struct DuplicateGroup {
    pub size_bytes: u64,
    /// Number of distinct filesystem identities, when available.
    pub distinct_files: Option<usize>,
    pub paths: Vec<PathBuf>,
}

/// A path the scanner could not inspect or hash.
#[derive(Debug)]
pub struct ScanIssue {
    pub path: PathBuf,
    pub error: io::Error,
}

#[derive(Debug, Default)]
pub struct ScanReport {
    pub groups: Vec<DuplicateGroup>,
    pub issues: Vec<ScanIssue>,
}

impl ScanReport {
    fn record_issue(&mut self, path: PathBuf, error: io::Error) {
        self.issues.push(ScanIssue { path, error });
    }
}

/// Find exact content matches under local files and directories.
///
/// Explicit files are scanned regardless of extension. Directory scans select
/// common media extensions and skip symbolic links. Recoverable errors are
/// returned alongside matches from the parts of the scan that succeeded.
pub fn scan_exact(roots: impl IntoIterator<Item = impl AsRef<Path>>) -> ScanReport {
    scan(roots, FileSelection::Media)
}

/// Controls which regular files a directory scan includes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileSelection {
    Media,
    All,
}

/// Run an exact scan with a directory file selection policy.
pub fn scan(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    selection: FileSelection,
) -> ScanReport {
    let mut report = ScanReport::default();
    let paths = discover(
        roots,
        |path| selection == FileSelection::All || is_media(path),
        &mut report,
    );
    // Only files with another candidate of the same size need to be read.
    let mut by_size = BTreeMap::<u64, Vec<PathBuf>>::new();
    for path in paths {
        match path.metadata() {
            Ok(metadata) if metadata.is_file() => {
                by_size.entry(metadata.len()).or_default().push(path);
            }
            Ok(_) => report.record_issue(path, io::Error::other("expected a regular file")),
            Err(error) => report.record_issue(path, error),
        }
    }

    for (size_bytes, candidates) in by_size {
        if candidates.len() < 2 {
            continue;
        }

        let mut by_hash = BTreeMap::<[u8; 32], Vec<_>>::new();
        for path in candidates {
            match hash_file(&path, size_bytes) {
                Ok((hash, identity)) => by_hash
                    .entry(*hash.as_bytes())
                    .or_default()
                    .push((path, identity)),
                Err(error) => report.record_issue(path, error),
            }
        }

        report
            .groups
            .extend(
                by_hash
                    .into_values()
                    .filter(|paths| paths.len() > 1)
                    .map(|entries| {
                        let (paths, identities): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
                        let distinct_files = identities
                            .into_iter()
                            .collect::<Option<BTreeSet<_>>>()
                            .map(|ids| ids.len());
                        DuplicateGroup {
                            size_bytes,
                            paths,
                            distinct_files,
                        }
                    }),
            );
    }

    report.groups.sort_unstable_by(|a, b| a.paths.cmp(&b.paths));
    report.issues.sort_by(|a, b| a.path.cmp(&b.path));
    report
}

pub(crate) fn discover(
    roots: impl IntoIterator<Item = impl AsRef<Path>>,
    include: impl Fn(&Path) -> bool + Copy,
    report: &mut ScanReport,
) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    for root in roots {
        let root = root.as_ref();
        match root.canonicalize() {
            Ok(path) => collect_paths(path, include, &mut paths, report),
            Err(error) => report.record_issue(root.to_owned(), error),
        }
    }

    paths
}

fn collect_paths(
    root: PathBuf,
    include: impl Fn(&Path) -> bool,
    paths: &mut BTreeSet<PathBuf>,
    report: &mut ScanReport,
) {
    match root.metadata() {
        Ok(metadata) if metadata.is_file() => {
            paths.insert(root);
        }
        Ok(metadata) if metadata.is_dir() => {
            for entry in WalkDir::new(&root).min_depth(1) {
                match entry {
                    Ok(entry) if entry.file_type().is_file() && include(entry.path()) => {
                        paths.insert(entry.into_path());
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let path = error.path().unwrap_or(&root).to_owned();
                        report.record_issue(path, error.into());
                    }
                }
            }
        }
        Ok(_) => report.record_issue(root, io::Error::other("expected a file or directory")),
        Err(error) => report.record_issue(root, error),
    }
}

fn is_media(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "m4v"
            | "mpg"
            | "mpeg"
            | "ts"
            | "mts"
            | "mp3"
            | "wav"
            | "flac"
            | "m4a"
            | "aac"
            | "ogg"
            | "opus"
            | "aiff"
            | "alac"
            | "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "gif"
            | "tif"
            | "tiff"
            | "heic"
            | "avif"
    )
}

type FileIdentity = (u64, u64);

fn hash_file(path: &Path, expected_size: u64) -> io::Result<(blake3::Hash, Option<FileIdentity>)> {
    let file = File::open(path)?;
    let before = file.metadata()?;
    if !before.is_file() || before.len() != expected_size {
        return Err(io::Error::other("file changed before hashing"));
    }

    let mut hasher = blake3::Hasher::new();
    let mut reader = BufReader::new(file);
    hasher.update_reader(&mut reader)?;

    let after = reader.get_ref().metadata()?;
    if after.len() != expected_size || before.modified()? != after.modified()? {
        return Err(io::Error::other("file changed during hashing"));
    }
    Ok((hasher.finalize(), file_identity(&after)))
}

#[cfg(unix)]
fn file_identity(metadata: &std::fs::Metadata) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_identity(_: &std::fs::Metadata) -> Option<FileIdentity> {
    None
}

/// Two distinct canonical paths, each already hashed under the pair
/// analysis guards. Preserve the scanner's path order and hard-link count.
pub(crate) fn hashed_pair(
    [(a, left, a_hash), (b, right, b_hash)]: [(&Path, &std::fs::Metadata, [u8; 32]); 2],
) -> ScanReport {
    let mut report = ScanReport::default();
    if left.len() == right.len() && a_hash == b_hash {
        let distinct_files = file_identity(left)
            .zip(file_identity(right))
            .map(|(x, y)| if x == y { 1 } else { 2 });
        report.groups.push(DuplicateGroup {
            size_bytes: left.len(),
            distinct_files,
            paths: vec![a.min(b).to_owned(), a.max(b).to_owned()],
        });
    }
    report
}
