//! Each meeting is a Markdown file in the notes folder, readable in any editor (Obsidian,
//! nvim…). HTML comments mark the sections so the file can be read back.

use crate::audio::Speaker;
use crate::config::unsaved_dir;
use crate::export::write_atomic;
use crate::llm::clock;
use crate::session::Line;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// What the session is: a meeting (decisions, action items) or a class (concepts, tasks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Meeting,
    Class,
}

impl Mode {
    /// The value in the file's front matter.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Meeting => "meeting",
            Mode::Class => "class",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Meeting => "Meeting",
            Mode::Class => "Class",
        }
    }

    /// Anything unknown, or missing in files from before classes existed, is a meeting.
    pub fn parse(s: &str) -> Mode {
        if s.trim().eq_ignore_ascii_case("class") { Mode::Class } else { Mode::Meeting }
    }

    pub fn next(self) -> Mode {
        match self {
            Mode::Meeting => Mode::Class,
            Mode::Class => Mode::Meeting,
        }
    }
}

/// A review question and its answer (a flashcard).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub question: String,
    pub answer: String,
}

/// One exchange of "Ask your notes".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub question: String,
    pub answer: String,
    /// The subject when the question was asked of all its classes; empty for "this class".
    pub scope: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meeting {
    pub file: PathBuf,
    pub title: String,
    pub mode: Mode,
    /// The course or topic this session belongs to ("Calculus I"); empty when not set.
    pub subject: String,
    /// "YYYY-MM-DD HH:MM"
    pub date: String,
    pub duration_ms: u64,
    pub notes: String,
    pub summary: String,
    /// Who wrote the summary: "Qwen3 4B", "Claude"…
    pub summary_by: String,
    /// Review questions for a class; empty until they are generated.
    pub review: Vec<Card>,
    /// The questions the user asked about the notes, oldest first.
    pub questions: Vec<Turn>,
    pub lines: Vec<Line>,
    /// The app ended before every phrase of this recording was transcribed.
    pub incomplete: bool,
    /// The file as last read or written; empty before the first save. It tells whether the
    /// session or the file changed since, and carries what `parse` does not model.
    pub source: String,
    /// The copy kept while the session can't be written to its own file.
    pub rescued: Option<PathBuf>,
    /// What was last written in that copy: with anything else in it, somebody edited it.
    pub rescued_text: String,
    /// `source` has a text from outside that was taken in while a new one was being written, and
    /// the new one replaced it here: the next save keeps it in a `(conflict)` copy.
    pub replaces_outside: bool,
}

/// Written in the transcript when [`Meeting::incomplete`] is set.
pub const INCOMPLETE: &str = "Some of this recording was not transcribed.";

/// What [`Meeting::save`] did.
#[derive(Debug, PartialEq)]
pub enum Saved {
    /// Nothing to write.
    Unchanged,
    Written,
    /// The file changed outside and the session had no changes: it now holds the file's content.
    Reloaded,
    /// The file was removed outside; the session's changes were written again.
    Recreated,
    /// Both changed the same part: the session was written, the outside version kept in this copy.
    Conflict(PathBuf),
}

/// The path as people know it, with `~` for their home.
fn short(path: &Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The notes folders opened by [`list`], and the disk and inode each one had when last seen:
/// `None` until it exists, because the first session creates it.
static FOLDERS: Mutex<Option<HashMap<PathBuf, Option<(u64, u64)>>>> = Mutex::new(None);

fn folders() -> MutexGuard<'static, Option<HashMap<PathBuf, Option<(u64, u64)>>>> {
    FOLDERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Returns the folder's `(dev, ino)` when `dir` is still there. One that was there and is now
/// missing was moved, renamed or disconnected; so was one that is now an empty folder with a
/// different disk or inode (a replacement folder at the same path, or the empty mountpoint left
/// behind when a disk is unmounted). Emptying the original folder in place keeps its `(dev, ino)`
/// and still counts.
fn folder_id(dir: &Path, seen: Option<(u64, u64)>) -> Option<(u64, u64)> {
    let now = std::fs::metadata(dir).ok()?;
    let id = (now.dev(), now.ino());
    let empty = || std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    if !now.is_dir() || (seen.is_some_and(|was| was != id) && empty()) {
        return None;
    }
    Some(id)
}

/// Creates `dir` to write in it, except a notes folder that was there before and is gone: a second
/// one in its place would split the notes in two.
pub fn make_folder(dir: &Path) -> Result<(), String> {
    let error = |d: &Path, e: std::io::Error| format!("{}: {e}", d.display());
    // Release `FOLDERS` before doing filesystem I/O so a hung network folder doesn't hold it.
    let watched = {
        let folders = folders();
        folders
            .iter()
            .flatten()
            .filter(|(root, _)| dir.starts_with(root))
            .max_by_key(|(root, _)| root.as_os_str().len())
            .map(|(root, seen)| (root.clone(), *seen))
    };
    let Some((root, seen)) = watched else {
        return std::fs::create_dir_all(dir).map_err(|e| error(dir, e));
    };
    if let Some(id) = folder_id(&root, seen) {
        if seen != Some(id) {
            if let Some(slot) = folders().get_or_insert_default().get_mut(&root) {
                *slot = Some(id);
            }
        }
    } else {
        if seen.is_some() {
            return Err(format!("{} is gone", short(&root)));
        }
        std::fs::create_dir_all(&root).map_err(|e| error(&root, e))?;
        if let Some(id) = folder_id(&root, None) {
            if let Some(slot) = folders().get_or_insert_default().get_mut(&root) {
                *slot = Some(id);
            }
        }
    }
    // One at a time, so that the notes folder doesn't come back if it goes right now.
    let mut at = root.clone();
    for part in dir.strip_prefix(&root).unwrap_or(Path::new("")) {
        at.push(part);
        match std::fs::create_dir(&at) {
            Err(e) if !at.is_dir() => return Err(error(&at, e)),
            _ => {}
        }
    }
    Ok(())
}

/// Creates `wanted`, or `<stem> (2).md`, `(3)`… when there is a file with that name or it is one
/// of `taken`. Never opens a file that was already there.
fn claim(wanted: &Path, taken: &[PathBuf]) -> Result<(PathBuf, std::fs::File), String> {
    let dir = wanted.parent().unwrap_or(Path::new(""));
    make_folder(dir)?;
    let stem = wanted.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    for n in 1usize.. {
        let path = if n == 1 { wanted.to_path_buf() } else { dir.join(format!("{stem} ({n}).md")) };
        if taken.contains(&path) {
            continue;
        }
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    unreachable!()
}

/// A copy in [`unsaved_dir`] whose text is in no session of the notes folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub file: PathBuf,
    /// The session's title, or the file's name when it can't be read as a session.
    pub name: String,
}

/// The copies in `dir` left by an earlier run, or edited by the person in this one. Those an open
/// session still writes, and those with the same text as one, are not listed.
pub fn kept_copies(dir: &Path, sessions: &[Meeting]) -> Vec<Kept> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|e| e == "md") && p.is_file()).collect();
    files.sort();
    files.retain(|f| !sessions.iter().any(|m| m.rescued.as_ref() == Some(f)));
    files
        .into_iter()
        .filter_map(|file| {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let Ok(text) = std::fs::read_to_string(&file) else { return Some(Kept { file, name }) };
            if text.trim().is_empty() || sessions.iter().any(|m| m.source == text) {
                return None;
            }
            let name = if is_session(&text) { Meeting::parse(&file, &text).title } else { name };
            Some(Kept { file, name })
        })
        .collect()
}

/// Adds a copy to the notes folder as a session of its own: it never touches another one, even
/// with the same name. The copy goes away once its text was read back from the new file, unless
/// `keep`. When there is already a session with its date and title, it comes back with
/// "(recovered)" in the title, for the caller to save.
pub fn bring_back(copy: &Path, notes_dir: &Path, sessions: &[Meeting], keep: bool) -> Result<Meeting, String> {
    let error = |p: &Path, e: std::io::Error| format!("{}: {e}", short(p));
    let text = std::fs::read_to_string(copy).map_err(|e| error(copy, e))?;
    if !is_session(&text) {
        let name = copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(format!("\"{name}\" can't be read as a session. Open the folder to see it."));
    }
    // Creating it here could split the notes in two: it may have been moved or be on another disk.
    if !notes_dir.is_dir() {
        return Err(format!("There is no folder at {}. Put it back, or change notes_dir in the settings file and open Hushnote again.", short(notes_dir)));
    }
    let mut m = Meeting::parse(copy, &text);
    let title = m.title.clone();
    if !keep && sessions.iter().any(|s| s.date == m.date && s.title == m.title) {
        m.title = format!("{title} (recovered)");
    }
    let taken: Vec<PathBuf> = sessions.iter().map(|s| s.file.clone()).collect();
    let (path, mut file) = claim(&m.ideal_path(notes_dir), &taken)?;
    let written = std::io::Write::write_all(&mut file, text.as_bytes())
        .and_then(|_| file.sync_all())
        .and_then(|_| std::fs::File::open(path.parent().unwrap_or(notes_dir))?.sync_all())
        .and_then(|_| std::fs::read_to_string(&path));
    match written {
        Ok(back) if back == text => {}
        other => {
            let _ = std::fs::remove_file(&path);
            return Err(other.map_or_else(|e| error(&path, e), |_| format!("{} was not written whole", short(&path))));
        }
    }
    m.file = path;
    // Edited since it was read: that text is nowhere else.
    if !keep && std::fs::read_to_string(copy).is_ok_and(|now| now == text) {
        let _ = std::fs::remove_file(copy);
    }
    Ok(m)
}

const NOTES: &str = "<!-- hushnote:notes -->";
const SUMMARY: &str = "<!-- hushnote:summary -->";
const REVIEW: &str = "<!-- hushnote:review -->";
const QUESTIONS: &str = "<!-- hushnote:questions -->";
const TRANSCRIPT: &str = "<!-- hushnote:transcript -->";
/// Every section ends where the next marker present begins.
const MARKERS: [&str; 5] = [NOTES, SUMMARY, REVIEW, QUESTIONS, TRANSCRIPT];
/// Separates the question from its scope in a turn's heading: `### Question · all Calculus I classes`.
const SCOPE_SEP: &str = " · all ";
const SCOPE_END: &str = " classes";

impl Meeting {
    pub fn new(dir: &Path, mode: Mode) -> Meeting {
        let now = chrono::Local::now();
        Meeting {
            file: dir.join(format!("{}.md", now.format("%Y-%m-%d_%H%M%S"))),
            title: format!("{} on {}", mode.label(), now.format("%b %-d, %H:%M")),
            mode,
            date: now.format("%Y-%m-%d %H:%M").to_string(),
            ..Default::default()
        }
    }

    /// What a save writes: [`Meeting::generate`], keeping from the file everything the session
    /// did not change (unknown front matter, text of the user's own, untouched sections).
    pub fn to_markdown(&self) -> String {
        if self.source.is_empty() {
            return self.generate();
        }
        merge_markdown(&normalize(&self.source), self)
    }

    /// The session as Markdown, from its fields alone.
    fn generate(&self) -> String {
        let mut md = format!("---\ntitle: \"{}\"\ndate: {}\nduration: {}\n", self.title.replace('"', "'"), self.date, clock(self.duration_ms));
        md.push_str(&format!("mode: {}\n", self.mode.as_str()));
        let subject = self.subject.split_whitespace().collect::<Vec<_>>().join(" ");
        if !subject.is_empty() {
            md.push_str(&format!("subject: \"{}\"\n", subject.replace('"', "'")));
        }
        if !self.summary_by.is_empty() {
            md.push_str(&format!("summary_by: {}\n", self.summary_by));
        }
        if self.incomplete {
            md.push_str("incomplete: true\n");
        }
        md.push_str(&format!("---\n\n# {}\n\n", self.title));
        md.push_str(&format!("{NOTES}\n## My notes\n\n{}\n\n", unmarked(self.notes.trim())));
        md.push_str(&format!("{SUMMARY}\n{}\n\n", unmarked(self.summary.trim())));
        if !self.review.is_empty() {
            md.push_str(&format!("{REVIEW}\n## Review questions\n\n"));
            for c in &self.review {
                md.push_str(&format!("- **Q:** {}\n  **A:** {}\n", unmarked(&indent(&c.question)), unmarked(&indent(&c.answer))));
            }
            md.push('\n');
        }
        if !self.questions.is_empty() {
            md.push_str(&format!("{QUESTIONS}\n## Questions I asked\n\n"));
            for t in &self.questions {
                md.push_str(&format!("### {}\n\n{}\n\n", t.heading(), unmarked(&lower_headings(&t.answer))));
            }
        }
        md.push_str(&format!("{TRANSCRIPT}\n## Transcript\n\n"));
        if self.incomplete {
            md.push_str(INCOMPLETE);
            md.push_str("\n\n");
        }
        for l in &self.lines {
            md.push_str(&format!("- **[{}] {}:** {}\n", clock(l.t_ms), l.speaker.name(), l.text));
        }
        md
    }

    /// The fields as a save would read them back, for comparing versions.
    pub fn canonical(&self) -> Meeting {
        Meeting { source: String::new(), ..Meeting::parse(&self.file, &self.generate()) }
    }

    /// Puts in a summary that took a while to write. `before` is the [`Meeting::canonical`] one there
    /// was when it started: with another one here by now, that one came from outside.
    pub fn put_summary(&mut self, before: &str, summary: String, by: String) {
        let now = self.canonical().summary;
        (self.summary, self.summary_by) = (summary, by);
        self.replaces_outside |= now != before && now != self.canonical().summary;
    }

