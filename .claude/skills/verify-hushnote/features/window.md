# Window

The sidebar (Home, Search, New session, New notebook and the sessions), and the panel with
Transcript, Summary, Review and Ask.

## Drive it

`scripts/verify.sh app` does one pass and leaves, for each step, a picture and the list of elements
in `<evidence>/app/`. To try something else, write a script and play it:

```bash
E=~/.cache/agent-scratch/hushnote-verify-${VERIFY_TASK:-$(basename "$PWD")}
cat > $E/try.json <<'J'
[{"t":0.3,"type":"click","key":"nav-search"},
 {"t":0.6,"type":"type","text":"budget"},
 {"t":2,"type":"key","name":"Enter"},
 {"t":3,"type":"click","key":"view-summary"}]
J
scripts/verify.sh run --script $E/try.json --at 4 --scale 1 --snap $E/try.png --tree $E/try.json.tree
```

- `t` is in seconds and the time is virtual, so it takes under a second. `--at` is when the picture
  is taken: leave about a second after the last step.
- `key` is the element's key in `src/ui.rs`. `try.json.tree` lists the ones on screen, with their
  text. A key that isn't there stops the run with `no element with key`.
- Keys are named `Enter`, `Escape`, `Up`, `Down`, `End`, `Tab`; add `"cmd":true` for Ctrl. Other
  steps: `paste`, `scroll`, `drag`, `double-click`.
- In the tree, `focused` marks the control that has the keyboard focus, and `focusVisible` says if
  it gets a focus ring. `scripts/verify.sh focus SCENE...` presses Tab through a scene and prints that
  control at each stop. In `app_flow`, `focuses NAME KEY` checks it.
- Edits are really saved, in `$E/home/notes/`. Read the file: the picture alone doesn't show that.
  `app` starts again from a fresh home.
- To change the disk while the app is open, `drive` in `scripts/verify.sh` takes
  `--when-saved TEXT --then COMMAND`. The run is held to the wall clock. Once TEXT is in the
  session file, COMMAND runs in that shell (`PERSON`, `SESSION`, `EVIDENCE` are set), then the
  app is waited for. Leave two seconds after the first edit for the autosave, and a few more
  before the next edit. `app` uses this to rename the notes folder between two edits.

The throwaway home already has settings. To see a first run, as `app` does with the system in English,
delete `$E/home/.config/hushnote/config.json`. `verify.sh run` passes no `LANG`, so it starts in Spanish, and
the update check is on: keep it off the network with `unshare -rn`.

## Look at it

`scenes` draws made-up data, in 1280x840 and in 860x560, the smallest window. Check that nothing is
cut or on top of something else. A change you can see gets before and after pictures.

## Opening it again

A second launch with the same home and settings shows the open window and ends. Pictures and scripts
skip that, so they work with Hushnote open and prove nothing about it. To see it, open it twice in a
compositor without a screen, never on the person's desktop:

```bash
E=~/.cache/agent-scratch/hushnote-verify-${VERIFY_TASK:-$(basename "$PWD")}
scripts/verify.sh scenes home          # builds, and leaves the binary in $E/bin
R=$(mktemp -d)                         # short: socket paths have a limit of 107 letters
cat > $E/twice.sh <<S
$E/bin/hushnote & sleep 3
$E/bin/hushnote; echo "second launch: exit \$?"    # at once, exit 0
sleep 1                                            # the window is made again
swaymsg -t get_tree | grep -c '"name": "Hushnote"'    # 1 window
swaymsg exit
S
echo "exec sh $E/twice.sh > $E/twice.log 2>&1" > $E/sway.conf
env -i PATH=/usr/bin:/bin HOME=$E/home XDG_RUNTIME_DIR=$R WLR_BACKENDS=headless \
  WLR_LIBINPUT_NO_DEVICES=1 sway -c $E/sway.conf
cat $E/twice.log
```

## Not covered

Scenes and scripts have no real window: moving it, the clipboard, the file manager and
notifications need a desktop session. Say it was not checked, or do it by hand in a throwaway home.
Don't click `Open file` or `Open folder` from a script.
