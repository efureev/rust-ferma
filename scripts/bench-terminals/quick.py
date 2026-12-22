#!/usr/bin/env python3
"""Measures the quick terminal (docs/testing.md; NFR-PERF-17, NFR-IDLE-6, NFR-MEM-11):

    scripts/bench-terminals/quick.py [--ferma-app target/Ferma.app] [--shows 15]

- times: from the shortcut to the keyboard in the window, to the window with a fresh screen and
  to the window gone (the marks of FERMA_DEBUG_TIMING), the first call apart from the others;
- idle: hidden with five tabs, frames drawn and messages sent to the window while they print,
  wakeups of ferma and fermad while they are silent;
- memory: footprint at rest of a Ferma with the quick terminal off, on but never called, hidden
  after a call, and of one with a second ordinary window.

The parts run at the same time, each on a socket and settings file of its own, so the Ferma in
use is not touched; the times are measured first, alone. About a minute. Its windows come to the
screen and take the keyboard for the first half of it.
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
ON = "quick_terminal.enabled = true\n"


class Ferma:
    def __init__(self, app, settings="", actions=()):
        self.bin = Path(app).resolve() / "Contents/MacOS"
        self.dir = Path(tempfile.mkdtemp(prefix="ferma-quick-"))
        config = self.dir / "config.toml"
        config.write_text(f'{settings}command = ["/bin/sh"]\nnotifications.enabled = false\n')
        self.env = {
            "HOME": str(self.dir),
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "LANG": "en_US.UTF-8",
            "FERMA_SOCKET": str(self.dir / "f.sock"),
            "FERMA_CONFIG": str(config),
        }
        env = dict(self.env, FERMA_DEBUG_TIMING="1", FERMA_DEBUG_ACTIONS="\n".join(actions))
        self.log = open(self.dir / "log", "w+")
        self.app = subprocess.Popen([self.bin / "ferma"], env=env, stdout=self.log, stderr=self.log)

    def ctl(self, *args):
        r = subprocess.run([self.bin / "fermactl", *args], env=self.env, capture_output=True, text=True, check=True)
        return r.stdout

    def marks(self):
        self.log.flush()
        text = (self.dir / "log").read_text()
        return [(m[0], float(m[1])) for m in re.findall(r"^ferma: timing (\S+) ([\d.]+)", text, re.M)]

    def daemon(self):
        r = subprocess.run(["pgrep", "-f", f"fermad --socket {self.env['FERMA_SOCKET']}"], capture_output=True, text=True)
        return int(r.stdout.split()[0])

    def stop(self):
        self.app.terminate()
        self.app.wait(10)
        subprocess.run([self.bin / "fermactl", "shutdown"], env=self.env, capture_output=True)
        self.log.close()
        shutil.rmtree(self.dir, ignore_errors=True)


def footprint(pid):
    out = subprocess.run(["footprint", "-f", "bytes", "-p", str(pid)], capture_output=True, text=True).stdout
    return int(re.search(r"phys_footprint: (\d+) B", out)[1]) / (1 << 20)


def times(app, shows):
    f = Ferma(app, ON, ["quick"] * (2 * shows))
    time.sleep(2 * shows + 2.5)
    got, at = {}, None
    for name, ms in f.marks():
        if name == "quick_request":
            at = ms
        elif name.startswith("quick_") and at is not None:
            got.setdefault(name.removeprefix("quick_"), []).append(round(ms - at, 1))
    f.stop()
    return got


def report(got):
    for name, what in [("keys", "keyboard in it"), ("shown", "shown, fresh screen"), ("hidden", "hidden")]:
        v = got[name]
        rest = v[1:]
        print(f"{what:22} first {v[0]:6.1f} ms   then median {statistics.median(rest):6.1f} ms, worst {max(rest):6.1f}   {len(v)} runs")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ferma-app", default=ROOT / "target/Ferma.app")
    ap.add_argument("--shows", type=int, default=12)
    a = ap.parse_args()
    report(times(a.ferma_app, a.shows))

    # The idle Ferma: called at 1 s, its tabs opened while it is on the screen, hidden at 5 s.
    idle = Ferma(a.ferma_app, ON, ["quick", "wait", "wait", "wait", "quick"])
    rest = {
        "off": Ferma(a.ferma_app),
        "on, never called": Ferma(a.ferma_app, ON),
        "called and hidden": Ferma(a.ferma_app, ON, ["quick", "wait", "quick"]),
        "off, second window": Ferma(a.ferma_app, "", ["new_window"]),
    }
    try:
        time.sleep(2.5)
        for _ in range(5):
            idle.ctl("new", "--", "/bin/sh", "-c", "for i in $(seq 75); do date; sleep 0.2; done; exec sleep 1000")
        time.sleep(5)
        before = json.loads(idle.ctl("stats", "--json"))
        time.sleep(6)
        after = json.loads(idle.ctl("stats", "--json"))
        (idle.dir / "before.json").write_text(json.dumps(before))
        print("hidden, five tabs print:", changes(before, after))
        time.sleep(14)
        for name, f in rest.items():
            print(f"footprint, {name:20} {footprint(f.app.pid):6.1f} MB")
        pids = [str(idle.app.pid), str(idle.daemon())]
        args = [x for p in pids for x in ("-pid", p)]
        top = subprocess.run(["top", "-l", "2", "-s", "15", "-stats", "pid,command,idlew", *args], capture_output=True, text=True)
        last = [l.split() for l in top.stdout.strip().split("\n")[-len(pids):]]
        for pid, name, wakeups in last:
            print(f"hidden, silent, 15 s: {name} {wakeups} wakeups")
    finally:
        for f in [idle, *rest.values()]:
            f.stop()


def changes(before, after, path=""):
    """The counters of frames and messages that moved."""
    out = {}
    for k, v in after.items():
        if isinstance(v, dict):
            out.update(changes(before.get(k, {}), v, f"{path}{k}."))
        elif isinstance(v, (int, float)) and re.search("frame|screen|messages|bytes_out", k):
            out[path + k] = v - before.get(k, 0)
    return out


if __name__ == "__main__":
    main()
