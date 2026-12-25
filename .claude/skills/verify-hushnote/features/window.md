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
  before the next edit. `app` uses this to rename the notes folder between two edits, and then
  opens it again to add the copy kept in `$E/home/.local/share/hushnote/unsaved/` to the notes.

The throwaway home already has settings. To see a first run, as `app` does with the system in English,
delete `$E/home/.config/hushnote/config.json`. `verify.sh run` passes no `LANG`, so it starts in Spanish, and
the update check is on: keep it off the network with `unshare -rn`.

`app` also looks at Home with the speech model and no voice detector. The model there is an empty file
of the right size (`truncate -s`), which is all Home checks; it can't transcribe.

## Look at it

`scenes` draws made-up data, in 1280x840 and in 860x560, the smallest window. Check that nothing is
cut or on top of something else. A change you can see gets before and after pictures.

## A real window

`scripts/verify.sh window` starts a private sway without a screen, opens Hushnote in the throwaway
home and checks what `--snap` and `--script` cannot: the window and its focus, a second launch
(also while the window already has the focus), bringing it back from another workspace, a click,
Ctrl+R, and closing. Never do this on the person's desktop.

It needs `sway`. With a DRM render node it uses `gles2`; without one it tries software Vulkan
(lavapipe). `WLR_RENDERER=pixman` is only for sway itself: Hushnote finds no GPU adapter there and
does not open. Socket paths stay under 108 letters. Debug builds print `first frame took` when
launch is slow; the command waits for that line, or for the window if launch was fast enough that
Rune stayed quiet. A virtual pointer and a virtual keyboard stay up for the run, so `swaymsg` can
click and the window can take the focus. Hushnote's window has no `app_id`: it is found by the
name `Hushnote`.

Click-driven recording needs the speech model in the throwaway home (the command copies it from
`~/.local/share/hushnote/models` when it is there) and uses a stand-in for `pw-record`. Without
the model it still clicks Search, and says that recording was not checked.

With the model it also holds Ctrl+R down to start and to stop, from Home and from a transcript, and
reads the session file each time. `scripts/window-input.py` sends the keys: a line `ctrl+r SECONDS`
in its input. It needs no other program.

## Not covered

Scenes and scripts have no real window. The clipboard, the file manager and notifications need a
desktop session. Say it was not checked, or do it by hand in a throwaway home. Don't click
`Open file` or `Open folder` from a script.
