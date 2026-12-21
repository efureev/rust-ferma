#!/usr/bin/env python3
"""Records one working turn of a real Claude Code for bench.py: its output with the time of each
read (turn/out.bin: a double time, a u32 length, the bytes) and the JSON of each hook and of each
run of its status line with its time (turn/hooks.jsonl). Prints the CPU Claude Code itself takes
during the turn.

    scripts/bench-agents/record.py <empty folder> [--model haiku]

Claude Code runs in a pseudo-terminal of 199x56 (a full-size Ferma window) in a copy of a small
Python project, with tools allowed only for that folder. It spends a turn of the model, on your
account. Before the recording goes into the repository, take out of it what tells about you: the paths
of your home folder (the hooks carry them: transcript_path, cwd) and the line of the account under
Claude Code's banner ("Haiku 5.5 · <your plan>") — the same length, so that its boxes stay. Then
look at the screen of the recording, not only grep it.
"""
import argparse
import fcntl
import json
import os
import pty
import select
import struct
import sys
import termios
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bench import usage  # noqa: E402

COLS, ROWS = 199, 56
FILES = {
    "calc.py": "def add(a, b):\n    return a - b\n\n\ndef mul(a, b):\n    return a * b\n\n\ndef mean(xs):\n    return sum(xs) / len(xs)\n",
    "test_calc.py": "import unittest\nfrom calc import add, mul, mean\n\n\nclass T(unittest.TestCase):\n"
                    "    def test_add(self):\n        self.assertEqual(add(2, 2), 4)\n\n"
                    "    def test_mul(self):\n        self.assertEqual(mul(3, 4), 12)\n\n"
                    "    def test_mean(self):\n        self.assertEqual(mean([1, 2, 3]), 2)\n\n\n"
                    "if __name__ == \"__main__\":\n    unittest.main()\n",
    "parse.py": "import re\n\nNUM = re.compile(r\"-?\\d+(\\.\\d+)?\")\n\n\ndef numbers(text):\n"
                "    return [float(m.group(0)) for m in NUM.finditer(text)]\n\n\ndef words(text):\n"
                "    return [w for w in re.split(r\"\\W+\", text) if w]\n",
    "report.py": "from calc import mean\nfrom parse import numbers, words\n\n\ndef report(text):\n"
                 "    ns = numbers(text)\n    return {\"words\": len(words(text)), \"numbers\": len(ns), "
                 "\"mean\": mean(ns) if ns else None}\n",
    "README.md": "# calc\n\nSmall helpers: calc.py adds and multiplies, parse.py finds numbers and words in text, "
                 "report.py\nputs both together. Tests: python3 -m unittest.\n",
}
PROMPT = ("Work through these steps with tools, one tool call per step, and say one short sentence before each: "
          "1) ls  2) Read README.md  3) Read calc.py  4) Read test_calc.py  5) Read parse.py  6) Read report.py "
          "7) Run: python3 -m unittest -v  8) Fix the bug in calc.py with Edit  9) Run: python3 -m unittest -v "
          "10) Run: sleep 8  11) Grep for 'def ' in *.py  12) Run: wc -l *.py "
          "13) Use the Agent tool with subagent_type Explore to describe what report.py returns "
          "14) With Edit, add a docstring to each function in parse.py  "
          "15) Run: python3 -c 'import report; print(report.report(\"a 1 b 2\"))' "
          "Then write a review of this small codebase of about 400 words: what each file does, what was wrong, "
          "what is still weak.")
EVENTS = {"UserPromptSubmit": False, "PermissionRequest": False, "Notification": False, "Stop": False,
          "SessionEnd": False, "PreToolUse": True, "PostToolUse": True, "PostToolUseFailure": True,
          "PermissionDenied": True, "PostToolBatch": True, "Interrupt": False}
LOG = ("import sys, time, json, os\nraw = sys.stdin.read()\ntry:\n    d = json.loads(raw)\nexcept Exception:\n"
       "    d = {'unparsed': raw[:2000]}\nwith open(os.environ['JLOG'], 'a') as f:\n"
       "    f.write(json.dumps({'t': time.time(), 'tag': sys.argv[1], 'json': d}, ensure_ascii=False) + '\\n')\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("folder")
    ap.add_argument("--model", default="haiku")
    a = ap.parse_args()
    root = Path(a.folder).resolve()
    work = root / "work"
    work.mkdir(parents=True)
    for name, text in FILES.items():
        (work / name).write_text(text)
    (root / "log.py").write_text(LOG)
    hooks = {e: [{"hooks": [dict({"type": "command", "command": f"python3 {root / 'log.py'} {e}"},
                                 **({"async": True} if asy else {}))]}] for e, asy in EVENTS.items()}
    # The status line too (FR-AG-13): its runs are logged as the hooks are.
    status_line = {"type": "command", "command": f"python3 {root / 'log.py'} StatusLine"}
    (root / "settings.json").write_text(json.dumps({"hooks": hooks, "statusLine": status_line}, indent=1))
    log = root / "hooks.jsonl"
    out = open(root / "out.bin", "wb")
    env = {k: v for k, v in os.environ.items() if not k.startswith("FERMA_")}
    env.update(JLOG=str(log), TERM="xterm-256color", COLORTERM="truecolor")
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execvpe("claude", ["claude", "--model", a.model, "--setting-sources", "project,local", "--settings",
                              str(root / "settings.json"), "--strict-mcp-config", "--permission-mode", "acceptEdits",
                              "--allowedTools", "Read Edit Write Grep Glob Agent Bash(ls:*) Bash(python3:*) "
                              "Bash(sleep:*) Bash(cat:*) Bash(wc:*)"], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
    seen = bytearray()

    def pump(sec):
        end = time.time() + sec
        while time.time() < end:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    d = os.read(fd, 65536)
                except OSError:
                    return
                if not d:
                    return
                seen.extend(d)
                out.write(struct.pack("<dI", time.time(), len(d)) + d)
                out.flush()

    def events():
        try:
            return [json.loads(l) for l in open(log)]
        except FileNotFoundError:
            return []

    def wait_for(tag, sec):
        end = time.time() + sec
        while time.time() < end:
            pump(0.3)
            if any(e.get("tag") == tag for e in events()):
                return True
        return False

    def send(b, note):
        with open(log, "a") as f:
            f.write(json.dumps({"t": time.time(), "tag": "DRIVER", "say": note}) + "\n")
        os.write(fd, b)

    pump(6)
    if b"trust" in bytes(seen).lower():
        send(b"\x1b[B", "trust: Down")
        pump(1)
        send(b"\r", "trust: Enter")
        pump(6)
    send(PROMPT.encode(), "prompt")
    pump(1)
    send(b"\r", "Enter")
    wait_for("UserPromptSubmit", 30)
    u0, t0 = usage(pid), time.time()
    ok = wait_for("Stop", 400)
    u1, t1 = usage(pid), time.time()
    pump(4)
    send(b"/exit", "exit")
    pump(1)
    send(b"\r", "Enter")
    pump(5)
    try:
        os.kill(pid, 15)
    except OSError:
        pass
    print(f"turn {'done' if ok else 'NOT done'}: {t1 - t0:.1f} s; Claude Code itself "
          f"{(u1['cpu'] - u0['cpu']) / (t1 - t0):.1f} ms of CPU a second, {(u1['wake'] - u0['wake']) / (t1 - t0):.0f} wakeups")
    print(f"put {root / 'out.bin'} and {root / 'hooks.jsonl'} into scripts/bench-agents/turn/")


if __name__ == "__main__":
    main()
