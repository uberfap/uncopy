//! Enumerate streams without claiming that their contents match.
//! Use only a bounded local ffprobe invocation and hash the source before
//! and after the probe. No arbitrary metadata strings are requested.

use crate::{excerpts::content_identity, media_process};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
    process::Command,
};

const MAX_STREAMS: usize = 1024;
const MAX_OUTPUT: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Video,
    Audio,
    Subtitle,
    Attachment,
    Data,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    /// Container stream index, not the ordinal within one media type.
    pub index: u32,
    pub kind: Kind,
    pub codec: Option<String>,
    /// Reported stream duration, not container duration or decoded extent.
    pub duration_seconds: Option<f64>,
    pub attached_picture: bool,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inventory {
    path: PathBuf,
    digest: [u8; 32],
    byte_len: u64,
    streams: Vec<Stream>,
}

impl Inventory {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    pub fn byte_len(&self) -> u64 {
        self.byte_len
    }

    pub fn streams(&self) -> &[Stream] {
        &self.streams
    }

    /// Check current content, not just pathname or modification time.
    pub fn revalidate(&self) -> io::Result<()> {
        let identity = content_identity(&self.path)?;
        if identity.hash_key() != self.digest || identity.byte_len() != self.byte_len {
            return Err(io::Error::other("track inventory source changed"));
        }
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid ffprobe stream inventory",
    )
}

