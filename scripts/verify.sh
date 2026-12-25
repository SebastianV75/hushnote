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
  test [FILTER...]      Touch src/main.rs, then run cargo test --locked
  app                   Build, then search, edit and save a session in a throwaway home
  scenes [NAME...]      Build, then take a picture of each scene (all of them by default)
  focus SCENE...        Build, then press Tab through each scene and print what has the focus
  window                Build, then check a real window in a private headless sway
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
    test)
      cat <<'EOF'
Usage: scripts/verify.sh test [CARGO_OPTIONS...] [FILTER...] [-- TEST_ARGS...]
Touches src/main.rs, then runs cargo test --locked.
Pass one or more FILTER names separated by spaces to run tests matching any of them.
Cargo options before -- (such as --test install) go to cargo; FILTER names and anything
after -- (such as --ignored) go to the test binary.
The touch makes this checkout's sources newer than a build another copy left in a shared
CARGO_TARGET_DIR, so cargo rebuilds and runs this copy's tests.

Examples:
  scripts/verify.sh test
  scripts/verify.sh test update
  scripts/verify.sh test ctrl_r recording_started
  scripts/verify.sh test ctrl_r recording_started -- --ignored
  scripts/verify.sh test --test install
  scripts/verify.sh test -- --ignored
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
    window)
      cat <<'EOF'
Usage: scripts/verify.sh window
Builds, then opens Hushnote in a throwaway home on a private headless sway and checks what a
script cannot: the window, its focus, a second launch, another workspace, closing, and a
recording started by a click and by Ctrl+R. Needs sway. Prefers a DRM render node and the
gles2 renderer; without one, tries software Vulkan (lavapipe). Never opens your notes or your desktop.

Examples:
  scripts/verify.sh window
  VERIFY_TASK=reopen scripts/verify.sh window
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

