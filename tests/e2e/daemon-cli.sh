#!/usr/bin/env bash
# S-171: black box end to end test of the real kawarod and kawaro binaries:
# start and first ping latency, adversarial file names, the never-overwrite
# collision rule, batch results, cancel, the single instance lock, a rogue
# 2 MiB request line, and a broken user action file next to a valid one, all
# through the socket protocol with the real image engine and the real ffmpeg.
#
# Isolation: a temporary HOME, config, cache, data, state and runtime
# directory, a private X server (xvfb-run) and a private session bus
# (dbus-run-session, both started by the CI step or the caller). No test path
# touches the live session or the real profile; tests/no_portal.sh keeps the
# real portal off the bus and notifications off.
#
# Scenarios 7 and 8 depend on fixes of this hardening wave (S-152 caps the
# request line, S-157 loads user actions file by file). They honour
# KAWARO_E2E_STRICT: with it set to 1 their failure fails the script, without
# it they only report.
#
# Usage: dbus-run-session -- xvfb-run -a tests/e2e/daemon-cli.sh target/debug
# Needs bash 5 or newer, ffmpeg, ffprobe, python3, pgrep and timeout.
# The PASS and FAIL conditions are evaluated with eval in check and soft, so
# their variable references are quoted for the evaluator, not the reader.
# shellcheck disable=SC2016
# shellcheck source-path=SCRIPTDIR
set -u

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN_DIR="${1:-$ROOT/target/debug}"
BIN="$(cd "$BIN_DIR" 2>/dev/null && pwd)" \
  || { echo "usage: tests/e2e/daemon-cli.sh <dir with kawaro and kawarod>"; exit 2; }
[ -x "$BIN/kawaro" ] && [ -x "$BIN/kawarod" ] \
  || { echo "no kawaro and kawarod in $BIN: build first"; exit 2; }

# Private world: one sandbox, exported before any kawaro process starts.
SANDBOX="$(mktemp -d "${TMPDIR:-/tmp}/kawaro-e2e-cli.XXXXXX")"
RUN_DIR="$SANDBOX/run"
SB_HOME="$SANDBOX/home"
mkdir -p "$RUN_DIR" "$SB_HOME/.config" "$SB_HOME/.cache" \
  "$SB_HOME/.local/share" "$SB_HOME/.local/state"
export HOME="$SB_HOME" XDG_CONFIG_HOME="$SB_HOME/.config" \
  XDG_DATA_HOME="$SB_HOME/.local/share" XDG_CACHE_HOME="$SB_HOME/.cache" \
  XDG_STATE_HOME="$SB_HOME/.local/state" XDG_RUNTIME_DIR="$RUN_DIR"
unset WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP \
  XDG_SESSION_DESKTOP DESKTOP_SESSION XDG_ACTIVATION_TOKEN DESKTOP_STARTUP_ID
# shellcheck source=../no_portal.sh
source "$ROOT/tests/no_portal.sh"
no_real_portal "$SB_HOME"
# The daemon stays offline for the whole run: no update poll, no portal call.
printf 'portal_shortcut = false\nupdate_check = false\n' \
  >"$XDG_CONFIG_HOME/kawaro/config.toml"

PASS=0; FAIL=0; SOFT=0
STRICT="${KAWARO_E2E_STRICT:-0}"
DAEMON_PID=""
CANCEL_MARKER=""
DAEMON_LOG="$SANDBOX/kawarod.log"
WORK="$SANDBOX/work"
BASE_PNG="$WORK/base.png"
mkdir -p "$WORK"

echo "INFO: binaries: $BIN"
echo "INFO: sandbox: $SANDBOX"
echo "INFO: KAWARO_E2E_STRICT=$STRICT"

now_us() { printf '%s\n' "${EPOCHREALTIME/./}"; }

ping_ok() {
  local p
  p="$("$BIN/kawaro" ping 2>/dev/null)" || return 1
  [ "$p" = pong ]
}

wait_ping() {
  # wait_ping POLLS: poll every 100 ms up to POLLS times.
  local n="$1" i
  for ((i = 0; i < n; i++)); do
    if ping_ok; then return 0; fi
    sleep 0.1
  done
  return 1
}

