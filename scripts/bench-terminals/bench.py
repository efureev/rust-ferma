#!/usr/bin/env python3
"""Measures a terminal the way docs/testing.md, section 2.2, compares them: one window of
960x652 pt at the same place, a script in it sleeps (idle), then cats a 1 GB file one or
more times. Prints idle CPU and memory, the time and CPU time of the output, the memory
peak and the memory 10 s after, and a table row; saves everything to
target/bench/<terminal>/result.json.

    scripts/bench-terminals/bench.py ferma|alacritty|ghostty|iterm|terminal|warp [--gb 10]

Counted are the terminal's own processes (not the shell, cat or sleep in the window).
Memory is the phys_footprint of footprint(1), CPU the processes' CPU time from ps(1).

Needs: the terminal that runs this script allowed in System Settings > Privacy & Security
> Accessibility (to place and close windows); Alacritty, Ghostty, iTerm2 and Warp not running (they
are measured from a fresh start); Ferma built with scripts/bundle.sh (or --ferma-app).
Terminal may run (its other windows then count too), but not as the terminal running this.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
X, Y, W, H = 200, 100, 960, 652
SAMPLE_EVERY = 0.7
AFTER = 10.0


def run(*args, **kw):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kw)


def pgrep(pattern):
    return {int(p) for p in run("pgrep", "-f", pattern).stdout.split()} - {os.getpid()}


def ensure_data(path):
    if path.exists():
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    print(f"writing {path} (about 1 GB of base64 of random bytes, lines of 120 characters)…")
    with open(path, "wb") as out:
        head = subprocess.Popen(["head", "-c", "744000000", "/dev/urandom"], stdout=subprocess.PIPE)
        subprocess.run(["base64", "-b", "120"], stdin=head.stdout, stdout=out, check=True)
        head.wait()


def footprint_mb(pids):
    out = run("footprint", *[a for p in sorted(pids) for a in ("-p", p)]).stdout
    unit = {"B": 1 / 2**20, "KB": 1 / 1024, "MB": 1, "GB": 1024}
    total = 0.0
    for line in out.splitlines():
        # Per-process lines only: "name [pid]: 64-bit    Footprint: 52 MB (…)", not the summary.
        m = re.search(r"\[\d+\]:.*Footprint:\s+([\d.]+)\s+(B|KB|MB|GB)\b", line)
        if m:
            total += float(m[1]) * unit[m[2]]
    return total


def cpu_seconds(pids):
    total = 0.0
    for t in run("ps", "-o", "time=", "-p", ",".join(map(str, pids))).stdout.split():
        parts = [float(p) for p in t.split(":")]
        total += sum(v * 60**i for i, v in enumerate(reversed(parts)))
    return total


def sample(pids):
    # The time is the moment of the CPU reading: footprint takes about half a second, and a
    # time taken before it once put the start of the output into the last idle sample.
    cpu = cpu_seconds(pids)
    t = time.time()
    return {"t": t, "mb": footprint_mb(pids), "cpu": cpu}


def mtime(path):
    try:
        return path.stat().st_mtime
    except FileNotFoundError:
        return None


def wait_for(what, timeout, f):
    end = time.time() + timeout
    while True:
        v = f()
        if v:
            return v
        if time.time() > end:
            sys.exit(f"timed out waiting for {what}")
        time.sleep(0.25)


def swift(script, *args):
    r = run("/usr/bin/swift", HERE / script, *args)
    return (r.stdout + r.stderr).strip()


def place(pid):
    got = ""
    for _ in range(4):
        got = swift("place.swift", pid, X, Y, W, H)
        if got == f"{W}x{H}":
            break
        time.sleep(0.7)
    return got


def new_process(pattern, before, timeout=30):
    return wait_for(f"a new process matching {pattern}", timeout, lambda: sorted(pgrep(pattern) - before))


def not_running(name, pattern):
    if pgrep(pattern):
        sys.exit(f"{name} is running: quit it first, it is measured from a fresh start")


def command_file(work, cmd):
    path = work / "bench.command"
    path.write_text("#!/bin/sh\nexec " + " ".join(f"'{c}'" for c in cmd) + "\n")
    path.chmod(0o755)
    return path


class Ferma:
    title = "Ferma (window + fermad)"

    def __init__(self, a, work, cmd):
        self.app = Path(a.ferma_app).resolve()
        if not (self.app / "Contents/MacOS/ferma").exists():
            sys.exit(f"no Ferma at {self.app}: build it with scripts/bundle.sh or pass --ferma-app")
        # Its own fermad: a socket of its own, so the Ferma in use is not touched.
        self.run_dir = Path(tempfile.mkdtemp(prefix="ferma-bench-"))
        self.socket = self.run_dir / "fermad.sock"
        self.config = work / "config.toml"
        self.config.write_text(f"command = {json.dumps(cmd)}\ncursor_blink = false\nnotifications.enabled = false\n")
        self.window = str(self.app / "Contents/MacOS/ferma") + "$"

    def launch(self):
        before = pgrep(self.window)
        env = ["--env", f"FERMA_CONFIG={self.config}", "--env", f"FERMA_SOCKET={self.socket}"]
        run("open", "-n", *env, "-a", self.app)
        self.pid = new_process(self.window, before)[0]

    def pids(self):
        daemon = pgrep(f"fermad .*{re.escape(str(self.socket))}")
        return sorted({self.pid} | daemon)

    def stop(self):
        env = dict(os.environ, FERMA_SOCKET=str(self.socket), FERMA_CONFIG=str(self.config))
        subprocess.run([str(self.app / "Contents/MacOS/fermactl"), "shutdown"], env=env, capture_output=True)
        time.sleep(1)
        run("kill", self.pid)
        shutil.rmtree(self.run_dir, ignore_errors=True)


class Alacritty:
    title = "Alacritty"

    def __init__(self, a, work, cmd):
        self.app = Path(a.alacritty_app)
        self.config = work / "alacritty.toml"
        self.config.write_text('[window]\ndimensions = { columns = 120, lines = 40 }\n\n[cursor]\nblinking = "Never"\n')
        self.cmd = cmd
        self.pattern = "Alacritty.app/Contents/MacOS/alacritty"
        not_running("Alacritty", self.pattern)

    def launch(self):
        run("open", "-n", self.app, "--args", "--config-file", self.config, "-e", *self.cmd)
        self.pid = new_process(self.pattern, set())[0]

    def pids(self):
        return [self.pid]

    def stop(self):
        run("kill", self.pid)


class Ghostty:
    title = "Ghostty"

    def __init__(self, a, work, cmd):
        self.app = Path(a.ghostty_app)
        self.config = work / "ghostty.conf"
        # Its own settings only: no blinking, no restored windows, no question on quit.
        self.config.write_text(
            "cursor-style-blink = false\nwindow-save-state = never\nconfirm-close-surface = false\n"
            "quit-after-last-window-closed = true\n"
        )
        self.cmd = cmd
        self.pattern = "Ghostty.app/Contents/MacOS/ghostty"
        not_running("Ghostty", self.pattern)

    def launch(self):
        run("open", "-n", self.app, "--args", "--config-default-files=false", f"--config-file={self.config}",
            "-e", *self.cmd)
        self.pid = new_process(self.pattern, set())[0]

    def pids(self):
        return [self.pid]

    def stop(self):
        run("kill", self.pid)


class ITerm:
    title = "iTerm2 (all its processes)"

    def __init__(self, a, work, cmd):
        self.file = command_file(work, cmd)
        self.pattern = "/Applications/iTerm.app/Contents/(MacOS|XPCServices)/"
        # A running iTerm2 is the user's: it is not quit, the measurement gets a window of its own
        # (with --iterm-running; its memory then counts the user's windows too).
        self.live = getattr(a, "iterm_running", False)
        if not self.live:
            not_running("iTerm2", "/Applications/iTerm.app/Contents/MacOS/iTerm2")

    def launch(self):
        if self.live:
            self.pid = sorted(pgrep("/Applications/iTerm.app/Contents/MacOS/iTerm2$"))[0]
            r = run("osascript", "-e", 'tell application "iTerm"', "-e",
                    f'set w to (create window with default profile command "{self.file}")', "-e",
                    # Placed here: the windows of a running iTerm2 may not show to Accessibility.
                    f"set bounds of w to {{{X}, {Y}, {X + W}, {Y + H}}}", "-e",
                    "return id of w", "-e", "end tell")
            self.window = r.stdout.strip()
            if not self.window:
                sys.exit(f"iTerm2 opened no window: {r.stderr.strip()}")
            return
        self.window = None
        run("open", "-a", "iTerm")
        self.pid = new_process("/Applications/iTerm.app/Contents/MacOS/iTerm2$", set())[0]
        time.sleep(4)
        swift("close-windows.swift", self.pid)  # the window it opens by itself
        time.sleep(1.5)
        run("open", "-a", "iTerm", self.file)

    def pids(self):
        return sorted(pgrep(self.pattern))

    def stop(self):
        if self.live:
            run("osascript", "-e", f'tell application "iTerm" to close (first window whose id is {self.window})')
            return
        run("osascript", "-e", 'tell application "iTerm" to quit')


class Terminal:
    title = "Terminal"

    def __init__(self, a, work, cmd):
        self.file = command_file(work, cmd)

    def launch(self):
        run("open", "-a", "Terminal", self.file)
        self.pid = new_process("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal", set())[0]

    def pids(self):
        return [self.pid]

    def stop(self):
        print("Terminal stays open: close the measurement window (it holds all the output in memory).")


class Warp:
    title = "Warp (window + its terminal server)"

    def __init__(self, a, work, cmd):
        self.pattern = "Warp.app/Contents/MacOS/stable"
        not_running("Warp", self.pattern)
        # A launch configuration opens the window with the script; removed in stop().
        self.config = Path.home() / ".warp/launch_configurations/ferma-bench.yaml"
        self.made_dir = not self.config.parent.exists()
        self.config.parent.mkdir(parents=True, exist_ok=True)
        self.config.write_text(
            "---\nname: Ferma Bench\nwindows:\n  - tabs:\n      - title: bench\n        layout:\n"
            f"          cwd: {work}\n          commands:\n            - exec: {' '.join(cmd)}\n"
        )

    def launch(self):
        run("open", "-a", "Warp")
        self.pid = new_process(self.pattern + "$", set())[0]
        time.sleep(5)
        swift("close-windows.swift", self.pid)  # the windows it restores
        time.sleep(1.5)
        run("open", "warp://launch/Ferma%20Bench")

    def pids(self):
        return sorted(pgrep(self.pattern))

    def stop(self):
        run("osascript", "-e", 'tell application "Warp" to quit')
        self.config.unlink(missing_ok=True)
        if self.made_dir:
            shutil.rmtree(self.config.parent, ignore_errors=True)


TERMINALS = {"ferma": Ferma, "alacritty": Alacritty, "ghostty": Ghostty, "iterm": ITerm, "terminal": Terminal, "warp": Warp}


def measure(pids, marks, timeout):
    start = mtime(marks / "idle-start")
    samples, end = [], None
    while True:
        samples.append(sample(pids))
        end = end or mtime(marks / "flood-end")
        if end and time.time() > end + AFTER:
            break
        if time.time() - start > timeout:
            sys.exit("timed out waiting for the output to end")
        time.sleep(SAMPLE_EVERY)
    return summarize(samples, start, mtime(marks / "flood-start"), end)


def summarize(samples, start, flood, end):
    """Idle is measured strictly before the output starts: the sample nearest to its start
    may already hold up to SAMPLE_EVERY of the output (2.3% and the output's memory peak
    once read as idle)."""
    idle = [s for s in samples if start + 15 <= s["t"] < flood]
    if len(idle) < 2:
        sys.exit("too few idle samples: use a longer --idle")
    idle_a, idle_b = idle[0], idle[-1]
    fl_b = min((s for s in samples if s["t"] >= end), key=lambda s: s["t"], default=samples[-1])
    return {
        "idle_secs": idle_b["t"] - idle_a["t"],
        "idle_cpu_pct": 100 * (idle_b["cpu"] - idle_a["cpu"]) / max(idle_b["t"] - idle_a["t"], 1e-9),
        "idle_mb": max(s["mb"] for s in idle),
        "output_secs": end - flood,
        "output_cpu_secs": fl_b["cpu"] - idle_b["cpu"],
        "peak_mb": max(s["mb"] for s in samples if flood <= s["t"] <= end + 1),
        "after_mb": samples[-1]["mb"],
        "samples": samples,
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("terminal", choices=TERMINALS)
    ap.add_argument("--gb", type=int, default=1, help="times the 1 GB file is printed (default 1)")
    ap.add_argument("--file", type=Path, default=ROOT / "target/bench/big.txt", help="the file to print")
    ap.add_argument("--idle", type=int, default=40, help="seconds of idle before the output (default 40)")
    ap.add_argument("--ferma-app", default=ROOT / "target/Ferma.app")
    ap.add_argument("--alacritty-app", default="/Applications/Alacritty.app")
    ap.add_argument("--ghostty-app", default="/Applications/Ghostty.app")
    ap.add_argument("--iterm-running", action="store_true",
                    help="measure in the iTerm2 that runs: a window of its own, iTerm2 is not quit")
    a = ap.parse_args()
    if a.idle < 30:
        ap.error("--idle below 30 s measures the start-up, not idle (idle is counted from 15 s on)")

    data = a.file.resolve()
    ensure_data(data)
    work = ROOT / "target/bench" / a.terminal
    shutil.rmtree(work, ignore_errors=True)
    marks = work / "marks"
    marks.mkdir(parents=True)
    cmd = ["/bin/sh", str(HERE / "in-window.sh"), str(marks), str(data), str(a.gb), str(a.idle)]
    t = TERMINALS[a.terminal](a, work, cmd)
    try:
        t.launch()
        wait_for("the script in the window", 60, lambda: mtime(marks / "idle-start"))
        time.sleep(1.5)
        size = place(t.pid)
        pids = t.pids()
        print(f"{t.title}: processes {pids}, window {size} pt (wanted {W}x{H})")
        r = measure(pids, marks, timeout=a.idle + 600 * a.gb)
    finally:
        pid = (marks / "pid").read_text().strip() if (marks / "pid").exists() else None
        if pid:
            run("kill", pid)
        t.stop()

    gb = a.gb * data.stat().st_size / 1e9
    r.update(terminal=a.terminal, title=t.title, gb=gb, window=size, processes=pids)
    (work / "result.json").write_text(json.dumps(r, indent=1))
    cpu = f"{r['idle_cpu_pct']:.2f}%" if r["idle_cpu_pct"] >= 0.1 else "< 0.1%"
    print(f"idle ({r['idle_secs']:.0f} s): CPU {cpu}, memory {r['idle_mb']:.0f} MB")
    print(
        f"cat of {gb:.1f} GB: {r['output_secs']:.1f} s ({r['output_secs'] / gb:.1f} s per GB), "
        f"CPU time {r['output_cpu_secs']:.1f} s, memory peak {r['peak_mb']:.0f} MB, "
        f"{AFTER:.0f} s after {r['after_mb']:.0f} MB"
    )
    print(
        f"| {t.title} | {cpu} | {r['idle_mb']:.0f} MB | {r['output_secs']:.1f} s | "
        f"{r['output_cpu_secs']:.1f} s | {r['peak_mb']:.0f} MB | {r['after_mb']:.0f} MB |"
    )


if __name__ == "__main__":
    main()
