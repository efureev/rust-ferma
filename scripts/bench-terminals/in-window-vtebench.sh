#!/bin/sh
# Runs vtebench inside the measured terminal's window (docs/baseline.md): marks the start for
# the measuring script, waits for the window to be placed, runs every benchmark with the
# terminal as its output, marks the end and keeps the window open.
#
#   in-window-vtebench.sh MARKS VTEBENCH BENCHMARKS DAT
marks="$1" bin="$2" benches="$3" dat="$4"
echo $$ > "$marks/pid"
touch "$marks/idle-start"
sleep 6
"$bin" --silent --benchmarks "$benches" --dat "$dat"
touch "$marks/done"
exec sleep 100000
