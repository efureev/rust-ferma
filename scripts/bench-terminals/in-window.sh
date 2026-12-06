#!/bin/sh
# Runs inside the measured terminal's window (docs/testing.md, 2.2): marks the phases
# with files the measuring script watches, then waits so the window stays open.
#
#   in-window.sh MARKS FILE COUNT IDLE_SECS
marks="$1" file="$2" count="$3" idle="$4"
echo $$ > "$marks/pid"
touch "$marks/idle-start"
sleep "$idle"
touch "$marks/flood-start"
i=0
while [ "$i" -lt "$count" ]; do
  cat "$file"
  i=$((i + 1))
done
touch "$marks/flood-end"
exec sleep 100000
