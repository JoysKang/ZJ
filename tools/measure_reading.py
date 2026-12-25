#!/usr/bin/env python3
"""Offline, opt-in reading baseline. Run `python3 tools/measure_reading.py [--scenario diff]`.

Uses separate GPUI test processes, temporary Git repos and a 1400×900 test window.
Timing ends at forced render_frame return; no native input, vsync, Metal or display.
Scroll: first input after 10 s idle, then 300 unpaced 64 px input/draw pairs. Intervals
include driver checks. Last dispatch return → verified draw is not inertial settling.
Memory is test-process tree physical footprint (decimal MB), not the dist budget.
Sampling can miss short-lived children. Compare only like-for-like local runs.
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from fixtures import git, init
from measure_budget import App, ROOT, environment, footprint_mb, p95

SCENARIOS = ("switch", "diff", "markdown")
TEST = "workbench::reading_bench::continuous_reading"
RESULT = "event=reading_result "


def fixture(repo, scenario):
    init(repo, commit=False)
    if scenario == "markdown":
        (repo / "README.md").write_text("".join(
            f"## 第 {i} 节\n\n阅读 **变更**、`code` 和列表。\n\n- 第一项\n- 第二项\n\n"
            f"```rust\nfn example_{i}() {{}}\n```\n\n" for i in range(500)))
    elif scenario == "diff":
        path = repo / "long.rs"
        path.write_text("".join(f"fn item_{i}() -> usize {{ {i} }}\n" for i in range(5000)))
    elif scenario == "switch":
        for i in range(51):  # one warm-up target, then exactly 50 transitions
            (repo / f"change_{i:02}.rs").write_text(f"fn old_{i:02}() {{}}\n")
    else:
        raise ValueError(scenario)
    git(repo, "add", ".")
    git(repo, "commit", "-m", "reading fixture")
    if scenario == "diff":
        path.write_text("".join(f"fn item_{i}() -> usize {{ {i + (i % 5 == 0)} }}\n" for i in range(5000)))
    elif scenario == "switch":
        for path in repo.glob("change_*.rs"):
            path.write_text(path.read_text().replace("old_", "new_"))


def build():
    # Run the test executable directly so cargo/rustc are outside the sampled tree.
    result = subprocess.run([
        "cargo", "test", "--offline", "--locked", "-p", "workspace-editor", "--bin",
        "workspace-editor", "--no-run", "--message-format=json-render-diagnostics",
    ], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True)
    binary, = [event["executable"] for event in map(json.loads, result.stdout.splitlines())
               if event.get("executable") and event["target"]["name"] == "workspace-editor"]
    return binary


def milliseconds(data, field, count=1):
    values = data[field] if count != 1 else [data[field]]
    if len(values) != count or any(type(n) is not int or n < 0 for n in values):
        raise ValueError(f"invalid {field} sample(s), expected {count}")
    return p95(values) / 1000


def summarize(scenario, data):
    if scenario == "switch":
        return {"switches": 50, "key_to_draw_p95_ms": milliseconds(data, "key_to_draw_us", 50)}
    return {
        "scroll_frames": 300,
        "first_wheel_after_idle_to_draw_ms": milliseconds(data, "first_wheel_to_draw_us"),
        "draw_interval_p95_ms": milliseconds(data, "draw_intervals_us", 299),
        "last_dispatch_return_to_draw_ms": milliseconds(data, "last_dispatch_return_to_draw_us"),
    }


def switch_stages(lines):
    """Existing DiffTiming marks are cumulative from open_diff, not the key or a draw."""
    stages = {"git": {}, "applied": {}}
    for line in lines:
        fields = dict(part.split("=", 1) for part in line.split())
        stage = fields["stage"]
        if fields["reason"] == "open" and stage in stages:
            key, ms = int(fields["id"]), int(fields["ms"])
            if key in stages[stage] or ms < 0:
                raise ValueError("invalid DiffTiming mark")
            stages[stage][key] = ms
    if len(stages["git"]) != 51 or stages["git"].keys() != stages["applied"].keys():
        raise ValueError("expected one warm-up and 50 complete Git diffs")
    measured = sorted(stages["git"])[1:]
    return {f"open_to_{stage}_p95_ms": p95([times[i] for i in measured])
            for stage, times in stages.items()}


def measure(binary, base, scenario):
    repo = base / "repo"
    fixture(repo, scenario)
    env = dict(environment(base), ZJ_READING_ROOT=str(repo), ZJ_READING_SCENARIO=scenario,
               ZJ_DIFF_TIMING_LOG="1" if scenario == "switch" else "0")
    app = App(binary, [TEST, "--exact", "--ignored", "--nocapture"], env)
    try:
        app.wait_for("event=reading_ready", timeout=60)
        samples = []
        if sys.platform == "darwin":
            deadline = time.monotonic() + 90
            while not app.events(RESULT) and time.monotonic() < deadline:
                if app.process.poll() is not None:
                    break
                mb = footprint_mb(app.process.pid)
                if mb <= 0:
                    raise RuntimeError("missing process-tree footprint")
                samples.append(mb)
                time.sleep(0.05)
        (done, line), = app.wait_for(RESULT, timeout=90)
        report = summarize(scenario, json.loads(line[len(RESULT):]))
        if scenario == "switch":
            report.update(switch_stages(app.events("event=diff_timing ")))
        if sys.platform == "darwin":
            if not samples:
                raise RuntimeError("no footprint samples during workload")
            time.sleep(max(0, done + 10 - time.monotonic()))
            idle = footprint_mb(app.process.pid)
            if idle <= 0 or app.process.poll() is not None:
                raise RuntimeError("missing idle process-tree footprint")
            report.update(tree_peak_sample_mb=max(samples), tree_samples=len(samples),
                          tree_idle_10s_mb=idle, idle_elapsed_s=time.monotonic() - done)
        if app.process.wait(timeout=15) != 0:
            raise RuntimeError("reading workload failed after reporting")
        return report
    except Exception:
        with app.lock:
            for _, line in app.lines[-12:]:
                print(line, file=sys.stderr)
        raise
    finally:
        app.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--scenario", choices=SCENARIOS)
    args = parser.parse_args()
    binary = build()
    report = {"platform": sys.platform, "profile": "test", "viewport": [1400, 900],
              "boundary": "GPUI test dispatch to forced draw return, no Metal or presentation",
              "tree_footprint": "sampled physical MB" if sys.platform == "darwin" else "unavailable"}
    for scenario in [args.scenario] if args.scenario else SCENARIOS:
        with tempfile.TemporaryDirectory(prefix="zj-reading-") as directory:
            report[scenario] = measure(binary, Path(directory).resolve(), scenario)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
