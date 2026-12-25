# Installing and uninstalling Hushnote

## Install

Linux x86-64 with glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40, an up-to-date Arch or
Omarchy), PipeWire, and a CPU with AVX2 (most Intel since 2013 and AMD since 2015).

```sh
curl -LO https://github.com/SebastianV75/hushnote/releases/download/v0.3.1/hushnote-0.3.1-linux-x86_64.tar.gz
tar xzf hushnote-0.3.1-linux-x86_64.tar.gz
cd hushnote-0.3.1-linux-x86_64 && ./install.sh
```

Open **Hushnote** from the launcher (Super + Space on Omarchy) or run `hushnote`. On first run,
download the speech model from Home › Set up. If it is already open, opening it again brings its
window to you.

From a clone of the repository, `scripts/install.sh` does the same with the code in the folder. It
always builds with Cargo first (a release build, with the versions in `Cargo.lock`), which takes
several minutes the first time and little when nothing changed. It installs the binary from wherever
Cargo leaves it, so `build.target-dir` and `CARGO_TARGET_DIR` work. If the build fails, nothing is
installed. Cargo goes by the dates of the files: if you copied the code over with its old dates
(`cp -a`, `rsync -t`), run `touch src/main.rs` before `scripts/install.sh`, or it may install the
previous build.

If the new files can't be written in full (a full disk, for example), nothing is installed and the
app you had stays as it was.

## Update

When it opens, Hushnote looks for a new release on GitHub, at most once a day (turn it off in
Home › Updates). When
there is one, the sidebar shows **Update**: it downloads the release, checks its sha256, and replaces `~/.local/bin/hushnote`; press **Restart** to run it. It
waits while you record or a summary is being written. A copy that isn't installed (a build in
`target/`, or a folder you can't write to) shows a link to the releases page instead. You can
always update by hand by running the new release's `install.sh`, or, in a clone, `git pull` and then
`scripts/install.sh`.

## What gets installed, and where

| What | Where | Removed by |
|---|---|---|
| The app | `~/.local/bin/hushnote` | `--uninstall` |
| Launcher entry and icon | `~/.local/share/applications/hushnote.desktop`, `~/.local/share/icons/hicolor/256x256/apps/hushnote.png` | `--uninstall` |
| Speech models (Parakeet, ~740 MB per language; Silero VAD, 1 MB) | `~/.local/share/hushnote/` | `--uninstall --purge` |
| Settings | `~/.config/hushnote/` | `--uninstall --purge` |
| Your meetings (Markdown) | `~/Documents/Hushnote/` (or the `notes_dir` in the settings) | `--uninstall --purge`, only if you say yes: just the session files; other files and `exports/` stay |
| Sessions that could not be saved in the notes folder, because it was moved or its disk was disconnected | `~/.local/share/hushnote/unsaved/`, until the folder is back with Hushnote still open, or until you press "Add to notes" in the sidebar | stays, and `--purge` then keeps all of `~/.local/share/hushnote/` |
| What you export | `exports/` in the notes folder: a session in the folder of its subject (`exports/Calculus/`), a notebook or a session without a subject in `exports/` itself | stays |
| Summary model in Ollama (if downloaded), 2.5 GB | Ollama's store | `--uninstall --purge`, only if you say yes |
| Ollama itself (if you installed it for Hushnote) | system package | `sudo pacman -Rns ollama` |

To keep your meetings in another folder, change `notes_dir` in `~/.config/hushnote/config.json` and
open Hushnote again: until then it uses the folder shown at the bottom of the window. The meetings
you already have are not moved; close Hushnote and move them yourself.

## Uninstall

Remove the app and keep your meetings, models and settings (to reinstall later):

```sh
./install.sh --uninstall
```

## Uninstall completely

Remove the app, the speech models and the settings. It asks before deleting your meetings and
before removing the summary model from Ollama:

```sh
./install.sh --uninstall --purge
```

Run it from the folder you installed from, or from `scripts/` in a clone. If you no longer have
either, download the release again, or remove everything by hand:

```sh
rm -f ~/.local/bin/hushnote \
      ~/.local/share/applications/hushnote.desktop \
      ~/.local/share/icons/hicolor/256x256/apps/hushnote.png
rm -rf ~/.local/share/hushnote ~/.config/hushnote
rm -rf ~/Documents/Hushnote                        # meetings: only if nothing else is in there
ollama rm qwen3:4b-instruct-2507-q4_K_M            # the summary model, if you downloaded it
sudo systemctl disable --now ollama && sudo pacman -Rns ollama   # Ollama, if only Hushnote used it
```

Hushnote doesn't install anything else: no system packages, services or files outside your home.
