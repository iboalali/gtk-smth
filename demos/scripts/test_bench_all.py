#!/usr/bin/env python3
# Unit tests for bench-all.py's verdict, idle threshold and time estimate. Runs no demo:
#
#   python3 demos/scripts/test_bench_all.py
import importlib.util, os, sys, unittest

sys.dont_write_bytecode = True  # no __pycache__ next to the scripts

spec = importlib.util.spec_from_file_location(
    'bench_all', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'bench-all.py'))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)
verdict = bench.verdict


class Verdict(unittest.TestCase):
    def test_every_round_within(self):
        self.assertEqual(verdict([1.0, 1.1, 1.0], [0.1, 0.2, 0.3], 0.3), 'within')

    def test_every_round_over(self):
        self.assertEqual(verdict([3.0, 3.0, 3.0], [1.0, 1.1, 0.95], 0.3), '**over**')

    def test_every_round_over_even_when_noisy(self):
        self.assertEqual(verdict([3.0, 4.5, 3.2], [0.4, 2.0, 0.5], 0.3), '**over**')

    def test_one_round_over_with_median_far_below_is_noisy(self):
        # The ThinkPad case: median below zero, one round over, the rounds spread wide.
        self.assertEqual(verdict([19.4, 20.9, 19.6], [-0.44, 0.35, -0.22], 0.3), 'noisy')

    def test_wide_without_spread_is_noisy(self):
        # The differences agree, but "without" moved by more than the budget.
        self.assertEqual(verdict([1.0, 1.5, 1.0], [0.28, 0.32, 0.29], 0.3), 'noisy')

    def test_mixed_and_tight_goes_by_the_median(self):
        self.assertEqual(verdict([1.0, 1.05, 1.0], [0.28, 0.32, 0.29], 0.3), 'within')
        self.assertEqual(verdict([1.0, 1.05, 1.0], [0.28, 0.32, 0.31], 0.3), '**over**')

    def test_one_round_decides_alone(self):
        self.assertEqual(verdict([1.0], [0.31], 0.3), '**over**')
        self.assertEqual(verdict([1.0], [0.3], 0.3), 'within')


class Idle(unittest.TestCase):
    def test_threshold_is_one_per_four_threads(self):
        self.assertEqual(bench.idle_threshold(16), 4.0)
        self.assertEqual(bench.idle_threshold(8), 2.0)
        self.assertEqual(bench.idle_threshold(0), 0.25)


class Estimate(unittest.TestCase):
    def test_full_run_matches_the_thinkpad(self):
        # 23 runs × 2 renderers × 3 rounds of 8 s took 23–24 minutes.
        self.assertTrue(23 <= bench.estimate_minutes(138, 8) <= 24.5)

    def test_measured_time_a_run_wins(self):
        self.assertAlmostEqual(bench.estimate_minutes(60, 8, per_run_s=12), (720 + 5) / 60)


if __name__ == '__main__':
    unittest.main()
