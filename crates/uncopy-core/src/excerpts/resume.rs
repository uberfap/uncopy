//! Experimental durable raw-grid records. These are not completed fingerprints.
//! Each record covers an owned half-open interval and a one-second lookbehind.
use super::*;
use std::fs::{self, File};
use std::io::{BufWriter, Write};

const MAGIC: &[u8; 8] = b"UNCPRG01";
const HEADER_BYTES: usize = 8 + 32 + 4 * 3;
const CHECKSUM_BYTES: usize = 32;
pub(super) const MIN_WINDOW: u32 = 5;
pub(super) const MAX_WINDOW: u32 = 120;
const MAX_DURATION: u32 = 6 * 60 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    start: u32,
    end: u32,
    hz: u32,
}

impl Window {
    fn decode_start(self) -> u32 {
        self.start.saturating_sub(1)
    }

    fn count(self) -> usize {
        ((self.end - self.decode_start()) * self.hz) as usize
    }

    fn overlap(self) -> usize {
        ((self.start - self.decode_start()) * self.hz) as usize
    }

    fn header(self, key: blake3::Hash) -> [u8; HEADER_BYTES] {
        let mut header = [0; HEADER_BYTES];
        header[..8].copy_from_slice(MAGIC);
        header[8..40].copy_from_slice(key.as_bytes());
        header[40..44].copy_from_slice(&self.start.to_le_bytes());
        header[44..48].copy_from_slice(&self.end.to_le_bytes());
        header[48..52].copy_from_slice(&self.hz.to_le_bytes());
        header
    }

