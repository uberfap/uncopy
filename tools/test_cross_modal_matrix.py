import unittest

from cross_modal_matrix import score


class MatrixScoreTests(unittest.TestCase):
    def test_correct_pair_wrong_occurrence_is_not_success(self):
        result = score([((0, 6), (4, 10))], [(0, 0, 6)], False)
        self.assertEqual((result['result'], result['unsupported_records']), (['FN'], 1))

    def test_overlap_does_not_double_count(self):
        result = score([((0, 2), (0, 2))] * 2, [(0, 0, 6)], False)
        self.assertEqual((result['result'], result['covered_seconds']), (['FN'], [2]))

    def test_repeated_occurrence_partial_and_boundary(self):
        result = score([((0, 6.02), (0, 6.02)), ((0, 2), (8, 10))],
                       [(0, 0, 6), (0, 8, 6)], True)
        self.assertEqual(result['result'], ['TP', 'unresolved'])
        self.assertAlmostEqual(result['max_record_overreach_seconds'], 0.02)

    def test_truly_unrelated_negative_vs_incomplete(self):
        self.assertEqual(score([], [], False)['result'], ['TN'])
        self.assertEqual(score([], [], True)['result'], ['unresolved'])
        self.assertEqual(score([((0, 1), (0, 1))], [], False)['result'], ['FP'])
