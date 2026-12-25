//! One-click setup of the local summary model through Ollama's own API: whether the server is
//! up and has the model (`/api/tags`), where it runs (`/api/show`), and pulling it with progress (`/api/pull`).

use crate::destination;
use std::io::{BufRead, BufReader};
use std::time::Duration;

/// The default summary model: Qwen3 4B Instruct 2507 (~2.5 GB), the smallest that writes
/// reliable notes and task lists in Spanish and English. The instruct build answers right away;
/// plain `qwen3:4b` is now the thinking build, which reasons for minutes on a CPU first.
pub const DEFAULT_MODEL: &str = "qwen3:4b-instruct-2507-q4_K_M";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// No server answered at the configured URL.
    NotRunning,
    /// The server is up but doesn't have the model.
    Missing,
    Ready,
}

/// What [`look`] learned from the server.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// The server answered (or couldn't be reached): its state, and whether the model runs on
    /// another server.
    Known(State, bool),
    /// The server accepted the connection but didn't answer in time (likely busy).
    TimedOut,
}

/// `http://localhost:11434/v1` → `http://localhost:11434`.
pub(crate) fn base(llm_url: &str) -> String {
    llm_url.trim_end_matches('/').trim_end_matches("/v1").to_string()
}

/// Whether `e` is a timeout after connecting (the server is slow or busy, not unreachable).
pub(crate) fn is_busy_timeout(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::Timeout(t) if !matches!(t, ureq::Timeout::Resolve | ureq::Timeout::Connect))
}

/// `qwen3` means `qwen3:latest`. Capitals don't count, for Ollama either.
fn same_model(a: &str, b: &str) -> bool {
    let full = |s: &str| if s.contains(':') { s.to_lowercase() } else { format!("{}:latest", s.to_lowercase()) };
    full(a) == full(b)
}

#[cfg(test)]
pub fn check(llm_url: &str, model: &str) -> State {
    match look(llm_url, model) {
        Look::Known(state, _) => state,
        Look::TimedOut => State::NotRunning,
    }
}

/// Whether the server is up and has the model, and whether the model runs on another server.
/// A timeout after connecting is returned as [`Look::TimedOut`] so a busy refresh doesn't flip
/// a ready state back to "Needs Ollama".
pub fn look(llm_url: &str, model: &str) -> Look {
    look_within(llm_url, model, Duration::from_secs(3), Duration::from_secs(10))
}

fn look_within(llm_url: &str, model: &str, tags_limit: Duration, show_limit: Duration) -> Look {
    let url = format!("{}/api/tags", base(llm_url));
    let response = match agent(&url, tags_limit).get(&url).call() {
        Ok(response) => response,
        Err(e) if is_busy_timeout(&e) => return Look::TimedOut,
        Err(_) => return Look::Known(State::NotRunning, false),
    };
    if !response.status().is_success() {
        return Look::Known(State::NotRunning, false);
    }
    let state = match response.into_body().read_json::<serde_json::Value>() {
        Ok(json) => {
            let has = json["models"].as_array().is_some_and(|ms| {
                ms.iter().any(|m| m["name"].as_str().or(m["model"].as_str()).is_some_and(|n| same_model(n, model)))
            });
            if has { State::Ready } else { State::Missing }
        }
        Err(e) if is_busy_timeout(&e) => return Look::TimedOut,
        // Something answers, but not Ollama (llama-server, LM Studio): trust the config.
        Err(_) => State::Ready,
    };
    if destination::named_as_cloud(model) {
        return Look::Known(state, true);
    }
    match runs_elsewhere(&agent(&url, show_limit), llm_url, model) {
        Ok(elsewhere) => Look::Known(state, elsewhere),
        Err(Unsure::NoAnswer(e)) if is_busy_timeout(&e) => Look::TimedOut,
        Err(_) => Look::Known(State::NotRunning, false),
    }
}

