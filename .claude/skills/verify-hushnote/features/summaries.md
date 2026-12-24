# Summaries, review and Ask

Written by a local model through Ollama, or by Claude, Codex or OpenCode if the person picks one.

## Check it

- `cargo test --locked` covers the prompts, reading the answer and the errors.
- `scripts/verify.sh scenes summary review review-revealed ask notebook-review` shows the screens.
- In the throwaway home the summary server doesn't exist, so asking for a summary there shows the
  error a person without Ollama sees.

## With a real model

- Ollama: `HUSHNOTE_OLLAMA=http://127.0.0.1:11434/v1 cargo test --locked pull_makes_the_model_ready -- --ignored`
  downloads about 2.5 GB. Ask first.
- `cargo test --locked cli_summaries -- --ignored --nocapture` uses the person's Claude, Codex and
  OpenCode accounts. Ask first, and never send a real session.
- OpenCode needs no account. In the throwaway home, after `verify.sh app`, set `"summaries":"opencode"`
  in `$E/home/.config/hushnote/config.json` and ask for a summary with a script (see
  [`window.md`](window.md)). It sends the made-up session to OpenCode's free models, which have a
  limit per day. The transcript must not be left in `$E/home/.local/share/opencode`.
