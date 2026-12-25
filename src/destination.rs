//! Where the text of a summary goes: this computer, a company, or another computer, and the proxy
//! that can read it on the way. The window names it, and `Llm::answer`, which everything that is sent goes through, sends nothing to one
//! the person hasn't accepted.

use crate::config::{Config, Summaries};
use std::net::{Ipv4Addr, Ipv6Addr};
use ureq::http::Uri;

#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    /// How the settings remember that it was accepted. `None` is this computer.
    key: Option<String>,
    /// Who gets the text: "Anthropic", "gpu-box.lan through the proxy proxy.lan:3128".
    name: String,
    /// The same, without who passes it on.
    computer: String,
    /// The proxy that can read the text on its way to another computer: "proxy.lan:3128".
    proxy: Option<String>,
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

    /// `runs_elsewhere` is what `/api/show` said: a copy of a cloud model keeps that mark even
    /// when its name does not end in `cloud`. The name is still enough on its own.
    pub fn knowing_cloud(provider: Summaries, url: &str, model: &str, cli_model: &str, runs_elsewhere: bool) -> Destination {
        let to = |key: &str, name: &str| Destination { key: Some(key.into()), name: name.into(), computer: name.into(), proxy: None };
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
                Some(host) if !is_this_computer(&host) => {
                    // That computer's Ollama passes the text on, so accepting the computer alone is
                    // not enough.
                    let (mut key, mut name) = if in_the_cloud {
                        (format!("ollama-cloud:{host}"), format!("{host} (which passes text to Ollama's servers)"))
                    } else {
                        (format!("host:{host}"), host.clone())
                    };
                    // Nor is it when a proxy reads the text first. No host has a space.
                    let proxy = proxy_that_reads(url);
                    if let Some(proxy) = &proxy {
                        key += &format!(" proxy:{proxy}");
                        name += &format!(" through the proxy {proxy}");
                    }
                    Destination { key: Some(key), name, computer: host, proxy }
                }
                // Not an address that a request can go to; asking first is the safe side.
                None => to(&format!("host:{url}"), url),
                Some(_) if in_the_cloud => to("ollama-cloud", "Ollama's servers"),
                Some(_) => Destination { key: None, ..to("", "this computer") },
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

    /// The computer or service, without the proxy or the note that Ollama passes the text on.
    pub fn computer(&self) -> &str {
        &self.computer
    }

    /// The proxy that can read the text on its way there.
    pub fn proxy(&self) -> Option<&str> {
        self.proxy.as_deref()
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

/// Where ureq looks for a proxy.
const PROXY_VARS: [&str; 6] = ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];

/// The proxy for a request to `url`, or `None` when it goes straight there. Both the request and
/// the name of the destination come from here, so they can't disagree. Never one for this computer,
/// whatever the model.
pub fn proxy(url: &str) -> Option<ureq::Proxy> {
    let uri: Uri = url.parse().ok()?;
    if is_this_computer(&host(url)?) {
        return None;
    }
    // ureq takes the first variable with a valid address, whether `url` is http or https, and
    // `is_no_proxy` is what it asks before it connects.
    let proxy = ureq::Proxy::try_from_env()?;
    // Hushnote builds ureq without SOCKS, and it would connect without that proxy.
    let connects = matches!(proxy.protocol(), ureq::ProxyProtocol::Http | ureq::ProxyProtocol::Https);
    (connects && !proxy.is_no_proxy(&uri) && !is_cut(&proxy)).then_some(proxy)
}

/// Whether the address of the proxy has a `/`, `?` or `#` in its password. It ends there, so the
/// host would be a piece of the user or the password. It is ignored, as ureq does with one that it
/// can't read.
fn is_cut(proxy: &ureq::Proxy) -> bool {
    let ats = |text: &str| text.matches('@').count();
    let read = proxy.uri().authority().map_or(0, |authority| ats(authority.as_str()));
    let is_this = |address: &str| ureq::Proxy::new(address).is_ok_and(|other| other.uri() == proxy.uri());
    PROXY_VARS.iter().filter_map(|name| std::env::var(name).ok()).any(|address| ats(&address) > read && is_this(&address))
}

/// The host and port of the proxy that can read what is sent to `url`, never its user or password.
/// With https it only sees where the text goes.
fn proxy_that_reads(url: &str) -> Option<String> {
    if url.parse::<Uri>().ok()?.scheme_str() == Some("https") {
        return None;
    }
    proxy(url).map(|proxy| format!("{}:{}", proxy.host().to_lowercase(), proxy.port()))
}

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
    matches!(host, "localhost" | "localhost.")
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
        let proxy = std::env::var("ALL_PROXY").unwrap().replace("http://", "proxy:");
        let (computer, both) = (format!("host:gpu-box.invalid {proxy}"), format!("ollama-cloud:gpu-box.invalid {proxy}"));
        write(&[&computer, &both]);
        let config = Config::load().0;
        assert!(Destination::of(Summaries::Local, &config).accepted(&config.accepted_destinations));
        write(&[&computer]);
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

    fn without_proxies(child: &mut std::process::Command) {
        for name in PROXY_VARS.iter().chain(&["NO_PROXY", "no_proxy"]) {
            child.env_remove(name);
        }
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
            without_proxies(&mut child);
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

    /// As a child, which has the environment for itself.
    #[test]
    fn a_proxy_that_can_read_the_text_is_part_of_the_destination() {
        const CHILD: &str = "HUSHNOTE_TEST_NAMED_PROXY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["destination::tests::a_proxy_that_can_read_the_text_is_part_of_the_destination", "--exact"]).env(CHILD, "1");
            without_proxies(&mut child);
            assert!(child.status().unwrap().success());
            return;
        }
        let set = |vars: &[(&str, &str)]| {
            // SAFETY: this process runs this test only, and nothing else in it uses the environment.
            unsafe {
                PROXY_VARS.iter().chain(&["NO_PROXY", "no_proxy"]).for_each(|name| std::env::remove_var(name));
                vars.iter().for_each(|(name, value)| std::env::set_var(name, value));
            }
        };
        let http = "http://GPU-box.lan:11434/v1";
        let cloud = |url: &str| Destination::new(Summaries::Local, url, "gpt-oss:120b-cloud", "");

        set(&[]);
        let (alone, cloud_alone) = (local(http), cloud(http));
        assert_eq!((alone.name(), alone.proxy()), ("gpu-box.lan", None));

        // Which proxy it is, and that the request uses the same one.
        for (vars, want) in [
            (&[("HTTP_PROXY", "http://Proxy.lan:3128")][..], Some("proxy.lan:3128")),
            (&[("http_proxy", "proxy.lan:3128")], Some("proxy.lan:3128")),
            (&[("ALL_PROXY", "http://proxy.lan")], Some("proxy.lan:80")),
            (&[("HTTPS_PROXY", "https://proxy.lan")], Some("proxy.lan:443")),
            (&[("HTTP_PROXY", "http://b.lan:1"), ("HTTPS_PROXY", "http://a.lan:1")], Some("a.lan:1")),
            (&[("HTTP_PROXY", "http://b.lan:1"), ("ALL_PROXY", "")], Some("b.lan:1")),
            // On this computer too: it passes the text on.
            (&[("HTTP_PROXY", "http://127.0.0.1:8080")], Some("127.0.0.1:8080")),
            (&[("HTTP_PROXY", "http://[::1]:8080")], Some("[::1]:8080")),
            (&[("HTTP_PROXY", "http://ana:s3cret@proxy.lan:3128")], Some("proxy.lan:3128")), // not-a-secret
            (&[("HTTP_PROXY", "http://ana:s3%2Fcret@proxy.lan:3128")], Some("proxy.lan:3128")), // not-a-secret
            (&[("HTTP_PROXY", "ana:s3cret@proxy.lan:3128")], Some("proxy.lan:3128")),
            // These end before the host.
            (&[("HTTP_PROXY", "http://ana:s3/cret@proxy.lan:3128")], None),
            (&[("HTTP_PROXY", "http://ana:s3#cret@proxy.lan:3128")], None), // not-a-secret
            (&[("HTTP_PROXY", "http://ana:s3@cr/et@proxy.lan:3128")], None),
            (&[("HTTP_PROXY", "http://s3?cret@proxy.lan:3128")], None),
            // ureq is built without SOCKS and goes straight to the computer.
            (&[("ALL_PROXY", "socks5://proxy.lan:1080"), ("HTTP_PROXY", "http://b.lan:1")], None),
            (&[("HTTP_PROXY", "http://proxy.lan:3128"), ("NO_PROXY", "other.lan,gpu-box.lan")], None),
            (&[("HTTP_PROXY", "http://proxy.lan:3128"), ("no_proxy", ".lan")], None),
            (&[("HTTP_PROXY", "http://proxy.lan:3128"), ("NO_PROXY", "*")], None),
            (&[("HTTP_PROXY", "http://proxy.lan:3128"), ("NO_PROXY", "other.lan")], Some("proxy.lan:3128")),
        ] {
            set(vars);
            let used = proxy(http).map(|proxy| format!("{}:{}", proxy.host().to_lowercase(), proxy.port()));
            for (to, before) in [(local(http), &alone), (cloud(http), &cloud_alone)] {
                assert_eq!((to.proxy(), used.as_deref()), (want, want), "{vars:?}");
                assert_eq!(to == *before, want.is_none(), "{vars:?}");
                assert!(to.is_other_computer() && to.computer() == "gpu-box.lan", "{vars:?}");
                let shown = format!("{to:?} {} {}", to.label(), to.sentence());
                assert!(!["ana", "s3", "cret"].iter().any(|secret| shown.contains(secret)), "{shown}");
            }
            assert!(local("http://localhost/v1").is_here() && proxy("http://localhost/v1").is_none(), "{vars:?}");
        }

        // Each one is accepted on its own, and what is saved has no password.
        set(&[("HTTP_PROXY", "http://ana:s3cret@proxy.lan:3128")]); // not-a-secret
        let (through, cloud_through) = (local(http), cloud(http));
        assert_eq!(through.sentence(), "Your transcript and notes are sent to gpu-box.lan through the proxy proxy.lan:3128.");
        assert_eq!(cloud_through.label(), "Sent to gpu-box.lan (which passes text to Ollama's servers) through the proxy proxy.lan:3128");
        // The proxy sees where an https request goes, not the text.
        let https = "https://gpu-box.lan/v1";
        assert!(proxy(https).is_some());
        assert_eq!((local(https), cloud(https)), (alone.clone(), cloud_alone.clone()));
        let error = llm("http://gpu-box.lan/v1", &["host:gpu-box.lan", "ollama-cloud:gpu-box.lan"]).summarize("notes", &[], |_| {}).unwrap_err();
        assert!(error.starts_with("Nothing was sent") && error.contains("the proxy proxy.lan:3128") && !error.contains("s3cret"), "{error}");
        set(&[("HTTP_PROXY", "http://proxy.lan:8080")]);
        let another = local(http);
        let all = [alone, cloud_alone, through, cloud_through, another];
        for (i, to) in all.iter().enumerate() {
            let mut list = Vec::new();
            to.accept(&mut list);
            assert!(!list.concat().contains("s3cret"), "{list:?}");
            for (j, other) in all.iter().enumerate() {
                assert_eq!(other.accepted(&list), i == j, "{list:?} accepted, {other:?}");
            }
        }
    }

    /// A proxy that opens the tunnel and then answers as the Ollama behind it. Each connection is
    /// everything that it could read.
    fn fake_proxy() -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                let mut from = BufReader::new(socket.try_clone().unwrap());
                let mut read = String::new();
                while from.read_line(&mut read).unwrap() > 2 {}
                write!(socket, "HTTP/1.1 200 OK\r\n\r\n").unwrap();
                let head = read.len();
                while from.read_line(&mut read).unwrap() > 2 {}
                let length = read[head..].lines().find_map(|line| line.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok());
                let mut body = vec![0; length.unwrap_or(0)];
                from.read_exact(&mut body).unwrap();
                read += &String::from_utf8(body).unwrap();
                let answer = "data: {\"choices\":[{\"delta\":{\"content\":\"- done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                let _ = tx.send(read);
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{answer}");
            }
        });
        (address, rx)
    }

    #[test]
    fn the_proxy_gets_the_text_only_after_it_is_accepted() {
        const CHILD: &str = "HUSHNOTE_TEST_PROXY_ACCEPTED";
        const URL: &str = "http://gpu-box.invalid/v1";
        if let Ok(accepted) = std::env::var(CHILD) {
            let answer = llm(URL, &[&accepted]).summarize("the zanahoria budget", &[], |_| {});
            match answer {
                Ok(text) => assert!(accepted.contains("proxy:") && text == "- done", "{accepted}: {text}"),
                Err(e) => assert!(!accepted.contains("proxy:") && e.starts_with("Nothing was sent") && !e.contains("s3cret"), "{accepted}: {e}"),
            }
            return;
        }
        let (address, seen) = fake_proxy();
        let run = |accepted: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["destination::tests::the_proxy_gets_the_text_only_after_it_is_accepted", "--exact"]);
            without_proxies(&mut child);
            let status = child.env(CHILD, accepted).env("HTTP_PROXY", format!("http://ana:s3cret@{address}")).status().unwrap(); // not-a-secret
            (status.success(), seen.try_iter().collect::<Vec<_>>())
        };
        let (ok, read) = run("ollama-cloud:gpu-box.invalid");
        assert_eq!(read, [""; 0], "the proxy was reached with the permission for the computer alone");
        assert!(ok);
        let (ok, read) = run(&format!("ollama-cloud:gpu-box.invalid proxy:{address}"));
        assert!(ok);
        assert!(read.len() == 1 && read[0].starts_with("CONNECT gpu-box.invalid:80") && read[0].contains("the zanahoria budget"), "{read:?}");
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