cmd_test() {
  local cargo_args=() filters=() test_args=()
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --)
        shift
        test_args=("$@")
        break
        ;;
      # Cargo options that take a separate value argument.
      -p|--package|--bin|--example|--test|--bench|--target)
        cargo_args+=("$1")
        shift
        if [[ $# -gt 0 && $1 != -- && $1 != -* ]]; then
          cargo_args+=("$1")
          shift
        fi
        ;;
      --message-format|--color|--config|-Z|--exclude|-F|--features|-j|--jobs|--profile|--target-dir|-m|--manifest-path)
        cargo_args+=("$1")
        shift
        if [[ $# -gt 0 && $1 != -- ]]; then
          cargo_args+=("$1")
          shift
        fi
        ;;
      -*)
        cargo_args+=("$1")
        shift
        ;;
      *)
        filters+=("$1")
        shift
        ;;
    esac
  done

  cd "$ROOT"
  # In a shared target folder, another checkout's newer build would pass for this one's.
  touch "$ROOT/src/main.rs"
  if [[ ${#filters[@]} -gt 0 || ${#test_args[@]} -gt 0 ]]; then
    cargo test --locked "${cargo_args[@]}" -- "${filters[@]}" "${test_args[@]}"
  else
    cargo test --locked "${cargo_args[@]}"
  fi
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
  if command -v sway >/dev/null 2>&1 && command -v swaymsg >/dev/null 2>&1; then
    printf 'ok: sway (%s)\n' "$(sway --version 2>&1 | head -n1)"
  else
    printf 'warning: no sway; scripts/verify.sh window can not run here\n'
  fi
  if drm_render_node >/dev/null; then
    printf 'ok: DRM render node (%s)\n' "$(drm_render_node)"
  elif lavapipe_icd >/dev/null; then
    printf 'warning: no DRM render node; window will try software Vulkan (lavapipe)\n'
  else
    printf 'warning: no DRM render node and no lavapipe; a real window can not open here\n'
  fi
  [[ "$ok" -eq 1 ]] || die "see above"
  printf 'status: ok\n'
}

# First DRM render node this user can open, if any.
drm_render_node() {
  local n
  for n in /dev/dri/renderD*; do
    [[ -e "$n" && -r "$n" ]] || continue
    printf '%s\n' "$n"
    return 0
  done
  return 1
}

# Lavapipe ICD, if Mesa installed it.
lavapipe_icd() {
  local f
  for f in /usr/share/vulkan/icd.d/lvp_icd.json /usr/share/vulkan/icd.d/lvp_icd.*.json; do
    [[ -f "$f" ]] || continue
    printf '%s\n' "$f"
    return 0
  done
  return 1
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
  env -i "${SYSTEM[@]}" PATH=/usr/bin:/bin HOME="$PERSON" HUSHNOTE_DEV_HOME="$PERSON" \
    XDG_CONFIG_HOME="$PERSON/.config" XDG_DATA_HOME="$PERSON/.local/share" \
    XDG_CACHE_HOME="$PERSON/.cache" "$EVIDENCE/bin/hushnote" "$@"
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

  # The same from the keyboard: Tab to Search, past Home, and Enter.
  drive keyboard 2 '[{"t":0.3,"type":"key","name":"Tab"},{"t":0.6,"type":"key","name":"Tab"},{"t":0.9,"type":"key","name":"Enter"}]'
  focuses keyboard search-input

  # Open the result, add to the notes, and tick the task in the summary.
  drive edit 7 "[$find,
    {\"t\":2,\"type\":\"key\",\"name\":\"Enter\"},
    {\"t\":3,\"type\":\"click\",\"key\":\"notes-input\"},
    {\"t\":3.3,\"type\":\"key\",\"name\":\"End\",\"cmd\":true},
    {\"t\":3.5,\"type\":\"type\",\"text\":\" today\"},
    {\"t\":5,\"type\":\"click\",\"key\":\"view-summary\"},
    {\"t\":5.5,\"type\":\"click\",\"key\":\"task-6-Ana sends the invoice\"}]"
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

  # Opened again, the second edit is in a copy and the sidebar says so. With the folder missing it
  # stays there; with the folder back it becomes a session next to the old one.
  local copy="$PERSON/.local/share/hushnote/unsaved/2026-01-15 0900 Budget call.md"
  grep -qF -- "invoice today later" "$copy" || die "the second edit is not in $copy"
  drive kept-no-folder 2 '[{"t":0.5,"type":"click","key":"kept-add"}]'
  shows kept-no-folder kept-problem "There is no folder at"
  [[ -f "$copy" && ! -e "$PERSON/notes" ]] || die "adding without the notes folder removed the copy or created another folder"
  mv -- "$EVIDENCE/app/notes-moved" "$PERSON/notes"
  cp -- "$SESSION" "$EVIDENCE/app/before-adding.md"
  drive kept 2
  shows kept kept-detail "Budget call"
  # What is typed after the notice goes must not land in a field.
  drive kept-added 3 '[{"t":0.5,"type":"click","key":"kept-add"},{"t":1,"type":"type","text":"xy"},{"t":1.3,"type":"key","name":"Enter"}]'
  ! grep -q '"kept-notice"\|"xy"' "$EVIDENCE/app/kept-added.json" || die "the notice stayed, or the text went to a field"
  cmp -s -- "$SESSION" "$EVIDENCE/app/before-adding.md" || die "adding the copy changed the session that was there"
  [[ ! -e "$copy" ]] || die "the copy is still in unsaved/"
  grep -qF -- "invoice today later" "$PERSON/notes/"*"(recovered).md" || die "the copy is not in the notes folder"
  printf 'ok: the copy kept without the notes folder went back to it as another session\n'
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

  # The speech model without the voice detector: Home offers the detector alone. The model is an
  # empty file of its size, and the proxy that isn't there makes the download fail.
  local models="$PERSON/.local/share/hushnote/models"
  mkdir -p "$models"
  truncate -s 739508576 "$models/parakeet-tdt-0.6b-v3-Q8_0.gguf"
  SYSTEM=(HTTPS_PROXY=http://127.0.0.1:9)
  drive no-detector 2 '[{"t":0.3,"type":"click","key":"nav-home"}]'
  shows no-detector setup-speech "1.2 MB"
  drive no-detector-failed 5 '[{"t":0.3,"type":"click","key":"nav-home"},{"t":0.6,"type":"click","key":"setup-speech"}]'
  shows no-detector-failed setup-speech "1.2 MB"
  SYSTEM=()
  truncate -s 1241056 "$models/silero-vad-v6.2-F32.gguf"
  drive detector 2 '[{"t":0.3,"type":"click","key":"nav-home"}]'
  shows detector home
  ! grep -q '"setup-speech"' "$EVIDENCE/app/detector.json" || die "Home offers a download with nothing missing"
  printf 'ok: detector: nothing left to download\n'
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
    # The password must not be in the picture.
    SYSTEM=()
    [[ $name != *-proxy ]] || SYSTEM=(HTTP_PROXY=http://ana:s3cret@web-proxy.engineering.example.com:3128) # not-a-secret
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

# --- real window (headless sway) -------------------------------------------------------------

WINDOW_RUNTIME=""
WINDOW_SWAY_PID=""
WINDOW_INPUT_PID=""
WINDOW_APP_PID=""
WINDOW_WAYLAND=""
WINDOW_SWAYSOCK=""
WINDOW_PATH="/usr/bin:/bin"
WINDOW_EXTRA=()
WINDOW_NOTES_BEFORE=0

cleanup_window() {
  local pid
  for pid in "$WINDOW_APP_PID" "$WINDOW_INPUT_PID" "$WINDOW_SWAY_PID"; do
    [[ -n "$pid" ]] || continue
    kill "$pid" 2>/dev/null || true
  done
  sleep 0.2
  for pid in "$WINDOW_APP_PID" "$WINDOW_INPUT_PID" "$WINDOW_SWAY_PID"; do
    [[ -n "$pid" ]] || continue
    kill -9 "$pid" 2>/dev/null || true
  done
  WINDOW_APP_PID=""
  WINDOW_INPUT_PID=""
  WINDOW_SWAY_PID=""
  if [[ -n "$WINDOW_RUNTIME" ]]; then
    rm -rf -- "$WINDOW_RUNTIME"
    WINDOW_RUNTIME=""
  fi
}

# wait_until SECONDS CMD... : poll CMD until it succeeds, or fail.
wait_until() {
  local timeout=$1
  shift
  local start=$SECONDS
  while ((SECONDS - start < timeout)); do
    if "$@"; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

window_log_has() {
  grep -qF -- "$1" "$EVIDENCE/window/hushnote.log" 2>/dev/null
}

# Nodes in the sway tree whose name is exactly Hushnote. The capsule is a different name.
hushnote_windows() {
  swaymsg -t get_tree | python3 -c '
import json, sys
want = "Hushnote"
found = []
def walk(n, workspace=None):
    if n.get("type") == "workspace":
        workspace = n.get("name")
    if n.get("name") == want:
        found.append({
            "focused": bool(n.get("focused")),
            "workspace": workspace,
            "rect": n.get("rect") or {},
            "pid": n.get("pid"),
        })
    for c in n.get("nodes") or []:
        walk(c, workspace)
    for c in n.get("floating_nodes") or []:
        walk(c, workspace)
walk(json.load(sys.stdin))
json.dump(found, sys.stdout)
'
}

hushnote_window_count() {
  hushnote_windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))'
}

hushnote_window_ready() {
  [[ "$(hushnote_window_count)" -ge 1 ]]
}

one_hushnote_window() {
  [[ "$(hushnote_window_count)" -eq 1 ]]
}

no_hushnote_window() {
  [[ "$(hushnote_window_count)" -eq 0 ]]
}

window_is_focused() {
  [[ "$(hushnote_window_field focused)" == 1 ]]
}

window_on_workspace() {
  [[ "$(hushnote_window_field workspace)" == "$1" ]]
}

app_still_running() {
  kill -0 "$WINDOW_APP_PID" 2>/dev/null
}

app_has_ended() {
  ! kill -0 "$WINDOW_APP_PID" 2>/dev/null
}

# Functions and not `bash -c`, whose own command line would match the pattern.
capture_is_running() {
  pgrep -f -- "$EVIDENCE/window/bin/pw-record" >/dev/null
}

capture_has_ended() {
  ! capture_is_running
}

notes_grew() {
  local n
  n=$(find "$PERSON/notes" -name '*.md' | wc -l)
  [[ "$n" -gt "$WINDOW_NOTES_BEFORE" ]]
}

# FIELD : focused, workspace, or the window centre as "X Y"
hushnote_window_field() {
  hushnote_windows | python3 -c '
import json, sys
wins = json.load(sys.stdin)
if not wins:
    sys.exit(1)
w = wins[0]
field = sys.argv[1]
if field == "focused":
    print("1" if w["focused"] else "0")
elif field == "workspace":
    print(w["workspace"] or "")
elif field == "center":
    r = w["rect"]
    print(int(r.get("x", 0) + r.get("width", 0) / 2), int(r.get("y", 0) + r.get("height", 0) / 2))
else:
    sys.exit(2)
' "$1"
}

# TREE KEY : centre of the element, in window coordinates.
tree_center() {
  python3 - "$1" "$2" <<'PY'
import json, sys
path, key = sys.argv[1:]
found = [e for e in json.load(open(path))["elements"] if e.get("key") == key]
if not found:
    sys.exit(f"no element with key {key}")
x, y, w, h = found[0]["rect"]
print(int(x + w / 2), int(y + h / 2))
PY
}

window_click() {
  local x=$1 y=$2
  swaymsg seat seat0 cursor set "$x" "$y" >/dev/null
  swaymsg seat seat0 cursor press button1 >/dev/null
  swaymsg seat seat0 cursor release button1 >/dev/null
}

# Click KEY from a headless tree, offset by the real window's origin.
window_click_key() {
  local tree=$1 key=$2 origin wx wy cx cy
  origin=$(hushnote_windows | python3 -c 'import json,sys; r=json.load(sys.stdin)[0]["rect"]; print(int(r.get("x",0)), int(r.get("y",0)))')
  wx=${origin% *}
  wy=${origin#* }
  read -r cx cy <<<"$(tree_center "$tree" "$key")"
  window_click $((wx + cx)) $((wy + cy))
}

# Runs the built binary on the private compositor, in the throwaway home.
hushnote_window() {
  env -i "${WINDOW_EXTRA[@]}" PATH="$WINDOW_PATH" HOME="$PERSON" HUSHNOTE_DEV_HOME="$PERSON" \
    XDG_CONFIG_HOME="$PERSON/.config" XDG_DATA_HOME="$PERSON/.local/share" \
    XDG_CACHE_HOME="$PERSON/.cache" XDG_RUNTIME_DIR="$WINDOW_RUNTIME" \
    WAYLAND_DISPLAY="$WINDOW_WAYLAND" SWAYSOCK="$WINDOW_SWAYSOCK" \
    "$EVIDENCE/bin/hushnote" "$@"
}

start_headless_sway() {
  local drm icd conf="$EVIDENCE/window/sway.conf"
  command -v sway >/dev/null 2>&1 || die "sway is not installed; scripts/verify.sh window needs it"
  command -v swaymsg >/dev/null 2>&1 || die "swaymsg is not installed; scripts/verify.sh window needs it"
  command -v python3 >/dev/null 2>&1 || die "python3 is not installed"

  WINDOW_RUNTIME=$(mktemp -d /tmp/hnXXXXXX)
  # Unix socket paths are limited to 107 letters.
  [[ ${#WINDOW_RUNTIME} -lt 40 ]] || die "runtime dir $WINDOW_RUNTIME is too long for sway sockets"

  cat >"$conf" <<'EOF'
output HEADLESS-1 resolution 1280x840
default_border none
default_floating_border none
gaps inner 0
gaps outer 0
focus_follows_mouse no
for_window [title="Hushnote"] floating enable, border none, move position 0 0, resize set width 1280 height 840
EOF

  local sway_env=(
    PATH=/usr/bin:/bin HOME="$PERSON" XDG_RUNTIME_DIR="$WINDOW_RUNTIME"
    WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
  )
  if drm=$(drm_render_node); then
    sway_env+=(WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE="$drm")
    printf 'renderer: gles2 (%s)\n' "$drm"
  elif icd=$(lavapipe_icd); then
    # wlroots still wants a DRM FD for gles2 and vulkan. Pixman lets sway start; Hushnote
    # draws with lavapipe when that ICD is on the library path.
    sway_env+=(WLR_RENDERER=pixman WLR_RENDERER_ALLOW_SOFTWARE=1)
    WINDOW_EXTRA+=(VK_ICD_FILENAMES="$icd" WGPU_BACKEND=vulkan LIBGL_ALWAYS_SOFTWARE=1)
    printf 'renderer: pixman for sway, lavapipe for Hushnote (%s)\n' "$icd"
  else
    die "no DRM render device and no lavapipe; Hushnote needs a GPU adapter to open a window"
  fi

  env -i "${sway_env[@]}" sway -c "$conf" >"$EVIDENCE/window/sway.log" 2>&1 &
  WINDOW_SWAY_PID=$!

  wait_until 20 bash -c 'ls "$1"/wayland-* >/dev/null 2>&1 && ls "$1"/sway-ipc.*.sock >/dev/null 2>&1' _ "$WINDOW_RUNTIME" ||
    die "sway did not start, see $EVIDENCE/window/sway.log"
  WINDOW_WAYLAND=$(basename "$(ls "$WINDOW_RUNTIME"/wayland-* | grep -v '\.lock$' | head -n1)")
  WINDOW_SWAYSOCK=$(ls "$WINDOW_RUNTIME"/sway-ipc.*.sock | head -n1)
  local wayland_path="$WINDOW_RUNTIME/$WINDOW_WAYLAND"
  [[ ${#WINDOW_SWAYSOCK} -lt 108 && ${#wayland_path} -lt 108 ]] ||
    die "sway socket path is too long"
  export SWAYSOCK="$WINDOW_SWAYSOCK"
}

# Hold Ctrl+R in the focused window for SECONDS: the desktop repeats it after 0.6.
window_hold_ctrl_r() {
  WINDOW_KEYS=$((WINDOW_KEYS + 1))
  printf 'ctrl+r %s\n' "$1" >&8
  wait_until 10 window_keys_done || die "the keys were not sent, see $EVIDENCE/window/input.log"
}

window_keys_done() {
  [[ $(grep -cx 'done' "$EVIDENCE/window/input.log") -eq "$WINDOW_KEYS" ]]
}

start_window_input() {
  WINDOW_KEYS=0
  mkfifo "$EVIDENCE/window/keys"
  env -i PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$WINDOW_RUNTIME" WAYLAND_DISPLAY="$WINDOW_WAYLAND" \
    python3 "$ROOT/scripts/window-input.py" <"$EVIDENCE/window/keys" >"$EVIDENCE/window/input.log" 2>&1 &
  WINDOW_INPUT_PID=$!
  exec 8>"$EVIDENCE/window/keys"
  wait_until 10 grep -qx ready "$EVIDENCE/window/input.log" ||
    die "virtual pointer and keyboard did not start, see $EVIDENCE/window/input.log"
  printf 'ok: virtual pointer and keyboard\n'
}

window_has_picture() {
  command -v grim >/dev/null 2>&1 || return 1
  env -i PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$WINDOW_RUNTIME" WAYLAND_DISPLAY="$WINDOW_WAYLAND" \
    grim "$EVIDENCE/window/first.png" >/dev/null 2>&1 || return 1
  [[ -s "$EVIDENCE/window/first.png" && $(wc -c <"$EVIDENCE/window/first.png") -gt 10000 ]]
}

wait_for_first_frame() {
  local log="$EVIDENCE/window/hushnote.log" start
  wait_until 30 hushnote_window_ready || die "Hushnote's window never appeared, see $log"
  # The window can be in the tree before it has drawn. Debug builds print
  # "first frame took" when launch is slow (5–8 s on a busy machine). That line
  # is only a warning, and only when the app's parts pass 100 ms, so a fast
  # launch stays quiet: then a picture of the output is enough.
  start=$SECONDS
  while ((SECONDS - start < 30)); do
    if window_log_has "first frame took"; then
      printf 'ok: first frame\n'
      return
    fi
    if window_has_picture; then
      printf 'ok: first frame (picture)\n'
      return
    fi
    app_still_running || die "Hushnote ended before the first frame, see $log"
    sleep 0.3
  done
  hushnote_window_ready || die "Hushnote's window went away before the first frame, see $log"
  app_still_running || die "Hushnote ended before the first frame, see $log"
  printf 'ok: window is up\n'
}

launch_hushnote_window() {
  hushnote_window >"$EVIDENCE/window/hushnote.log" 2>&1 &
  WINDOW_APP_PID=$!
  wait_for_first_frame
  one_hushnote_window || die "expected one Hushnote window, got $(hushnote_window_count)"
  printf 'ok: one window named Hushnote\n'
}

# A second launch with the same home shows the open window and ends.
check_second_launch() {
  local label=$1 code=0
  hushnote_window >"$EVIDENCE/window/second-$label.log" 2>&1 || code=$?
  [[ "$code" -eq 0 ]] || die "second launch ($label) exited $code, see $EVIDENCE/window/second-$label.log"
  wait_until 10 one_hushnote_window || die "second launch ($label): expected one window"
  printf 'ok: second launch (%s) exits 0 and leaves one window\n' "$label"
}

check_focus() {
  wait_until 10 window_is_focused || die "the Hushnote window does not have the focus"
  printf 'ok: the window has the focus\n'
}

check_workspace() {
  swaymsg '[title="Hushnote"] focus' >/dev/null
  swaymsg 'move container to workspace number 2' >/dev/null
  swaymsg 'workspace number 1' >/dev/null
  wait_until 5 window_on_workspace 2 || die "the window did not move to workspace 2"
  printf 'ok: the window is on workspace 2\n'
  check_second_launch workspace
  wait_until 10 window_on_workspace 1 ||
    die "opening again did not bring the window back to workspace 1"
  check_focus
  printf 'ok: opening again brought the window back from workspace 2\n'
}

dump_tree() {
  local name=$1
  shift
  hushnote --tree "$EVIDENCE/window/$name.tree.json" --scale 1 "$@" \
    >"$EVIDENCE/window/$name.tree.log" 2>&1 ||
    die "could not dump the $name tree, see $EVIDENCE/window/$name.tree.log"
}

# Click New session when a speech model is in the throwaway home; otherwise say so.
check_click_recording() {
  local model
  model="$PERSON/.local/share/hushnote/models"
  if ! compgen -G "$model/*.gguf" >/dev/null; then
    printf 'warning: no speech model; click-driven recording can not be checked here\n'
    dump_tree home
    window_click_key "$EVIDENCE/window/home.tree.json" nav-search
    sleep 0.4
    kill -0 "$WINDOW_APP_PID" 2>/dev/null || die "the window died after a click"
    printf 'ok: a click on Search left the window open\n'
    return
  fi
  dump_tree home
  WINDOW_NOTES_BEFORE=$(find "$PERSON/notes" -name '*.md' | wc -l)
  window_click_key "$EVIDENCE/window/home.tree.json" nav-new
  # The file comes later: with nothing said, it is written on the next save or on Stop.
  wait_until 15 capture_is_running || die "clicking New session did not start a recording"
  printf 'ok: a click on New session started a recording\n'
  dump_tree recording --scene recording
  # A model that can't be loaded ends the capture too, and Stop would get the credit.
  capture_is_running || die "the recording ended before Stop, see $EVIDENCE/window/hushnote.log"
  window_click_key "$EVIDENCE/window/recording.tree.json" stop
  wait_until 20 capture_has_ended || die "clicking Stop left the capture running"
  printf 'ok: a click on Stop ended the capture\n'
  wait_until 15 notes_grew || die "the recording left no session file"
  printf 'ok: the recording left a session file\n'
  check_key_recording
}

note_files() {
  find "$PERSON/notes" -name '*.md' | sort
}

# FILE : how long it says its recording is.
recorded() {
  sed -n 's/^duration: //p' "$1"
}

recorded_changed() {
  [[ "$(recorded "$1")" != "$2" ]]
}

# Hold Ctrl+R to start, and again to stop. Held down, each one counts once.
record_with_ctrl_r() {
  local captures
  : >"$CAPTURES"
  # Until the last recording writes its last phrase, Ctrl+R does nothing.
  for _ in 1 2 3; do
    window_hold_ctrl_r 1.5
    wait_until 8 capture_is_running && break
  done
  capture_is_running || die "Ctrl+R did not start a recording"
  sleep 1
  capture_is_running || die "the recording ended before the second Ctrl+R"
  captures=$(wc -l <"$CAPTURES")
  window_hold_ctrl_r 1.5
  wait_until 20 capture_has_ended || die "Ctrl+R left the capture running"
  sleep 1
  capture_has_ended || die "holding Ctrl+R to stop started another recording"
  [[ $(wc -l <"$CAPTURES") -eq "$captures" ]] || die "holding Ctrl+R started more than one recording"
}

# Ctrl+R in the window: a new session from Home, and then more of it from its transcript.
check_key_recording() {
  local before added length
  before=$(note_files)
  WINDOW_NOTES_BEFORE=$(wc -l <<<"$before")
  window_click_key "$EVIDENCE/window/home.tree.json" nav-home
  sleep 0.4
  record_with_ctrl_r
  wait_until 15 notes_grew || die "the recording made with Ctrl+R left no session file"
  added=$(comm -13 <(printf '%s\n' "$before") <(note_files))
  [[ $(wc -l <<<"$added") -eq 1 ]] || die "one recording made with Ctrl+R left more than one file"
  length=$(recorded "$added")
  [[ -n "$length" && "$length" != 00:00 ]] || die "the session file says that nothing was recorded"
  printf 'ok: holding Ctrl+R on Home recorded one new session, and holding it again saved it (%s)\n' "$length"

  before=$(note_files)
  record_with_ctrl_r
  wait_until 15 recorded_changed "$added" "$length" || die "going on with Ctrl+R did not change the session file"
  [[ "$(note_files)" == "$before" ]] || die "going on with Ctrl+R added or removed a session file"
  printf 'ok: Ctrl+R in its transcript went on with the same file (%s)\n' "$(recorded "$added")"
}

check_close() {
  local before
  before=$(cat "$SESSION")
  swaymsg '[title="Hushnote"] kill' >/dev/null
  wait_until 15 app_has_ended || die "closing the window did not end Hushnote"
  WINDOW_APP_PID=""
  no_hushnote_window || die "a Hushnote window is still open after close"
  [[ "$(cat "$SESSION")" == "$before" ]] || die "closing the window changed the session file"
  printf 'ok: closing the window ended the app and left the session file\n'
}

# Put a speech model and a stand-in pw-record in the throwaway home when they can be had.
prepare_window_home() {
  local src dest fake
  mkdir -p "$PERSON/.local/share/hushnote/models" "$EVIDENCE/window/bin"
  dest="$PERSON/.local/share/hushnote/models"
  for src in "${XDG_DATA_HOME:-$HOME/.local/share}/hushnote/models" "$HOME/.local/share/hushnote/models"; do
    [[ -d "$src" ]] || continue
    cp -n "$src"/*.gguf "$dest/" 2>/dev/null || true
  done
  fake="$EVIDENCE/window/bin/pw-record"
  cat >"$fake" <<'EOF'
#!/bin/sh
if [ "$1" = "--help" ]; then
  echo "--raw"
  exit 0
fi
echo "$$" >>"${0%/*}/captures"
# Silence at 16 kHz, 16-bit, mono, until the capture is stopped.
while true; do
  dd if=/dev/zero bs=3200 count=1 2>/dev/null
  sleep 0.1
done
EOF
  chmod +x "$fake"
  CAPTURES="$EVIDENCE/window/bin/captures"
  WINDOW_PATH="$EVIDENCE/window/bin:/usr/bin:/bin"
}

window_flow() {
  local start=$SECONDS
  rm -rf -- "${EVIDENCE:?}/window"
  mkdir -p "$EVIDENCE/window"
  fresh_home
  prepare_window_home

  trap cleanup_window EXIT INT TERM
  start_headless_sway
  start_window_input
  launch_hushnote_window
  check_focus
  check_second_launch focused
  check_focus
  check_workspace
  check_click_recording
  check_close
  if command -v grim >/dev/null 2>&1; then
    env -i PATH=/usr/bin:/bin XDG_RUNTIME_DIR="$WINDOW_RUNTIME" WAYLAND_DISPLAY="$WINDOW_WAYLAND" \
      grim "$EVIDENCE/window/after-close.png" >/dev/null 2>&1 || true
  fi
  cleanup_window
  trap - EXIT INT TERM
  printf 'status: ok\nevidence: %s\nduration: %ds\n' "$EVIDENCE/window" "$((SECONDS - start))"
}

cmd_window() {
  build
  (window_flow) 2>&1 | tee "$EVIDENCE/window.log" || die "see $EVIDENCE/window.log"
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
  doctor | test | app | scenes | focus | window | run | clean)
    case "${1:-}" in
      -h | --help) help_for "$cmd"; exit 0 ;;
    esac
    ;;
esac
case "$cmd" in
  doctor | app | window)
    [[ $# -eq 0 ]] || die "'$cmd' takes no arguments, got '$1'; try scripts/verify.sh $cmd --help"
    ;;
esac

case "$cmd" in
  app | scenes | focus | window | run | clean)
    [[ "$TASK" =~ ^[A-Za-z0-9._-]+$ ]] ||
      die "the task name '$TASK' may only have letters, digits, '.', '_' and '-'; set VERIFY_TASK"
    ;;
esac

case "$cmd" in
  -h | --help | help | "") usage ;;
  doctor) cmd_doctor ;;
  test) cmd_test "$@" ;;
  app) cmd_app ;;
  scenes) cmd_scenes "$@" ;;
  focus) cmd_focus "$@" ;;
  window) cmd_window ;;
  run) cmd_run "$@" ;;
  clean) cmd_clean "$@" ;;
  *) die "unknown command '$cmd'; run scripts/verify.sh --help" ;;
esac
