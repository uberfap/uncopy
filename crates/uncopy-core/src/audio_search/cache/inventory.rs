//! Path-keyed acoustic metadata hints. Never authoritative for new writes.
use super::*;
use std::time::UNIX_EPOCH;

const MAGIC: &[u8; 8] = b"UNCPAI01";
const SIZE: usize = 8 + 32 + 32 + 32 + 32;

fn hash_time(hash: &mut blake3::Hasher, time: SystemTime) {
    let (sign, duration) = match time.duration_since(UNIX_EPOCH) {
        Ok(value) => (0, value),
        Err(error) => (1, error.duration()),
    };
    hash.update(&[sign]);
    hash.update(&duration.as_secs().to_le_bytes());
    hash.update(&duration.subsec_nanos().to_le_bytes());
}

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
    hash.update(store.decoder.as_bytes());
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.finalize()
}

fn location(store: &Store, key: blake3::Hash) -> PathBuf {
    store
        .dir
        .join("audio-inventory-v1")
        .join(format!("{}.ucai", key.to_hex()))
}

pub(super) fn load(store: &Store, path: &Path) -> io::Result<Option<Identity>> {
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
        || &bytes[104..] != blake3::hash(&bytes[..104]).as_bytes()
    {
        return Err(invalid());
    }
    let meta = path.metadata()?;
    let stamp = metadata_stamp(&meta)?;
    if &bytes[40..72] != stamp.as_bytes() {
        return Ok(None);
    }
    Ok(Some(Identity {
        hash: blake3::Hash::from_bytes(bytes[72..104].try_into().unwrap()),
        len: meta.len(),
        modified: meta.modified()?,
        stamp,
    }))
}

pub(super) fn save(store: &Store, path: &Path, source: Identity) -> io::Result<()> {
    source.check(path)?;
    let key = key(store, path);
    let destination = location(store, key);
    let dir = destination.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut bytes = [0; SIZE];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..40].copy_from_slice(key.as_bytes());
    bytes[40..72].copy_from_slice(source.stamp.as_bytes());
    bytes[72..104].copy_from_slice(source.hash.as_bytes());
    let checksum = blake3::hash(&bytes[..104]);
    bytes[104..].copy_from_slice(checksum.as_bytes());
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
    fn inventory_rejects_changed_metadata_and_corrupt_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source");
        fs::write(&path, b"source").unwrap();
        let store = Store {
            dir: dir.path().join("cache"),
            decoder: blake3::hash(b"decoder"),
            validation: CacheValidation::Fast,
        };
        let source = identity(&path).unwrap();
        save(&store, &path, source).unwrap();
        assert!(load(&store, &path).unwrap() == Some(source));
        let other = Store {
            decoder: blake3::hash(b"other"),
            dir: store.dir.clone(),
            validation: CacheValidation::Fast,
        };
        assert!(load(&other, &path).unwrap().is_none());
        fs::write(&path, b"new source bytes").unwrap();
        assert!(load(&store, &path).unwrap().is_none());
        let entry = location(&store, key(&store, &path));
        let mut bytes = fs::read(&entry).unwrap();
        bytes[72] ^= 1;
        fs::write(entry, bytes).unwrap();
        assert!(load(&store, &path).is_err());
    }
}
