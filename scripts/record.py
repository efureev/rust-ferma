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

Compilers and test runners (cargo-error, tsc-error, pytest-fail, claude-paths) run in
a small project with mistakes that the script writes into a temporary folder; tsc comes
through npx, pytest is $PYTEST (default: pytest on PATH).
"""

import os
import pty
import re
import tempfile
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

# apt on Linux keeps its progress on the last row: the sequences of apt's
# install-progress.cc (SetupTerminalScrollArea, DrawStatusLine, ResetTerminalScrollArea),
# with dpkg's lines scrolling in the region above. There is no apt on a Mac.
APT_PROGRESS = r"""
import sys, time
rows, out = %d, sys.stdout
for i in range(1, 6):
    out.write(f"Get:{i} http://deb.example.org/debian stable/main pkg-{i} 1.0 [{i * 17} kB]\n")
out.write(f"\n\0337\033[0;{rows - 1}r\0338\033[1A")
for i in range(1, 46):
    out.write(f"Unpacking pkg-{i} (1.0) ...\n")
    bar = "#" * (i * 60 // 45)
    out.write(f"\0337\033[{rows};0f\033[42m\033[30mProgress: [{i * 100 // 45:3}%%]\033[49m\033[39m [{bar:<60}]\0338")
    out.flush()
    time.sleep(0.01)
out.write(f"\n\0337\033[0;{rows}r\0338\033[1A\033[J")
out.write("Processing triggers for man-db (2.11.2-2) ...\n")
out.flush()
time.sleep(1)
""" % ROWS

# A log under a header pinned to the first row: the region is rows 2 to the last, and the lines
# longer than the screen wrap at its bottom (every third one; every sixth one with a wide
# character that does not fit the last column).
HEADER_LOG = r"""
import sys, time
rows, cols, out = %d, %d, sys.stdout
out.write(f"\033[H\033[2J\033[7m{'build: 36 steps':<{cols}}\033[0m\033[2;{rows}r\033[2;1H")
for i in range(1, 37):
    line = f"step {i:2} "
    if i %% 6 == 0:
        line += "a" * (cols - 1 - len(line)) + "\u6f22\u5b57 ends step " + str(i)
    elif i %% 3 == 0:
        line += " ".join(f"obj{n:03}.o" for n in range(i, i + 13)) + f" ends step {i}"
    else:
        line += "ok"
    out.write(line + "\n")
    out.flush()
    time.sleep(0.01)
time.sleep(1)
""" % (ROWS, COLS)

# The five underlines a program can ask for (SGR 4:1 to 4:5) in colours of their own (SGR 58),
# by vim as spell checkers and language servers mark mistakes in it: a style a line.
VIM_UNDERLINES = r"""
set nocompatible noswapfile shortmess+=I laststatus=0 t_Co=256
let &t_us = "\e[4m" | let &t_ue = "\e[24m"
let &t_Us = "\e[4:2m" | let &t_Cs = "\e[4:3m" | let &t_ds = "\e[4:4m" | let &t_Ds = "\e[4:5m"
let &t_Ce = "\e[4:0m" | let &t_AU = "\e[58;5;%dm"
call setline(1, ["straight: the quick brown fox", "double: jumps over the lazy dog", "wave: teh mistake, \u6f22\u5b57 too",
  \ "dots: a warning (here)", "dashes: some_unused_name", "no line at all"])
let styles = ["underline", "underdouble", "undercurl", "underdotted", "underdashed"]
for i in range(5)
  execute "highlight Line" . i "cterm=" . styles[i] "ctermul=" . [15, 12, 9, 11, 10][i]
  call matchadd("Line" . i, '\%' . (i + 1) . 'l: \zs.*')
endfor
"""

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
    "vim-underlines": (["sh", "-c", 'f=$(mktemp) && printf %s "$0" > "$f" && vim -n -i NONE -u "$f"; rm -f "$f"',
                        VIM_UNDERLINES], [1.5]),
    "top": (["sh", "-c", "exec top -s 30 -pid $$"], [2.5]),
    "unicode": (["sh", "-c", "printf 'cafe\\314\\201 \\346\\274\\242\\345\\255\\227 \\360\\237\\221\\251\\342\\200\\215\\360\\237\\222\\273 \\342\\224\\214\\342\\224\\200\\342\\224\\220\\n'; "
                 "printf '\\033(0lqqk\\nx  x\\nmqqj\\033(B\\n'; "
                 "printf '\\033[1;31mbold red\\033[0m \\033[4:3munder\\033[0m \\033[38;2;10;200;30mrgb\\033[0m\\n'; "
                 "printf '\\033]8;;https://example.com\\033\\\\link\\033]8;;\\033\\\\\\n'; sleep 2"], [1.0]),
    "claude-start": (["claude"], [6.0, b"/", 1.5]),
    # FR-VT-13: a letter put in at the start of a command of three rows: fish draws the rows anew,
    # then the first one once more to its last column, and the command is one line all the same.
    "fish-edit": (["fish", "--no-config", "-C", "function fish_prompt; echo -n '$ '; end; function fish_right_prompt; end; "
                   "function fish_title; end; set fish_autosuggestion_enabled 0; set fish_greeting; cd /"],
                  [1.5, b"echo " + b"abcdefghijklmnopqrstuvwxyz" * 9 + b" END", 1.0, b"\x01", 0.5, b"X", 1.0]),
    "apt-progress": (["python3", "-c", APT_PROGRESS], [2.0]),
    "header-log": (["python3", "-c", HEADER_LOG], [1.0]),
    # FR-IN-11: places in files as tools print them, in the project of make_project().
    # FR-TAB-17: cargo tells its progress by OSC 9;4 when asked to.
    "cargo-progress": (["sh", "-c", "CARGO_TERM_PROGRESS_TERM_INTEGRATION=true CARGO_TERM_COLOR=always exec cargo build"],
                       [20.0]),
    "cargo-error": (["sh", "-c", "CARGO_TERM_COLOR=always exec cargo build"], [20.0]),
    "tsc-error": (["sh", "-c", "npx -y -p typescript@5 tsc --noEmit --pretty app.ts; "
                   "npx -y -p typescript@5 tsc --noEmit --pretty false app.ts"], [60.0]),
    "pytest-fail": (["sh", "-c", '"${PYTEST:-pytest}" -q --color=yes test_calc.py; '
                     '"${PYTEST:-pytest}" -q --color=yes --tb=line test_calc.py; python3 crash.py'], [20.0]),
    "claude-paths": (["claude"], [6.0, b"\x1b[B", 0.5, b"\r", 6.0,
                      b"Where is fn add defined? Answer with path:line only, read nothing else.", 0.5, b"\r", 40.0]),
}

IN_PROJECT = {"cargo-error", "cargo-progress", "tsc-error", "pytest-fail", "claude-paths"}


PROJECT_FILES = {
    "Cargo.toml": '[package]\nname = "calc"\nversion = "0.1.0"\nedition = "2021"\n',
    "src/main.rs": "mod math;\n\nfn main() {\n    let n: u32 = math::add(2, 2);\n    println!(\"{n}\");\n}\n",
    "src/math.rs": "pub fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\n",
    "app.ts": "const total: number = sum([1, 2]);\n\nfunction sum(xs: number[]): string {\n  return xs.join();\n}\n",
    "calc.py": "def add(a, b):\n    return a - b\n",
    "test_calc.py": "from calc import add\n\n\ndef test_add():\n    assert add(2, 2) == 4\n",
    "crash.py": "from calc import add\n\nprint(add(1, None))\n",
}


def make_project():
    # In /tmp: the paths the tools print go into the recordings and say nothing of the Mac.
    root = os.path.realpath(tempfile.mkdtemp(prefix="calc-", dir="/tmp"))
    for name, text in PROJECT_FILES.items():
        path = os.path.join(root, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)
    return root

ANSWERS = [
    (b"\x1b[>c", b"\x1b[>1;10;0c"),
    (b"\x1b[>0c", b"\x1b[>1;10;0c"),
    (b"\x1b[c", b"\x1b[?62;22c"),
    (b"\x1b[0c", b"\x1b[?62;22c"),
]


# What a recording must not keep: the plan of the Claude account in the banner of Claude Code.
SCRUB = [re.compile(rb" \xc2\xb7 Claude (?:Pro|Max|Ultra|Team|Enterprise)\b")]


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


def record(name, argv, steps, cwd=None):
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        if cwd:
            os.chdir(cwd)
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
    data = bytes(out)
    for pattern in SCRUB:
        data = pattern.sub(lambda m: b" " * len(m.group(0)), data)
    path = os.path.join(FIXTURES, name + ".bytes")
    with open(path, "wb") as f:
        f.write(data)
    print(f"{name}: {len(out)} bytes")


def main():
    os.makedirs(FIXTURES, exist_ok=True)
    names = sys.argv[1:] or list(SCENARIOS)
    project = make_project() if IN_PROJECT.intersection(names) else None
    for name in names:
        argv, steps = SCENARIOS[name]
        record(name, argv, steps, project if name in IN_PROJECT else None)


if __name__ == "__main__":
    main()