stop_daemon() {
  # stop_daemon PID: SIGTERM, wait up to 5 s, then SIGKILL.
  local pid="$1"
  if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then return 0; fi
  kill "$pid" 2>/dev/null || true
  timeout 5 tail --pid="$pid" -f /dev/null 2>/dev/null || true
  if kill -0 "$pid" 2>/dev/null; then kill -9 "$pid" 2>/dev/null || true; fi
  wait "$pid" 2>/dev/null || true
}

cleanup() {
  # Runs on EXIT: stops the daemon, kills leftover encode children, keeps the
  # sandbox when something failed, and prints the summary line last.
  local rc=$? sb="${SANDBOX:-}" pass="${PASS:-0}" fail="${FAIL:-0}"
  if [ -n "$CANCEL_MARKER" ]; then
    pkill -f "$CANCEL_MARKER" 2>/dev/null || true
  fi
  if [ -n "$DAEMON_PID" ] && [ -n "${BIN:-}" ]; then
    "$BIN/kawaro" quit >/dev/null 2>&1 || true
    stop_daemon "$DAEMON_PID"
  fi
  if [ "$rc" -ne 0 ] || [ "$fail" -gt 0 ]; then
    echo "E2E: failures, logs kept in $sb"
    tail -n 20 "${DAEMON_LOG:-/dev/null}" 2>/dev/null || true
  elif [ -n "$sb" ]; then
    rm -rf "$sb"
  fi
  echo "E2E: $pass passed, $fail failed"
  if [ "$rc" -eq 0 ] && [ "$fail" -gt 0 ]; then
    exit 1
  fi
}
trap cleanup EXIT

check() {
  # check DESCRIPTION CONDITION: eval CONDITION, print PASS or FAIL with it.
  local desc="$1" cond="$2"
  if eval "$cond"; then
    echo "PASS: $desc"
    PASS=$((PASS + 1))
  else
    echo "FAIL: $desc"
    FAIL=$((FAIL + 1))
  fi
}

soft() {
  # soft DESCRIPTION CONDITION STORY: like check, but a failure only reports
  # unless KAWARO_E2E_STRICT=1 (scenarios 7 and 8).
  local desc="$1" cond="$2" story="$3"
  if [ "$STRICT" = "1" ]; then
    check "$desc" "$cond"
    return
  fi
  if eval "$cond"; then
    echo "PASS: $desc"
    PASS=$((PASS + 1))
  else
    echo "FAIL (report only until $story merges; fails with KAWARO_E2E_STRICT=1): $desc"
    SOFT=$((SOFT + 1))
  fi
}

snapshot_pairs() {
  # snapshot_pairs DIR: sorted "path<TAB>sha256" lines of every file under
  # DIR, relative to it.
  (cd "$1" && find . -type f -print0 | sort -z | xargs -0 sha256sum \
    | awk '{ print substr($0, 67) "\t" substr($0, 1, 64) }' | sort)
}

dir_intact() {
  # dir_intact DIR BEFORE_PAIRS EXPECTED_ADDED: compares DIR with BEFORE_PAIRS
  # and sets INTACT_CHANGED, INTACT_ADDED and INTACT_EXPECTED.
  local dir="$1" before="$2" expected="$3"
  local after before_paths after_paths added changed
  after="$(snapshot_pairs "$dir")"
  before_paths="$(printf '%s\n' "$before" | cut -f1)"
  after_paths="$(printf '%s\n' "$after" | cut -f1)"
  added="$(comm -13 <(printf '%s\n' "$before_paths") <(printf '%s\n' "$after_paths"))"
  changed="$(comm -23 <(printf '%s\n' "$before") <(printf '%s\n' "$after"))"
  INTACT_CHANGED="$changed"
  # The sed drops the phantom empty entry a trailing newline would add.
  INTACT_ADDED="$(printf '%s\n' "$added" | sed '/^$/d' | sort)"
  INTACT_EXPECTED="$(printf '%s\n' "$expected" | sed '/^$/d' | sort)"
}

