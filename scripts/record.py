#!/usr/bin/env python3
"""Records the raw output of a real program for ferma-core replay tests.

Runs each scenario in a pseudo-terminal of a fixed size, types its keys with
pauses, and saves every byte the program wrote to
crates/ferma-core/tests/fixtures/<name>.bytes. Device attribute queries get the
same answers as ferma-core gives; other queries stay unanswered.

    python3 scripts/record.py            # all scenarios
    python3 scripts/record.py vim less   # some of them

After recording, regenerate and review the snapshots:
    FERMA_BLESS=1 cargo test -p ferma-core --test recordings
"""

import os
import pty
import select
import signal
import struct
import sys
import termios
import fcntl
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FIXTURES = os.path.join(ROOT, "crates", "ferma-core", "tests", "fixtures")
COLS, ROWS = 100, 30

# name -> (command, steps); a step is a pause in seconds or bytes to type.
SCENARIOS = {
    "ls-colors": (["ls", "-laG", "/usr/bin"], [1.0]),
    "git-log-graph": (["git", "--no-pager", "-C", ROOT, "log", "--graph", "--stat", "--color=always",
                                "--format=%C(yellow)%h%C(auto)%d%Creset %s%n%n%b", "-n", "20"], [1.0]),
    "less-search": (["less", "-R", os.path.join(ROOT, "docs", "tz.md")],
                    [1.0, b" ", 0.5, b" ", 0.5, b"/vte\r", 0.8, b"n", 0.8]),
    "vim-edit": (["vim", "-n", "-u", "DEFAULTS", "-i", "NONE", "-c", "syntax on",
                  os.path.join(ROOT, "crates", "ferma-core", "src", "grid.rs")],
                 [1.5, b"40G", 0.5, b":vsplit\r", 0.8, b"\x17l", 0.3, b"Gzz", 0.5,
                  b"Onew line \xc3\xa9\xe6\xbc\xa2\xe5\xad\x97 text\x1b", 0.8]),
    "top": (["sh", "-c", "exec top -s 30 -pid $$"], [2.5]),
    "unicode": (["sh", "-c", "printf 'cafe\\314\\201 \\346\\274\\242\\345\\255\\227 \\360\\237\\221\\251\\342\\200\\215\\360\\237\\222\\273 \\342\\224\\214\\342\\224\\200\\342\\224\\220\\n'; "
                 "printf '\\033(0lqqk\\nx  x\\nmqqj\\033(B\\n'; "
                 "printf '\\033[1;31mbold red\\033[0m \\033[4:3munder\\033[0m \\033[38;2;10;200;30mrgb\\033[0m\\n'; "
                 "printf '\\033]8;;https://example.com\\033\\\\link\\033]8;;\\033\\\\\\n'; sleep 2"], [1.0]),
    "claude-start": (["claude"], [6.0, b"/", 1.5]),
}

ANSWERS = [
    (b"\x1b[>c", b"\x1b[>1;10;0c"),
    (b"\x1b[>0c", b"\x1b[>1;10;0c"),
    (b"\x1b[c", b"\x1b[?62;22c"),
    (b"\x1b[0c", b"\x1b[?62;22c"),
]


def answer(chunk, fd):
    for query, reply in ANSWERS:
        if query in chunk:
            os.write(fd, reply)


def drain(fd, out, seconds):
    end = time.monotonic() + seconds
    while True:
        left = end - time.monotonic()
        if left <= 0:
            return
        r, _, _ = select.select([fd], [], [], left)
        if not r:
            return
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return
        if not chunk:
            return
        out.extend(chunk)
        answer(chunk, fd)


def record(name, argv, steps):
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        env = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE") and k != "TMUX"}
        env.update(TERM="xterm-256color", LANG="en_US.UTF-8", LC_ALL="en_US.UTF-8", COLUMNS=str(COLS), LINES=str(ROWS))
        env.pop("COLORTERM", None)
        os.execvpe(argv[0], argv, env)
    out = bytearray()
    for step in steps:
        if isinstance(step, bytes):
            os.write(fd, step)
            drain(fd, out, 0.05)
        else:
            drain(fd, out, step)
    drain(fd, out, 0.5)
    os.kill(pid, signal.SIGKILL)
    os.waitpid(pid, 0)
    os.close(fd)
    path = os.path.join(FIXTURES, name + ".bytes")
    with open(path, "wb") as f:
        f.write(out)
    print(f"{name}: {len(out)} bytes")


def main():
    os.makedirs(FIXTURES, exist_ok=True)
    names = sys.argv[1:] or list(SCENARIOS)
    for name in names:
        argv, steps = SCENARIOS[name]
        record(name, argv, steps)


if __name__ == "__main__":
    main()
