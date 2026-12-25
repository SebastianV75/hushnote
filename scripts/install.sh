#!/usr/bin/env bash
# Installs Hushnote for this user: the binary in ~/.local/bin and an entry in the app launcher
# (Walker on Omarchy, or any launcher that reads ~/.local/share/applications).
#
# From the release tarball:   ./install.sh
# From the repository:        scripts/install.sh   (builds what is in the folder first)
# Remove the app:             ./install.sh --uninstall
# Remove everything:          ./install.sh --uninstall --purge   (see docs/install.md)
#
# The speech model downloads from the app in one click (Home › Set up).
set -euo pipefail
unset CDPATH # with it, cd can print the folder it goes to
here="$(cd "$(dirname "$0")" && pwd)"
bin_dir="${XDG_BIN_HOME:-$HOME/.local/bin}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
desktop="$data/applications/hushnote.desktop"
icon="$data/icons/hicolor/256x256/apps/hushnote.png"

config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/hushnote"
app_data="$data/hushnote"

if [[ " $* " == *" --uninstall "* ]]; then
    # The meetings folder, from the settings (it may have been moved).
    notes=""
    if [[ -f "$config_dir/config.json" ]]; then
        notes=$(sed -n 's/^ *"notes_dir": *"\(.*\)",\{0,1\}$/\1/p' "$config_dir/config.json" | head -1)
    fi
    if [[ -z "$notes" ]]; then
        docs=$(command -v xdg-user-dir >/dev/null && xdg-user-dir DOCUMENTS || echo "$HOME/Documents")
        notes="$docs/Hushnote"
    fi

    rm -f "$bin_dir/hushnote" "$desktop" "$icon"
    command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" >/dev/null 2>&1 || true
    echo "Removed the app."

    if [[ " $* " != *" --purge "* ]]; then
        echo "Kept your meetings ($notes), the speech models ($app_data) and settings ($config_dir)."
        echo "Run with --uninstall --purge to remove those too."
        exit 0
    fi

    # A meetings folder inside either one would go with it: then they are left alone.
    notes_real=$(realpath -m -- "$notes")
    for dir in "$app_data" "$config_dir"; do
        if [[ "$notes_real/" == "$(realpath -m -- "$dir")/"* ]]; then
            echo "Kept $dir: your meetings folder is inside it."
        # Whatever the settings say (they may have been edited by hand), never with sessions in it.
        elif grep -rqsE --include='*.md' '^<!-- hushnote:[a-z]+ -->' -- "$dir"; then
            echo "Kept $dir: there are meetings in it."
        else
            rm -rf "$dir"
            echo "Removed $dir."
        fi
    done

    # The folder may be an Obsidian vault, ~/Documents or even ~: only the sessions Hushnote
    # wrote (front matter and a section marker) are deleted, never the folder as a whole.
    if [[ "$notes" == /* && -d "$notes" ]]; then
        sessions=()
        while IFS= read -r -d '' file; do
            if [[ "$(head -n 1 -- "$file" | tr -d '\r')" == "---" ]] && grep -qE '^<!-- hushnote:[a-z]+ -->' -- "$file"; then
                sessions+=("$file")
            fi
        done < <(find -H "$notes" -mindepth 1 -name '.*' -prune -o -type f -name '*.md' -print0 2>/dev/null)
        count=${#sessions[@]}
        if (( count > 0 )); then
            printf '  %s\n' "${sessions[@]}"
            read -r -p "Delete these $count meeting(s) in $notes? This can't be undone. [y/N] " answer || answer=""
            if [[ "$answer" =~ ^[yY] ]]; then
                rm -f -- "${sessions[@]}"
                # Folders left empty go too; rmdir refuses any that still holds something.
                for file in "${sessions[@]}"; do
                    dir=$(dirname -- "$file")
                    while [[ "$dir" == "${notes%/}"/* ]] && rmdir -- "$dir" 2>/dev/null; do
                        dir=$(dirname -- "$dir")
                    done
                done
                rmdir -- "$notes" 2>/dev/null || true
                echo "Deleted $count meeting(s)."
            else
                echo "Kept the meetings."
            fi
        fi
        if [[ -d "$notes" ]]; then
            echo "$notes is still there with whatever else it holds (other files, exports)."
        fi
    fi

    if command -v ollama >/dev/null && ollama list 2>/dev/null | grep -q '^qwen3:4b-instruct-2507'; then
        read -r -p "Remove the summary model from Ollama (qwen3:4b-instruct-2507, 2.5 GB)? [y/N] " answer
        if [[ "$answer" =~ ^[yY] ]]; then
            ollama rm qwen3:4b-instruct-2507-q4_K_M >/dev/null && echo "Removed the summary model."
        fi
    fi
    echo "Done. Ollama itself, if you installed it for Hushnote, is removed with: sudo pacman -Rns ollama"
    exit 0
fi

if [[ -x "$here/hushnote" ]]; then
    binary="$here/hushnote"
    logo="$here/hushnote.png"
else
    root="$(cd "$here/.." && pwd)"
    # Always through Cargo, which does nothing when the last build is up to date: a binary that is
    # already there may be from before a `git pull`. The folder goes into the build's identity
    # because clones can share a target folder, and Cargo would take another one's build for this.
    echo "Building Hushnote (the first time takes several minutes)…"
    if ! build=$(cd "$root" && cargo rustc --release --locked --bin hushnote \
        --message-format=json-render-diagnostics -- -C "metadata=$root"); then
        echo "The build failed: nothing was installed." >&2
        exit 1
    fi
    # Cargo says where it left the binary, which depends on the person's Cargo settings. The path
    # comes as a JSON string, with \" and \\ for quotes and backslashes.
    binary=$(sed -nE 's/.*"executable":"(([^"\\]|\\.)*)".*/\1/p' <<< "$build" | tail -n 1 | sed -E 's/\\(["\\])/\1/g')
    if [[ ! -x "$binary" ]]; then
        echo "Cargo finished but didn't say where the binary is: nothing was installed." >&2
        exit 1
    fi
    logo="$root/assets/logo.png"
fi

# Everything is written in full next to where it goes, and only then takes the place of what was
# there: a copy cut short (a full disk) leaves the app as it was, open or not. If this script is
# killed, the name lets the app's next update remove the copy of the program (src/update.rs).
copy=".hushnote-update-$$-install"
new_binary="$bin_dir/$copy"
new_icon="$(dirname "$icon")/$copy"
new_desktop="$(dirname "$desktop")/$copy"
trap 'rm -f "$new_binary" "$new_icon" "$new_desktop"' EXIT

not_installed() {
    echo "Couldn't write the new files (is the disk full?): nothing was installed." >&2
    exit 1
}

install -Dm755 "$binary" "$new_binary" || not_installed
if [[ -f "$logo" ]]; then
    install -Dm644 "$logo" "$new_icon" || not_installed
fi
mkdir -p "$(dirname "$desktop")" || not_installed
cat > "$new_desktop" <<DESKTOP || not_installed
[Desktop Entry]
Type=Application
Name=Hushnote
Comment=Meeting notes, transcribed on your machine
Exec=$bin_dir/hushnote
Icon=hushnote
Terminal=false
StartupNotify=true
Categories=Office;AudioVideo;
Keywords=meeting;notes;transcribe;transcript;
DESKTOP
# Some disks only say they are full here.
sync "$new_binary" "$new_desktop" || not_installed

mv -fT "$new_binary" "$bin_dir/hushnote" || not_installed
if [[ -f "$new_icon" ]]; then
    mv -fT "$new_icon" "$icon"
fi
mv -fT "$new_desktop" "$desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" >/dev/null 2>&1 || true

echo "Installed: $bin_dir/hushnote"
echo "Open it from the launcher (Super + Space on Omarchy) or run: hushnote"
case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "Note: $bin_dir is not on your PATH." ;; esac
command -v pw-record >/dev/null || echo "Note: pw-record not found; install pipewire to record."
