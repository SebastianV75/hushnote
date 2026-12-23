<p align="center">
  <img src="assets/banner.png" alt="Hushnote: meeting notes that never leave your computer" width="100%">
</p>

<p>
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-4D8DFF?style=flat-square&labelColor=141415">
  <img alt="Runs locally" src="https://img.shields.io/badge/runs-100%25%20locally-EDEDEE?style=flat-square&labelColor=141415">
  <img alt="Platform: Linux" src="https://img.shields.io/badge/platform-Linux-8C8C92?style=flat-square&labelColor=141415">
  <img alt="Status: early version" src="https://img.shields.io/badge/status-early%20version-F2564B?style=flat-square&labelColor=141415">
</p>

```
█    █  █ █▀▀▀ █    █▀▀▄ █▀▀█  █   █▀▀█
█▀▀█ █  █ ▀▀▀█ █▀▀█ █  █ █  █ ▀█▀▀ █▀▀▀
▀  ▀ ▀▀▀▀ ▀▀▀▀ ▀  ▀ ▀  ▀ ▀▀▀▀  ▀▀▀ ▀▀▀▀
```

# Hit record. Talk. Get the notes.

Hushnote listens to your meeting and gives you a clean write-up when it ends: what
was decided, who owes what, and what is still open. **Everything happens on your own
computer.** Your audio never leaves it, and neither do your transcript and your summary
unless you choose a cloud service to write the summary.

No account. No subscription. No analytics. [What goes online, exactly.](#what-goes-online)

<br>

## Your meetings are confidential. Your notes tool should be too.

Most AI note-takers send your audio to a server, process it somewhere you cannot see,
and send a summary back. Your client calls, hiring chats and roadmap arguments end up
on someone else's machine.

Hushnote keeps all of it on yours. Once the models are downloaded it works with no network
at all: on a plane or in a basement.

<br>

## See it work

**While the meeting runs**, you type your own notes and the conversation is
transcribed next to them, with timestamps and who said what.

<p align="center">
  <img src="assets/app-recording.png" alt="Hushnote during a meeting: your notes on the left, the live transcript on the right" width="100%">
</p>

**When it ends**, you get decisions, action items and open questions, ready to copy.
Your own notes stay right beside them.

<p align="center">
  <img src="assets/app-summary.png" alt="Hushnote after a meeting: decisions, action items and open questions" width="100%">
</p>

<sub>These are design previews. The app is still being built, and the final screens may differ.</sub>

<br>

## What you get

**Both sides of the call.** Your microphone and the people you are talking to are
captured separately, so the transcript says who spoke.

**Live transcript.** Text appears as people talk. No more "wait, what did they just say?"

**Your notes plus the transcript.** Write what matters to you while the meeting runs.
Hushnote combines it with everything that was said and writes the summary around it.

**English and Spanish.** Pick the language next to the Record button. It starts in Spanish.

**Plain Markdown files.** Every meeting is one `.md` file in your Documents folder.
Open it in any editor, sync it with the tools you already use, keep it forever.

**Ordinary hardware.** It runs on the processor (Intel since 2013, AMD since 2015); no
graphics card needed.

<br>

## Who it is for

- **Founders and freelancers** who talk to clients all day and cannot afford to miss a detail.
- **Managers** who are tired of writing a recap after every one-on-one.
- **Lawyers, consultants, journalists** and anyone whose conversations must stay in the room.
- **Everyone who hates typing notes** and would rather pay attention to the person talking.

<br>

## Hushnote vs. cloud note-takers

| | Typical cloud tool | Hushnote |
|---|---|---|
| Your audio is sent to a server | Yes | Never |
| Your transcript is sent to a server | Yes | Only if you pick Claude, Codex or OpenCode for summaries |
| Price | Monthly subscription | Free |
| Works offline | No | Yes |
| Account required | Yes | No |
| Where your notes live | Inside their app | Plain files you own |
| Source code | Closed | Open, MIT |

<br>

## What goes online

Hushnote has no server and no analytics. These are all the connections it makes:

| When | Where | What is sent |
|---|---|---|
| On first start, then once a day | `api.github.com` | A question: is there a new version? Turn it off in Home › Updates |
| You press **Update** | `github.com` | Nothing of yours; it downloads the new version |
| You download a speech model (740 MB, one per language) | `huggingface.co` | Nothing of yours |
| Summaries, reviews and Ask with **Local** (the default) | Ollama on your computer, or the `llm_url` in your settings | Your transcript and notes, to that address |
| You download the summary model (once, 2.5 GB) | Ollama's own library, through Ollama | Nothing of yours |
| Summaries, reviews and Ask with **Claude**, **Codex** or **OpenCode** | Anthropic, OpenAI or OpenCode, through their own app on your computer | **Your transcript and your notes** |

As with any connection, those sites see your IP address.

The last row only happens if you choose it: the **Summary ·** button under your notes switches
between Local and the services installed on your computer, and every summary goes to the one it
shows until you switch it back. If a conversation must stay in the room, check that it says
**Summary · Local**.

<br>

## Get started

Hushnote is an **early version** for **Linux**, with [Omarchy](https://omarchy.org) as
the main target. Expect rough edges and quick progress.

You need PipeWire (Omarchy and most current desktops have it) and, for summaries,
[Ollama](https://ollama.com): Home › Set up says how to install it. Transcription works
without it.

**Install (no compiling):** download the tarball from the
[latest release](https://github.com/SebastianV75/hushnote/releases/latest), then:

```bash
tar xzf hushnote-*-linux-x86_64.tar.gz
cd hushnote-*-linux-x86_64
./install.sh
```

It puts `hushnote` in `~/.local/bin` and adds it to your app launcher. The speech model
downloads from the app in one click (Home › Set up). To remove it: `./install.sh --uninstall`
(add `--purge` to also delete models and settings). More in [docs/install.md](docs/install.md).

**From source** (needs Rust, a C++ compiler, CMake, pkg-config and the libxkbcommon headers;
the first build takes several minutes):

```bash
git clone https://github.com/SebastianV75/hushnote
cd hushnote
scripts/install.sh
```

<br>

## Roadmap

- [x] One-click installer
- [ ] Tell speakers apart by name
- [ ] Search across all your past meetings
- [ ] Tray icon and a global shortcut to start recording
- [ ] Import audio files you already have

Got an idea? [Open an issue](https://github.com/SebastianV75/hushnote/issues).

<br>

## Help it reach more people

If Hushnote sounds useful to you or your team, a star on this repo is the best way to
help. And if you know someone who dreads taking meeting notes, send them this page.

<br>

## Built with

[Rune](https://github.com/anomalyco/rune) for the interface, and
[transcribe-cpp](https://crates.io/crates/transcribe-cpp), the same local speech engine
behind [Hex](https://github.com/anomalyco/hex).

## License

MIT. Free for personal and commercial use.
