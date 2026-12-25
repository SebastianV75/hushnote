# Recording and transcription

Record captures the microphone ("You") and the system audio ("Them") with `pw-record`, cuts them
into phrases, transcribes them and saves the session when it ends.

## Check it

- `cargo test --locked` covers cutting phrases, saving, ending on a signal in the middle of a
  recording, and closing while the speech model is still loading. Start there, and add the test
  for what you changed.
- `scripts/verify.sh scenes recording recording-muted recording-muted-empty transcript transcript-incomplete` shows the
  screens with made-up data. `scripts/verify.sh run --capsule --snap capsule.png` draws the capsule;
  add `--scene muted` for the one with the microphone muted.
- `scripts/verify.sh app` checks that the command line says what is wrong when the file or the
  speech model is missing.

## With the speech model

`scripts/verify.sh doctor` says if it is installed. It is a 740 MB download: ask before fetching it.

```bash
hushnote_models=~/.local/share/hushnote/models
E=~/.cache/agent-scratch/hushnote-verify-${VERIFY_TASK:-$(basename "$PWD")}
mkdir -p $E/home/.local/share/hushnote && ln -sfn $hushnote_models $E/home/.local/share/hushnote/models
scripts/verify.sh run transcribe clip.wav
```

`e2e_record_stop_and_save` in `src/ui.rs` records from a stand-in for `pw-record`; the comment above
it says how to run it.

## Not covered

A real microphone, the audio of a real call, and the capsule showing when the window loses the focus
and hiding when it comes back. Script time is virtual, so a script can't drive a recording.
`scripts/verify.sh window` can click New session and Stop when the speech model is installed.
Say what was not checked.

Signals are only handled when the app opens a real window: `kill` on a `--snap` or `--script` run
proves nothing.
