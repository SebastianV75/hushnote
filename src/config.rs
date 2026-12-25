//! Settings in `~/.config/hushnote/config.json`, created with defaults on first run.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// What the file has that this version doesn't know. Written back as it was.
    #[serde(flatten)]
    pub other: Map<String, Value>,
    /// These settings as they were last read or written: what differs is what the app changed.
    #[serde(skip)]
    pub saved: Option<Box<Config>>,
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
            other: Map::new(),
            saved: None,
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

/// Where a session waits when it can't be written to its own folder (`store::Meeting::save`).
pub fn unsaved_dir() -> PathBuf {
    // One for each test: they run at once, and a name that one frees another would take.
    #[cfg(test)]
    return test_home().join(format!("unsaved-{:?}", std::thread::current().id()));
    #[cfg(not(test))]
    data_dir().join("unsaved")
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
        Config::load_or_create(path, system_language(|name| std::env::var(name).ok()))
    }

    /// The settings of someone who has none yet: their language, and the model that goes with it.
    /// The default stays in Spanish: it fills in what is missing from an older file.
    fn first_run(language: &str) -> Config {
        Config { language: language.into(), speech_model: crate::models::for_language(language).path(), ..Config::default() }
    }

    /// `language` is only for a first run, when there is no file.
    fn load_or_create(path: &Path, language: &str) -> (Config, Option<String>) {
        let mut config = match read(path) {
            Ok(Some(config)) => config,
            Ok(None) => {
                let config = Config::first_run(language);
                let _ = config.write_to(path);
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
        config.saved = Some(Box::new(config.clone()));
        (config, None)
    }

    /// Writes what the app changed over what the file says now: the person may have edited it.
    /// A file that can't be read is left alone.
    pub fn save(&mut self) -> Result<(), String> {
        self.save_to(&config_path())
    }

    fn save_to(&mut self, path: &Path) -> Result<(), String> {
        let merged = match read(path) {
            Ok(file) => self.over(file)?,
            Err(e) => return Err(format!("config.json: {e}")),
        };
        merged.write_to(path)?;
        self.accepted_destinations = merged.accepted_destinations;
        self.remember();
        Ok(())
    }

    fn remember(&mut self) {
        self.saved = None;
        self.saved = Some(Box::new(self.clone()));
    }

    /// The settings in the file with the app's changes on top. Without a file, all of them.
    fn over(&self, file: Option<Config>) -> Result<Config, String> {
        let Some(saved) = &self.saved else { return Ok(self.clone()) };
        // Only what was accepted here is added: one taken out of the file by hand stays out.
        let mut accepted = file.as_ref().map(|f| f.accepted_destinations.clone()).unwrap_or_default();
        for new in self.accepted_destinations.iter().filter(|d| !saved.accepted_destinations.contains(d)) {
            if !accepted.contains(new) {
                accepted.push(new.clone());
            }
        }
        let Some(file) = file else { return Ok(Config { accepted_destinations: accepted, ..self.clone() }) };
        // The app only changes it to follow the language: a model chosen by hand stays.
        let own_model = file.speech_model != saved.speech_model;
        let fields = |c: &Config| serde_json::to_value(c).map_err(|e| e.to_string());
        let (now, before, mut out) = (fields(self)?, fields(saved)?, fields(&file)?);
        for (key, value) in now.as_object().into_iter().flatten() {
            if before.get(key) != Some(value) && !(key == "speech_model" && own_model) {
                out[key] = value.clone();
            }
        }
        let merged: Config = serde_json::from_value(out).map_err(|e| e.to_string())?;
        Ok(Config { accepted_destinations: accepted, ..merged })
    }

    /// Forgets the destinations taken out of the file by hand since it was read, so that they are
    /// asked about right away and not only after opening the app again.
    pub fn drop_revoked(&mut self) {
        self.drop_revoked_in(&config_path())
    }

    fn drop_revoked_in(&mut self, path: &Path) {
        let (Some(saved), Ok(file)) = (&mut self.saved, read(path)) else { return };
        let file = file.map(|f| f.accepted_destinations).unwrap_or_default();
        self.accepted_destinations.retain(|d| !saved.accepted_destinations.contains(d) || file.contains(d));
        // So that accepting it again counts as new, and one that got to the file later can be taken out.
        saved.accepted_destinations = self.accepted_destinations.iter().filter(|d| file.contains(d)).cloned().collect();
    }

    /// Writes the settings over a file that could not be read when the app opened. It is kept in
    /// a copy even if it can be read by now: these settings did not come from it.
    pub fn start_over(&mut self) -> Result<Option<PathBuf>, String> {
        self.start_over_in(&config_path())
    }

    fn start_over_in(&mut self, path: &Path) -> Result<Option<PathBuf>, String> {
        let path = &path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let copy = if read(path).is_err() || path.exists() { Some(keep_copy(path)?) } else { None };
        if let Err(e) = self.write_to(path) {
            // The old file is still there: another copy of it is not needed.
            if let Some(copy) = &copy {
                let _ = std::fs::remove_file(copy);
            }
            return Err(e);
        }
        self.remember();
        Ok(copy)
    }

    fn write_to(&self, path: &Path) -> Result<(), String> {
        // Through a link (settings kept in a dotfiles folder), to the file it leads to.
        let path = &path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Written apart and moved into place: a crash or a full disk leaves the old file whole.
        let tmp = tmp_name(path);
        if let Err(e) = write_synced(&tmp, json.as_bytes(), path).and_then(|()| std::fs::rename(&tmp, path)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("{}: {e}", path.display()));
        }
        sync_folder(path);
        Ok(())
    }

    pub fn language(&self) -> Option<String> {
        let language = self.language.trim();
        (!language.is_empty()).then(|| language.to_string())
    }
}

