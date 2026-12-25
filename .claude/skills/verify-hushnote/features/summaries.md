# Summaries, review and Ask

Written by a local model through Ollama, or by Claude, Codex or OpenCode if the person picks one.

## Check it

- `cargo test --locked` covers the prompts, reading the answer and the errors.
- `scripts/verify.sh scenes summary review review-revealed ask ask-clear notebook-review` shows the screens.
- In the throwaway home the summary server doesn't exist, so asking for a summary there shows the
  error a person without Ollama sees.

## Cancel, and a service that hangs

- `cargo test --locked` checks, with fake commands and servers, that Cancel and closing leave the
  file as it was and no process behind (`canceling_leaves_the_session_as_it_was`, `run::tests`).
- `scripts/verify.sh scenes summary-writing summary-canceling summary-failed summary-rewrite-failed
  asking reviewing` shows Cancel and the errors.
- In the app, with a fake `claude` first in `PATH` that runs `sleep 600`: click `resummarize`, then
  `cancel-summary`. The old summary is still there and `pgrep -f "[s]leep 600"` finds nothing.

## Where the text goes

- `cargo test --locked` checks that nothing is sent before its destination is accepted
  (`nothing_is_sent_before_its_destination_is_accepted`), with fake `claude`, `codex` and `opencode`.
- `scripts/verify.sh scenes summaries-menu summaries-menu-host send-question send-question-provider
  send-question-host send-question-waiting summary-waiting summary-waiting-host
  summary-waiting-unsaved summary-waiting-writing no-summary no-summary-cloud no-summary-host home-cloud home-host
  summaries-menu-proxy send-question-proxy summary-waiting-proxy home-proxy`
  shows the menu, the question and the texts with a service, with another computer, and with a proxy
  on the way to it. Outside `verify.sh` the `-proxy` scenes look like the `-host` ones: the script
  sets `HTTP_PROXY` for them.
- To use the app, run the built binary in a throwaway home with a folder of fake commands first in
  `PATH`. `verify.sh run` has the real `/usr/bin` in its `PATH`: don't accept a service there.

## With a real model

- Ollama: `HUSHNOTE_OLLAMA=http://127.0.0.1:11434/v1 cargo test --locked pull_makes_the_model_ready -- --ignored`
  downloads about 2.5 GB. Ask first.
- `cargo test --locked cli_summaries -- --ignored --nocapture` uses the person's Claude, Codex and
  OpenCode accounts. Ask first, and never send a real session.
- OpenCode needs no account. In the throwaway home, after `verify.sh app`, set `"summaries":"opencode"`
  in `$E/home/.config/hushnote/config.json` and click `summarize` and then `send-yes` with a script
  (see [`window.md`](window.md)): the first click only opens the question, and nothing is sent
  until it is accepted. Run it with `--realtime --at 100` so the app waits for the answer: the summary
  is saved first, and its title, a second request, comes later. It sends the made-up session to
  OpenCode's free models, which have a limit per day. The transcript must not be left in
  `$E/home/.local/share/opencode`.
