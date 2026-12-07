#!/usr/bin/env python3
"""Runs vtebench (https://github.com/alacritty/vtebench) in each terminal the way bench.py
measures them: one window of 960x652 pt at the same place, the terminal started afresh.
vtebench writes each benchmark's payload to the terminal and times how fast the terminal
reads it from the PTY; results go to target/bench/vtebench/<terminal>.dat and a table is
printed (docs/baseline.md).

    scripts/bench-terminals/vtebench.py --vtebench DIR ferma ghostty iterm warp terminal

DIR is a clone of vtebench, built with cargo build --release. Needs what bench.py needs:
Accessibility for the terminal running this, and the measured terminals not running.
"""

import argparse
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402

HERE = Path(__file__).resolve().parent


def read_dat(path):
    """vtebench's DAT file: a header line of benchmark names, then one row of sample
    times (ms) per sample. Returns {name: [ms, ...]}."""
    lines = [line.split() for line in path.read_text().splitlines() if line.strip()]
    names, rows = lines[0], lines[1:]
    out = {n: [] for n in names}
    for row in rows:
        for n, v in zip(names, row):
            if v not in ("_", "-", "NaN"):
                out[n].append(float(v))
    return out


def benchmarks_copy(vte):
    """vtebench's benchmarks with the macOS fix: `ps -o tty=` pads the name with spaces there,
    so "/dev/ttys017 " does not exist, the size reads empty and cursor_motion and light_cells
    print nothing (vtebench drops them), dense_cells a few bytes. The copy trims the name."""
    dst = bench.ROOT / "target/bench/vtebench/benchmarks"
    bench.shutil.rmtree(dst, ignore_errors=True)
    bench.shutil.copytree(vte / "benchmarks", dst, symlinks=True)
    for script in dst.glob("*/*"):
        if script.is_file() and not script.is_symlink():
            text = script.read_text(errors="surrogateescape")
            fixed = text.replace("$(ps -o tty= -p $$)", "$(ps -o tty= -p $$ | tr -d ' ')")
            if fixed != text:
                script.write_text(fixed, errors="surrogateescape")
    return dst


def run_one(name, a, vte, benches):
    work = bench.ROOT / "target/bench/vtebench" / name
    bench.shutil.rmtree(work, ignore_errors=True)
    marks = work / "marks"
    marks.mkdir(parents=True)
    dat = work.parent / f"{name}.dat"
    dat.unlink(missing_ok=True)
    cmd = ["/bin/sh", str(HERE / "in-window-vtebench.sh"), str(marks), str(vte / "target/release/vtebench"),
           str(benches), str(dat)]
    t = bench.TERMINALS[name](a, work, cmd)
    try:
        t.launch()
        bench.wait_for("the script in the window", 60, lambda: bench.mtime(marks / "idle-start"))
        time.sleep(1.5)
        size = bench.place(t.pid)
        print(f"{t.title}: window {size} pt; vtebench runs…", flush=True)
        bench.wait_for("vtebench to finish", 1200, lambda: bench.mtime(marks / "done"))
    finally:
        pid = (marks / "pid").read_text().strip() if (marks / "pid").exists() else None
        if pid:
            bench.run("kill", pid)
        t.stop()
    return read_dat(dat)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("terminals", nargs="+", choices=bench.TERMINALS)
    ap.add_argument("--vtebench", type=Path, required=True, help="a built clone of vtebench")
    ap.add_argument("--ferma-app", default=bench.ROOT / "target/Ferma.app")
    ap.add_argument("--alacritty-app", default="/Applications/Alacritty.app")
    ap.add_argument("--ghostty-app", default="/Applications/Ghostty.app")
    ap.add_argument("--iterm-running", action="store_true",
                    help="measure in the iTerm2 that runs: a window of its own, iTerm2 is not quit")
    a = ap.parse_args()
    vte = a.vtebench.resolve()
    if not (vte / "target/release/vtebench").exists():
        sys.exit(f"no vtebench at {vte}: cargo build --release there")
    benches = benchmarks_copy(vte)
    results = {}
    for name in a.terminals:
        results[name] = run_one(name, a, vte, benches)
        time.sleep(3)
    benches = sorted({b for r in results.values() for b in r})
    med = lambda xs: sorted(xs)[len(xs) // 2] if xs else float("nan")
    print("\nmedian ms per sample (lower is better)")
    print("| Benchmark | " + " | ".join(a.terminals) + " |")
    print("|---|" + "---|" * len(a.terminals))
    for b in benches:
        print(f"| {b} | " + " | ".join(f"{med(results[t].get(b, [])):.2f}" for t in a.terminals) + " |")


if __name__ == "__main__":
    main()
