//! Compact, independently versioned retrieval cues for scheduled 4 Hz pages.
//! No pixel data, native timestamps, fitted geometry or verified matches.
use super::{SpatialFrame, comparison::PreparedFrame, correspondence::Similarity, retrieval};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"UNCPSK01";
pub(super) const PROFILE: &[u8] = b"uncopy-sign-sketches-centered-4hz-v1";
const MAX_KEYS: usize = 2 * 192 * 4;
const MAX_PAGE: usize = 256;
const MAX_BYTES: usize = 8 + 32 + 8 + 2 + MAX_PAGE * (32 + 2 + MAX_KEYS * 2) + 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sample {
    // Sorted, distinct upright and gradient-oriented descriptor sign bands.
    pub keys: Vec<u16>,
    // Centered luminance signs in row-major order. Zero means uninformative.
    pub coarse: [u64; 4],
}

fn extract(frame: &SpatialFrame) -> Sample {
    let keys = retrieval::keys(&PreparedFrame::new(frame))
        .into_iter()
        .map(|key| u16::try_from(key).expect("15-bit descriptor key"))
        .collect();
    let (w, h) = (frame.width(), frame.height());
    let coarse = [1.0, 0.8, 0.625, 0.5].map(|scale| {
        let model = Similarity {
            a: scale,
            b: 0.0,
            tx: (w - 1) as f64 * (1.0 - scale) / 2.0,
            ty: (h - 1) as f64 * (1.0 - scale) / 2.0,
        };
        let values = retrieval::sketch(frame, w, h, model).and_then(retrieval::normalized);
        values.map_or(0, |v| {
            v.iter()
                .enumerate()
                .fold(0, |bits, (i, &x)| bits | (u64::from(x >= 0.0) << i))
        })
    });
    Sample { keys, coarse }
}

/// Opaque handle for loading a page without reloading source rasters.
/// The caller must establish that it still refers to the intended input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageKey([u8; 32]);

impl PageKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn to_bytes(self) -> [u8; 32] {
        self.0
    }

    fn path(self, root: &Path) -> PathBuf {
        let hash = blake3::Hash::from(self.0);
        root.join("spatial-sketches-v1")
            .join(format!("{}.ucsk", hash.to_hex()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SketchPage {
    key: PageKey,
    origin: f64,
    pub(super) samples: Vec<Sample>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid spatial sketch page")
}

impl SketchPage {
    /// Bind a page to ordered raster contents, dimensions and scheduled origin.
    /// No pathname or unvalidated file metadata participates in the key.
    pub fn identify(origin: f64, frames: &[SpatialFrame]) -> io::Result<PageKey> {
        if !origin.is_finite() || origin < 0.0 || !(1..=MAX_PAGE).contains(&frames.len()) {
            return Err(invalid());
        }
        let mut hash = blake3::Hasher::new();
        hash.update(PROFILE);
        hash.update(&origin.to_le_bytes());
        for frame in frames {
            hash.update(&[frame.width() as u8, frame.height() as u8]);
            hash.update(frame.pixels());
        }
        Ok(PageKey(*hash.finalize().as_bytes()))
    }

    pub fn extract(origin: f64, frames: &[SpatialFrame]) -> io::Result<Self> {
        Ok(Self {
            key: Self::identify(origin, frames)?,
            origin,
            samples: frames.iter().map(extract).collect(),
        })
    }

    pub fn key(&self) -> PageKey {
        self.key
    }

    pub fn origin_seconds(&self) -> f64 {
        self.origin
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Sync and publish an immutable page. Return its serialized byte count.
    pub fn save(&self, root: &Path) -> io::Result<usize> {
        let mut bytes = Vec::new();
        bytes.extend(MAGIC);
        bytes.extend(self.key.0);
        bytes.extend(self.origin.to_le_bytes());
        bytes.extend((self.samples.len() as u16).to_le_bytes());
        for sample in &self.samples {
            for bits in sample.coarse {
                bytes.extend(bits.to_le_bytes());
            }
            bytes.extend((sample.keys.len() as u16).to_le_bytes());
            for key in &sample.keys {
                bytes.extend(key.to_le_bytes());
            }
        }
        let sum = blake3::hash(&bytes);
        bytes.extend(sum.as_bytes());
        let path = self.key.path(root);
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        match file.persist_noclobber(path) {
            Ok(_) => {}
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                if Self::load(root, self.key)? != *self {
                    return Err(invalid());
                }
            }
            Err(error) => return Err(error.error),
        }
        Ok(bytes.len())
    }

    pub fn load(root: &Path, key: PageKey) -> io::Result<Self> {
        let mut bytes = Vec::new();
        File::open(key.path(root))?
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if !(82..=MAX_BYTES).contains(&bytes.len()) {
            return Err(invalid());
        }
        let (mut data, sum) = bytes.split_at(bytes.len() - 32);
        if blake3::hash(data).as_bytes() != sum || &take::<8>(&mut data)? != MAGIC {
            return Err(invalid());
        }
        if take::<32>(&mut data)? != key.0 {
            return Err(invalid());
        }
        let origin = f64::from_le_bytes(take(&mut data)?);
        let count = u16::from_le_bytes(take(&mut data)?) as usize;
        if !origin.is_finite() || origin < 0.0 || !(1..=MAX_PAGE).contains(&count) {
            return Err(invalid());
        }
        let mut samples = Vec::with_capacity(count);
        for _ in 0..count {
            let mut coarse = [0; 4];
            for bits in &mut coarse {
                *bits = u64::from_le_bytes(take(&mut data)?);
            }
            let n = u16::from_le_bytes(take(&mut data)?) as usize;
            if n > MAX_KEYS {
                return Err(invalid());
            }
            let mut keys = Vec::with_capacity(n);
            for _ in 0..n {
                let key = u16::from_le_bytes(take(&mut data)?);
                if key >= 32768 || keys.last().is_some_and(|&prev| key <= prev) {
                    return Err(invalid());
                }
                keys.push(key);
            }
            samples.push(Sample { keys, coarse });
        }
        if !data.is_empty() {
            return Err(invalid());
        }
        Ok(Self {
            key,
            origin,
            samples,
        })
    }
}

fn take<const N: usize>(data: &mut &[u8]) -> io::Result<[u8; N]> {
    let mut field = [0; N];
    data.read_exact(&mut field)?;
    Ok(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_identity_bounds_and_corruption() {
        let root = tempfile::tempdir().unwrap();
        let frames = vec![SpatialFrame::new(64, 64, vec![17; 4096]).unwrap(); 2];
        assert!(SketchPage::extract(0.0, &[]).is_err());
        assert!(SketchPage::identify(0.0, &vec![frames[0].clone(); 257]).is_err());
        assert!(SketchPage::identify(f64::NAN, &frames).is_err());
        let page = SketchPage::extract(0.125, &frames).unwrap();
        let key = page.key();
        assert_ne!(key, SketchPage::identify(0.0, &frames).unwrap());
        assert_ne!(key, SketchPage::identify(0.125, &frames[..1]).unwrap());
        assert_eq!(page.samples[0].coarse, [0; 4]);
        let dir = root.path();
        let size = page.save(dir).unwrap();
        assert_eq!(size, page.save(dir).unwrap());
        assert_eq!(page, SketchPage::load(dir, key).unwrap());
        let path = key.path(dir);
        let mut bytes = fs::read(&path).unwrap();
        bytes[50] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert!(SketchPage::load(dir, key).is_err());
        assert!(page.save(dir).is_err());
        fs::write(&path, &bytes[..size - 1]).unwrap();
        assert!(SketchPage::load(dir, key).is_err());
    }
}
