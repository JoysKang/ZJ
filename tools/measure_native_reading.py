#!/usr/bin/env python3
"""macOS dist reading probe. Run with --check or --output NEW_DIRECTORY.

Keyboard uses CGEventPostToPid; synthetic wheel events stay inside the GPUI window. No clipboard, input-source change or permission prompt.
Frame times are Metal CPU submissions, not display timestamps. Inspect the window PNGs
for actual movement, review open/close and external_final. A 10 s idle precedes 300
64 px wheel events; the separate 300 find-next commands are NOT a wheel benchmark.
Footprints are process-tree samples (decimal MB) after 4 s each, not peak memory.
Exit 1: scenario error. Exit 2: incomplete evidence (permissions or missing frames).
--check only reports preflight status. Reserve GUI use; launching ZJ may move focus.
"""
import argparse
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time

from measure_budget import App, ROOT, environment, footprint_mb, p95
from measure_reading import fixture, switch_stages

BINARY = ROOT / 'target/dist/workspace-editor'
SHIFT, CTRL, ALT, CMD = 1 << 17, 1 << 18, 1 << 19, 1 << 20


def window_for_pid(windows, pid):
    owned = [w for w in windows if w['kCGWindowOwnerPID'] == pid and w['kCGWindowLayer'] == 0
             and w['kCGWindowBounds']['Width'] >= 600 and w['kCGWindowBounds']['Height'] >= 400]
    if len(owned) != 1 or owned[0]['kCGWindowNumber'] <= 0:
        raise RuntimeError('expected one visible ZJ window')
    return owned[0]


