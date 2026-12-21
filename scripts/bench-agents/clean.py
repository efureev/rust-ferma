#!/usr/bin/env python3
"""Takes out of a recording of record.py what tells about the one who made it, and writes it to
scripts/bench-agents/turn/: the home folder, the folder of the recording, the temporary folders of
macOS and the plan of the account under Claude Code's banner ("Haiku 5.5 · Claude Max"). In the
output a text is replaced by one of the same length, so that the boxes of the screen keep their
edge. The output is replayed by Ferma's core, and the screen it ends on is looked through too;
a path the screen draws in pieces (the cursor moved between them) is only found by its parts.

    scripts/bench-agents/clean.py <folder of record.py>
"""
import json
import os
import re
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main():
    src = Path(sys.argv[1]).resolve()
    home = os.environ["HOME"]
    work = str(src / "work")
    # Longest first: a path inside another is replaced whole.
    pairs = sorted(
        [(work, "/tmp/agent/work"), (str(src), "/tmp/agent"), (home, "/Users/me")],
        key=lambda p: -len(p[0]),
    )
    # macOS writes /private/tmp/claude-<uid>/… and /var/folders/…; Claude Code names the folder
    # of the project in its own way (each / as -).
    patterns = [
        (re.compile(r"/private/tmp/claude-\d+/s/\d+/scratchpad"), "/tmp/claude/pad"),
        (re.compile(r"/private/tmp/claude-\d+"), "/tmp/claude"),
        (re.compile(r"/var/folders/[^\s\"]+"), "/tmp/folder"),
        (re.compile(re.escape(work.replace("/", "-"))), "-tmp-agent-work"),
    ]
    # The screen draws a long path in pieces, the cursor moved between them: the number of the
    # folder of the recording, wherever it stands, by zeros.
    numbers = re.findall(r"/(\d{6,})/", str(src))
    patterns += [(re.compile(re.escape(n)), "0" * len(n)) for n in numbers]
    plan = re.compile(r"Claude (Pro|Max|Ultra|Team|Enterprise)\b")

    def clean(text: str, same_length: bool) -> str:
        for a, b in pairs:
            text = text.replace(a, b.ljust(len(a)) if same_length else b)
        for rx, b in patterns:
            text = rx.sub(lambda m: b.ljust(len(m.group(0))) if same_length else b, text)
        return plan.sub(lambda m: "Subscription".ljust(len(m.group(0))), text)

    data = (src / "out.bin").read_bytes()
    # A path may be cut between two reads: the whole output is cleaned at once, every text by one
    # of its length (all of them ASCII), and cut again where the reads were.
    chunks, i = [], 0
    while i < len(data):
        t, n = struct.unpack_from("<dI", data, i)
        chunks.append((t, data[i + 12:i + 12 + n]))
        i += 12 + n
    whole = b"".join(b for _, b in chunks)
    cleaned = clean(whole.decode("utf-8", "surrogateescape"), True).encode("utf-8", "surrogateescape")
    assert len(cleaned) == len(whole), "a text was replaced by one of another length"
    out, at = bytearray(), 0
    for t, b in chunks:
        out += struct.pack("<dI", t, len(b)) + cleaned[at:at + len(b)]
        at += len(b)
    dst = HERE / "turn"
    dst.mkdir(exist_ok=True)
    (dst / "out.bin").write_bytes(bytes(out))
    with open(dst / "hooks.jsonl", "w") as f:
        for line in open(src / "hooks.jsonl"):
            line = clean(line, False)
            json.loads(line)
            f.write(line)
    user = Path(home).name
    hooks_text = (dst / "hooks.jsonl").read_text()
    left = [w for w in (home, str(src), user, "/private/tmp", "/var/folders", *numbers) if w in hooks_text]
    left += [w for w in (home, str(src), user, *numbers) if w.encode() in bytes(out)]
    # What the screen shows at the end: the output replayed by Ferma's core.
    raw = HERE / "turn" / ".screen"
    raw.write_bytes(cleaned)
    shown = subprocess.run(
        ["cargo", "run", "-q", "-p", "ferma-core", "--example", "replay", "--", str(raw), "199x56"],
        cwd=HERE.parent.parent, capture_output=True, text=True,
    ).stdout
    raw.unlink()
    left += [w for w in (home, user, *numbers) if w in shown]
    if plan.search(shown) or plan.search(bytes(out).decode("utf-8", "replace")) or left:
        sys.exit(f"still there: {left or 'the plan'}")
    print(f"written to {dst}; the screen has nothing of you")


if __name__ == "__main__":
    main()
