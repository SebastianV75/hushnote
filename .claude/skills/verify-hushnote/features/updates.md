# Updates and install

Once a day the app asks GitHub for the latest release, and replaces `~/.local/bin/hushnote` when the
person accepts.

## Check it

- `cargo test --locked update` covers versions, the checksum and replacing the program.
- `scripts/verify.sh scenes update updating updated update-failed update-busy update-manual` shows
  every state.
- `cargo test --locked --test install` runs `scripts/install.sh` in a throwaway home, from the source
  (with a tiny project in place of the app) and from the release tarball.
- `published_release_installs_over_an_older_binary` downloads a real release; the comment above it in
  `src/update.rs` says how. It needs the network.

Don't run `scripts/install.sh` with the person's home: it installs over their copy, and
`--uninstall --purge` deletes models and settings. Set `HOME` to a throwaway folder
and unset the `XDG_*` variables.
The release workflow publishes for everyone; it is never a test.
