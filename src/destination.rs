//! Where the text of a summary goes: this computer, a company, or another computer. The window
//! names it, and `Llm::answer`, which everything that is sent goes through, sends nothing to one
//! the person hasn't accepted.

use crate::config::{Config, Summaries};
use std::net::{Ipv4Addr, Ipv6Addr};
use ureq::http::Uri;

#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    /// How the settings remember that it was accepted. `None` is this computer.
    key: Option<String>,
    /// Who gets the text: "Anthropic", "gpu-box.lan".
    name: String,
}

impl Destination {
    pub fn of(provider: Summaries, config: &Config) -> Destination {
        Destination::new(provider, &config.llm_url, &config.llm_model, &config.summary_cli_model)
    }

    /// The same, when Ollama has already said whether this model runs on another server.
    pub fn of_cloud(provider: Summaries, config: &Config, runs_elsewhere: bool) -> Destination {
        Destination::knowing_cloud(provider, &config.llm_url, &config.llm_model, &config.summary_cli_model, runs_elsewhere)
    }

    pub fn new(provider: Summaries, url: &str, model: &str, cli_model: &str) -> Destination {
        Destination::knowing_cloud(provider, url, model, cli_model, false)
    }

    /// `runs_elsewhere` is what `/api/tags` said: a copy of a cloud model keeps that mark even
    /// when its name does not end in `cloud`. The name is still enough on its own.
    pub fn knowing_cloud(provider: Summaries, url: &str, model: &str, cli_model: &str, runs_elsewhere: bool) -> Destination {
        let to = |key: &str, name: &str| Destination { key: Some(key.into()), name: name.into() };
        // Ollama runs "gpt-oss:120b-cloud" on its own servers, through the one in `url`.
        let in_the_cloud = named_as_cloud(model) || runs_elsewhere;
        match provider {
            Summaries::Claude => to("claude", "Anthropic"),
            Summaries::Codex => to("codex", "OpenAI"),
            // "anthropic/some-model" goes to that provider, not to OpenCode's own models.
            Summaries::OpenCode => match cli_model.trim().split('/').next().unwrap_or("") {
                "" | "opencode" => to("opencode", "OpenCode"),
                provider => {
                    let name = match provider {
                        "anthropic" => "Anthropic",
                        "openai" => "OpenAI",
                        "google" => "Google",
                        other => other,
                    };
                    to(&format!("opencode:{provider}"), &format!("{name}, through OpenCode"))
                }
            },
            Summaries::Local => match host(url) {
                // That computer's Ollama passes the text on, so accepting the computer alone is
                // not enough.
                Some(host) if !is_this_computer(&host) && in_the_cloud => {
                    to(&format!("ollama-cloud:{host}"), &format!("{host}{PASSES_ON}"))
                }
                Some(host) if !is_this_computer(&host) => to(&format!("host:{host}"), &host),
                // Not an address that a request can go to; asking first is the safe side.
                None => to(&format!("host:{url}"), url),
                Some(_) if in_the_cloud => to("ollama-cloud", "Ollama's servers"),
                Some(_) => Destination { key: None, name: "this computer".into() },
            },
        }
    }

    pub fn is_here(&self) -> bool {
        self.key.is_none()
    }

