import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import subtitle_packet_review as review


class EvidenceUnitTests(unittest.TestCase):
    def row(self):
        return {"size": "3", "data": "\n00000000: 6100 62                                  a.b\n",
                "stream_index": 1, "pts": -1, "duration": 12, "flags": "K__",
                "data_hash": "SHA256:" + hashlib.sha256(b"a\0b").hexdigest()}

    def track(self, row, base="1/2"):
        stream = {"index": 1, "time_base": base, "codec_name": "subrip"}
        with patch.object(review, "probe", return_value={"packets": [row]}):
            return review.inspect_track(None, stream, 2)

    def test_native_rationals_and_binary_data(self):
        r = self.row()
        packets, timing = self.track(r)
        self.assertEqual(packets, [b"a\0b"])
        self.assertEqual((timing[0][0].numerator, timing[0][0].denominator), (-1, 2))
        r["pts"], r["duration"] = -2, 24
        self.assertEqual(timing, self.track(r, "1/4")[1])

    def test_invalid_packet_cannot_compare(self):
        for changes in ({"size": "4"}, {"data_hash": "SHA256:x"}, {"duration": 0},
                        {"data": "\n00000001: 61\n"}, {"side_data_list": [{}]},
                        {"stream_index": 2}, {"flags": "KC_"}):
            with self.subTest(changes=changes), self.assertRaises(review.Inconclusive):
                self.track(dict(self.row(), **changes))

    def test_no_empty_equality_and_track_limit(self):
        with patch.object(review, "probe", return_value={"packets": []}):
            with self.assertRaises(review.Inconclusive):
                review.inspect_track(None, {"index": 1, "codec_name": "subrip", "time_base": "1/2"}, 1)
        with patch.object(review, "probe", return_value={"streams": [{}] * 9}):
            with self.assertRaises(review.Inconclusive):
                review.inspect(None, 1)

    def test_snapshot_recheck(self):
        with tempfile.TemporaryDirectory() as d:
            a = Path(d) / "a.mkv"
            b = Path(d) / "b.mkv"
            a.write_bytes(b"old")
            b.write_bytes(b"old")
            def inspect(path, cap):
                if path.name == "right.mkv":
                    a.write_bytes(b"new")
                return [], {}
            with patch.object(review, "inspect", side_effect=inspect):
                out = review.compare(a, b)
            self.assertEqual(out["files"]["left"]["status"], "inconclusive")
            self.assertNotIn("tracks", out["files"]["left"])
            self.assertEqual(out["comparisons"], [])

    def test_missing_and_over_budget_input(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "input.mkv"
            p.write_bytes(b"1234")
            out = review.compare(p, p.with_suffix(".missing"), cap=3)
            self.assertEqual(out["files"]["left"]["reason"], "source size cap")
            self.assertEqual(out["files"]["right"]["status"], "inconclusive")
            self.assertEqual(out["comparisons"], [])


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "requires FFmpeg and ffprobe")
class RealSubtitleCliTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temp.cleanup)
        cls.root = Path(cls.temp.name)
        text = ("1\n00:00:01,000 --> 00:00:02,200\nOne abc:   0000 / α\n"
                "line 2\n\n2\n00:00:04,250 --> 00:00:04,750\nTwo\n")
        for name, value in [("a", text), ("b", text.replace("Two", "Due")),
                            ("shift", text.replace("01,", "02,").replace("02,200", "03,200")
                                     .replace("04,", "05,"))]:
            (cls.root / (name + ".srt")).write_text(value, encoding="utf-8")
        def encode(out, args):
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", *args, str(cls.root / out)],
                           check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=20)
        vid = ["-f", "lavfi", "-i", "color=size=16x16:rate=1:duration=1"]
        # Video at absolute index 0. Swap subtitle positions, include a duplicate
        # and a codec with incomparable style/configuration. UTF-8 payloads differ.
        encode("a.mkv", [*vid, "-i", str(cls.root/"a.srt"), "-i", str(cls.root/"b.srt"),
                         "-map", "0:v", "-map", "1:s", "-map", "2:s", "-map", "1:s",
                         "-c:v", "ffv1", "-c:s", "copy", "-c:s:2", "ass"])
        encode("b.mkv", [*vid, "-i", str(cls.root/"shift.srt"), "-i", str(cls.root/"a.srt"),
                         "-map", "0:v", "-map", "1:s", "-map", "2:s", "-map", "2:s",
                         "-metadata:s:s:1", "language=ita", "-c:v", "ffv1", "-c:s", "copy"])
        encode("v.mkv", [*vid, "-c:v", "ffv1"])

    def cli(self, a, b, *args):
        p = subprocess.run([sys.executable, str(Path(review.__file__).resolve()),
                            str(self.root / a), str(self.root / b), *args],
                           check=True, capture_output=True, timeout=40)
        return json.loads(p.stdout)

    def test_payload_and_timing_axes_and_reverse(self):
        for a, b, rev in [("a.mkv", "b.mkv", False), ("b.mkv", "a.mkv", True)]:
            out = self.cli(a, b)
            self.assertEqual(len(out["comparisons"]), 9)
            ordered = {(x["right_index"], x["left_index"]) if rev else
                       (x["left_index"], x["right_index"]): x for x in out["comparisons"]}
            for pair, axes in { (1, 2): (True, True), (1, 3): (True, True),
                                (1, 1): (True, False), (2, 2): (False, True),
                                (2, 1): (False, False)}.items():
                row = ordered[pair]
                self.assertEqual(row["status"], "compared")
                self.assertEqual((row["ordered_packet_payloads_equal"],
                                  row["ordered_presentation_times_and_durations_equal"]), axes)
            self.assertEqual(ordered[3, 1]["status"], "inconclusive")
            self.assertNotIn("ordered_packet_payloads_equal", ordered[3, 1])

    def test_probe_output_cap(self):
        with self.assertRaisesRegex(review.Inconclusive, "output cap"):
            review.probe(self.root / "a.mkv", ["-show_streams"], 16)

    def test_packet_cap_rejects_complete_prefix(self):
        out = self.cli("a.mkv", "b.mkv", "--max-packets", "1")
        self.assertTrue(all(x["status"] == "inconclusive" for x in out["comparisons"]))

    def test_absence_vs_incomplete(self):
        out = self.cli("v.mkv", "b.mkv")
        self.assertEqual(out["files"]["left"]["status"], "inventory_observed")
        self.assertEqual(out["files"]["left"]["tracks"], [])
        self.assertEqual(out["comparisons"], [])
        (self.root / "bad.mkv").write_bytes((self.root / "b.mkv").read_bytes()[:64])
        out = self.cli("bad.mkv", "b.mkv")
        self.assertEqual(out["files"]["left"]["status"], "inconclusive")
        self.assertEqual(out["comparisons"], [])


if __name__ == "__main__":
    unittest.main()
