#!/usr/bin/env python3
"""Measures how fast a terminal opens (docs/testing.md, NFR-PERF-8): from the start of its
process to its first window on the screen. The terminals given are started in turn, round
after round, so a slow minute of the Mac falls on all of them.

    scripts/bench-terminals/startup.py ferma appkit alacritty ghostty [--runs 8]
    scripts/bench-terminals/startup.py ferma ferma=/tmp/old/Ferma.app   # before and after

appkit is the floor: an AppKit app that only opens an empty window, as large as Ferma's
saved window. For Ferma the script
also reads the marks FERMA_DEBUG_TIMING prints (milliseconds since the process started):
the first frame, a new tab, the settings window and a new window, and starts it once more
per round with fermad stopped (cold). Ferma runs on a socket and settings file of its own,
so the Ferma in use is not touched; every terminal runs /bin/cat instead of a shell, so a
shell's start-up files do not count.

Prints the median, the range and the number of runs of each number (a run whose window did
not show is left out) and saves them to target/bench/startup.json.
Needs: Xcode command line tools (swiftc); Alacritty and Ghostty not running.
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
OUT = ROOT / "target/bench"


def compile_swift(name):
    src, exe = HERE / f"{name}.swift", OUT / name
    if not exe.exists() or exe.stat().st_mtime < src.stat().st_mtime:
        OUT.mkdir(parents=True, exist_ok=True)
        subprocess.run(["swiftc", "-O", src, "-o", exe], check=True)
    return exe


def first_window(cmd, env=None, hold_ms=1500):
    """Runs cmd under first-window; returns (ms to the window, the FERMA_DEBUG_TIMING marks)."""
    env = dict(os.environ, **(env or {}), FIRST_WINDOW_HOLD=str(hold_ms))
    r = subprocess.run([str(compile_swift("first-window")), *map(str, cmd)], env=env, capture_output=True, text=True)
    out = r.stdout + r.stderr
    window = re.search(r"^window ([\d.]+)", out, re.M)
    marks = {m[0]: float(m[1]) for m in re.findall(r"^ferma: timing (\S+) ([\d.]+)", out, re.M)}
    shown = float(window[1]) if window else -1.0
    return (shown if shown >= 0 else None), marks


class Ferma:
    def __init__(self, app):
        self.app = Path(app).resolve()
        if not (self.app / "Contents/MacOS/ferma").exists():
            sys.exit(f"no Ferma at {self.app}: build it with scripts/bundle.sh or pass --ferma-app")
        self.dir = Path(tempfile.mkdtemp(prefix="ferma-startup-"))
        config = self.dir / "config.toml"
        config.write_text('command = ["/bin/cat"]\ncursor_blink = false\nnotifications.enabled = false\n')
        self.env = {"FERMA_SOCKET": str(self.dir / "fermad.sock"), "FERMA_CONFIG": str(config)}

    def shutdown(self):
        env = dict(os.environ, **self.env)
        subprocess.run([self.app / "Contents/MacOS/fermactl", "shutdown"], env=env, capture_output=True)
        # A cold start needs fermad gone, not only asked to go.
        daemon = ["pgrep", "-f", f"fermad --socket {re.escape(self.env['FERMA_SOCKET'])}"]
        end = time.time() + 10
        while subprocess.run(daemon, capture_output=True).returncode == 0:
            if time.time() > end:
                sys.exit("fermad did not stop in 10 s")
            time.sleep(0.05)
        time.sleep(0.3)

    def round(self):
        """A cold start, then a warm one that also opens a tab, the settings and a window."""
        got = {}
        self.shutdown()
        cmd = [self.app / "Contents/MacOS/ferma"]
        env = dict(self.env, FERMA_DEBUG_TIMING="1")
        shown, marks = first_window(cmd, env)
        got["cold: window on screen"] = shown
        got["cold: first frame"] = marks.get("first_frame")
        time.sleep(0.7)
        env["FERMA_DEBUG_ACTIONS"] = "new_tab\nsettings\nnew_window"
        shown, marks = first_window(cmd, env, hold_ms=4500)
        got["window on screen"] = shown
        got["first frame"] = marks.get("first_frame")
        for name, start, end in [
            ("new tab", "tab_request", "tab_frame"),
            ("settings window built", "settings_request", "settings_built"),
            ("settings window", "settings_request", "settings_shown"),
            ("new window", "window_request", "window_frame"),
        ]:
            if start in marks and end in marks:
                got[name] = marks[end] - marks[start]
        return got

    def stop(self):
        self.shutdown()
        shutil.rmtree(self.dir, ignore_errors=True)


class Other:
    def __init__(self, cmd):
        self.cmd = cmd

    def round(self):
        return {"window on screen": first_window(self.cmd)[0]}

    def stop(self):
        pass


def saved_size():
    """Width and height of Ferma's first window as AppKit saved it, or nothing."""
    r = subprocess.run(["defaults", "read", "dev.ferma.Ferma", "NSWindow Frame FermaMain"], capture_output=True, text=True)
    parts = r.stdout.split()
    return parts[2:4] if r.returncode == 0 and len(parts) >= 4 else []


