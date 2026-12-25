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
was decided, who owes what, and what is still open. **By default, everything happens on your
own computer.** Your audio never leaves it. Your transcript, notes and summary stay there too,
unless you choose a cloud service to write the summary.

No account. No subscription. No analytics. [What goes online, exactly.](#what-goes-online)

<br>

## Your meetings are confidential. Your notes tool should be too.

Most AI note-takers send your audio to a server, process it somewhere you cannot see,
and send a summary back. Your client calls, hiring chats and roadmap arguments end up
on someone else's machine.

By default, Hushnote keeps all of it on yours. Once the models are downloaded it works with no network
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

**Recording from the keyboard.** With the window in front, Ctrl+R starts recording and Ctrl+R stops it. It
works while you type, and what you typed stays.

**English and Spanish.** It starts in your system's language if it is one of these two, and in Spanish if
not. To change it, click it in Home › **Set up** before the first download, or later under your notes
with the recording stopped. Each language downloads its own model once.

**Plain Markdown files.** Every meeting is one `.md` file in your Documents folder.
Open it in any editor, sync it with the tools you already use, keep it forever.

**Ordinary hardware.** Transcription runs on the processor, which needs AVX2: most Intel since
2013 and AMD since 2015. No dedicated graphics card needed.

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
| Your transcript is sent to a server | Yes | Only if you pick Claude, Codex or OpenCode, or point `llm_url` at another computer |
| Price | Monthly subscription | Free |
| Works offline | No | Yes |
| Account required | Yes | No |
| Where your notes live | Inside their app | Plain files you own |
| Source code | Closed | Open, MIT |

<br>

## What goes online

Hushnote has no server and no analytics. These are the connections it makes:

| When | Where | What is sent |
|---|---|---|
| You open the app, at most once a day (it tries again next time if it fails), or press **Check now** | `api.github.com` | A question: is there a new version? To turn it off: Home › Updates › **Check automatically** |
| You press **Update** | `github.com` and its download servers | Nothing of yours |
| You download a speech model, or press **New session** without one (740 MB), or download the voice detector alone (1.2 MB) | `huggingface.co` and its download servers | Nothing of yours |
| You open the app | The local LLM: Ollama on your own computer, or the computer in `llm_url` if you changed it | Two questions: which models are there, and does yours run on another server? They carry nothing of yours, and don't wait for your permission. The second is asked again before each text you send with Local |
| You download the summary model (2.5 GB) | Ollama's library, through Ollama | Nothing of yours |
| Summary, Review or Ask with **Local** (the default) | The local LLM: Ollama on your own computer. If you changed `llm_url`, the computer it names, once you allow it | The text listed below |
| Summary, Review or Ask with **Claude**, **Codex** or **OpenCode** | Anthropic, OpenAI or OpenCode, through that tool, which can make connections of its own | **The text listed below** |

As with any connection, those sites see your IP address. **Your audio is never sent anywhere.**

What the LLM gets, local or not:

- **Summary:** the transcript and your notes, then the finished summary to give it a title.
- **Review** (study questions, in Class mode): the summary, or the transcript if there is none,
  and your notes.
- **Ask:** your question, your latest questions and their answers, and everything in that session.
  If you ask about all the classes in a notebook, then instead of the whole session: the
  notebook's name and each class's title, date and summary (or your notes if it has no summary).

With **OpenCode**, Hushnote uses its free models, and OpenCode says some of them
[use what they receive to improve](https://opencode.ai/v2/docs/console/models/#free-models). Your
OpenCode settings and plugins are not used, and the text is not saved in its history. Old
OpenCode versions would save it, so before 1.3.4 Hushnote sends nothing and asks you to update.

If you set another model in `summary_cli_model`, in `~/.config/hushnote/config.json`, the text goes
to that model's provider instead, and Hushnote asks you again for each provider. A paid model needs
its key in an environment variable that Hushnote can see, such as `ANTHROPIC_API_KEY`. OpenCode 1
also uses the account you signed in to with it; OpenCode 2 can't, because it keeps the accounts
together with the history.

**Before the first time something goes to a service or to another computer, Hushnote asks you**
and says who gets it. If you don't allow it, nothing is sent. The answer is remembered for each one
(`accepted_destinations` in the settings file; take one out to be asked again. If
Hushnote is writing something at that moment, it stops and sends nothing more).

**The summary starts by itself when you stop recording**, with what the **Summary ·** button under
your notes shows. Press it to see where the text goes with each option, and to change it. If you
haven't allowed that place yet, the summary waits for your answer. If a conversation must stay in
the room, press that button before you press Stop, and check that **Local** is marked and says
"On this computer". If it says "Asks Ollama first where the model runs", Hushnote doesn't know yet.

**Cancel**, next to "Writing the summary…", stops it and leaves the session as it was. It works the
same for Review and Ask. What was already sent can't be taken back. If a service doesn't answer,
Hushnote gives up by itself and says why.

"Local" is only this computer: the address in `llm_url`, in `~/.config/hushnote/config.json`, is
`localhost` (also written `localhost.`), `127.x.x.x`, `0.0.0.0`, `::1` or `::`. If you change it to
another one, the app names that computer instead, and asks you before it sends anything there.
Models that Ollama runs on its own servers are asked about too: their name ends in `cloud`, or
Ollama says that they have a remote host, which a copy under another name still has. If Ollama
doesn't say it in time, nothing is sent. On another computer the question names both. Behind a
proxy that only lets `/v1` through, Hushnote can't tell whether a model runs on another server, so
a copy of a cloud model under another name isn't recognised.
If you use a proxy (`ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY`, the first one set in that order), what
is for this computer never goes through it. What is for another computer does, unless `NO_PROXY` has
that computer. If the address in `llm_url` starts with `http://`, the proxy can read the text, so
the app names the proxy together with the computer and asks you again, also when the proxy changes.
With `https://` the proxy sees which computer the text goes to, not the text, and the app doesn't
name it. SOCKS proxies aren't used: the text goes straight to the computer.

<br>

## Get started

Hushnote is an **early version** for **Linux**, with [Omarchy](https://omarchy.org) as
the main target. Expect rough edges and quick progress.

You need a 64-bit Intel or AMD computer and a recent Linux with PipeWire: Omarchy, Arch, Ubuntu
24.04, Debian 13, Fedora 40 or newer (glibc 2.39). Summaries also need
[Ollama](https://ollama.com); transcription works without it.

**Install (no compiling):** download the tarball from the
[latest release](https://github.com/SebastianV75/hushnote/releases/latest), then:

```bash
tar xzf hushnote-*-linux-x86_64.tar.gz
cd hushnote-*-linux-x86_64
./install.sh
```

It puts `hushnote` in `~/.local/bin` and adds it to your app launcher. The speech model
downloads from the app in one click (Home › Set up). To remove it: `./install.sh --uninstall`
(add `--purge` to also delete models and settings; it asks before deleting your meetings). More in [docs/install.md](docs/install.md).

**From source** (needs Rust, a C++ compiler, CMake, pkg-config and the libxkbcommon headers;
the first build takes several minutes):

```bash
git clone https://github.com/SebastianV75/hushnote
cd hushnote
scripts/install.sh
```

To update it, run `git pull` and then `scripts/install.sh` again: it always builds and installs the
version in the folder.

<br>

## Roadmap

- [x] One-click installer
- [ ] Tell speakers apart by name
- [x] Search across all your past meetings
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