    /// The same as [`Meeting::put_summary`], for the review questions.
    pub fn put_review(&mut self, before: &[Card], review: Vec<Card>) {
        let now = self.canonical().review;
        self.review = review;
        self.replaces_outside |= now != before && now != self.canonical().review;
    }

    /// Writes the session if it changed, without overwriting what changed outside: an outside
    /// edit is taken in when it touches other parts, and kept in a `(conflict)` copy when not.
    ///
    /// When it can't be written, what it holds is kept in [`unsaved_dir`] and the error says where.
    /// The copy goes away once the session is in its own file.
    pub fn save(&mut self) -> Result<Saved, String> {
        // `write_changes` may replace the whole session
        let (rescued, text) = (self.rescued.take(), std::mem::take(&mut self.rescued_text));
        let missing = !self.source.is_empty() && !self.file.exists();
        let result = self.write_changes();
        (self.rescued, self.rescued_text) = (rescued, text);
        match result {
            Ok(saved) => {
                let on_disk = match &saved {
                    Saved::Unchanged => !self.source.is_empty() && std::fs::read_to_string(&self.file).is_ok_and(|d| d == self.source),
                    Saved::Written | Saved::Recreated | Saved::Conflict(_) | Saved::Reloaded => true,
                };
                let Some(copy) = self.rescued.take_if(|_| on_disk) else { return Ok(saved) };
                if !self.copy_is_ours(&copy) {
                    // It has text that is nowhere else: it stays, and the person is told.
                    return Ok(if matches!(saved, Saved::Conflict(_)) { saved } else { Saved::Conflict(copy) });
                }
                // The file wasn't in this folder, which may be another one in the place of the
                // person's: then this copy is what is left when theirs comes back.
                let written = std::fs::File::open(&self.file).and_then(|f| f.sync_all());
                if missing {
                    // With the same text as the file, `kept_copies` doesn't bring it up.
                    if copy.exists() {
                        let _ = write_atomic(&copy, &self.source);
                    }
                } else if written.is_ok() {
                    let _ = std::fs::remove_file(copy);
                }
                Ok(saved)
            }
            Err(e) if !self.changed() => Err(e),
            Err(e) => match self.rescue() {
                // Where it is goes first: the footer cuts what doesn't fit.
                Ok(copy) => Err(format!("kept in {}. {e}", short(copy.parent().unwrap_or(&copy)))),
                Err(also) => Err(format!("{e}. Nor could a copy be kept: {also}")),
            },
        }
    }

    /// Whether it holds something its file, as last read or written, doesn't.
    fn changed(&self) -> bool {
        self.source.is_empty() || self.canonical() != Meeting::parse(&self.file, &self.source).canonical()
    }

    /// Whether its copy in [`unsaved_dir`] has all it holds now.
    pub fn is_kept(&self) -> bool {
        self.rescued.as_ref().is_some_and(|copy| std::fs::read_to_string(copy).is_ok_and(|text| text == self.to_markdown()))
    }

    /// Whether nobody changed the copy since it was written.
    fn copy_is_ours(&self, copy: &Path) -> bool {
        match std::fs::read(copy) {
            Ok(text) => text == self.rescued_text.as_bytes(),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }

    /// Writes the session where Hushnote keeps its own data, always to the same file. If the
    /// person edited it, that one stays and this goes to another.
    fn rescue(&mut self) -> Result<PathBuf, String> {
        let md = self.to_markdown();
        if let Some(copy) = self.rescued.clone().filter(|copy| self.copy_is_ours(copy)) {
            write_atomic(&copy, &md)?;
            self.rescued_text = md;
            return Ok(copy);
        }
        let (copy, _) = claim(&unsaved_dir().join(self.file.file_name().unwrap_or_default()), &[])?;
        if let Err(e) = write_atomic(&copy, &md) {
            let _ = std::fs::remove_file(&copy);
            return Err(e);
        }
        self.rescued = Some(copy.clone());
        self.rescued_text = md;
        Ok(copy)
    }

    fn write_changes(&mut self) -> Result<Saved, String> {
        let disk = match std::fs::read_to_string(&self.file) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("{}: {e}", self.file.display())),
        };
        if self.source.is_empty() {
            // Never read nor written: whatever is already there is not ours to replace.
            let md = self.generate();
            let copy = match disk {
                Some(d) if d != md => Some(self.keep_copy(&d)?),
                _ => None,
            };
            self.write(md)?;
            return Ok(copy.map_or(Saved::Written, Saved::Conflict));
        }
        let base = Meeting::parse(&self.file, &self.source).canonical();
        let ours = self.canonical();
        let changed = ours != base;
        let Some(disk) = disk else {
            if !changed {
                return Ok(Saved::Unchanged);
            }
            let copy = if self.replaces_outside {
                make_folder(self.file.parent().unwrap_or(Path::new("")))?;
                Some(self.keep_replaced()?)
            } else {
                None
            };
            self.write(self.to_markdown())?;
            return Ok(copy.map_or(Saved::Recreated, Saved::Conflict));
        };
        if disk == self.source {
            if !changed {
                return Ok(Saved::Unchanged);
            }
            let copy = if self.replaces_outside { Some(self.keep_replaced()?) } else { None };
            self.write(self.to_markdown())?;
            return Ok(copy.map_or(Saved::Written, Saved::Conflict));
        }
        if !is_session(&disk) {
            // No longer a session (or cut short mid-write): never take it in.
            if !changed {
                return Ok(Saved::Unchanged);
            }
            let mut copy = self.keep_copy(&disk)?;
            if self.replaces_outside {
                copy = self.keep_replaced()?;
            }
            self.write(self.to_markdown())?;
            return Ok(Saved::Conflict(copy));
        }
        let outside = Meeting::parse(&self.file, &disk);
        if !changed {
            *self = outside;
            return Ok(Saved::Reloaded);
        }
        let theirs = outside.canonical();
        // What was replaced here is in the file too, unless they changed it again.
        let mut conflict = self.replaces_outside;
        macro_rules! merge {
            ($($field:ident),*) => {$(
                if ours.$field == base.$field {
                    self.$field = outside.$field.clone();
                } else if theirs.$field != base.$field && theirs.$field != ours.$field {
                    conflict = true;
                }
            )*};
        }
        merge!(title, mode, subject, date, duration_ms, notes, summary, summary_by, incomplete, review, questions, lines);
        let copy = if conflict { Some(self.keep_copy(&disk)?) } else { None };
        self.replaces_outside = false;
        // From here the outside version is the base: it is merged in, or safe in the copy.
        self.source = disk;
        let md = self.to_markdown();
        if md != self.source {
            self.write(md)?;
        }
        Ok(copy.map_or(Saved::Written, Saved::Conflict))
    }

    /// Keeps the file as last read or written, with the outside text that was replaced here.
    fn keep_replaced(&mut self) -> Result<PathBuf, String> {
        let copy = self.keep_copy(&self.source)?;
        self.replaces_outside = false;
        Ok(copy)
    }

    /// Writes `text`, an outside version of this session, next to it.
    fn keep_copy(&self, text: &str) -> Result<PathBuf, String> {
        let stem = self.file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let wanted = self.file.with_file_name(format!("{stem} (conflict).md"));
        let copy = unique_path(&wanted, Path::new(""), &[]);
        std::fs::write(&copy, text).map_err(|e| {
            let _ = std::fs::remove_file(&copy); // cut short (a full disk): the next try makes another
            format!("{}: {e}", copy.display())
        })?;
        Ok(copy)
    }

    fn write(&mut self, md: String) -> Result<(), String> {
        write_atomic(&self.file, &md)?;
        self.source = md;
        Ok(())
    }

    /// The path the session belongs at: `<notes_dir>/<Subject>/<YYYY-MM-DD> <Title>.md`
    /// (no subject folder without a subject), before any ` (2)` suffix.
    pub fn ideal_path(&self, notes_dir: &Path) -> PathBuf {
        let day: String = self.date.chars().take(10).collect();
        let day = if day.len() == 10 && day.chars().all(|c| c.is_ascii_digit() || c == '-') { day } else { chrono::Local::now().format("%Y-%m-%d").to_string() };
        let title = sanitize_name(&self.title, TITLE_MAX);
        let title = if title.is_empty() { "Untitled".to_string() } else { title };
        subject_dir(notes_dir, &self.subject).join(format!("{day} {title}.md"))
    }

    /// Moves the session to where it belongs ([`Meeting::ideal_path`], made unique against disk
    /// and `taken`). Returns the old path when it moved, `None` when it was already there.
    /// The new file is written completely before the old one is removed; on any error the
    /// session stays at its old path, untouched.
    pub fn relocate(&mut self, notes_dir: &Path, taken: &[PathBuf]) -> Result<Option<PathBuf>, String> {
        let target = unique_path(&self.ideal_path(notes_dir), &self.file, taken);
        if target == self.file {
            return Ok(None);
        }
        // The move rewrites the file: only from the version this session knows.
        match std::fs::read_to_string(&self.file) {
            Ok(disk) if !self.source.is_empty() && disk != self.source => return Err(format!("{} changed outside Hushnote", self.file.display())),
            // Removed outside: there is nothing to move.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.source.is_empty() => return Ok(None),
            _ => {}
        }
        let md = self.to_markdown();
        let old = std::mem::replace(&mut self.file, target.clone());
        if let Err(e) = self.write(md) {
            self.file = old;
            let _ = std::fs::remove_file(&target);
            return Err(e);
        }
        match std::fs::remove_file(&old) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // Don't leave two copies: back out.
                let _ = std::fs::remove_file(&target);
                self.file = old.clone();
                return Err(format!("{}: {e}", old.display()));
            }
        }
        // A subject folder left empty goes away (never the notes folder; fails if not empty).
        if let Some(parent) = old.parent().filter(|p| *p != notes_dir) {
            let _ = std::fs::remove_dir(parent);
        }
        Ok(Some(old))
    }

    pub fn parse(file: &Path, md: &str) -> Meeting {
        let mut m = Meeting { file: file.to_path_buf(), source: md.to_string(), ..Default::default() };
        let md = &normalize(md);
        let mut body = md.as_str();
        if let Some(rest) = md.strip_prefix("---\n") {
            if let Some(end) = rest.find("\n---\n") {
                for line in rest[..end].lines() {
                    // Indented lines belong to the user's own nested keys.
                    let Some((k, v)) = line.split_once(':').filter(|_| !line.starts_with([' ', '\t'])) else { continue };
                    let v = v.trim().trim_matches('"').to_string();
                    match k.trim() {
                        "title" => m.title = v,
                        "date" => m.date = v,
                        "duration" => m.duration_ms = parse_clock(&v).unwrap_or(0),
                        "mode" => m.mode = Mode::parse(&v),
                        "subject" => m.subject = v,
                        "summary_by" => m.summary_by = v,
                        "incomplete" => m.incomplete = v.eq_ignore_ascii_case("true"),
                        _ => {}
                    }
                }
                body = &rest[end + 5..];
            }
        }
        // A section runs until the next marker of any kind.
        let (_, chunks) = split_sections(body);
        let section = |start: &str| -> String {
            let chunk = chunks.iter().find(|(rank, _)| MARKERS[*rank] == start);
            chunk.map_or_else(String::new, |(_, text)| text[start.len()..].trim().to_string())
        };
        m.notes = section(NOTES).trim_start_matches("## My notes").trim().to_string();
        m.summary = section(SUMMARY);
        m.review = parse_cards(&section(REVIEW));
        m.questions = parse_questions(&section(QUESTIONS));
        for line in section(TRANSCRIPT).lines() {
            // - **[01:05] You:** text
            let Some(rest) = line.strip_prefix("- **[") else { continue };
            let Some((time, rest)) = rest.split_once("] ") else { continue };
            let Some((who, text)) = rest.split_once(":** ") else { continue };
            m.lines.push(Line {
                speaker: Speaker::from_name(who),
                t_ms: parse_clock(time).unwrap_or(0),
                text: text.to_string(),
            });
        }
        if m.title.is_empty() {
            m.title = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        m
    }

    #[cfg(test)]
    pub fn load(file: &Path) -> Option<Meeting> {
        std::fs::read_to_string(file).ok().map(|md| Meeting::parse(file, &md))
    }
}

/// Text that can go inside a section: a marker in it (a session file pasted into the notes, say)
/// would be read back as a section of this one, hiding the real ones after it.
fn unmarked(text: &str) -> String {
    text.replace("<!-- hushnote:", "<!-- hushnote ")
}

/// Continuation lines of a multi-line text are indented two spaces, under the bullet; blank
/// lines are dropped so the item stays one block.
fn indent(text: &str) -> String {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n  ")
}

/// Reads back `- **Q:** …` / `  **A:** …` items, with indented continuation lines.
fn parse_cards(section: &str) -> Vec<Card> {
    let mut cards: Vec<Card> = Vec::new();
    let mut in_answer = false;
    for line in section.lines() {
        if let Some(q) = line.strip_prefix("- **Q:**") {
            cards.push(Card { question: q.trim().to_string(), answer: String::new() });
            in_answer = false;
        } else if let Some(a) = line.trim_start().strip_prefix("**A:**").filter(|_| line.starts_with(' ')) {
            if let Some(c) = cards.last_mut() {
                c.answer = a.trim().to_string();
                in_answer = true;
            }
        } else if line.starts_with("  ") && !line.trim().is_empty() {
            if let Some(c) = cards.last_mut() {
                let field = if in_answer { &mut c.answer } else { &mut c.question };
                field.push('\n');
                field.push_str(line.trim());
            }
        }
    }
    cards.retain(|c| !c.question.is_empty() && !c.answer.is_empty());
    cards
}

