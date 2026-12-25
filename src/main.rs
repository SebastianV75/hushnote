//! Hushnote: meeting notes with transcription and summaries, on your machine unless you pick a
//! service to write them.
//!
//! - `hushnote` opens the app (Rune). It takes Rune's flags for checking the UI without a
//!   display: `hushnote --snap ui.png --scene demo`, `--tree`, `--script`…
//! - `hushnote transcribe <file.wav> [--summarize]` tries the engine without the UI.
//! - `hushnote --capsule --snap capsule.png` draws the recording capsule on its own.

mod audio;
mod config;
mod destination;
mod export;
mod inhibit;
mod instance;
mod llm;
mod models;
mod ollama;
mod run;
mod search;
mod segmenter;
mod session;
mod shutdown;
mod store;
mod ui;
mod update;
mod vad;

use config::Config;
use session::Event;
use std::ffi::OsStr;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};

const HELP: &str = "Hushnote: meeting notes, transcribed on your machine.

Usage:
  hushnote                                  open the app
  hushnote transcribe <file.wav> [--summarize]
                                            transcribe a WAV file and, if asked, summarize it
                                            with what is picked in the app
  hushnote --help                           show this help

Settings: ~/.config/hushnote/config.json";

/// Debug builds may open files only when `HUSHNOTE_DEV_HOME` is the same path as `HOME`.
/// Release builds, the ones people install, ignore both.
fn may_open_home(debug: bool, home: Option<&OsStr>, dev_home: Option<&OsStr>) -> bool {
    if !debug {
        return true;
    }
    match (home, dev_home) {
        (Some(home), Some(dev_home)) if !home.is_empty() && home == dev_home => true,
        _ => false,
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    if !may_open_home(
        cfg!(debug_assertions),
        std::env::var_os("HOME").as_deref(),
        std::env::var_os("HUSHNOTE_DEV_HOME").as_deref(),
    ) {
        eprintln!("This is a development build. Use scripts/verify.sh run.");
        return ExitCode::from(2);
    }
    match args.first().map(String::as_str) {
        Some("transcribe") => transcribe(&args[1..]),
        _ if args.iter().any(|a| a == "--capsule") => {
            ui::run_capsule(args.into_iter().filter(|a| a != "--capsule").collect());
            ExitCode::SUCCESS
        }
        _ => ui::run(args),
    }
}

fn transcribe(args: &[String]) -> ExitCode {
    let summarize = args.iter().any(|a| a == "--summarize");
    let Some(wav) = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from) else {
        eprintln!("Missing the file. Usage: hushnote transcribe <file.wav> [--summarize]");
        return ExitCode::from(2);
    };
    let (config, _) = Config::load();
    let (tx, rx) = mpsc::channel();
    eprintln!("Model: {}", config.speech_model.display());
    let started = std::time::Instant::now();
    if let Err(e) = session::transcribe_file(&wav, config.speech_model.clone(), config.language(), tx, Arc::new(|| {})) {
        eprintln!("hushnote: {e}");
        return ExitCode::FAILURE;
    }
    let mut lines = Vec::new();
    let mut failed = false;
    for event in rx {
        match event {
            Event::Line(line) => {
                println!("[{}] {}", llm::clock(line.t_ms), line.text);
                lines.push(line);
            }
            Event::Status(s) => eprintln!("{s}"),
            Event::Capture { .. } | Event::Ready => {}
            Event::Error(e) | Event::Failed(e) => {
                eprintln!("hushnote: {e}");
                failed = true;
            }
            Event::Finished => break,
        }
    }
    eprintln!("Transcribed in {:.1} s.", started.elapsed().as_secs_f32());
    if failed && lines.is_empty() {
        return ExitCode::FAILURE;
    }
    if summarize {
        let llm = llm::Llm::from_config(&config);
        println!();
        let result = llm.summarize("", &lines, |delta| {
            print!("{delta}");
            let _ = std::io::stdout().flush();
        });
        println!();
        if let Err(e) = result {
            eprintln!("hushnote: {e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debug_build_without_the_variable_is_refused() {
        assert!(!may_open_home(true, Some(OsStr::new("/tmp/throwaway")), None));
    }

    #[test]
    fn a_debug_build_with_another_path_is_refused() {
        assert!(!may_open_home(
            true,
            Some(OsStr::new("/tmp/throwaway")),
            Some(OsStr::new("/tmp/other")),
        ));
    }

    #[test]
    fn a_debug_build_with_the_same_path_is_allowed() {
        assert!(may_open_home(
            true,
            Some(OsStr::new("/tmp/throwaway")),
            Some(OsStr::new("/tmp/throwaway")),
        ));
    }

    #[test]
    fn a_release_build_is_allowed_without_the_variable() {
        assert!(may_open_home(false, Some(OsStr::new("/home/me")), None));
        assert!(may_open_home(false, None, None));
    }
}