    fn bytes(self) -> usize {
        HEADER_BYTES + self.count() * (8 + GRID_BYTES) + CHECKSUM_BYTES
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn plan(duration: f64, seconds: u32, hz: u32) -> io::Result<Vec<Window>> {
    if !duration.is_finite()
        || duration.fract() != 0.0
        || !(1.0..=f64::from(MAX_DURATION)).contains(&duration)
        || !(MIN_WINDOW..=MAX_WINDOW).contains(&seconds)
        || ![STANDARD_HZ, DENSE_HZ].contains(&hz)
    {
        return Err(invalid("unsupported resumable duration, window size or cadence"));
    }
    let duration = duration as u32;
    Ok((0..duration)
        .step_by(seconds as usize)
        .map(|start| Window {
            start,
            end: (start + seconds).min(duration),
            hz,
        })
        .collect())
}

struct Record {
    times: Vec<f64>,
    raw: Vec<u8>,
}

impl Record {
    fn validate(&self, window: Window) -> io::Result<()> {
        if self.times.len() != window.count()
            || self.raw.len() != window.count() * GRID_BYTES
        {
            return Err(invalid("incomplete raw checkpoint"));
        }
        // FFmpeg showinfo reports pts_time with limited significant digits.
        // The fresh decoder checks exact integer PTS independently. Here
        // reject impossible stored times while preserving the original values.
        for (i, &time) in self.times.iter().enumerate() {
            let expected = f64::from(window.decode_start()) + i as f64 / f64::from(window.hz);
            let tolerance = if expected >= 10_000.0 {
                0.051
            } else if expected >= 1_000.0 {
                0.0051
            } else if expected >= 100.0 {
                0.00051
            } else {
                0.000_1
            };
            if !time.is_finite()
                || time < 0.0
                || (time - expected).abs() > tolerance
                || (i > 0 && self.times[i - 1] >= time)
            {
                return Err(invalid("invalid raw checkpoint timestamps"));
            }
        }
        Ok(())
    }

    fn matches_overlap(&self, previous: &Self, window: Window) -> bool {
        let n = window.overlap();
        n == 0
            || (previous.times.len() >= n
                && previous.raw.len() >= n * GRID_BYTES
                && self.times[..n] == previous.times[previous.times.len() - n..]
                && self.raw[..n * GRID_BYTES]
                    == previous.raw[previous.raw.len() - n * GRID_BYTES..])
    }

    fn append(
        &self,
        window: Window,
        times: &mut Vec<f64>,
        spool: &mut impl Write,
    ) -> io::Result<()> {
        self.validate(window)?;
        let n = window.overlap();
        times.extend_from_slice(&self.times[n..]);
        spool.write_all(&self.raw[n * GRID_BYTES..])
    }
}

fn checkpoint_path(root: &Path, window: Window) -> PathBuf {
    root.join(format!("{:05}-{:05}.ucrg", window.start, window.end))
}

fn read_record(path: &Path, key: blake3::Hash, window: Window) -> io::Result<Record> {
    let file = File::open(path)?;
    if file.metadata()?.len() != window.bytes() as u64 {
        return Err(invalid("raw checkpoint length mismatch"));
    }
    let mut bytes = Vec::with_capacity(window.bytes());
    file.take(window.bytes() as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() != window.bytes()
        || bytes[..HEADER_BYTES] != window.header(key)
        || blake3::hash(&bytes[..bytes.len() - CHECKSUM_BYTES]).as_bytes()
            != &bytes[bytes.len() - CHECKSUM_BYTES..]
    {
        return Err(invalid("raw checkpoint identity or checksum mismatch"));
    }
    let payload = HEADER_BYTES + window.count() * 8;
    let times = bytes[HEADER_BYTES..payload]
        .chunks_exact(8)
        .map(|time| f64::from_le_bytes(time.try_into().unwrap()))
        .collect();
    let raw = bytes[payload..bytes.len() - CHECKSUM_BYTES].to_vec();
    let record = Record { times, raw };
    record.validate(window)?;
    Ok(record)
}

fn publish_record(
    root: &Path,
    key: blake3::Hash,
    window: Window,
    record: &Record,
) -> io::Result<()> {
    record.validate(window)?;
    fs::create_dir_all(root)?;
    let mut temporary = tempfile::NamedTempFile::new_in(root)?;
    let mut digest = blake3::Hasher::new();
    {
        let mut output = BufWriter::with_capacity(256 * 1024, temporary.as_file_mut());
        let header = window.header(key);
        output.write_all(&header)?;
        digest.update(&header);
        for time in &record.times {
            let bytes = time.to_le_bytes();
            output.write_all(&bytes)?;
            digest.update(&bytes);
        }
        output.write_all(&record.raw)?;
        digest.update(&record.raw);
        output.write_all(digest.finalize().as_bytes())?;
        output.flush()?;
    }
    temporary.as_file().sync_all()?;
    temporary
        .persist(checkpoint_path(root, window))
        .map_err(|error| error.error)?;
    Ok(())
}

pub(super) fn cleanup(root: &Path, windows: &[Window]) {
    // Do not recursively delete a user-provided directory. Concurrent readers
    // may lose a checkpoint but can recompute it; completed fingerprints remain.
    for &window in windows {
        let _ = fs::remove_file(checkpoint_path(root, window));
    }
    let _ = fs::remove_dir(root);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(window: Window) -> Record {
        let samples = window.count();
        let times = (0..samples)
            .map(|i| f64::from(window.decode_start()) + i as f64 / f64::from(window.hz))
            .collect();
        let raw = (0..samples)
            .flat_map(|i| {
                let value = (window.decode_start() as usize * window.hz as usize + i) as u8;
                std::iter::repeat_n(value, GRID_BYTES)
            })
            .collect();
        Record { times, raw }
    }

    #[test]
    fn exact_window_ownership_and_bounds() {
        let windows = plan(13.0, 5, 8).unwrap();
        assert_eq!(windows.len(), 3);
        assert_eq!(windows.iter().map(|w| w.count() - w.overlap()).sum::<usize>(), 104);
        assert_eq!(windows[1].decode_start(), 4);
        assert_eq!(windows[2].end, 13);
        assert!(plan(12.5, 5, 8).is_err());
        assert!(plan(12.0, 0, 8).is_err());
        assert!(plan(22_000.0, 5, 8).is_err());
    }

    #[test]
    fn binary_checkpoint_roundtrip_and_corruption() {
        let root = tempfile::tempdir().unwrap();
        let key = blake3::hash(b"source profile cadence");
        let window = plan(12.0, 5, 8).unwrap()[0];
        let expected = record(window);
        publish_record(root.path(), key, window, &expected).unwrap();
        let path = checkpoint_path(root.path(), window);
        let got = read_record(&path, key, window).unwrap();
        assert_eq!(expected.times, got.times);
        assert_eq!(expected.raw, got.raw);
        assert!(read_record(&path, blake3::hash(b"other"), window).is_err());
        let mut bytes = fs::read(&path).unwrap();
        bytes[HEADER_BYTES + 100] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert!(read_record(&path, key, window).is_err());
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(read_record(&path, key, window).is_err());
    }

    #[test]
    fn overlap_and_assembly_preserve_exact_global_grids() {
        let windows = plan(13.0, 5, 8).unwrap();
        let mut times = Vec::new();
        let mut raw = Vec::new();
        let mut previous = None;
        for &window in &windows {
            let current = record(window);
            if let Some(previous) = &previous {
                assert!(current.matches_overlap(previous, window));
            }
            current.append(window, &mut times, &mut raw).unwrap();
            previous = Some(current);
        }
        let expected = record(Window { start: 0, end: 13, hz: 8 });
        assert_eq!(times, expected.times);
        assert_eq!(raw, expected.raw);
        let mut altered = record(windows[1]);
        altered.raw[0] ^= 1;
        assert!(!altered.matches_overlap(&record(windows[0]), windows[1]));
        altered.times[0] += 0.01;
        assert!(altered.validate(windows[1]).is_err());
    }
}
