//! Replay an existing assignment in the verifier's own coordinate system.
//! Only the two explicitly located source paths are passed in by the viewer.
use crate::gallery::GALLERY;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Mutex};
use uncopy_core::spatial_features::{
    SPATIAL_FRAME_SIZES, SpatialFrame,
    correspondence::Similarity,
    temporal::{AlignedPair, verify_aligned_sequence},
    timestamps::{
        MAX_NATIVE_FRAMES, TimestampedFrame, decode_dense_spatial_batch,
        decode_timestamped_spatial_batch,
    },
};

static ACTIVE: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
struct Source {
    source_id: u32,
    blake3: String,
    size_bytes: u64,
}

impl Source {
    fn check(&self) -> Result<String, String> {
        GALLERY.revalidate_pair(self.source_id, &self.blake3, self.size_bytes)
    }
}

#[derive(Deserialize)]
struct Time {
    pts: i64,
    time_base_num: u32,
    time_base_den: u32,
}

impl Time {
    fn matches(&self, frame: &TimestampedFrame) -> bool {
        self.pts == frame.pts
            && self.time_base_num == frame.time_base_num
            && self.time_base_den == frame.time_base_den
    }
}

#[derive(Deserialize)]
pub struct Replay {
    left: Source,
    right: Source,
    edge: usize,
    query_start: f64,
    target_seek: f64,
    query: Vec<Time>,
    target: Vec<Time>,
    indices: Vec<usize>,
    model: [f64; 4],
}

#[derive(Serialize)]
pub struct Raster {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl From<&SpatialFrame> for Raster {
    fn from(frame: &SpatialFrame) -> Self {
        Self {
            width: frame.width(),
            height: frame.height(),
            pixels: frame.pixels().to_vec(),
        }
    }
}

impl Replay {
    fn validate(&self) -> Result<(), String> {
        let n = self.query.len();
        if !SPATIAL_FRAME_SIZES.contains(&self.edge)
            || !(5..=32).contains(&n)
            || self.indices.len() != n
            || !(n..=MAX_NATIVE_FRAMES).contains(&self.target.len())
            || self.indices.iter().any(|&i| i >= self.target.len())
            || self.indices.windows(2).any(|w| w[0] >= w[1])
            || [self.target_seek, self.query_start]
                .iter()
                .any(|v| !v.is_finite() || *v < 0.0)
            || self.model.iter().any(|v| !v.is_finite())
            || !(0.25..=4.0).contains(&self.model[0].hypot(self.model[1]))
        {
            return Err("Invalid spatial replay request.".into());
        }
        Ok(())
    }

