"""Offline regression tests for reading workload integrity and timing boundaries."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure_reading as reading


class ReadingTests(unittest.TestCase):
    def test_fixture_is_fresh_and_has_exact_worktree_changes(self):
        with tempfile.TemporaryDirectory() as directory:
            for scenario in reading.SCENARIOS:
                repo = Path(directory) / scenario
                reading.fixture(repo, scenario)
                changes = reading.git(repo, "diff", "--name-only").decode().splitlines()
                self.assertEqual(reading.git(repo, "diff", "--cached", "--name-only"), b"")
                if scenario == "switch":
                    self.assertEqual(changes, [f"change_{i:02}.rs" for i in range(51)])
                    self.assertIn("fn new_50()", (repo / changes[-1]).read_text())
                elif scenario == "diff":
                    self.assertEqual(changes, ["long.rs"])
                    self.assertEqual(len((repo / "long.rs").read_text().splitlines()), 5000)
                else:
                    self.assertEqual(changes, [])
                    self.assertEqual((repo / "README.md").read_text().count("## 第 "), 500)
                with self.assertRaises(FileExistsError):
                    reading.fixture(repo, scenario)

    def test_no_missing_process_tree_measurement_reported_as_zero(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(reading, "fixture"), \
             patch.object(reading.sys, "platform", "darwin"), patch.object(reading, "App") as app, \
             patch.object(reading, "footprint_mb", return_value=0):
            proc = app.return_value
            proc.events.return_value = []
            proc.process.poll.return_value = None
            proc.lines = []
            with self.assertRaisesRegex(RuntimeError, "missing process-tree footprint"):
                reading.measure("test", Path(directory), "diff")
            proc.stop.assert_called_once()

    def test_first_wheel_and_final_dispatch_are_not_frame_intervals(self):
        data = {"first_wheel_to_draw_us": 51000, "last_dispatch_return_to_draw_us": 1500,
                "draw_intervals_us": list(range(1000, 300000, 1000))}
        result = reading.summarize("diff", data)
        self.assertEqual(result["first_wheel_after_idle_to_draw_ms"], 51)
        self.assertEqual(result["last_dispatch_return_to_draw_ms"], 1.5)
        self.assertEqual(result["draw_interval_p95_ms"], 285)
        data["draw_intervals_us"].append(300000)
        with self.assertRaises(ValueError):
            reading.summarize("markdown", data)

    def test_switch_stages_exclude_warmup_refresh_and_upper_bound(self):
        lines = [f"event=diff_timing id={i} reason=open stage={stage} ms={999 if i == 1 else i}"
                 for i in range(1, 52) for stage in ["git", "applied"]]
        other = ["event=diff_timing id=52 reason=refresh stage=git ms=0",
                 "event=diff_timing id=51 reason=open stage=frame_upper ms=999"]
        self.assertEqual(reading.switch_stages(lines + other),
                         {"open_to_git_p95_ms": 49, "open_to_applied_p95_ms": 49})
        with self.assertRaises(ValueError):
            reading.switch_stages(lines[:-1] + other)
        with self.assertRaises(ValueError):
            reading.switch_stages(lines + lines[:1])

    def test_all_50_target_draws_required_not_key_or_diff_timing_marks(self):
        result = reading.summarize("switch", {"key_to_draw_us": list(range(1000, 51000, 1000))})
        self.assertEqual(result["key_to_draw_p95_ms"], 48)
        for bad in ([], [1000] * 49, [0] * 51, [1000] * 49 + [-1], [True] * 50, [float("nan")] * 50):
            with self.assertRaises(ValueError):
                reading.summarize("switch", {"key_to_draw_us": bad})
        with self.assertRaises(KeyError):
            reading.summarize("switch", {"key_cpu_submit_us": [1000] * 50, "frame_upper": 1})


if __name__ == "__main__":
    unittest.main()
