# AGENTS.md

Guide for coding agents working on Hushnote, a Linux desktop app that records meetings, transcribes them and writes the notes, all on the person's machine. It is one Rust program, with its window built on [Rune](https://github.com/anomalyco/rune). For what it does, see [README.md](README.md); decisions and their reasons are in [docs/plan.md](docs/plan.md); how it looks, and why, is in [DESIGN.md](DESIGN.md); installing and what goes where is in [docs/install.md](docs/install.md); how to verify a change is in the [`verify-hushnote` skill](.claude/skills/verify-hushnote/SKILL.md). Don't repeat them here.

## Commands

- `scripts/verify.sh test [FILTER...]`: the tests. They need no display, network or models; the ignored ones do, and each says what. It touches `src/main.rs` first so a shared `CARGO_TARGET_DIR` cannot run another checkout's build.
- `scripts/verify.sh doctor`: checks that the tools you need are installed.
- `scripts/verify.sh app`: builds Hushnote and uses it in a throwaway home: search, edit, save, reopen.
- `scripts/verify.sh scenes [NAME...]`: builds it and takes a picture of each screen.
- `scripts/verify.sh window`: builds it and checks a real window in a private headless sway.
- `scripts/ci.sh`: tests plus the release build people install. Slow; only for changes to the build or the release.

Don't run a debug build directly: it stops unless `HUSHNOTE_DEV_HOME` is the same path as `$HOME`. Use `scripts/verify.sh run`, which sets both to a throwaway home.

## Where things go

- `src/ui.rs`: the window, its scenes and most of its tests. `src/main.rs`: the command line.
- `src/audio.rs`, `src/segmenter.rs`, `src/vad.rs`, `src/session.rs`: a recording, from capture to text. `src/inhibit.rs` keeps the screen awake and `src/shutdown.rs` saves when the app is told to end.
- `src/instance.rs`: keeps one copy open. Opening Hushnote again shows the window that is already there.
- `src/store.rs`: the Markdown files. `src/search.rs` and `src/export.rs` read them.
- `src/llm.rs`, `src/ollama.rs`: summaries. `src/run.rs` runs their commands, and stops them with everything they started; don't start one in another way. `src/destination.rs`: where their text goes, and whether the person accepted it; everything that sends text goes through `Llm::answer`, which checks it. `src/models.rs`: speech model downloads.
- `src/config.rs`: settings. `src/update.rs`: updates from GitHub.

Each file starts with a comment that says what it does. Tests go in `mod tests` at the end of the file they cover.

## Rules

- **The person's notes come first.** A session file that exists must never be lost or cut short, and one written by an older version must still open. A change to `src/store.rs`, `src/session.rs` or `src/shutdown.rs` comes with a test of what is on disk afterwards.
- **Nothing goes online unless the person chose it.** A new request to the network also changes "What goes online, exactly" in the README.
- Rune and `transcribe-cpp` are pinned to exact versions. Don't bump them as part of something else.
- Read [DESIGN.md](DESIGN.md) before changing anything people see. If you change a rule there, change the file in the same pull request.
- Text in the app is in English. Summaries come out in the language picked in the composer.

## Check a change

Run the tests, then follow the `verify-hushnote` guide for what you touched, and look at the pictures. Fixing a bug includes a test for it. Report what you ran and what you could not check. If you change something the skill describes, update the skill in the same pull request.

## Git and pull requests

- Branch from `main` and open the pull request to `main`.
- GitHub runs the tests on every pull request that can affect them, and `CI result` has to pass before merging. It does not open the app: run `scripts/verify.sh app` yourself and put the result in the description.
- One topic per pull request, with [conventional commits](https://www.conventionalcommits.org) in English. Say what changes, why, how it was tested and what is missing. Visual changes need before and after pictures.
- Never run the release workflow unless a maintainer asks. It publishes right away, and the app offers that version to everyone who has it installed.
