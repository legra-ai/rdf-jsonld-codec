#!/usr/bin/env python3
"""Check that scripts/competitor_watch.py flags exactly the competitor losses."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("competitor_watch.py")
HEADER = "operation\tsubject\tside\tnanos\tpeak_bytes\n"


class CompetitorWatchTest(unittest.TestCase):
    def judge(self, rows: str, *options: str) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as directory:
            results = Path(directory, "bench.tsv")
            results.write_text(HEADER + rows)
            report = Path(directory, "report.md")
            done = subprocess.run(
                [sys.executable, str(SCRIPT), str(results), "--report", str(report), *options],
                capture_output=True,
                text=True,
                check=False,
            )
            return done.returncode, report.read_text() if report.exists() else ""

    def test_competitor_faster_and_smaller_loses_us_the_operation(self) -> None:
        status, report = self.judge("read\tours\tours\t1000\t1000\nread\tthem\tcompetitor\t500\t500\n")
        self.assertEqual(status, 1)
        self.assertIn("**LOSS**", report)

    def test_competitor_only_faster_is_no_loss_under_both(self) -> None:
        rows = "read\tours\tours\t1000\t1000\nread\tthem\tcompetitor\t500\t5000\n"
        self.assertEqual(self.judge(rows)[0], 0)
        self.assertEqual(self.judge(rows, "--metric", "speed")[0], 1)

    def test_differences_within_the_margin_are_noise(self) -> None:
        rows = "write\tours\tours\t1000\t1000\nwrite\tthem\tcompetitor\t950\t950\n"
        self.assertEqual(self.judge(rows)[0], 0)

    def test_operations_are_judged_separately(self) -> None:
        rows = (
            "read\tours\tours\t100\t100\nwrite\tours\tours\t10000\t10000\n"
            "read\tthem\tcompetitor\t1000\t1000\n"
        )
        self.assertEqual(self.judge(rows)[0], 0)

    def test_a_lent_row_neither_wins_nor_loses(self) -> None:
        rows = (
            "read\tours\tours\t1000\t1000\nread\tours, lent\tours-lent\t100\t100\n"
            "read\tthem\tcompetitor\t500\t500\n"
        )
        status, report = self.judge(rows)
        self.assertEqual(status, 1)
        self.assertNotIn("lent", report)

    def test_no_competitor_rows_is_an_error(self) -> None:
        self.assertEqual(self.judge("read\tours\tours\t1\t1\n")[0], 2)


if __name__ == "__main__":
    unittest.main()
