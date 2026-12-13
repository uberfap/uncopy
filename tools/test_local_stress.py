"""Verify the stress gate rejects relationship-level regressions."""
import unittest

from local_stress import regression_failures


class LocalStressGateTest(unittest.TestCase):
    def report(self, misses=(), negatives=(), **extra):
        return {
            "candidate": {
                "missed_pairs": list(misses),
                "flagged_negative_pairs": list(negatives),
                "local_diagnostics": {"skipped_budget": False},
            },
            **extra,
        }

    def test_explicit_known_miss(self):
        pair = ["source.mp4", "inset.mp4"]
        row = self.report([pair])
        self.assertEqual(regression_failures(row, [pair], True), [])
        self.assertTrue(regression_failures(row, strict=True))
        self.assertEqual(regression_failures(self.report(), [pair], True), [])

    def test_equal_recall_can_hide_regression(self):
        previous_miss = ["a.mp4", "b.mp4"]
        new_miss = ["c.mp4", "d.mp4"]
        row = self.report([new_miss], new_missed_pairs=[new_miss])
        self.assertTrue(regression_failures(row, [previous_miss], True))
        self.assertTrue(regression_failures(row))

    def test_negative_alert_and_parity(self):
        self.assertTrue(regression_failures(
            self.report(negatives=[["a", "b"]]), strict=True))
        self.assertTrue(regression_failures(
            self.report(new_negative_pairs=[["a", "b"]])))
        self.assertTrue(regression_failures(self.report(ordinary_evidence_equal=False)))
        self.assertTrue(regression_failures(self.report(worker_evidence_equal=False)))

    def test_required_complete_shard_cap(self):
        pair = ["source.mp4", "inset.mp4"]
        row = self.report([pair])
        row["shard_sweep"] = {
            "8": {"measurement": self.report()["candidate"],
                  "ordinary_evidence_equal": True}
        }
        self.assertEqual(regression_failures(row, [pair], True, [8]), [])
        row["shard_sweep"]["8"]["measurement"]["missed_pairs"] = [pair]
        self.assertTrue(regression_failures(row, [pair], True, [8]))
        self.assertTrue(regression_failures(row, [pair], True, [4]))

    def test_skipped_budget(self):
        row = self.report()
        row["candidate"]["local_diagnostics"]["skipped_budget"] = True
        self.assertTrue(regression_failures(row))


if __name__ == "__main__":
    unittest.main()
