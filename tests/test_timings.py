"""Check the performance diagnostics for the damaged-file suite."""

import unittest

from hostile import summaries


class TimingReports(unittest.TestCase):
    def test_all_slow_cases_include_both_phases(self):
        detail = "SLOW 4100 ms (play 25 ms, repair 4075 ms)"
        cases = [(i, "temp/film.mp4", detail) for i in range(7)]
        lines = list(summaries(cases))
        self.assertEqual(lines, [f"{i} film.mp4 {detail}" for i in range(7)])

    def test_other_diagnostics_stay_grouped(self):
        cases = [(1, "a", "LARGE 1001 MiB"), (2, "b", "LARGE 1002 MiB")]
        expected = ["    2 LARGE MiB\n      1 a, 2 b"]
        self.assertEqual(list(summaries(cases)), expected)


if __name__ == "__main__":
    unittest.main()
