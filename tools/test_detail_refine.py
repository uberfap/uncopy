import unittest
from unittest.mock import patch
from pathlib import Path

from detail_probe import BYTES, SIDE
from detail_refine import choose, offsets, refine, summarize


class RefineTests(unittest.TestCase):
    def test_offsets(self):
        self.assertEqual(offsets(4), [-0.25, -0.125, 0, 0.125, 0.25])
        self.assertEqual(offsets(8), [-0.125, -0.0625, 0, 0.0625, 0.125])

    def test_choose_never_uses_validation(self):
        trials = [{"offset_seconds": shift, "complete": True,
                   "calibration": {"gradient_cosine": c},
                   "validation": {"gradient_cosine": v}}
                  for shift, c, v in [(0, .6, .9), (.125, .8, .1)]]
        self.assertEqual(choose(trials)["offset_seconds"], .125)
        trials[1]["complete"] = False
        self.assertIsNone(choose(trials))

    def test_undefined_gradient_not_silently_excluded(self):
        result = summarize([{"gradient_cosine": None, "rgb_mae_128": 0},
                            {"gradient_cosine": 1, "rgb_mae_128": 2}])
        self.assertIsNone(result["gradient_cosine"])
        self.assertEqual(result["rgb_mae_128"], 1)

    def test_shared_time_shift_improves_held_out_samples(self):
        a = bytes(32 if (i//3)%2 == 0 else 224 for i in range(BYTES))
        b = bytes(256-v for v in a)
        region = {"x": 0, "y": 0, "width": 64, "height": 64}
        points = [(float(i), float(i)) for i in range(1, 8)]
        item = (0, "confirmed", {"left": "a", "right": "b",
                "transform": "Identity", "sampling_hz": 4,
                "left_region": region, "right_region": region,
                "aligned_positions": points})
        baseline = {"median": {"gradient_cosine": -1},
                    "samples": [{"left_time": x, "right_time": y} for x, y in points]}
        def decode(path, time, graph):
            self.assertIn(str(SIDE), graph)
            return a if path == Path("a") or time % 1 == .125 else b
        with patch("detail_refine.source_path", side_effect=Path):
            result = refine(item, baseline, 10.0, decoder=decode)
        self.assertTrue(result["complete"])
        self.assertEqual(result["chosen_offset_seconds"], .125)
        self.assertAlmostEqual(result["validation_gain"], 2)
        self.assertEqual(result["trials"][0]["calibration"]["sample_count"], 4)
        self.assertEqual(result["trials"][0]["validation"]["sample_count"], 3)

    def test_ties_prefer_zero_shift(self):
        trials = [{"offset_seconds": s, "complete": True,
                   "calibration": {"gradient_cosine": .8}} for s in offsets(4)]
        self.assertEqual(choose(trials)["offset_seconds"], 0)


if __name__ == "__main__":
    unittest.main()
