import unittest

from cross_modal_matrix import score, verify_optins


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

    def test_crossed_optin_gate_checks_planted_hits_but_does_not_require_misses(self):
        rows = {'phase_'+key: dict(recovered=n, status=status, off_target=0)
                for key,n,status in [('FA',1,'supported_samples'), ('KH',2,'ambiguous'),
                                     ('QA',0,'no_supported_samples'), ('EA',1,'supported_samples')]}
        rows.update({'secondary_'+key: dict(result=['TP' if key in ('AE','EA') else 'TN'],
                                            unsupported_records=0)
                     for key in ('AE','EA','AF','FA','AQ','QA')})
        verify_optins(rows)
        rows['secondary_FA']['result'] = ['unresolved']
        with self.assertRaisesRegex(ValueError, 'audio oracle'): verify_optins(rows)
        rows['secondary_FA']['result'] = ['TN']
        rows['phase_KH']['status'] = 'supported_samples'
        with self.assertRaisesRegex(ValueError, 'ambiguous'): verify_optins(rows)
        rows['phase_EA']['off_target'] = 1
        with self.assertRaisesRegex(ValueError, 'off-target'): verify_optins(rows)
