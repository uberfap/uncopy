//! Small, atomic, path-keyed inventory records; not an authority on file bytes.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 8] = b"UNCPIN01";
// magic, key, stamp, content hash, duration, checksum
const SIZE: usize = 8 + 32 + 32 + 32 + 8 + 32;

fn hash_time(hash: &mut blake3::Hasher, time: SystemTime) {
    let (sign, duration) = match time.duration_since(UNIX_EPOCH) {
        Ok(value) => (0, value),
        Err(error) => (1, error.duration()),
    };
    hash.update(&[sign]);
    hash.update(&duration.as_secs().to_le_bytes());
    hash.update(&duration.subsec_nanos().to_le_bytes());
}

/// Metadata is a heuristic, not a content signature. Unix additionally
/// includes device/inode and ctime; other platforms include creation time
/// when available. Never use a lossy path string as a key.
pub(super) fn metadata_stamp(meta: &fs::Metadata) -> io::Result<blake3::Hash> {
    if !meta.is_file() {
        return Err(io::Error::other("expected regular source file"));
    }
    let mut hash = blake3::Hasher::new();
    hash.update(&meta.len().to_le_bytes());
    hash_time(&mut hash, meta.modified()?);
    if let Ok(created) = meta.created() {
        hash.update(&[1]);
        hash_time(&mut hash, created);
    } else {
        hash.update(&[0]);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(&meta.dev().to_le_bytes());
        hash.update(&meta.ino().to_le_bytes());
        hash.update(&meta.ctime().to_le_bytes());
        hash.update(&meta.ctime_nsec().to_le_bytes());
    }
    Ok(hash.finalize())
}

fn key(store: &Store, path: &Path) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    hash.update(MAGIC);
    hash.update(store.inventory_decoder.as_bytes());
    // Encoded OS strings are only compared on the local platform. Paths
    // are canonicalized during discovery and never persisted as strings.
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.finalize()
}

fn location(store: &Store, key: blake3::Hash) -> PathBuf {
    store
        .dir
        .join("inventory-v1")
        .join(format!("{}.ucin", key.to_hex()))
}

pub(super) fn load(store: &Store, path: &Path) -> io::Result<Option<(ContentIdentity, f64)>> {
    let key = key(store, path);
    let mut file = match File::open(location(store, key)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = [0; SIZE];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0
        || &bytes[..8] != MAGIC
        || &bytes[8..40] != key.as_bytes()
        || &bytes[SIZE - 32..] != blake3::hash(&bytes[..SIZE - 32]).as_bytes()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid inventory record",
        ));
    }
    let meta = path.metadata()?;
    let stamp = metadata_stamp(&meta)?;
    if &bytes[40..72] != stamp.as_bytes() {
        return Ok(None);
    }
    let duration = f64::from_le_bytes(bytes[104..112].try_into().unwrap());
    if !duration.is_finite() || duration <= 0.0 {
        return Err(invalid());
    }
    let identity = ContentIdentity {
        hash: blake3::Hash::from_bytes(bytes[72..104].try_into().unwrap()),
        len: meta.len(),
        modified: meta.modified()?,
        stamp,
    };
    Ok(Some((identity, duration)))
}

pub(super) fn save(
    store: &Store,
    path: &Path,
    identity: ContentIdentity,
    duration: f64,
) -> io::Result<()> {
    identity.check(path)?;
    let key = key(store, path);
    let destination = location(store, key);
    let dir = destination.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut bytes = [0; SIZE];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..40].copy_from_slice(key.as_bytes());
    bytes[40..72].copy_from_slice(identity.stamp.as_bytes());
    bytes[72..104].copy_from_slice(identity.hash.as_bytes());
    bytes[104..112].copy_from_slice(&duration.to_le_bytes());
    let checksum = blake3::hash(&bytes[..112]);
    bytes[112..].copy_from_slice(checksum.as_bytes());
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_round_trip_rejects_changed_metadata_and_decoder_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"source bytes").unwrap();
        let store = Store {
            dir: dir.path().join("cache"),
            decoder: blake3::hash(b"decoder A"),
            sequential_decoder: blake3::hash(b"decoder A"),
            inventory_decoder: blake3::hash(b"decoder A"),
        };
        let identity = content_identity(&path).unwrap();
        save(&store, &path, identity, 3.5).unwrap();
        let (loaded, duration) = load(&store, &path).unwrap().unwrap();
        assert!(loaded == identity);
        assert_eq!(duration, 3.5);

        let other = Store {
            dir: store.dir.clone(),
            decoder: blake3::hash(b"decoder B"),
            sequential_decoder: blake3::hash(b"decoder B"),
            inventory_decoder: blake3::hash(b"decoder B"),
        };
        assert!(load(&other, &path).unwrap().is_none());
        let shared_inventory = Store {
            inventory_decoder: store.inventory_decoder,
            ..other
        };
        assert!(load(&shared_inventory, &path).unwrap().is_some());
        assert_ne!(
            shared_inventory.key(identity.hash, 8),
            store.key(identity.hash, 8)
        );

        let renamed = dir.path().join("renamed");
        fs::rename(&path, &renamed).unwrap();
        assert!(load(&store, &renamed).unwrap().is_none());
        fs::rename(&renamed, &path).unwrap();
        fs::write(&path, b"different length").unwrap();
        assert!(load(&store, &path).unwrap().is_none());

        let entry = location(&store, key(&store, &path));
        let mut bytes = fs::read(&entry).unwrap();
        bytes[72] ^= 1;
        fs::write(entry, bytes).unwrap();
        assert!(load(&store, &path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn distinct_non_utf8_paths_do_not_share_inventory_keys() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let store = Store {
            dir: PathBuf::new(),
            decoder: blake3::hash(b"decoder"),
            sequential_decoder: blake3::hash(b"decoder"),
            inventory_decoder: blake3::hash(b"decoder"),
        };
        let a = Path::new(OsStr::from_bytes(b"video-\xff.mp4"));
        let b = Path::new(OsStr::from_bytes(b"video-\xfe.mp4"));
        assert_eq!(a.to_string_lossy(), b.to_string_lossy());
        assert_ne!(key(&store, a), key(&store, b));
    }
}
