//! Settings in `~/.config/hushnote/config.json`, created with defaults on first run.

use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Summaries {
    #[default]
    Local,
    Claude,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// GGUF speech model for transcribe.cpp (Parakeet v3 by default, the same one Hex uses).
    pub speech_model: PathBuf,
    /// The meeting's language: "es" or "en". It also picks the speech model (see `models`).
    pub language: String,
    /// Local LLM server with an OpenAI-compatible API (Ollama, llama-server, LM Studio).
    pub llm_url: String,
    pub llm_model: String,
    /// Who writes the summary: the local LLM (default) or a CLI the user is signed in to.
    pub summaries: Summaries,
    /// The model for Claude Code, Codex or OpenCode (e.g. "sonnet", "opencode/big-pickle");
    /// empty = the tool's own default.
    pub summary_cli_model: String,
    /// Folder where meetings are saved as Markdown.
    pub notes_dir: PathBuf,
    /// Also capture the system audio (what the other people say).
    pub system_audio: bool,
    /// Look for a newer release on GitHub once a day.
    pub check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            speech_model: crate::models::PARAKEET_V3.path(),
            language: "es".into(),
            llm_url: "http://localhost:11434/v1".into(),
            llm_model: crate::ollama::DEFAULT_MODEL.into(),
            summaries: Summaries::Local,
            summary_cli_model: String::new(),
            notes_dir: dirs::document_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Hushnote"),
            system_audio: true,
            check_updates: true,
        }
    }
}

pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("hushnote")
}

pub fn config_path() -> PathBuf {
    // The tests never touch the settings of whoever runs them.
    #[cfg(test)]
    if std::env::var_os("XDG_CONFIG_HOME").is_none() {
        return std::env::temp_dir().join(format!("hushnote-test-home-{}", std::process::id())).join("config.json");
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("hushnote").join("config.json")
}

impl Config {
    /// The settings, and why the file could not be read when that happened: then these are the
    /// defaults and the file is left as it is.
    pub fn load() -> (Config, Option<String>) {
        Config::load_from(&config_path())
    }

    fn load_from(path: &Path) -> (Config, Option<String>) {
        let mut config = match read(path) {
            Ok(Some(config)) => config,
            Ok(None) => {
                let config = Config::default();
                let _ = config.save_to(path, false);
                config
            }
            Err(e) => {
                eprintln!("hushnote: {} can't be read ({e}); using defaults", path.display());
                return (Config::default(), Some(e));
            }
        };
        // Earlier defaults: `qwen3:4b` now names a model that always thinks first.
        if config.llm_model == "qwen3:4b" {
            config.llm_model = crate::ollama::DEFAULT_MODEL.into();
        }
        // Earlier default: detect the language. The app now offers Spanish and English.
        if config.language.trim().is_empty() {
            config.language = "es".into();
        }
        (config, None)
    }

    /// Writes the settings. A file that can't be read is kept in a copy first; returns the copy.
    pub fn save(&self) -> Result<Option<PathBuf>, String> {
        self.save_to(&config_path(), false)
    }

    /// Writes the settings over a file that could not be read when the app opened. It is kept in
    /// a copy even if it can be read by now: these settings did not come from it.
    pub fn start_over(&self) -> Result<Option<PathBuf>, String> {
        self.save_to(&config_path(), true)
    }

    fn save_to(&self, path: &Path, keep: bool) -> Result<Option<PathBuf>, String> {
        // Through a link (settings kept in a dotfiles folder), to the file it leads to.
        let path = &path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let copy = if read(path).is_err() || (keep && path.exists()) { Some(keep_copy(path)?) } else { None };
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Written apart and moved into place: a crash or a full disk leaves the old file whole.
        let tmp = path.with_extension("json.tmp");
        let written = write_synced(&tmp, json.as_bytes(), path).and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{}: {e}", path.display()));
        }
        Ok(copy)
    }

    pub fn language(&self) -> Option<String> {
        let language = self.language.trim();
        (!language.is_empty()).then(|| language.to_string())
    }
}

