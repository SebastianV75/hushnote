#!/usr/bin/env bash
# Checks a change to Hushnote the way a person would use it, without touching their notes.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCRATCH_ROOT="${HOME:?}/.cache/agent-scratch"
# One evidence folder per task, so parallel checkouts don't overwrite or delete each other's.
TASK="${VERIFY_TASK:-$(basename "$ROOT")}"
EVIDENCE="${SCRATCH_ROOT}/hushnote-verify-${TASK}"
PERSON="$EVIDENCE/home"
SESSION="$PERSON/notes/2026-01-15 0900 Budget call.md"

usage() {
  cat <<'EOF'
verify.sh - Verification helper for Hushnote

Usage:
  scripts/verify.sh <command> [options]

Commands:
  doctor                Check required tools and repo files
  app                   Build, then search, edit and save a session in a throwaway home
  scenes [NAME...]      Build, then take a picture of each scene (all of them by default)
  focus SCENE...        Build, then press Tab through each scene and print what has the focus
  run ARGS...           Run the binary that "app" or "scenes" built, in the throwaway home
  clean [--dry-run]     Remove this task's evidence folder; --dry-run lists all of them

The evidence goes to ~/.cache/agent-scratch/hushnote-verify-<task>/. <task> is VERIFY_TASK,
or the name of this checkout's folder. Each command has its own --help, with examples.
EOF
}

# help_for COMMAND : what it does, with calls that can be copied.
help_for() {
  case "$1" in
    doctor)
      cat <<'EOF'
Usage: scripts/verify.sh doctor
Checks the required tools and repo files. Changes nothing.

Examples:
  scripts/verify.sh doctor
EOF
      ;;
    app)
      cat <<'EOF'
Usage: scripts/verify.sh app
Builds, then searches, edits and saves a session in a throwaway home. Never opens your notes.
Between two edits it also renames the notes folder, once the first edit is on disk.

Examples:
  scripts/verify.sh app
  VERIFY_TASK=search-fix scripts/verify.sh app
EOF
      ;;
    scenes)
      cat <<'EOF'
Usage: scripts/verify.sh scenes [NAME...]
Builds, then takes a picture of each scene in two window sizes. Without names, all of them.
Once "app" or "scenes" has built, list the names with: scripts/verify.sh run --list-scenes

Examples:
  scripts/verify.sh scenes
  scripts/verify.sh scenes demo
EOF
      ;;
    focus)
      cat <<'EOF'
Usage: scripts/verify.sh focus SCENE...
Builds, then presses Tab in each scene and prints the key of the control that has the focus at each
stop, until it comes back to one it already printed (or after 40). Stop 0 is before the first Tab.
"no ring" means that no ring is drawn around it; a text field can still show its cursor.

Examples:
  scripts/verify.sh focus home
  scripts/verify.sh focus home recording
EOF
      ;;
    run)
      cat <<'EOF'
Usage: scripts/verify.sh run ARGS...
Runs the binary that "app" or "scenes" built, in the throwaway home. ARGS go to Hushnote as they are.
Put -- first to pass --help on to Hushnote.

Examples:
  scripts/verify.sh run --list-scenes
  scripts/verify.sh run -- --help
EOF
      ;;
    clean)
      cat <<'EOF'
Usage: scripts/verify.sh clean [--dry-run]
Removes this task's evidence folder, with its build. --dry-run only lists what it would remove and keep.

Examples:
  scripts/verify.sh clean --dry-run
  scripts/verify.sh clean
EOF
      ;;
  esac
}

die() {
  printf 'status: failed: %s\n' "$1" >&2
  exit 1
}

cmd_doctor() {
  local ok=1 bin path
  cd "$ROOT"
  for bin in rustc cargo cmake python3; do
    if command -v "$bin" >/dev/null 2>&1; then
      printf 'ok: %s (%s)\n' "$bin" "$("$bin" --version 2>&1 | head -n1)"
    else
      printf 'missing: %s\n' "$bin" >&2
      ok=0
    fi
  done
  for path in Cargo.toml src/ui.rs scripts/ci.sh; do
    if [[ -f "$path" ]]; then
      printf 'ok: %s\n' "$path"
    else
      printf 'missing: %s\n' "$path" >&2
      ok=0
    fi
  done
  # Only needed for real audio and summaries, which no command here checks.
  if compgen -G "${XDG_DATA_HOME:-$HOME/.local/share}/hushnote/models/*.gguf" >/dev/null; then
    printf 'ok: speech model\n'
  else
    printf 'warning: no speech model; real transcription can not be checked here\n'
  fi
  command -v ollama >/dev/null 2>&1 || printf 'warning: no ollama; local summaries can not be checked here\n'
  [[ "$ok" -eq 1 ]] || die "see above"
  printf 'status: ok\n'
}

