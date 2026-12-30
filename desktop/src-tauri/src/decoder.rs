//! Two independent pull-based FFmpeg streams. Only contiguous forward reads
//! reuse a child. Seeking, looping and reverse blocks restart at a precise time.
use crate::{frame, model::Region};
use std::{
    io::{BufRead, BufReader, Read},
    process::Child,
    sync::{
        Mutex,
        mpsc::{self, Receiver, SyncSender},
    },
    time::Duration,
};

pub fn filters(region: Option<Region>, transform: &str) -> Result<String, String> {
    let mut prefix = String::new();
    if let Some(Region {
        x,
        y,
        width,
        height,
    }) = region
    {
        if width == 0
            || height == 0
            || u16::from(x) + u16::from(width) > 64
            || u16::from(y) + u16::from(height) > 64
        {
            return Err("Invalid crop in evidence report.".into());
        }
        if width != 64 || height != 64 {
            prefix = format!("crop=iw*{width}/64:ih*{height}/64:iw*{x}/64:ih*{y}/64:exact=1,");
        }
    }
    prefix.push_str(match transform {
        "Rotate90Clockwise" => "transpose=clock,",
        "Rotate180" => "hflip,vflip,",
        "Rotate270Clockwise" => "transpose=cclock,",
        "ReflectHorizontal" => "hflip,",
        "ReflectVertical" => "vflip,",
        "ReflectMainDiagonal" => "transpose=clock,hflip,",
        "ReflectAntiDiagonal" => "transpose=clock,vflip,",
        _ => "",
    });
    Ok(prefix)
}

const MAX_FRAME: usize = 8 << 20;
type Reply = Result<Vec<u8>, String>;
type Request = (usize, SyncSender<Reply>);

struct Stream {
    session: String,
    source_id: u32,
    path: String,
    filter: String,
    next: f64,
    request: SyncSender<Request>,
}

static LANES: [Mutex<Option<Stream>>; 2] = [Mutex::new(None), Mutex::new(None)];

pub fn stop(session: &str) {
    for lane in &LANES {
        if let Ok(mut slot) = lane.lock()
            && slot.as_ref().is_some_and(|s| s.session == session)
        {
            *slot = None;
        }
    }
}

pub struct Block {
    pub session: String,
    pub lane: usize,
    pub source_id: u32,
    pub path: String,
    pub prefix: String,
    pub seconds: f64,
    pub step: f64,
    pub count: usize,
}

impl Block {
    pub fn read(self) -> Reply {
        if !(1..=6).contains(&self.count)
            || !(0.001..=2.0).contains(&self.step)
            || !self.seconds.is_finite()
            || self.seconds < 0.0
        {
            return Err("Invalid preview request.".into());
        }
        let filter = format!(
            "fps={:.9}:start_time=0:round=near,{}scale=1920:1080:force_original_aspect_ratio=decrease:force_divisible_by=2,pad=1920:1080:(ow-iw)/2:(oh-ih)/2,setsar=1",
            1.0 / self.step,
            self.prefix
        );
        let mut slot = LANES
            .get(self.lane)
            .ok_or("Unknown preview lane")?
            .lock()
            .map_err(|_| "Preview worker unavailable")?;
        let (reply, result) = mpsc::sync_channel(1);
        let next = self.seconds + self.step * self.count as f64;
        let reuse = slot.as_mut().is_some_and(|stream| {
            stream.session == self.session
                && stream.source_id == self.source_id
                && stream.path == self.path
                && stream.filter == filter
                && (stream.next - self.seconds).abs() < 0.000001
                && stream.request.try_send((self.count, reply.clone())).is_ok()
        });
        if reuse {
            slot.as_mut().unwrap().next = next;
        } else {
            *slot = None;
            let child = frame::input(&self.path, self.seconds)?
                .args([
                    "-vf",
                    &filter,
                    "-c:v",
                    "mjpeg",
                    "-q:v",
                    "2",
                    "-threads",
                    "2",
                    "-pix_fmt",
                    "yuvj420p",
                    "-f",
                    "image2pipe",
                    "pipe:1",
                ])
                .spawn()
                .map_err(|e| format!("Could not start FFmpeg: {e}"))?;
            let (request, incoming) = mpsc::sync_channel(1);
            request
                .send((self.count, reply))
                .map_err(|_| "Preview worker closed")?;
            std::thread::spawn(move || serve(child, incoming));
            *slot = Some(Stream {
                session: self.session,
                source_id: self.source_id,
                path: self.path,
                filter,
                next,
                request,
            });
        }
        drop(slot);
        result
            .recv_timeout(frame::TIMEOUT + Duration::from_secs(1))
            .map_err(|_| "Preview worker stopped")?
    }
}