NAMES = ("ferma", "appkit", "alacritty", "ghostty")


def make(name, a, work):
    if name == "ferma":
        return Ferma(a.ferma_app)
    if name.startswith("ferma="):
        return Ferma(name.removeprefix("ferma="))
    if name == "appkit":
        return Other([compile_swift("empty-window"), *saved_size()])
    if name == "alacritty":
        config = work / "alacritty.toml"
        config.write_text('[terminal.shell]\nprogram = "/bin/cat"\n')
        return Other([Path(a.alacritty_app) / "Contents/MacOS/alacritty", "--config-file", config])
    if name == "ghostty":
        config = work / "ghostty.conf"
        config.write_text("command = /bin/cat\nwindow-save-state = never\nconfirm-close-surface = false\n")
        exe = Path(a.ghostty_app) / "Contents/MacOS/ghostty"
        return Other([exe, "--config-default-files=false", f"--config-file={config}"])
    raise AssertionError(name)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("terminals", nargs="+")
    ap.add_argument("--runs", type=int, default=8)
    ap.add_argument("--ferma-app", default=ROOT / "target/Ferma.app")
    ap.add_argument("--alacritty-app", default="/Applications/Alacritty.app")
    ap.add_argument("--ghostty-app", default="/Applications/Ghostty.app")
    a = ap.parse_args()
    for name in a.terminals:
        if name not in NAMES and not name.startswith("ferma="):
            sys.exit(f"no terminal {name}: ferma, ferma=PATH, appkit, alacritty or ghostty")
    work = Path(tempfile.mkdtemp(prefix="startup-"))
    terms = {name: make(name, a, work) for name in a.terminals}
    results = {name: {} for name in terms}
    try:
        # One round unmeasured: the first start of a program after a build reads it from disk.
        for t in terms.values():
            t.round()
        for i in range(a.runs):
            print(f"round {i + 1} of {a.runs}", file=sys.stderr)
            for name, t in terms.items():
                for key, ms in t.round().items():
                    if ms is not None:
                        results[name].setdefault(key, []).append(round(ms, 1))
                time.sleep(0.7)
    finally:
        for t in terms.values():
            t.stop()
        shutil.rmtree(work, ignore_errors=True)
    summary = {}
    for name, numbers in results.items():
        for key, values in numbers.items():
            med = statistics.median(values)
            summary.setdefault(name, {})[key] = {"median": med, "min": min(values), "max": max(values), "all": values}
            runs = f"{len(values)} runs" + ("" if len(values) == a.runs else f" of {a.runs}")
            print(f"{name:10} {key:24} median {med:6.1f} ms   {min(values):6.1f}–{max(values):6.1f}   {runs}")
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "startup.json").write_text(json.dumps(summary, indent=1, ensure_ascii=False) + "\n")


if __name__ == "__main__":
    main()