check_intact() {
  # check_intact SCENARIO DIR BEFORE EXPECTED_ADDED: one integrity check:
  # every file that existed kept its bytes, and the only new files are the
  # expected outputs (no temp files, no numbered surprises).
  local scenario="$1" dir="$2" before="$3" expected="$4" shown
  dir_intact "$dir" "$before" "$expected"
  shown="$(printf '%s' "$INTACT_ADDED" | tr '\n' ' ')"
  check "$scenario: nothing else in the directory changed (changed: ${INTACT_CHANGED:-none}, added: ${shown:-none}, expected: $(printf '%s' "$INTACT_EXPECTED" | tr '\n' ' '))" \
    '[ -z "$INTACT_CHANGED" ] && [ "$INTACT_ADDED" = "$INTACT_EXPECTED" ]'
}

conv_ok() {
  # conv_ok ACTION INPUT OUTPUT MAGIC_HEX: runs ACTION on INPUT through the
  # daemon and sets CONV_RC (0 on success) and CONV_INFO. Success means the
  # output exists with that magic and the input bytes are unchanged.
  local action="$1" input="$2" out="$3" magic="$4"
  local h0 h1 m rc
  h0="$(sha256sum "$input" | awk '{print $1}')"
  "$BIN/kawaro" run "$action" --wait "$input" >/dev/null 2>&1
  rc=$?
  if [ -f "$out" ]; then
    m="$(head -c 4 "$out" | od -An -tx1 | tr -d ' \n')"
  else
    m=missing
  fi
  h1="$(sha256sum "$input" | awk '{print $1}')"
  CONV_INFO="rc=$rc, magic=${m:-none}, input sha ${h0:0:12}... -> ${h1:0:12}..."
  # CONV_RC is read by the eval conditions of check, invisible to shellcheck.
  # shellcheck disable=SC2034
  if [ "$rc" -eq 0 ] && [ -f "$out" ] && [ "$m" = "$magic" ] && [ "$h0" = "$h1" ]; then
    CONV_RC=0
  else
    CONV_RC=1
  fi
}

s1_start() {
  echo "== scenario 1: isolation, start and first ping"
  local t0 t1 ms up=0
  t0="$(now_us)"
  "$BIN/kawarod" >"$DAEMON_LOG" 2>&1 &
  DAEMON_PID=$!
  if wait_ping 100; then
    up=1
    t1="$(now_us)"
    ms=$(( (t1 - t0) / 1000 ))
    echo "INFO: first successful ping after ${ms} ms"
  else
    ms=none
    # Name the cause at the point of failure: the step log shows why the
    # daemon never answered (a panic at UI init, for one).
    echo "INFO: no first ping within the bound; kawarod log tail:"
    tail -n 15 "$DAEMON_LOG" 2>/dev/null || true
  fi
  check "scenario 1: kawarod answers kawaro ping within 10 s (first ping: ${ms} ms, daemon pid $DAEMON_PID)" \
    '[ "$up" = 1 ]'
}

s2_names() {
  echo "== scenario 2: adversarial file names through the real engines"
  local dir="$WORK/adv" name long_name before expected
  mkdir -p "$dir"
  long_name="$(printf 'n%.0s' {1..200})"
  ADV_NAMES=("a?b.png" "a#b.png" "--dash.png" " leading space.png" \
    "صورة تجريبية.png" "${long_name}.png" "semi;colon.png" '$HOME.png')
  for name in "${ADV_NAMES[@]}"; do cp "$BASE_PNG" "$dir/$name"; done
  ffmpeg -loglevel error -f lavfi -i testsrc=size=96x64:rate=10 -t 1 "$dir/clip?final.mp4"
  [ -f "$dir/clip?final.mp4" ] \
    || { echo "FAIL: cannot generate the video fixture"; FAIL=$((FAIL + 1)); return; }
  before="$(snapshot_pairs "$dir")"
  for name in "${ADV_NAMES[@]}"; do
    conv_ok image.to-webp "$dir/$name" "$dir/${name%.png}.webp" 52494646
    check "scenario 2: \"${name}\" converts to \"${name%.png}.webp\" beside the input, RIFF header, input sha unchanged ($CONV_INFO)" \
      '[ "$CONV_RC" = 0 ]'
  done
  conv_ok video.to-webm "$dir/clip?final.mp4" "$dir/clip?final.webm" 1a45dfa3
  check "scenario 2: \"clip?final.mp4\" converts to \"clip?final.webm\" beside the input, EBML header, input sha unchanged ($CONV_INFO)" \
    '[ "$CONV_RC" = 0 ]'
  expected=""
  for name in "${ADV_NAMES[@]}"; do
    expected+="./${name%.png}.webp"$'\n'
  done
  expected+="./clip?final.webm"$'\n'
  check_intact "scenario 2" "$dir" "$before" "$expected"
}