impl Turn {
    /// The question on one line, plus ` · all <subject> classes` when it was about the subject.
    pub fn heading(&self) -> String {
        let q = self.question.split_whitespace().collect::<Vec<_>>().join(" ");
        let scope = self.scope.split_whitespace().collect::<Vec<_>>().join(" ");
        if scope.is_empty() { q } else { format!("{q}{SCOPE_SEP}{scope}{SCOPE_END}") }
    }
}

/// Headings inside an answer are pushed down to level 4 or deeper, so that the only level-3
/// headings in the section are the turns' own questions. Those already there stay: a file read
/// back and written again must not change.
pub fn lower_headings(answer: &str) -> String {
    answer
        .trim()
        .lines()
        .map(|l| {
            let hashes = l.len() - l.trim_start_matches('#').len();
            if (1..=3).contains(&hashes) && l[hashes..].starts_with(' ') { format!("{}{}", "#".repeat(hashes + 3), &l[hashes..]) } else { l.to_string() }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Reads back the `### question` turns; a turn runs to the next line starting with `### `.
fn parse_questions(section: &str) -> Vec<Turn> {
    let mut turns: Vec<Turn> = Vec::new();
    let mut answer = String::new();
    let close = |turns: &mut Vec<Turn>, answer: &mut String| {
        if let Some(t) = turns.last_mut() {
            t.answer = answer.trim().to_string();
        }
        answer.clear();
    };
    for line in section.lines() {
        if let Some(h) = line.strip_prefix("### ") {
            close(&mut turns, &mut answer);
            let h = h.trim();
            let (question, scope) = match h.rsplit_once(SCOPE_SEP) {
                Some((q, s)) if s.ends_with(SCOPE_END) && s.len() > SCOPE_END.len() => (q, &s[..s.len() - SCOPE_END.len()]),
                _ => (h, ""),
            };
            turns.push(Turn { question: question.trim().to_string(), answer: String::new(), scope: scope.trim().to_string() });
        } else if !turns.is_empty() {
            answer.push_str(line);
            answer.push('\n');
        }
    }
    close(&mut turns, &mut answer);
    turns.retain(|t| !t.question.is_empty());
    turns
}

fn parse_clock(s: &str) -> Option<u64> {
    let parts: Vec<u64> = s.split(':').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let secs = parts.iter().fold(0, |acc, p| acc * 60 + p);
    Some(secs * 1000)
}

/// Whether a Markdown file is a Hushnote session: a line of it starts one of our section
/// markers (every version has written them). Anything else in the folder (the user's own notes
/// in an Obsidian vault, dated or not) is not ours.
pub fn is_session(md: &str) -> bool {
    md.lines().any(|l| l.trim_start().starts_with("<!-- hushnote:"))
}

// ---- Rewriting a file without losing what is in it ---------------------------------------------

/// Without byte order mark and with Unix line ends.
fn normalize(md: &str) -> String {
    md.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// The front matter lines (without the `---`) and the rest.
fn split_front_matter(md: &str) -> (Option<&str>, &str) {
    match md.strip_prefix("---\n").and_then(|rest| rest.find("\n---\n").map(|end| (&rest[..end], &rest[end + 5..]))) {
        Some((front, body)) => (Some(front), body),
        None => (None, md),
    }
}

/// The text before the first marker, and one chunk per marker (its index in `MARKERS`, and the
/// text from the marker to the next one). Only a line that starts with a marker counts.
fn split_sections(body: &str) -> (&str, Vec<(usize, &str)>) {
    let mut at: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    for line in body.split_inclusive('\n') {
        let text = line.trim_start();
        if let Some(rank) = MARKERS.iter().position(|m| text.starts_with(m)) {
            at.push((start + line.len() - text.len(), rank));
        }
        start += line.len();
    }
    let first = at.first().map_or(body.len(), |a| a.0);
    let chunks = at.iter().enumerate().map(|(n, &(i, rank))| (rank, &body[i..at.get(n + 1).map_or(body.len(), |next| next.0)])).collect();
    (&body[..first], chunks)
}

const FRONT_KEYS: [&str; 7] = ["title", "date", "duration", "mode", "subject", "summary_by", "incomplete"];

/// The line of the top-level key `key`.
fn front_line<'a>(front: &'a str, key: &str) -> Option<&'a str> {
    front.lines().find(|l| front_key(l) == Some(key))
}

fn front_key(line: &str) -> Option<&str> {
    line.split_once(':').filter(|_| !line.starts_with([' ', '\t'])).map(|(k, _)| k.trim_end())
}

/// The lines of a list section that `parse` skips: what the user added there.
fn own_lines(rank: usize, chunk: &str) -> Vec<&str> {
    let mut inside = false;
    chunk
        .lines()
        .skip(1)
        .filter(|line| {
            let heading = ["## Review questions", "## Questions I asked", "## Transcript"].contains(&line.trim_end());
            let ours = match MARKERS[rank] {
                REVIEW => {
                    inside = line.starts_with("- **Q:**") || (inside && line.starts_with(' '));
                    inside
                }
                QUESTIONS => {
                    inside |= line.starts_with("### ");
                    inside
                }
                TRANSCRIPT => {
                    line.trim_end() == INCOMPLETE
                        || (line.starts_with("- **[") && line.contains("] ") && line.contains(":** "))
                }
                _ => true,
            };
            !ours && !heading && !line.trim().is_empty()
        })
        .collect()
}

/// The transcript section with the [`INCOMPLETE`] notice under its heading, or without it.
fn set_notice(chunk: &str, on: bool) -> String {
    let is_notice = |l: &str| l.trim_end() == INCOMPLETE;
    if !on {
        return chunk.split_inclusive('\n').filter(|l| !is_notice(l)).collect();
    }
    if chunk.lines().any(is_notice) {
        return chunk.to_string();
    }
    let mut lines = chunk.split_inclusive('\n');
    let mut head = lines.next().unwrap_or_default().to_string();
    let mut rest: String = lines.collect();
    let blank = rest.len() - rest.trim_start_matches('\n').len();
    if rest[blank..].lines().next().is_some_and(|l| l.trim_end() == "## Transcript") {
        let end = rest[blank..].find('\n').map_or(rest.len(), |n| blank + n + 1);
        head.push_str(&rest[..end]);
        rest = rest[end..].to_string();
    }
    format!("{}\n\n{INCOMPLETE}\n\n{}", head.trim_end(), rest.trim_start_matches('\n'))
}

/// `m` written over `source`: only what differs from what `source` says is rewritten.
fn merge_markdown(source: &str, m: &Meeting) -> String {
    let base = Meeting::parse(&m.file, source).canonical();
    let now = m.canonical();
    let (old_md, new_md) = (base.generate(), m.generate());
    let (old_front, new_front) = (split_front_matter(&old_md).0.unwrap_or(""), split_front_matter(&new_md).0.unwrap_or(""));
    let (front, body) = split_front_matter(source);

    let changed = |key: &str| front_line(old_front, key) != front_line(new_front, key);
    let mut lines: Vec<&str> = Vec::new();
    match front {
        Some(front) => {
            for line in front.lines() {
                match front_key(line).filter(|k| FRONT_KEYS.contains(k) && changed(k)) {
                    Some(key) => lines.extend(front_line(new_front, key)),
                    None => lines.push(line),
                }
            }
            lines.extend(FRONT_KEYS.iter().filter(|k| changed(k) && front_line(front, k).is_none()).filter_map(|k| front_line(new_front, k)));
        }
        None => lines.extend(new_front.lines()),
    }
    let mut out = format!("---\n{}\n---\n", lines.join("\n"));

    let (preamble, chunks) = split_sections(body);
    if front.is_none() {
        out.push('\n');
    }
    let old_title = format!("# {}", base.title);
    for line in preamble.split_inclusive('\n') {
        if base.title != now.title && line.trim_end() == old_title {
            out.push_str(&format!("# {}\n", m.title));
        } else {
            out.push_str(line);
        }
    }

    let (_, fresh) = split_sections(split_front_matter(&new_md).1);
    let differs = |rank: usize| match MARKERS[rank] {
        NOTES => base.notes != now.notes,
        SUMMARY => base.summary != now.summary,
        REVIEW => base.review != now.review,
        QUESTIONS => base.questions != now.questions,
        _ => base.lines != now.lines || base.incomplete != now.incomplete,
    };
    let mut sections: Vec<(usize, String)> = Vec::new();
    for (rank, chunk) in chunks {
        let repeated = sections.iter().any(|s| s.0 == rank);
        if repeated || !differs(rank) {
            sections.push((rank, chunk.to_string()));
            continue;
        }
        let new = fresh.iter().find(|f| f.0 == rank).map(|f| f.1);
        // Lines only added to the transcript: append them, leaving the rest as it is. What the
        // person changed there (a speaker's name, a comment between two phrases) stays.
        if MARKERS[rank] == TRANSCRIPT && now.lines.starts_with(&base.lines) {
            if let Some(new) = new {
                let chunk = if base.incomplete == now.incomplete { chunk.to_string() } else { set_notice(chunk, now.incomplete) };
                if now.lines.len() == base.lines.len() {
                    sections.push((rank, chunk));
                    continue;
                }
                let added: String = new.lines().filter(|l| l.starts_with("- **[")).skip(base.lines.len()).map(|l| format!("{l}\n")).collect();
                let gap = if base.lines.is_empty() { "\n\n" } else { "\n" };
                sections.push((rank, format!("{}{gap}{added}", chunk.trim_end())));
                continue;
            }
        }
        let own = own_lines(rank, chunk);
        let mut text = new.map_or_else(String::new, str::to_string);
        if !own.is_empty() {
            if text.is_empty() {
                text = format!("{}\n", MARKERS[rank]);
            }
            text = format!("{}\n\n{}\n\n", text.trim_end(), own.join("\n"));
        }
        sections.push((rank, text));
    }
    for (rank, chunk) in fresh {
        if differs(rank) && !sections.iter().any(|s| s.0 == rank) {
            let at = sections.iter().position(|s| s.0 > rank).unwrap_or(sections.len());
            sections.insert(at, (rank, chunk.to_string()));
        }
    }
    for (_, text) in sections {
        if !text.is_empty() && !out.ends_with('\n') {
            out.push_str("\n\n");
        }
        out.push_str(&text);
    }
    out
}

/// The folder name that holds the exports, which is never a subject folder.
const EXPORTS_DIR: &str = "exports";

/// The saved sessions, newest first by date (ties: the later path first). Reads the notes
/// folder and one level of subfolders (one per subject), skipping `exports/`, hidden folders
/// and files that are not Hushnote sessions.
pub fn list(dir: &Path) -> Vec<Meeting> {
    let seen = *folders().get_or_insert_default().entry(dir.to_path_buf()).or_default();
    if let Some(id) = folder_id(dir, seen) {
        if seen != Some(id) {
            folders().get_or_insert_default().insert(dir.to_path_buf(), Some(id));
        }
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let collect = |d: &Path, files: &mut Vec<PathBuf>| {
        let Ok(entries) = std::fs::read_dir(d) else { return Vec::new() };
        let mut subdirs = Vec::new();
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if name != EXPORTS_DIR {
                    subdirs.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "md") {
                files.push(path);
            }
        }
        subdirs
    };
    for sub in collect(dir, &mut files) {
        collect(&sub, &mut files);
    }
    let mut found: Vec<Meeting> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok().filter(|md| is_session(md)).map(|md| Meeting::parse(f, &md))).collect();
    found.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.file.cmp(&a.file)));
    found
}

/// A name that is safe as a file or folder name on Linux, macOS and Windows: no
/// `/ \ : * ? " < > |`, no control characters, spaces collapsed, no leading dots (hidden) and
/// no trailing dots or spaces, at most `max` characters. May come back empty.
pub fn sanitize_name(s: &str, max: usize) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = collapsed.chars().take(max).collect();
    cut.trim_start_matches('.').trim_end_matches(['.', ' ']).trim_start().to_string()
}

const FOLDER_MAX: usize = 60;
const TITLE_MAX: usize = 80;

/// The folder for a subject: `<notes_dir>/<Subject>`, or the notes folder itself when there is
/// no subject (or it sanitizes to nothing). An existing folder whose name matches loosely
/// (case and spacing ignored, same as `subject_key`) is reused, so "calculus i" and
/// "Calculus I" share one.
pub fn subject_dir(notes_dir: &Path, subject: &str) -> PathBuf {
    let mut name = sanitize_name(subject, FOLDER_MAX);
    if name.is_empty() {
        return notes_dir.to_path_buf();
    }
    if subject_key(&name) == EXPORTS_DIR {
        name.push_str(" notes");
    }
    let key = subject_key(&name);
    let mut existing: Vec<String> = std::fs::read_dir(notes_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && subject_key(n) == key)
        .collect();
    existing.sort();
    notes_dir.join(existing.into_iter().next().unwrap_or(name))
}

/// Picks `path`, or `<stem> (2).md`, `(3)`… when it is taken: by a file on disk or by one of
/// `taken` (other sessions in memory). `current` is the session's own file, which is never a
/// collision with itself.
pub fn unique_path(path: &Path, current: &Path, taken: &[PathBuf]) -> PathBuf {
    let free = |p: &Path| p == current || (!p.exists() && !taken.iter().any(|t| t == p));
    if free(path) {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new(""));
    (2..).map(|n| dir.join(format!("{stem} ({n}).md"))).find(|p| free(p)).unwrap()
}

/// Whether the session at `file` may be moved now: not while it is recording, finishing, or
/// has a summary, review or question running. `busy` lists the files those things work on.
pub fn may_relocate(file: &Path, busy: &[Option<&Path>]) -> bool {
    !busy.iter().flatten().any(|b| *b == file)
}

