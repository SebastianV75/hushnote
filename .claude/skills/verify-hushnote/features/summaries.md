# Summaries, review and Ask

Written by a local model through Ollama, or by Claude, Codex or OpenCode if the person picks one.

## Check it

- `cargo test --locked` covers the prompts, reading the answer and the errors.
- `scripts/verify.sh scenes summary review review-revealed ask notebook-review` shows the screens.
- In the throwaway home the summary server doesn't exist, so asking for a summary there shows the
  error a person without Ollama sees.

## Where the text goes

- `cargo test --locked` checks that nothing is sent before its destination is accepted
  (`nothing_is_sent_before_its_destination_is_accepted`), with fake `claude`, `codex` and `opencode`.
- `scripts/verify.sh scenes summaries-menu summaries-menu-host send-question send-question-provider
  send-question-host summary-waiting summary-waiting-host no-summary no-summary-cloud no-summary-host home-cloud home-host`
  shows the menu, the question and the texts with a service and with another computer.
- To use the app, run the built binary in a throwaway home with a folder of fake commands first in
  `PATH`. `verify.sh run` has the real `/usr/bin` in its `PATH`: don't accept a service there.

## With a real model

- Ollama: `HUSHNOTE_OLLAMA=http://127.0.0.1:11434/v1 cargo test --locked pull_makes_the_model_ready -- --ignored`
  downloads about 2.5 GB. Ask first.
- `cargo test --locked cli_summaries -- --ignored --nocapture` uses the person's Claude, Codex and
  OpenCode accounts. Ask first, and never send a real session.