fn parse_stream(fields: &BTreeMap<&str, &str>) -> io::Result<Stream> {
    let get = |key| fields.get(key).copied().ok_or_else(invalid);
    let index = get("index")?.parse().map_err(|_| invalid())?;
    let kind = match get("codec_type")? {
        "video" => Kind::Video,
        "audio" => Kind::Audio,
        "subtitle" => Kind::Subtitle,
        "attachment" => Kind::Attachment,
        "data" => Kind::Data,
        _ => Kind::Unknown,
    };
    let codec = match fields.get("codec_name").copied() {
        None | Some("N/A" | "unknown") => None,
        Some(value) => {
            if value.is_empty()
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                return Err(invalid());
            }
            Some(value.to_owned())
        }
    };
    let duration_seconds = match fields.get("duration").copied() {
        None | Some("N/A") => None,
        Some(value) => {
            let duration = value.parse::<f64>().map_err(|_| invalid())?;
            if !duration.is_finite() || duration < 0.0 {
                return Err(invalid());
            }
            Some(duration)
        }
    };
    let attached_picture = match get("DISPOSITION:attached_pic")? {
        "0" => false,
        "1" => true,
        _ => return Err(invalid()),
    };
    let optional_positive = |key| -> io::Result<Option<u32>> {
        match fields.get(key).copied() {
            None | Some("N/A" | "0") => Ok(None),
            Some(value) => {
                let n = value.parse::<u32>().map_err(|_| invalid())?;
                Ok((n != 0).then_some(n))
            }
        }
    };
    let channel_layout = match fields.get("channel_layout").copied() {
        None | Some("N/A" | "unknown") => None,
        Some(value) if !value.is_empty() && value.len() <= 256 => Some(value.to_owned()),
        _ => return Err(invalid()),
    };
    Ok(Stream {
        index,
        kind,
        codec,
        duration_seconds,
        attached_picture,
        sample_rate: optional_positive("sample_rate")?,
        channels: optional_positive("channels")?,
        channel_layout,
    })
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Stream>> {
    if bytes.len() > MAX_OUTPUT {
        return Err(invalid());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let mut fields = None;
    let mut streams = BTreeMap::new();
    for line in text.lines() {
        match line {
            "[STREAM]" if fields.is_none() => fields = Some(BTreeMap::new()),
            "[/STREAM]" => {
                let stream = parse_stream(&fields.take().ok_or_else(invalid)?)?;
                if streams.len() >= MAX_STREAMS || streams.insert(stream.index, stream).is_some() {
                    return Err(invalid());
                }
            }
            _ => {
                let fields = fields.as_mut().ok_or_else(invalid)?;
                let (key, value) = line.split_once('=').ok_or_else(invalid)?;
                if !matches!(
                    key,
                    "index"
                        | "codec_type"
                        | "codec_name"
                        | "duration"
                        | "DISPOSITION:attached_pic"
                        | "sample_rate"
                        | "channels"
                        | "channel_layout"
                ) || fields.insert(key, value).is_some()
                {
                    return Err(invalid());
                }
            }
        }
    }
    if fields.is_some() || streams.is_empty() {
        return Err(invalid());
    }
    Ok(streams.into_values().collect())
}

/// Enumerate metadata for a regular local file. A successful inventory
/// is not a decode check, a match result or a proof of track retention.
/// Full source hashing twice is intentional; the resulting identity can
/// be revalidated before presenting evidence. Like other local probes,
/// this is not a security guarantee against adversarial concurrent edits.
pub fn inspect(path: &Path) -> io::Result<Inventory> {
    let path = path.canonicalize()?;
    if !path.is_file() {
        return Err(io::Error::other("track inventory requires a regular file"));
    }
    let before = content_identity(&path)?;
    let mut command = Command::new("ffprobe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-show_entries",
            "stream=index,codec_type,codec_name,duration,sample_rate,channels,channel_layout:stream_disposition=attached_pic",
            "-of",
            "default",
        ])
        .arg(&path);
    let output = media_process::capture(&mut command, MAX_OUTPUT)?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(io::Error::other("ffprobe stream inventory failed"));
    }
    let streams = parse(&output.stdout)?;
    if content_identity(&path)? != before {
        return Err(io::Error::other("source changed during stream inventory"));
    }
    Ok(Inventory {
        path,
        digest: before.hash_key(),
        byte_len: before.byte_len(),
        streams,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: &str = "[STREAM]\nindex=0\ncodec_name=ffv1\ncodec_type=video\nduration=N/A\nDISPOSITION:attached_pic=0\n[/STREAM]\n";
    const AUDIO: &str = "[STREAM]\nindex=2\ncodec_name=pcm_s16le\ncodec_type=audio\nduration=2.500000\nDISPOSITION:attached_pic=0\n[/STREAM]\n";

    #[test]
    fn inventory_preserves_unknown_duration_and_sorted_stream_indices() {
        let streams = parse(format!("{AUDIO}{VIDEO}").as_bytes()).unwrap();
        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].kind, Kind::Video);
        assert_eq!(streams[0].duration_seconds, None);
        assert_eq!(streams[1].index, 2);
        assert_eq!(streams[1].duration_seconds, Some(2.5));
        assert_eq!(streams[1].codec.as_deref(), Some("pcm_s16le"));
    }

    #[test]
    fn attachment_and_subtitle_are_not_visual_or_audio_matches() {
        let input = format!(
            "{VIDEO}{}{}",
            AUDIO
                .replace("index=2", "index=3")
                .replace("codec_type=audio", "codec_type=subtitle"),
            VIDEO
                .replace("index=0", "index=4")
                .replace("DISPOSITION:attached_pic=0", "DISPOSITION:attached_pic=1")
        );
        let streams = parse(input.as_bytes()).unwrap();
        assert_eq!(streams[1].kind, Kind::Subtitle);
        assert!(streams[2].attached_picture);
    }

    #[test]
    fn malformed_or_incomplete_inventory_is_not_an_empty_success() {
        assert!(parse(b"").is_err());
        assert!(parse(format!("{VIDEO}{VIDEO}").as_bytes()).is_err());
        assert!(parse(VIDEO.replace("[/STREAM]", "").as_bytes()).is_err());
        assert!(parse(AUDIO.replace("2.500000", "NaN").as_bytes()).is_err());
        assert!(parse(VIDEO.replace("index=0", "index=0\nindex=1").as_bytes()).is_err());
        assert!(parse(VIDEO.replace("DISPOSITION:attached_pic=0", "").as_bytes()).is_err());
    }
}