class Native:
    def __init__(self):
        lib = c.CDLL('/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices')
        ptr, i, u = c.c_void_p, c.c_int32, c.c_uint32

        def bind(name, result, *args):
            fn = getattr(lib, name)
            fn.restype, fn.argtypes = result, args
            return fn

        self.post_allowed = bind('CGPreflightPostEventAccess', c.c_bool)
        self.capture_allowed = bind('CGPreflightScreenCaptureAccess', c.c_bool)
        self.release = bind('CFRelease', None, ptr)
        self.windows = bind('CGWindowListCopyWindowInfo', ptr, u, u)
        self.plist = bind('CFPropertyListCreateData', ptr, ptr, ptr, i, u, ptr)
        self.length = bind('CFDataGetLength', c.c_long, ptr)
        self.data = bind('CFDataGetBytePtr', ptr, ptr)
        self.keyboard = bind('CGEventCreateKeyboardEvent', ptr, ptr, c.c_uint16, c.c_bool)
        self.flags = bind('CGEventSetFlags', None, ptr, c.c_uint64)
        self.unicode = bind('CGEventKeyboardSetUnicodeString', None, ptr, c.c_ulong, c.c_char_p)
        self.post = bind('CGEventPostToPid', None, i, ptr)

    def window(self, app):
        info = self.windows(1 | 16, 0)  # on-screen, excluding desktop elements
        if not info:
            raise RuntimeError('no WindowServer session')
        try:
            raw = self.plist(None, info, 200, 0, None)
            if not raw:
                raise RuntimeError('no window metadata')
            try:
                windows = plistlib.loads(c.string_at(self.data(raw), self.length(raw)))
                return window_for_pid(windows, app.process.pid)
            finally:
                self.release(raw)
        finally:
            self.release(info)

    def send(self, app, event, flags=0, text=''):
        if not event:
            raise RuntimeError('cannot create event')
        try:
            if app.process.poll() is not None or not self.post_allowed():
                raise RuntimeError('ZJ exited or PID input unavailable')
            self.flags(event, flags)
            if text:
                raw = text.encode('utf-16-le')
                self.unicode(event, len(raw) // 2, raw)
            self.post(app.process.pid, event)
        finally:
            self.release(event)

    def key(self, app, code, flags=0, text=''):
        for down in (True, False):
            self.send(app, self.keyboard(None, code, down), flags, text)

    def capture(self, app, path):
        if not self.capture_allowed():
            return False
        number = self.window(app)['kCGWindowNumber']
        if app.process.poll() is not None:
            raise RuntimeError('ZJ exited before capture')
        subprocess.run(['/usr/sbin/screencapture', '-x', '-o', '-l', str(number), str(path)],
                       check=True, timeout=10)
        return True


def launch(base, scenario, appearance):
    repo = base / 'repo'
    # fixtures.git strips all GIT_* variables. Isolate HOME and use only system Git, too.
    env = environment(base)
    env = {k: v for k, v in env.items() if k in ('ZJ_SESSION', 'ZJ_SETTINGS', 'LANG', 'TMPDIR')}
    env.update(HOME=str(base), PATH='/usr/bin:/bin:/usr/sbin:/sbin', GIT_ALLOW_PROTOCOL='file',
               GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null', GIT_TERMINAL_PROMPT='0',
               ZJ_APPEARANCE=appearance, ZJ_DIFF_TIMING_LOG='1', ZJ_FRAME_LOG='1')
    from unittest.mock import patch
    with patch.dict(os.environ, env, clear=True):
        if scenario == 'switch':
            fixture(repo, scenario)
        else:
            from fixtures import git, init
            init(repo, commit=False)
            path = repo / 'long.rs'
            for changed in (False, True):
                path.write_text(''.join(f'fn item_{i}() -> usize {{ {i + (changed and i % 5 == 0)} }}\n'
                                        for i in range(10000)))
                if not changed:
                    git(repo, 'add', '.')
                    git(repo, 'commit', '-m', '10k reading fixture')
    if scenario == 'diff':
        env['ZJ_READING_WHEEL'] = str(repo)
    (base / 'data').mkdir()
    # Keep the single-file baseline cold until the explicit review step below.
    Path(env['ZJ_SETTINGS']).write_text(json.dumps({
        'auto_input_source': False, 'auto_save': 'off', 'combined_review': False,
    }))
    Path(env['ZJ_SESSION']).write_text(json.dumps({'windows': [dict(
        root=str(repo), state='windowed', x=60, y=60, width=1280, height=800,
        sidebar_visible=True, sidebar_view='source_control')]}))
    return App(BINARY, [], env)


def wait_submit(app, offset, reason, timeout=8):
    """Wait for a new applied ID and a subsequent Metal submission in this single window."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        with app.lock:
            lines = app.lines[offset:]
        started = set()
        applied = False
        for _, line in lines:
            if line.startswith('event=diff_timing ') and f'reason={reason} ' in line:
                fields = dict(part.split('=', 1) for part in line.split())
                if fields['stage'] == 'start':
                    started.add(fields['id'])
                if fields['stage'] == 'applied' and fields['id'] in started:
                    applied = True
            if applied and line.startswith('event=frame '):
                return
        if app.process.poll() is not None:
            raise RuntimeError('ZJ exited while waiting for Diff')
        time.sleep(.002)
    raise TimeoutError(f'missing {reason} applied + subsequent submission')


def frame_stats(lines):
    times = [int(line.split('t_ms=')[1].split()[0]) for _, line in lines
             if line.startswith('event=frame ')]
    gaps = [b - a for a, b in zip(times, times[1:])]
    return {'submissions': len(times), 'interval_p95_ms': p95(gaps) if gaps else None,
            'interval_max_ms': max(gaps, default=None)}


def run_case(native, app, base, scenario, shot, result):
    app.wait_for('event=refresh_finished', timeout=10)
    app.wait_for('event=frame ', timeout=10)
    time.sleep(.6)
    bounds = native.window(app)['kCGWindowBounds']
    result['window'] = bounds
    shot('changes')
    if not native.post_allowed():
        result['missing'] = 'no PID input permission, only external Changes refresh exercised'
        before = len(app.events('event=refresh_finished'))
        for i in range(12):
            (base / 'repo' / f'new_{i}.rs').write_text('fn new_file() {}\n')
            time.sleep(.1)
        app.wait_for('event=refresh_finished', before + 1, timeout=8)
        time.sleep(.7)
        shot('external')
        return
    def key(code, flags=0, text=''):
        native.key(app, code, flags, text)

    key(5, CTRL | SHIFT)  # focus Source Control, selecting its first changed file
    time.sleep(.15)
    offset = len(app.lines)
    key(36)
    wait_submit(app, offset, 'open')
    time.sleep(.25)
    shot('first')
    if scenario == 'switch':
        started = time.monotonic()
        for _ in range(50):
            offset = len(app.lines)
            key(125, CMD | ALT)
            wait_submit(app, offset, 'open')
        result['switch_50_seconds'] = round(time.monotonic() - started, 3)
        result.update(switch_stages(app.events('event=diff_timing ')))
        time.sleep(.25)
        shot('last')
        path = base / 'repo/change_50.rs'
        refresh(app, path, shot, result)
        memory = result['tree_footprint_mb'] = {}
        for state in ('before_review', 'review', 'closed'):
            if state == 'review':
                key(35, CMD | SHIFT)
                time.sleep(.2)
                key(0, text='集中审阅更改')
                time.sleep(.25)
                shot('palette')
                key(36)
            elif state == 'closed':
                key(13, CMD)
            time.sleep(4)
            memory[state] = round(footprint_mb(app.process.pid), 2)
            if not memory[state]:
                raise RuntimeError('missing footprint')
            shot(state)
        result['review_status'] = 'inspect palette, review and closed PNGs before using memory'
    else:
        (start, _), = app.wait_for('event=review_wheel_start', timeout=15)
        (end, event), = app.wait_for(('event=review_wheel_done ', 'event=review_wheel_stopped '), timeout=40)
        if not event.startswith('event=review_wheel_done count=300 offset='):
            raise RuntimeError(f'incomplete verified wheel workload: {event}')
        with app.lock:
            frames = [(t, line) for t, line in app.lines if start <= t <= end]
        result['wheel'] = dict(frame_stats(frames), verified_steps=300, seconds=round(end-start, 3))
        time.sleep(.3)
        shot('wheel')
        key(3, CMD)
        time.sleep(.2)
        key(0, text='0()')
        time.sleep(.3)
        offset = len(app.lines)
        started = time.monotonic()
        for _ in range(300):
            key(36)
            time.sleep(1 / 60)
        elapsed = time.monotonic() - started
        time.sleep(.3)
        result['find_next'] = dict(frame_stats(app.lines[offset:]), posted=300, seconds=round(elapsed, 3))
        shot('find_next')


def refresh(app, path, shot, result):
    offset = len(app.lines)
    for i in range(20):
        path.write_text(f'fn external_{i:02}() {{}}\n')
        time.sleep(.12)
    # A distinct final write after the burst prevents a stale apply from counting as convergence.
    wait_submit(app, offset, 'refresh')
    time.sleep(.8)
    final = len(app.lines)
    started = time.monotonic()
    path.write_text('fn external_final() {}\n')
    wait_submit(app, final, 'refresh')
    result['final_write_to_submit_observed_ms'] = round((time.monotonic() - started) * 1000, 1)
    lines = [line for _, line in app.lines[offset:]]
    result['external'] = dict(writes=21, watch_flush=sum(l.startswith('event=watch_flush ') for l in lines),
                              applied=sum('reason=refresh stage=applied ' in l for l in lines))
    time.sleep(.25)
    shot('external')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    target = parser.add_mutually_exclusive_group(required=True)
    target.add_argument('--check', action='store_true')
    target.add_argument('--output', type=Path)
    parser.add_argument('--appearance', choices=['light', 'dark', 'both'], default='both')
    parser.add_argument('--scenario', choices=['switch', 'diff', 'both'], default='both')
    args = parser.parse_args()
    if sys.platform != 'darwin':
        parser.error('macOS only')
    native = Native()
    report = dict(binary=str(BINARY), sha256=hashlib.sha256(BINARY.read_bytes()).hexdigest(),
                  post=native.post_allowed(), capture=native.capture_allowed())
    print(json.dumps(report), flush=True)
    if args.check:
        return 0
    args.output.mkdir(mode=0o700, parents=True, exist_ok=False)
    failed = False
    for appearance in (['light', 'dark'] if args.appearance == 'both' else [args.appearance]):
        for scenario in (['switch', 'diff'] if args.scenario == 'both' else [args.scenario]):
            name = f'{appearance}-{scenario}'
            result = report[name] = {}
            with tempfile.TemporaryDirectory(prefix='zj-native-') as tmp:
                base = Path(tmp).resolve()
                app = launch(base, scenario, appearance)

                def shot(stage):
                    try:
                        if not native.capture(app, args.output / f'{name}-{stage}.png'):
                            result['capture_missing'] = True
                    except (OSError, subprocess.SubprocessError) as error:
                        result['capture_missing'] = str(error)

                try:
                    run_case(native, app, base, scenario, shot, result)
                except (RuntimeError, TimeoutError, ValueError, subprocess.SubprocessError) as error:
                    result['error'] = str(error)
                    failed = True
                finally:
                    app.stop()
                    (args.output / f'{name}.log').write_text(''.join(
                        f'{t - app.started:.6f} {line}\n' for t, line in app.lines if line.startswith('event=')))
            print(name, json.dumps(result), flush=True)
            (args.output / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    if failed:
        return 1
    for case in report.values():
        if isinstance(case, dict) and ('capture_missing' in case or 'missing' in case or any(
                case[k]['submissions'] < 2 for k in ('wheel', 'find_next') if k in case)):
            return 2
    return 0


if __name__ == '__main__':
    sys.exit(main())
