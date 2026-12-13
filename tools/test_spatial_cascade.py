import unittest

from check_spatial_cascade import ENCODED_MISSES, EXPECTED, failures


def rows(encoded):
    result = []
    for seed, size, case in sorted(EXPECTED):
        fit = case != "unrelated" and not (
            encoded and case == "combined" and (seed, size) in ENCODED_MISSES)
        result.append({
            "seed": str(seed), "size": str(size), "case": case,
            "encoded": str(encoded).lower(), "attempts": "1" if fit else "2",
            "profile": "upright" if fit else "", "inliers": "8" if fit else "0",
            "max_grid_error_px": "0.5" if fit else "",
            "pixel_correlation": "0.92" if fit else "",
            "correct": "true" if fit or case == "unrelated" else "false",
        })
    return result


class CascadeGate(unittest.TestCase):
    def test_baselines(self):
        for encoded in (False, True):
            self.assertEqual(failures(rows(encoded), encoded), [])

    def test_missing_and_wrong_fit(self):
        data = rows(False)
        self.assertTrue(failures(data[1:], False))
        data[0].update(max_grid_error_px="8")
        self.assertTrue(failures(data, False))

    def test_negative_fit(self):
        data = rows(True)
        row = next(r for r in data if r["case"] == "unrelated")
        row.update(attempts="1", profile="upright", inliers="8",
                   max_grid_error_px="0.5", pixel_correlation="0.92")
        self.assertTrue(failures(data, True))

    def test_unexpected_encoded_miss(self):
        data = rows(True)
        row = next(r for r in data if r["case"] == "identity")
        row.update(attempts="2", profile="", inliers="0",
                   max_grid_error_px="", pixel_correlation="", correct="false")
        self.assertTrue(failures(data, True))


if __name__ == "__main__":
    unittest.main()
