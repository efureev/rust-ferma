#!/usr/bin/env python3
"""The cost of working agents in one Ferma window (docs/testing.md, 2.1): tabs run the stand-in
`claude` (the turn of a real Claude Code that record.py took, replayed with its hooks), and the CPU
of the window, of fermad and of the hooks' processes is counted for a minute.

    scripts/bench-agents/bench.py [--app target/Ferma.app] [--rounds 2] [--seconds 60]
                                  [--cases one-front,one-back,ten-front,ten-back,idle]
                                  [--hooks status,all]

Cases (the last tab to start is the one in front): one-front — one agent in front; one-back — one
agent behind a shell; ten-front — ten agents, one of them in front; ten-back — ten agents behind a
shell; idle — eleven shells. Hooks: status — those of the statuses only (as before FR-AG-12), calls —
every hook `fermactl hooks print` gives but the status line (FR-AG-13), all — all of them, none. The cases and hooks run in turns, round after round.
Results: a table, and target/bench/agents/results.jsonl.

CPU and wakeups are proc_pid_rusage of the processes; the hooks' CPU is the children's CPU of the
stand-ins (sh and fermactl of each call). Ferma comes from --app (scripts/bundle.sh builds it), on a
socket and settings of its own: the Ferma in use is not touched. Its window opens in front and must
stay uncovered for the run: a covered window draws nothing.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
CASES = {
    "one-front": ["agent"],
    "one-back": ["agent", "idle"],
    "ten-front": ["agent"] * 10,
    "ten-back": ["agent"] * 10 + ["idle"],
    "idle": ["idle"] * 11,
}
STATUS = ["UserPromptSubmit", "PermissionRequest", "Notification", "Stop", "SessionEnd"]
SETTLE = 12  # seconds after the last tab starts: every agent is in its turn


class Usage(ctypes.Structure):
    # struct rusage_info_v2
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(n, ctypes.c_uint64) for n in (
        "user", "system", "idle_wakeups", "interrupt_wakeups", "pageins", "wired", "resident", "footprint",
        "start", "exit", "child_user", "child_system", "child_idle_wakeups", "child_interrupt_wakeups",
        "child_pageins", "child_elapsed", "read", "written")]


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


_proc = ctypes.CDLL("/usr/lib/libproc.dylib")
_tb = Timebase()
ctypes.CDLL("/usr/lib/libSystem.dylib").mach_timebase_info(ctypes.byref(_tb))
TICK_MS = _tb.numer / _tb.denom / 1e6


def usage(pid):
    """CPU (ms), wakeups, footprint (MB) and CPU of the waited-for children (ms) of a process."""
    u = Usage()
    if _proc.proc_pid_rusage(int(pid), 2, ctypes.byref(u)) != 0:
        return None
    return {"cpu": (u.user + u.system) * TICK_MS, "wake": u.idle_wakeups + u.interrupt_wakeups,
            "mb": u.footprint / 2**20, "child_cpu": (u.child_user + u.child_system) * TICK_MS}


def pgrep(pattern):
    out = subprocess.run(["pgrep", "-f", pattern], capture_output=True, text=True).stdout
    return [int(p) for p in out.split()]


def hook_commands(ctl, env):
    out = json.loads(subprocess.run([ctl, "hooks", "print"], env=env, capture_output=True, text=True, check=True).stdout)
    commands = {e: g[0]["hooks"][0]["command"] for e, g in out["hooks"].items()}
    # FR-AG-13: the status line, run as a hook of its own name.
    if "statusLine" in out:
        commands["StatusLine"] = out["statusLine"]["command"]
    return commands


def one(app, case, hooks, seconds):
    ctl = str(app / "Contents/MacOS/fermactl")
    run = Path(tempfile.mkdtemp(prefix="fa-"))
    sock = run / "f.sock"
    config = run / "config.toml"
    plan = run / "plan"
    shutil.copy(HERE / "claude", run / "claude")
    plan.write_text("\n".join(CASES[case]) + "\n")
    config.write_text(f'command = ["{run / "claude"}"]\ncursor_blink = false\nnotifications.enabled = false\n')
    env = dict(os.environ, FERMA_SOCKET=str(sock), FERMA_CONFIG=str(config))
    env.pop("FERMA_RUN", None)
    commands = hook_commands(ctl, env)
    events = {
        "none": [],
        "status": STATUS,
        "calls": [e for e in commands if e != "StatusLine"],
        "all": list(commands),
    }[hooks]
    (run / "run.json").write_text(json.dumps({"turn": str(HERE / "turn"), "commands": commands, "events": events,
                                              "plan": str(plan), "bin": str(app / "Contents/MacOS")}))
    actions = "\n".join(["new_tab"] * (len(CASES[case]) - 1))
    window = re.escape(str(app / "Contents/MacOS/ferma")) + "$"
    before = set(pgrep(window))
    subprocess.run(["open", "-n", "--env", f"FERMA_SOCKET={sock}", "--env", f"FERMA_CONFIG={config}",
                    "--env", f"FERMA_DEBUG_ACTIONS={actions}", "-a", str(app)], check=True)
    try:
        for _ in range(100):
            new = set(pgrep(window)) - before
            if new:
                break
            time.sleep(0.1)
        else:
            raise SystemExit("the window did not start")
        wpid = new.pop()
        time.sleep(len(CASES[case]) + SETTLE)  # new_tab: one a second
        dpid = pgrep(f"fermad .*{re.escape(str(sock))}")[0]
        agents = pgrep(re.escape(str(run / "claude")))

        def stats():
            out = subprocess.run([ctl, "stats", "--json"], env=env, capture_output=True, text=True).stdout
            return json.loads(out) if out.strip().startswith("{") else {}

        def snap():
            return {"t": time.monotonic(), "w": usage(wpid), "d": usage(dpid), "a": [usage(p) for p in agents],
                    "s": stats()}

        s0 = snap()
        time.sleep(seconds)
        s1 = snap()
        # The longest a call shown runs now: no call of the turn runs over 10 s, so more is an end
        # that never came (FR-AG-12). One look at the end: an end lost in the middle of the run is
        # covered by the next start a second later, and is not seen here.
        listed = subprocess.run([ctl, "list", "--json"], env=env, capture_output=True, text=True).stdout
        longest = max([t.get("doing_ms") or 0 for t in json.loads(listed or "[]")], default=0)
        dt = s1["t"] - s0["t"]
        per_s = lambda a, b: round((b - a) / dt, 2)
        counter = lambda k: per_s(int(s0["s"].get(k, 0)), int(s1["s"].get(k, 0)))
        return {
            "case": case, "hooks": hooks, "agents": len(agents), "seconds": round(dt, 1),
            "window_ms_s": per_s(s0["w"]["cpu"], s1["w"]["cpu"]),
            "window_wakeups_s": per_s(s0["w"]["wake"], s1["w"]["wake"]),
            "window_mb": round(s1["w"]["mb"], 1),
            "fermad_ms_s": per_s(s0["d"]["cpu"], s1["d"]["cpu"]),
            "fermad_wakeups_s": per_s(s0["d"]["wake"], s1["d"]["wake"]),
            "fermad_mb": round(s1["d"]["mb"], 1),
            "hooks_ms_s": round(sum((b or {}).get("child_cpu", 0) - (a or {}).get("child_cpu", 0)
                                    for a, b in zip(s0["a"], s1["a"])) / dt, 2),
            "frames_s": counter("frames.sent"),
            "output_kb_s": round(counter("output.bytes") / 1024, 1),
            "sessions": s1["s"].get("daemon.sessions"),
            "longest_call_s": round(longest / 1000, 1),
            "load": round(os.getloadavg()[0], 2),
        }
    finally:
        subprocess.run([ctl, "shutdown"], env=env, capture_output=True)
        time.sleep(1)
        for p in set(pgrep(window)) - before:
            subprocess.run(["kill", str(p)])
        time.sleep(0.5)
        shutil.rmtree(run, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--app", default=str(ROOT / "target/Ferma.app"))
    ap.add_argument("--rounds", type=int, default=2)
    ap.add_argument("--seconds", type=float, default=60)
    ap.add_argument("--cases", default="one-front,one-back,ten-front,ten-back,idle")
    ap.add_argument("--hooks", default="status,all")
    a = ap.parse_args()
    app = Path(a.app).resolve()
    if not (app / "Contents/MacOS/ferma").exists():
        raise SystemExit(f"no Ferma at {app}: build it with scripts/bundle.sh or pass --app")
    cases = a.cases.split(",")
    hooks = a.hooks.split(",")
    out = ROOT / "target/bench/agents/results.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    cols = ["window_ms_s", "window_wakeups_s", "window_mb", "fermad_ms_s", "fermad_mb", "hooks_ms_s", "frames_s",
            "sessions", "longest_call_s", "load"]
    print(f"{'case':10} {'hooks':6} {'agents':>6} " + " ".join(f"{c.replace('_s', '/s'):>14}" for c in cols))
    for _ in range(a.rounds):
        for case in cases:
            for h in (["none"] if case == "idle" else hooks):
                r = one(app, case, h, a.seconds)
                with open(out, "a") as f:
                    f.write(json.dumps(r) + "\n")
                print(f"{r['case']:10} {r['hooks']:6} {r['agents']:>6} " + " ".join(f"{r[c]!s:>14}" for c in cols),
                      flush=True)


if __name__ == "__main__":
    main()
