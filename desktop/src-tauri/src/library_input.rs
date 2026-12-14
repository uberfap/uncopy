//! Visual library reports can be much larger than pair reports. Project only
//! review fields while hashing the original JSON bytes, including whitespace.
//! Never extract a name or follow a path supplied by a compressed stream.
use crate::sessions::HashReader;
use flate2::{Compression, bufread::GzDecoder, write::GzEncoder};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
    path::Path,
};
use uncopy_review::model::{self, Evidence};

const MAX_JSON: u64 = 512 * 1024 * 1024;
const BUFFER: usize = 128 * 1024;

fn read_file<T>(
    path: &Path,
    limit: u64,
    read: impl FnOnce(&mut dyn Read) -> Result<T, String>,
) -> Result<T, String> {
    let source = File::open(path).map_err(|e| e.to_string())?;
    if !source.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Select a regular report file.".into());
    }
    let mut buffer = BufReader::with_capacity(BUFFER, source);
    let gzip = buffer
        .fill_buf()
        .map_err(|e| e.to_string())?
        .starts_with(&[0x1f, 0x8b]);
    if !gzip {
        let mut stream = buffer.take(limit + 1);
        let result = read(&mut stream);
        if stream.limit() == 0 {
            return Err("Library report exceeds the import limit (512 MiB).".into());
        }
        return result;
    }
    // Ask for one extra byte. A truncated prefix ending in valid JSON
    // must not be accepted as the complete contents of a larger archive.
    let mut stream = GzDecoder::new(buffer).take(limit + 1);
    let result = read(&mut stream);
    if stream.limit() == 0 {
        return Err("Expanded library report exceeds the import limit (512 MiB).".into());
    }
    let value = result?;
    // The JSON reader consumes through EOF, including gzip CRC validation.
    let mut tail = stream.into_inner().into_inner();
    if !tail.fill_buf().map_err(|e| e.to_string())?.is_empty() {
        return Err("Unexpected data after the gzip report.".into());
    }
    Ok(value)
}

pub fn load(path: &Path) -> Result<(Evidence, String, String), String> {
    read_file(path, MAX_JSON, |source| {
        let mut reader = HashReader::new(source);
        let report = model::load_reader(BufReader::with_capacity(BUFFER, &mut reader))?;
        let (key, digest) = reader.finish();
        Ok((report, key, digest))
    })
}

/// The input is the library report that the user picked. Compare its bytes
/// to the open session and verify the completed gzip before publication.
pub fn compress(source: &Path, destination: &Path, expected: &str) -> Result<u64, String> {
    if destination.try_exists().map_err(|e| e.to_string())? {
        return Err("Choose a new file. The destination already exists.".into());
    }
    let dir = destination
        .parent()
        .ok_or("Missing destination directory.")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    read_file(source, MAX_JSON, |input| {
        let mut encoder = GzEncoder::new(temp.as_file_mut(), Compression::default());
        let mut reader = HashReader::new(input.take(MAX_JSON + 1));
        let size = io::copy(&mut reader, &mut encoder).map_err(|e| e.to_string())?;
        if size > MAX_JSON {
            return Err("Report exceeds the 512 MiB archive limit.".into());
        }
        if reader.finish().1 != expected {
            return Err("The selected report changed. Reopen it before exporting.".into());
        }
        encoder
            .finish()
            .map_err(|e| e.to_string())?
            .sync_all()
            .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    let actual = read_file(temp.path(), MAX_JSON, |input| {
        let mut reader = HashReader::new(input);
        io::copy(&mut reader, &mut io::sink()).map_err(|e| e.to_string())?;
        Ok(reader.finish().1)
    })?;
    if actual != expected {
        return Err("Compressed report did not pass verification.".into());
    }
    let bytes = temp.as_file().metadata().map_err(|e| e.to_string())?.len();
    temp.persist_noclobber(destination)
        .map_err(|e| e.error.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    const JSON:&[u8]=br#"  {"schema_version":1,"visual_evidence_only":true,"uncopy_version":"test","sampling_hz":8,"videos":[],"matches":[],"partial_videos":[],"issues":[],"suppressed_lookups":0}
 "#;
    fn packed() -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(JSON).unwrap();
        encoder.finish().unwrap()
    }
    #[test]
    fn gzip_preserves_exact_review_and_detail_identity_and_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("library.json");
        let archive = dir.path().join("renamed.json.gz");
        fs::write(&raw, JSON).unwrap();
        let (_, key, digest) = load(&raw).unwrap();
        compress(&raw, &archive, &digest).unwrap();
        let (_, other, actual) = load(&archive).unwrap();
        assert_eq!(key, other);
        assert_eq!(digest, actual);
        assert_eq!(actual, blake3::hash(JSON).to_hex().as_str());
        let bytes = fs::read(&archive).unwrap();
        assert!(compress(&raw, &archive, &digest).is_err());
        assert_eq!(fs::read(&archive).unwrap(), bytes);
        let dest = dir.path().join("new.gz");
        fs::write(&raw, b"changed").unwrap();
        assert!(compress(&raw, &dest, &digest).is_err());
        assert!(!dest.exists());
        compress(&archive, &dest, &digest).unwrap();
        assert_eq!(load(&dest).unwrap().1, key);
    }
    #[test]
    fn plain_report_enforces_the_same_expanded_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, JSON).unwrap();
        assert!(
            read_file(&path, JSON.len() as u64, |r| model::load_reader(
                BufReader::new(r)
            ))
            .is_ok()
        );
        assert!(
            read_file(&path, JSON.len() as u64 - 1, |r| model::load_reader(
                BufReader::new(r)
            ))
            .is_err()
        );
        // Even valid JSON followed by excess whitespace must be rejected.
        fs::write(&path, [JSON, b"   "].concat()).unwrap();
        assert!(
            read_file(&path, JSON.len() as u64, |r| model::load_reader(
                BufReader::new(r)
            ))
            .is_err()
        );
    }

    #[test]
    fn gzip_rejects_bad_crc_truncation_trailing_bytes_and_overflow() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.gz");
        let bytes = packed();
        let mut corrupt = bytes.clone();
        corrupt[bytes.len() - 8] ^= 1;
        for data in [
            corrupt,
            bytes[..bytes.len() - 3].to_vec(),
            [bytes.clone(), vec![1]].concat(),
            bytes.repeat(2),
        ] {
            fs::write(&path, data).unwrap();
            assert!(load(&path).is_err());
        }
        fs::write(&path, bytes).unwrap();
        assert!(
            read_file(&path, JSON.len() as u64 - 1, |r| model::load_reader(
                BufReader::new(r)
            ))
            .is_err()
        );
        assert!(
            read_file(&path, JSON.len() as u64, |r| model::load_reader(
                BufReader::new(r)
            ))
            .is_ok()
        );
    }
}
