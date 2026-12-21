import unittest

from adversarial_segments import compare_segments


def records(*pairs, mode="visual", reverse=False):
    def record(left, right, seconds):
        if reverse:
            left, right = right, left
        if mode == "acoustic":
            return {
                "left_start_seconds": left,
                "right_start_seconds": right,
                "duration_seconds": seconds,
            }
        return {
            "left_interval": {"start_seconds": left, "end_seconds": left + seconds},
            "right_interval": {"start_seconds": right, "end_seconds": right + seconds},
        }

    return {
        "direct_records": [{"index": n, "swapped": reverse} for n in range(len(pairs))],
        "evidence": {"matches": [record(*p) for p in pairs]},
    }


class SegmentTruth(unittest.TestCase):
    def test_overlap_direction_and_wrong_offset(self):
        section = records((0, 5, 3), (0, 0, 3), mode="acoustic", reverse=True)
        result = compare_segments("HL", "acoustic", section)
        self.assertEqual(result["expected"][0]["overlap_seconds"], 3)
        self.assertEqual(result["records_outside_truth"], [
            {"record_index": 1, "kind": "wrong_offset", "seconds_outside_truth": 3},
        ])

    def test_reordered_scene_coverage_is_not_one_match(self):
        section = records((0, 4, 4), (0.25, 4.25, 3), (8, 0, 3))
        result = compare_segments("AJ", "visual", section)
        self.assertEqual(
            [x["overlap_seconds"] for x in result["expected"]], [4, 0, 3, 0]
        )
        self.assertEqual(result["records_outside_truth"], [])

    def test_crossing_unique_replacement_is_overextension(self):
        section = records((0, 0, 16))
        result = compare_segments("AN", "visual", section)
        self.assertEqual([x["overlap_seconds"] for x in result["expected"]], [7, 7])
        self.assertEqual(result["records_outside_truth"], [
            {"record_index": 0, "kind": "overextended", "seconds_outside_truth": 2},
        ])

    def test_offset_tolerance_does_not_forgive_endpoint_overextension(self):
        section = records((0, 5, 3.025))
        result = compare_segments("HL", "visual", section)
        self.assertAlmostEqual(result["records_outside_truth"][0]["seconds_outside_truth"], 0.025)


if __name__ == "__main__":
    unittest.main()