/// A subject compared loosely: trimmed, inner spaces collapsed, case ignored.
pub fn subject_key(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// What kind of sidebar group a notebook is: a subject, or one of the two catch-alls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Notebook,
    /// Meetings (no subject).
    Meetings,
    /// Classes without a subject.
    Unsorted,
}

/// A sidebar group: indices into the slice given to [`notebooks`], in display order.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub kind: GroupKind,
    /// The heading: the subject as the most recent session spells it.
    pub title: String,
    /// Stable identity for open/closed state: the `subject_key`, or a reserved value that no
    /// subject key can equal (it starts with a NUL).
    pub key: String,
    pub indices: Vec<usize>,
}

pub const MEETINGS_KEY: &str = "\0meetings";
pub const UNSORTED_KEY: &str = "\0unsorted";

/// Groups the sessions into notebooks.
///
/// - One notebook per subject (matched with `subject_key`: case and spacing ignored), titled
///   with the subject of its most recent session. Notebooks go by their latest activity, the
///   newest first, and inside one the sessions run oldest to newest.
/// - After the notebooks, "Meetings" (sessions with no subject that are meetings) and
///   "Unsorted classes" (classes with no subject), each only when it has something, newest
///   first. If a subject is called the same, their title says "(no subject)".
/// - "Recent" is the session date; ties keep the slice order (which is newest first).
pub fn notebooks(meetings: &[Meeting]) -> Vec<Group> {
    let mut recent: Vec<usize> = (0..meetings.len()).collect();
    recent.sort_by(|&a, &b| meetings[b].date.cmp(&meetings[a].date).then(a.cmp(&b)));
    let mut books: Vec<Group> = Vec::new();
    let loose = |kind, title: &str, key: &str| Group { kind, title: title.into(), key: key.into(), indices: Vec::new() };
    let (mut plain, mut unsorted) = (loose(GroupKind::Meetings, "Meetings", MEETINGS_KEY), loose(GroupKind::Unsorted, "Unsorted classes", UNSORTED_KEY));
    for i in recent {
        let m = &meetings[i];
        let key = subject_key(&m.subject);
        if key.is_empty() {
            match m.mode {
                Mode::Class => unsorted.indices.push(i),
                Mode::Meeting => plain.indices.push(i),
            }
        } else if let Some(g) = books.iter_mut().find(|g| g.key == key) {
            g.indices.push(i);
        } else {
            let title = m.subject.split_whitespace().collect::<Vec<_>>().join(" ");
            books.push(Group { kind: GroupKind::Notebook, title, key, indices: vec![i] });
        }
    }
    for g in &mut books {
        g.indices.reverse();
    }
    // The titles are shown in the sidebar and name the exports: no two groups share one.
    for g in [&mut plain, &mut unsorted] {
        if books.iter().any(|b| b.key == subject_key(&g.title)) {
            g.title.push_str(" (no subject)");
        }
    }
    books.extend([plain, unsorted].into_iter().filter(|g| !g.indices.is_empty()));
    books
}

/// Whether a session belongs to the subject being filtered on (`None` shows everything).
pub fn matches_subject(m: &Meeting, filter: Option<&str>) -> bool {
    filter.is_none_or(|f| subject_key(&m.subject) == subject_key(f))
}

// ---- Notebook covers: previews, tasks, order ---------------------------------------------------

