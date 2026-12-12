import unittest

from detail_probe import SIDE, BYTES, metrics, positions, filter_graph, selections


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
