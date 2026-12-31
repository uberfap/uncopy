import copy
import unittest

from evidence import compare, evaluate, maximum_matching, review_groups


def candidate(left="a", right="b", start=0, target=10, score=2):
    def interval(t):
        return {"start_seconds": t, "end_seconds": t + 2, "coverage": 0.1}
    return {"left": left, "right": right, "left_interval": interval(start),
            "right_interval": interval(target), "rate": 1, "offset_seconds": target - start,
            "transform": "Identity", "spatial_match": "FullFrame", "review": {"score": score}}


def report(matches):
    return {"schema_version": 1, "uncopy_version": "test", "visual_evidence_only": True,
            "sampling_hz": 4, "videos": [{"path": p} for p in ("a", "b", "c", "d")],
            "partial_videos": [], "timeline_recovered": [], "issues": [], "matches": matches,
            "suppressed_lookups": 0, "suppressed_rate_groups": 0,
            "metrics": {"matching": [{"sampling_hz": 4, "index_seconds": 1, "query_seconds": 2,
                                     "query_samples": 10, "rgb_comparisons": 20,
                                     "offset_candidates": 2, "suppressed_lookups": 0}]}}


def labels():
    return {"schema_version": 1, "pairs": [
        {"left": "a", "right": "b", "stratum": "short", "intervals": [
            {"left_interval": [0, 2], "right_interval": [10, 12], "rate": 1,
             "offset_seconds": 10, "transform": "Identity"}]},
        {"left": "a", "right": "c", "stratum": "negative", "intervals": []}]}


