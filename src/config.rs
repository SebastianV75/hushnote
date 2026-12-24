//! Settings in `~/.config/hushnote/config.json`, created with defaults on first run.

use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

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
    /// empty = the tool's own default, and for OpenCode one of its free models.
    pub summary_cli_model: String,
    /// Where the person agreed to send the text (see `destination`).
    pub accepted_destinations: Vec<String>,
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
            accepted_destinations: Vec::new(),
            notes_dir: default_notes_dir(),
            system_audio: true,
            check_updates: true,
        }
    }
}

#[cfg(test)]
fn test_home() -> PathBuf {
    std::env::temp_dir().join(format!("hushnote-test-home-{}", std::process::id()))
}

/// Where the sessions go unless the settings say otherwise.
fn default_notes_dir() -> PathBuf {
    #[cfg(test)]
    return test_home().join("notes");
    #[cfg(not(test))]
    dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("Hushnote")
}

pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("hushnote")
}

pub fn config_path() -> PathBuf {
    // The tests never touch the settings of whoever runs them.
    #[cfg(test)]
    return std::env::var_os("HUSHNOTE_TEST_CONFIG").map_or_else(|| test_home().join("config.json"), PathBuf::from);
    #[cfg(not(test))]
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
        let tmp = tmp_name(path);
        if let Err(e) = write_synced(&tmp, json.as_bytes(), path).and_then(|()| std::fs::rename(&tmp, path)) {
            // The old file is still there: neither the draft nor another copy of it is needed.
            for left in [Some(&tmp), copy.as_ref()].into_iter().flatten() {
                let _ = std::fs::remove_file(left);
            }
            return Err(format!("{}: {e}", path.display()));
        }
        sync_folder(path);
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
        // Not a first run: the settings are elsewhere, on a disk that isn't there right now.
        Err(e) if e.kind() == ErrorKind::NotFound && path.ancestors().any(|p| p.is_symlink() && !p.exists()) => {
            Err("it links to a place that doesn't exist".into())
        }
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
    // On the disk before the original is replaced.
    let copied = std::fs::copy(path, &copy).and_then(|_| std::fs::File::open(&copy)?.sync_all());
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&copy);
        return Err(format!("{} can't be copied, so it was not replaced: {e}", path.display()));
    }
    sync_folder(&copy);
    Ok(copy)
}

/// A name of its own for each save: another copy of the app may be saving too.
fn tmp_name(path: &Path) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    path.with_extension(format!("json.{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// Makes a new or renamed file in the folder of `path` last through a power cut.
fn sync_folder(path: &Path) {
    if let Some(dir) = path.parent().and_then(|d| std::fs::File::open(d).ok()) {
        let _ = dir.sync_all();
    }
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
    fn a_file_from_before_destinations_were_accepted_keeps_its_settings() {
        let old = r#"{ "speech_model": "/m/a.gguf", "language": "en", "llm_url": "http://gpu.lan:11434/v1", "llm_model": "qwen3:8b",
            "summaries": "claude", "summary_cli_model": "sonnet", "notes_dir": "/home/me/notes", "system_audio": false, "check_updates": false }"#;
        let dir = scratch("old", old.as_bytes());
        let path = dir.join("config.json");
        let (mut config, problem) = Config::load_from(&path);
        assert_eq!(problem, None);
        assert!(config.accepted_destinations.is_empty(), "a service chosen before is asked about too");
        config.accepted_destinations.push("claude".into());
        assert_eq!(config.save_to(&path, false), Ok(None));
        let mut want: serde_json::Value = serde_json::from_str(old).unwrap();
        want["accepted_destinations"] = serde_json::json!(["claude"]);
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap(), want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file_whole() {
        use std::os::unix::fs::PermissionsExt;
        for text in [&b"{ \"language\": \"en\" }"[..], b"{ damaged"] {
            let dir = scratch("fails", text);
            let path = dir.join("config.json");
            let allow = |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
            allow(0o555); // neither the new version nor a copy can be written
            let result = Config::default().save_to(&path, false);
            allow(0o755);
            assert!(result.is_err());
            assert_eq!(std::fs::read(&path).unwrap(), text);
            assert_eq!(names(&dir), ["config.json"]);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_link_to_a_missing_file_is_reported_and_left_alone() {
        let dir = scratch("dangling", b"");
        let path = dir.join("config.json");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(dir.join("unmounted/config.json"), &path).unwrap();
        assert!(Config::load_from(&path).1.is_some());
        for keep in [false, true] {
            assert!(Config::default().save_to(&path, keep).is_err());
        }
        assert!(path.is_symlink());
        assert_eq!(names(&dir), ["config.json"]);
        // The same when the link is the folder.
        let folder = dir.join("hushnote");
        std::os::unix::fs::symlink(dir.join("unmounted"), &folder).unwrap();
        assert!(Config::load_from(&folder.join("config.json")).1.is_some());
        for keep in [false, true] {
            assert!(Config::default().save_to(&folder.join("config.json"), keep).is_err());
        }
        assert!(folder.is_symlink());
        assert_eq!(names(&dir), ["config.json", "hushnote"]);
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
