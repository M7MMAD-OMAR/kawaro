#!/usr/bin/env bash
# S-161 start latency measurement (backlog/S-161-daemon-answers-before-probes.md).
# Usage, from the repository root on a machine with a debug build:
#   dbus-run-session -- xvfb-run -a bash tests/perf/s161_start_latency.sh target/debug
# Prints the milliseconds from the daemon process start to the first answered
# `kawaro ping`. The daemon is stopped with `kawaro quit` once the ping
# answered. Run it a few times and keep the slowest and the fastest value.
set -u
BIN_DIR="${1:?usage: s161_start_latency.sh <dir with kawarod and kawaro>}"
mkdir -p "${TMPDIR:-/tmp}"
RT=$(mktemp -d)
export XDG_RUNTIME_DIR="$RT"
KAWAROD="$BIN_DIR/kawarod"
KAWARO="$BIN_DIR/kawaro"

"$KAWAROD" 2>&1 &
DAEMON=$!
START=$(date +%s%3N)
PING=""
for _ in $(seq 1 600); do
  if "$KAWARO" ping >/dev/null 2>&1; then
    PING=$(( $(date +%s%3N) - START ))
    break
  fi
  sleep 0.01
done
echo "first_ping_ms: ${PING:-timeout}"
"$KAWARO" quit >/dev/null 2>&1
for _ in $(seq 1 100); do
  kill -0 "$DAEMON" 2>/dev/null || break
  sleep 0.05
done
kill -9 "$DAEMON" 2>/dev/null
wait "$DAEMON" 2>/dev/null
rm -rf "$RT"