/// For the questions about models. They carry nothing of the person's, but still go only to the
/// server in the settings, not to one it points to.
pub fn agent(url: &str, limit: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(destination::proxy(url))
        .timeout_resolve(Some(limit.min(Duration::from_secs(10))))
        .timeout_connect(Some(limit.min(Duration::from_secs(10))))
        .timeout_global(Some(limit))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// Why it isn't known where a model runs.
pub enum Unsure {
    /// The question didn't get an answer.
    NoAnswer(ureq::Error),
    /// It got one that doesn't say it.
    Unclear(String),
}

/// Whether Ollama runs this model on another server. A copy of a cloud model keeps
/// `remote_model` and `remote_host` under any name. Asking about the one model lets Ollama read
/// the name its own way: capitals, `library/` and a missing `:latest` are all the same to it.
pub fn runs_elsewhere(agent: &ureq::Agent, llm_url: &str, model: &str) -> Result<bool, Unsure> {
    let url = format!("{}/api/show", base(llm_url));
    let response = agent.post(&url).send_json(serde_json::json!({ "model": model })).map_err(Unsure::NoAnswer)?;
    let status = response.status();
    if status.is_client_error() && !matches!(status.as_u16(), 408 | 429) {
        return Ok(false); // not Ollama, or a model it doesn't have
    }
    if !status.is_success() {
        return Err(Unsure::Unclear(status.to_string()));
    }
    let text = response.into_body().read_to_string().map_err(Unsure::NoAnswer)?;
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(json) => Ok(["remote_model", "remote_host"].iter().any(|key| json[key].as_str().is_some_and(|s| !s.is_empty()))),
        Err(e) if e.is_eof() && !text.trim().is_empty() => Err(Unsure::Unclear("the answer was cut short".into())),
        Err(_) => Ok(false), // not Ollama
    }
}

