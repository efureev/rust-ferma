#!/usr/bin/env python3
"""Cases of live-fermad.py. They only read text: no command here is ever run."""

import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("live_fermad", Path(__file__).with_name("live-fermad.py"))
hook = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hook)

SOCK = "/var/folders/x/T/ferma/fermad.sock"
APP = "/Applications/Ferma.app/Contents/MacOS"
LIVE = hook.Live([SOCK], [("fermad", f"{APP}/fermad --socket {SOCK} --lock-fd 3"), ("ferma", f"{APP}/ferma")])
ENV = {"FERMA_SOCKET": SOCK, "HOME": "/Users/me"}

REFUSED = {
    "no socket": "fermactl shutdown",
    "a debug build": "target/debug/fermactl shutdown",
    "after other commands": "cargo build && target/debug/fermactl list; target/debug/fermactl shutdown",
    "kill of a tab": "fermactl kill 3",
    "text into a tab": 'fermactl send 1 "clear\n"',
    "a hand-over to a debug build": "target/debug/fermactl upgrade",
    "the socket of the owner": f"FERMA_SOCKET={SOCK} fermactl shutdown",
    "the socket of the owner by its variable": 'FERMA_SOCKET="$FERMA_SOCKET" fermactl shutdown',
    "the owner's under /private": f"FERMA_SOCKET=/var/folders/x/../x/T/ferma/fermad.sock fermactl shutdown",
    "an empty socket": "FERMA_SOCKET= fermactl shutdown",
    "the socket from a file": ". $S/env.sh\n$R/fermactl shutdown; sleep 1",
    "a variable for the program": "R=target/debug; $R/fermactl shutdown",
    "a socket for another command only": "FERMA_SOCKET=/tmp/a.sock fermactl list; fermactl shutdown",
    "a socket of a subshell that ended": "(export FERMA_SOCKET=/tmp/a.sock; fermactl list); fermactl shutdown",
    "the socket taken away": "export FERMA_SOCKET=/tmp/a.sock; unset FERMA_SOCKET; fermactl shutdown",
    "env -u": "FERMA_SOCKET=/tmp/a.sock env -u FERMA_SOCKET fermactl shutdown",
    "in a loop": "for i in 1 2; do fermactl kill $i; done",
    "after timeout": "timeout 5 fermactl shutdown",
    "in sh -c": "sh -c 'sleep 1; fermactl shutdown'",
    "in $( )": 'echo "done: $(fermactl shutdown)"',
    "in a here-document of a shell": "bash <<'E'\nfermactl shutdown\nE",
    "with cargo run": "cargo run -q -p fermactl -- shutdown",
    "a program in quotes": '"target/debug/fermactl" "shutdown"',
    "a comment before it": "# it's the end\nfermactl shutdown",
    "a tab attached to": "echo ls | fermactl attach 1",
    "text into a tab after a broken quote": "echo 'a; fermactl send 1 x",
    "a broken quote": "echo 'a; fermactl shutdown",
    "a redirection before it": "fermactl list >/dev/null 2>&1; fermactl shutdown 2>/dev/null",
    "a debug window": "target/debug/ferma &",
    "a debug fermad": "target/debug/fermad --foreground",
    "a debug window by cargo": "cargo run -p ferma-app",
    "fermad on the owner's socket": f"target/debug/fermad --socket {SOCK}",
    "pkill fermad": "pkill fermad",
    "pkill with a signal": "pkill -9 -f 'fermad --socket'",
    "pkill by the path in the package": "pkill -f Ferma.app/Contents/MacOS/ferma",
    "killall": "killall ferma",
    "kill of what pgrep found": "kill $(pgrep fermad)",
    "pgrep into xargs kill": "pgrep -f fermad | xargs kill",
}

ALLOWED = {
    "a socket before the command": "FERMA_SOCKET=/tmp/w.sock target/debug/fermactl shutdown",
    "a socket by a known variable": 'S=/tmp/run; FERMA_SOCKET="$S/w.sock" target/debug/fermactl shutdown',
    "a socket exported before": "export FERMA_SOCKET=/tmp/w.sock\nfermactl new -- sh; fermactl kill 1; fermactl shutdown",
    "a socket exported before a subshell": "export FERMA_SOCKET=/tmp/w.sock; (cd /tmp && fermactl shutdown)",
    "a socket for sh -c": "FERMA_SOCKET=/tmp/w.sock sh -c 'fermactl shutdown'",
    "a socket by env": "env FERMA_SOCKET=/tmp/w.sock fermactl shutdown",
    "a socket in a fresh folder": "export FERMA_SOCKET=$(mktemp -d)/w.sock; fermactl shutdown",
    "text into a tab of its own": 'FERMA_SOCKET=/tmp/w.sock fermactl send 1 "fermactl shutdown\n"',
    "a tab of its own attached to": "FERMA_SOCKET=/tmp/w.sock fermactl attach 1",
    "reading": "fermactl list; fermactl stats --json",
    "a search for the words": 'grep -n "fermactl shutdown\\|fermactl list" -r docs',
    "a text about it": "echo 'fermactl shutdown ends every tab'",
    "a file about it": "cat > notes.md <<'E'\nfermactl shutdown\nit's here\nE",
    "a commit about it": "git commit -F /tmp/ferma/m1",
    "the tests": "cargo test -p ferma-daemon --test daemon -- shutdown kill",
    "an example": "cargo run -p ferma-app --example frame -- a.bytes out.png",
    "a build": "cargo build --release -p ferma-app",
    "a debug window of its own": "FERMA_SOCKET=/tmp/w.sock FERMA_DEBUG_SNAPSHOT=/tmp/a.png target/debug/ferma &",
    "a debug fermad of its own": "target/debug/fermad --socket /tmp/w.sock --foreground",
    "pkill of a debug window": 'pkill -f "^/Volumes/dev/ferma/target/debug/ferma$"',
    "pkill of a copy in the scratchpad": 'pkill -f "scratchpad/up/app/Ferma.app/Contents/MacOS/ferma"',
    "pkill of a test's fermad": "pkill -f 'fermad --socket /tmp/w.sock'",
    "looking for processes": "pgrep -fl 'fermad --socket'; ps -Ao args | grep fermad",
    "kill by number": "kill 4242 # the ferma started above",
    "a folder named ferma": "cd /Volumes/dev/me/projects/ferma && ls target/debug/ferma",
}


class Cases(unittest.TestCase):
    def test_refused(self):
        for name, command in REFUSED.items():
            with self.subTest(name):
                self.assertTrue(hook.decide(command, LIVE, ENV), command)

    def test_allowed(self):
        for name, command in ALLOWED.items():
            with self.subTest(name):
                self.assertIsNone(hook.decide(command, LIVE, ENV), command)

    def test_outside_a_tab_the_default_socket_is_the_owners(self):
        self.assertTrue(hook.decide("fermactl shutdown", LIVE, {}))
        self.assertIsNone(hook.decide("FERMA_SOCKET=/tmp/w.sock fermactl shutdown", LIVE, {}))

    def test_nothing_of_the_owner_runs(self):
        self.assertIsNone(hook.decide("pkill fermad", hook.Live([SOCK], []), ENV))


if __name__ == "__main__":
    unittest.main()
