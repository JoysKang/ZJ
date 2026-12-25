from pathlib import Path
import json
import sys
import tempfile
import threading
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure_native_reading as native


class NativeReadingTests(unittest.TestCase):
    def test_window_requires_one_owned_visible_window(self):
        window = dict(kCGWindowOwnerPID=11, kCGWindowLayer=0, kCGWindowNumber=7,
                      kCGWindowBounds={'Width': 1280, 'Height': 800})
        self.assertEqual(native.window_for_pid([window], 11), window)
        for windows in ([], [dict(window, kCGWindowOwnerPID=12)], [window, window],
                        [dict(window, kCGWindowLayer=1)], [dict(window, kCGWindowNumber=0)]):
            with self.assertRaises(RuntimeError):
                native.window_for_pid(windows, 11)

    def test_denied_or_exited_never_posts_or_captures(self):
        driver = Mock()
        app = Mock()
        driver.capture_allowed.return_value = False
        with patch.object(native.subprocess, 'run') as run:
            self.assertFalse(native.Native.capture(driver, app, Path('unused')))
            run.assert_not_called()
        for exit_code, allowed in [(None, False), (0, True)]:
            app.process.poll.return_value = exit_code
            driver.post_allowed.return_value = allowed
            with self.assertRaises(RuntimeError):
                native.Native.send(driver, app, 42)
        driver.post.assert_not_called()
        self.assertEqual(driver.release.call_count, 2)

    def test_no_pre_draw_or_stale_frame_counts_as_submit(self):
        app = Mock(lock=threading.Lock())
        app.process.poll.return_value = None
        app.lines = [(0, 'event=diff_timing id=1 reason=open stage=start ms=0'),
                     (0, 'event=frame t_ms=1'), (1, 'event=diff_timing id=1 reason=open stage=applied ms=8'),
                     (2, 'event=diff_timing id=1 reason=open stage=frame_upper ms=20')]
        with self.assertRaises(TimeoutError):
            native.wait_submit(app, 0, 'open', timeout=.01)
        app.lines.append((3, 'event=frame t_ms=20'))
        native.wait_submit(app, 0, 'open', timeout=.01)
        with self.assertRaises(TimeoutError):
            native.wait_submit(app, 0, 'refresh', timeout=.01)
        self.assertEqual(native.frame_stats(app.lines)['interval_p95_ms'], 19)
        self.assertIsNone(native.frame_stats([])['interval_p95_ms'])

    def test_isolated_10k_fixture_and_launch(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(native, 'App') as app:
            base = Path(tmp).resolve()
            native.launch(base, 'diff', 'dark')
            _, args, env = app.call_args.args
            self.assertEqual(args, [])
            self.assertEqual(env['GIT_ALLOW_PROTOCOL'], 'file')
            self.assertEqual(env['HOME'], str(base))
            settings = json.loads(Path(env['ZJ_SETTINGS']).read_text())
            self.assertFalse(settings['auto_input_source'])
            self.assertFalse(settings['combined_review'])
            self.assertEqual(json.loads(Path(env['ZJ_SESSION']).read_text())['windows'][0]['root'],
                             str(base / 'repo'))
            self.assertEqual(len((base / 'repo/long.rs').read_text().splitlines()), 10000)


if __name__ == '__main__':
    unittest.main()