class EvaluationTests(unittest.TestCase):
    def test_group_export_audit_and_ties(self):
        items = [candidate(start=0, target=0), candidate(start=1, target=10),
                 candidate(start=20, target=11), candidate(start=21.75, target=30),
                 candidate(right="c", start=0, target=0)]
        for item, rank in zip(items, [2, 1, 1, 4, 1]):
            item["review"]["pair_rank"] = rank
        r = report(items)
        result = review_groups(r, details=True)
        self.assertEqual(result["group_count"], 3)
        self.assertEqual(result["singleton_groups"], 2)
        self.assertEqual(result["largest_group"], 3)
        self.assertEqual(result["groups_with_top_rank_ties"], 1)
        self.assertIsNone(result["native_export_matches"])
        group = result["review_groups"][0]
        self.assertEqual(group["representative_match_index"], 1)
        self.assertEqual(group["member_match_indices"], [0, 1, 2])
        self.assertEqual(group["top_rank_count"], 2)
        self.assertEqual(group["left_union_seconds"], 5)
        self.assertEqual(group["right_union_seconds"], 5)
        r["review_groups"] = result["review_groups"]
        self.assertTrue(review_groups(r)["native_export_matches"])
        group["member_match_indices"].append(4)
        self.assertFalse(review_groups(r)["native_export_matches"])

    def test_empty_groups(self):
        r = report([])
        r["review_groups"] = []
        self.assertTrue(review_groups(r)["native_export_matches"])
        self.assertEqual(review_groups(r)["largest_group"], 0)

    def test_assignment_uses_augmenting_path(self):
        self.assertEqual(maximum_matching([[0, 1], [0]]), 2)
        self.assertEqual(maximum_matching([[0], [0], []]), 1)
        self.assertEqual(maximum_matching([]), 0)

    def test_duplicates_wrong_alignment_negatives_and_unlabeled(self):
        wrong = candidate()
        wrong["offset_seconds"] = 20
        result = evaluate(report([candidate(), candidate(score=1), wrong,
                                  candidate(right="c"), candidate(right="d")]),
                          labels(), [0, 2, 3])
        low, middle, high = result["curve"]
        self.assertEqual((low["tp"], low["fp"], low["fn"]), (1, 3, 0))
        self.assertEqual((middle["tp"], middle["fp"], middle["fn"]), (1, 2, 0))
        self.assertEqual((high["tp"], high["fp"], high["fn"]), (0, 0, 1))
        self.assertEqual(low["negative_pair_false_alert_rate"], 1)
        self.assertIsNone(high["precision"])
        self.assertEqual(result["unlabeled_predictions"], 1)

    def test_reverse_path_order_and_rotation(self):
        match = candidate("b", "a", 10, 0)
        match["transform"] = "Rotate270Clockwise"
        truth = labels()
        truth["pairs"][0]["intervals"][0]["transform"] = "Rotate90Clockwise"
        result = evaluate(report([match]), truth, [0])
        self.assertEqual(result["curve"][0]["tp"], 1)

    def test_partial_and_missing_are_not_false_negatives(self):
        r = report([candidate()])
        r["partial_videos"] = [{"path": "b"}]
        r["videos"] = [{"path": "a"}, {"path": "b"}]
        result = evaluate(r, labels(), [0])
        self.assertFalse(result["complete"])
        self.assertEqual(result["scored_pairs"], 0)
        self.assertEqual(result["excluded_predictions"], 1)
        self.assertEqual(result["curve"][0]["fn"], 0)
        self.assertIsNone(result["curve"][0]["recall"])

    def test_wrong_temporal_direction_and_duplicate_labels(self):
        r = report([candidate()])
        r["matches"][0]["rate"] = -1
        self.assertEqual(evaluate(r, labels(), [0])["curve"][0]["tp"], 0)
        truth = labels()
        truth["pairs"].append(truth["pairs"][0])
        with self.assertRaises(ValueError):
            evaluate(r, truth, [0])

    def test_independent_pass_parity(self):
        for key in ("photometric", "reverse", "rotation", "local"):
            with self.subTest(key=key):
                a = report([])
                a[key] = {"matches": [{"rate": -1}, {"rate": 1}], "suppressed_lookups": 0}
                b = copy.deepcopy(a)
                b[key]["matches"].reverse()
                b[key].update(elapsed_seconds=2, normalized_bytes=100)
                self.assertTrue(compare(a, b)["evidence_equal"])
                b[key]["matches"].append({"rate": -1})
                diff = compare(a, b)["evidence_changes"]
                self.assertEqual(diff[key + ".matches"]["added"], 1)
                b[key]["matches"].pop()
                b[key]["suppressed_lookups"] = 1
                self.assertIn(key, compare(a, b)["evidence_changes"])
                b[key]["suppressed_lookups"] = 0
                b[key]["matches"][0]["rate"] = -1
                self.assertFalse(compare(a, b)["evidence_equal"])

    def test_local_timing_changes_do_not_change_evidence(self):
        a, b = report([]), report([])
        a["local"] = {"matches": [], "generated_bins": 4,
                      "timings": {"feature_seconds": 0.1}}
        b["local"] = {"matches": [], "generated_bins": 4,
                      "timings": {"feature_seconds": 0.2}}
        self.assertTrue(compare(a, b)["evidence_equal"])
        b["local"]["generated_bins"] = 5
        self.assertFalse(compare(a, b)["evidence_equal"])

    def test_missing_skipped_and_malformed_passes(self):
        a, b = report([]), report([])
        b["photometric"] = {"matches": [], "skipped_budget": True}
        self.assertFalse(compare(a, b)["evidence_equal"])
        a["photometric"] = {"matches": [], "skipped_budget": False}
        self.assertFalse(compare(a, b)["evidence_equal"])
        for invalid in (None, {}, {"matches": {}}, {"matches": [42]}):
            b["reverse"] = invalid
            with self.assertRaises(ValueError):
                compare(a, b)

    def test_parity_distinguishes_diagnostics_from_evidence(self):
        a = report([candidate()])
        a["partial_videos"] = [{"path": "b", "samples": 48, "reason": "first decoder address"}]
        a["issues"] = [{"path": "b", "error": "first decoder address"}]
        b = copy.deepcopy(a)
        b["partial_videos"][0]["reason"] = "different decoder address"
        b["issues"][0]["error"] = "different decoder address"
        result = compare(a, b)
        self.assertTrue(result["evidence_equal"])
        self.assertEqual(len(result["diagnostic_changes"]), 2)
        b["partial_videos"][0]["samples"] -= 1
        self.assertFalse(compare(a, b)["evidence_equal"])

    def test_parity_ignores_order_and_new_pruning_counters(self):
        a = report([candidate(), candidate(right="c")])
        b = copy.deepcopy(a)
        b["matches"].reverse()
        b["metrics"]["matching"][0].update(tree_pruned_memberships=90,
                                          tree_leaf_memberships=10, posting_candidates=2)
        result = compare(a, b)
        self.assertTrue(result["evidence_equal"])
        self.assertFalse(result["invariant_counter_changes"])
        self.assertEqual(result["matching_passes"][0]["pruned_membership_fraction"], 0.9)
        b["matches"][0]["review"]["score"] += 1
        b["metrics"]["matching"][0]["rgb_comparisons"] += 1
        result = compare(a, b)
        self.assertFalse(result["evidence_equal"])
        self.assertEqual(result["evidence_changes"]["matches"]["removed"], 1)
        self.assertEqual(len(result["invariant_counter_changes"]), 1)

    def test_scope_comparison_detects_withheld_and_replay_changes(self):
        original = report([])
        changed = copy.deepcopy(original)
        changed["withheld_fine_motion_runs"] = 1
        self.assertIn("withheld_fine_motion_runs", compare(original, changed)["evidence_changes"])
        for key, data in (("saturation_replay", {"unresolved": True, "skipped_budget_pairs": 1}),
                          ("crop_adaptive", {"unresolved": False, "budget_limited": True,
                                             "uninspected_sources": 2})):
            with self.subTest(key=key):
                changed = copy.deepcopy(original)
                changed[key] = data
                self.assertIn(key + ".present", compare(original, changed)["evidence_changes"])
                updated = copy.deepcopy(changed)
                updated[key]["posting_visits"] = 200
                self.assertTrue(compare(changed, updated)["evidence_equal"])
                updated[key]["unresolved"] = not data["unresolved"]
                self.assertIn(key + ".unresolved", compare(changed, updated)["evidence_changes"])

    def test_globally_limited_search_cannot_report_absence_or_completed_recall(self):
        for change in ({"suppressed_lookups": 1}, {"withheld_fine_motion_runs": 2},
                       {"saturation_replay": {"unresolved": True}},
                       {"crop_adaptive": {"unresolved": True, "budget_limited": True}},
                       {"paths_may_be_lossy": True}):
            with self.subTest(change=change):
                result = evaluate({**report([]), **change}, labels(), [0])
                self.assertFalse(result["complete"])
                self.assertTrue(result["scope_limits"])
                row = result["curve"][0]
                self.assertIsNone(row["recall"])
                self.assertEqual(row["observed_recall_lower_bound"], 0)
                self.assertEqual(row["unresolved_unmatched_truths"], 1)
                self.assertEqual(row["unresolved_negative_pairs"], 1)
        result = evaluate({**report([candidate(), candidate(right="c")]),
                           "withheld_fine_motion_runs": 1}, labels(), [0])
        self.assertEqual(result["curve"][0]["precision"], 0.5)
        self.assertEqual(result["curve"][0]["fp"], 1)
        self.assertEqual(result["curve"][0]["unresolved_negative_pairs"], 0)

    def test_malformed_scope_is_refused_even_when_equal_in_both_reports(self):
        for change in ({"withheld_fine_motion_runs": True}, {"suppressed_lookups": -1},
                       {"saturation_replay": {"unresolved": "false"}},
                       {"crop_adaptive": {"unresolved": False, "budget_limited": None}}):
            r = {**report([]), **change}
            with self.subTest(change=change), self.assertRaises(ValueError):
                compare(r, r)


if __name__ == "__main__":
    unittest.main()