/// The settings in `path`: `None` when there is no file, or why it can't be read.
fn read(path: &Path) -> Result<Option<Config>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Copies a file that can't be read to `config (damaged).json` next to it, or `(damaged 2)`…
fn keep_copy(path: &Path) -> Result<PathBuf, String> {
    let copy = (1..)
        .map(|n| path.with_file_name(if n == 1 { "config (damaged).json".to_string() } else { format!("config (damaged {n}).json") }))
        .find(|p| !p.exists())
        .expect("a free name");
    std::fs::copy(path, &copy).map_err(|e| {
        let _ = std::fs::remove_file(&copy);
        format!("{}: {e}", copy.display())
    })?;
    Ok(copy)
}

/// Writes `tmp` down to the disk, with the permissions of `like` when it exists.
fn write_synced(tmp: &Path, text: &[u8], like: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::create(tmp)?;
    if let Ok(meta) = std::fs::metadata(like) {
        file.set_permissions(meta.permissions())?;
    }
    file.write_all(text)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder with this `config.json`.
    fn scratch(tag: &str, text: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hushnote-test-config-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.json"), text).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_damaged_file_is_reported_and_only_replaced_after_a_copy() {
        let typo = b"{ \"notes_dir\": \"/home/me/notes\", \"check_updates\": false, }";
        for (tag, text) in [("typo", &typo[..]), ("empty", b""), ("cut", b"{ \"notes_dir\": \"/ho"), ("type", b"{ \"notes_dir\": 5 }"), ("bytes", b"{ \"language\": \"\xff\" }")] {
            let dir = scratch(tag, text);
            let path = dir.join("config.json");
            let (config, problem) = Config::load_from(&path);
            assert!(problem.is_some(), "{tag}");
            assert_eq!(std::fs::read(&path).unwrap(), text, "{tag}: opening leaves it alone");
            let copy = config.save_to(&path, false).unwrap().expect("a copy");
            assert_eq!(std::fs::read(&copy).unwrap(), text, "{tag}");
            assert_eq!(Config::load_from(&path).1, None, "{tag}: the new file is good");
            // Damaged again: the first copy stays.
            std::fs::write(&path, "{").unwrap();
            assert_ne!(config.save_to(&path, false).unwrap(), Some(copy.clone()), "{tag}");
            assert_eq!(std::fs::read(&copy).unwrap(), text, "{tag}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_good_file_keeps_its_settings_and_leaves_nothing_behind() {
        let dir = scratch("good", b"{ \"notes_dir\": \"/home/me/notes\", \"check_updates\": false }");
        let path = dir.join("config.json");
        let (mut config, problem) = Config::load_from(&path);
        assert_eq!((config.notes_dir.to_str(), config.check_updates, problem), (Some("/home/me/notes"), false, None));
        config.language = "en".into();
        assert_eq!(config.save_to(&path, false), Ok(None));
        let back = Config::load_from(&path).0;
        assert_eq!((back.notes_dir.to_str(), back.language.as_str()), (Some("/home/me/notes"), "en"));
        assert_eq!(names(&dir), ["config.json"]);
        // Starting over after the file was fixed by hand: what was fixed is not lost.
        let copy = Config::default().save_to(&path, true).unwrap().expect("a copy");
        assert_eq!(Config::load_from(&copy).0.notes_dir.to_str(), Some("/home/me/notes"));
        std::fs::remove_file(&copy).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(Config::load_from(&path).1, None, "the first run");
        assert_eq!(names(&dir), ["config.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file_whole() {
        let text = b"{ \"language\": \"en\" }";
        let dir = scratch("fails", text);
        let path = dir.join("config.json");
        std::fs::create_dir(dir.join("config.json.tmp")).unwrap(); // the new version can't be written
        assert!(Config::default().save_to(&path, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_linked_file_stays_a_link_with_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("link", b"{}");
        let real = dir.join("dotfiles.json");
        std::fs::rename(dir.join("config.json"), &real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("config.json")).unwrap();
        Config { language: "en".into(), ..Config::default() }.save_to(&dir.join("config.json"), false).unwrap();
        assert!(dir.join("config.json").is_symlink());
        assert_eq!(Config::load_from(&real).0.language, "en");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