s3_collision() {
  echo "== scenario 3: never overwrite"
  local dir="$WORK/collide" h0 h1 rc m out1 before
  mkdir -p "$dir"
  cp "$BASE_PNG" "$dir/never.png"
  printf 'kawaro e2e sentinel bytes\n' >"$dir/never.webp"
  h0="$(sha256sum "$dir/never.webp" | awk '{print $1}')"
  before="$(snapshot_pairs "$dir")"
  "$BIN/kawaro" run image.to-webp --wait "$dir/never.png" >/dev/null 2>&1
  rc=$?
  out1="$dir/never (1).webp"
  h1="$(sha256sum "$dir/never.webp" | awk '{print $1}')"
  m="$(head -c 4 "$out1" 2>/dev/null | od -An -tx1 | tr -d ' \n' || true)"
  check "scenario 3: the pre-existing never.webp stays byte identical (sha ${h0:0:12}... -> ${h1:0:12}...)" \
    '[ "$h0" = "$h1" ]'
  check "scenario 3: the output carries the (1) collision suffix and is a WebP (rc=$rc, output: never (1).webp, magic=${m:-none})" \
    '[ -f "$out1" ] && [ "$m" = 52494646 ]'
  check_intact "scenario 3" "$dir" "$before" './never (1).webp'
}

s4_batch() {
  echo "== scenario 4: batch with one broken file, jobs and results"
  local dir="$WORK/batch" before out run_rc job jobs_row res
  mkdir -p "$dir"
  cp "$BASE_PNG" "$dir/good1.png"
  cp "$BASE_PNG" "$dir/good2.png"
  head -c 4096 /dev/urandom >"$dir/broken.png"
  before="$(snapshot_pairs "$dir")"
  out="$("$BIN/kawaro" run image.to-webp --wait \
    "$dir/good1.png" "$dir/good2.png" "$dir/broken.png" 2>&1)"
  run_rc=$?
  check "scenario 4: run --wait exits non-zero and names the failed file (rc=$run_rc, failed line: $(grep "failed: .*broken" <<<"$out" | head -n 1))" \
    '[ "$run_rc" -ne 0 ] && grep -q "failed: .*broken\.png" <<<"$out"'
  job="$("$BIN/kawaro" jobs 2>/dev/null \
    | awk '$1 ~ /^[0-9]+$/ { j = $1 } END { if (j == "") j = 0; print j }')"
  jobs_row="$("$BIN/kawaro" jobs 2>/dev/null \
    | grep -E "^ *${job} +completed +2 +1 +0 +0" || true)"
  check "scenario 4: the job list reports the per file counts (job=$job, row: ${jobs_row:-none})" \
    '[ "$job" -gt 0 ] && [ -n "$jobs_row" ]'
  res="$("$BIN/kawaro" results "$job" 2>&1)"
  check "scenario 4: the results show 2 succeeded, 1 failed and a reason for the broken file (job=$job, counts: $(grep -o "[0-9]* succeeded.*" <<<"$res" | head -n 1))" \
    'grep -q "2 succeeded, 1 failed, 0 skipped, 0 cancelled" <<<"$res" && grep -Eq "^ +[0-9]+ +failed +.*broken\.png" <<<"$res" && grep -q "reason:" <<<"$res"'
  check "scenario 4: the good files of the batch are converted (good1.webp and good2.webp exist)" \
    '[ -f "$dir/good1.webp" ] && [ -f "$dir/good2.webp" ]'
  check_intact "scenario 4" "$dir" "$before" './good1.webp
./good2.webp'
}