# Without `heavy`: one Hushnote build at a time, and only with about 3 GB to spare.
wait_for_turn() {
  if command -v flock >/dev/null 2>&1; then
    exec 9>"${SCRATCH_ROOT}/heavy-build-hushnote.lock"
    flock -n 9 || { printf 'waiting for another Hushnote build...\n'; flock 9; }
  fi
  local free_kb told=0
  while free_kb=$(awk '/^MemAvailable:/ {print $2}' "${MEMINFO:-/proc/meminfo}" 2>/dev/null) && [[ -n "$free_kb" && "$free_kb" -lt 3145728 ]]; do
    [[ "$told" -eq 1 ]] || printf 'waiting for 3 GB of free memory...\n'
    told=1
    sleep 5
  done
}

# Builds this checkout and keeps a copy of the binary in the evidence folder. `heavy`, where it is
# installed, starts the build when the machine has room, next to other builds. For that each task
# has its own target folder: in a shared one (build.target-dir) they would overwrite each other's
# binary. Only one build writes to a folder at a time, also if CARGO_TARGET_DIR is shared.
build() {
  mkdir -p "$EVIDENCE/bin"
  local cargo=(cargo build --locked --message-format=json-render-diagnostics)
  if command -v heavy >/dev/null 2>&1; then
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$EVIDENCE/target}"
    mkdir -p "$CARGO_TARGET_DIR"
    exec 9>"$CARGO_TARGET_DIR/verify.lock"
    flock -n 9 || { printf 'waiting for another build in %s...\n' "$CARGO_TARGET_DIR"; flock 9; }
    cargo=(heavy hushnote:build -- "${cargo[@]}")
  else
    wait_for_turn
    cargo+=(-j4)
  fi
  # In a shared target folder, another checkout's newer build would pass for this one's.
  touch "$ROOT/src/main.rs"
  (cd "$ROOT" && "${cargo[@]}") >"$EVIDENCE/build.json" || die "cargo build failed"
  local built
  built=$(python3 - "$EVIDENCE/build.json" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    if line.startswith("{"):
        m = json.loads(line)
        if m["reason"] == "compiler-artifact" and m["target"]["name"] == "hushnote" and m.get("executable"):
            print(m["executable"])
PY
  )
  [[ -x "$built" ]] || die "cargo reported no hushnote binary"
  cp -f "$built" "$EVIDENCE/bin/hushnote"
  exec 9>&-
  printf 'binary: %s (copy of %s)\n' "$EVIDENCE/bin/hushnote" "$built"
}

# A home with one session. No update check, and a summary server that isn't there.
fresh_home() {
  rm -rf -- "${PERSON:?}"
  mkdir -p "$PERSON/notes" "$PERSON/.config/hushnote"
  printf '{"notes_dir":"%s","check_updates":false,"llm_url":"http://127.0.0.1:9/v1"}\n' "$PERSON/notes" \
    >"$PERSON/.config/hushnote/config.json"
  cat >"$SESSION" <<'EOF'
---
title: "Budget call"
date: 2026-01-15 09:00
duration: 05:00
---

# Budget call

<!-- hushnote:notes -->
## My notes

Ask about the invoice

<!-- hushnote:summary -->
## Key points

- The budget is approved

## Action items

- [ ] Ana sends the invoice · Friday

<!-- hushnote:transcript -->
## Transcript

- **[00:05] You:** hello there
- **[01:05] Them:** the zanahoria budget first
EOF
}

# More variables for the next runs of the built binary.
SYSTEM=()

# Runs the built binary as somebody else: none of the person's settings, notes or variables.
hushnote() {
  env -i "${SYSTEM[@]}" PATH=/usr/bin:/bin HOME="$PERSON" XDG_CONFIG_HOME="$PERSON/.config" \
    XDG_DATA_HOME="$PERSON/.local/share" XDG_CACHE_HOME="$PERSON/.cache" "$EVIDENCE/bin/hushnote" "$@"
}