/// The system's language if the app offers it, else Spanish. The first of these variables that
/// isn't empty decides, as in any program (POSIX): `en_US.UTF-8` is English, `C` is no language.
fn system_language(var: impl Fn(&str) -> Option<String>) -> &'static str {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(var).find(|v| !v.is_empty()).unwrap_or_default();
    let code = locale.split(['_', '.', '@']).next().unwrap_or_default();
    crate::models::LANGUAGES.iter().map(|(c, _)| *c).find(|c| *c == code).unwrap_or("es")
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
            let (mut config, problem) = Config::load_from(&path);
            assert!(problem.is_some(), "{tag}");
            assert_eq!(std::fs::read(&path).unwrap(), text, "{tag}: opening leaves it alone");
            let copy = config.start_over_in(&path).unwrap().expect("a copy");
            assert_eq!(std::fs::read(&copy).unwrap(), text, "{tag}");
            assert_eq!(Config::load_from(&path).1, None, "{tag}: the new file is good");
            // Damaged again: the first copy stays.
            std::fs::write(&path, "{").unwrap();
            assert_ne!(config.start_over_in(&path).unwrap(), Some(copy.clone()), "{tag}");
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
        assert_eq!(config.save_to(&path), Ok(()));
        let back = Config::load_from(&path).0;
        assert_eq!((back.notes_dir.to_str(), back.language.as_str()), (Some("/home/me/notes"), "en"));
        assert_eq!(names(&dir), ["config.json"]);
        // Starting over after the file was fixed by hand: what was fixed is not lost.
        let copy = Config::default().start_over_in(&path).unwrap().expect("a copy");
        assert_eq!(Config::load_from(&copy).0.notes_dir.to_str(), Some("/home/me/notes"));
        std::fs::remove_file(&copy).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(Config::load_from(&path).1, None, "the first run");
        assert_eq!(names(&dir), ["config.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_system_language_is_the_first_variable_that_is_not_empty() {
        for (all, messages, lang, want) in [
            (None, None, Some("en_US.UTF-8"), "en"),
            (None, None, Some("es_MX.UTF-8"), "es"),
            (None, None, Some("en"), "en"),
            (None, None, Some("en@euro"), "en"),
            (Some(""), Some(""), Some("en_GB.UTF-8"), "en"),
            (Some("es_MX.UTF-8"), Some("en_US"), Some("en_US"), "es"),
            (Some("en_US"), Some("es_ES"), Some("es_MX"), "en"),
            (None, Some("en_US"), Some("es_MX"), "en"),
            // Set, but to none of the languages the app offers: the next variable doesn't count.
            (Some("C"), None, Some("en_US.UTF-8"), "es"),
            (Some("C.UTF-8"), None, None, "es"),
            (None, Some("de_DE"), Some("en_US"), "es"),
            (None, None, Some("POSIX"), "es"),
            (None, None, Some("fr_FR.UTF-8"), "es"),
            (None, None, Some("enm_GB"), "es"),
            (None, None, Some(""), "es"),
            (None, None, None, "es"),
        ] {
            let var = |name: &str| match name {
                "LC_ALL" => all,
                "LC_MESSAGES" => messages,
                _ => lang,
            };
            assert_eq!(system_language(|name| var(name).map(String::from)), want, "{all:?} {messages:?} {lang:?}");
        }
    }

    #[test]
    fn a_first_run_starts_in_the_system_language_with_its_model() {
        for (language, model) in [("en", crate::models::PARAKEET_EN.path()), ("es", crate::models::PARAKEET_V3.path())] {
            let dir = scratch(&format!("first-{language}"), b"");
            let path = dir.join("config.json");
            std::fs::remove_file(&path).unwrap();
            assert_eq!(Config::load_or_create(&path, language).1, None);
            let on_disk = read(&path).unwrap().expect("written");
            assert_eq!((on_disk.language.as_str(), &on_disk.speech_model), (language, &model));
            // From then on it is a setting: the system's language no longer counts.
            for system in ["en", "es"] {
                let (back, _) = Config::load_or_create(&path, system);
                assert_eq!((back.language.as_str(), &back.speech_model), (language, &model));
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn settings_that_exist_do_not_follow_the_system_language() {
        for (tag, text) in [("without", &b"{ \"check_updates\": false }"[..]), ("blank", b"{ \"language\": \"\" }"), ("damaged", b"{ \"language\": \"en\", }"), ("nothing", b"")] {
            let dir = scratch(&format!("lang-{tag}"), text);
            let path = dir.join("config.json");
            let (config, _) = Config::load_or_create(&path, "en");
            assert_eq!((config.language.as_str(), config.speech_model), ("es", crate::models::PARAKEET_V3.path()), "{tag}");
            assert_eq!(std::fs::read(&path).unwrap(), text, "{tag}: opening leaves it alone");
            let _ = std::fs::remove_dir_all(&dir);
        }
        // A link to a disk that isn't there is not a first run either.
        let dir = scratch("lang-link", b"");
        let path = dir.join("config.json");
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(dir.join("unmounted/config.json"), &path).unwrap();
        let (config, problem) = Config::load_or_create(&path, "en");
        assert!(problem.is_some());
        assert_eq!(config.language, "es");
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
        assert_eq!(config.save_to(&path), Ok(()));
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
            let result = Config::default().save_to(&path);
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
        assert!(Config::default().save_to(&path).is_err());
        assert!(Config::default().start_over_in(&path).is_err());
        assert!(path.is_symlink());
        assert_eq!(names(&dir), ["config.json"]);
        // The same when the link is the folder.
        let folder = dir.join("hushnote");
        std::os::unix::fs::symlink(dir.join("unmounted"), &folder).unwrap();
        assert!(Config::load_from(&folder.join("config.json")).1.is_some());
        assert!(Config::default().save_to(&folder.join("config.json")).is_err());
        assert!(Config::default().start_over_in(&folder.join("config.json")).is_err());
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
        Config { language: "en".into(), ..Config::default() }.save_to(&dir.join("config.json")).unwrap();
        assert!(dir.join("config.json").is_symlink());
        assert_eq!(Config::load_from(&real).0.language, "en");
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn edit(path: &Path, change: impl Fn(&mut Value)) {
        let mut v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        change(&mut v);
        std::fs::write(path, v.to_string()).unwrap();
    }

    #[test]
    fn an_edit_by_hand_survives_a_change_in_the_app() {
        let dir = scratch("edit", b"{ \"notes_dir\": \"/old\", \"future\": { \"a\": [1] } }");
        let path = dir.join("config.json");
        let (mut c, _) = Config::load_from(&path);
        edit(&path, |v| {
            v["notes_dir"] = "/new".into();
            v["mine"] = 7.into();
        });
        for on in [false, true] {
            c.check_updates = on;
            c.save_to(&path).unwrap();
            let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!((&v["notes_dir"], &v["mine"], &v["future"]["a"][0], &v["check_updates"]), (&"/new".into(), &7.into(), &1.into(), &on.into()));
        }
        assert_eq!(c.notes_dir.to_str(), Some("/old"), "in use until it is opened again");
        // Both changed the same one: the app's click is the last word.
        edit(&path, |v| v["summaries"] = "codex".into());
        c.summaries = Summaries::Claude;
        c.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).0.summaries, Summaries::Claude);
        // But not for the model, which the app only sets to follow the language.
        edit(&path, |v| v["speech_model"] = "/mine.gguf".into());
        for lang in ["en", "es"] {
            c.language = lang.into();
            c.speech_model = format!("/{lang}.gguf").into();
            c.save_to(&path).unwrap();
            let f = Config::load_from(&path).0;
            assert_eq!((f.language.as_str(), f.speech_model.to_str()), (lang, Some("/mine.gguf")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_damaged_while_open_is_left_alone_and_the_change_waits() {
        let dir = scratch("while-open", b"{ \"notes_dir\": \"/old\" }");
        let path = dir.join("config.json");
        let (mut c, _) = Config::load_from(&path);
        std::fs::write(&path, "{ \"notes_dir\": \"/new\", }").unwrap();
        c.check_updates = false;
        assert_eq!(c.save_to(&path).unwrap_err(), "config.json: trailing comma at line 1 column 24");
        assert_eq!(std::fs::read(&path).unwrap(), b"{ \"notes_dir\": \"/new\", }");
        std::fs::write(&path, "{ \"notes_dir\": \"/new\" }").unwrap();
        c.language = "en".into();
        c.save_to(&path).unwrap();
        let f = Config::load_from(&path).0;
        assert_eq!((f.notes_dir.to_str(), f.language.as_str(), f.check_updates), (Some("/new"), "en", false));
        std::fs::write(&path, "{\n \"notes_dir\": 5 }").unwrap();
        assert!(c.save_to(&path).unwrap_err().contains("at line 2"), "where to look");
        assert_eq!(names(&dir), ["config.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_moved_and_changed_by_hand_while_open_leaves_the_last_words_in_unsaved() {
        use crate::store::{Meeting, Mode, list};
        let dir = scratch("moved-notes", b"");
        let (path, old, new) = (dir.join("config.json"), dir.join("old"), dir.join("new"));
        let point_to = |notes: &Path| std::fs::write(&path, serde_json::json!({ "notes_dir": notes }).to_string()).unwrap();
        point_to(&old);
        let mut open = Config::load_from(&path).0;
        list(&open.notes_dir);
        let mut m = Meeting::new(&open.notes_dir, Mode::Meeting);
        m.notes = "before".into();
        m.save().unwrap();

        std::fs::rename(&old, &new).unwrap();
        point_to(&new);
        open.language = "en".into();
        open.save_to(&path).unwrap(); // the app also writes its settings
        m.notes = "the last words".into();
        m.save().unwrap_err();
        let copy = m.rescued.clone().unwrap();
        assert!(copy.starts_with(unsaved_dir()));
        assert_eq!(Meeting::load(&copy).unwrap().notes, "the last words");

        // Opened again: the folder in the settings, as it was moved, and still no second one.
        let sessions = list(&Config::load_from(&path).0.notes_dir);
        assert_eq!((sessions.len(), sessions[0].notes.as_str()), (1, "before"));
        assert!(sessions[0].file.starts_with(&new) && !old.exists());
        assert!(copy.exists(), "opening again doesn't remove it");
        let _ = std::fs::remove_file(copy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every mix of what was accepted when it opened, what the file says now, and what is
    /// accepted in the app.
    #[test]
    fn no_mix_accepts_what_the_person_did_not_or_brings_back_what_they_took_out() {
        let all = ["claude", "codex", "host:gpu.lan"];
        let pick = |bits: usize| -> Vec<String> { all.iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, d)| d.to_string()).collect() };
        let dir = scratch("accepted", b"{}");
        let path = dir.join("config.json");
        for (at_open, by_hand, in_app) in (0..512).map(|n| (n & 7, n >> 3 & 7, n >> 6)) {
            for missing in [false, true] {
                std::fs::write(&path, serde_json::json!({ "accepted_destinations": pick(at_open) }).to_string()).unwrap();
                let (mut c, _) = Config::load_from(&path);
                if missing {
                    std::fs::remove_file(&path).unwrap();
                } else {
                    edit(&path, |v| v["accepted_destinations"] = pick(by_hand).into());
                }
                let file = if missing { 0 } else { by_hand };
                c.drop_revoked_in(&path);
                let mut kept = c.accepted_destinations.clone();
                kept.sort();
                assert_eq!(kept, pick(at_open & file), "what can be sent without asking");
                for d in pick(in_app) {
                    if !c.accepted_destinations.contains(&d) {
                        c.accepted_destinations.push(d);
                    }
                }
                c.save_to(&path).unwrap();
                let mut got = Config::load_from(&path).0.accepted_destinations;
                got.sort();
                let mut want = pick(file | in_app);
                want.sort();
                assert_eq!(got, want, "{at_open:b} {by_hand:b} {in_app:b} {missing}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