s5_cancel() {
  echo "== scenario 5: cancel a long ffmpeg encode"
  local dir="$WORK/cancel" input gen_rc sub_rc i job n_child t0 res ms gone n_left cancel_rc
  mkdir -p "$dir"
  CANCEL_MARKER="e2e-cancel-$RANDOM$RANDOM"
  input="$dir/$CANCEL_MARKER.mp4"
  # The built-in mpeg4 encoder: every ffmpeg has it, the patent encumbered
  # libx264 is absent from Fedora's ffmpeg-free.
  ffmpeg -loglevel error -f lavfi -i testsrc=size=640x360:rate=25 -t 60 \
    -c:v mpeg4 -q:v 28 "$input"
  gen_rc=$?
  check "scenario 5: the 60 s testsrc fixture is generated (rc=$gen_rc, input: $CANCEL_MARKER.mp4)" \
    '[ "$gen_rc" -eq 0 ] && [ -f "$input" ]'
  "$BIN/kawaro" run video.to-webm "$input" >/dev/null 2>&1
  sub_rc=$?
  # Wait for the job to be picked up and for the encode child to appear.
  job=0
  n_child=0
  for ((i = 0; i < 100; i++)); do
    if [ "$job" -eq 0 ]; then
      job="$("$BIN/kawaro" jobs 2>/dev/null \
        | awk '($2 == "active" || $2 == "queued") { j = $1 } END { if (j == "") j = 0; print j }')"
    fi
    if [ "$n_child" -eq 0 ]; then
      n_child="$(pgrep -fc "$CANCEL_MARKER" 2>/dev/null || true)"
      n_child="${n_child:-0}"
    fi
    [ "$job" -gt 0 ] && [ "$n_child" -gt 0 ] && break
    sleep 0.1
  done
  check "scenario 5: the encode runs as a child process before the cancel (job=$job, submit rc=$sub_rc, children: $n_child)" \
    '[ "$job" -gt 0 ] && [ "$sub_rc" -eq 0 ] && [ "$n_child" -gt 0 ]'
  t0="$(now_us)"
  "$BIN/kawaro" cancel "$job" >/dev/null 2>&1
  cancel_rc=$?
  res=""
  for ((i = 0; i < 450; i++)); do
    res="$("$BIN/kawaro" results "$job" 2>/dev/null)"
    grep -q "0 succeeded, 0 failed, 0 skipped, 1 cancelled" <<<"$res" && break
    sleep 0.1
  done
  ms=$(( ($(now_us) - t0) / 1000 ))
  check "scenario 5: kawaro cancel is accepted (rc=$cancel_rc)" '[ "$cancel_rc" -eq 0 ]'
  check "scenario 5: the job ends as cancelled within the 45 s bound (after ${ms} ms, counts: $(grep -o "[0-9]* succeeded.*" <<<"$res" | head -n 1))" \
    'grep -q "0 succeeded, 0 failed, 0 skipped, 1 cancelled" <<<"$res"'
  gone=0
  n_left=""
  for ((i = 0; i < 100; i++)); do
    n_left="$(pgrep -fc "$CANCEL_MARKER" 2>/dev/null || true)"
    n_left="${n_left:-0}"
    [ "$n_left" -eq 0 ] && { gone=1; break; }
    sleep 0.1
  done
  check "scenario 5: no child process carrying the marker survives the cancel (children left: ${n_left:-unknown})" \
    '[ "$gone" = 1 ] && [ "$n_left" -eq 0 ]'
  if [ "$gone" != 1 ]; then
    pkill -f "$CANCEL_MARKER" 2>/dev/null || true
    echo "INFO: leftover encode children were killed before the next scenario"
  fi
}

