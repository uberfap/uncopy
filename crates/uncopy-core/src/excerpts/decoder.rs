//! Decode policy and streaming timestamp/progress collection.
use super::*;
use std::io::BufRead;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HardwareAcceleration {
    #[default]
    Software,
    Auto,
    D3d11va,
    Qsv,
    Cuda,
    Vaapi,
}

impl HardwareAcceleration {
    fn argument(self) -> &'static str {
        match self {
            Self::Software => "none",
            Self::Auto => "auto",
            Self::D3d11va => "d3d11va",
            Self::Qsv => "qsv",
            Self::Cuda => "cuda",
            Self::Vaapi => "vaapi",
        }
    }
}

/// Experimental decoding choices use separate cache identities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecodeOptions {
    /// Combine downscaling and RGB conversion in one filter stage.
    pub scale_first: bool,
    pub hardware: HardwareAcceleration,
}

impl DecodeOptions {
    pub(super) fn signature(self, hash: &mut blake3::Hasher) {
        // Preserve the reference software cache namespace.
        if self != Self::default() {
            hash.update(b"uncopy-decode-profile-v1");
            hash.update(&[u8::from(self.scale_first)]);
            hash.update(self.hardware.argument().as_bytes());
        }
    }

    pub(super) fn configure(self, command: &mut Command) {
        if self.hardware != HardwareAcceleration::Software {
            command.args(["-hwaccel", self.hardware.argument()]);
        }
    }

    pub(super) fn filter(self, hz: u32) -> String {
        let scale = if self.scale_first {
            "scale=64:64:flags=area,format=rgb24"
        } else {
            "format=rgb24,scale=64:64:flags=area"
        };
        format!(
            r"setpts=PTS-STARTPTS,select=isnan(prev_selected_t)+gt(floor(t*{hz})\,floor(prev_selected_t*{hz})),{scale},showinfo=checksum=0"
        )
    }
}

pub(super) struct DecodeContext<'a, 'b> {
    pub options: DecodeOptions,
    pub stage: &'a Stage<'b>,
}

/// Drain stderr while FFmpeg is running. Keep exact sampled timestamps,
/// but only a bounded diagnostic tail instead of all showinfo lines.
pub(super) fn collect_timestamps(
    mut input: impl BufRead,
    mut progress: impl FnMut(f64, usize),
) -> io::Result<(Vec<f64>, String)> {
    let mut times = Vec::new();
    let mut tail = std::collections::VecDeque::new();
    let mut last = Instant::now();
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim_end_matches(['\r', '\n']);
        if let Some(time) = line
            .split_once("pts_time:")
            .and_then(|(_, tail)| tail.split_whitespace().next())
            .and_then(|value| value.parse::<f64>().ok())
        {
            times.push(time);
            if times.len() == 1 || last.elapsed() >= Duration::from_millis(500) {
                progress(time, times.len());
                last = Instant::now();
            }
        } else {
            if tail.len() == 32 {
                tail.pop_front();
            }
            tail.push_back(line.to_owned());
        }
    }
    if let Some(&time) = times.last() {
        progress(time, times.len());
    }
    Ok((times, tail.into_iter().collect::<Vec<_>>().join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_stream_keeps_exact_pts_and_reports_final_progress() {
        let input = b"header\n[showinfo] n:0 pts_time:0\n[showinfo] n:1 pts_time:0.137\nwarning\n[showinfo] n:2 pts_time:0.281\n";
        let mut events = Vec::new();
        let (times, tail) = collect_timestamps(&input[..], |t, n| events.push((t, n))).unwrap();
        assert_eq!(times, vec![0.0, 0.137, 0.281]);
        assert_eq!(events.first(), Some(&(0.0, 1)));
        assert_eq!(events.last(), Some(&(0.281, 3)));
        assert_eq!(tail, "header\nwarning");
        let (times, tail) =
            collect_timestamps(&b"bad path \xff\npts_time:0.25\n"[..], |_, _| {}).unwrap();
        assert_eq!(times, vec![0.25]);
        assert!(tail.contains('\u{fffd}'));
    }

    #[test]
    fn reference_cache_key_unchanged_and_experimental_profiles_distinct() {
        let key = |options: DecodeOptions| {
            let mut hash = blake3::Hasher::new();
            hash.update(b"existing identity");
            options.signature(&mut hash);
            hash.finalize()
        };
        let reference = key(DecodeOptions::default());
        assert_eq!(reference, blake3::hash(b"existing identity"));
        let scaled = key(DecodeOptions {
            scale_first: true,
            ..Default::default()
        });
        let hardware = key(DecodeOptions {
            hardware: HardwareAcceleration::D3d11va,
            ..Default::default()
        });
        assert_ne!(reference, scaled);
        assert_ne!(reference, hardware);
        assert_ne!(scaled, hardware);
    }
}