    pub fn render(self) -> Result<Vec<[Raster; 2]>, String> {
        self.validate()?;
        let _slot = ACTIVE
            .try_lock()
            .map_err(|_| "A spatial comparison is already loading.")?;
        let left = self.left.check()?;
        let right = self.right.check()?;
        if left == right {
            return Err("Choose two distinct local source recordings.".into());
        }
        let query = decode_timestamped_spatial_batch(
            Path::new(&left),
            self.query_start,
            self.query.len(),
            self.edge,
        )
        .map_err(|e| e.to_string())?;
        let target = decode_dense_spatial_batch(
            Path::new(&right),
            self.target_seek,
            self.target.len(),
            self.edge,
        )
        .map_err(|e| e.to_string())?;
        if query.len() != self.query.len()
            || target.len() != self.target.len()
            || !self.query.iter().zip(&query).all(|(t, f)| t.matches(f))
            || !self.target.iter().zip(&target).all(|(t, f)| t.matches(f))
        {
            return Err("Decoded timestamps or time bases differ from this report.".into());
        }
        let pairs = query
            .iter()
            .zip(&self.indices)
            .map(|(q, &index)| {
                let t = &target[index];
                AlignedPair {
                    left_seconds: q.seconds(),
                    right_seconds: t.seconds(),
                    left: &q.frame,
                    right: &t.frame,
                }
            })
            .collect::<Vec<_>>();
        let [a, b, tx, ty] = self.model;
        let checked = verify_aligned_sequence(&pairs, Similarity { a, b, tx, ty })
            .map_err(|e| e.to_string())?;
        if !checked.accepted {
            return Err(
                "The selected model did not pass pixel and motion checks on replay.".into(),
            );
        }
        if self.left.check()? != left || self.right.check()? != right {
            return Err("Source binding changed while decoding.".into());
        }
        Ok(pairs
            .iter()
            .map(|p| [p.left.into(), p.right.into()])
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rejects_invalid_geometry_and_assignments_before_source_access() {
        let source = json!({"source_id":0,"size_bytes":1,"blake3":"invalid"});
        let times = (0..5)
            .map(|pts| json!({"pts":pts,"time_base_num":1,"time_base_den":4}))
            .collect::<Vec<_>>();
        let mut replay: Replay = serde_json::from_value(json!({
            "left":source,"right":source,"edge":64,"query_start":0,"target_seek":0,
            "query":times,"target":times,"indices":[0,1,2,3,4],"model":[1,0,0,0]
        }))
        .unwrap();
        replay.validate().unwrap();
        replay.indices[4] = 5;
        assert!(replay.validate().is_err());
        replay.indices[4] = 3;
        assert!(replay.validate().is_err());
        replay.indices[4] = 4;
        replay.model[0] = 0.0;
        assert!(replay.validate().is_err());
    }

    #[test]
    fn replay_compares_exact_pts_and_time_base_not_float_seconds() {
        let time = Time {
            pts: 1,
            time_base_num: 1,
            time_base_den: 8,
        };
        let mut frame = TimestampedFrame {
            pts: 1,
            time_base_num: 1,
            time_base_den: 8,
            frame: SpatialFrame::new(64, 64, vec![0; 64 * 64]).unwrap(),
        };
        assert!(time.matches(&frame));
        frame.pts = 2;
        frame.time_base_den = 16;
        assert!(!time.matches(&frame));
    }

    #[test]
    #[ignore = "requires FFmpeg"]
    fn generated_rotated_samples_require_exact_clocks_and_passing_motion() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let dir = tempfile::tempdir().unwrap();
        let make = |name: &str, filter: &str| {
            let path = dir.path().join(name);
            let mut child = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "gray",
                    "-video_size",
                    "64x64",
                    "-framerate",
                    "4",
                    "-i",
                    "pipe:0",
                    "-vf",
                    filter,
                    "-c:v",
                    "ffv1",
                ])
                .arg(&path)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            let mut pipe = child.stdin.take().unwrap();
            for frame in 0..20u32 {
                let mut seed = 1000 + frame * 937;
                let grid: [u8; 256] = std::array::from_fn(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                });
                let pixels: [u8; 4096] = std::array::from_fn(|i| grid[i / 256 * 16 + (i % 64) / 4]);
                pipe.write_all(&pixels).unwrap();
            }
            drop(pipe);
            assert!(child.wait().unwrap().success());
            let bytes = std::fs::read(&path).unwrap();
            let digest = blake3::hash(&bytes).to_hex().to_string();
            let choice = GALLERY
                .register_pair(&path, &digest, bytes.len() as u64)
                .unwrap();
            json!({"located":path,"source_id":choice.id,"blake3":digest,"size_bytes":bytes.len()})
        };
        let left = make("query.mkv", "null");
        let right = make("target.mkv", "transpose=clock");
        let times = |frames: Vec<TimestampedFrame>| {
            frames.iter().map(|t|json!({"pts":t.pts,"time_base_num":t.time_base_num,"time_base_den":t.time_base_den})).collect::<Vec<_>>()
        };
        let query = times(
            decode_timestamped_spatial_batch(
                Path::new(left["located"].as_str().unwrap()),
                0.,
                20,
                64,
            )
            .unwrap(),
        );
        let target = times(
            decode_dense_spatial_batch(Path::new(right["located"].as_str().unwrap()), 0., 20, 64)
                .unwrap(),
        );
        let request = || {
            serde_json::from_value::<Replay>(json!({
            "left":left,"right":right,"edge":64,"query_start":0,"target_seek":0,
            "query":query,"target":target,"indices":(0..20).collect::<Vec<_>>(),"model":[0,1,63,0]
        })).unwrap()
        };
        let frames = request().render().unwrap();
        assert_eq!(frames.len(), 20);
        for [query, target] in frames {
            assert_eq!(query.pixels[0], target.pixels[63]);
        }
        let mut stale = request();
        stale.target[3].pts += 1;
        assert!(stale.render().err().unwrap().contains("timestamps"));
        let mut wrong = request();
        wrong.model = [1., 0., 0., 0.];
        assert!(wrong.render().err().unwrap().contains("motion"));
    }
}