s6_single_instance() {
  echo "== scenario 6: two daemons"
  "$BIN/kawaro" quit >/dev/null 2>&1 || true
  local i second_pid second_rc second_out n_d up=0
  for ((i = 0; i < 30; i++)); do
    [ -S "$RUN_DIR/kawaro.sock" ] || break
    sleep 0.1
  done
  stop_daemon "$DAEMON_PID"
  DAEMON_PID=""
  "$BIN/kawarod" >"$SANDBOX/kawarod-b.log" 2>&1 &
  DAEMON_PID=$!
  if wait_ping 100; then up=1; fi
  # A second kawarod while one runs: it must leave the socket alone and exit.
  (timeout 15 "$BIN/kawarod" >"$SANDBOX/second.log" 2>&1; echo $? >"$SANDBOX/second.rc") &
  second_pid=$!
  wait "$second_pid" 2>/dev/null || true
  second_rc="$(cat "$SANDBOX/second.rc" 2>/dev/null || echo timeout)"
  second_out="$(cat "$SANDBOX/second.log" 2>/dev/null || true)"
  # The count is machine wide, so it also sees a kawarod of an earlier
  # scenario while that process is still winding down. Give strays up to
  # 3 s to be reaped, then require exactly one; a real leak still fails.
  local settle=0
  while [ "$(pgrep -xc kawarod 2>/dev/null || echo 0)" -gt 1 ] && [ "$settle" -lt 30 ]; do
    sleep 0.1
    settle=$((settle + 1))
  done
  n_d="$(pgrep -xc kawarod 2>/dev/null || true)"
  n_d="${n_d:-0}"
  check "scenario 6: exactly one kawarod keeps running and answers ping (up=$up, kawarod processes: $n_d)" \
    '[ "$up" = 1 ] && [ "$n_d" -eq 1 ]'
  check "scenario 6: the second kawarod exits or reports that a service already runs (rc=$second_rc, output: ${second_out:-none})" \
    'grep -q "already running" <<<"$second_out" || [ "$second_rc" -ne 0 ]'
}

s7_rogue() {
  echo "== scenario 7: rogue 2 MiB request line"
  local py_out py_rc=0 up=0
  py_out="$(KAWARO_E2E_SOCK="$RUN_DIR/kawaro.sock" python3 -I -c '
import os, socket
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(os.environ["KAWARO_E2E_SOCK"])
try:
    s.sendall(b"x" * (2 * 1024 * 1024))
except OSError as e:
    print("send error:", e)
s.close()
print("sent 2 MiB without a newline")
' 2>&1)"
  py_rc=$?
  if wait_ping 100; then up=1; fi
  soft "scenario 7: the daemon still answers ping after a 2 MiB line without a newline (python rc=$py_rc, out: ${py_out:-none}, ping up: $up)" \
    '[ "$py_rc" -eq 0 ] && [ "$up" = 1 ]' "S-152"
}

s8_user_actions() {
  echo "== scenario 8: broken and valid user action files"
  local dir="$XDG_CONFIG_HOME/kawaro/actions" listing
  mkdir -p "$dir"
  printf 'not toml at all [[[\n' >"$dir/broken.toml"
  # One valid custom action beside the broken one (S-157 loads file by file).
  printf '%s\n' \
    '[[action]]' 'id = "e2e.custom"' 'engine = "image"' 'op = "convert"' \
    'ring = 1' 'order = 900' 'accepts = ["image"]' \
    'output = { mode = "per-file", ext = "webp" }' \
    'code = { ar = "تجريبي", en = "E2E" }' \
    'label = { ar = "إجراء التجربة", en = "E2E custom action" }' \
    'icon = "image"' >"$dir/e2e-custom.toml"
  listing="$("$BIN/kawaro" actions "$BASE_PNG" 2>&1)"
  soft "scenario 8: the valid user action is listed beside the built-ins despite the broken file (e2e.custom rows: $(grep -c "^e2e\.custom" <<<"$listing" || true), image.to-webp rows: $(grep -c "^image\.to-webp" <<<"$listing" || true), load warnings: $(grep -c "ignoring user actions" <<<"$listing" || true))" \
    'grep -q "^e2e\.custom" <<<"$listing" && grep -q "^image\.to-webp" <<<"$listing"' "S-157"
}

# The base fixture for every image scenario, made with ffmpeg so nothing is
# committed for it.
ffmpeg -loglevel error -f lavfi -i testsrc=size=64x48:rate=1 -frames:v 1 "$BASE_PNG"
[ -f "$BASE_PNG" ] || { echo "FAIL: cannot generate the base PNG fixture"; exit 1; }

s1_start
s2_names
s3_collision
s4_batch
s5_cancel
s6_single_instance
s7_rogue
s8_user_actions

if [ "$SOFT" -gt 0 ]; then
  echo "INFO: $SOFT report-only failure(s): scenarios 7 and 8 stay non-failing until S-152 and S-157 merge"
fi
