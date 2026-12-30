import unittest
import hashlib
import json
import shutil
import subprocess
import tempfile
from pathlib import Path

from detail_probe import SIDE, BYTES, metrics, positions, filter_graph, selections, frame, source_path, load_report_bytes


class DetailTests(unittest.TestCase):
    def test_identical_and_brightness_shift(self):
        a = bytes((40 + ((i//3) % SIDE)*2) % 200 for i in range(BYTES))
        same = metrics(a, a)
        self.assertEqual(same["rgb_mae_128"], 0)
        self.assertAlmostEqual(same["gradient_cosine"], 1)
        b = bytes(v+10 for v in a)
        shifted = metrics(a, b)
        self.assertAlmostEqual(shifted["rgb_mae_128"], 10)
        self.assertAlmostEqual(shifted["gradient_cosine"], 1)

    def test_same_coarse_blocks_different_detail(self):
        a = bytes(32 if (i//3)%2 == 0 else 224 for i in range(BYTES))
        b = bytes(256-v for v in a)
        vals = metrics(a, b)
        self.assertEqual(vals["rgb_mae_16"], 0)
        self.assertEqual(vals["rgb_mae_128"], 192)
        self.assertAlmostEqual(vals["gradient_cosine"], -1)

    def test_sample_selection(self):
        data = [(i, i+7) for i in range(100)]
        self.assertEqual(positions(data, 4), [data[i] for i in (12, 37, 62, 87)])
        self.assertEqual(positions(data[:3], 7), data[:3])

    def test_region_and_orientation(self):
        region = {"x": 8, "y": 0, "width": 48, "height": 64}
        graph = filter_graph(region, "ReflectVertical")
        self.assertIn("crop=192:256:32:0", graph)
        self.assertTrue(graph.endswith(",vflip"))
        with self.assertRaises(ValueError):
            filter_graph(dict(region, width=65), "Identity")

    @unittest.skipUnless(shutil.which("ffmpeg"), "requires FFmpeg")
    def test_generated_video_frame(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "fixture.mkv"
            original = bytes(32 if (i//3//4)%2 == 0 else 224 for i in range(BYTES))
            subprocess.run(
                ["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo",
                 "-pixel_format", "rgb24", "-video_size", f"{SIDE}x{SIDE}",
                 "-framerate", "8", "-i", "pipe:0", "-frames:v", "1",
                 "-c:v", "ffv1", "-pix_fmt", "bgr0", str(path)],
                input=original, capture_output=True, check=True, timeout=15)
            region = {"x": 0, "y": 0, "width": 64, "height": 64}
            a = frame(source_path(str(path)), 0, filter_graph(region, "Identity"))
            b = frame(source_path(str(path)), 0, filter_graph(region, "ReflectHorizontal"))
            self.assertEqual(len(a), BYTES)
            self.assertEqual(metrics(a, a)["rgb_mae_128"], 0)
            self.assertLess(metrics(a, b)["rgb_mae_16"], 1)
            self.assertGreater(metrics(a, b)["rgb_mae_128"], 100)

    def test_bound_report_replay_hashes_and_parses_one_exact_snapshot(self):
        report = {"schema_version":1,"visual_evidence_only":True,"matches":[]}
        review = {"review_schema_version":1,"source_match_count":0,"decisions":[]}
        with tempfile.TemporaryDirectory() as root:
            path=Path(root)/"report.json"
            raw=json.dumps(report,indent=2).encode()+b"\n"
            path.write_bytes(raw)
            parsed,digest=load_report_bytes(path)
            self.assertEqual(digest,hashlib.sha256(raw).hexdigest())
            self.assertEqual(parsed,report)
            bound={**review,"source_report_sha256":digest,"source_report_blake3":"a"*64}
            self.assertEqual(list(selections(parsed,bound,digest)),[])
            path.write_bytes(raw+b" ")
            changed,changed_digest=load_report_bytes(path)
            self.assertEqual(changed,parsed)
            with self.assertRaisesRegex(ValueError,"different report bytes"):
                list(selections(changed,bound,changed_digest))
            with self.assertRaisesRegex(ValueError,"re-export"):
                list(selections(parsed,{**review,"source_report_blake3":"a"*64},digest))
            with self.assertRaisesRegex(ValueError,"different report bytes"):
                list(selections(parsed,{**review,"source_report_sha256":None},digest))

    def test_review_cannot_silently_point_at_other_record(self):
        report = {"schema_version": 1, "visual_evidence_only": True, "matches": [{
            "left": "a", "right": "b", "transform": "Identity", "spatial_match": "FullFrame",
            "rate": 1, "offset_seconds": 0, "mean_rgb_error": 2,
            "left_interval": {"start_seconds": 0, "end_seconds": 1},
            "right_interval": {"start_seconds": 0, "end_seconds": 1}}]}
        d = dict(report["matches"][0], match_index=0, verdict="confirmed",
                 left_interval=[0, 1], right_interval=[0, 1])
        review = {"review_schema_version": 1, "source_match_count": 1, "decisions": [d]}
        self.assertEqual(len(list(selections(report, review))), 1)
        d["right"] = "c"
        with self.assertRaises(ValueError):
            list(selections(report, review))


if __name__ == "__main__":
    unittest.main()