/// A line of Markdown as plain text: no heading marks, list or checkbox markers, emphasis,
/// backticks or link targets.
pub fn strip_markdown(line: &str) -> String {
    let mut l = line.trim();
    while let Some(rest) = l.strip_prefix('#') {
        l = rest;
    }
    let mut l = l.trim_start();
    for marker in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ ", "> "] {
        if let Some(rest) = l.strip_prefix(marker) {
            l = rest.trim_start();
            break;
        }
    }
    // "1. " and "2) "
    let digits = l.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 4 && (l[digits..].starts_with(". ") || l[digits..].starts_with(") ")) {
        l = l[digits + 2..].trim_start();
    }
    let mut out = String::with_capacity(l.len());
    let mut rest = l;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("**") || rest.starts_with("__") {
            rest = &rest[2..];
        } else if c == '`' {
            rest = &rest[1..];
        } else if c == '[' {
            // [text](target) keeps the text
            if let Some((text, after)) = rest[1..].split_once("](") {
                if let Some((_, tail)) = after.split_once(')') {
                    out.push_str(text);
                    rest = tail;
                    continue;
                }
            }
            out.push(c);
            rest = &rest[1..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The non-empty lines of the sections of `summary`, each with its lowercased heading (without
/// `#` or `**`). Text before the first heading is a section with the heading "".
fn summary_sections(summary: &str) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![(String::new(), Vec::new())];
    for raw in summary.lines() {
        let l = raw.trim();
        if l.starts_with('#') {
            out.push((l.trim_start_matches('#').replace("**", "").trim().to_lowercase(), Vec::new()));
        } else if !l.is_empty() {
            out.last_mut().unwrap().1.push(l.to_string());
        }
    }
    out.retain(|(h, lines)| !h.is_empty() || !lines.is_empty());
    out
}

/// Up to `max` short lines that say what a session is about, for the sheets of a notebook:
/// the bullets of the "Ideas clave" / "Key takeaways" section of a class summary, else those of
/// the first section (Key points…) or, without a summary, the start of the notes, or of the transcript. Markdown is stripped.
pub fn preview_lines(m: &Meeting, max: usize) -> Vec<String> {
    let clean = |lines: Vec<String>| -> Vec<String> { lines.into_iter().map(|l| strip_markdown(&l)).filter(|l| !l.is_empty()).take(max).collect() };
    if !m.summary.trim().is_empty() {
        let is_bullet = |l: &str| l.starts_with("- ") || l.starts_with("* ");
        let sections = summary_sections(&m.summary);
        let takeaways = sections.iter().find(|(h, lines)| matches!(h.as_str(), "ideas clave" | "key takeaways") && lines.iter().any(|l| is_bullet(l)));
        let section = takeaways.or(sections.first()).map(|(_, lines)| lines.clone()).unwrap_or_default();
        let bullets: Vec<String> = section.iter().filter(|l| is_bullet(l)).cloned().collect();
        let got = clean(if bullets.is_empty() { section } else { bullets });
        if !got.is_empty() {
            return got;
        }
    }
    if !m.notes.trim().is_empty() {
        let got = clean(m.notes.lines().map(str::to_string).collect());
        if !got.is_empty() {
            return got;
        }
    }
    clean(m.lines.iter().map(|l| l.text.clone()).collect())
}

/// A `- [ ] text · due` line of a summary: whether it is done, the text without backticks, and
/// the due day (the part after the last " · ", when it is short).
pub fn parse_task(raw: &str) -> Option<(bool, String, Option<String>)> {
    let l = raw.trim_start();
    let (done, t) = l.strip_prefix("- [ ] ").map(|t| (false, t)).or_else(|| l.strip_prefix("- [x] ").or_else(|| l.strip_prefix("- [X] ")).map(|t| (true, t)))?;
    let (text, due) = match t.rsplit_once(" · ") {
        Some((head, due)) if due.chars().count() <= 14 && !due.trim().is_empty() => (head.to_string(), Some(due.trim().to_string())),
        _ => (t.to_string(), None),
    };
    Some((done, text.replace('`', ""), due))
}

/// An open task of a session, where to find it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTask {
    /// Index of the session in the slice given.
    pub session: usize,
    /// The line of the summary, for ticking it.
    pub line: usize,
    pub text: String,
    pub due: Option<String>,
}

/// The unchecked tasks of the sessions at `indices`, in the order of `indices` and then of the
/// summary.
pub fn open_tasks(meetings: &[Meeting], indices: &[usize]) -> Vec<OpenTask> {
    let mut out = Vec::new();
    for &i in indices {
        let Some(m) = meetings.get(i) else { continue };
        for (line, raw) in m.summary.lines().enumerate() {
            if let Some((false, text, due)) = parse_task(raw) {
                out.push(OpenTask { session: i, line, text, due });
            }
        }
    }
    out
}

/// The sessions at `indices` oldest first (a notebook reads like a notebook). Equal dates keep
/// the reverse of the slice order, which is newest first.
pub fn chronological(meetings: &[Meeting], indices: &[usize]) -> Vec<usize> {
    let mut v = indices.to_vec();
    v.sort_by(|&a, &b| meetings[a].date.cmp(&meetings[b].date).then(b.cmp(&a)));
    v
}

/// The `n` most recent sessions at `indices`, newest first.
pub fn most_recent(meetings: &[Meeting], indices: &[usize], n: usize) -> Vec<usize> {
    let mut v = chronological(meetings, indices);
    v.reverse();
    v.truncate(n);
    v
}

/// "3 classes · 2 due", "6 sessions" or "1 class": what a notebook's card says under its name.
/// Open tasks are counted for notebooks and unsorted classes, not for Meetings.
pub fn group_summary(meetings: &[Meeting], g: &Group) -> String {
    let n = g.indices.len();
    let all_classes = g.indices.iter().all(|&i| meetings[i].mode == Mode::Class);
    let noun = match (all_classes, n) {
        (true, 1) => "class",
        (true, _) => "classes",
        (false, 1) => "session",
        (false, _) => "sessions",
    };
    let mut out = format!("{n} {noun}");
    if g.kind != GroupKind::Meetings {
        let due = open_tasks(meetings, &g.indices).len();
        if due > 0 {
            out.push_str(&format!(" · {due} due"));
        }
    }
    out
}

/// The flashcards of the sessions at `indices` as `(session, card)` pairs: classes oldest
/// first, and each class's cards in their own order.
pub fn review_deck(meetings: &[Meeting], indices: &[usize]) -> Vec<(usize, usize)> {
    chronological(meetings, indices).into_iter().flat_map(|i| (0..meetings[i].review.len()).map(move |c| (i, c))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_markdown() {
        let m = Meeting {
            file: PathBuf::from("/tmp/x.md"),
            title: "Planning \"Q1\"".into(),
            mode: Mode::Class,
            subject: "Calculus I: \"limits\"".into(),
            date: "2026-11-17 16:30".into(),
            duration_ms: 125_000,
            notes: "- review the budget\n- call Ana".into(),
            summary: "## Summary\nWe talked about the budget.\n\n## Action items\n- [ ] Call Ana".into(),
            summary_by: "Claude".into(),
            review: vec![
                Card { question: "What is a limit?".into(), answer: "The value f(x) approaches.".into() },
                Card { question: "Define the derivative:\nuse the limit".into(), answer: "- slope of the tangent\n- rate of change\n\nExample: f(x)=x^2".into() },
            ],
            questions: Vec::new(),
            lines: vec![
                Line { speaker: Speaker::Me, t_ms: 5_000, text: "Hi, shall we start?".into() },
                Line { speaker: Speaker::Them, t_ms: 65_000, text: "Yes: the budget first.".into() },
            ],
            incomplete: false,
            source: String::new(),
            rescued: None,
            rescued_text: String::new(),
            replaces_outside: false,
        };
        let back = Meeting::parse(&m.file, &m.to_markdown());
        assert_eq!(back.title, "Planning 'Q1'");
        assert_eq!(back.date, m.date);
        assert_eq!(back.duration_ms, m.duration_ms);
        assert_eq!(back.notes, m.notes);
        assert_eq!(back.summary, m.summary);
        assert_eq!(back.summary_by, m.summary_by);
        assert_eq!(back.mode, Mode::Class);
        assert_eq!(back.subject, "Calculus I: 'limits'");
        assert_eq!(back.lines, m.lines);
        // Blank lines inside an answer are dropped; everything else comes back as written.
        assert_eq!(back.review[0], m.review[0]);
        assert_eq!(back.review[1].question, "Define the derivative:\nuse the limit");
        assert_eq!(back.review[1].answer, "- slope of the tangent\n- rate of change\nExample: f(x)=x^2");
        assert!(!back.summary.contains("Review questions"), "the summary stops at the review marker");
    }

    #[test]
    fn the_review_section_is_only_written_when_there_is_one() {
        let mut m = Meeting { title: "T".into(), ..Default::default() };
        assert!(!m.to_markdown().contains("hushnote:review"));
        m.review.push(Card { question: "q".into(), answer: "a".into() });
        let md = m.to_markdown();
        assert!(md.contains("<!-- hushnote:review -->\n## Review questions\n\n- **Q:** q\n  **A:** a\n"));
        assert!(md.find(REVIEW).unwrap() < md.find(TRANSCRIPT).unwrap());
    }

    /// Files saved before modes existed have no `mode:` line and must load as meetings.
    #[test]
    fn old_files_without_a_mode_load_as_meetings() {
        let old = "---\ntitle: \"Weekly sync\"\ndate: 2026-11-17 10:00\nduration: 47:00\nsummary_by: Claude\n---\n\n# Weekly sync\n\n\
                   <!-- hushnote:notes -->\n## My notes\n\nhi\n\n<!-- hushnote:summary -->\n## Key points\n- x\n\n<!-- hushnote:transcript -->\n## Transcript\n\n\
                   - **[00:05] You:** hello\n";
        let m = Meeting::parse(Path::new("/tmp/old.md"), old);
        assert_eq!(m.mode, Mode::Meeting);
        assert_eq!(m.title, "Weekly sync");
        assert_eq!(m.summary_by, "Claude");
        assert_eq!(m.lines.len(), 1);
        assert!(m.review.is_empty());
        assert_eq!(m.subject, "");
        assert_eq!(m.summary, "## Key points\n- x");
        // An unknown value is not an error either.
        assert_eq!(Mode::parse("workshop"), Mode::Meeting);
        assert_eq!(Mode::parse("class"), Mode::Class);
        assert!(!m.incomplete, "files from before this flag load as complete");
    }

    #[test]
    fn an_unfinished_transcript_is_said_in_the_session() {
        let mut m = Meeting { title: "T".into(), date: "2026-11-17 10:00".into(), ..Default::default() };
        assert!(!m.to_markdown().contains("incomplete"));
        assert!(!m.to_markdown().contains(INCOMPLETE));
        m.incomplete = true;
        m.lines.push(Line { speaker: Speaker::Me, t_ms: 5_000, text: "hello".into() });
        let md = m.to_markdown();
        assert!(md.contains("\nincomplete: true\n"), "{md}");
        assert!(md.contains(INCOMPLETE), "{md}");
        let back = Meeting::parse(Path::new("/tmp/x.md"), &md);
        assert!(back.incomplete);
        assert_eq!(back.lines, m.lines);
        // Saving again keeps one copy of the notice.
        m.source = md;
        m.notes = "later".into();
        let again = m.to_markdown();
        assert_eq!(again.matches(INCOMPLETE).count(), 1, "{again}");
        assert!(again.contains("incomplete: true"));
        // Marking a session that was already saved writes the notice into the transcript.
        let mut later = Meeting {
            title: "T".into(),
            date: "2026-11-17 10:00".into(),
            source: Meeting { title: "T".into(), date: "2026-11-17 10:00".into(), ..Default::default() }.to_markdown(),
            ..Default::default()
        };
        later.incomplete = true;
        let marked = later.to_markdown();
        assert!(marked.contains(INCOMPLETE), "{marked}");
        assert!(marked.contains("incomplete: true"), "{marked}");
    }

    #[test]
    fn marking_a_transcript_incomplete_keeps_what_the_person_wrote_in_it() {
        let dir = std::env::temp_dir().join(format!("hushnote-notice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let line = |t_ms, text: &str| Line { speaker: Speaker::Me, t_ms, text: text.into() };
        for heading in ["## Transcript\n\n", "", "## Lo que dijimos\n\n"] {
            let file = dir.join("a.md");
            let mut m = Meeting { file: file.clone(), title: "T".into(), date: "2026-11-17 10:00".into(), lines: vec![line(1_000, "one"), line(2_000, "two")], ..Default::default() };
            let edited = "- **[00:01] Ana:** one\n\n### Budget\n\nask Luis about this\n\n- **[00:02] Luis:** two\n";
            let md = m.generate();
            let (before, _) = md.split_once("## Transcript").unwrap();
            std::fs::write(&file, format!("{before}{heading}{edited}")).unwrap();

            // Marked with nothing new, then with a phrase, then both at once.
            m = Meeting::load(&file).unwrap();
            m.incomplete = true;
            m.save().unwrap();
            let marked = std::fs::read_to_string(&file).unwrap();
            assert_eq!(marked.matches(INCOMPLETE).count(), 1, "{marked}");
            assert!(marked.contains(&format!("{INCOMPLETE}\n\n")) && marked.contains(edited), "{marked}");
            m.lines.push(line(3_000, "three"));
            m.save().unwrap();
            let grown = std::fs::read_to_string(&file).unwrap();
            assert!(grown.ends_with(&format!("{edited}- **[00:03] You:** three\n")), "{grown}");
            assert_eq!(grown.matches(INCOMPLETE).count(), 1, "{grown}");
            assert_eq!(Meeting::load(&file).unwrap().lines.len(), 3);

            std::fs::write(&file, format!("{before}{heading}{edited}")).unwrap();
            m = Meeting::load(&file).unwrap();
            m.incomplete = true;
            m.lines.push(line(3_000, "three"));
            m.save().unwrap();
            assert_eq!(std::fs::read_to_string(&file).unwrap(), grown);

            // Without the mark again: only the notice goes.
            m.incomplete = false;
            m.save().unwrap();
            let clean = std::fs::read_to_string(&file).unwrap();
            assert!(!clean.contains(INCOMPLETE) && clean.contains(edited), "{clean}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_meeting_keeps_its_mode_and_default_title() {
        let dir = Path::new("/tmp");
        let class = Meeting::new(dir, Mode::Class);
        assert!(class.title.starts_with("Class on "));
        assert_eq!(Meeting::parse(&class.file, &class.to_markdown()).mode, Mode::Class);
        let meeting = Meeting::new(dir, Mode::Meeting);
        assert!(meeting.title.starts_with("Meeting on "));
        assert_eq!(Meeting::parse(&meeting.file, &meeting.to_markdown()).mode, Mode::Meeting);
    }

    #[test]
    fn the_subject_line_is_only_written_when_set() {
        let mut m = Meeting { title: "T".into(), ..Default::default() };
        assert!(!m.to_markdown().contains("subject:"));
        m.subject = "   ".into();
        assert!(!m.to_markdown().contains("subject:"));
        m.subject = "  Calculus   I ".into();
        assert!(m.to_markdown().contains("\nsubject: \"Calculus I\"\n"));
        assert_eq!(Meeting::parse(Path::new("/tmp/x.md"), &m.to_markdown()).subject, "Calculus I");
    }

    fn session(subject: &str, mode: Mode, date: &str) -> Meeting {
        Meeting { subject: subject.into(), mode, date: date.into(), title: format!("{subject}@{date}"), ..Default::default() }
    }

    fn titles(meetings: &[Meeting], g: &Group) -> Vec<String> {
        g.indices.iter().map(|&i| meetings[i].date.clone()).collect()
    }

    #[test]
    fn notebooks_group_ignoring_case_and_spacing() {
        let all = [
            session("Calculus I", Mode::Class, "2026-11-21 14:00"),
            session("  calculus   i ", Mode::Class, "2026-11-18 09:00"),
            session("Biology 101", Mode::Class, "2026-11-19 11:00"),
        ];
        let groups = notebooks(&all);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].key, "calculus i");
        assert_eq!(groups[0].title, "Calculus I", "the most recent session's spelling, spaces collapsed");
        assert_eq!(groups[0].indices.len(), 2);
        assert_eq!(groups[1].title, "Biology 101");
    }

    #[test]
    fn notebooks_go_by_recent_activity_and_sessions_run_oldest_first() {
        let all = [
            session("Biology 101", Mode::Class, "2026-11-19 11:00"),
            session("Calculus I", Mode::Class, "2026-11-21 14:00"),
            session("Calculus I", Mode::Class, "2026-11-18 09:00"),
            session("Calculus I", Mode::Class, "2026-11-20 09:00"),
            session("Physics", Mode::Class, "2026-11-22 08:00"),
        ];
        let groups = notebooks(&all);
        let order: Vec<_> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(order, ["Physics", "Calculus I", "Biology 101"]);
        assert_eq!(titles(&all, &groups[1]), ["2026-11-18 09:00", "2026-11-20 09:00", "2026-11-21 14:00"]);
    }

    #[test]
    fn meetings_and_unsorted_classes_come_last_newest_first() {
        let all = [
            session("", Mode::Meeting, "2026-11-10 10:00"),
            session("", Mode::Class, "2026-11-12 10:00"),
            session("Calculus I", Mode::Class, "2026-11-01 09:00"),
            session("  ", Mode::Meeting, "2026-11-16 15:00"),
            session("", Mode::Class, "2026-11-13 10:00"),
        ];
        let groups = notebooks(&all);
        let kinds: Vec<_> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(kinds, [GroupKind::Notebook, GroupKind::Meetings, GroupKind::Unsorted]);
        assert_eq!(titles(&all, &groups[1]), ["2026-11-16 15:00", "2026-11-10 10:00"]);
        assert_eq!(groups[2].title, "Unsorted classes");
        assert_eq!(titles(&all, &groups[2]), ["2026-11-13 10:00", "2026-11-12 10:00"]);
        // A group only exists when it has something.
        let only = notebooks(&[session("", Mode::Meeting, "2026-11-10 10:00")]);
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].key, MEETINGS_KEY);
        assert!(notebooks(&[]).is_empty());
    }

    #[test]
    fn a_subject_called_like_a_catch_all_group_has_a_title_of_its_own() {
        let all = [session("Meetings", Mode::Class, "2026-11-10 10:00"), session("", Mode::Meeting, "2026-11-12 10:00"), session("", Mode::Class, "2026-11-13 10:00")];
        let titles: Vec<_> = notebooks(&all).into_iter().map(|g| g.title).collect();
        assert_eq!(titles, ["Meetings", "Meetings (no subject)", "Unsorted classes"]);
    }

    #[test]
    fn the_subject_filter_ignores_case_and_spacing() {
        let m = Meeting { subject: " Calculus  I".into(), ..Default::default() };
        assert!(matches_subject(&m, None));
        assert!(matches_subject(&m, Some("calculus i")));
        assert!(!matches_subject(&m, Some("Physics")));
        assert!(!matches_subject(&Meeting::default(), Some("Physics")));
    }

    fn turn(q: &str, a: &str, scope: &str) -> Turn {
        Turn { question: q.into(), answer: a.into(), scope: scope.into() }
    }

    #[test]
    fn questions_round_trip_with_markdown_answers() {
        let m = Meeting {
            title: "T".into(),
            summary: "## Key concepts\n- x".into(),
            review: vec![Card { question: "q".into(), answer: "a".into() }],
            questions: vec![
                turn("What is a limit?", "The value f(x) approaches.", ""),
                turn("List the rules", "# Rules\n\n## Sum\n- add\n- more\n\n### Product\n1. multiply\n2. done\n\nText with `code`.", ""),
                turn("Which classes covered it?", "Limits (Nov 3).", "Calculus I"),
            ],
            lines: vec![Line { speaker: Speaker::Me, t_ms: 5_000, text: "hi".into() }],
            ..Default::default()
        };
        let md = m.to_markdown();
        assert!(md.contains("<!-- hushnote:questions -->\n## Questions I asked\n\n### What is a limit?\n\nThe value f(x) approaches.\n\n"));
        assert!(md.contains("### Which classes covered it? · all Calculus I classes\n\nLimits (Nov 3).\n"));
        assert!(md.find(REVIEW).unwrap() < md.find(QUESTIONS).unwrap());
        assert!(md.find(QUESTIONS).unwrap() < md.find(TRANSCRIPT).unwrap());
        let back = Meeting::parse(Path::new("/tmp/x.md"), &md);
        assert_eq!(back.questions.len(), 3);
        assert_eq!(back.questions[0], m.questions[0]);
        assert_eq!(back.questions[2], m.questions[2]);
        // Headings inside an answer are lowered, never cut the turn, and nothing else changes.
        let a = &back.questions[1].answer;
        assert_eq!(back.questions[1].question, "List the rules");
        assert!(a.starts_with("#### Rules\n\n##### Sum\n- add") && a.contains("###### Product\n1. multiply") && a.ends_with("Text with `code`."));
        // The neighbours are not affected.
        assert_eq!(back.summary, m.summary);
        assert_eq!(back.review, m.review);
        assert_eq!(back.lines, m.lines);
        assert!(!back.summary.contains("Questions I asked") && !back.review[0].answer.contains("Questions"));
        // Writing it again gives the same file.
        assert_eq!(back.to_markdown(), Meeting::parse(Path::new("/tmp/x.md"), &back.to_markdown()).to_markdown());
    }

    #[test]
    fn the_questions_section_is_only_written_when_there_are_turns() {
        let mut m = Meeting { title: "T".into(), ..Default::default() };
        assert!(!m.to_markdown().contains("hushnote:questions"));
        m.questions.push(turn("q", "a", ""));
        assert!(m.to_markdown().contains("hushnote:questions"));
    }

    #[test]
    fn old_files_load_with_an_empty_chat_and_summary_stops_at_questions() {
        let old = "---\ntitle: \"X\"\n---\n\n# X\n\n<!-- hushnote:notes -->\n## My notes\n\nn\n\n<!-- hushnote:summary -->\nS\n\n<!-- hushnote:transcript -->\n## Transcript\n\n";
        assert!(Meeting::parse(Path::new("/tmp/o.md"), old).questions.is_empty());
        // Without a review, the summary still ends at the questions.
        let md = "<!-- hushnote:notes -->\nn\n<!-- hushnote:summary -->\nS\n\n<!-- hushnote:questions -->\n## Questions I asked\n\n### q\n\na\n\n<!-- hushnote:transcript -->\n";
        let m = Meeting::parse(Path::new("/tmp/o.md"), md);
        assert_eq!(m.summary, "S");
        assert_eq!(m.questions, vec![turn("q", "a", "")]);
    }

    /// A scratch folder under the system temp dir, removed on drop.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Scratch {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!("hushnote-test-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn class(subject: &str, title: &str, date: &str) -> Meeting {
        Meeting { title: title.into(), subject: subject.into(), mode: Mode::Class, date: date.into(), notes: "n".into(), ..Default::default() }
    }

    #[test]
    fn names_are_sanitized_for_every_platform() {
        assert_eq!(sanitize_name("a/b\\c:d*e?f\"g<h>i|j", 60), "abcdefghij");
        assert_eq!(sanitize_name("  Calculus   I \t\n", 60), "Calculus I");
        assert_eq!(sanitize_name("Intro to C++...  ", 60), "Intro to C++");
        assert_eq!(sanitize_name("..hidden", 60), "hidden");
        assert_eq!(sanitize_name("a\u{0}b\u{7}c", 60), "abc");
        assert_eq!(sanitize_name(&"x".repeat(200), 60).chars().count(), 60);
        assert_eq!(sanitize_name("abc. . .def", 5), "abc", "cut, then trailing dots and spaces trimmed");
        assert_eq!(sanitize_name("", 60), "");
        assert_eq!(sanitize_name("///", 60), "");
        assert_eq!(sanitize_name("Cálculo diferencial", 60), "Cálculo diferencial");
    }

    #[test]
    fn the_ideal_path_has_a_subject_folder_and_a_readable_name() {
        let tmp = Scratch::new("ideal");
        let dir = &tmp.0;
        let m = class("Calculus I: limits", "Limits & \"epsilon\"", "2026-11-17 16:30");
        assert_eq!(m.ideal_path(dir), dir.join("Calculus I limits").join("2026-11-17 Limits & epsilon.md"));
        let none = class("  ", "Weekly sync", "2026-11-17 10:00");
        assert_eq!(none.ideal_path(dir), dir.join("2026-11-17 Weekly sync.md"));
        let blank = class("???", "", "2026-11-17 10:00");
        assert_eq!(blank.ideal_path(dir), dir.join("2026-11-17 Untitled.md"));
        let long = class("", &"t".repeat(300), "2026-11-17 10:00");
        assert_eq!(long.ideal_path(dir).file_name().unwrap().to_string_lossy().chars().count(), "2026-11-17 .md".len() + 80);
        // A subject can't take the exports folder's name.
        assert_ne!(class("Exports", "T", "2026-11-17 10:00").ideal_path(dir).parent().unwrap(), dir.join("exports"));
    }

    #[test]
    fn subjects_that_differ_only_in_case_share_a_folder() {
        let tmp = Scratch::new("case");
        let dir = &tmp.0;
        assert_eq!(subject_dir(dir, "Calculus I"), dir.join("Calculus I"));
        std::fs::create_dir_all(dir.join("Calculus I")).unwrap();
        assert_eq!(subject_dir(dir, "calculus  i"), dir.join("Calculus I"));
        assert_eq!(subject_dir(dir, "CALCULUS I"), dir.join("Calculus I"));
        assert_eq!(subject_dir(dir, "Physics"), dir.join("Physics"));
        assert_eq!(subject_dir(dir, ""), *dir);
    }

    #[test]
    fn relocate_moves_the_file_and_keeps_the_content() {
        let tmp = Scratch::new("move");
        let dir = &tmp.0;
        let mut m = class("Calculus I", "Class on Nov 17, 16:30", "2026-11-17 16:30");
        m.file = dir.join("2026-11-17_163000.md");
        m.summary = "## Key points\n- x".into();
        m.lines = vec![Line { speaker: Speaker::Me, t_ms: 5_000, text: "hi".into() }];
        m.save().unwrap();
        let before = m.clone();
        m.title = "Limits".into();
        let old = m.relocate(dir, &[]).unwrap().expect("it moved");
        assert_eq!(old, dir.join("2026-11-17_163000.md"));
        assert!(!old.exists(), "the old file is gone");
        assert_eq!(m.file, dir.join("Calculus I").join("2026-11-17 Limits.md"));
        let back = Meeting::load(&m.file).unwrap();
        assert_eq!(back.title, "Limits");
        assert_eq!((back.summary.as_str(), back.lines.clone(), back.subject.as_str()), (before.summary.as_str(), before.lines.clone(), "Calculus I"));
        // Already in place: nothing happens.
        assert_eq!(m.relocate(dir, &[]).unwrap(), None);
        // Dropping the subject brings it back to the root and removes the empty folder.
        m.subject.clear();
        m.relocate(dir, &[]).unwrap().unwrap();
        assert_eq!(m.file, dir.join("2026-11-17 Limits.md"));
        assert!(!dir.join("Calculus I").exists());
    }

    #[test]
    fn relocate_never_collides_with_disk_or_memory() {
        let tmp = Scratch::new("collide");
        let dir = &tmp.0;
        let mut a = class("Calculus I", "Limits", "2026-11-17 16:30");
        a.file = dir.join("a.md");
        a.save().unwrap();
        a.relocate(dir, &[]).unwrap();
        let first = dir.join("Calculus I").join("2026-11-17 Limits.md");
        assert_eq!(a.file, first);
        let mut b = class("calculus i", "Limits", "2026-11-17 18:00");
        b.file = dir.join("b.md");
        b.save().unwrap();
        b.relocate(dir, &[]).unwrap();
        assert_eq!(b.file, dir.join("Calculus I").join("2026-11-17 Limits (2).md"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), a.to_markdown(), "the first one is untouched");
        // Another session in memory that has not been written yet also counts.
        let mut c = class("Calculus I", "Limits", "2026-11-17 19:00");
        c.file = dir.join("c.md");
        c.save().unwrap();
        let held = dir.join("Calculus I").join("2026-11-17 Limits (3).md");
        c.relocate(dir, &[held.clone()]).unwrap();
        assert_eq!(c.file, dir.join("Calculus I").join("2026-11-17 Limits (4).md"));
    }

    #[test]
    fn a_failed_relocate_leaves_the_session_where_it_was() {
        let tmp = Scratch::new("fail");
        let dir = &tmp.0;
        let mut m = class("Calculus I", "Limits", "2026-11-17 16:30");
        m.file = dir.join("old.md");
        m.save().unwrap();
        // A plain file where the subject folder should go makes the move impossible.
        std::fs::write(dir.join("Calculus I"), "in the way").unwrap();
        assert!(m.relocate(dir, &[]).is_err());
        assert_eq!(m.file, dir.join("old.md"));
        assert_eq!(Meeting::load(&dir.join("old.md")).unwrap().title, "Limits");
    }

    #[test]
    fn list_reads_the_root_and_subfolders_and_skips_what_is_not_a_session() {
        let tmp = Scratch::new("list");
        let dir = &tmp.0;
        let write = |rel: &str, md: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, md).unwrap();
        };
        let md = |m: &Meeting| m.to_markdown();
        write("2026-11-01_090000.md", &md(&class("", "Old root", "2026-11-01 09:00")));
        write("Calculus I/2026-11-20 Limits.md", &md(&class("Calculus I", "Limits", "2026-11-20 09:00")));
        write("Calculus I/zzz.md", &md(&class("Calculus I", "Newest", "2026-11-22 09:00")));
        write("exports/2026-11-20 Limits.md", &md(&class("Calculus I", "Export", "2026-11-30 09:00")));
        write(".obsidian/workspace.md", &md(&class("", "Hidden", "2026-12-01 09:00")));
        write(".trash/x.md", &md(&class("", "Trashed", "2026-12-01 09:00")));
        write("My own note.md", "# Shopping\n\n- milk\n");
        write("Calculus I/Plain.md", "---\ntitle: x\n---\n\nno date, no markers\n");
        write("Calculus I/deep/too deep.md", &md(&class("", "Too deep", "2026-12-02 09:00")));
        write("Calculus I/readme.txt", "x");
        let found = list(dir);
        let titles: Vec<_> = found.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Newest", "Limits", "Old root"]);
    }

    #[test]
    fn list_recognizes_only_markers_and_breaks_ties_stably() {
        assert!(!is_session("---\ntitle: x\ndate: 2026-11-17 10:00\n---\nbody"));
        assert!(!is_session("Sessions have a `<!-- hushnote:notes -->` comment."));
        assert!(is_session("just text\n<!-- hushnote:notes -->\n"));
        assert!(!is_session("---\ntitle: x\n---\nbody date: 2026"));
        assert!(!is_session("# A note"));
        let tmp = Scratch::new("ties");
        for n in ["a", "b", "c"] {
            let mut m = class("", n, "2026-11-17 10:00");
            m.file = tmp.0.join(format!("{n}.md"));
            m.save().unwrap();
        }
        let one: Vec<_> = list(&tmp.0).into_iter().map(|m| m.title).collect();
        assert_eq!(one, ["c", "b", "a"]);
        assert_eq!(one, list(&tmp.0).into_iter().map(|m| m.title).collect::<Vec<_>>());
    }

    /// A session with things of the user's own that `parse` does not model.
    const ANNOTATED: &str = "---\ntitle: \"Sync\"\ndate: 2026-11-17 10:00\nduration: 05:00\ntags:\n  - work\n  - date: nested\naliases: [s]\n---\n\n# Sync\n\nMy own intro, see [[Roadmap]].\n\n<!-- hushnote:notes -->\n## My notes\n\nhi\n\n<!-- hushnote:summary -->\n- [ ] Task\n\n<!-- hushnote:transcript -->\n## Transcript\n\n- **[00:05] You:** hello\n> a remark of mine\n";

    fn annotated(tag: &str) -> (Scratch, Meeting) {
        let tmp = Scratch::new(tag);
        std::fs::write(tmp.0.join("s.md"), ANNOTATED).unwrap();
        let m = list(&tmp.0).remove(0);
        (tmp, m)
    }

    fn read(file: &Path) -> String {
        std::fs::read_to_string(file).unwrap()
    }

    #[test]
    fn a_dated_note_of_the_users_own_is_neither_listed_nor_touched() {
        let tmp = Scratch::new("foreign");
        let note = "---\ndate: 2026-01-01\ntags: [x]\n---\n\n# Mine\n\nbody\n";
        std::fs::write(tmp.0.join("mine.md"), note).unwrap();
        assert!(list(&tmp.0).is_empty());
        assert_eq!(read(&tmp.0.join("mine.md")), note);
    }

    #[test]
    fn saving_an_unchanged_session_writes_nothing() {
        let (_tmp, mut m) = annotated("unchanged");
        assert_eq!(m.to_markdown(), ANNOTATED);
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        assert_eq!(read(&m.file), ANNOTATED);
        std::fs::remove_file(&m.file).unwrap();
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        assert!(!m.file.exists(), "a session deleted outside does not come back by itself");
    }

    #[test]
    fn a_change_keeps_what_hushnote_does_not_model() {
        let (_tmp, mut m) = annotated("keeps");
        m.title = "Weekly".into();
        m.notes = "new notes".into();
        m.subject = "Work".into();
        m.lines.push(Line { speaker: Speaker::Them, t_ms: 9_000, text: "bye".into() });
        assert_eq!(m.save(), Ok(Saved::Written));
        let md = read(&m.file);
        for kept in ["tags:\n  - work\n  - date: nested\naliases: [s]", "My own intro, see [[Roadmap]].", "> a remark of mine", "- [ ] Task", "title: \"Weekly\"", "subject: \"Work\"", "# Weekly\n", "new notes", "**[00:09]"] {
            assert!(md.contains(kept), "missing {kept:?} in\n{md}");
        }
        let back = Meeting::parse(&m.file, &md);
        assert_eq!((back.date.as_str(), back.lines.len(), back.summary.as_str()), ("2026-11-17 10:00", 2, "- [ ] Task"));
        // Replacing a list section keeps the user's lines in it.
        m.lines.remove(0);
        m.save().unwrap();
        assert!(read(&m.file).contains("> a remark of mine"));
    }

    #[test]
    fn an_outside_edit_is_reloaded_when_there_are_no_changes() {
        let (_tmp, mut m) = annotated("reload");
        let edited = ANNOTATED.replace("hi\n", "edited outside\n");
        std::fs::write(&m.file, &edited).unwrap();
        assert_eq!(m.save(), Ok(Saved::Reloaded));
        assert_eq!(m.notes, "edited outside");
        assert_eq!(read(&m.file), edited);
    }

    #[test]
    fn outside_edits_elsewhere_are_merged_and_clashes_keep_both_versions() {
        let (tmp, mut m) = annotated("clash");
        std::fs::write(&m.file, ANNOTATED.replace("- [ ] Task", "- [x] Task").replace("tags:", "extra: 1\ntags:")).unwrap();
        m.notes = "mine".into();
        assert_eq!(m.save(), Ok(Saved::Written));
        let md = read(&m.file);
        assert!(md.contains("mine") && md.contains("- [x] Task") && md.contains("extra: 1"), "{md}");

        let theirs = md.replace("mine", "theirs");
        std::fs::write(&m.file, &theirs).unwrap();
        m.notes = "mine again".into();
        let copy = tmp.0.join("s (conflict).md");
        assert_eq!(m.save(), Ok(Saved::Conflict(copy.clone())));
        assert_eq!(read(&copy), theirs);
        assert!(read(&m.file).contains("mine again"));
        assert_eq!(m.save(), Ok(Saved::Unchanged));
    }

    #[test]
    fn an_outside_summary_that_was_replaced_is_kept_whatever_happened_to_the_file() {
        type After = fn(&Meeting);
        let cases: [(&str, After, &[&str]); 4] = [
            ("as it was", |_| (), &["- outside"]),
            ("changed again", |m| std::fs::write(&m.file, m.source.replace("- outside", "- outside, later")).unwrap(), &["- outside, later"]),
            ("removed with its folder", |m| std::fs::remove_dir_all(m.file.parent().unwrap()).unwrap(), &["- outside"]),
            ("no longer a session", |m| std::fs::write(&m.file, "now just my note\n").unwrap(), &["- outside", ""]), // "(conflict) (2)" sorts first
        ];
        for (name, after, want) in cases {
            let (tmp, mut m) = annotated("replaced");
            let folder = tmp.0.join("Work");
            std::fs::create_dir(&folder).unwrap();
            std::fs::rename(&m.file, folder.join("s.md")).unwrap();
            m.file = folder.join("s.md");
            let before = m.canonical().summary;
            std::fs::write(&m.file, ANNOTATED.replace("- [ ] Task", "- outside")).unwrap();
            assert_eq!(m.save(), Ok(Saved::Reloaded));
            after(&m);
            m.put_summary(&before, "- new".into(), "Test".into());
            assert!(matches!(m.save(), Ok(Saved::Conflict(_))), "{name}");
            let mut copies: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).filter(|p| *p != m.file).collect();
            copies.sort();
            assert_eq!(copies.iter().map(|c| Meeting::load(c).unwrap().summary).collect::<Vec<_>>(), want, "{name}");
            assert_eq!(Meeting::load(&m.file).unwrap().summary, "- new", "{name}");
            assert_eq!(m.save(), Ok(Saved::Unchanged), "{name}");
        }
    }

    #[test]
    fn a_file_that_stopped_being_a_session_is_not_overwritten_without_a_copy() {
        let (tmp, mut m) = annotated("gone");
        std::fs::write(&m.file, "now just my note\n").unwrap();
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        assert_eq!(read(&m.file), "now just my note\n");
        m.notes = "mine".into();
        assert!(matches!(m.save(), Ok(Saved::Conflict(_))));
        assert_eq!(read(&tmp.0.join("s (conflict).md")), "now just my note\n");
    }

    #[test]
    fn a_session_file_pasted_in_a_field_does_not_hide_the_real_sections() {
        for field in ["notes", "summary", "review", "questions"] {
            let (_tmp, mut m) = annotated("pasted");
            match field {
                "notes" => m.notes = ANNOTATED.into(),
                "summary" => m.summary = ANNOTATED.into(),
                "review" => m.review = vec![Card { question: ANNOTATED.into(), answer: ANNOTATED.into() }],
                _ => m.questions = vec![Turn { question: "q".into(), answer: ANNOTATED.into(), scope: String::new() }],
            }
            assert_eq!(m.save(), Ok(Saved::Written), "{field}");
            m.lines.push(Line { speaker: Speaker::Them, t_ms: 9_000, text: "said after".into() });
            assert_eq!(m.save(), Ok(Saved::Written), "{field}");
            let back = Meeting::load(&m.file).unwrap();
            assert_eq!(back.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["hello", "said after"], "{field}");
            assert_eq!(m.save(), Ok(Saved::Unchanged), "{field}");
        }
        // A marker in the middle of a line is only text.
        let m = Meeting::parse(Path::new("s.md"), &ANNOTATED.replace("hi\n", "see <!-- hushnote:transcript --> there\n"));
        assert_eq!((m.notes.as_str(), m.lines.len()), ("see <!-- hushnote:transcript --> there", 1));
    }

    #[test]
    fn an_answer_with_headings_settles_after_one_save() {
        let (_tmp, mut m) = annotated("headings");
        m.questions = vec![Turn { question: "q".into(), answer: "# A\n## B\n### C\n#### D\n# a comment".into(), scope: String::new() }];
        assert_eq!(m.save(), Ok(Saved::Written));
        let md = read(&m.file);
        assert!(md.contains("#### A\n##### B\n###### C\n#### D\n"), "{md}");
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        let mut back = Meeting::load(&m.file).unwrap();
        assert_eq!((back.save(), back.generate()), (Ok(Saved::Unchanged), Meeting::parse(&m.file, &back.generate()).generate()));
        std::fs::remove_file(&m.file).unwrap();
        assert_eq!(m.save(), Ok(Saved::Unchanged), "a session deleted outside stays deleted");
    }

    #[test]
    fn relocating_keeps_the_users_own_content_and_refuses_an_unseen_edit() {
        let (tmp, mut m) = annotated("move");
        std::fs::write(&m.file, ANNOTATED.replace("hi\n", "outside\n")).unwrap();
        assert!(m.relocate(&tmp.0, &[]).is_err());
        m.save().unwrap();
        m.relocate(&tmp.0, &[]).unwrap().unwrap();
        let md = read(&m.file);
        assert!(md.contains("aliases: [s]") && md.contains("outside") && md.contains("> a remark of mine"));
    }

    #[test]
    fn an_old_file_named_by_date_and_time_still_loads() {
        let tmp = Scratch::new("old");
        let old = "---\ntitle: \"Weekly sync\"\ndate: 2026-11-17 10:00\nduration: 47:00\n---\n\n# Weekly sync\n\n<!-- hushnote:notes -->\n## My notes\n\nhi\n\n<!-- hushnote:summary -->\nS\n\n<!-- hushnote:transcript -->\n## Transcript\n\n- **[00:05] You:** hello\n";
        std::fs::write(tmp.0.join("2026-11-17_100000.md"), old).unwrap();
        let found = list(&tmp.0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Weekly sync");
        assert_eq!(found[0].lines.len(), 1);
    }

    #[test]
    fn a_session_is_not_moved_while_something_works_on_it() {
        let f = Path::new("/n/a.md");
        let other = Path::new("/n/b.md");
        assert!(may_relocate(f, &[]));
        assert!(may_relocate(f, &[None, Some(other)]));
        assert!(!may_relocate(f, &[Some(other), Some(f)]), "recording, summarizing, review or ask");
    }

    fn nb_session(title: &str, date: &str, summary: &str) -> Meeting {
        Meeting { title: title.into(), date: date.into(), mode: Mode::Class, subject: "Calculus I".into(), summary: summary.into(), ..Default::default() }
    }

    #[test]
    fn markdown_is_stripped_from_preview_lines() {
        assert_eq!(strip_markdown("## **Topics** covered"), "Topics covered");
        assert_eq!(strip_markdown("- **Limit**: the value `f(x)` approaches."), "Limit: the value f(x) approaches.");
        assert_eq!(strip_markdown("- [ ] Problem set 3 · Fri"), "Problem set 3 · Fri");
        assert_eq!(strip_markdown("3. See [the book](http://x.y) now"), "See the book now");
        assert_eq!(strip_markdown("  plain   words "), "plain words");
    }

    #[test]
    fn the_preview_is_the_bullets_of_the_first_section() {
        let m = nb_session("Limits", "2026-11-18 09:00", "## Topics covered\n- Limits at a point.\n- One-sided **limits**.\n- Continuity.\n- Fourth.\n\n## Formulas\n- `x`");
        assert_eq!(preview_lines(&m, 3), ["Limits at a point.", "One-sided limits.", "Continuity."]);
        assert_eq!(preview_lines(&m, 10).len(), 4, "only the first section");
        // Without bullets the prose of the section is used.
        let prose = nb_session("P", "2026-11-18 09:00", "## Summary\nWe agreed on the plan.\nShip on Friday.");
        assert_eq!(preview_lines(&prose, 4), ["We agreed on the plan.", "Ship on Friday."]);
    }

    #[test]
    fn the_preview_of_a_class_summary_is_its_key_takeaways() {
        let new = "## En resumen\nUna clase sobre limites.\n\n## Ideas clave\n- El limite es un valor.\n- Continuidad.\n\n## 1. Limites\n- **Limite**: x";
        assert_eq!(preview_lines(&nb_session("L", "2026-11-18 09:00", new), 5), ["El limite es un valor.", "Continuidad."]);
        let en = "## In short\nAbout limits.\n## Key takeaways\n- A limit is a value.\n## 1. Limits\n- x";
        assert_eq!(preview_lines(&nb_session("L", "2026-11-18 09:00", en), 5), ["A limit is a value."]);
        // Takeaways without bullets: the first section's prose, never empty.
        let odd = "## In short\nAbout limits.\n## Key takeaways\nPlain words.";
        assert_eq!(preview_lines(&nb_session("L", "2026-11-18 09:00", odd), 5), ["About limits."]);
        // Old summaries keep the first section.
        let old = "## Topics covered\n- Limits.\n## Key concepts\n- x";
        assert_eq!(preview_lines(&nb_session("L", "2026-11-18 09:00", old), 5), ["Limits."]);
    }

    #[test]
    fn the_preview_falls_back_to_notes_and_then_the_transcript() {
        use crate::audio::Speaker;
        let mut m = nb_session("N", "2026-11-18 09:00", "");
        m.notes = "- first note\n\nsecond **note**".into();
        assert_eq!(preview_lines(&m, 4), ["first note", "second note"]);
        m.notes.clear();
        m.lines = vec![Line { speaker: Speaker::Them, t_ms: 0, text: "Hello everyone.".into() }];
        assert_eq!(preview_lines(&m, 4), ["Hello everyone."]);
        m.lines.clear();
        assert!(preview_lines(&m, 4).is_empty());
    }

    #[test]
    fn due_counts_add_up_per_group_and_skip_meetings() {
        let a = nb_session("A", "2026-11-18 09:00", "## Tasks\n- [ ] One · Fri\n- [x] Two\n- [ ] Three");
        let b = nb_session("B", "2026-11-19 09:00", "## Tasks\n- [ ] Four · Mon");
        let mut meet = Meeting { title: "Sync".into(), date: "2026-11-17 10:00".into(), summary: "- [ ] Task".into(), ..Default::default() };
        let all = vec![b, a, meet.clone()];
        let groups = notebooks(&all);
        assert_eq!(group_summary(&all, &groups[0]), "2 classes · 3 due");
        assert_eq!(group_summary(&all, &groups[1]), "1 session");
        meet.summary.clear();
        let none = vec![nb_session("C", "2026-11-18 09:00", "")];
        assert_eq!(group_summary(&none, &notebooks(&none)[0]), "1 class");
        let tasks = open_tasks(&all, &groups[0].indices);
        assert_eq!(tasks.len(), 3);
        assert_eq!((tasks[0].session, tasks[0].line, tasks[0].text.as_str(), tasks[0].due.as_deref()), (1, 1, "One", Some("Fri")));
    }

    #[test]
    fn sheets_run_oldest_first_and_folders_show_the_newest() {
        let all = vec![
            nb_session("newest", "2026-11-21 09:00", ""),
            nb_session("middle", "2026-11-20 09:00", ""),
            nb_session("tie-b", "2026-11-18 09:00", ""),
            nb_session("tie-a", "2026-11-18 09:00", ""),
            nb_session("oldest", "2026-11-10 09:00", ""),
        ];
        let idx: Vec<usize> = (0..all.len()).collect();
        let order: Vec<_> = chronological(&all, &idx).into_iter().map(|i| all[i].title.as_str()).collect();
        assert_eq!(order, ["oldest", "tie-a", "tie-b", "middle", "newest"]);
        let recent: Vec<_> = most_recent(&all, &idx, 3).into_iter().map(|i| all[i].title.as_str()).collect();
        assert_eq!(recent, ["newest", "middle", "tie-b"]);
    }

    #[test]
    fn the_review_deck_goes_class_by_class_in_order() {
        let card = |q: &str| Card { question: q.into(), answer: "a".into() };
        let mut late = nb_session("late", "2026-11-20 09:00", "");
        late.review = vec![card("l1"), card("l2")];
        let mut early = nb_session("early", "2026-11-10 09:00", "");
        early.review = vec![card("e1")];
        let bare = nb_session("bare", "2026-11-15 09:00", "");
        let all = vec![late, bare, early];
        let deck = review_deck(&all, &[0, 1, 2]);
        assert_eq!(deck, [(2, 0), (0, 0), (0, 1)]);
        let questions: Vec<_> = deck.iter().map(|&(s, c)| all[s].review[c].question.as_str()).collect();
        assert_eq!(questions, ["e1", "l1", "l2"]);
        assert!(review_deck(&all, &[1]).is_empty());
    }

    /// A notes folder the app has open, with one session in a subject.
    fn opened(tag: &str) -> (Scratch, PathBuf, Meeting) {
        let tmp = Scratch::new(tag);
        let notes = tmp.0.join("notes");
        assert!(list(&notes).is_empty());
        assert!(!notes.exists(), "opening the app creates nothing");
        let mut m = class("Calculus", &format!("Limits {tag}"), "2026-11-17 10:00");
        m.file = notes.join("Calculus").join(format!("{tag}.md"));
        m.notes = "before".into();
        assert_eq!(m.save(), Ok(Saved::Written), "the first session creates the folder");
        (tmp, notes, m)
    }

    #[test]
    fn a_moved_notes_folder_is_not_created_again_and_nothing_is_lost() {
        let (tmp, notes, mut m) = opened("moved");
        let moved = tmp.0.join("elsewhere");
        std::fs::rename(&notes, &moved).unwrap();
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        let mut copies = Vec::new();
        for text in ["one", "two"] {
            m.notes = text.into();
            let said = m.save().unwrap_err();
            let copy = m.rescued.clone().unwrap();
            assert!(said.contains(&format!("{} is gone", short(&notes))) && said.contains(&short(&unsaved_dir())), "{said}");
            assert_eq!(Meeting::load(&copy).unwrap().notes, text);
            copies.push(copy);
        }
        assert_eq!(copies[0], copies[1], "one copy, kept up to date");
        // A session started after the move, an export and a change of subject.
        let mut new = Meeting::new(&notes, Mode::Class);
        new.lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "heard".into() }];
        assert!(new.save().is_err());
        assert_eq!(Meeting::load(new.rescued.as_ref().unwrap()).unwrap().lines, new.lines);
        assert!(write_atomic(&notes.join("exports/Calculus/a.md"), "x").is_err());
        assert_eq!(m.relocate(&notes, &[]), Ok(None));
        assert!(!notes.exists());
        assert_eq!(Meeting::load(&moved.join("Calculus/moved.md")).unwrap().notes, "before");

        // Back in its place, changed meanwhile in another part: all of it ends in the one file.
        let theirs = moved.join("Calculus/moved.md");
        std::fs::write(&theirs, read(&theirs).replace("title: \"Limits moved\"", "title: \"Renamed\"")).unwrap();
        std::fs::rename(&moved, &notes).unwrap();
        assert_eq!(m.save(), Ok(Saved::Written));
        assert_eq!(new.save(), Ok(Saved::Written));
        let back = Meeting::load(&m.file).unwrap();
        assert_eq!((back.title.as_str(), back.notes.as_str()), ("Renamed", "two"));
        assert!(!copies[0].exists() && m.rescued.is_none(), "the copy is not needed any more");
        assert_eq!(list(&notes).len(), 2);
    }

    #[test]
    fn the_empty_folder_a_disk_leaves_behind_is_not_the_notes_folder() {
        let (_tmp, notes, mut m) = opened("disk");
        // As if it had been on another disk; this one is empty, then it has the notes again.
        let elsewhere = notes.with_file_name("real");
        std::fs::rename(&notes, &elsewhere).unwrap();
        std::fs::create_dir(&notes).unwrap();
        let other_disk = || folders().as_mut().unwrap().insert(notes.clone(), Some((u64::MAX, u64::MAX)));
        other_disk();
        m.notes = "after".into();
        assert!(m.save().is_err());
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0);
        std::fs::remove_dir(&notes).unwrap();
        std::fs::rename(&elsewhere, &notes).unwrap();
        other_disk(); // a network folder may come back with another number
        assert_eq!(m.save(), Ok(Saved::Written));
    }

    #[test]
    fn copies_of_two_sessions_with_the_same_name_stay_apart() {
        let (_tmp, notes, a) = opened("twins");
        let mut twins = [a.clone(), Meeting { file: notes.join("twins.md"), ..a }];
        std::fs::remove_dir_all(&notes).unwrap();
        for (m, text) in twins.iter_mut().zip(["a", "b"]) {
            m.notes = text.into();
            m.save().unwrap_err();
        }
        for (m, text) in twins.iter().zip(["a", "b"]) {
            assert_eq!(Meeting::load(m.rescued.as_ref().unwrap()).unwrap().notes, text);
        }
    }

    #[test]
    fn a_new_empty_folder_at_the_same_path_is_not_the_notes_folder() {
        // Case 1: folder moved and replaced immediately by a new empty folder on the same disk.
        let (tmp, notes, mut m) = opened("replaced");
        let moved = tmp.0.join("moved-away");
        std::fs::rename(&notes, &moved).unwrap();
        std::fs::create_dir(&notes).unwrap();

        m.notes = "typed after replacement".into();
        let err = m.save().unwrap_err();
        assert!(err.contains(&format!("{} is gone", short(&notes))), "{err}");
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0, "nothing written to the replacement folder");
        let copy = m.rescued.clone().expect("rescued copy");
        assert_eq!(Meeting::load(&copy).unwrap().notes, "typed after replacement");

        // Saving again while the empty replacement is still there updates the copy and keeps it.
        m.notes = "latest text".into();
        m.save().unwrap_err();
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0);
        assert!(copy.exists() && m.rescued.as_ref() == Some(&copy));
        assert_eq!(Meeting::load(&copy).unwrap().notes, "latest text");

        // A new session started while the replacement is there is also rescued, not split.
        let mut fresh = Meeting::new(&notes, Mode::Meeting);
        fresh.notes = "new session".into();
        fresh.save().unwrap_err();
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0);

        // Remove the empty replacement and bring back the original folder: all text lands in one file.
        std::fs::remove_dir(&notes).unwrap();
        std::fs::rename(&moved, &notes).unwrap();
        assert_eq!(m.save(), Ok(Saved::Written));
        assert_eq!(fresh.save(), Ok(Saved::Written));
        assert_eq!(Meeting::load(&m.file).unwrap().notes, "latest text");
        assert!(!copy.exists() && m.rescued.is_none(), "copy removed only after writing to original");
        assert_eq!(list(&notes).len(), 2);

        // Case 2: rescued while missing, then an empty folder is created at the old path.
        let (tmp2, notes2, mut m2) = opened("replaced-after-rescue");
        let moved2 = tmp2.0.join("moved-away");
        std::fs::rename(&notes2, &moved2).unwrap();
        m2.notes = "while missing".into();
        m2.save().unwrap_err();
        let copy2 = m2.rescued.clone().expect("rescued copy");
        std::fs::create_dir(&notes2).unwrap();
        m2.notes = "after empty appears".into();
        m2.save().unwrap_err();
        assert_eq!(std::fs::read_dir(&notes2).unwrap().count(), 0);
        assert!(copy2.exists() && m2.rescued.as_ref() == Some(&copy2));
        assert_eq!(Meeting::load(&copy2).unwrap().notes, "after empty appears");
        std::fs::remove_dir(&notes2).unwrap();
        std::fs::rename(&moved2, &notes2).unwrap();
        assert_eq!(m2.save(), Ok(Saved::Written));
        assert_eq!(Meeting::load(&m2.file).unwrap().notes, "after empty appears");
        assert!(!copy2.exists() && m2.rescued.is_none());
    }

    #[test]
    fn an_emptied_notes_folder_in_place_still_accepts_saves() {
        let (_tmp, notes, mut m) = opened("emptied");
        std::fs::remove_dir_all(notes.join("Calculus")).unwrap();
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0);
        m.notes = "after emptying".into();
        assert_eq!(m.save(), Ok(Saved::Recreated));
        assert_eq!(Meeting::load(&m.file).unwrap().notes, "after emptying");
        let mut fresh = Meeting::new(&notes, Mode::Meeting);
        fresh.notes = "brand new".into();
        assert_eq!(fresh.save(), Ok(Saved::Written));
    }

    #[test]
    fn what_the_person_writes_in_the_rescued_copy_is_never_lost() {
        let (tmp, notes, mut m) = opened("copy-edited");
        let moved = tmp.0.join("elsewhere");
        std::fs::rename(&notes, &moved).unwrap();
        m.notes = "one".into();
        m.save().unwrap_err();
        let first = m.rescued.clone().unwrap();
        let edited = read(&first).replace("one", "one, and more by hand");
        std::fs::write(&first, &edited).unwrap();
        // The next try goes to another copy, which is kept up to date as usual.
        for text in ["two", "three"] {
            m.notes = text.into();
            m.save().unwrap_err();
        }
        let second = m.rescued.clone().unwrap();
        assert_ne!(first, second);
        assert_eq!((read(&first), Meeting::load(&second).unwrap().notes.as_str()), (edited.clone(), "three"));

        // The folder is back: a copy as it was left goes away, an edited one stays and is named.
        let edited_too = read(&second).replace("three", "three, and more by hand");
        std::fs::write(&second, &edited_too).unwrap();
        std::fs::rename(&moved, &notes).unwrap();
        assert_eq!(m.save(), Ok(Saved::Conflict(second.clone())));
        assert_eq!(Meeting::load(&m.file).unwrap().notes, "three");
        assert_eq!((read(&first), read(&second)), (edited, edited_too));
        assert!(m.rescued.is_none());
        assert_eq!(m.save(), Ok(Saved::Unchanged), "said once");
        for copy in [first, second] {
            let _ = std::fs::remove_file(copy);
        }
    }

    #[test]
    fn the_copy_stays_when_another_folder_took_the_place_of_the_notes() {
        let (tmp, notes, mut m) = opened("another-folder");
        let moved = tmp.0.join("elsewhere");
        std::fs::rename(&notes, &moved).unwrap();
        m.notes = "latest".into();
        m.save().unwrap_err();
        let copy = m.rescued.clone().unwrap();
        std::fs::create_dir(&notes).unwrap();
        std::fs::write(notes.join("something"), "x").unwrap();
        assert_eq!(m.save(), Ok(Saved::Recreated));
        assert_eq!(Meeting::load(&copy).unwrap().notes, "latest");
        let _ = std::fs::remove_file(copy);
    }

    #[test]
    fn a_rescued_copy_stays_when_the_file_on_disk_is_no_longer_a_session() {
        let (tmp, notes, mut m) = opened("not-session");
        let moved = tmp.0.join("elsewhere");
        std::fs::rename(&notes, &moved).unwrap();
        m.notes = "edited".into();
        m.save().unwrap_err();
        let copy = m.rescued.clone().expect("rescued copy");
        // Folder comes back, but the file was overwritten with non-session text while user undid edits.
        std::fs::rename(&moved, &notes).unwrap();
        std::fs::write(&m.file, "not a hushnote session\n").unwrap();
        m.notes = "before".into();
        assert_eq!(m.save(), Ok(Saved::Unchanged));
        assert!(copy.exists() && m.rescued.is_some(), "the copy stays because the file does not hold the session");
        let _ = std::fs::remove_file(copy);
    }

    /// A copy as an earlier run left it, in a folder of its own.
    fn left_behind(tmp: &Scratch, name: &str, m: &Meeting, extra: &str) -> (PathBuf, String) {
        let copy = tmp.0.join("unsaved").join(name);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        let text = format!("{}{extra}", m.generate());
        std::fs::write(&copy, &text).unwrap();
        (copy, text)
    }

    #[test]
    fn a_copy_is_added_next_to_a_session_with_the_same_name_and_neither_changes() {
        let (tmp, notes, m) = opened("twin-back");
        let before = read(&m.file);
        let newer = Meeting { notes: "written after the move".into(), source: String::new(), ..m.clone() };
        let (copy, text) = left_behind(&tmp, "twin-back.md", &newer, "\nA line of my own\n");
        let sessions = list(&notes);
        let back = bring_back(&copy, &notes, &sessions, false).unwrap();
        assert_eq!((read(&m.file), read(&back.file)), (before, text), "both on disk, as they were");
        assert!(back.file != m.file && back.file.starts_with(notes.join("Calculus")) && !copy.exists());
        assert_eq!(back.title, format!("{} (recovered)", m.title));
        // Saving the title keeps the rest, also what Hushnote doesn't know.
        let mut back = back;
        assert_eq!(back.save(), Ok(Saved::Written));
        let saved = read(&back.file);
        assert!(saved.contains("A line of my own") && saved.contains("written after the move") && saved.contains("(recovered)"), "{saved}");
    }

    #[test]
    fn a_file_already_there_is_never_written_over_by_a_copy() {
        let (tmp, notes, m) = opened("name-taken");
        let other = Meeting { date: "2026-11-18 09:00".into(), title: "Taken".into(), notes: "from the copy".into(), source: String::new(), ..m };
        let own = other.ideal_path(&notes);
        std::fs::write(&own, "a note of my own").unwrap();
        let (copy, text) = left_behind(&tmp, "x.md", &other, "");
        let back = bring_back(&copy, &notes, &list(&notes), false).unwrap();
        assert_eq!((read(&own).as_str(), read(&back.file)), ("a note of my own", text));
        assert_eq!(back.title, "Taken", "another session: its title stays");
    }

    #[test]
    fn a_copy_that_cannot_be_added_stays_as_it_was() {
        let (tmp, notes, m) = opened("cannot-add");
        let (copy, text) = left_behind(&tmp, "x.md", &m, "");
        let (loose, _) = left_behind(&tmp, "loose.md", &m, "");
        std::fs::write(&loose, "my own words, no session").unwrap();
        assert!(bring_back(&loose, &notes, &[], false).unwrap_err().contains("loose.md"));
        assert_eq!(read(&loose), "my own words, no session");
        // The folder is gone, also when the app opened without it: no other is created.
        let missing = tmp.0.join("missing");
        std::fs::remove_dir_all(&notes).unwrap();
        for dir in [&notes, &missing] {
            assert!(bring_back(&copy, dir, &[], false).unwrap_err().contains(&short(dir)));
            assert!(!dir.exists());
        }
        // An empty one took its place.
        std::fs::create_dir(tmp.0.join("placeholder")).unwrap(); // so that it gets another inode
        std::fs::create_dir(&notes).unwrap();
        folders().as_mut().unwrap().insert(notes.clone(), Some((u64::MAX, u64::MAX)));
        assert!(bring_back(&copy, &notes, &[], false).unwrap_err().contains("is gone"));
        assert_eq!(std::fs::read_dir(&notes).unwrap().count(), 0);
        // A subject whose folder can't be made.
        folders().as_mut().unwrap().insert(notes.clone(), None);
        std::fs::write(notes.join("Calculus"), "a file").unwrap();
        assert!(bring_back(&copy, &notes, &[], false).is_err());
        assert_eq!(read(&copy), text);
    }

    #[test]
    fn a_copy_can_stay_after_it_is_added() {
        let (tmp, notes, m) = opened("keep-copy");
        let (copy, text) = left_behind(&tmp, "x.md", &m, "");
        std::fs::remove_dir_all(notes.join("Calculus")).unwrap();
        let back = bring_back(&copy, &notes, &[], true).unwrap();
        assert_eq!((read(&copy), read(&back.file)), (text.clone(), text));
        assert!(kept_copies(copy.parent().unwrap(), &[back]).is_empty(), "nothing in it is missing from the notes");
    }

    #[test]
    fn kept_copies_lists_what_no_session_has() {
        let (tmp, _notes, mut m) = opened("listing");
        let dir = tmp.0.join("unsaved");
        assert!(kept_copies(&dir, &[]).is_empty(), "no folder yet");
        let (writing, _) = left_behind(&tmp, "a.md", &m, " x");
        let (same, _) = left_behind(&tmp, "b.md", &m, "");
        std::fs::write(&same, &m.source).unwrap();
        let (left, _) = left_behind(&tmp, "c.md", &m, " y");
        std::fs::write(dir.join("d.md"), "").unwrap();
        std::fs::write(dir.join("e.md"), "by hand").unwrap();
        std::fs::write(dir.join("f.md"), [0xff, 0xfe, 0x41]).unwrap();
        std::fs::write(dir.join("g.md.tmp"), "half").unwrap();
        m.rescued = Some(writing);
        let found = kept_copies(&dir, std::slice::from_ref(&m));
        let names: Vec<_> = found.iter().map(|k| (k.file.clone(), k.name.as_str())).collect();
        assert_eq!(names, [(left, m.title.as_str()), (dir.join("e.md"), "e.md"), (dir.join("f.md"), "f.md")]);
    }
}