    /// Whether it is a computer named by `llm_url`, and not a service.
    pub fn is_other_computer(&self) -> bool {
        self.key.as_ref().is_some_and(|key| key.starts_with("host:") || key.starts_with("ollama-cloud:"))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The computer or service, without the note that Ollama passes the text on.
    pub fn computer(&self) -> &str {
        self.name.strip_suffix(PASSES_ON).unwrap_or(&self.name)
    }

    /// For the menu: "On this computer", "Sent to Anthropic".
    pub fn label(&self) -> String {
        if self.is_here() { "On this computer".into() } else { format!("Sent to {}", self.name) }
    }

    /// What leaves this computer, in a sentence.
    pub fn sentence(&self) -> String {
        if self.is_here() {
            "Nothing leaves this computer.".into()
        } else {
            format!("Your transcript and notes are sent to {}.", self.name)
        }
    }

    pub fn accepted(&self, list: &[String]) -> bool {
        self.key.as_ref().is_none_or(|key| list.contains(key))
    }

    /// Adds it to the accepted ones.
    pub fn accept(&self, list: &mut Vec<String>) {
        if !self.accepted(list) {
            list.extend(self.key.clone());
        }
    }
}

/// The proxy for a request to `url`. Never one for this computer, whatever the model: the text would
/// go through somebody the question doesn't name.
pub fn proxy(url: &str) -> Option<ureq::Proxy> {
    if host(url).is_some_and(|host| is_this_computer(&host)) { None } else { ureq::Proxy::try_from_env() }
}

/// Appended to another computer's name when its Ollama passes the text on.
const PASSES_ON: &str = " (which passes text to Ollama's servers)";

/// Ollama's own cloud names end in `cloud`. A copy under another name does not.
pub fn named_as_cloud(model: &str) -> bool {
    let model = model.trim().to_lowercase();
    model.ends_with("-cloud") || model.ends_with(":cloud")
}

/// The host in an address, read as the request will read it.
fn host(url: &str) -> Option<String> {
    let uri: Uri = url.parse().ok()?;
    uri.scheme()?;
    let host = uri.host()?.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    (!host.is_empty()).then_some(host)
}

fn is_this_computer(host: &str) -> bool {
    // `localhost.` is the same name with the DNS root written out.
    let host = host.strip_suffix('.').unwrap_or(host);
    host == "localhost"
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
        || host.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Llm;
    use crate::ollama::{self, State};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    fn local(url: &str) -> Destination {
        Destination::new(Summaries::Local, url, "qwen3:4b", "")
    }

    #[test]
    fn only_an_address_of_this_computer_is_local() {
        for url in ["http://localhost:11434/v1", "http://LOCALHOST/v1", "http://localhost./v1", "http://LOCALHOST./v1", "http://127.0.0.1:8080", "http://127.8.9.1/v1/", "http://0.0.0.0/v1", "http://0.0.0.0:11434/v1", "http://[::1]:11434/v1", "http://[::]:11434/v1", "https://localhost/v1", "http://me:pass@localhost/v1"] {
            assert!(local(url).is_here(), "{url}");
        }
        for (url, name) in [
            ("http://192.168.1.20:11434/v1", "192.168.1.20"),
            ("https://GPU-box.lan/v1", "gpu-box.lan"),
            ("http://localhost.example.com/v1", "localhost.example.com"),
            ("http://127.0.0.1.example.com/v1", "127.0.0.1.example.com"),
            ("http://localhost@example.com/v1", "example.com"),
            ("http://localhost:11434@example.com/v1", "example.com"),
            ("http://example.com/localhost", "example.com"),
            ("http://example.com?localhost", "example.com"),
            ("http://128.0.0.1/v1", "128.0.0.1"),
            ("http://[2001:db8::1]:11434/v1", "2001:db8::1"),
            ("localhost:11434/v1", "localhost:11434/v1"),
            ("", ""),
        ] {
            let to = local(url);
            assert_eq!((to.is_here(), to.name()), (false, name), "{url}");
        }
    }

    #[test]
    fn each_destination_is_accepted_on_its_own() {
        let cli = |provider, model| Destination::new(provider, "http://localhost/v1", "m", model);
        let all = [
            cli(Summaries::Claude, ""),
            cli(Summaries::Codex, ""),
            cli(Summaries::OpenCode, ""),
            cli(Summaries::OpenCode, "anthropic/some-model"),
            cli(Summaries::OpenCode, "openrouter/anthropic/some-model"),
            local("http://a.lan/v1"),
            local("http://b.lan/v1"),
            Destination::new(Summaries::Local, "http://localhost/v1", "gpt-oss:120b-cloud", ""),
            Destination::new(Summaries::Local, "http://a.lan/v1", "gpt-oss:120b-cloud", ""),
            Destination::new(Summaries::Local, "http://b.lan/v1", "gpt-oss:120b-cloud", ""),
        ];
        for (i, to) in all.iter().enumerate() {
            assert!(!to.accepted(&[]), "{to:?}");
            let mut list = Vec::new();
            to.accept(&mut list);
            to.accept(&mut list);
            assert_eq!(list.len(), 1);
            for (j, other) in all.iter().enumerate() {
                assert_eq!(other.accepted(&list), i == j, "{to:?} accepted, {other:?}");
            }
        }
        assert!(local("http://localhost/v1").accepted(&[]));
        // Ollama reads the name of a model without spaces around it and in any case.
        for model in ["gpt-oss:120b-cloud", "gpt-oss:120b-CLOUD", "gpt-oss:120b-cloud ", "qwen3.5:Cloud\n"] {
            assert_eq!(Destination::new(Summaries::Local, "http://localhost/v1", model, "").label(), "Sent to Ollama's servers", "{model:?}");
        }
        assert_eq!(cli(Summaries::OpenCode, "opencode/big-pickle"), cli(Summaries::OpenCode, ""));
        assert_eq!(cli(Summaries::OpenCode, " anthropic/some-model").label(), "Sent to Anthropic, through OpenCode");
        assert_eq!(cli(Summaries::OpenCode, "openrouter/anthropic/some-model").label(), "Sent to openrouter, through OpenCode");
        // The same computer on another port.
        assert_eq!(local("http://a.lan:1/v1"), local("https://A.lan:2/v1"));
    }

    fn llm(url: &str, accepted: &[&str]) -> Llm {
        let accepted = accepted.iter().map(|key| key.to_string()).collect();
        Llm::from_config(&Config { llm_url: url.into(), llm_model: "gpt-oss:120b-cloud".into(), accepted_destinations: accepted, ..Config::default() })
    }

    #[test]
    fn a_cloud_model_on_another_computer_names_both() {
        let to = Destination::new(Summaries::Local, "http://GPU-box.lan:11434/v1", "gpt-oss:120b-cloud", "");
        assert!(to.is_other_computer() && !to.is_here());
        assert_eq!(to.sentence(), "Your transcript and notes are sent to gpu-box.lan (which passes text to Ollama's servers).");
        assert_eq!(to.computer(), "gpu-box.lan");
        // Accepted before, when the question only named the computer.
        let error = llm("http://gpu-box.invalid/v1", &["host:gpu-box.invalid", "ollama-cloud"]).summarize("notes", &[], |_| {}).unwrap_err();
        assert!(error.contains("Nothing was sent") && error.contains("gpu-box.invalid") && error.contains("Ollama's servers"), "{error}");
    }

    /// The permissions are read again before each request, and one for the computer alone is not one
    /// for Ollama's servers there either. As a child: the settings file and the proxy are of the
    /// whole process.
    #[test]
    fn taking_out_the_permission_for_both_leaves_only_the_computer() {
        const DIR: &str = "HUSHNOTE_TEST_BOTH_DIR";
        let Some(dir) = std::env::var_os(DIR).map(std::path::PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("hushnote-test-both-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            // Everything for the other computer would get here.
            let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
            proxy.set_nonblocking(true).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["destination::tests::taking_out_the_permission_for_both_leaves_only_the_computer", "--exact"])
                .env(DIR, &dir)
                .env("HUSHNOTE_TEST_CONFIG", dir.join("config.json"))
                .env("ALL_PROXY", format!("http://{}", proxy.local_addr().unwrap()))
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .status()
                .unwrap();
            assert!(proxy.accept().is_err(), "something was sent");
            assert!(status.success());
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let write = |accepted: &[&str]| {
            let file = serde_json::json!({ "llm_url": "http://gpu-box.invalid/v1", "llm_model": "gpt-oss:120b-cloud", "accepted_destinations": accepted });
            std::fs::write(dir.join("config.json"), file.to_string()).unwrap();
        };
        write(&["host:gpu-box.invalid", "ollama-cloud:gpu-box.invalid"]);
        let config = Config::load().0;
        assert!(Destination::of(Summaries::Local, &config).accepted(&config.accepted_destinations));
        write(&["host:gpu-box.invalid"]);
        let error = Llm::from_config(&config).summarize("notes", &[], |_| {}).unwrap_err();
        assert!(error.starts_with("Stopped.") && error.contains("Ollama's servers"), "{error}");
    }

    /// Answers every request like Ollama with one cloud model, and gives the first line of each.
    fn fake_ollama() -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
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
                request.read_exact(&mut vec![0; length]).unwrap();
                let body = match first.split(' ').nth(1).unwrap_or("") {
                    "/api/tags" => r#"{"models":[{"name":"gpt-oss:120b-cloud"}]}"#,
                    "/api/pull" => r#"{"status":"success"}"#,
                    "/v1/chat/completions" => "data: {\"choices\":[{\"delta\":{\"content\":\"- done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                    _ => "",
                };
                let _ = tx.send(first.trim().to_string());
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
            }
        });
        (url, rx)
    }

    /// Runs itself again as a child: the proxy is in the environment, which is of the whole process.
    #[test]
    fn a_request_to_this_computer_never_goes_through_the_proxy() {
        const CHILD: &str = "HUSHNOTE_TEST_PROXY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", proxy.local_addr().unwrap());
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                for socket in proxy.incoming() {
                    let mut first = String::new();
                    let _ = BufReader::new(socket.unwrap()).read_line(&mut first);
                    let _ = tx.send(first);
                }
            });
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["destination::tests::a_request_to_this_computer_never_goes_through_the_proxy", "--exact"]).env(CHILD, "1");
            for name in ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy", "http_proxy"] {
                child.env_remove(name);
            }
            let status = child.env("HTTP_PROXY", url).status().unwrap();
            let seen: Vec<String> = rx.try_iter().collect();
            assert!(seen.iter().all(|line| line.contains("gpu-box.invalid")), "the proxy got what was for this computer: {seen:?}");
            assert!(status.success());
            assert!(!seen.is_empty(), "the proxy was not in use, so this proves nothing");
            return;
        }
        let (url, seen) = fake_ollama();
        let url = format!("{url}/v1");
        let model = "gpt-oss:120b-cloud";
        // Another computer does go through it.
        assert_eq!(ollama::check("http://gpu-box.invalid/v1", model), State::NotRunning);
        let summary = llm(&url, &["ollama-cloud"]).summarize("notes", &[], |_| {});
        let state = ollama::check(&url, model);
        let pulled = ollama::pull(&url, model, |_, _| {});
        assert_eq!((summary, state, pulled), (Ok("- done".into()), State::Ready, Ok(())));
        assert_eq!(seen.try_iter().collect::<Vec<_>>(), ["POST /v1/chat/completions HTTP/1.1", "GET /api/tags HTTP/1.1", "POST /api/pull HTTP/1.1"]);
        // Connecting to 0.0.0.0 stays on this computer, so that must not use the proxy either.
        let port = url.trim_start_matches("http://").split('/').next().unwrap().rsplit_once(':').unwrap().1;
        let zero = format!("http://0.0.0.0:{port}/v1");
        let summary = llm(&zero, &["ollama-cloud"]).summarize("notes", &[], |_| {});
        assert_eq!(summary, Ok("- done".into()), "{zero}");
    }

    #[test]
    fn a_copy_of_a_cloud_model_is_known_from_what_ollama_says() {
        let copy = Destination::knowing_cloud(Summaries::Local, "http://localhost/v1", "my-notes", "", true);
        assert_eq!(copy.label(), "Sent to Ollama's servers");
        assert!(!copy.accepted(&[]));
        let named = Destination::new(Summaries::Local, "http://localhost/v1", "my-notes", "");
        assert!(named.is_here(), "the settings name alone does not mark a copy as cloud");
        let remote = Destination::knowing_cloud(Summaries::Local, "http://gpu-box.lan/v1", "my-notes", "", true);
        assert_eq!(remote.computer(), "gpu-box.lan");
        assert!(remote.name().contains("Ollama's servers"));
        assert!(!named_as_cloud("my-notes") && named_as_cloud("gpt-oss:120b-cloud"));
    }
}
