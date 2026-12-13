"""Stable ordinary evidence comparisons exclude only non-evidence metadata."""
import unittest

from visual_profiles import ORDINARY_FIELDS, ordinary_differences


class ReleaseParityTest(unittest.TestCase):
    def test_metadata_not_compared(self):
        a = dict.fromkeys(ORDINARY_FIELDS, [])
        b = {**a, "uncopy_version": "0.6.0-alpha.4", "metrics": {"elapsed_seconds": 1}}
        c = {**a, "uncopy_version": "0.6.0-alpha.5", "metrics": {"elapsed_seconds": 2}}
        self.assertEqual(ordinary_differences(b, c), [])

    def test_match_and_group_differences(self):
        a = dict.fromkeys(ORDINARY_FIELDS, [])
        b = {**a, "matches": [{"rate": 1}], "review_groups": [{"member_match_indices": [0]}]}
        self.assertEqual(ordinary_differences(a, b), ["matches", "review_groups"])

    def test_missing_field_fails_even_when_missing_on_both(self):
        a = dict.fromkeys(ORDINARY_FIELDS, [])
        del a["issues"]
        self.assertEqual(ordinary_differences(a, a), ["issues"])


if __name__ == "__main__":
    unittest.main()
