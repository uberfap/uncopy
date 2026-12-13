import unittest

from check_spatial_matrix import EXPECTED, REQUIRED_COMBINED, SIMPLE, failures


def rows():
    return [
        {"seed": str(seed), "size": str(size), "case": case, "profile": profile,
         "inliers": "8" if required else "0",
         "max_grid_error_px": "0.5" if required else "",
         "correct": "true" if required or case == "unrelated" else "false"}
        for seed, size, case, profile in sorted(EXPECTED)
        for required in [case in SIMPLE or
                         (case == "rotation_90" and profile == "quarter_turns") or
                         (case == "combined" and profile == "upright" and
                          (seed, size) in REQUIRED_COMBINED)]
    ]


class SpatialMatrixGate(unittest.TestCase):
    def test_baseline(self):
        self.assertEqual(failures(rows()), [])

    def test_missing_and_duplicate(self):
        data = rows()
        self.assertTrue(failures(data[1:]))
        self.assertTrue(failures(data + data[:1]))

    def test_required_case_cannot_disappear(self):
        data = rows()
        row = next(r for r in data if r["case"] == "identity")
        row.update(inliers="0", max_grid_error_px="", correct="false")
        self.assertTrue(failures(data))

    def test_wrong_fit_and_negative(self):
        data = rows()
        row = next(r for r in data if r["case"] == "combined")
        row.update(inliers="8", max_grid_error_px="8", correct="false")
        self.assertTrue(failures(data))
        data = rows()
        row = next(r for r in data if r["case"] == "unrelated")
        row.update(inliers="8", max_grid_error_px="0.5", correct="false")
        self.assertTrue(failures(data))


if __name__ == "__main__":
    unittest.main()
