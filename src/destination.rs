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

    pub fn new(provider: Summaries, url: &str, model: &str, cli_model: &str) -> Destination {
        let to = |key: &str, name: &str| Destination { key: Some(key.into()), name: name.into() };
        let model = model.trim().to_lowercase();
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
                Some(host) if !is_this_computer(&host) => to(&format!("host:{host}"), &host),
                // Not an address that a request can go to; asking first is the safe side.
                None => to(&format!("host:{url}"), url),
                // Ollama runs "gpt-oss:120b-cloud" on its own servers, through the local one.
                Some(_) if model.ends_with("-cloud") || model.ends_with(":cloud") => to("ollama-cloud", "Ollama's servers"),
                Some(_) => Destination { key: None, name: "this computer".into() },
            },
        }
    }

    pub fn is_here(&self) -> bool {
        self.key.is_none()
    }

    /// Whether it is a computer named by `llm_url`, and not a service.
    pub fn is_other_computer(&self) -> bool {
        self.key.as_ref().is_some_and(|key| key.starts_with("host:"))
    }

    pub fn name(&self) -> &str {
        &self.name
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

/// The host in an address, read as the request will read it.
fn host(url: &str) -> Option<String> {
    let uri: Uri = url.parse().ok()?;
    uri.scheme()?;
    let host = uri.host()?.trim_start_matches('[').trim_end_matches(']').to_lowercase();
    (!host.is_empty()).then_some(host)
}

fn is_this_computer(host: &str) -> bool {
    host == "localhost"
        || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
        || host.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(url: &str) -> Destination {
        Destination::new(Summaries::Local, url, "qwen3:4b", "")
    }

    #[test]
    fn only_an_address_of_this_computer_is_local() {
        for url in ["http://localhost:11434/v1", "http://LOCALHOST/v1", "http://127.0.0.1:8080", "http://127.8.9.1/v1/", "http://[::1]:11434/v1", "https://localhost/v1", "http://me:pass@localhost/v1"] {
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
            ("http://0.0.0.0/v1", "0.0.0.0"),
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
}
