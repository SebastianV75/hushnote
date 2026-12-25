# Hushnote: plan and context

A desktop app for meeting notes, in the spirit of Granola: it records the meeting, transcribes
it live and writes notes with decisions, action items and open questions. **Everything stays
on the machine.** Main target: Linux on Omarchy (Hyprland, Wayland, PipeWire).

## Decisions

- **UI: [Rune](https://github.com/anomalyco/rune)** (Rust, GPU, by Anomaly/OpenCode), pinned to
  commit `842c28c2ca5dd1506c1e4a67052db61800aed721` on `dev`. Pre-release: the API may change,
  and they don't take PRs.
  - Layer-shell overlays on Wayland (`App::overlay`, `OverlaySpec`) draw the recording
    capsule, but **on Wayland they take no clicks** (display only).
  - `rune::Recorder` records audio **on macOS only**, so on Linux we capture ourselves.
  - Headless mode (`--snap out.png --scene NAME`, `--script`, `--tree`) checks the UI without
    a display. Script time is virtual (it advances per frame), so it can't drive real-time
    audio: the end-to-end test drives the UI state from a Rust test instead.
  - `rune-kit` (feature `markdown`) renders the summary.
- **Look:** Rune/OpenCode style, dark first. Geist and Geist Mono (OFL, in `fonts/`), palette
  in `src/ui.rs` (`P`), mockups and logo in `assets/` (maintained elsewhere; not edited from
  this side).
- **Transcription: `transcribe-cpp` =0.4.2**, the engine
  [Hex](https://github.com/anomalyco/hex) uses (MIT, also by Anomaly and built with Rune). The
  bindings must match `transcribe-cpp-sys` exactly, hence the `=` pin.
  - The models are Hex's exact pinned artifacts (same repositories, revisions and sha256),
    fetched by `scripts/download-model.sh [v3|english|whisper]` into
    `~/.local/share/hushnote/models/`:
    - **Parakeet TDT 0.6B v3 Q8_0** (default; 25 European languages incl. Spanish),
      `handy-computer/parakeet-tdt-0.6b-v3-gguf` rev `85ac09ea…`, sha256 `5859f779…`.
    - Parakeet Unified English (Hex's pick for English), rev `7e948f21…`, sha256 `4b50b6dd…`.
    - Whisper large-v3-turbo (Hex's pick for other languages), rev `d222c9f6…`,
      sha256 `d5e65f2b…`.
    - Silero VAD v6.2 (1.2 MB, rev `a9b2d61c…`, sha256 `0d871a80…`), downloaded with every
      model, as Hex does.
- **Speech detection (`src/vad.rs`), as Hex's `speech_detector`:** the energy segmenter cuts
  phrases; Silero then drops phrases without speech and trims the rest to it (threshold 0.4,
  min speech 160 ms, 250 ms margin). Optional: without its file, everything is transcribed as
  before. Measured: 30 s of fan noise, hum and clicks took 0.3 s instead of 1.9 s (the model
  never runs), and speech after 6 s of noise is stamped 00:05 instead of 00:00.
  - Feature `vulkan` for the GPU; without it, it runs on the CPU.
- **Why not use Hex directly:** Hex has Meetings with Linux code (pw-record per output, call
  detection with pw-dump), but `src/labs/catalog.rs:242` limits it to macOS, and on Linux its
  summaries only go through OpenCode (usually a cloud model). We borrow ideas and code from Hex
  with attribution (MIT). An issue for anomalyco/hex about Meetings on Linux could be proposed,
  only if the user approves (it would be posted from their account).
- **Audio:** `pw-record` (or `parec` as a fallback). Mic = "You", system monitor
  (`stream.capture.sink=true`) = "Them". `--raw` only with PipeWire ≥ 1.3.81 (detected through
  `--help`). Each capture runs in its own process group, and stopping kills the whole group, so
  a wrapper's children can't keep the pipe open and stall the transcript.
- **Muted microphone:** PipeWire goes on delivering blocks from a muted source, a muted stream or a
  volume of 0, all of them exact zeros. After 10 s of nothing else the window and the capsule say it
  seems muted, until any other sample arrives. Only for the microphone: the system audio is zeros
  whenever nothing plays. A microphone with noise suppression that cuts to exact zeros can set it
  off while nobody speaks, so it says "seems", stops nothing and doesn't cover up other warnings.
- **Screen awake while recording:** the Wayland `idle-inhibit` protocol (`src/inhibit.rs`), held
  from Record to Stop, so a class with no input is not locked or blanked. logind's `idle`
  inhibitors are not read by Hyprland. It dies with the process; closing the lid still suspends.
- **Summaries:** by default a local LLM through an OpenAI-compatible API
  (`/v1/chat/completions`): Ollama, llama-server or LM Studio. Default
  `http://localhost:11434/v1`, model `qwen3:4b-instruct-2507-q4_K_M` (~2.5 GB, ~3–4 GB of RAM
  only while writing; the smallest that writes reliable notes and task lists in Spanish and
  English). Not plain `qwen3:4b`: that tag now points at the thinking build, which ignores
  `/no_think` and reasons for minutes on a CPU. Older configs with `qwen3:4b` are migrated.
  - Optional, picked in the composer ("Summary · …") or in Home › Set up: **Claude** (the user's
    subscription, `claude -p` with no tools, no settings and no saved session), **Codex**
    (`codex exec` read-only, ephemeral, ignoring the user's config) or **OpenCode** (`opencode run
    --format json`; its free models need no account). These send the transcript to that
    service: the menu names it, and the app asks once before the first time. Each runs in an empty
    temp folder. Only installed CLIs are offered. `summary_cli_model` picks their model
    (empty = their default). Tested here: the same Spanish meeting summarized correctly by all
    three (Claude ~6 s, Codex and OpenCode ~18 s).
  - **Asking before sending:** one click used to switch every session to Claude, and the next one was
    sent when it ended. Now each destination is accepted once (`accepted_destinations`): a service,
    the provider OpenCode's model names, the host in `llm_url`, or Ollama's servers for its `cloud`
    models, or both when another computer runs one of those. A copy of a cloud model under another
    name is recognised from Ollama's `/api/show` (`remote_model` / `remote_host`), asked before each
    text: Ollama reads the name its own way, and without a clear answer nothing is sent. `src/destination.rs`
    decides which one it is and `Llm::answer`, which everything sent
    goes through, refuses the ones not accepted, so a new button can't skip the question. A service
    chosen before this existed is asked about too. Every request to this computer ignores
    `HTTP_PROXY`, also with a `cloud` model. `localhost.`, `0.0.0.0` and `::` count as this computer.
    With another computer at an `http://` address, a proxy can read the text, so it is part of the
    destination: named, and accepted together with that computer. Its port counts, because two
    proxies on this computer differ only in that. With `https://` it can't read it and isn't named.
  - **OpenCode, both versions:** 2 dropped `--pure`, and 1 (what `opencode-ai` still installs from
    npm) rejects `--standalone`, so the app asks for the version first. Both get an empty
    configuration folder and a database in memory. Version 2 keeps accounts in the same database as
    the sessions, so an account can't be used without saving the transcript there too: a paid model
    in `summary_cli_model` needs its key in the environment. The free models refuse requests that
    don't offer the `read` and `shell` tools, so those are set to "ask", which `opencode run`
    always turns down; every other tool is denied. Up to 1.3.2 the database can't be kept
    in memory, so nothing is sent to versions before 1.3.4, nor to one whose number can't be read.
  - **An OpenCode answer counts only if it is whole.** It prints the text of failed steps too, so
    the app keeps the steps that end in `stop`, joins the ones that ran out of room and went on,
    and drops the retried ones. Anything else is an error, and the summary there was stays.
  - **Cancel and limits:** every command goes through `src/run.rs`, in its own process group and its
    own private folder. Cancel, a limit or closing the app sends it and all its descendants SIGTERM,
    and SIGKILL after 2 s (OpenCode's server runs in another session, so the group is not enough).
    If Hushnote is killed the kernel ends the command. A service gets 10 minutes without a word, 2
    when all it does is try again, and 30 in all; Claude is read as `stream-json`, because as text it
    says nothing until the end. The local server gets 30 minutes of silence and no total: on a CPU a
    long meeting takes what it takes. The summary is saved before its title is asked for, which has 2
    minutes and fails without a word.
  Prompts are in English; the summary is written in the language picked in the composer, with
  four sections whose headings the app gives already translated (a 4B model left some in
  English): Key points, Decisions, Action items (`- [ ] Owner does the task · due`) and Open
  questions; in Spanish, Puntos clave, Decisiones, Pendientes and Preguntas abiertas. The
  meeting file records who wrote the summary (`summary_by:` in the front matter). With the local model long meetings are summarized in parts; the hosted
  ones take the whole meeting. `<think>` blocks are filtered.
- **Languages (for now Spanish and English):** the composer's language picker also picks the
  speech model, as Hex recommends: Spanish → Parakeet v3, English → Parakeet Unified English.
  The same picker is in Home › Set up, next to the model it downloads; a speech download has to
  end or be canceled first. A first run, with no `config.json`, takes the system's language
  (`LC_ALL`, `LC_MESSAGES`, `LANG`: the first that isn't empty), and Spanish if it is neither:
  Parakeet v3 covers 25 European languages. An existing file never follows the system.
  Switching to one that isn't downloaded offers its one-click Download. Parakeet v3 ignores the
  language hint (only prompt-conditioned Parakeet variants read it), and alone a short phrase
  could come out in the wrong language ("Sì, claro") or misheard ("lo vemos Mayara"). So each
  phrase is transcribed after the last 5 s of the same person's speech and only the words past
  that point are kept (word timestamps); if it still has letters Spanish/English don't use, it
  is retried with 15 s. On a conversation of short phrases this fixed every slip seen without
  context, for ~0.25 s more per phrase. Canary 1B, Nemotron 3.5 and Whisper turbo, which do take
  a language, were worse on Spanish with English tech words or far too slow on CPU.
  The app reads the model file once at start (and on a language switch) so the first meeting
  doesn't wait on the disk; that only fills the page cache.
- **One-click setup (Home › Set up), as in Hex:** the speech model downloads from the app
  (resumable, sha256-checked, with progress and Cancel; Silero VAD comes first, and alone if only
  it is missing), and the
  composer offers Download instead of Record while it is missing. The summary model is pulled
  through Ollama's `/api/pull` with progress; if Ollama isn't running, Home says how to start it
  (`sudo pacman -S ollama && sudo systemctl enable --now ollama`). `src/models.rs`,
  `src/ollama.rs`.
- **Storage:** one Markdown file per meeting in `~/Documents/Hushnote` (or `~/Hushnote`), with
  sections marked `<!-- hushnote:notes -->`, `<!-- hushnote:summary -->` and
  `<!-- hushnote:transcript -->` so it can be read back.
- **Search (`src/search.rs`):** the sidebar's Search (Ctrl+F) looks in the title, subject,
  notes, summary and transcript of every loaded session, ignoring case, accents (Latin letters,
  ñ included) and line breaks. While something is typed the notebooks list becomes the results,
  newest first, each with a fragment; Up/Down and Enter open them, Escape closes. It runs on
  another thread over a copy of the text, a newer query cancels the older one, and the sidebar
  draws at most 100 results. Review questions and "Ask" answers are not searched.
- **Recording from the keyboard:** Ctrl+R (`record_key` in `src/ui.rs`) goes on with the session
  whose transcript is open, or starts a new one, and stops it from any view. It only works with
  the window in front. Without the speech model it downloads it, like the button.
- **Release and install:** `scripts/ci.sh` (on this machine, as CI) runs the tests and builds a
  portable release tarball (speech engine pinned to AVX2, never AVX-512); `scripts/install.sh`
  installs it, and `--uninstall [--purge]` removes it. See `docs/install.md`.
- **Settings:** `~/.config/hushnote/config.json` (created on first run; the app saves the model
  and language picked in the composer or on Home). If it can't be read, the window says why and it is left
  alone; only "Start over" replaces it, after keeping a copy, `config (damaged).json`. The file can
  also be edited by hand with the app open: a save writes only what changed in the app over what the
  file says then. Edits are used the next time the app opens, except a destination taken out of
  `accepted_destinations`, which stops counting right away: `Llm::answer` looks at the file before each
  request, so a summary in parts, its title or `transcribe --summarize` stop there, and the next
  time it asks. Sending can't be undone. If both changed
  the same setting the app's change stays, but not for `speech_model`, which the app changes by
  itself to follow the language.

## Status

Done and tested in the sandbox:
- `hushnote transcribe <file.wav> [--summarize]`: Spanish speech transcribed almost perfectly
  with correct timestamps; without an LLM, `--summarize` fails with a clear message.
- The UI (`src/ui.rs`): sidebar (Home, Search meetings, New meeting, meetings with avatar and
  red/blue/yellow dots), main panel with live chat-style transcript, "My notes" composer with
  model/language pickers and Record/Stop, You/Them meters, summary view with clickable tasks and
  due days, Home with the block wordmark, recording capsule. `--snap` scenes: `summary`,
  `transcript`, `recording`, `home`, `empty`, `search`; `--capsule` for the capsule.
- End to end through the UI state with a fake `pw-record` playing Spanish speech: New meeting →
  phrases arrive live → Stop → transcript finishes → meeting saved with the notes; the automatic
  summary fails cleanly without an LLM. `cargo test e2e -- --ignored --nocapture` (needs the
  model, the fake `pw-record` on `PATH` and `HUSHNOTE_TEST_CONFIG` pointing at a scratch `config.json`).
- 14 unit tests (`cargo test`); ignored ones for the end-to-end run and the real Silero model.

Not tested here (no PipeWire, GPU or disk for an LLM in the sandbox): real mic and system
audio, the capsule as a Hyprland overlay, summaries with Ollama, `--features vulkan`.

Next:
1. Try it on Omarchy: audio, capsule, Ollama summary, Vulkan.
2. Later: diarization (Sortformer in transcribe-cpp), importing audio from the UI, a Waybar
   icon and a global shortcut.

## Development environment (instabox sandbox)

- Rust in `RUSTUP_HOME=/data/home/.rustup`, `CARGO_HOME=/data/home/.cargo`; export both before
  running `cargo`.
- The sandbox is XFCE/X11 without PipeWire or a GPU. The UI is checked headless (lavapipe);
  real capture is tried on the user's Omarchy machine.
- Disk is tight (~5 GB free in /data).
- References cloned in `/data/workspace/ref/rune` and `/data/workspace/ref/hex`.
