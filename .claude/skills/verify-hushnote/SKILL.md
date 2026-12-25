---
name: verify-hushnote
description: "Check a change to Hushnote the way a person would use it: open the app with a throwaway home, search, edit and save a session, look at each screen, and run the command line. Use before saying a change works, or to reproduce a report."
---

# Verify Hushnote

Run every command from the root of the checkout. Check what your change touches, keep the evidence,
and report what you ran and what it said, including what you could not check.

## Commands

```bash
scripts/verify.sh doctor            # tools and files, and whether real audio can be checked here
scripts/verify.sh test [FILTER...]  # touch src/main.rs, then cargo test --locked
scripts/verify.sh app               # build, then search, edit, save and reopen a session
scripts/verify.sh scenes            # build, then a picture of every screen, in two sizes
scripts/verify.sh scenes home ask   # only these
scripts/verify.sh focus home        # build, then what has the keyboard focus after each Tab
scripts/verify.sh window            # build, then a real window in a private headless sway
scripts/verify.sh run ARGS...       # the binary you just built, in the throwaway home
scripts/verify.sh clean --dry-run   # what clean would remove, and what other tasks left
scripts/verify.sh clean             # remove this task's evidence, once you no longer need it
```

`app` is a smoke test. Also run the Rust tests:

```bash
export CARGO_TARGET_DIR=~/.cache/agent-scratch/hushnote-verify-$(basename "$PWD")/target
heavy hushnote:test -- scripts/verify.sh test
```

`verify.sh test` touches `src/main.rs` first: with a shared target folder, cargo can otherwise run another checkout's tests.

`heavy` waits until the machine has room, so builds can run next to each other. Give each checkout
its own target folder, as above: it is the one `verify.sh` uses. Don't wrap `verify.sh` in `heavy`;
it calls it on its own. Where `heavy` isn't installed, build one Hushnote at a time, with
`flock ~/.cache/agent-scratch/heavy-build-hushnote.lock`, `-j4` and 3 GB available in `free -g`;
`verify.sh` does that too.

## What to check

| You changed | Run | Guide |
| --- | --- | --- |
| The window, search, notes, tasks, settings (`src/ui.rs`, `src/search.rs`, `src/store.rs`, `src/config.rs`) | `app`, and `scenes` for the screens it affects | [`features/window.md`](features/window.md) |
| Recording, transcription, closing the app (`src/audio.rs`, `src/session.rs`, `src/vad.rs`, `src/shutdown.rs`) | `app`, and the tests | [`features/recording.md`](features/recording.md) |
| Summaries, review, Ask (`src/llm.rs`, `src/ollama.rs`) | The tests, and `scenes summary review ask ask-clear` | [`features/summaries.md`](features/summaries.md) |
| Opening it again (`src/instance.rs`, `run` in `src/ui.rs`) | The tests, and `window` | [`features/window.md`](features/window.md) |
| Focus, workspaces, closing, a click that records | `window` | [`features/window.md`](features/window.md) |
| Updates, install (`src/update.rs`, `scripts/install.sh`) | The tests, and the `update*` scenes | [`features/updates.md`](features/updates.md) |

## Safety

- Never run the binary outside `scripts/verify.sh run` or `scripts/verify.sh window`. A debug
  build stops unless `HUSHNOTE_DEV_HOME` is the same path as `$HOME`. Those commands set both
  to the throwaway home. A release build still reads and writes the person's notes, settings
  and models, and looks for updates on GitHub.
- The throwaway home has one session, no update check and no summary server.
- Everything goes to `~/.cache/agent-scratch/hushnote-verify-<task>/`, never `/tmp`. `<task>` is the
  name of the checkout's folder; set `VERIFY_TASK` to choose it.
- Don't assume `target/debug/hushnote`: a target folder shared between checkouts holds whichever was
  built last. `verify.sh` keeps its own copy of the binary in the evidence folder.
- `clean` deletes the evidence, so report it first.

## Keeping this skill true

Update it in the same pull request that changes what it describes: a command, a scene name, an
element's key that `verify.sh` clicks, or the session file. For a new flow the person can use, add
it to `app_flow` in `scripts/verify.sh`.