/// Pulls `model`; `progress` gets the bytes so far and the total of the layer being fetched.
pub fn pull(llm_url: &str, model: &str, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let url = format!("{}/api/pull", base(llm_url));
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(destination::proxy(&url)).max_redirects(0).build().into();
    let response = agent
        .post(&url)
        .send_json(serde_json::json!({ "model": model, "stream": true }))
        .map_err(|e| format!("Couldn't reach Ollama: {e}"))?;
    let reader = BufReader::new(response.into_body().into_with_config().limit(u64::MAX).reader());
    for line in reader.lines() {
        let line = line.map_err(|e| format!("Download interrupted ({e}). Try again to resume it."))?;
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        if let Some(e) = json["error"].as_str() {
            return Err(format!("Ollama: {e}"));
        }
        if let (Some(done), Some(total)) = (json["completed"].as_u64(), json["total"].as_u64()) {
            progress(done, total);
        }
        if json["status"].as_str() == Some("success") {
            return Ok(());
        }
    }
    Err("Ollama stopped before the model was ready.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_names() {
        assert_eq!(base("http://localhost:11434/v1"), "http://localhost:11434");
        assert_eq!(base("http://localhost:11434/v1/"), "http://localhost:11434");
        assert!(same_model("qwen3:4b", "qwen3:4b"));
        assert!(same_model("llama3.2", "llama3.2:latest") && same_model("Llama3.2", "llama3.2"));
        assert!(!same_model("qwen3:8b", "qwen3:4b"));
    }

    #[test]
    fn nothing_listening_is_not_running() {
        assert_eq!(check("http://127.0.0.1:9/v1", "qwen3:4b"), State::NotRunning);
    }

    /// Answers `/api/tags` with `my-notes` and `/api/show` with `show`.
    fn fake(show: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                let mut request = BufReader::new(socket.try_clone().unwrap());
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                request.read_line(&mut first).unwrap();
                while request.read_line(&mut line).unwrap() > 2 {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                std::io::Read::read_exact(&mut request, &mut vec![0; length]).unwrap();
                let reply = if first.contains("/api/tags") { "200 OK\r\nConnection: close\r\n\r\n{\"models\":[{\"name\":\"my-notes:latest\"}]}" } else { show };
                let _ = std::io::Write::write_all(&mut socket, format!("HTTP/1.1 {reply}").as_bytes());
            }
        });
        url
    }

    #[test]
    fn a_server_says_whether_the_model_runs_elsewhere_or_it_is_not_known() {
        for (show, state, elsewhere) in [
            ("200 OK\r\nConnection: close\r\n\r\n{\"remote_host\":\"https://ollama.com\"}", State::Ready, true),
            ("200 OK\r\nConnection: close\r\n\r\n{\"remote_model\":\"gpt-oss:120b\"}", State::Ready, true),
            ("200 OK\r\nConnection: close\r\n\r\n{\"details\":{}}", State::Ready, false),
            ("404 Not Found\r\nConnection: close\r\n\r\n", State::Ready, false),
            ("500 Oops\r\nConnection: close\r\n\r\n", State::NotRunning, false),
            ("302 Found\r\nLocation: http://127.0.0.1:9/\r\nConnection: close\r\n\r\n", State::NotRunning, false),
            ("200 OK\r\nConnection: close\r\n\r\n{\"details\":{", State::NotRunning, false),
            ("200 OK\r\nContent-Length: 90\r\nConnection: close\r\n\r\n{\"details\":{", State::NotRunning, false),
        ] {
            assert_eq!(look(&fake(show), "My-Notes"), Look::Known(state, elsewhere), "{show}");
        }
    }

    #[test]
    fn a_slow_server_times_out_distinctly_from_not_running() {
        // Hold `/api/tags` open without answering until dropped.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_tags = format!("http://{}/v1", listener.local_addr().unwrap());
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let Ok((_socket, _)) = listener.accept() else { return };
            let _ = done_rx.recv();
        });
        assert_eq!(look_within(&slow_tags, "my-notes", Duration::from_millis(150), Duration::from_millis(150)), Look::TimedOut);
        drop(done_tx);

        // Answer `/api/tags`, then hold `/api/show` open until dropped.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_show = format!("http://{}/v1", listener.local_addr().unwrap());
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let Ok((mut tags, _)) = listener.accept() else { return };
            let mut request = BufReader::new(tags.try_clone().unwrap());
            let mut line = String::new();
            while request.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let _ = std::io::Write::write_all(&mut tags, b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"models\":[{\"name\":\"my-notes:latest\"}]}");
            let Ok((_show, _)) = listener.accept() else { return };
            let _ = done_rx.recv();
        });
        assert_eq!(look_within(&slow_show, "my-notes", Duration::from_secs(2), Duration::from_millis(150)), Look::TimedOut);
        drop(done_tx);

        // Connection refused is NotRunning, never TimedOut.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = format!("http://{}/v1", closed.local_addr().unwrap());
        drop(closed);
        assert_eq!(look_within(&refused, "my-notes", Duration::from_secs(2), Duration::from_secs(2)), Look::Known(State::NotRunning, false));
    }

    /// Against a server speaking Ollama's API (`HUSHNOTE_OLLAMA`, e.g. http://127.0.0.1:11434/v1):
    /// missing → pull with progress → ready, and a pull error comes back as an error.
    #[test]
    #[ignore = "needs an Ollama server"]
    fn pull_makes_the_model_ready() {
        let url = std::env::var("HUSHNOTE_OLLAMA").expect("HUSHNOTE_OLLAMA");
        assert_eq!(check(&url, "qwen3:4b"), State::Missing);
        let mut seen = Vec::new();
        pull(&url, "qwen3:4b", |done, total| seen.push((done, total))).unwrap();
        assert!(seen.len() >= 2 && seen.last().unwrap().0 == seen.last().unwrap().1);
        assert_eq!(check(&url, "qwen3:4b"), State::Ready);
        assert!(pull(&url, "nope:1b", |_, _| {}).unwrap_err().contains("does not exist"));
    }
}