# drive NAME SECONDS [SCRIPT] [--when-saved TEXT --then COMMAND] [ARGS...]
# Plays the script (JSON) and saves NAME.png and NAME.json. ARGS go to Hushnote.
# --when-saved TEXT --then COMMAND holds the run to the wall clock (--realtime). Once TEXT is
# in the session file, COMMAND runs in this shell, while the app is still open, so the disk
# can change between two edits. COMMAND sees PERSON, SESSION and EVIDENCE.
drive() {
  local name=$1 seconds=$2 out="$EVIDENCE/app/$1" script='[]'
  shift 2
  if [[ $# -gt 0 && $1 != --* ]]; then
    script=$1
    shift
  fi
  local when_saved='' then_cmd='' hush_args=()
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --when-saved)
        [[ $# -ge 2 ]] || die "drive --when-saved needs the text to wait for"
        when_saved=$2
        shift 2
        ;;
      --then)
        [[ $# -ge 2 ]] || die "drive --then needs a command"
        then_cmd=$2
        shift 2
        ;;
      *)
        hush_args+=("$1")
        shift
        ;;
    esac
  done
  [[ -z $when_saved && -z $then_cmd ]] ||
    [[ -n $when_saved && -n $then_cmd ]] ||
    die "drive --when-saved and --then go together"
  printf '%s\n' "$script" >"$out.script.json"
  if [[ -z $when_saved ]]; then
    hushnote "${hush_args[@]}" --script "$out.script.json" --at "$seconds" --scale 1 --snap "$out.png" --tree "$out.json" >"$out.log" 2>&1 ||
      die "the app failed, see $out.log"
  else
    drive_when_saved "$name" "$seconds" "$when_saved" "$then_cmd" "${hush_args[@]}"
  fi
  [[ -s "$out.png" && -s "$out.json" ]] || die "no picture of $name, see $out.log"
}

# drive_when_saved NAME SECONDS TEXT COMMAND [ARGS...] : background the app, wait until TEXT is
# saved, run COMMAND, then wait for the app. Fails if TEXT never lands while the app is open.
drive_when_saved() {
  local name=$1 seconds=$2 text=$3 command=$4 out="$EVIDENCE/app/$1"
  shift 4
  local pid ran=0 status=0 deadline=$((SECONDS + ${seconds%%.*} + 20))
  hushnote "$@" --realtime --script "$out.script.json" --at "$seconds" --scale 1 --snap "$out.png" --tree "$out.json" >"$out.log" 2>&1 &
  pid=$!
  while kill -0 "$pid" 2>/dev/null; do
    if [[ $ran -eq 0 && -f $SESSION ]] && grep -qF -- "$text" "$SESSION"; then
      kill -0 "$pid" 2>/dev/null || die "$name: the app ended before \"$text\" could be acted on"
      eval "$command" || die "$name: --then failed"
      ran=1
    fi
    if ((SECONDS >= deadline)); then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      die "$name: timed out waiting for the app"
    fi
    sleep 0.05
  done
  wait "$pid" || status=$?
  [[ $status -eq 0 ]] || die "the app failed, see $out.log"
  [[ $ran -eq 1 ]] || die "$name: \"$text\" was never saved while the app was open"
}

# shows NAME KEY [TEXT] : the window has the element, and its text or label contains TEXT.
shows() {
  python3 - "$EVIDENCE/app/$1.json" "$2" "${3:-}" <<'PY' || die "$1: '$2' is missing or doesn't say '${3:-}'"
import json, sys
path, key, want = sys.argv[1:]
found = [e for e in json.load(open(path))["elements"] if e.get("key") == key]
sys.exit(not any(want in (e.get("label") or "") + (e.get("text") or "") for e in found))
PY
  printf 'ok: %s shows %s %s\n' "$1" "$2" "${3:-}"
}

# focused_in TREE : the key of the control with the keyboard focus, or its path if it has no key.
focused_in() {
  python3 - "$1" <<'PY'
import json, sys
found = [e for e in json.load(open(sys.argv[1]))["elements"] if e.get("focused")]
for e in found:
    # Some keys have a zero byte, which the shell can't hold.
    print((e.get("key") or e.get("path") or "?").replace("\0", "") + ("" if e.get("focusVisible") else " (no ring)"))
if not found:
    print("nothing")
PY
}

# focuses NAME KEY : the control with the keyboard focus is KEY.
focuses() {
  local got
  got=$(focused_in "$EVIDENCE/app/$1.json")
  [[ "${got% (no ring)}" == "$2" ]] || die "$1: the focus is on '$got', expected '$2'"
  printf 'ok: %s has the focus on %s\n' "$1" "$2"
}

saved() {
  grep -qF -- "$1" "$SESSION" || die "the session file doesn't have: $1"
  printf 'ok: saved "%s"\n' "$1"
}

# Called by drive --then while the app is still open: the first edit is on disk, the second is not.
rename_notes_after_first_edit() {
  grep -qF -- "Ask about the invoice today" "$SESSION" || return 1
  grep -qF -- " later" "$SESSION" && return 1
  mv -- "$PERSON/notes" "$EVIDENCE/app/notes-moved"
}

# refuses CODE TEXT ARGS... : checks the exit code and that it says TEXT.
refuses() {
  local code=$1 text=$2 said got=0
  shift 2
  said=$(hushnote "$@" 2>&1) || got=$?
  [[ "$got" -eq "$code" ]] || die "hushnote $* exited $got, expected $code"
  [[ "$said" == *"$text"* ]] || die "hushnote $* did not say: $text"
  printf 'ok: hushnote %s: exit %d, "%s"\n' "$1" "$got" "$text"
}

app_flow() {
  local find='{"t":0.3,"type":"click","key":"nav-search"},{"t":0.6,"type":"type","text":"zanahoria"}'
  rm -rf -- "${EVIDENCE:?}/app"
  mkdir -p "$EVIDENCE/app"
  fresh_home

  drive search 3 "[$find]"
  shows search hit-0 "Budget call"
  focuses search search-input

  # Open the result, add to the notes, and tick the task in the summary.
  drive edit 7 "[$find,
    {\"t\":2,\"type\":\"key\",\"name\":\"Enter\"},
    {\"t\":3,\"type\":\"click\",\"key\":\"notes-input\"},
    {\"t\":3.3,\"type\":\"key\",\"name\":\"End\",\"cmd\":true},
    {\"t\":3.5,\"type\":\"type\",\"text\":\" today\"},
    {\"t\":5,\"type\":\"click\",\"key\":\"view-summary\"},
    {\"t\":5.5,\"type\":\"click\",\"key\":\"task-6\"}]"
  saved "Ask about the invoice today"
  saved "- [x] Ana sends the invoice · Friday"
  saved "the zanahoria budget first"

  # Open it again: what was saved is what comes back.
  drive reopen 3 "[$find,{\"t\":2,\"type\":\"key\",\"name\":\"Enter\"}]"
  shows reopen notes-input "Ask about the invoice today"

  # Clear asks before it deletes the saved questions. Keep and Escape leave them; Delete writes.
  python3 - "$SESSION" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
text = p.read_text()
block = """<!-- hushnote:questions -->
## Questions I asked

### When is the invoice due?

On Friday.

"""
if "hushnote:questions" not in text:
    p.write_text(text.replace("<!-- hushnote:transcript -->", block + "<!-- hushnote:transcript -->"))
PY
  saved "When is the invoice due?"
  drive ask-clear 3 '[{"t":0.4,"type":"click","key":"view-ask"},{"t":0.8,"type":"click","key":"ask-clear"}]'
  shows ask-clear clear-question "Delete the saved questions?"
  shows ask-clear clear-no "Keep"
  saved "When is the invoice due?"
  drive ask-keep 3 '[{"t":0.4,"type":"click","key":"view-ask"},{"t":0.8,"type":"click","key":"ask-clear"},{"t":1.2,"type":"click","key":"clear-no"}]'
  shows ask-keep ask-clear "Clear"
  saved "When is the invoice due?"
  drive ask-escape 3 '[{"t":0.4,"type":"click","key":"view-ask"},{"t":0.8,"type":"click","key":"ask-clear"},{"t":1.2,"type":"key","name":"Escape"}]'
  shows ask-escape ask-clear "Clear"
  saved "When is the invoice due?"
  drive ask-delete 3 '[{"t":0.4,"type":"click","key":"view-ask"},{"t":0.8,"type":"click","key":"ask-clear"},{"t":1.2,"type":"click","key":"clear-yes"}]'
  grep -qF "hushnote:questions" "$SESSION" && die "Delete left the saved questions in the session file"
  grep -qF "When is the invoice due?" "$SESSION" && die "Delete left the question text in the session file"
  printf 'ok: Delete took the saved questions out of the session file\n'

  # Change the disk between two edits: once the first edit is saved, rename the notes folder
  # while the app is still open, then type again. The moved file must keep the first edit and
  # not the second, which is what the hook is for.
  fresh_home
  drive moved 12 "[$find,
    {\"t\":2,\"type\":\"key\",\"name\":\"Enter\"},
    {\"t\":3,\"type\":\"click\",\"key\":\"notes-input\"},
    {\"t\":3.3,\"type\":\"key\",\"name\":\"End\",\"cmd\":true},
    {\"t\":3.5,\"type\":\"type\",\"text\":\" today\"},
    {\"t\":8,\"type\":\"type\",\"text\":\" later\"}]" \
    --when-saved "Ask about the invoice today" --then rename_notes_after_first_edit
  local moved="$EVIDENCE/app/notes-moved/2026-01-15 0900 Budget call.md"
  grep -qF -- "Ask about the invoice today" "$moved" || die "the moved session lost the first edit"
  ! grep -qF -- " later" "$moved" || die "the notes folder was renamed after the second edit"
  printf 'ok: renamed the notes folder between two edits\n'
  fresh_home

  # Answering the question that waits on the Summary view leaves no field focused: what is typed
  # next must not move the session to another notebook.
  drive answered 2 '[{"t":0.5,"type":"click","key":"waiting-no"},{"t":1,"type":"type","text":"xy"},{"t":1.3,"type":"key","name":"Enter"}]' --scene summary-waiting
  shows answered summarize "Write summary"
  ! grep -q '"xy"' "$EVIDENCE/app/answered.json" || die "after the answer, the text went to a field"
  printf 'ok: answered: what is typed next goes nowhere\n'

  printf '{broken\n' >"$PERSON/.config/hushnote/config.json"
  drive damaged-config 1
  shows damaged-config config-notice
  [[ "$(cat "$PERSON/.config/hushnote/config.json")" == "{broken" ]] || die "the damaged settings were replaced"
  printf 'ok: the damaged settings were left alone\n'
  fresh_home

  # Someone new, with the system in English: no settings yet. The proxy that isn't there keeps the
  # update check, on by default, from going online.
  rm -f -- "$PERSON/.config/hushnote/config.json"
  SYSTEM=(LANG=en_US.UTF-8 HTTPS_PROXY=http://127.0.0.1:9)
  drive first-run 1
  shows first-run setup-language "English"
  shows first-run setup-speech "731 MB"
  drive first-run-language 2 '[{"t":0.5,"type":"click","key":"setup-language"}]'
  shows first-run-language setup-language "Spanish"
  shows first-run-language setup-speech "740 MB"
  SYSTEM=()
  fresh_home

  python3 - "$EVIDENCE/app/silence.wav" <<'PY'
import sys, wave
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(b"\0\0" * 16000)
PY
  refuses 2 "Missing the file" transcribe
  refuses 1 "Speech model not found" transcribe "$EVIDENCE/app/silence.wav"
}

cmd_app() {
  local start=$SECONDS
  build
  (app_flow) 2>&1 | tee "$EVIDENCE/app.log" || die "see $EVIDENCE/app.log"
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$EVIDENCE" "$((SECONDS - start))"
}

cmd_scenes() {
  local start=$SECONDS name size known all out="$EVIDENCE/scenes"
  build
  fresh_home
  known=$(hushnote --list-scenes 2>/dev/null)
  if [[ $# -eq 0 ]]; then
    mapfile -t all <<<"$known"
    set -- "${all[@]}"
  fi
  rm -rf -- "${EVIDENCE:?}/scenes"
  mkdir -p "$out"
  for name in "$@"; do
    grep -qxF -- "$name" <<<"$known" || die "unknown scene '$name'; there are: ${known//$'\n'/ }"
    # 860x560 is the smallest window (`min_size` in src/ui.rs).
    for size in 1280x840 860x560; do
      hushnote --scene "$name" --snap "$out/$name-$size.png" --size "$size" --scale 1 >"$out/$name.log" 2>&1 ||
        die "scene $name failed, see $out/$name.log"
      [[ -s "$out/$name-$size.png" ]] || die "no picture of $name, see $out/$name.log"
    done
    printf 'ok: %s\n' "$name"
  done
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$out" "$((SECONDS - start))"
}

# tab_stop SCENE N : presses Tab N times in the scene, in a home of its own, and notes the focus.
tab_stop() {
  local at="$EVIDENCE/focus/$1-$2" steps
  PERSON="$at.home"
  SESSION="$PERSON/notes/2026-01-15 0900 Budget call.md"
  fresh_home
  steps=$(python3 -c 'import json, sys
print(json.dumps([{"t": round(0.3 + i * 0.2, 1), "type": "key", "name": "Tab"} for i in range(int(sys.argv[1]))]))' "$2")
  printf '%s\n' "$steps" >"$at.script.json"
  hushnote --scene "$1" --script "$at.script.json" --at "$((2 + $2 / 5))" --scale 1 --tree "$at.json" >"$at.log" 2>&1 &&
    focused_in "$at.json" >"$at.focus"
}

# One run gives one tree, so each stop is a run of its own, four at a time.
cmd_focus() {
  local start=$SECONDS jobs=4 most=40 out="$EVIDENCE/focus" known name first n got pid pids
  [[ $# -gt 0 ]] || die "'focus' needs a scene; try scripts/verify.sh focus --help"
  build
  fresh_home
  known=$(hushnote --list-scenes 2>/dev/null)
  for name in "$@"; do
    grep -qxF -- "$name" <<<"$known" || die "unknown scene '$name'; there are: ${known//$'\n'/ }"
  done
  rm -rf -- "${EVIDENCE:?}/focus"
  mkdir -p "$out"
  for name in "$@"; do
    printf '%s\n' "$name"
    local -A seen=()
    for ((first = 0; first <= most; first += jobs)); do
      pids=()
      for ((n = first; n < first + jobs; n++)); do
        (tab_stop "$name" "$n") &
        pids+=("$!")
      done
      for pid in "${pids[@]}"; do
        wait "$pid" || die "scene $name failed, see $out/$name-*.log"
      done
      for ((n = first; n < first + jobs; n++)); do
        got=$(<"$out/$name-$n.focus")
        printf '  %2d  %s\n' "$n" "$got"
        # Stop 0 may be nothing, or a control that focuses itself.
        if [[ "$n" -gt 0 && -n "${seen[$got]:-}" ]]; then
          printf '      back at %s\n' "${seen[$got]}"
          break 2
        fi
        seen[$got]=$n
      done
    done
  done
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$out" "$((SECONDS - start))"
}

cmd_run() {
  [[ -x "$EVIDENCE/bin/hushnote" ]] || die 'no binary yet; run "scripts/verify.sh app" first'
  [[ -d "$PERSON" ]] || fresh_home
  [[ "${1:-}" != -- ]] || shift
  hushnote "$@"
}

cmd_clean() {
  local dry_run=0 dir found=0
  case "${1:-}" in
    "") ;;
    --dry-run) dry_run=1 ;;
    *) die "unknown option '$1'; use scripts/verify.sh clean [--dry-run]" ;;
  esac
  if [[ "$dry_run" -eq 1 ]]; then
    for dir in "${SCRATCH_ROOT}"/hushnote-verify-*; do
      [[ -d "$dir" ]] || continue
      found=1
      if [[ "$dir" == "$EVIDENCE" ]]; then
        printf 'would-remove: %s\n' "$dir"
      else
        printf 'kept (another task): %s\n' "$dir"
      fi
    done
  elif [[ -d "$EVIDENCE" ]]; then
    found=1
    rm -rf -- "${SCRATCH_ROOT:?}/hushnote-verify-${TASK:?}"
    printf 'removed: %s\n' "$EVIDENCE"
  fi
  [[ "$found" -eq 1 ]] || printf 'nothing to remove\n'
  printf 'status: ok\ndry_run: %d\n' "$dry_run"
}

cmd="${1:-}"
shift || true

case "$cmd" in
  doctor | app | scenes | focus | run | clean)
    case "${1:-}" in
      -h | --help) help_for "$cmd"; exit 0 ;;
    esac
    ;;
esac
case "$cmd" in
  doctor | app)
    [[ $# -eq 0 ]] || die "'$cmd' takes no arguments, got '$1'; try scripts/verify.sh $cmd --help"
    ;;
esac

case "$cmd" in
  app | scenes | focus | run | clean)
    [[ "$TASK" =~ ^[A-Za-z0-9._-]+$ ]] ||
      die "the task name '$TASK' may only have letters, digits, '.', '_' and '-'; set VERIFY_TASK"
    ;;
esac

case "$cmd" in
  -h | --help | help | "") usage ;;
  doctor) cmd_doctor ;;
  app) cmd_app ;;
  scenes) cmd_scenes "$@" ;;
  focus) cmd_focus "$@" ;;
  run) cmd_run "$@" ;;
  clean) cmd_clean "$@" ;;
  *) die "unknown command '$cmd'; run scripts/verify.sh --help" ;;
esac