// Read only FFmpeg's own MJPEG output with fixed encoder parameters. The
// entropy stream escapes 0xff, so an unescaped ff d9 terminates a frame.
fn jpeg(input: &mut impl BufRead) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    while data.len() < MAX_FRAME {
        let remaining = (MAX_FRAME - data.len()) as u64;
        if input
            .by_ref()
            .take(remaining)
            .read_until(0xd9, &mut data)
            .ok()?
            == 0
        {
            break;
        }
        if data.ends_with(&[0xff, 0xd9]) {
            return data.starts_with(&[0xff, 0xd8]).then_some(data);
        }
    }
    None
}

fn serve(mut child: Child, requests: Receiver<Request>) {
    let stdout = child.stdout.take().expect("piped FFmpeg output");
    let (send, frames) = mpsc::sync_channel(2);
    std::thread::spawn(move || {
        let mut input = BufReader::new(stdout);
        while let Some(bytes) = jpeg(&mut input) {
            if send.send(bytes).is_err() {
                break;
            }
        }
    });
    // Idle expiry also covers a webview reload without a stop message.
    while let Ok((count, reply)) = requests.recv_timeout(Duration::from_secs(10)) {
        let deadline = std::time::Instant::now() + frame::TIMEOUT;
        let mut packet = Vec::new();
        for _ in 0..count {
            let Ok(bytes) =
                frames.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            else {
                let _ = reply.send(Err(
                    "FFmpeg timed out or reached the end of the source.".into()
                ));
                let _ = child.kill();
                let _ = child.wait();
                return;
            };
            packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            packet.extend(bytes);
        }
        if reply.send(Ok(packet)).is_err() {
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crop_precedes_rotation_and_rejects_out_of_bounds() {
        let mut region = Region {
            x: 8,
            y: 4,
            width: 48,
            height: 56,
        };
        assert_eq!(
            filters(Some(region), "Rotate90Clockwise").unwrap(),
            "crop=iw*48/64:ih*56/64:iw*8/64:ih*4/64:exact=1,transpose=clock,"
        );
        region.x = 250;
        assert!(filters(Some(region), "Identity").is_err());
    }
    #[test]
    #[ignore = "requires FFmpeg"]
    fn generated_handle_change_restarts_even_with_identical_source_path() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("chosen.mkv");
        assert!(
            std::process::Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=c=gray:s=64x64:r=8:d=2",
                    "-c:v",
                    "ffv1"
                ])
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let block = |source_id, seconds| Block {
            session: "same-path-new-id".into(),
            lane: 1,
            source_id,
            path: path.to_str().unwrap().into(),
            prefix: String::new(),
            seconds,
            step: 0.125,
            count: 1,
        };
        block(41, 0.).read().unwrap();
        assert_eq!(LANES[1].lock().unwrap().as_ref().unwrap().source_id, 41);
        block(42, 0.125).read().unwrap();
        assert_eq!(LANES[1].lock().unwrap().as_ref().unwrap().source_id, 42);
        stop("same-path-new-id");
    }

    #[test]
    #[cfg(unix)]
    #[ignore = "requires FFmpeg"]
    fn generated_replacement_at_same_path_never_reuses_previous_handle_stream() {
        use std::{fs, process::Command};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("selected.mkv");
        let replacement = root.path().join("replacement.mkv");
        for (color, dest) in [("red", &path), ("blue", &replacement)] {
            assert!(
                Command::new("ffmpeg")
                    .args([
                        "-nostdin",
                        "-v",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        &format!("color=c={color}:s=64x64:r=8:d=2"),
                        "-c:v",
                        "ffv1"
                    ])
                    .arg(dest)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let path_string = path.to_str().unwrap().to_owned();
        let block = |session: &str, id, seconds| Block {
            session: session.into(),
            lane: 0,
            source_id: id,
            path: path_string.clone(),
            prefix: String::new(),
            seconds,
            step: 0.125,
            count: 1,
        };
        let original = block("replace-handle", 1, 0.).read().unwrap();
        // Keep the old FFmpeg child open while a newly admitted source now
        // occupies the same pathname. A contiguous request must restart.
        fs::rename(&replacement, &path).unwrap();
        let after = block("replace-handle", 2, 0.125).read().unwrap();
        stop("replace-handle");
        let fresh = block("fresh-handle", 2, 0.125).read().unwrap();
        stop("fresh-handle");
        assert_ne!(original, after);
        assert_eq!(after, fresh);
    }

    #[test]
    fn separates_frames_and_rejects_truncation() {
        let mut input = &[
            255, 216, 217, 255, 0, 217, 255, 217, 255, 216, 255, 217, 255, 216,
        ][..];
        assert_eq!(jpeg(&mut input).unwrap().len(), 8);
        assert_eq!(jpeg(&mut input).unwrap().len(), 4);
        assert!(jpeg(&mut input).is_none());
    }
}
