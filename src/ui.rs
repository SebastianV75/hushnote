//! The window, laid out like OpenCode: a sidebar without a background of its own (Home,
//! Search, New session, New notebook, then the notebooks, one group per subject), and a bordered main panel with the live
//! transcript as a chat in a 720 point column, a composer for "My notes", and a footer with the
//! notes folder and the You/Them level meters. Typing in Search (Ctrl+F) turns the sidebar list
//! into results from every session (see `search`). After the meeting the summary reads like an
//! assistant's answer: Key points, Decisions, Action items (checkboxes, due day on the right)
//! and Open questions, with the headings in the meeting's language.
//!
//! While recording with another window in front, a capsule overlay at the top centre of the screen
//! shows a red dot, the time and the last phrase (on Wayland it is a layer-shell surface and takes
//! no clicks).

use crate::audio::{Signal, Speaker};
use crate::config::{Config, Summaries};
use crate::destination::Destination;
use crate::export;
use crate::inhibit::Awake;
use crate::instance::{self, Launch};
use crate::llm::{self, Llm, Scope, clock};
use crate::run::Job;
use crate::search;
use crate::session::{Event, Line, Recording};
use crate::store::{self, Card, Meeting, Mode, Saved, Turn, INCOMPLETE};
use crate::update::{self, Version};
use rune::tok::TextStyle;
use rune::{
    Align, App, AppHandle, AppSpec, Color, Cx, El, Icon, Live, OverlayHandle, OverlaySpec, ScreenEdge, ScrollSpec, Side, TextEdit, Tx,
    Span, Waker, col, el, icon, row, text, text_input,
};
use rune_kit::{Markdown, MarkdownStyle};
use crate::{models, ollama};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

// ---- Look ----------------------------------------------------------------------------------

fn hex(s: &str) -> Color {
    rune::color::hex(s).unwrap_or_default()
}

/// The palette (dark first, as Rune and OpenCode).
struct P;
impl P {
    fn window() -> Color { hex("#0C0C0D") }
    fn panel() -> Color { hex("#141415") }
    fn raised() -> Color { hex("#1D1D1F") }
    fn line() -> Color { hex("#29292C") }
    fn code() -> Color { hex("#232326") }
    fn well() -> Color { hex("#111112") }
    fn text() -> Color { hex("#EDEDEE") }
    fn secondary() -> Color { hex("#8C8C92") }
    fn dim() -> Color { hex("#5C5C62") }
    fn accent() -> Color { hex("#4D8DFF") }
    fn rec() -> Color { hex("#F2564B") }
    fn warn() -> Color { hex("#F2C14E") }
    fn meter_off() -> Color { hex("#38383C") }
    fn clear() -> Color { Color { a: 0.0, ..hex("#141415") } }
}


const FONTS: &[&[u8]] = &[include_bytes!("../fonts/geist.ttf"), include_bytes!("../fonts/geist-mono.ttf")];
const FAMILIES: (&str, &str) = ("Geist", "Geist Mono");

fn sans(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight)
}
fn mono(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().features("'tnum' 1")
}

static HOME: Icon = Icon {
    name: "hn-home",
    view: 16.0,
    body: r#"<rect x="2.5" y="2.5" width="4.25" height="4.25" rx="1" stroke="currentColor"/><rect x="9.25" y="2.5" width="4.25" height="4.25" rx="1" stroke="currentColor"/><rect x="2.5" y="9.25" width="4.25" height="4.25" rx="1" stroke="currentColor"/><rect x="9.25" y="9.25" width="4.25" height="4.25" rx="1" stroke="currentColor"/>"#,
};
static SEARCH: Icon = Icon {
    name: "hn-search",
    view: 16.0,
    body: r#"<circle cx="7.25" cy="7.25" r="4.5" stroke="currentColor"/><path d="M10.6 10.6L13.5 13.5" stroke="currentColor" stroke-linecap="round"/>"#,
};
static NEW: Icon = Icon {
    name: "hn-new",
    view: 16.0,
    body: r#"<path d="M7.5 2.75H4A1.25 1.25 0 0 0 2.75 4V12A1.25 1.25 0 0 0 4 13.25H12A1.25 1.25 0 0 0 13.25 12V8.5" stroke="currentColor" stroke-linecap="round"/><path d="M11.6 2.4A1.3 1.3 0 0 1 13.6 4.4L8.4 9.6L6 10.2L6.6 7.8Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};
static CHEVRON: Icon = Icon {
    name: "hn-chevron",
    view: 16.0,
    body: r#"<path d="M4.5 6.5L8 10L11.5 6.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

static CHEVRON_RIGHT: Icon = Icon {
    name: "hn-chevron-right",
    view: 16.0,
    body: r#"<path d="M6.5 4.5L10 8L6.5 11.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static PLUS: Icon = Icon {
    name: "hn-plus",
    view: 16.0,
    body: r#"<path d="M8 3.5V12.5M3.5 8H12.5" stroke="currentColor" stroke-linecap="round"/>"#,
};
static BOOK: Icon = Icon {
    name: "hn-book",
    view: 16.0,
    body: r#"<path d="M3.5 3.25A1.25 1.25 0 0 1 4.75 2H12.5V11.5H4.75A1.25 1.25 0 0 0 3.5 12.75Z" stroke="currentColor" stroke-linejoin="round"/><path d="M3.5 12.75A1.25 1.25 0 0 0 4.75 14H12.5V11.5" stroke="currentColor" stroke-linejoin="round"/>"#,
};
static CHECK: Icon = Icon {
    name: "hn-check",
    view: 16.0,
    body: r#"<path d="M3.5 8.6L6.6 11.6L12.5 4.8" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

const METER_BARS: usize = 5;
const AUTOSAVE_S: f64 = 2.0;
/// While capturing, the dirty sessions are written this often instead of [`AUTOSAVE_S`] (lines
/// arrive constantly). A crash loses up to this interval plus the phrase still being spoken and
/// whatever is queued for transcription.
const REC_AUTOSAVE_S: f64 = 15.0;
/// On close the app waits for the transcript, giving up after this long without a new phrase
/// once the speech model is ready, or after [`CLOSE_MAX_S`] in all. Loading the model does not
/// count as a stall: that wait starts when [`Event::Ready`] arrives.
const CLOSE_STALL_S: f64 = 60.0;
const CLOSE_MAX_S: f64 = 600.0;
const CLOSE_LOADING: &str = "Loading the speech model; Hushnote closes when the transcript is done. Close again to quit now and lose the rest.";
const CLOSE_FINISHING: &str = "Finishing the transcript; Hushnote closes when it is done. Close again to quit now and lose the rest.";
/// How long the last phrases may take when the app is told to end from outside. What was already
/// transcribed is saved before waiting: a logout may allow as little as two seconds.
const QUIT_WAIT: Duration = Duration::from_secs(10);
/// How long ending waits for a command or a server that was writing to stop. A bit more than
/// what `run` gives a command before it forces it.
const CANCEL_WAIT: Duration = Duration::from_secs(3);
/// The most results the sidebar draws; a longer list asks for more letters.
const SEARCH_SHOWN: usize = 100;
/// In the warning about a conflict copy, which only shows once: other messages don't replace it.
const BOTH_KEPT: &str = "Both versions are kept";
const SAVE_FAILED: &str = "Could not save the session";
const CLOSE_UNSAVED: &str = "Some changes could not be saved. Close again to quit without them.";
/// The same, when a copy of everything was kept: where it is goes after it.
const CLOSE_KEPT: &str = "Not saved. A copy is in ";
/// The same, with phrases still to transcribe. What is lost goes first: a small window cuts the end.
const CLOSE_KEPT_PART: &str = "Closing loses the last phrases. The rest is in ";
const COLUMN: f32 = 720.0;
/// The column of Home and of a notebook cover: four cards of [`CARD_W`] across.
const COLUMN_WIDE: f32 = 960.0;
const CARD_W: f32 = 212.0;
const CARD_H: f32 = 172.0;
const CARD_GAP: f32 = 24.0;
/// The sheets of a notebook cover: four across, like the folders.
const SHEET_W: f32 = 212.0;
const SHEET_H: f32 = 204.0;

fn language_label(code: &str) -> String {
    models::LANGUAGES.iter().find(|(c, _)| *c == code).map(|(_, l)| l.to_string()).unwrap_or_else(|| code.to_uppercase())
}

/// `/home/me/Documents/Hushnote` → `~/Documents/Hushnote`.
fn tilde(path: &Path) -> String {
    match dirs::home_dir() {
        Some(home) if path.starts_with(&home) => format!("~/{}", path.strip_prefix(&home).unwrap().display()),
        _ => path.display().to_string(),
    }
}

/// "2026-11-18 09:00" → "18 Nov".
fn short_date(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date.get(..10).unwrap_or(""), "%Y-%m-%d")
        .map(|d| d.format("%-d %b").to_string())
        .unwrap_or_default()
}

/// "2026-11-17 10:00" → "Tue 17 Nov".
fn pretty_date(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date.get(..10).unwrap_or(""), "%Y-%m-%d")
        .map(|d| d.format("%a %-d %b").to_string())
        .unwrap_or_else(|_| date.to_string())
}

fn minutes(ms: u64) -> String {
    if ms > 0 && ms < 60_000 {
        return format!("{} s", ms.div_ceil(1000));
    }
    let m = (ms + 30_000) / 60_000;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min") }
}

// ---- State ---------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum View {
    Transcript,
    Summary,
    /// A class's review questions, one card at a time.
    Review,
    /// A chat about the session's notes, or about all the classes of its subject.
    Ask,
}

/// A question being answered: the answer so far shows in the chat.
struct Asking {
    file: PathBuf,
    question: String,
    /// The subject when it is about all its classes, else empty.
    scope: String,
    partial: String,
}

/// The window was closed with work pending. Times are `None` until the next poll sets them.
#[derive(Default)]
struct Closing {
    /// The app ends by itself once the transcript is done. False when it stayed because a save
    /// failed: then only closing again ends it.
    waiting: bool,
    since: Option<f64>,
    /// When the last phrase arrived.
    heard: Option<f64>,
    /// Closed again, or it took too long: end without the phrases still missing.
    skip_wait: bool,
}

enum Rec {
    Idle,
    /// Capturing into `file`. `t0` is the app clock at the start; `offset_ms` is where this
    /// stretch starts in the meeting (non-zero when a meeting is resumed).
    Live { handle: Option<Recording>, t0: f64, offset_ms: u64, file: PathBuf },
    /// Capture stopped; the last phrases are still being transcribed.
    Finishing { offset_ms: u64, end_ms: u64, file: PathBuf },
}

enum LlmMsg {
    Delta(PathBuf, String),
    /// The summary, and who wrote it ("Qwen3 4B", "Claude"…).
    Done(PathBuf, Result<String, String>, String),
    /// The title for the session, if it could be written, and the job that wrote it.
    Title(PathBuf, Job, Option<String>),
    /// The review questions, or why they could not be written.
    Review(PathBuf, Result<Vec<Card>, String>),
    /// A piece of the answer to a question about the file's session.
    AskDelta(PathBuf, String),
    /// The whole answer, or why there is none.
    Asked(PathBuf, Result<String, String>),
    State(ollama::Look),
}

#[derive(Clone, Copy, PartialEq)]
enum Fetch {
    Speech,
    Llm,
}

/// A one-click download in progress (a speech model, or the summary model through Ollama).
struct Download {
    what: Fetch,
    have: u64,
    total: u64,
    cancel: Arc<AtomicBool>,
}

enum DlMsg {
    Progress(u64, u64),
    Done(Fetch, Result<String, String>),
}

/// Where an update stands, once the notice's "Update" was pressed.
enum Upgrade {
    Idle,
    Downloading { version: Version, have: u64, total: u64 },
    /// The new binary is in place; it runs after a restart.
    Ready(Version),
    Failed(Version, String),
}

enum UpMsg {
    /// A check ended; `explicit` is "Check now", which reports errors.
    Checked { explicit: bool, result: Result<Version, String> },
    Progress(u64, u64),
    Done(Version, Result<(), String>),
}

/// Everything about updates (see `update`).
struct Updates {
    /// What was found by the last good check, and whether its notice was dismissed.
    state: update::State,
    /// The binary to replace, or why this copy can't update itself. Resolved once, at startup.
    target: Result<PathBuf, String>,
    phase: Upgrade,
    checking: bool,
    /// The outcome of the last "Check now", and whether it is an error.
    note: Option<(String, bool)>,
    /// Whether recording or other work is on (read by the installer right before the swap).
    blocked: Arc<AtomicBool>,
    /// "Restart" was pressed; `poll` relaunches.
    restart: bool,
}

impl Updates {
    fn new() -> Updates {
        Updates {
            state: update::State::load(),
            target: update::install_target(),
            phase: Upgrade::Idle,
            checking: false,
            note: None,
            blocked: Arc::new(AtomicBool::new(false)),
            restart: false,
        }
    }
}

/// The sidebar's search box and what it found.
struct Search {
    edit: TextEdit,
    /// What `hits` answers, or will answer while `pending` (`search::needle` of the box).
    needle: String,
    hits: Vec<search::Hit>,
    /// A new query is still being searched, so `hits` belong to the previous one.
    pending: bool,
    /// The highlighted result.
    at: usize,
}

impl Search {
    fn new(query: &str) -> Search {
        let mut edit = TextEdit::new(query);
        edit.focused = true;
        Search { edit, needle: String::new(), hits: Vec::new(), pending: false, at: 0 }
    }
}

struct Meters {
    me: Vec<Live<Color>>,
    them: Vec<Live<Color>>,
}

impl Meters {
    fn new() -> Meters {
        let bars = || (0..METER_BARS).map(|_| Live::new(P::meter_off())).collect();
        Meters { me: bars(), them: bars() }
    }
}

fn set_meter(bars: &[Live<Color>], level: f32) {
    let lit = (level.clamp(0.0, 1.0) * METER_BARS as f32).ceil() as usize;
    for (i, bar) in bars.iter().enumerate() {
        bar.set(if i < lit { P::accent() } else { P::meter_off() });
    }
}

/// "Send your notes to Anthropic?", before the first time something goes to `to`.
struct Question {
    provider: Summaries,
    to: Destination,
    then: Then,
    /// The open session's summary when it came up. A yes writes only over that one.
    summary: String,
}

/// What was asked for when the question came up, to go on with it after a yes.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Switch,
    Summarize,
    /// Another service picked in the menu while the open session's summary waits: a yes
    /// switches to it and writes that summary, and the button says so.
    WriteWaiting,
    Ask,
    Review,
}

pub struct Ui {
    config: Config,
    /// Why `config.json` could not be read. While set, `config` holds the defaults and is not
    /// written: the file still has the user's settings.
    config_problem: Option<String>,
    meetings: Vec<Meeting>,
    /// `None` is Home, or a notebook cover when `notebook` is set.
    selected: Option<usize>,
    /// The notebook cover on screen (`store::Group::key`); only with `selected == None`.
    notebook: Option<String>,
    /// The cover is running "Review all": the flashcards of every class of the notebook.
    nb_review: bool,
    notes: TextEdit,
    view: View,
    rec: Rec,
    /// The tracks that stopped delivering audio during this recording.
    lost: Vec<Speaker>,
    /// The microphone delivers only exact silence.
    muted: bool,
    /// The speech model of the current recording is loaded. True while idle, so a close that
    /// is not waiting on a load keeps the usual stall.
    model_ready: bool,
    /// Keeps the screen awake while `rec` is live (released by `stop_recording`, `Finished` and `relaunch`).
    awake: Awake,
    /// The app clock, in seconds, as of the last poll.
    now: f64,
    events: (Sender<Event>, Receiver<Event>),
    llm: (Sender<LlmMsg>, Receiver<LlmMsg>),
    wake: Waker,
    meters: Meters,
    summarizing: Option<PathBuf>,
    /// What writes the summary, the title of each session that just got one, the review and the
    /// answer: to cancel it.
    summary_job: Job,
    titling: Vec<(PathBuf, Job)>,
    /// The job whose title may still be applied, for each session: the latest accepted summary.
    title_job: HashMap<PathBuf, Job>,
    review_job: Job,
    ask_job: Job,
    /// The last thing that couldn't be written: for which session, where it shows, and why. In
    /// full there, because the footer cuts it.
    failure: Option<(PathBuf, View, String)>,
    /// The summary being written; it replaces the stored one only once it is complete.
    summary_draft: String,
    /// The summary and the review questions there were when the ones being written were asked for.
    /// A different one by the time they end came from outside, and is kept.
    summary_before: String,
    review_before: Vec<Card>,
    closing: Option<Closing>,
    /// To bring the window back while a close waits.
    app: Option<AppHandle<Ui>>,
    /// The class whose review questions are being written.
    reviewing: Option<PathBuf>,
    /// The card on screen in the review, and whether its answer is showing.
    card: usize,
    revealed: bool,
    /// The question box of the Ask view.
    ask_input: TextEdit,
    /// Whether the Ask scope is all the classes of the subject (when that is possible).
    ask_all: bool,
    asking: Option<Asking>,
    /// Clear asked to delete the saved questions of the open session.
    clearing: bool,
    /// A message for the footer, and whether it is a warning.
    status: Option<(String, bool)>,
    /// Meetings with something new (a summary arrived while looking elsewhere).
    unseen: HashSet<PathBuf>,
    /// Meetings whose transcription or summary failed.
    warned: HashSet<PathBuf>,
    /// Sessions whose summary didn't start by itself: where it goes isn't accepted yet.
    waiting: HashSet<PathBuf>,
    /// The button (its key) whose menu of places that write the summary is open.
    menu: Option<&'static str>,
    question: Option<Question>,
    /// Sessions whose last save failed: their edits live only in memory until a save works.
    unsaved: HashSet<PathBuf>,
    /// Copies in `unsaved/` that aren't in the notes folder, for the sidebar's notice.
    kept: Vec<store::Kept>,
    /// Why the last "Add to notes" left some of them there.
    kept_problem: Option<String>,
    search: Option<Search>,
    /// Results from the search threads, with the number of the search they answer.
    found: (Sender<(u64, Vec<search::Hit>)>, Receiver<(u64, Vec<search::Hit>)>),
    /// The number of the latest search; older ones stop and their results are dropped.
    search_seq: Arc<AtomicU64>,
    /// A session was saved or moved since the results were made.
    search_stale: bool,
    /// When the open meeting changed without being saved yet.
    dirty: Option<f64>,
    /// The subject of the open session was edited since the last save: it may need a new folder.
    subject_touched: bool,
    /// Sessions that should move to their ideal path but are busy (recording, summarizing…).
    relocate_pending: HashSet<PathBuf>,
    /// Scenes for screenshots fill in sample meetings that must never be written to disk.
    demo: bool,
    capsule: Option<OverlayHandle<Capsule>>,
    capsule_shown: Capsule,
    download: Option<Download>,
    dl: (Sender<DlMsg>, Receiver<DlMsg>),
    /// Whether the summary model is there (`None` while it is being checked).
    llm_state: Option<ollama::State>,
    /// Ollama said this model runs on another server, even if its name does not end in `cloud`.
    llm_runs_elsewhere: bool,
    /// Screenshot scenes decide this instead of the disk.
    speech_ready_override: Option<bool>,
    detector_missing_override: Option<bool>,
    /// What "New session" creates; chosen before the recording starts.
    new_mode: Mode,
    /// The subject box in the header, for the open session.
    subject: TextEdit,
    /// Sidebar groups (`store::Group::key`) the user collapsed; everything starts open.
    closed: HashSet<String>,
    /// The "Notebook name" box of "New notebook", while it is open.
    notebook_input: Option<TextEdit>,
    /// The footer message of the last export and the folder it went to, for "Open folder".
    exported: Option<(String, PathBuf)>,
    updates: Updates,
    up: (Sender<UpMsg>, Receiver<UpMsg>),
}

impl Ui {
    fn new(capsule: Option<OverlayHandle<Capsule>>) -> Ui {
        let (config, config_problem) = Config::load();
        let meetings = store::list(&config.notes_dir);
        let notes = TextEdit::new(meetings.first().map(|m| m.notes.clone()).unwrap_or_default());
        let subject = TextEdit::new(meetings.first().map(|m| m.subject.clone()).unwrap_or_default());
        let mut ui = Ui {
            selected: (!meetings.is_empty()).then_some(0),
            notebook: None,
            nb_review: false,
            meetings,
            config,
            config_problem,
            notes,
            view: View::Transcript,
            rec: Rec::Idle,
            lost: Vec::new(),
            muted: false,
            model_ready: true,
            awake: Awake::system(),
            now: 0.0,
            events: mpsc::channel(),
            llm: mpsc::channel(),
            wake: std::sync::Arc::new(|| {}),
            meters: Meters::new(),
            summarizing: None,
            summary_job: Job::default(),
            titling: Vec::new(),
            title_job: HashMap::new(),
            review_job: Job::default(),
            ask_job: Job::default(),
            failure: None,
            summary_draft: String::new(),
            summary_before: String::new(),
            review_before: Vec::new(),
            closing: None,
            app: None,
            reviewing: None,
            card: 0,
            revealed: false,
            ask_input: TextEdit::new(""),
            ask_all: false,
            asking: None,
            clearing: false,
            status: None,
            unseen: HashSet::new(),
            warned: HashSet::new(),
            waiting: HashSet::new(),
            menu: None,
            question: None,
            unsaved: HashSet::new(),
            kept: Vec::new(),
            kept_problem: None,
            search: None,
            found: mpsc::channel(),
            search_seq: Arc::new(AtomicU64::new(0)),
            search_stale: false,
            dirty: None,
            subject_touched: false,
            relocate_pending: HashSet::new(),
            demo: false,
            capsule,
            capsule_shown: Default::default(),
            download: None,
            dl: mpsc::channel(),
            llm_state: None,
            llm_runs_elsewhere: false,
            speech_ready_override: None,
            detector_missing_override: None,
            new_mode: Mode::Meeting,
            subject,
            closed: HashSet::new(),
            notebook_input: None,
            exported: None,
            updates: Updates::new(),
            up: mpsc::channel(),
        };
        if let Some(m) = ui.current() {
            ui.view = default_view(m);
        }
        ui.look_for_kept();
        crate::session::prewarm(&ui.config.speech_model);
        ui
    }

    fn speech_ready(&self) -> bool {
        self.speech_ready_override.unwrap_or_else(|| models::ready(&self.config.speech_model))
    }

    /// Whether the voice detector is missing: canceled, failed, or never downloaded. Recording works
    /// without it, so it doesn't count for `speech_ready`.
    fn detector_missing(&self) -> bool {
        self.detector_missing_override.unwrap_or_else(|| !self.demo && !models::VAD.installed())
    }

    /// The catalog entry for the configured model (the language's for a path outside it).
    fn speech_artifact(&self) -> &'static models::Artifact {
        models::for_path(&self.config.speech_model).unwrap_or_else(|| models::for_language(&self.config.language))
    }

    /// Whether summaries can be written now: Ollama has the model, or the CLI is installed.
    fn summaries_ready(&self) -> bool {
        match self.config.summaries {
            Summaries::Local => self.llm_state == Some(ollama::State::Ready),
            p => self.demo || p.installed(),
        }
    }

    /// Whether Home should offer to set up summaries (not while Ollama is still being asked).
    fn summaries_need_setup(&self) -> bool {
        match self.config.summaries {
            Summaries::Local => matches!(self.llm_state, Some(ollama::State::Missing | ollama::State::NotRunning)),
            _ => !self.summaries_ready(),
        }
    }

    /// Downloads the configured speech model and Silero VAD in the background, or only Silero VAD
    /// if the model is already there.
    fn download_speech(&mut self) {
        if self.download.is_some() || self.demo {
            return;
        }
        let only_detector = self.speech_ready();
        let artifact = if only_detector { &models::VAD } else { self.speech_artifact() };
        // It goes to the standard folder: a model missing from another one is used from there.
        if !only_detector && self.config.speech_model != artifact.path() {
            self.config.speech_model = artifact.path();
            self.save_config();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.download = Some(Download { what: Fetch::Speech, have: 0, total: artifact.bytes, cancel: cancel.clone() });
        self.status = None;
        let (tx, wake) = (self.dl.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let mut shown = 0u64;
            let result = artifact
                .download(&cancel, |have, total| {
                    if have.abs_diff(shown) >= total / 300 || have == total {
                        shown = have;
                        let _ = tx.send(DlMsg::Progress(have, total));
                        wake();
                    }
                })
                .map(|_| match only_detector {
                    true => "The voice detector is ready.".to_string(),
                    false => format!("{} is ready. Press New session to start.", artifact.name),
                });
            let _ = tx.send(DlMsg::Done(Fetch::Speech, result));
            wake();
        });
    }

    /// Pulls the summary model through Ollama in the background.
    fn download_llm(&mut self) {
        if self.download.is_some() || self.demo {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.download = Some(Download { what: Fetch::Llm, have: 0, total: 0, cancel });
        let (url, model) = (self.config.llm_url.clone(), self.config.llm_model.clone());
        let (tx, wake) = (self.dl.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let mut shown = 0u64;
            let result = ollama::pull(&url, &model, |have, total| {
                if have.abs_diff(shown) >= total / 300 || have == total {
                    shown = have;
                    let _ = tx.send(DlMsg::Progress(have, total));
                    wake();
                }
            })
            .map(|_| format!("{model} is ready for summaries."));
            let _ = tx.send(DlMsg::Done(Fetch::Llm, result));
            wake();
        });
    }

    fn cancel_download(&mut self) {
        if let Some(d) = &self.download {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Asks the summary server whether it has the model, in the background.
    fn check_llm(&mut self) {
        if self.demo {
            return;
        }
        self.llm_state = None;
        self.refresh_llm();
    }

    /// The same, with what was known on screen until the answer comes.
    fn refresh_llm(&self) {
        if self.demo {
            return;
        }
        let (url, model) = (self.config.llm_url.clone(), self.config.llm_model.clone());
        let (tx, wake) = (self.llm.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(LlmMsg::State(ollama::look(&url, &model)));
            wake();
        });
    }

    /// Whether a command or a server is writing something.
    fn writing(&self) -> bool {
        self.summarizing.is_some() || self.reviewing.is_some() || self.asking.is_some() || !self.titling.is_empty()
    }

    /// Why the app must not install or restart now: it would interrupt or lose work.
    fn update_blocker(&self) -> Option<&'static str> {
        if !matches!(self.rec, Rec::Idle) {
            Some("Stop the recording first")
        } else if self.writing() {
            Some("Wait for the summary or answer to finish")
        } else if self.download.is_some() {
            Some("Wait for the download to finish")
        } else {
            None
        }
    }

    fn save_update_state(&mut self) {
        if !self.demo {
            let _ = self.updates.state.save();
        }
    }

    /// Asks GitHub for the latest release in the background. At startup (`explicit` false) it
    /// only happens when the setting is on and the last good check is a day old, and failures
    /// are silent; "Check now" always asks and says what happened.
    fn check_for_updates(&mut self, explicit: bool) {
        if self.demo || self.updates.checking {
            return;
        }
        // Without the user's settings, whether they turned this off isn't known.
        if !explicit && !(self.config_problem.is_none() && self.config.check_updates && self.updates.state.due(update::now())) {
            return;
        }
        self.updates.checking = true;
        self.updates.note = None;
        let (tx, wake) = (self.up.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let _ = tx.send(UpMsg::Checked { explicit, result: update::check_latest() });
            wake();
        });
    }

    /// Downloads, checks and installs `version` in the background.
    fn begin_update(&mut self, version: Version) {
        if self.demo || self.update_blocker().is_some() || matches!(self.updates.phase, Upgrade::Downloading { .. } | Upgrade::Ready(_)) {
            return;
        }
        let Ok(target) = self.updates.target.clone() else { return };
        self.updates.phase = Upgrade::Downloading { version, have: 0, total: 0 };
        let (tx, wake, blocked) = (self.up.0.clone(), self.wake.clone(), self.updates.blocked.clone());
        std::thread::spawn(move || {
            let progress = |have, total| {
                let _ = tx.send(UpMsg::Progress(have, total));
                wake();
            };
            let result = update::install(version, &target, progress, &|| !blocked.load(Ordering::Relaxed));
            let _ = tx.send(UpMsg::Done(version, result));
            wake();
        });
    }

    fn dismiss_update(&mut self) {
        self.updates.state.dismissed = self.updates.state.available.clone();
        self.updates.phase = Upgrade::Idle;
        self.save_update_state();
    }

    fn open_releases(&mut self) {
        if let Err(e) = std::process::Command::new("xdg-open").arg(update::RELEASES_URL).spawn() {
            self.warn(format!("Could not open the browser: {e}"));
        }
    }

    /// Saves what is pending and replaces this process with the new binary (same arguments,
    /// environment and folder), so a service manager sees one process that never exits. It only
    /// returns when the restart was refused or `exec` failed; the reason is in the footer.
    fn relaunch(&mut self) {
        if self.demo || !matches!(self.updates.phase, Upgrade::Ready(_)) {
            return;
        }
        if let Some(reason) = self.update_blocker() {
            self.warn(format!("Can't restart now: {}.", reason.to_lowercase()));
            return;
        }
        let Ok(target) = self.updates.target.clone() else { return };
        if let Some(i) = self.selected {
            self.meetings[i].notes = self.notes.text.clone();
        }
        self.status = None;
        self.save_current();
        self.retry_unsaved();
        if self.status.is_some() || !self.unsaved.is_empty() {
            return; // something did not save: stay, and show why
        }
        use std::os::unix::process::CommandExt;
        self.awake.set(false);
        let e = std::process::Command::new(&target).args(std::env::args_os().skip(1)).exec();
        self.warn(format!("Could not start the new version: {e}"));
    }

    /// Tries again the sessions whose save failed earlier; forgets those that no longer exist.
    fn retry_unsaved(&mut self) {
        let files: Vec<PathBuf> = self.unsaved.iter().cloned().collect();
        for file in files {
            match self.index_of(&file) {
                Some(i) => self.save(i),
                None => {
                    self.unsaved.remove(&file);
                }
            }
        }
        self.retry_relocations();
    }

    fn look_for_kept(&mut self) {
        self.kept = store::kept_copies(&crate::config::unsaved_dir(), &self.meetings);
    }

    /// "Add to notes": the kept copies become sessions of the notes folder. Those that can't stay
    /// where they are, and the notice says why.
    fn add_kept(&mut self) {
        if self.demo {
            return;
        }
        let dir = self.config.notes_dir.clone();
        // With no sessions, it may be the empty folder of a disk that isn't connected: what is
        // written there disappears from sight when it is, so the copies stay.
        let on_disk = store::list(&dir);
        let keep = on_disk.is_empty();
        let in_folder = |k: &store::Kept| std::fs::read_to_string(&k.file).is_ok_and(|text| on_disk.iter().any(|m| m.source == text));
        let there: Vec<PathBuf> = self.kept.iter().filter(|k| in_folder(k)).map(|k| k.file.clone()).collect();
        // The folder may have come back since Hushnote opened: its sessions have to be known here,
        // or a copy of one of them would be added again.
        for m in on_disk {
            if self.index_of(&m.file).is_none() {
                self.insert_session(m);
            }
        }
        let missing = store::kept_copies(&crate::config::unsaved_dir(), &self.meetings);
        let (left, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.kept).into_iter().partition(|k| missing.iter().any(|m| m.file == k.file));
        self.kept = left;
        // A copy also goes from the notice when the person moved or deleted it: that isn't said.
        let already = !gone.is_empty() && gone.iter().all(|k| there.contains(&k.file));
        self.kept_problem = None;
        let mut added = Vec::new();
        for copy in std::mem::take(&mut self.kept) {
            match store::bring_back(&copy.file, &dir, &self.meetings, keep) {
                Ok(m) => {
                    added.push(m.title.clone());
                    self.unseen.insert(m.file.clone());
                    let at = self.insert_session(m);
                    self.save(at); // the title may have changed
                }
                Err(e) => self.kept_problem = Some(e),
            }
        }
        self.look_for_kept();
        let what = match added.as_slice() {
            [] => {
                if already && self.kept_problem.is_none() {
                    self.inform("Already in your notes folder.");
                }
                return;
            }
            [title] => format!("Added \"{title}\""),
            all => format!("Added {} sessions", all.len()),
        };
        self.inform(if keep { format!("{what}. A copy also stays in {}.", tilde(&crate::config::unsaved_dir())) } else { format!("{what} to your notes folder.") });
    }

    /// Puts a session in its place in the list; the open one stays open. Returns where it is.
    fn insert_session(&mut self, m: Meeting) -> usize {
        let at = self.meetings.partition_point(|o| (&o.date, &o.file) > (&m.date, &m.file));
        self.meetings.insert(at, m);
        if let Some(i) = self.selected.as_mut().filter(|i| **i >= at) {
            *i += 1;
        }
        self.search_stale = true;
        at
    }

    /// What closing again does with what couldn't be saved.
    fn close_message(&self) -> String {
        let kept = |f: &PathBuf| self.index_of(f).is_some_and(|i| self.meetings[i].is_kept());
        if self.unsaved.iter().all(kept) {
            let copies = tilde(&crate::config::unsaved_dir());
            // Phrases still in the queue are in no file.
            if matches!(self.rec, Rec::Idle) { format!("{CLOSE_KEPT}{copies}. Close again to quit.") } else { format!("{CLOSE_KEPT_PART}{copies}") }
        } else {
            CLOSE_UNSAVED.into()
        }
    }

    fn index_of(&self, file: &Path) -> Option<usize> {
        self.meetings.iter().position(|m| m.file == file)
    }

    fn current(&self) -> Option<&Meeting> {
        self.selected.and_then(|i| self.meetings.get(i))
    }

    fn rec_file(&self) -> Option<&Path> {
        match &self.rec {
            Rec::Idle => None,
            Rec::Live { file, .. } | Rec::Finishing { file, .. } => Some(file),
        }
    }

    fn is_live(&self, m: &Meeting) -> bool {
        matches!(&self.rec, Rec::Live { file, .. } if *file == m.file)
    }

    fn elapsed_ms(&self) -> u64 {
        match &self.rec {
            Rec::Live { t0, offset_ms, .. } => offset_ms + ((self.now - t0).max(0.0) * 1000.0) as u64,
            Rec::Finishing { end_ms, .. } => *end_ms,
            Rec::Idle => 0,
        }
    }

    fn warn(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), true));
    }

    /// Says something in passing: a warning on screen stays.
    fn inform(&mut self, msg: impl Into<String>) {
        if !self.status.as_ref().is_some_and(|s| s.1) {
            self.status = Some((msg.into(), false));
        }
    }

    /// Takes the message off, unless it is the only notice of a conflict copy.
    fn clear_status(&mut self) {
        self.status.take_if(|s| !s.0.contains(BOTH_KEPT));
    }

    /// Writes the session if it changed, or takes in what changed in its file.
    fn save(&mut self, i: usize) {
        self.search_stale = true;
        if self.demo {
            return;
        }
        let Some(m) = self.meetings.get_mut(i) else { return };
        let (notes, subject, copy) = (m.notes.clone(), m.subject.clone(), m.rescued.clone());
        let result = m.save();
        let file = m.file.clone();
        if copy.is_some() && copy != m.rescued {
            self.look_for_kept(); // left behind if the person edited it
            self.kept_problem = None;
        }
        // The boxes must show what was taken in, or typing would bring the old text back.
        if self.selected == Some(i) {
            let m = &self.meetings[i];
            if m.notes != notes {
                let focused = self.notes.focused;
                self.notes = TextEdit::new(m.notes.clone());
                self.notes.focused = focused;
            }
            if m.subject != subject {
                self.subject = TextEdit::new(m.subject.clone());
            }
            self.card = self.card.min(m.review.len().saturating_sub(1));
        }
        match result {
            Ok(saved) => {
                self.unsaved.remove(&file);
                if self.unsaved.is_empty() {
                    self.status.take_if(|s| s.0.starts_with(SAVE_FAILED) || says_close(&s.0)); // no longer true
                }
                let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match saved {
                    // The path goes first: the footer cuts what doesn't fit.
                    Saved::Conflict(copy) if copy.parent() != file.parent() => {
                        self.warn(format!("{} was edited, so it stays there. {} was saved without that edit.", tilde(&copy), name(&file)))
                    }
                    Saved::Conflict(copy) => self.warn(format!("{} was also edited outside Hushnote. {BOTH_KEPT}; the other one is \"{}\".", name(&file), name(&copy))),
                    Saved::Recreated => self.warn(format!("{} had been removed outside Hushnote; it was written again.", name(&file))),
                    Saved::Unchanged | Saved::Written | Saved::Reloaded => {}
                }
            }
            Err(e) => {
                self.unsaved.insert(file);
                self.dirty.get_or_insert(self.now);
                self.warn(format!("{SAVE_FAILED}: {e}"));
            }
        }
    }

    /// Writes the open session, and the one being recorded when it is another one. While live,
    /// the written `duration_ms` is the elapsed time so far (absolute: it already includes the
    /// offset), so a crashed recording reopens with a sensible length and resuming does not
    /// overlap; `stop_recording` writes the same absolute value.
    fn save_current(&mut self) {
        if let Some(r) = self.rec_file().and_then(|f| self.index_of(f)) {
            if matches!(self.rec, Rec::Live { .. }) {
                self.meetings[r].duration_ms = self.elapsed_ms();
            }
            if self.selected != Some(r) {
                self.save(r);
            }
        }
        if let Some(i) = self.selected {
            self.save(i);
            if std::mem::take(&mut self.subject_touched) {
                let file = self.meetings[i].file.clone();
                self.try_relocate(&file);
            }
        }
        // What couldn't be saved is tried again, also from Home or another session.
        self.dirty = (!self.unsaved.is_empty()).then_some(self.now);
    }

    /// Saves what changed once it has waited long enough (longer while recording). Returns how
    /// long to wait before calling again, when something is still pending. A failed save is
    /// tried again after another interval, and warns only the first time.
    fn autosave(&mut self, t: f64) -> Option<f64> {
        let since = self.dirty?;
        let wait = if matches!(self.rec, Rec::Live { .. }) { REC_AUTOSAVE_S } else { AUTOSAVE_S };
        if t - since < wait {
            return Some(wait - (t - since));
        }
        let (before, status) = (self.unsaved.clone(), self.status.clone());
        self.save_current();
        self.retry_unsaved(); // so a session that failed earlier does not keep this one dirty
        if !self.unsaved.is_empty() {
            self.dirty = Some(t);
            // The same save failure again: do not bring back a warning the user dismissed.
            // Any other message (a failed move, a different error) is shown.
            let repeat = self.unsaved == before
                && self.status.as_ref().is_some_and(|s| s.0.starts_with(SAVE_FAILED))
                && status.as_ref().is_none_or(|s| Some(s) == self.status.as_ref() || says_close(&s.0));
            if repeat {
                // Whether there is a copy may have changed since.
                self.status = status.map(|s| if says_close(&s.0) { (self.close_message(), true) } else { s });
            }
            return Some(wait);
        }
        self.dirty = None;
        None
    }

    /// Moves the session at `file` to its ideal path (subject folder, readable name), or marks
    /// it pending when it is busy and tries again later. References by path follow the move.
    fn try_relocate(&mut self, file: &Path) {
        if self.demo {
            return;
        }
        let Some(i) = self.index_of(file) else {
            self.relocate_pending.remove(file);
            return;
        };
        let mut busy = vec![self.rec_file(), self.summarizing.as_deref(), self.reviewing.as_deref(), self.asking.as_ref().map(|a| a.file.as_path())];
        busy.extend(self.titling.iter().map(|(file, _)| Some(file.as_path())));
        if !store::may_relocate(file, &busy) || self.unsaved.contains(file) {
            self.relocate_pending.insert(file.to_path_buf());
            return;
        }
        self.relocate_pending.remove(file);
        self.save(i); // take in outside edits before the file moves
        if self.unsaved.contains(file) {
            self.relocate_pending.insert(file.to_path_buf());
            return;
        }
        let taken: Vec<PathBuf> = self.meetings.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, m)| m.file.clone()).collect();
        let notes_dir = self.config.notes_dir.clone();
        match self.meetings[i].relocate(&notes_dir, &taken) {
            Ok(Some(old)) => {
                self.search_stale = true;
                self.unsaved.remove(&old);
                let new = self.meetings[i].file.clone();
                if self.unseen.remove(&old) {
                    self.unseen.insert(new.clone());
                }
                if self.waiting.remove(&old) {
                    self.waiting.insert(new.clone());
                }
                if let Some((file, ..)) = self.failure.as_mut().filter(|f| f.0 == old) {
                    *file = new.clone();
                }
                if self.warned.remove(&old) {
                    self.warned.insert(new.clone());
                }
                if let Some(job) = self.title_job.remove(&old) {
                    self.title_job.insert(new.clone(), job);
                }
                for (path, _) in &mut self.titling {
                    if *path == old {
                        *path = new.clone();
                    }
                }
            }
            Ok(None) => {}
            Err(e) => self.warn(format!("Could not move the session: {e}")),
        }
    }

    /// Retries the moves that were postponed because the session was busy.
    fn retry_relocations(&mut self) {
        if self.relocate_pending.is_empty() {
            return;
        }
        let pending: Vec<PathBuf> = self.relocate_pending.iter().cloned().collect();
        for file in pending {
            self.try_relocate(&file);
        }
    }

    fn go_home(&mut self) {
        self.save_current();
        self.selected = None;
        self.notebook = None;
        self.nb_review = false;
        self.clearing = false;
    }

    /// Shows the cover of the notebook `key` (`store::Group::key`).
    fn open_notebook(&mut self, key: &str) {
        self.save_current();
        self.selected = None;
        self.notebook = Some(key.to_string());
        self.nb_review = false;
        self.reset_review();
        self.clearing = false;
    }

    /// The group on the cover on screen, if it still has sessions.
    fn cover(&self) -> Option<store::Group> {
        let key = self.notebook.as_ref()?;
        store::notebooks(&self.meetings).into_iter().find(|g| &g.key == key)
    }

    /// The flashcards "Review all" goes through: `(session, card)` pairs of the open cover.
    fn deck(&self) -> Vec<(usize, usize)> {
        self.cover().map(|g| store::review_deck(&self.meetings, &g.indices)).unwrap_or_default()
    }

    fn select(&mut self, i: usize) {
        if self.selected == Some(i) {
            return;
        }
        self.save_current();
        self.selected = Some(i);
        // Show the file as it is now.
        if !self.meetings[i].source.is_empty() {
            self.save(i);
        }
        self.notebook = None;
        self.nb_review = false;
        self.notes = TextEdit::new(self.meetings[i].notes.clone());
        self.subject = TextEdit::new(self.meetings[i].subject.clone());
        self.view = default_view(&self.meetings[i]);
        if self.summarizing.as_deref() == Some(self.meetings[i].file.as_path()) || self.waiting.contains(&self.meetings[i].file) {
            self.view = View::Summary;
        }
        self.reset_review();
        self.ask_all = false;
        self.ask_input = TextEdit::new("");
        self.clearing = false;
        let file = self.meetings[i].file.clone();
        self.unseen.remove(&file);
    }

    /// "New session": what the Mode chip says, with no subject.
    fn new_meeting(&mut self) {
        self.new_session(self.new_mode, String::new());
    }

    /// "New notebook": a first class under the typed name.
    fn confirm_notebook(&mut self) {
        let Some(name) = self.notebook_input.as_ref().map(|e| e.text.split_whitespace().collect::<Vec<_>>().join(" ")) else { return };
        if name.is_empty() || !matches!(self.rec, Rec::Idle) {
            return;
        }
        self.notebook_input = None;
        self.new_session(Mode::Class, name);
    }

    /// Creates a session of `mode` in `subject` and starts recording it.
    fn new_session(&mut self, mode: Mode, subject: String) {
        if !matches!(self.rec, Rec::Idle) {
            return;
        }
        if !self.speech_ready() {
            self.selected = None;
            self.notebook = None;
            self.download_speech();
            self.status = Some(("Downloading the speech model first. It only happens once.".into(), false));
            return;
        }
        let mut meeting = Meeting::new(&self.config.notes_dir, mode);
        meeting.subject = subject;
        // New sessions start in their subject's folder, named by date and time until the title arrives.
        if let Some(name) = meeting.file.file_name().map(|n| n.to_os_string()) {
            meeting.file = store::subject_dir(&self.config.notes_dir, &meeting.subject).join(name);
        }
        self.save_current();
        self.meetings.insert(0, meeting);
        self.selected = None;
        self.select(0);
        self.view = View::Transcript;
        self.start_recording();
        if matches!(self.rec, Rec::Idle) {
            // Recording could not start: don't leave an empty meeting behind.
            let gone = self.meetings.remove(0);
            self.unsaved.remove(&gone.file);
            self.selected = None;
        }
    }

    /// Ctrl+R stops the recording from any view. With none, it presses the button of the view that
    /// starts one: "Record" in a transcript, "New class" on a cover, "New session" elsewhere.
    fn record_key(&mut self) {
        match self.rec {
            Rec::Live { .. } => return self.stop_recording(),
            Rec::Finishing { .. } => return,
            Rec::Idle => {}
        }
        if self.selected.is_some() && self.view == View::Transcript {
            return if self.speech_ready() { self.start_recording() } else { self.download_speech() };
        }
        // Opening the new session empties the Ask field, and the person may be halfway through a question.
        let mut asking = std::mem::replace(&mut self.ask_input, TextEdit::new(""));
        match self.cover() {
            Some(g) => self.new_in(&g),
            None => self.new_meeting(),
        }
        asking.focused = false;
        self.ask_input = asking;
    }

    /// Whether a question or a menu is open. The window's shortcuts wait for it.
    fn is_asking(&self) -> bool {
        self.question.is_some() || self.menu.is_some() || self.asks_to_clear()
    }

    /// Records into the open meeting, after whatever it already has.
    fn start_recording(&mut self) {
        let Some(i) = self.selected else { return };
        if !matches!(self.rec, Rec::Idle) {
            return;
        }
        let (me, them) = (self.meters.me.clone(), self.meters.them.clone());
        let levels = std::sync::Arc::new(move |speaker: Speaker, level: f32| match speaker {
            Speaker::Them => set_meter(&them, level),
            _ => set_meter(&me, level),
        });
        let m = &self.meetings[i];
        let offset_ms = m.duration_ms;
        let file = m.file.clone();
        let started = if self.demo {
            Ok(None) // scenes and tests never open the microphone
        } else {
            Recording::start(
                self.config.speech_model.clone(),
                self.config.language(),
                self.config.system_audio,
                self.events.0.clone(),
                self.wake.clone(),
                levels,
            )
            .map(Some)
        };
        match started {
            Ok(handle) => {
                self.lost.clear();
                self.muted = false;
                self.model_ready = false;
                self.closing = None; // the user stayed: a close left waiting must not cut this short
                self.rec = Rec::Live { handle, t0: self.now, offset_ms, file };
                self.awake.set(true);
                self.view = View::Transcript;
                self.notes.focused = true; // the person can write at once
                self.clear_status();
                self.place_capsule(FOCUSED.load(Ordering::Relaxed));
            }
            Err(e) => self.warn(e),
        }
    }

    fn stop_recording(&mut self) {
        let end_ms = self.elapsed_ms();
        // The class is over: let the screen lock again while the transcript finishes.
        self.awake.set(false);
        // Only a live capture changes state; one already finishing stays as it is.
        let live = matches!(self.rec, Rec::Live { .. }).then(|| std::mem::replace(&mut self.rec, Rec::Idle));
        if let Some(Rec::Live { handle, offset_ms, file, .. }) = live {
            if let Some(h) = handle {
                h.stop();
            }
            if let Some(i) = self.index_of(&file) {
                self.meetings[i].duration_ms = end_ms;
                self.save(i);
            }
            self.rec = Rec::Finishing { offset_ms, end_ms, file };
            self.inform(if self.model_ready { "Finishing the transcript…" } else { "Loading the speech model…" });
        }
        set_meter(&self.meters.me, 0.0);
        set_meter(&self.meters.them, 0.0);
        if let Some(c) = &self.capsule {
            c.hide();
        }
    }

    fn llm_for(&self, mode: Mode) -> Llm {
        let mut config = self.config.clone();
        if self.demo {
            config.saved = None; // so that it doesn't look at the person's file
        }
        Llm::from_config(&config).with_mode(mode)
    }

    fn summarize(&mut self) {
        let Some(i) = self.selected else { return };
        if self.summarizing.is_some() || !self.may_send(Then::Summarize) {
            return;
        }
        let m = &self.meetings[i];
        self.waiting.remove(&m.file);
        let (file, notes, lines) = (m.file.clone(), self.notes.text.clone(), m.lines.clone());
        let before = m.canonical().summary;
        let llm = self.llm_for(m.mode);
        let by = llm.by();
        let (tx, wake) = (self.llm.0.clone(), self.wake.clone());
        self.summary_draft.clear();
        self.summary_before = before;
        self.summarizing = Some(file.clone());
        // A rewrite: the title of the summary it replaces must not land afterwards.
        for (path, job) in &self.titling {
            if *path == file {
                job.cancel();
            }
        }
        self.summary_job = llm.job.clone();
        self.failure = None;
        self.view = View::Summary;
        std::thread::spawn(move || {
            let send = |msg: LlmMsg| {
                let _ = tx.send(msg);
                wake();
            };
            let result = llm.summarize(&notes, &lines, |delta| send(LlmMsg::Delta(file.clone(), delta.to_string())));
            let summary = result.clone().ok();
            send(LlmMsg::Done(file.clone(), result, by));
            // The summary is safe by now: a title that takes long, or fails, costs nothing.
            if let Some(summary) = summary {
                send(LlmMsg::Title(file, llm.job.clone(), llm.title(&summary).ok().filter(|t| !t.is_empty())));
            }
        });
    }

    /// The subject and the sessions in it, when the open session can be asked about all of
    /// them: it has a subject and at least one other session shares it.
    fn ask_subject(&self) -> Option<(String, Vec<&Meeting>)> {
        let m = self.current()?;
        let name = m.subject.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return None;
        }
        let all: Vec<&Meeting> = self.meetings.iter().filter(|o| store::matches_subject(o, Some(&name))).collect();
        (all.len() > 1).then_some((name, all))
    }

    /// Sends the question in the box, in the background; the answer streams into the chat.
    fn ask(&mut self) {
        let Some(i) = self.selected else { return };
        let question = self.ask_input.text.trim().to_string();
        let m = &self.meetings[i];
        if self.asking.is_some() || question.is_empty() || (m.summary.trim().is_empty() && m.lines.is_empty()) {
            return;
        }
        if !self.may_send(Then::Ask) {
            return; // the question stays in the box
        }
        let m = &self.meetings[i];
        let llm = self.llm_for(m.mode);
        let history = m.questions.clone();
        let budget = llm.ask_budget(&history, &question);
        let (scope, context) = match self.ask_subject().filter(|_| self.ask_all) {
            Some((name, classes)) => {
                let ctx = llm::ask_context(&Scope::Subject { name: &name, classes }, budget);
                (name, ctx)
            }
            None => (String::new(), llm::ask_context(&Scope::Session(m), budget)),
        };
        let file = m.file.clone();
        let (tx, wake) = (self.llm.0.clone(), self.wake.clone());
        self.asking = Some(Asking { file: file.clone(), question: question.clone(), scope, partial: String::new() });
        self.ask_job = llm.job.clone();
        self.failure = None;
        self.ask_input = TextEdit::new("");
        self.view = View::Ask;
        std::thread::spawn(move || {
            let send = |msg: LlmMsg| {
                let _ = tx.send(msg);
                wake();
            };
            let result = llm.ask(&context, &history, &question, |d| send(LlmMsg::AskDelta(file.clone(), d.to_string())));
            send(LlmMsg::Asked(file, result));
        });
    }

    /// Asks before deleting the saved questions. Nothing is written until the person says yes.
    fn clear_questions(&mut self) {
        let Some(i) = self.selected else { return };
        if self.asking.is_some() || self.meetings[i].questions.is_empty() {
            return;
        }
        self.clearing = true;
    }

    /// Whether the Ask view is waiting for an answer to Clear.
    fn asks_to_clear(&self) -> bool {
        self.clearing && self.asking.is_none() && self.current().is_some_and(|m| !m.questions.is_empty())
    }

    /// "Delete", or anything else, which leaves the questions as they were.
    fn answer_clear(&mut self, yes: bool) {
        if !self.clearing {
            return;
        }
        self.clearing = false;
        if !yes {
            return;
        }
        let Some(i) = self.selected else { return };
        if self.asking.is_some() || self.meetings[i].questions.is_empty() {
            return;
        }
        self.meetings[i].questions.clear();
        self.save(i);
    }

    fn reset_review(&mut self) {
        self.card = 0;
        self.revealed = false;
    }

    /// Moves to another card (`delta` of -1 or 1, stopping at the ends); its answer hides again.
    fn step_card(&mut self, delta: isize) {
        let len = if self.nb_review { self.deck().len() } else { self.current().map_or(0, |m| m.review.len()) };
        let to = step(self.card, len, delta);
        if to != self.card {
            self.card = to;
            self.revealed = false;
        }
    }

    /// Writes the class's review questions in the background. The old ones stay until the new
    /// ones arrive.
    fn generate_review(&mut self) {
        let Some(i) = self.selected else { return };
        let m = &self.meetings[i];
        if self.reviewing.is_some() || m.mode != Mode::Class || (m.summary.trim().is_empty() && m.lines.is_empty()) {
            return;
        }
        if !self.may_send(Then::Review) {
            return;
        }
        let m = &self.meetings[i];
        let (file, summary, notes, lines) = (m.file.clone(), m.summary.clone(), self.notes.text.clone(), m.lines.clone());
        let before = m.canonical().review;
        let llm = self.llm_for(m.mode);
        let (tx, wake) = (self.llm.0.clone(), self.wake.clone());
        self.review_before = before;
        self.reviewing = Some(file.clone());
        self.review_job = llm.job.clone();
        self.failure = None;
        self.reset_review();
        self.view = View::Review;
        std::thread::spawn(move || {
            let result = llm.review(&summary, &notes, &lines);
            let _ = tx.send(LlmMsg::Review(file, result));
            wake();
        });
    }

    /// Opens a meeting's Markdown file in the user's default editor.
    /// Writes an export for the open session and says where it went in the footer.
    fn export(&mut self, anki: bool) {
        let Some(m) = self.current() else { return };
        if anki && m.review.is_empty() {
            self.warn("No review questions to export yet. Generate the review first.");
            return;
        }
        if self.demo {
            self.warn("Demo mode: nothing is written to disk.");
            return;
        }
        let dir = &self.config.notes_dir;
        let (path, content) = if anki {
            (export::anki_path(dir, m), export::export_anki_csv(&m.review))
        } else {
            (export::markdown_path(dir, m), export::export_markdown(m))
        };
        match export::write_atomic(&path, &content) {
            Ok(()) => {
                let msg = format!("Exported to {}", tilde(&path));
                self.exported = Some((msg.clone(), export::export_dir(&self.config.notes_dir)));
                self.status = Some((msg, false));
            }
            Err(e) => self.warn(format!("Could not export: {e}")),
        }
    }

    /// "New class" on a cover: a class in this notebook, or a meeting on Meetings.
    fn new_in(&mut self, g: &store::Group) {
        match g.kind {
            store::GroupKind::Notebook => self.new_session(Mode::Class, g.title.clone()),
            store::GroupKind::Unsorted => self.new_session(Mode::Class, String::new()),
            store::GroupKind::Meetings => self.new_session(Mode::Meeting, String::new()),
        }
    }

    /// "Ask this notebook": the newest session with something to ask about, with the scope on
    /// all the classes of the subject.
    fn ask_notebook(&mut self) {
        let Some(g) = self.cover() else { return };
        let askable = |m: &Meeting| !m.summary.trim().is_empty() || !m.lines.is_empty();
        let Some(i) = store::most_recent(&self.meetings, &g.indices, g.indices.len()).into_iter().find(|&i| askable(&self.meetings[i])) else { return };
        self.select(i);
        self.view = View::Ask;
        self.ask_all = true;
    }

    /// Writes the notebook's study document and its Anki CSV, and says where in the footer.
    fn export_notebook(&mut self) {
        let Some(g) = self.cover() else { return };
        if self.demo {
            self.warn("Demo mode: nothing is written to disk.");
            return;
        }
        let order = store::chronological(&self.meetings, &g.indices);
        let sessions: Vec<&Meeting> = order.iter().map(|&i| &self.meetings[i]).collect();
        let dir = &self.config.notes_dir;
        let md = export::notebook_markdown_path(dir, &g.title);
        let mut result = export::write_atomic(&md, &export::export_notebook_markdown(&g.title, &sessions));
        let cards = sessions.iter().any(|m| !m.review.is_empty());
        if result.is_ok() && cards {
            result = export::write_atomic(&export::notebook_anki_path(dir, &g.title), &export::export_notebook_anki_csv(&sessions));
        }
        match result {
            Ok(()) => {
                let what = if cards { "Markdown and Anki CSV" } else { "Markdown (no flashcards yet)" };
                let msg = format!("Exported {} ({what}) to {}", g.title, tilde(&export::export_dir(dir)));
                self.exported = Some((msg.clone(), export::export_dir(dir)));
                self.status = Some((msg, false));
            }
            Err(e) => self.warn(format!("Could not export: {e}")),
        }
    }

    fn open_file(&mut self, file: &std::path::Path) {
        match std::process::Command::new("xdg-open").arg(file).spawn() {
            // Reap it so it doesn't linger as a zombie.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(e) => self.warn(format!("Couldn't open {}: {e}", file.display())),
        }
    }

    /// Ticks or unticks the `line`th line of a meeting's summary (a `- [ ]` task).
    fn toggle_task(&mut self, i: usize, line: usize) {
        let Some(m) = self.meetings.get_mut(i) else { return };
        if self.summarizing.as_deref() == Some(m.file.as_path()) {
            return; // the text on screen is the new draft, not this summary
        }
        let mut lines: Vec<String> = m.summary.lines().map(str::to_string).collect();
        if let Some(l) = lines.get_mut(line) {
            *l = if l.contains("- [ ]") { l.replacen("- [ ]", "- [x]", 1) } else { l.replacen("- [x]", "- [ ]", 1).replacen("- [X]", "- [ ]", 1) };
        }
        m.summary = lines.join("\n");
        self.save(i);
    }

    /// Spanish ↔ English; the speech model follows the language (a custom model path stays).
    fn cycle_language(&mut self) {
        if !matches!(self.rec, Rec::Idle) || self.download.as_ref().is_some_and(|d| d.what == Fetch::Speech) {
            return;
        }
        let at = models::LANGUAGES.iter().position(|(c, _)| *c == self.config.language);
        let code = models::LANGUAGES[at.map_or(0, |i| (i + 1) % models::LANGUAGES.len())].0;
        self.config.language = code.to_string();
        let custom = models::for_path(&self.config.speech_model).is_none() && self.config.speech_model.exists();
        if !custom {
            self.config.speech_model = models::for_language(code).path();
        }
        crate::session::prewarm(&self.config.speech_model);
        if self.save_config() {
            let a = self.speech_artifact();
            self.status = Some((format!("{} · {}: {}", language_label(code), a.name, a.note), false));
        }
    }

    /// Where the text goes with the settings as they are.
    fn destination(&self) -> Destination {
        if self.llm_runs_elsewhere {
            Destination::of_cloud(self.config.summaries, &self.config, true)
        } else {
            Destination::of(self.config.summaries, &self.config)
        }
    }

    fn accepted(&self) -> bool {
        self.destination().accepted(&self.config.accepted_destinations)
    }

    /// Takes in what the person took out of `accepted_destinations` by hand with the app open.
    fn drop_revoked(&mut self) {
        if !self.demo && self.config_problem.is_none() {
            self.config.drop_revoked();
        }
    }

    /// Whether the text can be sent now. If it goes somewhere the person hasn't accepted, asks,
    /// and a yes goes on with `then`. `Llm` checks it again before it sends anything.
    fn may_send(&mut self, then: Then) -> bool {
        self.drop_revoked();
        let accepted = self.accepted();
        if !accepted {
            self.question = Some(self.question_for(self.config.summaries, self.destination(), then));
        } else if self.config.summaries == Summaries::Local {
            // Ollama may have started or changed since it was last asked. If `Llm` finds out that
            // the model runs elsewhere, the next try has to ask.
            self.refresh_llm();
        }
        accepted
    }

    fn question_for(&self, provider: Summaries, to: Destination, then: Then) -> Question {
        let summary = self.current().map(|m| m.summary.clone()).unwrap_or_default();
        Question { provider, to, then, summary }
    }

    /// Whether a yes to `q` writes the open session's summary, and so whether its button says it.
    /// Not next to one being written, nor over one that changed while the question was open.
    fn will_write(&self, q: &Question) -> bool {
        let asked = match q.then {
            Then::Summarize => self.summarizing.is_none(),
            Then::WriteWaiting => self.can_write_waiting(),
            Then::Switch | Then::Ask | Then::Review => false,
        };
        // Trimmed: taking the file in drops the blank lines around it.
        asked && self.current().is_some_and(|m| m.summary.trim() == q.summary.trim())
    }

    /// Whether the Summary view shows the question, because the summary waits for its answer.
    fn asks_in_summary(&self) -> bool {
        let waits = self.selected.is_some_and(|i| self.waiting.contains(&self.meetings[i].file));
        self.view == View::Summary && waits && !self.accepted() && !self.summaries_need_setup()
    }

    /// Whether a yes to another service can write the open session's waiting summary now, also
    /// when the service it waited for is no longer there. Not over a summary there is, next to one
    /// being written, or from half of a recording.
    fn can_write_waiting(&self) -> bool {
        let waits = |m: &Meeting| self.waiting.contains(&m.file) && m.summary.trim().is_empty() && self.rec_file() != Some(m.file.as_path());
        self.summarizing.is_none() && !self.accepted() && self.current().is_some_and(waits)
    }

    /// A row of the menu. Nothing changes until its destination is accepted.
    fn pick_summaries(&mut self, provider: Summaries) {
        self.menu = None;
        self.drop_revoked();
        let to = Destination::of_cloud(provider, &self.config, provider == Summaries::Local && self.llm_runs_elsewhere);
        if !to.accepted(&self.config.accepted_destinations) {
            let then = if self.can_write_waiting() { Then::WriteWaiting } else { Then::Switch };
            self.question = Some(self.question_for(provider, to, then));
        } else if provider != self.config.summaries {
            self.use_summaries(provider);
        }
    }

    fn use_summaries(&mut self, provider: Summaries) {
        self.config.summaries = provider;
        if self.save_config() {
            self.status = Some((format!("{}. {}", summaries_label(self), sending(self)), false));
        }
        if provider == Summaries::Local {
            self.check_llm();
        }
    }

    /// "Allow", or anything else, which leaves all as it was.
    fn answer_question(&mut self, yes: bool) {
        let Some(q) = self.question.take().filter(|_| yes) else { return };
        // Checked again: a summary may have come from the file while the question was open. The
        // file is read first, because the autosave only reads it after a change in the window.
        if let (Then::Summarize | Then::WriteWaiting, Some(i)) = (q.then, self.selected) {
            self.save(i);
        }
        let writes = self.will_write(&q);
        q.to.accept(&mut self.config.accepted_destinations);
        if q.provider == self.config.summaries {
            self.save_config();
        } else {
            self.use_summaries(q.provider);
        }
        match q.then {
            Then::Summarize | Then::WriteWaiting if writes => self.summarize(),
            Then::Summarize | Then::WriteWaiting | Then::Switch => {}
            Then::Ask => self.ask(),
            Then::Review => self.generate_review(),
        }
    }

    /// Returns whether the change was saved, or the reason it wasn't is on screen.
    fn save_config(&mut self) -> bool {
        if self.demo || self.config_problem.is_some() {
            return true; // the notice in the sidebar says that nothing is being saved
        }
        match self.config.save() {
            Ok(()) => true,
            Err(e) => {
                self.warn(format!("Settings not saved. {e}"));
                false
            }
        }
    }

    /// "Start over": the settings in use replace the file that can't be read, kept in a copy.
    fn replace_config(&mut self) {
        if self.demo {
            return;
        }
        match self.config.start_over() {
            Ok(copy) => {
                self.config_problem = None;
                if let Some(copy) = copy {
                    self.warn(damaged_copy(&copy));
                }
            }
            Err(e) => self.warn(format!("Settings not saved. {e}")),
        }
    }

    /// Takes what the background threads sent. Returns whether anything changed.
    fn drain(&mut self) -> bool {
        let mut changed = false;
        while let Ok((seq, hits)) = self.found.1.try_recv() {
            if seq == self.search_seq.load(Ordering::Relaxed) {
                changed = true;
                self.show_results(hits);
            }
        }
        while let Ok(event) = self.events.1.try_recv() {
            changed = true;
            let offset = match &self.rec {
                Rec::Live { offset_ms, .. } | Rec::Finishing { offset_ms, .. } => *offset_ms,
                Rec::Idle => 0,
            };
            let target = self.rec_file().and_then(|f| self.index_of(f));
            match event {
                Event::Ready => {
                    self.model_ready = true;
                    let waiting = self.closing.as_mut().map(|c| {
                        c.heard = None; // the wait for a phrase starts now
                        c.waiting
                    });
                    if waiting == Some(true) {
                        self.warn(CLOSE_FINISHING);
                    } else if waiting.is_none() && matches!(self.rec, Rec::Finishing { .. }) {
                        self.inform("Finishing the transcript…");
                    }
                }
                Event::Line(mut line) => {
                    line.t_ms += offset;
                    self.model_ready = true;
                    if let Some(c) = &mut self.closing {
                        c.heard = None;
                    }
                    if let Some(i) = target {
                        self.meetings[i].lines.push(line);
                        if self.meetings[i].source.is_empty() {
                            self.dirty = Some(f64::NEG_INFINITY); // no file yet: write it now
                        } else {
                            self.dirty.get_or_insert(self.now);
                        }
                    }
                }
                Event::Status(s) => self.inform(s),
                Event::Capture { speaker, signal } => {
                    self.lost.retain(|s| *s != speaker);
                    if signal == Signal::Lost {
                        self.lost.push(speaker);
                    }
                    if speaker == Speaker::Me {
                        self.muted = signal == Signal::Muted;
                    }
                    if signal != Signal::Live {
                        // An older warning has been read by now. Not being able to save has not passed,
                        // and once stopped the warning says why. A mute may be on purpose: it takes
                        // nothing off.
                        if signal == Signal::Lost && matches!(self.rec, Rec::Live { .. }) && self.unsaved.is_empty() && self.status.as_ref().is_some_and(|s| s.1) {
                            self.clear_status();
                        }
                        set_meter(if speaker == Speaker::Them { &self.meters.them } else { &self.meters.me }, 0.0);
                    }
                }
                Event::Failed(e) => {
                    self.model_ready = true; // it will not load: don't keep waiting as if it were
                    if let Some(f) = self.rec_file().map(Path::to_path_buf) {
                        self.warned.insert(f);
                    }
                    // Don't let the user talk to a recording that keeps nothing.
                    self.stop_recording();
                    if self.closing.is_some() {
                        self.mark_untranscribed(); // the app may end before anyone reads why
                    }
                    self.warn(e);
                }
                Event::Error(e) => {
                    if let Some(f) = self.rec_file().map(Path::to_path_buf) {
                        self.warned.insert(f);
                    }
                    self.warn(e);
                }
                Event::Finished => {
                    self.rec = Rec::Idle;
                    self.model_ready = true;
                    self.awake.set(false);
                    if !self.status.as_ref().is_some_and(|s| s.1) {
                        self.status = None;
                    }
                    if let Some(i) = target {
                        self.save(i);
                        self.drop_revoked();
                        let m = &self.meetings[i];
                        if self.closing.is_none() && self.selected == Some(i) && !m.lines.is_empty() && m.summary.is_empty() {
                            if self.accepted() {
                                self.summarize();
                            } else {
                                // The question waits on the Summary view, without interrupting.
                                self.waiting.insert(m.file.clone());
                                self.view = View::Summary;
                            }
                        }
                    }
                    // Moves postponed while recording can happen now (not if the summary just started).
                    self.retry_relocations();
                }
            }
        }
        while let Ok(msg) = self.up.1.try_recv() {
            changed = true;
            match msg {
                UpMsg::Checked { explicit, result } => {
                    self.updates.checking = false;
                    match result {
                        Ok(latest) => {
                            let current = Version::current();
                            self.updates.state.record(latest, current, update::now());
                            if explicit {
                                self.updates.state.dismissed = None;
                                self.updates.note = Some(if latest > current {
                                    (format!("Hushnote {latest} is available."), false)
                                } else {
                                    ("You're up to date.".to_string(), false)
                                });
                            }
                            self.save_update_state();
                        }
                        Err(e) if explicit => self.updates.note = Some((e, true)),
                        Err(_) => {}
                    }
                }
                UpMsg::Progress(h, t) => {
                    if let Upgrade::Downloading { have, total, .. } = &mut self.updates.phase {
                        (*have, *total) = (h, t);
                    }
                }
                UpMsg::Done(version, result) => match result {
                    Ok(()) => {
                        self.updates.phase = Upgrade::Ready(version);
                        self.updates.state.available = None;
                        self.save_update_state();
                    }
                    Err(e) => self.updates.phase = Upgrade::Failed(version, e),
                },
            }
        }
        while let Ok(msg) = self.dl.1.try_recv() {
            changed = true;
            match msg {
                DlMsg::Progress(have, total) => {
                    if let Some(d) = &mut self.download {
                        (d.have, d.total) = (have, total);
                    }
                }
                DlMsg::Done(what, result) => {
                    self.download = None;
                    match result {
                        Ok(msg) => {
                            self.status = Some((msg, false));
                            if what == Fetch::Llm {
                                self.check_llm();
                            }
                        }
                        Err(e) => self.warn(e),
                    }
                }
            }
        }
        while let Ok(msg) = self.llm.1.try_recv() {
            changed = true;
            match msg {
                LlmMsg::Delta(file, delta) => {
                    if self.summarizing.as_ref() == Some(&file) {
                        self.summary_draft.push_str(&delta);
                    }
                }
                LlmMsg::Done(file, result, by) => {
                    self.summarizing = None;
                    self.summary_draft.clear();
                    let i = self.index_of(&file);
                    match result {
                        // Even if it was done by then: they asked for it not to be written.
                        _ if self.summary_job.canceled() => self.status = Some(("Summary canceled.".into(), false)),
                        Ok(summary) => {
                            if let Some(prev) = self.title_job.insert(file.clone(), self.summary_job.clone()) {
                                prev.cancel();
                            }
                            self.titling.push((file.clone(), self.summary_job.clone()));
                            self.warned.remove(&file);
                            if let Some(i) = i {
                                self.meetings[i].put_summary(&self.summary_before, summary, by);
                                self.save(i);
                                if self.selected != Some(i) {
                                    self.unseen.insert(file);
                                }
                            }
                        }
                        Err(e) => {
                            self.failure = Some((file.clone(), View::Summary, e.clone()));
                            self.warned.insert(file);
                            self.warn(e);
                        }
                    }
                }
                LlmMsg::Review(file, result) => {
                    self.reviewing = None;
                    let i = self.index_of(&file);
                    let canceled = self.review_job.canceled();
                    match result {
                        _ if canceled => self.status = Some(("Review canceled.".into(), false)),
                        Ok(cards) => {
                            self.warned.remove(&file);
                            if let Some(i) = i {
                                self.meetings[i].put_review(&self.review_before, cards);
                                self.save(i);
                                if self.selected == Some(i) {
                                    self.reset_review();
                                } else {
                                    self.unseen.insert(file);
                                }
                            }
                        }
                        Err(e) => {
                            let empty = i.is_some_and(|i| self.meetings[i].review.is_empty());
                            self.failure = Some((file.clone(), if empty { View::Summary } else { View::Review }, e.clone()));
                            self.warned.insert(file);
                            self.warn(e);
                        }
                    }
                    // Nothing to show on the review screen: go back to the summary.
                    if self.view == View::Review && self.current().is_some_and(|m| m.review.is_empty()) {
                        self.view = View::Summary;
                    }
                }
                LlmMsg::AskDelta(file, delta) => {
                    if let Some(a) = self.asking.as_mut().filter(|a| a.file == file) {
                        a.partial.push_str(&delta);
                    }
                }
                LlmMsg::Asked(file, result) => {
                    let Some(a) = self.asking.take().filter(|a| a.file == file) else { continue };
                    let canceled = self.ask_job.canceled();
                    match result {
                        Ok(answer) if !canceled => {
                            if let Some(i) = self.index_of(&file) {
                                self.meetings[i].questions.push(Turn { question: a.question, answer, scope: a.scope });
                                self.save(i);
                                if self.selected != Some(i) {
                                    self.unseen.insert(file);
                                }
                            }
                        }
                        result => {
                            // Nothing is lost: the question goes back in the box to try again.
                            if self.selected == self.index_of(&file) && self.ask_input.text.trim().is_empty() {
                                self.ask_input = TextEdit::new(a.question);
                            }
                            match result {
                                Err(e) if !canceled => {
                                    self.failure = Some((file, View::Ask, e.clone()));
                                    self.warn(e);
                                }
                                _ => self.status = Some(("Answer canceled.".into(), false)),
                            }
                        }
                    }
                }
                LlmMsg::State(ollama::Look::TimedOut) => {
                    // A busy server can miss the short refresh timeout; keep Ready, don't flash "Needs Ollama".
                    if self.llm_state != Some(ollama::State::Ready) {
                        self.llm_state = Some(ollama::State::NotRunning);
                    }
                }
                LlmMsg::State(ollama::Look::Known(state, elsewhere)) => {
                    if state != ollama::State::NotRunning {
                        self.llm_runs_elsewhere = elsewhere; // without an answer, what was known stays
                    }
                    self.llm_state = Some(state);
                }
                LlmMsg::Title(file, job, title) => {
                    let Some(at) = self.titling.iter().position(|(_, live)| live.same(&job)) else { continue };
                    self.titling.remove(at);
                    // Only the title of the latest accepted summary, and only if that job is still wanted.
                    let latest = self.title_job.get(&file).is_some_and(|live| live.same(&job));
                    if !latest || job.canceled() || self.summarizing.as_ref() == Some(&file) {
                        continue;
                    }
                    self.title_job.remove(&file);
                    if let (Some(i), Some(title)) = (self.index_of(&file), title) {
                        if self.meetings[i].title.starts_with("Meeting on") || self.meetings[i].title.starts_with("Class on") {
                            self.meetings[i].title = title;
                            self.save(i);
                            self.try_relocate(&file);
                        }
                    }
                }
            }
        }
        changed
    }

    /// What to say while a track of the live recording delivers no audio, or the microphone only
    /// silence.
    fn lost_message(&self) -> Option<&'static str> {
        if !matches!(self.rec, Rec::Live { .. }) {
            return None;
        }
        match (self.lost.contains(&Speaker::Me), self.lost.contains(&Speaker::Them)) {
            (true, true) => Some("Nothing is being recorded: no microphone or system audio."),
            (true, false) => Some("No microphone: your voice isn't being recorded."),
            (false, true) if self.muted => Some("Nothing is being recorded: your microphone seems muted and there is no system audio."),
            (false, true) => Some("No system audio: the other side isn't being recorded."),
            (false, false) if self.muted => Some("Your microphone seems muted: only silence comes in."),
            (false, false) => None,
        }
    }

    /// What the footer says, and whether it is a warning. A track with no audio matters more than
    /// the rest for as long as it lasts, unless the session can't be saved either. A meeting in
    /// person may have no system audio all along, and people mute themselves on purpose: one of those
    /// alone doesn't cover up another warning, except the one about a conflict copy, which is still
    /// there after stopping.
    fn footer_message(&self) -> Option<(String, bool)> {
        let warning = self.status.as_ref().is_some_and(|s| s.1);
        let conflict = self.status.as_ref().is_some_and(|s| s.0.contains(BOTH_KEPT));
        let unsaved = self.rec_file().is_some_and(|f| self.unsaved.contains(f));
        let no_voice = self.lost.contains(&Speaker::Me) || (self.muted && self.lost.contains(&Speaker::Them));
        match self.lost_message() {
            Some(m) if !(warning && (unsaved || !(conflict || no_voice))) => Some((m.to_string(), true)),
            _ => self.status.clone(),
        }
    }

    /// Whether the capsule says the microphone seems muted next to the last phrase, and the phrase or
    /// what goes in its place. The others can still be heard with the microphone muted.
    fn capsule_text(&self) -> (bool, String) {
        let last = self.rec_file().and_then(|f| self.index_of(f)).and_then(|i| self.meetings[i].lines.last());
        match (self.lost_message(), last) {
            (Some(_), Some(l)) if self.muted && self.lost.is_empty() => (true, l.text.clone()),
            (Some(m), _) => (false, m.into()),
            (None, Some(l)) => (false, l.text.clone()),
            (None, None) => (false, "Listening…".into()),
        }
    }

    fn update_capsule(&mut self) {
        let Some(c) = &self.capsule else { return };
        if !matches!(self.rec, Rec::Live { .. }) {
            return;
        }
        let time = clock(self.elapsed_ms());
        let (muted, last) = self.capsule_text();
        let now = Capsule { time, muted, last };
        if self.capsule_shown != now {
            self.capsule_shown = now.clone();
            c.update(move |cap, _| *cap = now);
        }
    }

    /// The capsule is for when the person is looking at something else: over the focused window it
    /// would only cover the title.
    fn wants_capsule(&self, focused: bool) -> bool {
        !focused && matches!(self.rec, Rec::Live { .. })
    }

    fn place_capsule(&mut self, focused: bool) {
        self.update_capsule(); // what it said when it was last seen is old
        let Some(c) = &self.capsule else { return };
        if self.wants_capsule(focused) {
            c.show();
        } else {
            c.hide();
        }
    }

    /// Opens the search box, or goes back to it.
    fn open_search(&mut self) {
        match &mut self.search {
            Some(search) => search.edit.focused = true,
            None => self.search = Some(Search::new("")),
        }
    }

    fn close_search(&mut self) {
        self.search = None;
        self.search_seq.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether the sidebar shows results instead of the notebooks.
    fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|s| !s.needle.is_empty())
    }

    /// The box changed: search for what it says now.
    fn query_changed(&mut self) {
        let Some(search) = &mut self.search else { return };
        let needle = search::needle(&search.edit.text);
        if needle == search.needle {
            return;
        }
        search.needle = needle;
        search.at = 0;
        search.pending = !search.needle.is_empty();
        if search.needle.is_empty() {
            search.hits.clear();
            self.search_seq.fetch_add(1, Ordering::Relaxed);
        } else {
            self.run_search();
        }
    }

    /// Searches a copy of every session on another thread, newest first; the results arrive in
    /// [`Ui::drain`]. A later search cancels this one.
    fn run_search(&mut self) {
        let Some(needle) = self.search.as_ref().map(|s| s.needle.clone()).filter(|n| !n.is_empty()) else { return };
        let mut order: Vec<&Meeting> = self.meetings.iter().collect();
        order.sort_by(|a, b| b.date.cmp(&a.date));
        let docs: Vec<search::Doc> = order.into_iter().map(search::Doc::from).collect();
        let seq = self.search_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (latest, tx, wake) = (self.search_seq.clone(), self.found.0.clone(), self.wake.clone());
        std::thread::spawn(move || {
            if let Some(hits) = search::search(&docs, &needle, || latest.load(Ordering::Relaxed) != seq) {
                let _ = tx.send((seq, hits));
                wake();
            }
        });
    }

    /// A new query starts at its first result; a refresh keeps the highlighted session.
    fn show_results(&mut self, hits: Vec<search::Hit>) {
        let Some(search) = &mut self.search else { return };
        let kept = (!search.pending).then(|| search.hits.get(search.at)).flatten();
        search.at = kept.and_then(|k| hits.iter().position(|h| h.file == k.file)).filter(|&i| i < SEARCH_SHOWN).unwrap_or(0);
        search.hits = hits;
        search.pending = false;
    }

    /// Moves the highlight; returns the result it is on.
    fn step_result(&mut self, delta: isize) -> Option<usize> {
        let search = self.search.as_mut().filter(|s| !s.hits.is_empty())?;
        search.at = step(search.at, search.hits.len().min(SEARCH_SHOWN), delta);
        Some(search.at)
    }

    /// Opens the session of result `n`, on the view that has the match. The search stays.
    fn open_result(&mut self, n: usize) {
        let Some(search) = self.search.as_mut().filter(|s| !s.pending) else { return };
        let Some((file, field)) = search.hits.get(n).map(|h| (h.file.clone(), h.field)) else { return };
        search.at = n;
        let Some(i) = self.index_of(&file) else { return };
        self.select(i);
        self.view = match field {
            search::Field::Summary => View::Summary,
            search::Field::Notes | search::Field::Transcript => View::Transcript,
            search::Field::Title | search::Field::Subject => default_view(&self.meetings[i]),
        };
    }
}

/// The card after moving `delta` from `at` in a deck of `len`, stopping at the first and last.
fn step(at: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    at.saturating_add_signed(delta).min(len - 1)
}

impl Ui {
    /// The window's close. Stops recording and saves; returns whether the app can end now.
    /// With a transcript still being written (or a save failing) it stays and brings the window
    /// back to say so; closing again ends at once.
    fn close_requested(&mut self) -> bool {
        let again = self.closing.is_some();
        if let Some(i) = self.selected {
            self.meetings[i].notes = self.notes.text.clone();
        }
        self.stop_recording();
        self.save_current();
        self.retry_unsaved();
        let pending = !matches!(self.rec, Rec::Idle);
        if let Some(c) = &mut self.closing {
            c.skip_wait = true;
        }
        if again || (!pending && self.unsaved.is_empty()) {
            return true;
        }
        self.closing = Some(Closing { waiting: pending, ..Default::default() });
        if !self.unsaved.is_empty() {
            self.dirty.get_or_insert(self.now); // the autosave keeps trying
        }
        self.warn(if pending {
            if self.model_ready { CLOSE_FINISHING.into() } else { CLOSE_LOADING.into() }
        } else {
            self.close_message()
        });
        if let Some(app) = &self.app {
            app.open();
        }
        false
    }

    /// Hushnote was opened again. A close still waiting for the transcript is called off; returns
    /// whether there was one.
    fn reopened(&mut self) -> bool {
        let called_off = self.closing.take_if(|c| c.waiting).is_some();
        if called_off {
            self.status = None;
        }
        called_off
    }

    /// Whether a waiting close can end now: the work finished, or it took too long. A failed
    /// save keeps the app open until it is closed again.
    fn close_due(&mut self, t: f64) -> bool {
        let idle = matches!(self.rec, Rec::Idle);
        let model_ready = self.model_ready;
        let Some(c) = &mut self.closing else { return false };
        if !c.waiting {
            if self.unsaved.is_empty() {
                self.closing = None; // saved since: the app goes on as if never closed
            }
            return false;
        }
        let since = *c.since.get_or_insert(t);
        if !idle && t - since < CLOSE_MAX_S {
            if !model_ready {
                return false; // still loading: the phrase wait has not started
            }
            let heard = *c.heard.get_or_insert(t);
            if t - heard < CLOSE_STALL_S {
                return false;
            }
        }
        c.waiting = false;
        c.skip_wait = true;
        self.save_current();
        self.retry_unsaved();
        if !self.unsaved.is_empty() {
            self.dirty.get_or_insert(self.now);
            self.warn(self.close_message());
            return false;
        }
        true
    }

    /// The app is ending, whoever asked: a signal, the desktop going away, or a close that
    /// already saved. Saves what is there first, then waits up to `limit` for the last phrases,
    /// saving each one, because the system may not wait that long.
    fn finish(&mut self, limit: Duration) {
        if self.demo {
            return;
        }
        // Set, no summary starts on the way out.
        let skip_wait = self.closing.get_or_insert_default().skip_wait;
        self.drain();
        for job in [&self.summary_job, &self.review_job, &self.ask_job].into_iter().chain(self.titling.iter().map(|(_, job)| job)) {
            job.cancel();
        }
        self.save_current();
        self.retry_unsaved();
        self.stop_recording();
        let (deadline, stopped) = (Instant::now() + limit, Instant::now() + CANCEL_WAIT.min(limit));
        while (!skip_wait || crate::shutdown::requested()) && !matches!(self.rec, Rec::Idle) && Instant::now() < deadline
            || self.writing() && Instant::now() < stopped
        {
            if self.drain() {
                self.save_current();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.drain() {
            self.save_current(); // what arrived during the last sleep
        }
        self.retry_unsaved();
        // Only here: until now the app could still stay open and get the rest.
        if !matches!(self.rec, Rec::Idle) {
            self.mark_untranscribed();
        }
        for file in &self.unsaved {
            eprintln!("hushnote: {SAVE_FAILED}: {}", file.display());
        }
    }

    /// The recording ended with phrases still in the queue: say so in the session.
    fn mark_untranscribed(&mut self) {
        let Some(file) = self.rec_file().map(Path::to_path_buf) else { return };
        let Some(i) = self.index_of(&file) else { return };
        if self.meetings[i].incomplete {
            return;
        }
        self.meetings[i].incomplete = true;
        self.warned.insert(file);
        self.save(i);
    }
}

fn says_close(status: &str) -> bool {
    status == CLOSE_UNSAVED || status.starts_with(CLOSE_KEPT) || status.starts_with(CLOSE_KEPT_PART)
}

fn default_view(m: &Meeting) -> View {
    if m.summary.trim().is_empty() { View::Transcript } else { View::Summary }
}

fn setup(s: &mut Ui, waker: Waker) {
    s.wake = waker;
    s.check_llm();
    s.check_for_updates(false);
}

fn poll(s: &mut Ui, t: f64, tx: &mut Tx) -> bool {
    s.now = t;
    let mut changed = s.drain();
    if std::mem::take(&mut s.search_stale) {
        s.run_search();
    }
    s.updates.blocked.store(s.update_blocker().is_some(), Ordering::Relaxed);
    if std::mem::take(&mut s.updates.restart) {
        s.relaunch();
        changed = true;
    }
    let (status, unsaved) = (s.status.clone(), s.unsaved.len());
    s.retry_relocations();
    if let Some(wait) = s.autosave(t) {
        tx.wake_after(Duration::from_secs_f64(wait));
    }
    if s.closing.is_some() {
        if s.close_due(t) {
            tx.quit();
        } else if s.closing.is_some() {
            tx.wake_after(Duration::from_secs(1));
        }
    }
    // The warning may be gone by the time a session that failed gets saved.
    changed |= s.status != status || s.unsaved.len() != unsaved;
    if matches!(s.rec, Rec::Live { .. }) {
        // The clock ticks once a second; the meters move on their own through `Live`.
        tx.wake_after(Duration::from_millis(250));
        s.update_capsule();
        changed = true;
    } else if !matches!(s.rec, Rec::Idle) {
        // A hidden window doesn't draw, and only a timer gets the last phrases to disk.
        tx.wake_after(Duration::from_secs(1));
    }
    changed
}

/// Keys no control took: Ctrl+F searches, Ctrl+R records and stops, Escape closes the search.
fn on_key(s: &mut Ui, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    // Not behind a question or a menu, which would lose the keys to it.
    if ev.is_command('f') && !s.is_asking() {
        s.open_search();
        tx.focus("search-input", false);
        return true;
    }
    if ev.is_command('r') && !ev.mods.shift && !ev.mods.alt {
        // Held down it counts once: a recording must not start and stop by itself.
        if !tx.key_repeat() && !s.is_asking() {
            s.record_key();
        }
        return true;
    }
    if matches!(ev.key, rune::Key::Escape) && s.search.is_some() {
        s.close_search();
        tx.focus("nav-search", true);
        return true;
    }
    false
}

/// The app keeps running when its window closes (`keep_running`), so that this decides when
/// it ends.
fn on_close(s: &mut Ui, tx: &mut Tx) {
    if s.close_requested() {
        tx.quit();
    }
}

/// Every way of ending goes through here, also losing the connection to the desktop.
fn on_quit(s: &mut Ui, _: &mut Tx) {
    s.finish(QUIT_WAIT);
}

// ---- View: frame and sidebar ----------------------------------------------------------------

/// What every control of the window uses instead of `on_press`, but for menus and questions: those
/// give the focus back to what opened them.
trait Pressable {
    /// `on` runs when it is pressed. If the control goes away with the focus, by itself or because
    /// it was pressed, the page takes the focus. Rune would hand it to the next control, and a
    /// second Enter would press what nobody chose.
    fn pressable(self, on: impl Fn(&mut Ui) + 'static) -> El;
}

impl Pressable for El {
    fn pressable(self, on: impl Fn(&mut Ui) + 'static) -> El {
        self.on_press(on).focus_return("body")
    }
}

fn view(s: &Ui, cx: &mut Cx<Ui>) -> El {
    let narrow = cx.layout_with("panel", |r| r[2] < DATE_MIN_PANEL).unwrap_or(false);
    // Tab reaches everything with a role and an `on_press`; Enter and Space press it. A control
    // that does nothing now says `disabled`, and Tab skips it.
    cx.web_focus();
    cx.focus_ring(2.0, -2.0, P::accent()); // inside its edge, so that no scroll area cuts it
    row()
        .w_full()
        .h_full()
        .fill(P::window())
        .child(sidebar(s))
        .child(main_panel(s, narrow))
        .children(s.menu.map(|at| summaries_menu(s, at)))
        .children(s.question.as_ref().map(|q| send_question(s, q)))
        .children(s.asks_to_clear().then(clear_question))
}

/// On the buttons that Ctrl+R presses when nothing is being recorded.
const NEW_HELP: &str = "Start recording a new one (Ctrl+R)";

fn nav_item(key: &str, glyph: &'static Icon, label: &str, active: bool, on: impl Fn(&mut Ui) + 'static) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .h(36.0)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .radius(9.0)
        .fill(if active { P::raised() } else { P::clear() })
        .hover(P::raised())
        .role("button")
        .label(label.to_string())
        .pressable(on)
        .child(icon(glyph, 17.0).color(P::secondary()))
        .child(text(label.to_string()).font(sans(14.5, 400.0)).color(P::text()))
}

fn dot(color: Color) -> El {
    el().size(7.0, 7.0).radius(3.5).fill(color)
}

fn sidebar(s: &Ui) -> El {
    let mut nav = col().w_full().gap(2.0);
    nav = nav.child(nav_item("nav-home", &HOME, "Home", s.selected.is_none() && s.notebook.is_none(), |s: &mut Ui| s.go_home()));
    nav = match &s.search {
        Some(search) => nav.child(
            row()
                .key("nav-search")
                .w_full()
                .h(36.0)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(9.0)
                .fill(P::raised())
                .border(1.0, P::line())
                .child(icon(&SEARCH, 17.0).color(P::secondary()))
                .child(
                    text_input(&search.edit, sans(14.5, 400.0))
                        .key("search-input")
                        .label("Search all sessions")
                        // Else closing hands the focus, and the typing, to the subject box.
                        .focus_return("nav-search")
                        .grow(1.0)
                        .min_w(0.0)
                        .color(P::text())
                        .placeholder("Search all sessions", P::dim())
                        .caret(P::accent(), Color { a: 0.35, ..P::accent() })
                        .on_edit(|s: &mut Ui| &mut s.search.as_mut().expect("search open").edit)
                        .on_input_change(|s: &mut Ui, _: &mut Tx| s.query_changed())
                        .on_input_key(|s: &mut Ui, ev: &rune::KeyEvent, tx: &mut Tx| {
                            match ev.key {
                                rune::Key::Escape => s.close_search(),
                                rune::Key::Enter => {
                                    if let Some(at) = s.search.as_ref().map(|s| s.at) {
                                        s.open_result(at);
                                    }
                                }
                                rune::Key::Up | rune::Key::Down => {
                                    if let Some(at) = s.step_result(if matches!(ev.key, rune::Key::Up) { -1 } else { 1 }) {
                                        tx.scroll_into_view(format!("hit-{at}"));
                                    }
                                }
                                _ => return false,
                            }
                            true
                        }),
                ),
        ),
        None => nav.child(nav_item("nav-search", &SEARCH, "Search", false, |s: &mut Ui| s.open_search()).help("Search all sessions (Ctrl+F)")),
    };
    let recording = !matches!(s.rec, Rec::Idle);
    let mut new = nav_item("nav-new", &NEW, "New session", false, |s: &mut Ui| s.new_meeting());
    if recording {
        new = new.disabled(true).opacity(0.45);
    } else if s.cover().is_none() && (s.selected.is_none() || s.view != View::Transcript) {
        new = new.help(NEW_HELP); // elsewhere Ctrl+R presses the button of the view
    }
    nav = nav.child(new);
    nav = nav.child(
        row().w_full().pl(34.0).child(
            chip_button("new-mode", format!("Mode · {}", s.new_mode.label()), true, |s: &mut Ui| s.new_mode = s.new_mode.next())
                .help("What the next session is. Classes get notes with topics, concepts, formulas and tasks."),
        ),
    );
    nav = match &s.notebook_input {
        Some(edit) => nav.child(
            row()
                .key("nav-notebook")
                .w_full()
                .h(36.0)
                .px(10.0)
                .gap(12.0)
                .center_y()
                .radius(9.0)
                .fill(P::raised())
                .border(1.0, P::line())
                .child(icon(&BOOK, 17.0).color(P::secondary()))
                .child(
                    text_input(edit, sans(14.5, 400.0))
                        .focus_return("body")
                        .key("notebook-input")
                        .grow(1.0)
                        .min_w(0.0)
                        .color(P::text())
                        .placeholder("Notebook name", P::dim())
                        .caret(P::accent(), Color { a: 0.35, ..P::accent() })
                        .on_edit(|s: &mut Ui| s.notebook_input.as_mut().expect("notebook box open"))
                        .on_input_key(|s: &mut Ui, ev: &rune::KeyEvent, _: &mut Tx| match ev.key {
                            rune::Key::Escape => {
                                s.notebook_input = None;
                                true
                            }
                            rune::Key::Enter => {
                                s.confirm_notebook();
                                true
                            }
                            _ => false,
                        }),
                ),
        ),
        None => {
            let mut item = nav_item("nav-notebook", &BOOK, "New notebook", false, |s: &mut Ui| {
                if matches!(s.rec, Rec::Idle) {
                    let mut edit = TextEdit::new("");
                    edit.focused = true;
                    s.notebook_input = Some(edit);
                }
            });
            if recording {
                item = item.disabled(true).opacity(0.45);
            }
            nav.child(item)
        }
    };

    let list = match &s.search {
        Some(search) if s.searching() => result_list(s, search),
        _ => notebook_list(s),
    };

    col()
        .key("sidebar")
        .role("navigation")
        .w(272.0)
        .h_full()
        .min_h(0.0)
        .pt(18.0)
        .pb(12.0)
        .pl(16.0)
        .pr(10.0)
        .gap(22.0)
        .child(nav)
        .child(list.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).min_h(0.0))
        .children(config_notice(s))
        .children(kept_notice(s))
        .children(update_notice(s))
}

/// The sidebar's sessions, grouped into notebooks.
fn notebook_list(s: &Ui) -> El {
    // One Tab stop: the arrows move inside.
    let mut list = col().key("meetings").w_full().gap(2.0).focus_group();
    for g in &store::notebooks(&s.meetings) {
        let holds_selected = s.selected.is_some_and(|i| g.indices.contains(&i));
        let open = holds_selected || !s.closed.contains(&g.key);
        list = list.child(group_header(s, g, g.indices.len(), open));
        if open {
            for &i in &g.indices {
                list = list.child(session_row(s, i));
            }
        }
    }
    if s.meetings.is_empty() {
        list = list.child(text("No sessions yet").font(sans(13.0, 400.0)).color(P::dim()).px(10.0).py(8.0));
    }
    list
}

/// What the search found, in place of the notebooks.
fn result_list(s: &Ui, search: &Search) -> El {
    let note = |t: String| text(t).font(sans(13.0, 400.0)).color(P::dim()).wrap().px(10.0).py(8.0);
    let mut list = col().key("results").w_full().gap(2.0).focus_group();
    let n = search.hits.len();
    list = list.child(note(match n {
        0 if search.pending => "Searching…".to_string(),
        0 => "Nothing matches".to_string(),
        1 => "1 result".to_string(),
        _ => format!("{n} results"),
    }));
    let places: HashMap<&Path, usize> = s.meetings.iter().enumerate().map(|(i, m)| (m.file.as_path(), i)).collect();
    for (k, hit) in search.hits.iter().take(SEARCH_SHOWN).enumerate() {
        if let Some(&i) = places.get(hit.file.as_path()) {
            list = list.child(result_row(&s.meetings[i], hit, k, k == search.at));
        }
    }
    if n > SEARCH_SHOWN {
        list = list.child(note(format!("Showing the {SEARCH_SHOWN} newest. Type more to narrow it down.")));
    }
    list
}

/// One result: the session's title and date, then the fragment with the match standing out.
fn result_row(m: &Meeting, hit: &search::Hit, n: usize, highlighted: bool) -> El {
    let label = format!("{}: ", hit.field.label());
    let fragment = format!("{label}{}{}{}", hit.before, hit.matched, hit.after);
    let from = label.len() + hit.before.len();
    let mut spans = vec![Span::new(0, label.len()).color(P::dim())];
    if !hit.matched.is_empty() {
        spans.push(Span::new(from, from + hit.matched.len()).color(P::text()).bg(Color { a: 0.35, ..P::accent() }, 1.0));
    }
    col()
        .key(format!("hit-{n}"))
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(3.0)
        .radius(9.0)
        .fill(if highlighted { P::raised() } else { P::clear() })
        .hover(P::raised())
        .role("button")
        .label(format!("{}, {}. {fragment}", m.title, short_date(&m.date)))
        .focus_selected(highlighted)
        .pressable(move |s: &mut Ui| s.open_result(n))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text(m.title.clone()).font(sans(14.0, 500.0)).color(P::text()).truncate().min_w(0.0).grow(1.0))
                .child(text(short_date(&m.date)).font(sans(12.5, 400.0)).color(P::dim())),
        )
        .child(text(fragment).spans(spans).font(sans(12.5, 400.0).lh(17.0)).color(P::secondary()).max_lines(3).w_full())
}

/// A notebook's heading: a chevron that opens and closes it, the name (opens the cover, and
/// shows highlighted while the cover is on screen), the count and, on notebooks, a "+" for a
/// new class in it.
fn group_header(s: &Ui, g: &store::Group, count: usize, open: bool) -> El {
    let key = g.key.clone();
    let chevron = el()
        .key(format!("group-{}", g.key))
        .size(26.0, 28.0)
        .radius(7.0)
        .center()
        .hover(P::raised())
        .role("button")
        .label(format!("{} {}", if open { "Collapse" } else { "Expand" }, g.title))
        .pressable(move |s: &mut Ui| {
            if !s.closed.remove(&key) {
                s.closed.insert(key.clone());
            }
        })
        .child(icon(if open { &CHEVRON } else { &CHEVRON_RIGHT }, 14.0).color(P::dim()));
    let on_cover = s.notebook.as_ref() == Some(&g.key);
    let open_key = g.key.clone();
    let name = row()
        .key(format!("group-open-{}", g.key))
        .grow(1.0)
        .min_w(0.0)
        .h(32.0)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .fill(if on_cover { P::raised() } else { P::clear() })
        .hover(P::raised())
        .role("button")
        .label(format!("{} ({count})", g.title))
        .focus_selected(on_cover)
        .pressable(move |s: &mut Ui| s.open_notebook(&open_key))
        .child(text(g.title.clone()).font(sans(13.5, 550.0)).color(P::text()).truncate().min_w(0.0).shrink())
        .child(text(format!("({count})")).font(sans(12.5, 400.0)).color(P::dim()));
    let mut r = row().key(format!("group-row-{}", g.key)).w_full().gap(0.0).center_y().child(chevron).child(name);
    if g.kind == store::GroupKind::Notebook {
        let subject = g.title.clone();
        let mut plus = el()
            .key(format!("group-new-{}", g.key))
            .size(26.0, 26.0)
            .radius(7.0)
            .center()
            .hover(P::raised())
            .role("button")
            .label(format!("New class in {}", g.title))
            .help("New class in this notebook")
            .pressable(move |s: &mut Ui| s.new_session(Mode::Class, subject.clone()))
            .child(icon(&PLUS, 15.0).color(P::dim()));
        if !matches!(s.rec, Rec::Idle) {
            plus = plus.disabled(true).opacity(0.45);
        }
        r = r.child(el().w(2.0)).child(plus);
    }
    r
}

/// One session in a notebook: title, the markers (recording, warning, unseen) and the short date.
fn session_row(s: &Ui, i: usize) -> El {
    let m = &s.meetings[i];
    let selected = s.selected == Some(i);
    let marker = if s.rec_file() == Some(m.file.as_path()) {
        Some(P::rec())
    } else if s.warned.contains(&m.file) || m.incomplete {
        Some(P::warn())
    } else if s.unseen.contains(&m.file) {
        Some(P::accent())
    } else {
        None
    };
    let mut r = row()
        .key(format!("meeting-{i}"))
        .w_full()
        .h(34.0)
        .pl(26.0)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .radius(9.0)
        .fill(if selected { P::raised() } else { P::clear() })
        .hover(P::raised())
        .role("button")
        .label(m.title.clone())
        .focus_selected(selected)
        .pressable(move |s: &mut Ui| s.select(i))
        .child(
            text(m.title.clone())
                .font(sans(14.5, if selected { 500.0 } else { 400.0 }))
                .color(if selected { P::text() } else { P::secondary() })
                .truncate()
                .min_w(0.0)
                .grow(1.0),
        );
    if let Some(c) = marker {
        r = r.child(dot(c));
    }
    r.child(text(short_date(&m.date)).font(sans(12.5, 400.0)).color(P::dim()))
}

// ---- View: main panel -------------------------------------------------------------------------

/// Below this width of the panel, the session's header leaves out its duration and date: they don't
/// fit on a line with the subject and the four views.
const DATE_MIN_PANEL: f32 = 700.0;

fn main_panel(s: &Ui, narrow: bool) -> El {
    let (title, body, footer) = match s.current() {
        Some(m) => {
            let i = s.selected.unwrap();
            match s.view {
                View::Transcript => (m.title.clone(), transcript_view(s, m), footer(s, Some(m))),
                View::Summary => (m.title.clone(), summary_view(s, i, m), footer(s, Some(m))),
                View::Review => (m.title.clone(), review_view(s, m), footer(s, Some(m))),
                View::Ask => (m.title.clone(), ask_view(s, m), footer(s, Some(m))),
            }
        }
        None => match s.cover() {
            Some(g) if s.nb_review => (g.title.clone(), notebook_review_view(s, &g), footer(s, None)),
            Some(g) => (g.title.clone(), notebook_view(s, &g), footer(s, None)),
            None => ("Home".to_string(), home_view(s), footer(s, None)),
        },
    };
    col()
        .key("panel")
        .role("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .fill(P::panel())
        .border(1.0, P::line())
        .radius(12.0)
        .child(header(s, &title, narrow))
        // Takes the focus when what had it goes away ([`Pressable`]). Tab goes on from here.
        .child(col().key("body").w_full().grow(1.0).min_h(0.0).focusable(true).tab_index(-1).no_focus_ring().child(body))
        .child(footer)
        .wrap_in_margin()
}

/// The panel sits 10 points in from the window's top, right and bottom edges.
trait Margin {
    fn wrap_in_margin(self) -> El;
}
impl Margin for El {
    fn wrap_in_margin(self) -> El {
        row().grow(1.0).min_w(0.0).h_full().min_h(0.0).pt(10.0).pr(10.0).pb(10.0).child(self)
    }
}

/// The title, and what goes with it on the right. When both don't fit on a line, what goes with it
/// moves to a second one, so nothing covers the title.
fn header(s: &Ui, title: &str, narrow: bool) -> El {
    let crumbs = row()
        .gap(10.0)
        .center_y()
        .min_w(0.0)
        .shrink()
        .child(text("hushnote").font(sans(15.0, 400.0)).color(P::secondary()))
        .child(text("/").font(sans(15.0, 400.0)).color(P::dim()))
        .child(text(title.to_string()).key("header-title").font(sans(15.0, 550.0)).color(P::text()).max_lines(2).shrink().min_w(0.0));
    let mut right = row().key("header-right").gap(18.0).center_y();
    let mut live = false;
    if let Some(m) = s.current() {
        live = s.is_live(m);
        if live {
            right = right.child(
                row()
                    .key("rec-clock")
                    .gap(8.0)
                    .center_y()
                    .child(dot(P::rec()).size(9.0, 9.0).radius(4.5))
                    .child(text(clock(s.elapsed_ms())).font(mono(14.0)).color(P::text())),
            );
        } else {
            right = right.child(subject_input(s));
            if !m.lines.is_empty() || !m.summary.trim().is_empty() {
                right = right.child(view_switch(s));
            }
            if !narrow {
                let mut meta = row().key("header-date").gap(14.0);
                if m.duration_ms > 0 {
                    meta = meta.child(text(minutes(m.duration_ms)).font(mono(13.0)).color(P::secondary()));
                }
                meta = meta.child(text(pretty_date(&m.date)).font(mono(13.0)).color(P::secondary()));
                right = right.child(meta);
            }
        }
    }
    let bar = row().key("header").w_full().min_h(56.0).px(24.0).py(12.0).gaps(8.0, 16.0).center_y().justify_between().child(crumbs).child(right);
    // The recording clock is short: it stays next to the title.
    if live { bar } else { bar.flex_wrap() }
}

/// The subject of the open session, saved with the same autosave as the notes.
fn subject_input(s: &Ui) -> El {
    row().key("subject-box").w(190.0).h(28.0).px(8.0).center_y().radius(6.0).fill(P::raised()).border(1.0, P::line()).child(
        text_input(&s.subject, sans(13.0, 400.0))
            .focus_return("body")
            .key("subject-input")
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .color(P::text())
            .placeholder("Subject (e.g. Calculus I)", P::dim())
            .caret(P::accent(), Color { a: 0.35, ..P::accent() })
            .on_edit(|s: &mut Ui| &mut s.subject)
            .on_input_change(|s: &mut Ui, tx: &mut Tx| {
                if let Some(i) = s.selected {
                    s.meetings[i].subject = s.subject.text.clone();
                    s.subject_touched = true;
                    s.dirty.get_or_insert(s.now);
                    tx.wake_after(Duration::from_secs_f64(AUTOSAVE_S));
                }
            }),
    )
}

fn view_switch(s: &Ui) -> El {
    let item = |key: &str, label: &str, v: View| {
        let on = s.view == v;
        text(label.to_string())
            .key(key.to_string())
            .font(sans(13.0, 500.0))
            .color(if on { P::text() } else { P::dim() })
            .px(9.0)
            .py(4.0)
            .radius(5.0)
            .fill(if on { P::raised() } else { P::clear() })
            .role("tab")
            .pressable(move |s: &mut Ui| s.view = v)
    };
    let mut r = row().gap(2.0).child(item("view-transcript", "Transcript", View::Transcript)).child(item("view-summary", "Summary", View::Summary));
    if s.current().is_some_and(|m| !m.review.is_empty()) || s.reviewing.is_some() && s.view == View::Review {
        r = r.child(item("view-review", "Review", View::Review));
    }
    if s.current().is_some_and(|m| !m.summary.trim().is_empty() || !m.lines.is_empty()) {
        r = r.child(item("view-ask", "Ask", View::Ask));
    }
    r
}

/// A scrolling area whose content sits in a centred column at most 720 points wide.
fn column(key: &str, content: El, follow_end: bool) -> El {
    // A Tab stop, to scroll what is read with the arrows, Space and Page Down.
    column_of(key, content, follow_end, COLUMN).focusable(true).focus_return("body")
}

/// [`column`] with its own maximum width (Home and the notebook covers are wider, for the grids).
fn column_of(key: &str, content: El, follow_end: bool, max: f32) -> El {
    let centred = row()
        .w_full()
        .child(el().grow(1.0))
        .child(content.grow(1000.0).max_w(max).min_w(0.0))
        .child(el().grow(1.0));
    col().w_full().child(centred).scroll(ScrollSpec { stick_bottom: follow_end }).key(key.to_string()).grow(1.0).min_h(0.0).px(24.0)
}

fn transcript_view(s: &Ui, m: &Meeting) -> El {
    let mut lines = col().w_full().gap(22.0).pt(8.0).pb(24.0);
    if m.lines.is_empty() {
        // In full here: the footer cuts it, and it ends with what to do.
        let failure = s.status.as_ref().filter(|(_, warn)| *warn && s.warned.contains(&m.file));
        let hint = if m.incomplete && !s.is_live(m) {
            INCOMPLETE
        } else if s.is_live(m) && s.muted {
            "Your microphone seems muted: only silence comes from it. Unmute it on the microphone or in your sound settings, and recording picks up your voice by itself."
        } else if s.is_live(m) && s.lost.contains(&Speaker::Me) {
            "No audio from the microphone. Connect one, or check your sound settings and that PipeWire is running: recording picks it up by itself."
        } else if s.is_live(m) {
            "Listening. Phrases show up here a moment after they are spoken."
        } else if let Some((why, _)) = failure {
            why
        } else {
            "No transcript yet. Press Record to start."
        };
        let color = if m.incomplete && !s.is_live(m) { P::warn() } else if s.is_live(m) && s.muted { P::secondary() } else { P::dim() };
        lines = lines.child(text(hint).font(sans(14.5, 400.0)).color(color).wrap().pl(84.0));
    }
    for (i, l) in m.lines.iter().enumerate() {
        lines = lines.child(line_view(i, l));
    }
    // After the lines: the transcript sticks to the bottom, so this stays in view.
    if m.incomplete && !m.lines.is_empty() {
        lines = lines.child(text(INCOMPLETE).font(sans(14.5, 400.0)).color(P::warn()).wrap().pl(84.0));
    }
    let centred_composer = row()
        .w_full()
        .px(24.0)
        .pb(6.0)
        .child(el().grow(1.0))
        .child(composer(s, m).grow(1000.0).max_w(COLUMN).min_w(0.0))
        .child(el().grow(1.0));
    col().w_full().grow(1.0).min_h(0.0).child(column("transcript", lines, true)).child(centred_composer)
}

fn line_view(i: usize, l: &Line) -> El {
    let stamp = text(clock(l.t_ms)).font(mono(12.5)).color(P::dim()).w(84.0).pt(if l.speaker == Speaker::Me { 6.0 } else { 2.0 });
    let body = match l.speaker {
        Speaker::Me => row().grow(1.0).min_w(0.0).child(el().grow(1.0)).child(
            col()
                .max_w(540.0)
                .shrink()
                .min_w(0.0)
                .px(18.0)
                .py(11.0)
                .radius(12.0)
                .fill(P::raised())
                .child(text(l.text.clone()).font(sans(15.0, 400.0)).color(P::text()).wrap()),
        ),
        other => col()
            .grow(1.0)
            .min_w(0.0)
            .gap(5.0)
            .child(text(other.name()).font(sans(12.5, 450.0)).color(P::secondary()))
            .child(text(l.text.clone()).font(sans(15.0, 400.0)).color(P::text()).wrap().w_full()),
    };
    row().key(format!("line-{i}")).w_full().child(stamp).child(body)
}

fn chip_button(key: &str, label: String, chevron: bool, on: impl Fn(&mut Ui) + 'static) -> El {
    let mut r = row()
        .key(key.to_string())
        .h(30.0)
        .px(8.0)
        .gap(5.0)
        .center_y()
        .radius(5.0)
        .hover(P::line())
        .role("button")
        .label(label.clone())
        .pressable(on)
        .child(text(label).font(sans(14.0, 400.0)).color(P::secondary()));
    if chevron {
        r = r.child(icon(&CHEVRON, 14.0).color(P::dim()));
    }
    r
}

fn action_button(key: &str, label: &str, mark: El, on: impl Fn(&mut Ui) + 'static) -> El {
    row()
        .key(key.to_string())
        .h(34.0)
        .px(13.0)
        .gap(9.0)
        .center_y()
        .radius(9.0)
        .fill(P::line())
        .hover(hex("#323236"))
        .role("button")
        .label(label.to_string())
        .pressable(on)
        .child(mark)
        .child(text(label.to_string()).font(sans(14.0, 550.0)).color(P::text()))
}

fn composer(s: &Ui, m: &Meeting) -> El {
    let field = text_input(&s.notes, sans(15.0, 400.0).lh(24.0))
        .focus_return("body")
        .key("notes-input")
        .w_full()
        .color(P::text())
        .placeholder("Jot down what matters. Hushnote fills in the rest from the transcript.", P::dim())
        .caret(P::accent(), Color { a: 0.35, ..P::accent() })
        .on_edit(|s: &mut Ui| &mut s.notes)
        .on_input_change(|s: &mut Ui, tx: &mut Tx| {
            if let Some(i) = s.selected {
                s.meetings[i].notes = s.notes.text.clone();
                s.dirty.get_or_insert(s.now);
                tx.wake_after(Duration::from_secs_f64(AUTOSAVE_S));
            }
        });
    let notes = col()
        .key("notes-scroll")
        .w_full()
        .min_h(52.0)
        .max_h(150.0)
        .shrink()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(field);

    let action = match &s.rec {
        Rec::Live { .. } if s.is_live(m) => {
            action_button("stop", "Stop", el().size(10.0, 10.0).radius(2.0).fill(P::rec()), |s: &mut Ui| s.stop_recording()).help("Stop recording (Ctrl+R)")
        }
        Rec::Finishing { .. } if s.rec_file() == Some(m.file.as_path()) => {
            text("Finishing…").font(sans(13.5, 400.0)).color(P::secondary())
        }
        Rec::Idle if !s.speech_ready() => match &s.download {
            Some(d) if d.what == Fetch::Speech => download_progress(d, 150.0),
            _ => {
                let a = s.speech_artifact();
                action_button("download-model", &format!("Download · {}", models::megabytes(a.bytes)), el(), |s: &mut Ui| s.download_speech())
            }
        },
        Rec::Idle => {
            let label = if m.lines.is_empty() { "Record" } else { "Resume" };
            action_button("record", label, dot(P::rec()).size(9.0, 9.0).radius(4.5), |s: &mut Ui| s.start_recording()).help("Start recording (Ctrl+R)")
        }
        _ => el(),
    };
    let bar = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            chip_button("language", language_label(&s.config.language), true, |s: &mut Ui| s.cycle_language())
                .help(format!("Transcribed on this machine with {}.", s.speech_artifact().name)),
        )
        .child(summaries_chip(s))
        .child(el().grow(1.0))
        .child(action);
    col()
        .key("composer")
        .w_full()
        .pt(14.0)
        .pb(10.0)
        .px(16.0)
        .gap(10.0)
        .radius(12.0)
        .fill(P::raised())
        .border(1.0, P::line())
        .child(text("MY NOTES").font(mono(11.5)).color(P::dim()).pl(2.0))
        .child(notes.pl(2.0))
        .child(bar.pl(-6.0))
}

// ---- View: summary --------------------------------------------------------------------------

/// Pieces of a summary: Markdown runs, and task lines drawn as rows of their own so the
/// checkbox toggles and the due day sits on the right.
enum Piece {
    Md(String),
    Task { line: usize, done: bool, text: String, due: Option<String> },
}

fn pieces(summary: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut md = String::new();
    for (n, raw) in summary.lines().enumerate() {
        match store::parse_task(raw) {
            Some((done, text, due)) => {
                if !md.trim().is_empty() {
                    out.push(Piece::Md(std::mem::take(&mut md)));
                }
                md.clear();
                out.push(Piece::Task { line: n, done, text, due });
            }
            None => {
                md.push_str(raw);
                md.push('\n');
            }
        }
    }
    if !md.trim().is_empty() {
        out.push(Piece::Md(md));
    }
    out
}

fn markdown_style() -> MarkdownStyle {
    MarkdownStyle::neutral(true)
        .text(P::text())
        .muted(P::secondary())
        .link(P::accent())
        .inline_code_bg(P::code())
        .code_block(P::well(), P::line())
        .code_block_font(mono(12.5))
        .body_font(sans(15.0, 400.0).lh(26.0))
        .heading_font(1, sans(19.0, 600.0))
        .heading_font(2, sans(17.0, 600.0))
        .heading_font(3, sans(15.5, 600.0))
        .heading_font(4, sans(15.0, 600.0))
        .list(18.0, 6.0)
        .rule(P::line())
        .task_checkbox(16.0, 4.0, 0.0, None, P::accent(), hex("#FFFFFF"), P::clear(), P::secondary())
        .selection(Color { a: 0.35, ..P::accent() })
}

fn task_row(i: usize, line: usize, done: bool, label: &str, due: Option<&str>) -> El {
    let boxed = el()
        .size(17.0, 17.0)
        .radius(4.0)
        .fill(if done { P::accent() } else { P::clear() })
        .border(if done { 0.0 } else { 1.5 }, P::secondary())
        .center()
        .children(done.then(|| icon(&CHECK, 13.0).color(hex("#FFFFFF"))));
    let mut r = row()
        .key(format!("task-{line}-{label}"))
        .w_full()
        .gap(14.0)
        .center_y()
        .py(4.0)
        .role("checkbox")
        .checked(done)
        .label(label.to_string())
        .pressable(move |s: &mut Ui| s.toggle_task(i, line))
        .child(boxed)
        .child(text(label.to_string()).font(sans(15.0, 400.0)).color(if done { P::secondary() } else { P::text() }).wrap().grow(1.0).min_w(0.0));
    if let Some(d) = due {
        r = r.child(text(d.to_string()).font(mono(12.5)).color(P::secondary()));
    }
    r
}

/// What is being written, and Cancel. The command may take a moment to stop.
fn working(what: &str, key: &'static str, job: &Job) -> El {
    let label = |t: &str| text(t.to_string()).font(sans(13.5, 400.0)).color(P::secondary());
    if job.canceled() {
        return row().key("working").center_y().child(label("Canceling…"));
    }
    let job = job.clone();
    row().key("working").gap(6.0).center_y().child(label(what)).child(chip_button(key, "Cancel".into(), false, move |_: &mut Ui| job.cancel()))
}

/// Why the last try didn't work, next to the button to try again.
fn failure(s: &Ui, m: &Meeting, view: View) -> Option<El> {
    let (_, _, why) = s.failure.as_ref().filter(|(file, at, _)| *file == m.file && *at == view)?;
    Some(text(why.clone()).font(sans(14.5, 400.0)).color(P::warn()).wrap().key("failure"))
}

fn summary_view(s: &Ui, i: usize, m: &Meeting) -> El {
    let running = s.summarizing.as_deref() == Some(m.file.as_path());
    let mut c = col().w_full().gap(12.0).pt(6.0).pb(28.0);
    if m.summary.trim().is_empty() && !running {
        if s.asks_in_summary() {
            return column("summary", c.child(waiting_question(s, m)), false);
        }
        c = c
            .child(text("No summary yet").font(sans(17.0, 600.0)).color(P::text()))
            .child(text(summary_intro(s)).font(sans(15.0, 400.0)).color(P::secondary()).wrap())
            .children(failure(s, m, View::Summary));
        if s.summaries_need_setup() {
            c = c.child(llm_row(s));
        } else if !m.lines.is_empty() || !m.notes.trim().is_empty() {
            let mut buttons = row().pt(6.0).gap(10.0).child(action_button("summarize", "Write summary", el(), |s: &mut Ui| s.summarize()));
            if m.mode == Mode::Class && !m.lines.is_empty() {
                buttons = buttons.child(review_button(s, m));
            }
            c = c.child(buttons);
            if m.mode == Mode::Class && !m.lines.is_empty() {
                c = c.children(review_note(s));
            }
        }
        return column("summary", c, false);
    }
    let style = markdown_style();
    let shown = if running { &s.summary_draft } else { &m.summary };
    for (n, piece) in pieces(shown).into_iter().enumerate() {
        c = c.child(match piece {
            Piece::Md(src) => Markdown::new(src).render(&style).key(format!("md-{n}")).pt(if n > 0 { 12.0 } else { 0.0 }),
            Piece::Task { line, done, text, due } => task_row(i, line, done, &text, due.as_deref()),
        });
    }
    if running {
        c = c.child(row().gap(8.0).center_y().child(dot(P::accent())).child(working("Writing the summary…", "cancel-summary", &s.summary_job)));
    } else {
        c = c.children(failure(s, m, View::Summary)).child(summary_actions(s, m));
    }
    column("summary", c, running)
}

/// Rewrite the summary, and where it is saved, with a button to open the file.
fn summary_actions(s: &Ui, m: &Meeting) -> El {
    let name = m.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let file = m.file.clone();
    let mut r = row()
        .key("summary-actions")
        .w_full()
        .pt(10.0)
        .gap(10.0)
        .center_y()
        .child(action_button("resummarize", "Rewrite summary", el(), |s: &mut Ui| s.summarize()));
    if m.mode == Mode::Class {
        r = r.child(review_button(s, m));
    }
    let r = r
        .child(el().grow(1.0))
        .child(text(name).font(mono(12.5)).color(P::dim()).truncate().min_w(0.0).shrink())
        .child(chip_button("open-file", "Open file".into(), false, move |s: &mut Ui| s.open_file(&file)));
    let mut c = col().w_full().gap(8.0).child(r).child(export_row(s, m, true));
    if m.mode == Mode::Class {
        c = c.children(review_note(s));
    }
    c
}

/// Export chips, and "Open folder" right after an export. `markdown` is off on the review
/// screen, which only offers the cards.
fn export_row(s: &Ui, m: &Meeting, markdown: bool) -> El {
    let mut r = row().key("export-row").w_full().gap(6.0).center_y().pl(-8.0);
    if markdown {
        r = r.child(chip_button("export-markdown", "Export Markdown".into(), false, |s: &mut Ui| s.export(false)).help("A clean study document: summary and review questions, without the transcript."));
    }
    if !m.review.is_empty() {
        r = r.child(chip_button("export-anki", "Export Anki CSV".into(), false, |s: &mut Ui| s.export(true)).help("Cards as front,back, ready for Anki's File > Import."));
    }
    if let (Some((msg, dir)), Some((now, _))) = (&s.exported, &s.status) {
        if msg == now {
            let dir = dir.clone();
            r = r.child(chip_button("open-exports", "Open folder".into(), false, move |s: &mut Ui| s.open_file(&dir)));
        }
    }
    r
}

// ---- View: review -------------------------------------------------------------------------------

fn review_button(s: &Ui, m: &Meeting) -> El {
    let label = if m.review.is_empty() { "Generate review" } else { "Regenerate review" };
    let key = if m.review.is_empty() { "generate-review" } else { "regenerate-review" };
    if s.reviewing.as_deref() == Some(m.file.as_path()) {
        return working("Writing review questions…", "cancel-review", &s.review_job);
    }
    if s.reviewing.is_some() {
        return text("Writing review questions…").font(sans(13.5, 400.0)).color(P::secondary());
    }
    action_button(key, label, el(), |s: &mut Ui| s.generate_review())
}

/// A small tip when the local model writes the summary: a long class loses detail with it.
fn review_note(s: &Ui) -> Option<El> {
    (s.config.summaries == Summaries::Local).then(|| {
        row()
            .key("review-note")
            .w_full()
            .gap(2.0)
            .center_y()
            .child(text("Claude and Codex write better questions. They send your text online:").font(sans(13.0, 400.0)).color(P::dim()).wrap().shrink().min_w(0.0))
            .child(summaries_chip(s))
    })
}

// ---- View: ask ------------------------------------------------------------------------------

/// A tip when the local model answers: it sees less of a long class.
fn ask_note(s: &Ui) -> Option<El> {
    (s.config.summaries == Summaries::Local).then(|| {
        text("For better answers, pick Claude or Codex with the summary chip below. They send your text online.").font(sans(13.0, 400.0)).color(P::dim()).wrap()
    })
}

fn turn_view(key: &str, question: &str, scope: &str, answer: El) -> El {
    let mut asked = col().max_w(540.0).shrink().min_w(0.0).px(18.0).py(11.0).radius(12.0).fill(P::raised()).gap(4.0);
    if !scope.is_empty() {
        asked = asked.child(text(format!("All {scope} classes")).font(sans(12.0, 450.0)).color(P::secondary()));
    }
    asked = asked.child(text(question.to_string()).font(sans(15.0, 400.0)).color(P::text()).wrap());
    col()
        .key(key.to_string())
        .w_full()
        .gap(14.0)
        .child(row().w_full().child(el().grow(1.0)).child(asked))
        .child(answer)
}

fn ask_view(s: &Ui, m: &Meeting) -> El {
    let style = markdown_style();
    let thing = if m.mode == Mode::Class { "class" } else { "meeting" };
    let live = s.asking.as_ref().filter(|a| a.file == m.file);
    let mut c = col().w_full().gap(26.0).pt(8.0).pb(24.0);
    if m.questions.is_empty() && live.is_none() {
        c = c.child(
            col()
                .gap(6.0)
                .child(text("Ask your notes").font(sans(17.0, 600.0)).color(P::text()))
                .child(
                    text(format!("Ask about this {thing}. Answers come only from its summary, your notes and the transcript."))
                        .font(sans(15.0, 400.0))
                        .color(P::secondary())
                        .wrap(),
                )
                .children(ask_note(s)),
        );
    }
    for (n, t) in m.questions.iter().enumerate() {
        c = c.child(turn_view(&format!("turn-{n}"), &t.question, &t.scope, Markdown::new(t.answer.clone()).render(&style).key(format!("answer-{n}"))));
    }
    if let Some(a) = live {
        let answer = if a.partial.trim().is_empty() {
            row().gap(8.0).center_y().child(dot(P::accent())).child(text("Thinking…").font(sans(13.5, 400.0)).color(P::secondary()))
        } else {
            row().w_full().child(Markdown::new(a.partial.clone()).render(&style).key("answer-live"))
        };
        c = c.child(turn_view("turn-live", &a.question, &a.scope, answer));
    } else if let Some(why) = failure(s, m, View::Ask) {
        c = c.child(why);
    } else if !m.questions.is_empty() {
        c = c.children(ask_note(s));
    }
    let composer = row().w_full().px(24.0).pb(6.0).child(el().grow(1.0)).child(ask_composer(s, m).grow(1000.0).max_w(COLUMN).min_w(0.0)).child(el().grow(1.0));
    col().w_full().grow(1.0).min_h(0.0).child(column("ask", c, true)).child(composer)
}

fn ask_composer(s: &Ui, m: &Meeting) -> El {
    let thing = if m.mode == Mode::Class { "class" } else { "meeting" };
    let busy = s.asking.is_some();
    let field = text_input(&s.ask_input, sans(15.0, 400.0).lh(24.0))
        .focus_return("body")
        .key("ask-input")
        .w_full()
        .color(P::text())
        .placeholder(format!("Ask about this {thing}…"), P::dim())
        .caret(P::accent(), Color { a: 0.35, ..P::accent() })
        .on_edit(|s: &mut Ui| &mut s.ask_input)
        .on_input_key(|s: &mut Ui, ev: &rune::KeyEvent, _: &mut Tx| {
            if matches!(ev.key, rune::Key::Enter) && !ev.mods.shift {
                s.ask();
                return true;
            }
            false
        });
    let input = col().key("ask-scroll").w_full().min_h(40.0).max_h(150.0).shrink().scroll(ScrollSpec { stick_bottom: false }).child(field);
    let mut bar = row().w_full().gap(6.0).center_y();
    if let Some((subject, _)) = s.ask_subject() {
        let label = if s.ask_all { format!("All {subject} classes") } else { format!("This {thing}") };
        bar = bar.child(
            chip_button("ask-scope", label, true, |s: &mut Ui| s.ask_all = !s.ask_all)
                .help("Switch between this session and the summaries of every class in the subject."),
        );
    } else {
        bar = bar.child(text(format!("This {thing}")).font(sans(14.0, 400.0)).color(P::secondary()).px(8.0));
    }
    bar = bar.child(summaries_chip(s));
    if !m.questions.is_empty() && !busy {
        bar = bar.child(chip_button("ask-clear", "Clear".into(), false, |s: &mut Ui| s.clear_questions()).help("Asks before deleting the questions and answers saved in this session."));
    }
    bar = bar.child(el().grow(1.0));
    bar = bar.child(if s.asking.as_ref().is_some_and(|a| a.file == m.file) {
        working("Thinking…", "cancel-ask", &s.ask_job)
    } else if busy {
        text("Thinking…").font(sans(13.5, 400.0)).color(P::secondary())
    } else {
        action_button("ask-send", "Ask", el(), |s: &mut Ui| s.ask())
    });
    col()
        .key("ask-composer")
        .w_full()
        .pt(12.0)
        .pb(10.0)
        .px(16.0)
        .gap(8.0)
        .radius(12.0)
        .fill(P::raised())
        .border(1.0, P::line())
        .child(input.pl(2.0))
        .child(bar.pl(-6.0))
}

fn review_view(s: &Ui, m: &Meeting) -> El {
    let mut c = col().w_full().gap(16.0).pt(6.0).pb(28.0);
    if s.reviewing.as_deref() == Some(m.file.as_path()) {
        c = c.child(row().gap(8.0).center_y().child(dot(P::accent())).child(review_button(s, m)));
        return column("review", c, false);
    }
    let Some(card) = m.review.get(s.card) else {
        c = c
            .child(text("No review questions yet").font(sans(17.0, 600.0)).color(P::text()))
            .child(text("Hushnote writes 5 to 10 questions with answers from this class's summary.").font(sans(15.0, 400.0)).color(P::secondary()).wrap());
        if !m.summary.trim().is_empty() || !m.lines.is_empty() {
            c = c.child(row().pt(6.0).child(review_button(s, m)));
        }
        return column("review", c.children(review_note(s)), false);
    };
    c = c.child(flashcard(card, s.card, m.review.len(), s.revealed, None)).children(failure(s, m, View::Review)).child(row().pt(10.0).child(review_button(s, m))).child(export_row(s, m, false));
    column("review", c.children(review_note(s)), false)
}

/// One flashcard with its Previous / Next / Show answer controls, shared by a class's review
/// and by "Review all" on a notebook (which names the class each card comes from in `source`).
/// `at` is the card on screen out of `len`; the click handlers act on `Ui::card` and
/// `Ui::revealed`.
fn flashcard(card: &Card, at: usize, len: usize, revealed: bool, source: Option<&str>) -> El {
    let label = |t: &str| text(t.to_string()).font(mono(12.0)).color(P::dim());
    let mut face = col()
        .key("review-card")
        .w_full()
        .min_h(120.0)
        .gap(12.0)
        .px(28.0)
        .py(26.0)
        .radius(14.0)
        .fill(P::raised())
        .border(1.0, P::line())
        .role("button")
        .label(if revealed { "Hide the answer" } else { "Show the answer" })
        .pressable(|s: &mut Ui| s.revealed = !s.revealed);
    if let Some(from) = source {
        face = face.child(text(from.to_string()).font(sans(13.0, 500.0)).color(P::secondary()).truncate().min_w(0.0));
    }
    face = face.child(label("QUESTION")).child(text(card.question.clone()).font(sans(19.0, 600.0)).color(P::text()).wrap().w_full());
    face = if revealed {
        face.child(el().w_full().h(1.0).fill(P::line()))
            .child(label("ANSWER"))
            .child(Markdown::new(card.answer.clone()).render(&markdown_style()).key("review-answer"))
    } else {
        face.child(text("Click to show the answer").font(sans(13.5, 400.0)).color(P::dim()))
    };
    let counter = text(format!("{} / {}", at + 1, len)).font(mono(13.0)).color(P::secondary());
    let controls = row()
        .key("review-controls")
        .w_full()
        .gap(10.0)
        .center_y()
        .child(action_button("review-prev", "Previous", el(), |s: &mut Ui| s.step_card(-1)))
        .child(action_button("review-next", "Next", el(), |s: &mut Ui| s.step_card(1)))
        .child(counter)
        .child(el().grow(1.0))
        .child(action_button("review-reveal", if revealed { "Hide answer" } else { "Show answer" }, el(), |s: &mut Ui| s.revealed = !s.revealed));
    col().w_full().gap(16.0).child(face).child(controls)
}

// ---- View: home and footer -------------------------------------------------------------------

fn wordmark(scale: f32) -> El {
    // The block wordmark from assets/wordmark.svg: "hush" grey, "note" white.
    let svg = include_str!("../assets/wordmark.svg");
    let attr = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[start..].split('"').next()?.to_string())
    };
    let (vw, vh) = (390.0, 60.0);
    let mut mark = el().w(vw * scale).h(vh * scale);
    for tag in svg.split("<rect").skip(1) {
        let tag = tag.split("/>").next().unwrap_or("");
        let num = |n: &str| attr(tag, n).and_then(|v| v.parse::<f32>().ok());
        let (Some(x), Some(y), Some(w), Some(h)) = (num("x"), num("y"), num("width"), num("height")) else { continue };
        let fill = attr(tag, "fill").map(|f| hex(&f)).unwrap_or(P::text());
        mark = mark.child(el().absolute(x * scale, y * scale).size(w * scale, h * scale).fill(fill));
    }
    mark
}

fn home_view(s: &Ui) -> El {
    let total_ms: u64 = s.meetings.iter().map(|m| m.duration_ms).sum();
    let open_tasks: usize = s.meetings.iter().map(|m| m.summary.lines().filter(|l| l.trim_start().starts_with("- [ ]")).count()).sum();
    let stat = |label: &str, value: String| {
        col()
            .gap(4.0)
            .child(text(value).font(mono(18.0)).color(P::text()))
            .child(text(label.to_string()).font(sans(13.0, 400.0)).color(P::secondary()))
    };
    let stats = row()
        .gap(36.0)
        .child(stat("sessions", s.meetings.len().to_string()))
        .child(stat("recorded", minutes(total_ms)))
        .child(stat("open action items", open_tasks.to_string()));
    let start = row()
        .gap(8.0)
        .center_y()
        .child(action_button("home-new", "New session", dot(P::rec()).size(9.0, 9.0).radius(4.5), |s: &mut Ui| s.new_meeting()).help(NEW_HELP))
        .child(chip_button("home-mode", format!("Mode · {}", s.new_mode.label()), true, |s: &mut Ui| s.new_mode = s.new_mode.next()));
    let intro = text(home_intro(s))
        .font(sans(15.0, 400.0))
        .color(P::secondary())
        .wrap()
        .max_w(560.0);
    let books = !s.meetings.is_empty();
    let mut c = col().w_full().gap(18.0).pt(if books { 40.0 } else { 64.0 }).pb(28.0).child(wordmark(if books { 0.5 } else { 0.62 })).child(intro);
    c = if books {
        c.child(row().key("home-start").w_full().pt(4.0).gaps(18.0, 24.0).center_y().justify_between().flex_wrap().child(stats).child(start))
    } else {
        c.child(stats.pt(8.0)).child(start.pt(10.0))
    };
    if !s.speech_ready() || s.detector_missing() || s.summaries_need_setup() || s.download.is_some() {
        c = c.child(
            col()
                .key("setup")
                .w_full()
                .pt(18.0)
                .gap(8.0)
                .child(text("SET UP").font(mono(11.5)).color(P::dim()).pb(2.0))
                .child(speech_row(s))
                .child(llm_row(s)),
        );
    }
    if books {
        let mut grid = row().key("notebook-grid").w_full().gaps(28.0, CARD_GAP).flex_wrap();
        for g in store::notebooks(&s.meetings) {
            grid = grid.child(folder_card(s, &g));
        }
        c = c.child(col().w_full().pt(22.0).gap(16.0).child(text("NOTEBOOKS").font(mono(11.5)).color(P::dim())).child(grid));
    }
    c = c.child(
        col()
            .key("updates")
            .w_full()
            .pt(if books { 22.0 } else { 18.0 })
            .gap(8.0)
            .child(text("UPDATES").font(mono(11.5)).color(P::dim()).pb(2.0))
            .child(update_row(s)),
    );
    column_of("home", c, false, if books { COLUMN_WIDE } else { COLUMN })
}

// ---- Folders and sheets -----------------------------------------------------------------------------

/// How a sheet of paper looks: `depth` 0 is the one in front; the ones behind it are a shade darker.
struct Paper {
    bg: Color,
    title: Color,
    body: Color,
    faint: Color,
}

fn paper(depth: usize) -> Paper {
    let bg = ["#ECEAE4", "#DEDCD6", "#D0CEC8"][depth.min(2)];
    Paper { bg: hex(bg), title: hex("#171718"), body: hex("#64635E"), faint: hex("#8A8984") }
}

/// What a session says on a sheet: title (bold, two lines at most) and the preview lines.
fn sheet_text(m: &Meeting, look: &Paper, big: bool, lines: usize) -> El {
    let (title_font, body_font) = if big { (sans(14.5, 650.0).lh(19.0), sans(11.5, 400.0).lh(15.0)) } else { (sans(12.5, 650.0).lh(16.0), sans(9.5, 400.0).lh(12.5)) };
    let mut c = col().w_full().min_h(0.0).gap(if big { 3.0 } else { 2.0 });
    c = c.child(text(m.title.clone()).font(title_font).color(look.title).max_lines(2).w_full());
    let mut body = col().w_full().gap(if big { 3.0 } else { 2.0 }).pt(if big { 5.0 } else { 3.0 });
    for l in store::preview_lines(m, lines) {
        body = body.child(text(l).font(body_font).color(look.body).truncate().min_w(0.0).w_full());
    }
    c.child(body)
}

/// The card of a notebook on Home: a folder with its newest sessions' sheets sticking out of
/// it. Everything is absolutely placed inside one fixed box, in paint order (the folder's back
/// and tab, the sheets from the oldest to the newest, then the front of the folder over their
/// lower half). Sheets behind the first are nudged and tilted a few degrees (`rotate`).
fn folder_card(s: &Ui, g: &store::Group) -> El {
    let (w, h) = (CARD_W, CARD_H);
    let (back, front, edge) = (hex("#222226"), hex("#2A2A2E"), hex("#38383E"));
    let key = g.key.clone();
    let summary = store::group_summary(&s.meetings, g);
    let mut card = el()
        .key(format!("folder-{}", g.key))
        .w(w)
        .h(h)
        .hover_group()
        .role("button")
        .label(format!("{}, {}", g.title, summary))
        .pressable(move |s: &mut Ui| s.open_notebook(&key))
        .child(el().absolute(0.0, 0.0).size(92.0, 34.0).radius(11.0).fill(back))
        .child(el().absolute(0.0, 16.0).size(w, h - 16.0).radius(13.0).fill(back));
    // (x, y, width, tilt in radians) of the newest sheet and of the two behind it.
    let spots = [(16.0, 32.0, w - 32.0, 0.0), (12.0, 28.0, w - 24.0, 0.05), (20.0, 26.0, w - 40.0, -0.045)];
    let recent = store::most_recent(&s.meetings, &g.indices, 3);
    for (rank, &i) in recent.iter().enumerate().rev() {
        let (x, y, sw, tilt) = spots[rank];
        let look = paper(rank);
        card = card.child(
            el()
                .absolute(x, y)
                .size(sw, 120.0)
                .radius(7.0)
                .fill(look.bg)
                .rotate(tilt)
                .clip_rounded(7.0)
                .child(if rank == 0 { sheet_text(&s.meetings[i], &look, false, 3).px(11.0).pt(11.0) } else { el() }),
        );
    }
    card = card
        .child(
            col()
                .absolute(0.0, 100.0)
                .size(w, h - 100.0)
                .radius(13.0)
                .fill(front)
                .border(1.0, edge)
                .px(16.0)
                .pt(14.0)
                .gap(3.0)
                .child(text(g.title.clone()).font(sans(14.5, 600.0)).color(P::text()).truncate().min_w(0.0).w_full())
                .child(text(summary).font(sans(12.5, 400.0)).color(P::secondary()).truncate().min_w(0.0).w_full()),
        )
        .child(el().absolute(0.0, 0.0).size(w, h).radius(13.0).border(1.5, Color { a: 0.55, ..P::accent() }).group_opacity(0.0, 1.0))
        // The focus ring, over the sheets; the card's own would go under them.
        .child(el().absolute(0.0, 0.0).size(w, h).radius(13.0).focus_ring(2.0, -2.0, P::accent()));
    card
}

/// A session as a page of the notebook: title, date, a short preview and what it has (flashcards,
/// questions). Pressing it opens the session.
fn session_sheet(s: &Ui, i: usize) -> El {
    let m = &s.meetings[i];
    let look = paper(0);
    let mut have = Vec::new();
    if !m.review.is_empty() {
        have.push(format!("{} flashcard{}", m.review.len(), if m.review.len() == 1 { "" } else { "s" }));
    }
    if !m.questions.is_empty() {
        have.push(format!("{} question{}", m.questions.len(), if m.questions.len() == 1 { "" } else { "s" }));
    }
    col()
        .key(format!("sheet-{i}"))
        .w(SHEET_W)
        .h(SHEET_H)
        .px(14.0)
        .pt(14.0)
        .pb(12.0)
        .gap(4.0)
        .radius(8.0)
        .fill(look.bg)
        .hover(Color { a: 0.07, ..hex("#000000") })
        .shadow(2.0, 10.0, Color { a: 0.35, ..hex("#000000") })
        .clip_rounded(8.0)
        .role("button")
        .label(m.title.clone())
        .pressable(move |s: &mut Ui| s.select(i))
        .child(text(short_date(&m.date)).font(mono(11.0)).color(look.faint))
        .child(sheet_text(m, &look, true, 5))
        .child(el().grow(1.0))
        .child(text(have.join(" · ")).font(sans(11.5, 450.0)).color(look.faint).truncate().min_w(0.0).w_full())
}

// ---- View: notebook cover ---------------------------------------------------------------------------

/// An [`action_button`] with no mark, so its label sits centred.
fn plain_button(key: &str, label: &str, on: impl Fn(&mut Ui) + 'static) -> El {
    plain_look(key, label).pressable(on)
}

/// A button of a question over the window, which gives the focus back to what opened it.
fn answer_button(key: &str, label: &str, on: impl Fn(&mut Ui) + 'static) -> El {
    plain_look(key, label).on_press(on)
}

fn plain_look(key: &str, label: &str) -> El {
    row()
        .key(key.to_string())
        .h(34.0)
        .px(14.0)
        .center_y()
        .radius(9.0)
        .fill(P::line())
        .hover(hex("#323236"))
        .role("button")
        .label(label.to_string())
        .child(text(label.to_string()).font(sans(14.0, 550.0)).color(P::text()))
}

fn disabled_button(key: &str, label: &str, tip: &str) -> El {
    plain_button(key, label, |_: &mut Ui| {}).disabled(true).opacity(0.45).help(tip.to_string())
}

fn notebook_view(s: &Ui, g: &store::Group) -> El {
    let order = store::chronological(&s.meetings, &g.indices);
    let cards: usize = g.indices.iter().map(|&i| s.meetings[i].review.len()).sum();
    let idle = matches!(s.rec, Rec::Idle);
    let mut c = col().w_full().gap(26.0).pt(12.0).pb(32.0);

    let mut sub = store::group_summary(&s.meetings, g);
    if cards > 0 {
        sub.push_str(&format!(" · {cards} flashcards"));
    }
    c = c.child(col().gap(6.0).child(text(g.title.clone()).font(sans(26.0, 650.0)).color(P::text()).truncate().min_w(0.0)).child(text(sub).font(sans(14.0, 400.0)).color(P::secondary())));

    // Actions.
    let mut actions = row().key("notebook-actions").w_full().gap(10.0).center_y().flex_wrap();
    let group = g.clone();
    let new_label = if g.kind == store::GroupKind::Meetings { "New session" } else { "New class" };
    let mut new = action_button("nb-new", new_label, dot(P::rec()).size(9.0, 9.0).radius(4.5), move |s: &mut Ui| s.new_in(&group)).help(NEW_HELP);
    if !idle {
        new = new.disabled(true).opacity(0.45);
    }
    actions = actions.child(new);
    actions = actions.child(if cards > 0 {
        plain_button("nb-review", "Review all", |s: &mut Ui| {
            s.nb_review = true;
            s.reset_review();
        })
    } else {
        disabled_button("nb-review", "No flashcards yet", "Review questions are generated in each class, from its Review tab.")
    });
    let askable = g.indices.iter().any(|&i| !s.meetings[i].summary.trim().is_empty() || !s.meetings[i].lines.is_empty());
    if g.kind == store::GroupKind::Notebook {
        actions = actions.child(if askable {
            plain_button("nb-ask", "Ask this notebook", |s: &mut Ui| s.ask_notebook())
                .help("Ask a question about all the classes of this notebook.")
        } else {
            disabled_button("nb-ask", "Ask this notebook", "Record or write something in a class first.")
        });
    }
    actions = actions.child(plain_button("nb-export", "Export notebook", |s: &mut Ui| s.export_notebook()).help("A Markdown study document and an Anki CSV with every class, in the exports folder."));
    if let (Some((msg, dir)), Some((now, _))) = (&s.exported, &s.status) {
        if msg == now {
            let dir = dir.clone();
            actions = actions.child(chip_button("open-exports", "Open folder".into(), false, move |s: &mut Ui| s.open_file(&dir)));
        }
    }
    c = c.child(actions);

    // Due soon: open tasks, newest class first.
    let mut newest = order.clone();
    newest.reverse();
    let tasks = store::open_tasks(&s.meetings, &newest);
    if !tasks.is_empty() {
        const SHOWN: usize = 6;
        let mut due = col().key("due-soon").w_full().gap(2.0);
        for t in tasks.iter().take(SHOWN) {
            due = due.child(cover_task_row(t, &s.meetings[t.session].title));
        }
        if tasks.len() > SHOWN {
            due = due.child(text(format!("and {} more in the classes", tasks.len() - SHOWN)).font(sans(13.0, 400.0)).color(P::dim()).pt(4.0));
        }
        c = c.child(col().w_full().gap(10.0).child(text("DUE SOON").font(mono(11.5)).color(P::dim())).child(due));
    }

    // The pages, oldest first.
    let mut sheets = row().key("sheets").w_full().gaps(CARD_GAP, CARD_GAP).flex_wrap();
    for &i in &order {
        sheets = sheets.child(session_sheet(s, i));
    }
    let label = if g.kind == store::GroupKind::Meetings { "SESSIONS" } else { "CLASSES" };
    c = c.child(col().w_full().gap(14.0).child(text(label).font(mono(11.5)).color(P::dim())).child(sheets));
    column_of("notebook", c, false, COLUMN_WIDE)
}

/// An open task on a cover: a check that ticks it in its class's file, the task, the class it
/// comes from and its due day.
fn cover_task_row(t: &store::OpenTask, source: &str) -> El {
    let (i, line) = (t.session, t.line);
    let boxed = el().size(17.0, 17.0).radius(4.0).border(1.5, P::secondary());
    let mut r = row()
        .key(format!("due-{i}-{line}-{}", t.text))
        .w_full()
        .gap(14.0)
        .center_y()
        .py(5.0)
        .role("checkbox")
        .checked(false)
        .label(t.text.clone())
        .pressable(move |s: &mut Ui| s.toggle_task(i, line))
        .child(boxed)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(10.0)
                .center_y()
                .child(text(t.text.clone()).font(sans(15.0, 400.0)).color(P::text()).truncate().min_w(0.0).shrink())
                .child(text(source.to_string()).font(sans(13.0, 400.0)).color(P::dim()).truncate().min_w(0.0).shrink()),
        );
    if let Some(d) = &t.due {
        r = r.child(text(d.clone()).font(mono(12.5)).color(P::secondary()));
    }
    r
}

/// "Review all": the flashcards of every class of the notebook, oldest class first, each
/// naming its class.
fn notebook_review_view(s: &Ui, g: &store::Group) -> El {
    let deck = s.deck();
    let mut c = col().w_full().gap(16.0).pt(6.0).pb(28.0);
    c = c.child(row().pl(-8.0).child(chip_button("review-back", format!("Back to {}", g.title), false, |s: &mut Ui| {
        s.nb_review = false;
        s.reset_review();
    })));
    let at = s.card.min(deck.len().saturating_sub(1));
    match deck.get(at) {
        Some(&(session, card)) => {
            let m = &s.meetings[session];
            c = c.child(flashcard(&m.review[card], at, deck.len(), s.revealed, Some(&m.title)));
        }
        None => {
            c = c.child(text("No flashcards yet").font(sans(17.0, 600.0)).color(P::text()));
        }
    }
    column("notebook-review", c, false)
}

/// Bytes so far and a thin bar, for a download.
fn download_progress(d: &Download, width: f32) -> El {
    let frac = if d.total > 0 { (d.have as f32 / d.total as f32).clamp(0.0, 1.0) } else { 0.0 };
    let label = if d.total > 0 {
        format!("{} / {}", models::megabytes(d.have), models::megabytes(d.total))
    } else {
        "Starting…".to_string()
    };
    row()
        .key("download")
        .gap(12.0)
        .center_y()
        .child(
            el().w(width)
                .h(4.0)
                .radius(2.0)
                .fill(P::line())
                .child(el().w(width * frac).h(4.0).radius(2.0).fill(P::accent())),
        )
        .child(text(label).font(mono(12.5)).color(P::secondary()))
        .child(chip_button("cancel-download", "Cancel".into(), false, |s: &mut Ui| s.cancel_download()))
}

fn damaged_copy(copy: &Path) -> String {
    let name = copy.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("The old settings file was kept as \"{name}\" and a new one was written.")
}

/// The sidebar's notice while `config.json` can't be read.
fn config_notice(s: &Ui) -> Option<El> {
    let why = s.config_problem.as_ref()?;
    let detail = |t: String, color: Color| text(t).font(sans(12.5, 400.0)).color(color).wrap();
    Some(
        col()
            .key("config-notice")
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .radius(9.0)
            .fill(P::raised())
            .border(1.0, P::line())
            .child(row().gap(8.0).center_y().child(dot(P::warn())).child(text("Your settings can't be read").font(sans(13.5, 500.0)).color(P::text()).wrap().min_w(0.0)))
            .child(detail(format!("config.json: {why}"), P::warn()))
            .child(detail(
                "Hushnote is using the default settings: your sessions may not show here, though they are still on disk, and recordings include the system audio. Fix the file and open Hushnote again; until then, changes to the settings are not saved.".into(),
                P::secondary(),
            ))
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(plain_button("config-folder", "Open folder", |s: &mut Ui| {
                        if let Some(dir) = crate::config::config_path().parent() {
                            s.open_file(dir);
                        }
                    }))
                    .child(chip_button("config-replace", "Start over".into(), false, |s: &mut Ui| s.replace_config()).help("Writes a new settings file. The damaged one is kept in a copy.")),
            ),
    )
}

/// The sidebar's notice while there are copies in `unsaved/` that aren't in the notes folder. Not
/// with settings that can't be read: the folder in use may not be the person's.
fn kept_notice(s: &Ui) -> Option<El> {
    if s.kept.is_empty() || s.config_problem.is_some() {
        return None;
    }
    let n = s.kept.len();
    let name = |k: &store::Kept| {
        let cut: String = k.name.chars().take(40).collect();
        format!("\"{cut}{}\"", if cut.len() < k.name.len() { "…" } else { "" })
    };
    let names = match s.kept.as_slice() {
        [a] => name(a),
        [a, b] => format!("{} and {}", name(a), name(b)),
        [a, ..] => format!("{} and {} more", name(a), n - 1),
        [] => return None,
    };
    let detail = |key: &str, t: String, color: Color| text(t).key(key.to_string()).font(sans(12.5, 400.0)).color(color).wrap();
    let title = if n == 1 { "1 session was kept apart".to_string() } else { format!("{n} sessions were kept apart") };
    Some(
        col()
            .key("kept-notice")
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .radius(9.0)
            .fill(P::raised())
            .border(1.0, P::line())
            .child(row().gap(8.0).center_y().child(dot(P::warn())).child(text(title).font(sans(13.5, 500.0)).color(P::text()).wrap().min_w(0.0)))
            .child(match &s.kept_problem {
                Some(why) => detail("kept-problem", why.clone(), P::warn()),
                None => detail(
                    "kept-detail",
                    format!("{names} couldn't be saved in your notes folder. Adding {} doesn't change the sessions you have.", if n == 1 { "it" } else { "them" }),
                    P::secondary(),
                ),
            })
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(plain_button("kept-add", "Add to notes", |s: &mut Ui| s.add_kept()))
                    .child(chip_button("kept-folder", "Open folder".into(), false, |s: &mut Ui| s.open_file(&crate::config::unsaved_dir())).help(tilde(&crate::config::unsaved_dir()))),
            ),
    )
}

/// The sidebar's notice: a new version is out (Update, Later), it is installing, it is ready
/// (Restart) or it failed (Retry). `None` when there is nothing to say.
fn update_notice(s: &Ui) -> Option<El> {
    let u = &s.updates;
    let blocker = s.update_blocker();
    let width = 214.0;
    let card = |title: String, detail: Option<(String, bool)>, bar: Option<El>, buttons: El| {
        let mut c = col()
            .key("update-notice")
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .radius(9.0)
            .fill(P::raised())
            .border(1.0, P::line())
            .child(row().gap(8.0).center_y().child(dot(P::accent())).child(text(title).font(sans(13.5, 500.0)).color(P::text()).wrap().min_w(0.0)));
        if let Some((msg, warn)) = detail {
            c = c.child(text(msg).font(sans(12.5, 400.0)).color(if warn { P::warn() } else { P::secondary() }).wrap());
        }
        if let Some(bar) = bar {
            c = c.child(bar);
        }
        c.child(buttons)
    };
    let buttons = || row().gap(6.0).center_y();
    let primary = |key: &str, label: &str, on: fn(&mut Ui)| match blocker {
        Some(reason) => disabled_button(key, label, reason),
        None => plain_button(key, label, on),
    };
    let reason = blocker.map(|r| (r.to_string(), false));
    Some(match &u.phase {
        Upgrade::Downloading { version, have, total } => {
            let frac = if *total > 0 { (*have as f32 / *total as f32).clamp(0.0, 1.0) } else { 0.0 };
            let label = if *total > 0 && have >= total { "Installing…".to_string() } else if *total > 0 {
                format!("{} / {}", models::megabytes(*have), models::megabytes(*total))
            } else {
                "Starting…".to_string()
            };
            let bar = el().key("update-progress").w(width).h(4.0).radius(2.0).fill(P::line()).child(el().w(width * frac).h(4.0).radius(2.0).fill(P::accent()));
            card(format!("Updating to {version}"), Some((label, false)), Some(bar), buttons())
        }
        Upgrade::Ready(version) => card(
            format!("Hushnote {version} is installed"),
            Some((reason.map_or("Restart to finish updating.".to_string(), |r| r.0), false)),
            None,
            buttons().child(primary("update-restart", "Restart", |s: &mut Ui| {
                s.updates.restart = true;
                (s.wake)();
            })),
        ),
        Upgrade::Failed(version, msg) => {
            let version = *version;
            card(
                format!("Couldn't update to {version}"),
                Some((msg.clone(), true)),
                None,
                buttons()
                    .child(primary("update-retry", "Retry", |s: &mut Ui| {
                        if let Some(v) = s.updates.state.available(Version::current()) {
                            s.updates.phase = Upgrade::Idle;
                            s.begin_update(v);
                        }
                    }))
                    .child(chip_button("update-dismiss", "Dismiss".into(), false, |s: &mut Ui| s.dismiss_update())),
            )
        }
        Upgrade::Idle => {
            let version = u.state.notice(Version::current())?;
            let later = chip_button("update-later", "Later".into(), false, |s: &mut Ui| s.dismiss_update());
            match &u.target {
                Ok(_) => card(
                    format!("Hushnote {version} is available"),
                    reason,
                    None,
                    buttons()
                        .child(primary("update-install", "Update", |s: &mut Ui| {
                            if let Some(v) = s.updates.state.available(Version::current()) {
                                s.begin_update(v);
                            }
                        }))
                        .child(later),
                ),
                Err(why) => card(
                    format!("Hushnote {version} is available"),
                    Some((format!("This copy can't update itself ({why}). Install it from the releases page."), false)),
                    None,
                    buttons().child(plain_button("update-releases", "Releases page", |s: &mut Ui| s.open_releases())).child(later),
                ),
            }
        }
    })
}

/// Home's "Updates" row: the version, the automatic check and "Check now".
fn update_row(s: &Ui) -> El {
    let u = &s.updates;
    let detail = match (&u.note, u.checking) {
        (Some((msg, _)), _) => msg.clone(),
        (None, true) => "Checking…".to_string(),
        _ => match u.state.available(Version::current()) {
            Some(v) => format!("Hushnote {v} is available."),
            None if s.config.check_updates => "Looks for a new version on GitHub once a day.".to_string(),
            None => "Automatic checks are off.".to_string(),
        },
    };
    let busy = u.checking || matches!(u.phase, Upgrade::Downloading { .. });
    let check = if busy {
        disabled_button("update-check", "Check now", "Busy")
    } else {
        plain_button("update-check", "Check now", |s: &mut Ui| s.check_for_updates(true))
    };
    let toggle = chip_button(
        "update-auto",
        format!("Check automatically · {}", if s.config.check_updates { "On" } else { "Off" }),
        false,
        |s: &mut Ui| {
            s.config.check_updates = !s.config.check_updates;
            s.save_config();
        },
    );
    setup_row("update-row", format!("Hushnote {}", update::VERSION), detail, row().gap(6.0).center_y().child(toggle).child(check))
}

fn setup_row(key: &str, title: String, detail: String, right: El) -> El {
    row()
        .key(key.to_string())
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(16.0)
        .center_y()
        .radius(9.0)
        .border(1.0, P::line())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(title).font(sans(14.5, 500.0)).color(P::text()))
                .child(text(detail).font(sans(13.0, 400.0)).color(P::secondary()).wrap()),
        )
        .child(right)
}

fn ready() -> El {
    row().gap(7.0).center_y().child(dot(P::accent())).child(text("Ready").font(mono(12.5)).color(P::secondary()))
}

fn speech_row(s: &Ui) -> El {
    let a = s.speech_artifact();
    let with_language = |action: El| {
        let next = |s: &mut Ui| s.cycle_language();
        let language = chip_button("setup-language", language_label(&s.config.language), true, next)
            .help("The language of your sessions. Each one downloads its own model once.");
        row().gap(6.0).center_y().child(action).child(language)
    };
    let only_detector = s.speech_ready() && s.detector_missing();
    let right = match &s.download {
        // The language can't change now, and there is no room for it: Cancel brings it back.
        Some(d) if d.what == Fetch::Speech => download_progress(d, 140.0),
        _ if s.speech_ready() && !only_detector => with_language(ready()),
        _ => with_language(action_button("setup-speech", &format!("Download · {}", models::megabytes(if only_detector { models::VAD.bytes } else { a.bytes })), el(), |s: &mut Ui| s.download_speech())),
    };
    let detail = if only_detector {
        "The voice detector is missing. Without it, silence can turn into made-up text.".to_string()
    } else {
        format!("{}. Runs on this machine.", a.note)
    };
    setup_row("setup-speech-row", format!("Transcription · {}", a.name), detail, right)
}

/// What writes the summary, by name. "Local" is only this computer.
fn summaries_name(provider: Summaries, to: &Destination) -> &'static str {
    match provider {
        Summaries::Local if to.is_other_computer() => "Another computer",
        Summaries::Local if !to.is_here() => "Ollama cloud",
        p => p.label(),
    }
}

fn summaries_label(s: &Ui) -> String {
    format!("Summary · {}", summaries_name(s.config.summaries, &s.destination()))
}

/// What the service in the settings needs.
fn summaries_note(s: &Ui) -> String {
    let model = s.config.summary_cli_model.trim();
    if s.config.summaries == Summaries::OpenCode && !model.is_empty() {
        format!("Uses {model} through OpenCode.")
    } else {
        s.config.summaries.note().to_string()
    }
}

/// Whether Ollama hasn't said yet where the local model runs. It can run one on its own servers
/// under any name, so until then nothing here may say that the text stays.
fn place_unknown(s: &Ui, provider: Summaries, to: &Destination) -> bool {
    provider == Summaries::Local && to.is_here() && !matches!(s.llm_state, Some(ollama::State::Ready | ollama::State::Missing))
}

/// Whether what the settings send is known to stay on this computer.
fn stays_here(s: &Ui) -> bool {
    let to = s.destination();
    to.is_here() && !place_unknown(s, s.config.summaries, &to)
}

/// For the menu: where the text goes with `provider`.
fn place_label(s: &Ui, provider: Summaries, to: &Destination) -> String {
    if place_unknown(s, provider, to) { "Asks Ollama first where the model runs".into() } else { to.label() }
}

/// What Home says about the app, and about where the notes go.
fn home_intro(s: &Ui) -> String {
    if stays_here(s) {
        "Meeting notes that never leave your machine. Transcribed live with Parakeet, summarized by a local LLM, saved as Markdown.".into()
    } else {
        format!("Meeting notes saved as Markdown, transcribed live on this computer with Parakeet. {}", sending(s))
    }
}

/// What the Summary view says before there is a summary.
fn summary_intro(s: &Ui) -> String {
    match s.config.summaries {
        Summaries::Local if stays_here(s) => format!(
            "Hushnote writes it with a local LLM ({} at {}) when the session ends. Nothing leaves this computer.",
            s.config.llm_model, s.config.llm_url
        ),
        Summaries::Local => format!("Hushnote writes it with {} when the session ends. {}", s.config.llm_model, sending(s)),
        p => format!("Hushnote writes it with {} when the session ends. {} {}", p.label(), summaries_note(s), sending(s)),
    }
}

/// What the settings send, in a sentence.
fn sending(s: &Ui) -> String {
    let to = s.destination();
    if place_unknown(s, s.config.summaries, &to) {
        "Before it sends anything, Hushnote asks Ollama whether the model runs on this computer.".into()
    } else if s.accepted() {
        to.sentence()
    } else {
        format!("Summaries need your transcript and notes to be sent to {}. Hushnote asks you before the first time.", to.name())
    }
}

/// A chip that opens the menu of places that write the summary.
fn menu_chip(s: &Ui, key: &'static str, label: String) -> El {
    let open = move |s: &mut Ui| s.menu = Some(key);
    chip_button(key, label, true, open).expanded(s.menu == Some(key))
}

fn summaries_chip(s: &Ui) -> El {
    menu_chip(s, "summaries", summaries_label(s)).help(format!("{} {}", summaries_note(s), sending(s)).trim().to_string())
}

/// Each place that can write the summary, and where the text goes with it. `at` is the button
/// that opened it.
fn summaries_menu(s: &Ui, at: &'static str) -> El {
    let usable = |p: Summaries| s.demo || p.installed();
    let options: Vec<Summaries> = Summaries::ALL.into_iter().filter(|p| usable(*p)).collect();
    let mut menu = col()
        .key("summaries-menu")
        .role("menu")
        .label("Who writes the summary")
        .focus_group()
        .modal(true, |s: &mut Ui| s.menu = None)
        .w(290.0)
        .px(5.0)
        .py(5.0)
        .gap(1.0)
        .radius(12.0)
        .fill(P::raised())
        .border(1.0, P::line());
    for p in Summaries::ALL {
        let to = Destination::of_cloud(p, &s.config, p == Summaries::Local && s.llm_runs_elsewhere);
        let (name, current, on) = (summaries_name(p, &to), p == s.config.summaries, usable(p));
        let detail = if on { place_label(s, p, &to) } else { "Not installed".into() };
        let mark = el().size(16.0, 16.0).children(current.then(|| icon(&CHECK, 16.0).color(P::accent())));
        let mut item = row()
            .key(format!("summaries-{}", p.label().to_lowercase()))
            .w_full()
            .px(10.0)
            .py(7.0)
            .gap(10.0)
            .center_y()
            .radius(8.0)
            .role("menuitemradio")
            .label(format!("{name}, {detail}"))
            .checked(current)
            .child(mark)
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(1.0)
                    .child(text(name).font(sans(14.0, 500.0)).color(P::text()))
                    .child(text(detail).font(sans(12.5, 400.0)).color(P::secondary()).wrap().min_w(0.0).w_full()),
            );
        item = if let Some(n) = options.iter().position(|o| *o == p) {
            let near = |by: usize| format!("summaries-{}", options[(n + by) % options.len()].label().to_lowercase());
            let (next, before) = (near(1), near(options.len() - 1));
            item = if current { item.autofocus() } else { item };
            item.focusable(true)
                .focus_selected(current)
                .focus_highlight(P::line())
                .on_press(move |s: &mut Ui| s.pick_summaries(p))
                .on_key(move |_: &mut Ui, ev: &rune::KeyEvent, tx: &mut Tx| {
                    let tab = matches!(ev.key, rune::Key::Tab);
                    if tab {
                        tx.focus(if ev.mods.shift { before.clone() } else { next.clone() }, true);
                    }
                    tab
                })
        } else {
            item.disabled(true).opacity(0.45)
        };
        menu = menu.child(item);
    }
    menu.anchored(at, Side::Top, Align::Start, 6.0)
}

/// What is sent, to whom and when, for the question.
fn question_text(to: &Destination) -> El {
    let line = |t: String| text(t).font(sans(14.0, 400.0).lh(21.0)).color(P::secondary()).wrap().w_full();
    col()
        .w_full()
        .gap(10.0)
        .child(text(format!("Send your notes to {}?", to.name())).font(sans(17.0, 600.0)).color(P::text()).wrap().w_full())
        .child(line(format!(
            "To write summaries, review questions and answers, Hushnote sends the transcript, your notes, the summaries and what you ask to {}. The audio stays on this computer.",
            to.name()
        )))
        .children(to.proxy().map(|_| line("The proxy can read all of it, because the address of that computer starts with http and not https.".into())))
        .child(line("If you allow it, Hushnote won't ask again. It also sends them by itself when a recording ends, to write the summary.".into()))
}

/// The yes that also writes the summary, in the question and on the Summary view.
const ALLOW_AND_WRITE: &str = "Allow and write summary";

/// What the yes of `q` says.
fn allow_label(s: &Ui, q: &Question) -> &'static str {
    if s.will_write(q) { ALLOW_AND_WRITE } else { "Allow" }
}

/// The question before the first time something is sent, over the window.
fn send_question(s: &Ui, q: &Question) -> El {
    let (yes, no) = (|s: &mut Ui| s.answer_question(true), |s: &mut Ui| s.answer_question(false));
    let allow = allow_label(s, q);
    let buttons = row()
        .w_full()
        .pt(6.0)
        .gap(10.0)
        .child(el().grow(1.0))
        .child(answer_button("send-no", "Not now", no).autofocus())
        .child(answer_button("send-yes", allow, yes));
    let panel = col()
        .key("send-question")
        .role("dialog")
        .label(format!("Send your notes to {}?", q.to.name()))
        .modal(true, no)
        .w(460.0)
        .px(22.0)
        .py(22.0)
        .gap(10.0)
        .radius(14.0)
        .fill(P::raised())
        .border(1.0, P::line())
        .child(question_text(&q.to))
        .child(buttons);
    el().key("send-scrim").absolute(0.0, 0.0).w_full().h_full().center().fill(Color { a: 0.55, ..hex("#000000") }).child(panel)
}

/// The question before Clear deletes the saved questions, over the window.
fn clear_question() -> El {
    let (yes, no) = (|s: &mut Ui| s.answer_clear(true), |s: &mut Ui| s.answer_clear(false));
    let buttons = row()
        .w_full()
        .pt(6.0)
        .gap(10.0)
        .child(el().grow(1.0))
        .child(answer_button("clear-no", "Keep", no).autofocus())
        .child(plain_button("clear-yes", "Delete", yes)); // "Clear" goes away with the questions
    let panel = col()
        .key("clear-question")
        .role("dialog")
        .label("Delete the saved questions?")
        .modal(true, no)
        .w(460.0)
        .px(22.0)
        .py(22.0)
        .gap(10.0)
        .radius(14.0)
        .fill(P::raised())
        .border(1.0, P::line())
        .child(text("Delete the saved questions?").font(sans(17.0, 600.0)).color(P::text()).wrap().w_full())
        .child(
            text("The questions and answers in this session will be taken out of its notes.")
                .font(sans(14.0, 400.0).lh(21.0))
                .color(P::secondary())
                .wrap()
                .w_full(),
        )
        .child(buttons);
    el().key("clear-scrim").absolute(0.0, 0.0).w_full().h_full().center().fill(Color { a: 0.55, ..hex("#000000") }).child(panel)
}

/// The same question on the Summary view, when the recording ended and the summary waits for it.
fn waiting_question(s: &Ui, m: &Meeting) -> El {
    let (provider, to) = (s.config.summaries, s.destination());
    let allow = allow_label(s, &s.question_for(provider, to.clone(), Then::Summarize));
    let yes = {
        let to = to.clone();
        move |s: &mut Ui| {
            s.question = Some(s.question_for(provider, to.clone(), Then::Summarize));
            s.answer_question(true);
        }
    };
    let no = {
        let file = m.file.clone();
        move |s: &mut Ui| {
            s.waiting.remove(&file);
        }
    };
    // The footer says why it isn't saved.
    // Nor is it if the file was deleted or moved outside.
    let there = s.demo || m.file.exists(); // the pictures have no files
    let saved = if s.unsaved.contains(&m.file) || !there { "" } else { "The transcript is saved. " };
    col()
        .key("waiting-question")
        .w_full()
        .gap(10.0)
        .child(text(format!("{saved}The summary is waiting for your answer.")).font(sans(14.0, 400.0)).color(P::secondary()).wrap())
        .child(question_text(&to))
        .child(
            row()
                .pt(6.0)
                .gap(10.0)
                .center_y()
                .child(plain_button("waiting-yes", allow, yes))
                .child(plain_button("waiting-no", "Not now", no))
                .child(summaries_chip(s)),
        )
}

fn llm_row(s: &Ui) -> El {
    let switch = menu_chip(s, "setup-llm-switch", "Switch".into());
    let provider = s.config.summaries;
    if provider != Summaries::Local {
        let (detail, right) = if s.summaries_ready() {
            (format!("{} {}", summaries_note(s), sending(s)), ready())
        } else {
            (provider.install_hint().to_string(), chip_button("setup-llm-check", "Check again".into(), false, |_: &mut Ui| {}))
        };
        return setup_row("setup-llm-row", format!("Summaries · {}", provider.label()), detail, row().gap(6.0).center_y().child(right).child(switch));
    }
    let model = s.config.llm_model.clone();
    let size = if model == ollama::DEFAULT_MODEL { " · 2.5 GB" } else { "" };
    let detail = llm_setup_detail(s);
    let right = match (&s.llm_state, &s.download) {
        (_, Some(d)) if d.what == Fetch::Llm => download_progress(d, 140.0),
        (Some(ollama::State::Ready), _) => ready(),
        (Some(ollama::State::Missing), _) => action_button("setup-llm", &format!("Download{size}"), el(), |s: &mut Ui| s.download_llm()),
        (Some(ollama::State::NotRunning), _) => chip_button("setup-llm-check", "Check again".into(), false, |s: &mut Ui| s.check_llm()),
        (None, _) => el(),
    };
    setup_row("setup-llm-row", format!("Summaries · {}", ollama_name(&model)), detail, row().gap(6.0).center_y().child(right).child(switch))
}

/// The sentence under "Summaries · …" on Home.
fn llm_setup_detail(s: &Ui) -> String {
    let to = s.destination();
    match (&s.llm_state, &s.download) {
        (_, Some(d)) if d.what == Fetch::Llm => "Downloading through Ollama.".to_string(),
        (Some(ollama::State::Ready), _) if to.is_here() => "Writes the summary on this computer.".to_string(),
        (Some(ollama::State::Ready), _) => sending(s),
        (Some(ollama::State::Missing), _) if to.is_here() => {
            "Writes the summary on this computer, through Ollama. Or switch to Claude, Codex or OpenCode.".to_string()
        }
        (Some(ollama::State::Missing), _) if to.is_other_computer() => {
            format!("{} doesn't have this model yet. {}", to.computer(), sending(s))
        }
        (Some(ollama::State::Missing), _) => sending(s),
        (Some(ollama::State::NotRunning), _) if to.is_other_computer() => {
            format!("{} doesn't answer. Its address is llm_url in the settings file. Or switch to Claude, Codex or OpenCode.", to.name())
        }
        (Some(ollama::State::NotRunning), _) => {
            "Needs Ollama: sudo pacman -S ollama && sudo systemctl enable --now ollama. Or switch to Claude, Codex or OpenCode.".to_string()
        }
        (None, _) if to.is_other_computer() => format!("Checking {}…", to.name()),
        (None, _) => "Checking Ollama…".to_string(),
    }
}

/// `qwen3:4b-instruct-2507-q4_K_M` → `qwen3:4b-instruct-2507`, for display.
fn ollama_name(model: &str) -> &str {
    model.strip_suffix("-q4_K_M").unwrap_or(model)
}

fn meter(label: &str, bars: &[Live<Color>]) -> El {
    let mut b = row().gap(2.0).center_y();
    for (i, bar) in bars.iter().enumerate() {
        b = b.child(el().key(format!("{}-{i}", label.to_lowercase())).size(3.0, 13.0).radius(1.0).fill(P::meter_off()).live_fill(bar));
    }
    row().gap(9.0).center_y().child(text(label.to_string()).font(sans(13.5, 400.0)).color(P::secondary())).child(b)
}

fn footer(s: &Ui, m: Option<&Meeting>) -> El {
    let shown = s.footer_message();
    let left = match &shown {
        Some((msg, warn)) => row()
            .gap(8.0)
            .center_y()
            .min_w(0.0)
            .shrink()
            .child(dot(if *warn { P::warn() } else { P::secondary() }))
            .child(text(msg.clone()).font(sans(13.0, 400.0)).color(if *warn { P::warn() } else { P::secondary() }).truncate().min_w(0.0)),
        None => row().child(text(tilde(&s.config.notes_dir)).font(mono(12.5)).color(P::secondary())),
    };
    let right = match m {
        // What closing again does, and where the copy is, needs the whole line in a small window.
        _ if shown.as_ref().is_some_and(|(msg, _)| says_close(msg)) => row(),
        Some(m) if s.is_live(m) => row().key("meters").gap(22.0).center_y().child(meter("You", &s.meters.me)).child(meter("Them", &s.meters.them)),
        Some(m) if s.view == View::Summary && !m.summary.trim().is_empty() => {
            let mut r = row().gap(22.0);
            if !m.summary_by.is_empty() {
                r = r.child(text(format!("Summary by {}", m.summary_by)).font(sans(13.5, 400.0)).color(P::secondary()));
            }
            r.child(text(minutes(m.duration_ms)).font(sans(13.5, 400.0)).color(P::secondary()))
        }
        Some(m) if s.view == View::Ask => row().child(text(format!("{} questions", m.questions.len())).font(sans(13.5, 400.0)).color(P::secondary())),
        Some(m) if s.view == View::Review => row().child(text(format!("{} questions", m.review.len())).font(sans(13.5, 400.0)).color(P::secondary())),
        Some(m) => row().child(text(format!("{} lines · {}", m.lines.len(), minutes(m.duration_ms))).font(sans(13.5, 400.0)).color(P::secondary())),
        None => row(),
    };
    row().key("footer").w_full().h(46.0).px(24.0).gap(16.0).center_y().child(left).child(el().grow(1.0)).child(right)
}

// ---- Recording capsule (overlay) --------------------------------------------------------------

#[derive(Clone, Default, PartialEq)]
pub struct Capsule {
    time: String,
    /// The microphone seems muted, said before the last phrase.
    muted: bool,
    last: String,
}

const CAPSULE_SIZE: (f32, f32) = (400.0, 52.0);

fn capsule_view(c: &Capsule, _: &mut Cx<Capsule>) -> El {
    let line = || el().w(1.0).h(14.0).fill(P::line());
    el().w_full().h_full().center().child(
        row()
            .key("capsule")
            .h(38.0)
            .max_w(CAPSULE_SIZE.0 - 8.0)
            .px(14.0)
            .gap(11.0)
            .center_y()
            .radius(12.0)
            .fill(P::raised())
            .border(1.0, P::line())
            .child(dot(P::rec()).size(9.0, 9.0).radius(4.5))
            .child(text(c.time.clone()).font(mono(13.5)).color(P::text()))
            .child(line())
            .children(c.muted.then(|| text("Mic seems muted").font(sans(13.5, 400.0)).color(P::warn())))
            .children(c.muted.then(line))
            .child(text(c.last.clone()).font(sans(13.5, 400.0)).color(P::secondary()).truncate().shrink().min_w(0.0)),
    )
}

fn capsule_spec() -> OverlaySpec<Capsule> {
    OverlaySpec {
        name: "hushnote-capsule",
        size: CAPSULE_SIZE,
        edge: ScreenEdge::Top,
        margin: 10.0,
        align: Align::Center,
        inset: 0.0,
        interactive: false,
        view: capsule_view,
    }
}

fn capsule_demo() -> Capsule {
    Capsule { time: "12:41".into(), muted: false, last: "Yes, I'll send a draft on Wednesday".into() }
}

/// Draws the capsule alone (for `--snap`; the real one is an overlay of the main app). With
/// `--scene muted`, as it is while the microphone seems muted.
pub fn run_capsule(args: Vec<String>) {
    let scenes: &[(&str, fn(&mut Capsule))] = &[("muted", |c| c.muted = true)];
    let spec = AppSpec { fonts: FONTS, families: FAMILIES, scenes, ..AppSpec::new("Hushnote capsule", CAPSULE_SIZE, capsule_demo, capsule_view) };
    App::new(spec).args(args).run();
}

// ---- Scenes for headless screenshots -----------------------------------------------------------

fn demo_meetings() -> Vec<Meeting> {
    let line = |speaker, m: u64, s: u64, t: &str| Line { speaker, t_ms: (m * 60 + s) * 1000, text: t.into() };
    let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("Documents").join("Hushnote");
    let meeting = |file: &str, title: &str, date: &str, mins: u64| Meeting {
        file: dir.join(file),
        title: title.into(),
        date: date.into(),
        duration_ms: mins * 60_000,
        ..Default::default()
    };
    let mut sync = meeting("2026-11-17-product-sync.md", "Weekly product sync", "2026-11-17 10:00", 47);
    sync.notes = "Beta: Friday\nPricing page still needs copy, ask Dani about the sign-up bug".into();
    sync.lines = vec![
        line(Speaker::Them, 12, 8, "Onboarding is basically done. We just need to fix the sign-up bug."),
        line(Speaker::Me, 12, 19, "Good. Can we still ship the beta on Friday?"),
        line(Speaker::Them, 12, 27, "I think so, if Dani can look at it tomorrow morning."),
        line(Speaker::Me, 12, 38, "Okay, then Friday it is. Maya, can you own the pricing copy?"),
        line(Speaker::Them, 12, 41, "Yes, I'll send a draft on Wednesday"),
    ];
    sync.summary = "## Key points\n- Onboarding is done except for the sign-up bug.\n- The pricing page still has no copy.\n\n\
                    ## Decisions\n- The beta ships on `Friday`.\n- Maya owns the pricing page copy.\n- Acme gets a live demo on Monday, not a recording.\n\n\
                    ## Action items\n- [ ] Dani fixes the sign-up bug · Thu\n- [ ] Maya sends the pricing copy · Wed\n- [x] Prepare the Acme demo · Mon\n\n\
                    ## Open questions\n- Does the free tier need a usage cap before launch?\n- Who runs the support inbox during the first week?"
        .into();
    sync.summary_by = "Qwen3 4B".into();
    vec![
        sync,
        meeting("2026-11-16-acme-kickoff.md", "Acme kickoff call", "2026-11-16 15:00", 32),
        meeting("2026-11-14-design-review.md", "Design review", "2026-11-14 11:30", 58),
        meeting("2026-11-13-maya.md", "1:1 with Maya", "2026-11-13 09:30", 25),
        meeting("2026-11-12-hiring.md", "Hiring debrief", "2026-11-12 17:00", 41),
        meeting("2026-11-10-quarterly.md", "Quarterly planning", "2026-11-10 10:00", 84),
    ]
}

/// Sample classes for the class-mode scenes: three of Calculus I and two of Biology 101.
fn demo_classes() -> Vec<Meeting> {
    let dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("Documents").join("Hushnote");
    let class = |file: &str, title: &str, subject: &str, date: &str, mins: u64| Meeting {
        file: dir.join(file),
        title: title.into(),
        mode: Mode::Class,
        subject: subject.into(),
        date: date.into(),
        duration_ms: mins * 60_000,
        summary_by: "Qwen3 4B".into(),
        ..Default::default()
    };
    let card = |q: &str, a: &str| Card { question: q.into(), answer: a.into() };
    let turn = |q: &str, a: &str, scope: &str| Turn { question: q.into(), answer: a.into(), scope: scope.into() };

    let mut limits = class("2026-11-18-limits-and-continuity.md", "Limits and continuity", "Calculus I", "2026-11-18 09:00", 52);
    limits.notes = "Midterm covers chapters 1-3\nOffice hours Wednesday 3pm".into();
    limits.summary = "## Topics covered\n- Limits of a function at a point and at infinity.\n- One-sided limits and when a limit exists.\n- Continuity and the three types of discontinuity.\n\n\
        ## Key concepts and definitions\n- **Limit**: the value `f(x)` approaches as `x` gets close to `a`.\n- **Continuous at a**: the limit exists, `f(a)` exists and they are equal.\n- **Removable discontinuity**: the limit exists but differs from `f(a)`.\n\n\
        ## Formulas or examples\n- `lim x->0 sin(x)/x = 1`\n- `lim x->2 (x^2 - 4)/(x - 2) = 4`, after factoring the numerator.\n- Squeeze theorem: if `g(x) <= f(x) <= h(x)` and both bounds share a limit, so does `f`.\n\n\
        ## Tasks and due dates\n- [ ] Problem set 3, exercises 1-12 · Fri\n- [ ] Read section 2.5 on continuity · Wed\n- [x] Sign up for the midterm review session"
        .into();
    limits.review = vec![
        card("What three conditions make f continuous at a?", "The limit of f(x) as x -> a exists, f(a) is defined, and the two are equal."),
        card("What is lim x->0 sin(x)/x?", "1. It is proved with the squeeze theorem."),
        card("When does a two-sided limit exist?", "When both one-sided limits exist and are equal."),
        card("What is a removable discontinuity?", "A point where the limit exists but is not equal to f(a), or f(a) is undefined."),
        card("State the squeeze theorem.", "If g(x) <= f(x) <= h(x) near a and g and h tend to L, then f tends to L."),
        card("Evaluate lim x->2 (x^2 - 4)/(x - 2).", "Factor to (x + 2)(x - 2)/(x - 2) = x + 2, so the limit is 4."),
        card("Name the three types of discontinuity.", "Removable, jump and infinite."),
    ];
    limits.questions = vec![
        turn(
            "Why is sin(x)/x not defined at 0 but still has a limit?",
            "The function is undefined at `x = 0` because the denominator is zero, but a limit only looks at values near the point. As `x` gets close to 0 from either side, `sin(x)/x` gets close to 1, so the limit exists and the discontinuity is removable.",
            "",
        ),
        turn(
            "What did the professor say about the midterm?",
            "The midterm covers chapters 1 to 3. Office hours are on Wednesday at 3pm, and problem set 3 is due on Friday.",
            "",
        ),
    ];
    limits.lines = vec![Line { speaker: Speaker::Them, t_ms: 61_000, text: "Today we start with limits, and then we talk about continuity.".into() }];

    let mut derivs = class("2026-11-20-derivatives.md", "Derivatives and the power rule", "Calculus I", "2026-11-20 09:00", 55);
    derivs.summary = "## Topics covered\n- The derivative as a limit of difference quotients.\n- Power, sum and constant multiple rules.\n- Tangent lines.\n\n\
        ## Key concepts and definitions\n- **Derivative**: the instantaneous rate of change, or the slope of the tangent line.\n- **Differentiable** implies continuous, but not the other way around.\n\n\
        ## Formulas or examples\n- `f'(x) = lim h->0 (f(x+h) - f(x))/h`\n- `d/dx x^n = n x^(n-1)`\n- `d/dx (3x^4 - 2x) = 12x^3 - 2`\n\n\
        ## Tasks and due dates\n- [ ] Problem set 4, exercises 1-10 · Fri\n- [ ] Quiz on limits · Tue"
        .into();
    derivs.review = vec![
        card("Define the derivative using a limit.", "f'(x) = lim h->0 (f(x+h) - f(x))/h"),
        card("What is the power rule?", "d/dx x^n = n x^(n-1)"),
    ];

    let mut chain = class("2026-11-21-the-chain-rule.md", "The chain rule", "Calculus I", "2026-11-21 14:00", 48);
    chain.summary = "## Topics covered\n- Differentiating composite functions.\n- Product and quotient rules, with examples.\n\n\
        ## Key concepts and definitions\n- **Composite function**: a function applied to the result of another, `f(g(x))`.\n\n\
        ## Formulas or examples\n- `d/dx f(g(x)) = f'(g(x)) * g'(x)`\n- `d/dx sin(x^2) = 2x cos(x^2)`\n\n\
        ## Tasks and due dates\n- [ ] Practice exam, chain rule section · Mon"
        .into();

    let mut bio = class("2026-11-19-cell-respiration.md", "Cellular respiration", "Biology 101", "2026-11-19 11:00", 50);
    bio.summary = "## Topics covered\n- Glycolysis, the Krebs cycle and the electron transport chain.\n\n\
        ## Key concepts and definitions\n- **ATP**: the cell's energy currency.\n\n\
        ## Formulas or examples\n- `C6H12O6 + 6 O2 -> 6 CO2 + 6 H2O + ATP`\n\n\
        ## Tasks and due dates\n- [ ] Lab report 2 · Thu"
        .into();
    let mut photo = class("2026-11-12-photosynthesis.md", "Photosynthesis", "biology 101", "2026-11-12 11:00", 46);
    photo.summary = "## Topics covered\n- Light reactions and the Calvin cycle.\n\n\
        ## Key concepts and definitions\n- **Chlorophyll**: the pigment that absorbs light in the chloroplast.\n\n\
        ## Formulas or examples\n- `6 CO2 + 6 H2O + light -> C6H12O6 + 6 O2`\n\n\
        ## Tasks and due dates\n- [x] Lab report 1"
        .into();
    vec![limits, derivs, chain, bio, photo]
}

fn scene_demo(s: &mut Ui) {
    s.demo = true;
    s.speech_ready_override = Some(true);
    s.llm_state = Some(ollama::State::Ready);
    s.config = Config { language: "en".into(), speech_model: models::PARAKEET_EN.path(), ..Config::default() };
    s.config.notes_dir = dirs::home_dir().unwrap_or_default().join("Documents").join("Hushnote");
    s.meetings = demo_meetings();
    s.selected = Some(0);
    s.notes = TextEdit::new(s.meetings[0].notes.clone());
    s.subject = TextEdit::new(s.meetings[0].subject.clone());
    s.view = View::Summary;
    s.status = None;
    s.kept.clear();
    s.unseen.insert(s.meetings[2].file.clone());
    s.warned.insert(s.meetings[4].file.clone());
}

/// A class whose title and subject are both longer than the header.
fn scene_long_title(s: &mut Ui) {
    scene_class(s);
    let m = &mut s.meetings[s.selected.unwrap_or(0)];
    m.title = "Limits, continuity and the squeeze theorem, with worked examples for the midterm".into();
    m.subject = "Calculus I for engineers, Tuesday and Thursday group".into();
    s.subject = TextEdit::new(m.subject.clone());
}

fn scene_recording_long_title(s: &mut Ui) {
    scene_recording(s);
    s.meetings[0].title = "Weekly product sync with design, support and the Acme team about the beta".into();
}

/// A search across the demo meetings and classes, with its results in the sidebar.
fn scene_search(s: &mut Ui) {
    scene_demo(s);
    s.meetings.extend(demo_classes());
    let mut search = Search::new("limit");
    search.needle = search::needle("limit");
    let mut docs: Vec<&Meeting> = s.meetings.iter().collect();
    docs.sort_by(|a, b| b.date.cmp(&a.date));
    let docs: Vec<search::Doc> = docs.into_iter().map(search::Doc::from).collect();
    search.hits = search::search(&docs, "limit", || false).unwrap_or_default();
    s.search = Some(search);
}

fn scene_transcript(s: &mut Ui) {
    scene_demo(s);
    s.view = View::Transcript;
}

/// A session whose recording ended before every phrase was transcribed.
fn scene_transcript_incomplete(s: &mut Ui) {
    scene_transcript(s);
    s.meetings[0].incomplete = true;
}

fn scene_recording(s: &mut Ui) {
    scene_demo(s);
    s.view = View::Transcript;
    let m = &mut s.meetings[0];
    m.summary.clear();
    m.duration_ms = 0;
    s.rec = Rec::Live { handle: None, t0: -761.0, offset_ms: 0, file: m.file.clone() };
    s.notes.focused = true;
    set_meter(&s.meters.me, 0.45);
    set_meter(&s.meters.them, 0.85);
}

fn scene_recording_muted(s: &mut Ui) {
    scene_recording(s);
    s.muted = true;
    set_meter(&s.meters.me, 0.0);
}

/// Muted since the start: nobody has said anything yet.
fn scene_recording_muted_empty(s: &mut Ui) {
    scene_recording_muted(s);
    s.meetings[0].lines.clear();
    set_meter(&s.meters.them, 0.0);
}

/// The first Calculus I class of the demo data, open on its summary.
fn scene_class(s: &mut Ui) {
    scene_demo(s);
    s.meetings.extend(demo_classes());
    let i = s.meetings.iter().position(|m| m.title == "Limits and continuity").unwrap_or(0);
    s.selected = Some(i);
    s.notes = TextEdit::new(s.meetings[i].notes.clone());
    s.subject = TextEdit::new(s.meetings[i].subject.clone());
    s.new_mode = Mode::Class;
    s.view = View::Summary;
}

fn scene_review(s: &mut Ui) {
    scene_class(s);
    s.view = View::Review;
    s.card = 2;
    s.revealed = false;
}

fn scene_review_revealed(s: &mut Ui) {
    scene_review(s);
    s.revealed = true;
}

fn scene_ask(s: &mut Ui) {
    scene_class(s);
    s.view = View::Ask;
}

/// Clear asked to delete the saved questions of the Ask view.
fn scene_ask_clear(s: &mut Ui) {
    scene_ask(s);
    s.clear_questions();
}

/// The notebooks sidebar: Calculus I open with a class selected, Biology 101 closed, Meetings open.
fn scene_notebooks(s: &mut Ui) {
    scene_class(s);
    s.closed.insert(store::subject_key("Biology 101"));
}

/// Home with the notebooks grid: the demo meetings and classes, nothing open.
fn scene_home(s: &mut Ui) {
    scene_demo(s);
    s.meetings.extend(demo_classes());
    s.selected = None;
}

/// The cover of Calculus I.
fn scene_notebook(s: &mut Ui) {
    scene_home(s);
    s.new_mode = Mode::Class;
    s.notebook = Some(store::subject_key("Calculus I"));
}

/// "Review all" on the cover of Calculus I, on its fourth card with the answer hidden.
fn scene_notebook_review(s: &mut Ui) {
    scene_notebook(s);
    s.nb_review = true;
    s.card = 3;
}

/// First run: nothing downloaded yet, the speech model on its way.
fn scene_setup(s: &mut Ui) {
    scene_empty(s);
    s.speech_ready_override = Some(false);
    s.llm_state = Some(ollama::State::Missing);
    s.download = Some(Download { what: Fetch::Speech, have: 312_000_000, total: models::PARAKEET_V3.bytes, cancel: Arc::new(AtomicBool::new(false)) });
}

/// First run with the system in English, before downloading anything.
fn scene_setup_language(s: &mut Ui) {
    scene_setup(s);
    s.download = None;
    s.cycle_language();
    s.status = None;
}

/// Newer than any version built, so the update scenes keep offering it.
const SCENE_NEWER: &str = "99.0.0";

fn scene_newer() -> Version {
    Version::parse(SCENE_NEWER).expect(SCENE_NEWER)
}

/// A newer release is known: the notice in the sidebar and the Updates row on Home.
fn scene_update(s: &mut Ui) {
    scene_home(s);
    s.updates.state = update::State { checked_at: 1, available: Some(SCENE_NEWER.into()), dismissed: None };
    s.updates.target = Ok(PathBuf::from("/home/me/.local/bin/hushnote"));
}

fn scene_damaged_config(s: &mut Ui) {
    scene_empty(s);
    s.config_problem = Some("trailing comma at line 5 column 1".into());
}

fn scene_updating(s: &mut Ui) {
    scene_update(s);
    s.updates.phase = Upgrade::Downloading { version: scene_newer(), have: 9_300_000, total: 17_700_000 };
}

fn scene_updated(s: &mut Ui) {
    scene_update(s);
    s.updates.phase = Upgrade::Ready(scene_newer());
}

fn scene_update_failed(s: &mut Ui) {
    scene_update(s);
    s.updates.phase = Upgrade::Failed(scene_newer(), "The update didn't match its checksum, so it was not installed.".into());
}

fn scene_update_busy(s: &mut Ui) {
    scene_update(s);
    scene_recording(s);
}

fn scene_update_manual(s: &mut Ui) {
    scene_update(s);
    s.updates.target = Err("this is a development build".into());
    s.updates.note = Some(("You're up to date.".into(), false));
}

/// A server on another computer, with a long name.
const DEMO_HOST: &str = "http://meeting-notes-gpu-server.engineering.example.com:11434/v1";

/// The menu of places that write the summary, over the transcript.
fn scene_summaries_menu(s: &mut Ui) {
    scene_transcript(s);
    s.menu = Some("summaries");
}

fn scene_summaries_menu_host(s: &mut Ui) {
    scene_summaries_menu(s);
    s.config.llm_url = DEMO_HOST.into();
}

/// Claude was picked in the menu and nothing has been sent there yet.
fn scene_send_question(s: &mut Ui) {
    scene_transcript(s);
    s.pick_summaries(Summaries::Claude);
}

/// The model of OpenCode belongs to another provider.
fn scene_send_question_provider(s: &mut Ui) {
    scene_transcript(s);
    s.config.summary_cli_model = "anthropic/some-model".into();
    s.pick_summaries(Summaries::OpenCode);
}

fn scene_send_question_host(s: &mut Ui) {
    scene_demo(s);
    s.config.llm_url = DEMO_HOST.into();
    s.summarize();
}

/// The recording ended with a service that isn't accepted yet: the summary waits.
fn scene_summary_waiting(s: &mut Ui) {
    scene_demo(s);
    s.config.summaries = Summaries::Claude;
    s.meetings[0].summary.clear();
    s.waiting.insert(s.meetings[0].file.clone());
}

fn scene_summary_waiting_host(s: &mut Ui) {
    scene_summary_waiting(s);
    s.config.summaries = Summaries::Local;
    s.config.llm_url = DEMO_HOST.into();
}

/// Another service picked in the menu while the summary waits: a yes also writes it.
fn scene_send_question_waiting(s: &mut Ui) {
    scene_summary_waiting(s);
    s.pick_summaries(Summaries::Codex);
}

/// The summary waits, and the session couldn't be saved.
fn scene_summary_waiting_unsaved(s: &mut Ui) {
    scene_summary_waiting(s);
    s.unsaved.insert(s.meetings[0].file.clone());
    s.status = Some((format!("{SAVE_FAILED}: No space left on device (os error 28)"), true));
}

/// The summary waits while another one is being written: a yes only accepts the service.
fn scene_summary_waiting_writing(s: &mut Ui) {
    scene_summary_waiting(s);
    s.summarizing = Some(s.meetings[1].file.clone());
}

/// A summary halfway, over the one there was.
fn scene_summary_writing(s: &mut Ui) {
    scene_demo(s);
    s.summarizing = Some(s.meetings[0].file.clone());
    let half = s.meetings[0].summary.len() / 2;
    s.summary_draft = s.meetings[0].summary.chars().take(half).collect();
}

fn scene_summary_canceling(s: &mut Ui) {
    scene_summary_writing(s);
    s.summary_job.cancel();
}

/// The first summary didn't work.
fn scene_summary_failed(s: &mut Ui) {
    scene_no_summary_cloud(s);
    let why = "Claude couldn't write the summary: it said nothing for 10 minutes. Try again later.";
    s.failure = Some((s.meetings[0].file.clone(), View::Summary, why.into()));
    s.warn(why);
}

/// Rewriting it didn't, and the old one is there.
fn scene_summary_rewrite_failed(s: &mut Ui) {
    let summary = demo_meetings().swap_remove(0).summary;
    scene_summary_failed(s);
    s.meetings[0].summary = summary;
}

fn scene_asking(s: &mut Ui) {
    scene_ask(s);
    let file = s.current().map(|m| m.file.clone()).unwrap_or_default();
    s.asking = Some(Asking { file, question: "What does continuity mean?".into(), scope: String::new(), partial: String::new() });
}

fn scene_reviewing(s: &mut Ui) {
    scene_class(s);
    s.reviewing = s.current().map(|m| m.file.clone());
}

/// No summary yet, with each kind of destination.
fn scene_no_summary(s: &mut Ui) {
    scene_demo(s);
    s.meetings[0].summary.clear();
}

fn scene_no_summary_cloud(s: &mut Ui) {
    scene_no_summary(s);
    s.config.summaries = Summaries::Claude;
    s.config.accepted_destinations = vec!["claude".into()];
}

fn scene_no_summary_host(s: &mut Ui) {
    scene_no_summary(s);
    s.config.llm_url = DEMO_HOST.into();
}

fn scene_home_cloud(s: &mut Ui) {
    scene_home(s);
    s.config.summaries = Summaries::Claude;
    s.config.accepted_destinations = vec!["claude".into()];
}

/// Nothing accepted yet, and the other computer doesn't answer.
fn scene_home_host(s: &mut Ui) {
    scene_home(s);
    s.config.llm_url = DEMO_HOST.into();
    s.llm_state = Some(ollama::State::NotRunning);
}

fn scene_empty(s: &mut Ui) {
    s.demo = true;
    s.config = Config::default();
    s.config.notes_dir = dirs::home_dir().unwrap_or_default().join("Documents").join("Hushnote");
    s.speech_ready_override = Some(true);
    s.llm_state = Some(ollama::State::Ready);
    s.meetings.clear();
    s.selected = None;
    s.status = None;
    s.kept.clear();
}

/// Two copies that couldn't be saved in the notes folder, and a close that waits because of one.
fn scene_kept(s: &mut Ui) {
    scene_transcript(s);
    s.kept = ["Budget review", "Limits and continuity, with the exercises of the second chapter"].map(|name| store::Kept { file: PathBuf::new(), name: name.into() }).into();
    s.status = Some((format!("{CLOSE_KEPT}~/.local/share/hushnote/unsaved. Close again to quit."), true));
}

/// Adding them with the notes folder missing, and an update out: the most the sidebar holds. The
/// close waits with phrases still to transcribe.
fn scene_kept_no_folder(s: &mut Ui) {
    scene_update(s);
    s.kept = vec![store::Kept { file: PathBuf::new(), name: "Budget review".into() }];
    s.status = Some((format!("{CLOSE_KEPT_PART}~/.local/share/hushnote/unsaved"), true));
    s.kept_problem = Some("There is no folder at ~/Documents/Hushnote. Put it back, or change notes_dir in the settings file and open Hushnote again.".into());
}

/// Each screen by name, for pictures and tests. The `-proxy` ones are the `-host` ones with a proxy,
/// which `scripts/verify.sh scenes` puts in the environment.
const SCENES: &[(&str, fn(&mut Ui))] = &[
    ("demo", scene_demo),
    ("summary", scene_demo),
    ("transcript", scene_transcript),
    ("transcript-incomplete", scene_transcript_incomplete),
    ("recording", scene_recording),
    ("recording-muted", scene_recording_muted),
    ("recording-muted-empty", scene_recording_muted_empty),
    ("recording-long-title", scene_recording_long_title),
    ("long-title", scene_long_title),
    ("home", scene_home),
    ("class", scene_class),
    ("review", scene_review),
    ("review-revealed", scene_review_revealed),
    ("ask", scene_ask),
    ("ask-clear", scene_ask_clear),
    ("notebooks", scene_notebooks),
    ("notebook", scene_notebook),
    ("notebook-review", scene_notebook_review),
    ("empty", scene_empty),
    ("search", scene_search),
    ("setup", scene_setup),
    ("setup-language", scene_setup_language),
    ("damaged-config", scene_damaged_config),
    ("kept", scene_kept),
    ("kept-no-folder", scene_kept_no_folder),
    ("summaries-menu", scene_summaries_menu),
    ("summaries-menu-host", scene_summaries_menu_host),
    ("summaries-menu-proxy", scene_summaries_menu_host),
    ("summary-writing", scene_summary_writing),
    ("summary-canceling", scene_summary_canceling),
    ("summary-failed", scene_summary_failed),
    ("summary-rewrite-failed", scene_summary_rewrite_failed),
    ("asking", scene_asking),
    ("reviewing", scene_reviewing),
    ("send-question", scene_send_question),
    ("send-question-provider", scene_send_question_provider),
    ("send-question-host", scene_send_question_host),
    ("send-question-proxy", scene_send_question_host),
    ("summary-waiting", scene_summary_waiting),
    ("summary-waiting-host", scene_summary_waiting_host),
    ("summary-waiting-proxy", scene_summary_waiting_host),
    ("summary-waiting-unsaved", scene_summary_waiting_unsaved),
    ("summary-waiting-writing", scene_summary_waiting_writing),
    ("send-question-waiting", scene_send_question_waiting),
    ("no-summary", scene_no_summary),
    ("no-summary-cloud", scene_no_summary_cloud),
    ("no-summary-host", scene_no_summary_host),
    ("home-cloud", scene_home_cloud),
    ("home-host", scene_home_host),
    ("home-proxy", scene_home_host),
    ("update", scene_update),
    ("updating", scene_updating),
    ("updated", scene_updated),
    ("update-failed", scene_update_failed),
    ("update-busy", scene_update_busy),
    ("update-manual", scene_update_manual),
];

/// Whether the window has the keyboard.
static FOCUSED: AtomicBool = AtomicBool::new(false);

fn on_focus(s: &mut Ui, focused: bool, _: &mut Tx) {
    FOCUSED.store(focused, Ordering::Relaxed);
    s.place_capsule(focused);
}

/// Shows the window on the workspace the person is on. Compositors that accept the launcher's
/// `token` focus it where it is; the others only mark it urgent, so then it is closed and opened
/// again, which always lands in front.
fn bring_forward(app: &AppHandle<Ui>, token: String) {
    if !token.is_empty() {
        app.activate(token);
    }
    for _ in 0..20 {
        if FOCUSED.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    app.hide();
    std::thread::sleep(Duration::from_millis(50)); // asked together, a hide and an open are just an open
    app.open();
}

/// Said on the desktop, because a launch from the launcher has no terminal.
fn open_but_not_answering() {
    eprintln!("hushnote: it is already open and is not answering yet; waiting for it.");
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=Hushnote", "Hushnote is already open", "It is not answering yet."])
        .spawn();
}

pub fn run(args: Vec<String>) -> std::process::ExitCode {
    // Pictures and scripts have no window to go back to, and run with Hushnote open.
    let first = if rune::is_headless() {
        None
    } else {
        let name = instance::name(&dirs::home_dir().unwrap_or_default(), &crate::config::config_path());
        let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
        match instance::claim(&name, &token, Duration::from_secs(5), Duration::from_secs(20), open_but_not_answering) {
            Launch::First(listener) => listener,
            Launch::Handed => return std::process::ExitCode::SUCCESS,
            Launch::Stuck => {
                eprintln!("hushnote: the open one never answered. End it and try again.");
                return std::process::ExitCode::FAILURE;
            }
        }
    };
    let spec = AppSpec {
        min_size: Some((860.0, 560.0)),
        fonts: FONTS,
        families: FAMILIES,
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: SCENES,
        ..AppSpec::new("Hushnote", (1280.0, 840.0), || Ui::new(None), view)
    };
    let mut app = App::new(spec).on_focus(on_focus).on_close(on_close).on_quit(on_quit).keep_running();
    let capsule = app.overlay(capsule_spec(), capsule_demo());
    let handle = app.handle();
    if let Some(listener) = first {
        let app = handle.clone();
        instance::serve(listener, move |token, answer| {
            // Answered from the window's thread: a stuck window must not look like a good launch.
            app.update_if(move |s, _| {
                answer();
                s.reopened()
            });
            bring_forward(&app, token);
        });
    }
    // With Rune's flags (a screenshot, a script) there is nothing to save: the signals end the
    // process as usual.
    if args.is_empty() {
        // Asked of the app, not through `poll`: that doesn't run while the window is hidden.
        let app = handle.clone();
        crate::shutdown::watch(move || app.quit(), QUIT_WAIT + Duration::from_secs(5));
    }
    app.init(move || Ui { app: Some(handle), ..Ui::new(Some(capsule)) }).args(args).run();
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_splits_into_markdown_and_tasks_with_due_days() {
        let p = pieces("## Decisions\n- Ship it.\n\n## Action items\n- [ ] Dani fixes the bug · Thu\n- [x] Prepare the demo\n\n## Open questions\n- Cap?");
        assert_eq!(p.len(), 4);
        assert!(matches!(&p[0], Piece::Md(s) if s.contains("## Action items")));
        assert!(matches!(&p[1], Piece::Task { line: 4, done: false, text, due: Some(d) } if text == "Dani fixes the bug" && d == "Thu"));
        assert!(matches!(&p[2], Piece::Task { done: true, due: None, .. }));
        assert!(matches!(&p[3], Piece::Md(s) if s.contains("Open questions")));
    }

    #[test]
    fn restart_waits_for_sessions_whose_save_failed() {
        let dir = std::env::temp_dir().join(format!("hushnote-test-unsaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        let mut ui = Ui::new(None);
        ui.meetings = vec![Meeting::new(&dir, Mode::Meeting)];
        ui.meetings[0].file = blocker.join("a.md");
        ui.meetings[0].title = "Edited".into();
        ui.selected = None; // Home: nothing selected, so a plain save of "the open one" skips it
        ui.save(0);
        assert!(ui.unsaved.contains(&blocker.join("a.md")));
        ui.updates.phase = Upgrade::Ready(Version::current());
        ui.updates.target = Ok(dir.join("missing").join("hushnote"));
        ui.relaunch();
        assert!(ui.status.as_ref().is_some_and(|s| s.1), "the error is shown");
        assert!(!ui.unsaved.is_empty(), "refused to restart with edits that are not on disk");
        // Once the disk works again, the retry saves it and the restart goes on (here `exec` fails
        // on the missing binary, which leaves the app running).
        std::fs::remove_file(&blocker).unwrap();
        ui.relaunch();
        assert!(ui.unsaved.is_empty());
        assert!(std::fs::read_to_string(blocker.join("a.md")).unwrap().contains("Edited"));
        assert!(ui.status.as_ref().unwrap().0.contains("Could not start the new version"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_that_could_not_be_read_are_not_written_nor_trusted() {
        let mut ui = Ui::new(None);
        let path = crate::config::config_path();
        let before = std::fs::read(&path).unwrap();
        ui.config_problem = Some("trailing comma".into());
        ui.updates.state.checked_at = 0;
        ui.config.check_updates = true;
        ui.check_for_updates(false);
        assert!(!ui.updates.checking, "it may have been turned off");
        ui.config.language = "changed by this test".into();
        assert!(ui.save_config());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// Where the elements of `scene` are in a window of this size: `[x, y, w, h]` by key.
    fn laid_out(scene: fn(&mut Ui), size: (f32, f32)) -> std::collections::HashMap<String, [f32; 4]> {
        let spec = AppSpec { fonts: FONTS, families: FAMILIES, ..AppSpec::new("test", size, || Ui::new(None), view) };
        let mut rt = App::new(spec).headless_runtime(size, rune::Env::default());
        scene(&mut rt.state);
        rt.frame(0.0);
        rt.elements().into_iter().filter_map(|e| Some((e.key?, e.target))).collect()
    }

    /// `scene` in a window of the size it opens with, to use from the keyboard.
    fn window(scene: fn(&mut Ui)) -> rune::Runtime<Ui> {
        let size = (1280.0, 840.0);
        let spec = AppSpec { fonts: FONTS, families: FAMILIES, poll: Some(poll), on_key: Some(on_key), ..AppSpec::new("test", size, || Ui::new(None), view) };
        let mut rt = App::new(spec).headless_runtime(size, rune::Env::default());
        scene(&mut rt.state);
        rt.frame(0.0);
        rt
    }

    /// A frame a little later. What a key changes is on screen, and its focus settled, after it.
    fn later(rt: &mut rune::Runtime<Ui>) {
        for _ in 0..3 {
            rt.frame(0.1);
        }
    }

    /// Something changes without a key: work that ends, or starts.
    fn change(rt: &mut rune::Runtime<Ui>, f: impl FnOnce(&mut Ui)) {
        rt.update(|s, _| f(s));
        later(rt);
    }

    /// Presses the key and keeps it down: [`release`] lets go of it.
    fn hold(rt: &mut rune::Runtime<Ui>, key: &rune::Key) {
        rt.key(rune::KeyEvent { key: key.clone(), mods: Default::default() });
        later(rt);
    }

    fn release(rt: &mut rune::Runtime<Ui>, key: &rune::Key) {
        rt.key_up(rune::KeyEvent { key: key.clone(), mods: Default::default() });
        later(rt);
    }

    fn press(rt: &mut rune::Runtime<Ui>, key: rune::Key) {
        hold(rt, &key);
        release(rt, &key);
    }

    fn write(rt: &mut rune::Runtime<Ui>, words: &str) {
        for c in words.chars() {
            press(rt, rune::Key::Text(c.into()));
        }
    }

    fn space() -> rune::Key {
        rune::Key::Text(" ".into())
    }

    fn focused(rt: &rune::Runtime<Ui>) -> Option<String> {
        rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key)
    }

    /// Presses Tab until `key` has the focus.
    fn tab_to(rt: &mut rune::Runtime<Ui>, key: &str) {
        for _ in 0..40 {
            if focused(rt).as_deref() == Some(key) {
                return;
            }
            press(rt, rune::Key::Tab);
        }
        panic!("Tab doesn't reach {key}");
    }

    /// The controls that Tab goes through, in order.
    fn tab_stops(rt: &mut rune::Runtime<Ui>) -> Vec<String> {
        let mut stops = Vec::new();
        for _ in 0..60 {
            press(rt, rune::Key::Tab);
            let at = focused(rt).expect("Tab leaves no control focused");
            if stops.contains(&at) {
                return stops;
            }
            stops.push(at);
        }
        panic!("Tab never comes back: {stops:?}");
    }

    #[test]
    fn tab_reaches_the_controls_of_each_view_in_reading_order() {
        let cases: [(fn(&mut Ui), &[&str]); 4] = [
            (scene_home, &["nav-home", "nav-search", "nav-new", "new-mode", "nav-notebook", "home-new", "home-mode"]),
            (scene_demo, &["nav-search", "subject-input", "view-transcript", "view-summary", "summary", "resummarize", "open-file"]),
            (scene_recording, &["notes-input", "language", "summaries", "stop"]),
            (scene_summary_waiting_host, &["view-summary", "waiting-yes", "waiting-no", "summaries"]),
        ];
        for (scene, wanted) in cases {
            let stops = tab_stops(&mut window(scene));
            // Where Tab starts depends on the view: what comes after what, going around.
            let at = |key: &str| stops.iter().position(|s| s == key).unwrap_or_else(|| panic!("no {key} in {stops:?}"));
            let turns = wanted.windows(2).filter(|w| at(w[0]) > at(w[1])).count();
            assert!(turns <= usize::from(at(wanted[0]) > at(wanted[wanted.len() - 1])), "{wanted:?} in {stops:?}");
        }
    }

    #[test]
    fn a_control_that_does_nothing_is_skipped_and_not_pressed() {
        let cases: [(fn(&mut Ui), &[&str]); 3] = [
            (scene_recording, &["nav-new", "nav-notebook"]),
            (scene_update_busy, &["nav-new", "update-install"]),
            (|s| (scene_home(s), s.updates.checking = true).1, &["update-check"]),
        ];
        for (scene, off) in cases {
            let mut rt = window(scene);
            let faded: Vec<_> = rt.elements().into_iter().filter(|e| (e.opacity - 0.45).abs() < 0.01 && e.role != "text").collect();
            for e in faded {
                assert!(!e.focusable, "{:?} looks off and takes the focus", e.key);
            }
            let stops = tab_stops(&mut rt);
            for key in off {
                assert!(!stops.iter().any(|s| s == key), "Tab stops at {key}: {stops:?}");
            }
        }
        // With one of them on screen and nothing focused, the keys do nothing either.
        let mut rt = window(scene_recording);
        rt.state.notes.focused = false;
        let sessions = rt.state.meetings.len();
        for key in [rune::Key::Enter, space()] {
            press(&mut rt, key);
        }
        assert_eq!(rt.state.meetings.len(), sessions);
        assert!(matches!(rt.state.rec, Rec::Live { .. }));
    }

    #[test]
    fn the_keys_that_stop_a_recording_do_not_answer_the_question_after_it() {
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(|s| {
                scene_recording(s);
                s.config.summaries = Summaries::Local;
                s.config.llm_url = DEMO_HOST.into();
            });
            tab_to(&mut rt, "stop");
            hold(&mut rt, &key);
            assert!(matches!(rt.state.rec, Rec::Finishing { .. }), "{key:?} presses Stop");
            // The key stays down while the transcript ends and the question comes up.
            let held = |rt: &mut rune::Runtime<Ui>| {
                for _ in 0..5 {
                    rt.repeat_key(rune::KeyEvent { key: key.clone(), mods: Default::default() });
                    later(rt);
                }
            };
            held(&mut rt);
            rt.state.events.0.send(Event::Finished).unwrap();
            later(&mut rt);
            assert!(rt.state.asks_in_summary(), "the question is on screen");
            held(&mut rt);
            release(&mut rt, &key);
            // And somebody who presses it again, without having gone to a button.
            for again in [key.clone(), rune::Key::Enter, space()] {
                press(&mut rt, again);
            }
            assert!(rt.state.asks_in_summary() && !rt.state.accepted(), "{key:?}: only the person answers");
            assert!(rt.state.summarizing.is_none() && rt.state.question.is_none());
            // Going to it, the key does answer.
            tab_to(&mut rt, "waiting-no");
            press(&mut rt, key.clone());
            assert!(!rt.state.asks_in_summary() && !rt.state.accepted());
        }
    }

    fn ctrl_r() -> rune::KeyEvent {
        rune::KeyEvent { key: rune::Key::Command('r'), mods: rune::Mods { cmd: true, ..Default::default() } }
    }

    /// Presses Ctrl+R and keeps it down long enough to repeat.
    fn press_ctrl_r(rt: &mut rune::Runtime<Ui>) {
        rt.key(ctrl_r());
        later(rt);
        for _ in 0..5 {
            rt.repeat_key(ctrl_r());
            later(rt);
        }
        rt.key_up(ctrl_r());
        later(rt);
    }

    fn live(rt: &rune::Runtime<Ui>) -> bool {
        matches!(rt.state.rec, Rec::Live { .. })
    }

    #[test]
    fn ctrl_r_starts_what_the_view_offers_and_stops_it_from_any_other() {
        // In a transcript it goes on with that session. Elsewhere it is a new one.
        let cases: [(fn(&mut Ui), usize, Mode, &str); 5] = [
            (scene_transcript, 0, Mode::Meeting, ""),
            (scene_demo, 1, Mode::Meeting, ""),
            (scene_home, 1, Mode::Meeting, ""),
            (|s| (scene_home(s), s.new_mode = Mode::Class).0, 1, Mode::Class, ""),
            (scene_notebook, 1, Mode::Class, "Calculus I"),
        ];
        for (n, (scene, added, mode, subject)) in cases.into_iter().enumerate() {
            let mut rt = window(scene);
            let before = rt.state.meetings.len();
            press_ctrl_r(&mut rt);
            assert!(live(&rt), "case {n}: held down, it starts once and goes on");
            assert_eq!(rt.state.meetings.len(), before + added, "case {n}");
            let m = rt.state.current().expect("the session is open");
            assert!(rt.state.is_live(m) && m.mode == mode, "case {n}");
            if added > 0 {
                assert_eq!(m.subject, subject, "case {n}");
            }
            let file = m.file.clone();
            write(&mut rt, "hi");
            assert!(rt.state.current().unwrap().notes.ends_with("hi"), "case {n}: the cursor is in the notes, not on {:?}", focused(&rt));
            // Stopping, from Home.
            change(&mut rt, |s| s.go_home());
            press_ctrl_r(&mut rt);
            assert!(matches!(&rt.state.rec, Rec::Finishing { file: f, .. } if *f == file), "case {n}: it stops once");
            // Until the last phrase is written it does nothing.
            press_ctrl_r(&mut rt);
            assert!(matches!(rt.state.rec, Rec::Finishing { .. }));
            assert_eq!(rt.state.meetings.len(), before + added, "case {n}");
        }
    }

    #[test]
    fn ctrl_r_waits_for_a_question_or_a_menu() {
        for scene in [scene_send_question as fn(&mut Ui), scene_ask_clear, |s| (scene_transcript(s), s.menu = Some("summaries")).0] {
            let mut rt = window(scene);
            let sessions = rt.state.meetings.len();
            press_ctrl_r(&mut rt);
            assert!(matches!(rt.state.rec, Rec::Idle) && rt.state.meetings.len() == sessions);
            assert!(rt.state.is_asking(), "what was open stays open");
        }
        // The same with a recording under it.
        let mut rt = window(|s| (scene_recording(s), s.menu = Some("summaries")).0);
        press_ctrl_r(&mut rt);
        assert!(live(&rt) && rt.state.is_asking());
    }

    #[test]
    fn ctrl_r_keeps_what_is_being_typed() {
        let cases: [(fn(&mut Ui), &str, fn(&Ui) -> &str); 4] = [
            (scene_transcript, "notes-input", |s| &s.meetings.iter().find(|m| m.file == s.rec_file().unwrap()).unwrap().notes),
            (scene_transcript, "subject-input", |s| &s.meetings.iter().find(|m| m.file == s.rec_file().unwrap()).unwrap().subject),
            (scene_ask, "ask-input", |s| &s.ask_input.text),
            (scene_search, "search-input", |s| &s.search.as_ref().unwrap().edit.text),
        ];
        for (scene, field, typed) in cases {
            let mut rt = window(scene);
            rt.update(move |_, tx| tx.focus(field, false));
            later(&mut rt);
            write(&mut rt, "qz");
            press_ctrl_r(&mut rt);
            assert!(live(&rt), "{field}: it works while typing");
            assert!(typed(&rt.state).contains("qz"), "{field}: {:?}", typed(&rt.state));
            assert_eq!(focused(&rt).as_deref(), Some("notes-input"), "{field}");
            press_ctrl_r(&mut rt);
            assert!(matches!(rt.state.rec, Rec::Finishing { .. }), "{field}");
            assert!(typed(&rt.state).contains("qz"), "{field} after stopping");
        }
    }

    #[test]
    fn ctrl_r_without_a_model_does_what_the_button_does() {
        for (scene, button) in [(scene_home as fn(&mut Ui), "home-new"), (scene_notebook, "nb-new"), (scene_transcript, "download-model")] {
            let without = |s: &mut Ui| s.speech_ready_override = Some(false);
            let after = |rt: &rune::Runtime<Ui>| {
                let s = &rt.state;
                (matches!(s.rec, Rec::Idle), s.meetings.len(), s.selected, s.notebook.clone(), s.status.clone())
            };
            let (mut by_key, mut by_button) = (window(scene), window(scene));
            change(&mut by_key, without);
            change(&mut by_button, without);
            press_ctrl_r(&mut by_key);
            tab_to(&mut by_button, button);
            press(&mut by_button, rune::Key::Enter);
            assert_eq!(after(&by_key), after(&by_button), "{button}");
            assert!(after(&by_key).0, "nothing records without a model");
        }
    }

    #[test]
    fn a_recording_started_with_its_button_leaves_the_cursor_in_the_notes() {
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(scene_transcript);
            let notes = rt.state.notes.text.clone();
            tab_to(&mut rt, "record");
            hold(&mut rt, &key);
            assert_eq!(focused(&rt).as_deref(), Some("notes-input"));
            for _ in 0..5 {
                rt.repeat_key(rune::KeyEvent { key: key.clone(), mods: Default::default() });
                later(&mut rt);
            }
            release(&mut rt, &key);
            assert!(live(&rt));
            assert_eq!(rt.state.notes.text, notes, "{key:?} held on Record writes nothing");
        }
        let mut rt = window(scene_home);
        let [x, y, w, h] = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("home-new")).unwrap().target;
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.pointer_down(x + w / 2.0, y + h / 2.0);
        rt.pointer_up(x + w / 2.0, y + h / 2.0);
        later(&mut rt);
        assert!(live(&rt));
        assert_eq!(focused(&rt).as_deref(), Some("notes-input"));
    }

    #[test]
    fn the_button_that_ctrl_r_presses_says_so() {
        let cases: [(fn(&mut Ui), &[&str]); 5] = [
            (scene_home, &["nav-new", "home-new"]),
            (scene_notebook, &["nb-new"]),
            (scene_demo, &["nav-new"]),
            (scene_transcript, &["record"]),
            (scene_recording, &["stop"]),
        ];
        for (scene, wanted) in cases {
            let rt = window(scene);
            let says: Vec<_> = rt.elements().into_iter().filter(|e| e.help.as_deref().is_some_and(|h| h.contains("Ctrl+R"))).filter_map(|e| e.key).collect();
            assert_eq!(says, wanted);
        }
    }

    #[test]
    fn what_is_typed_after_answering_does_not_move_the_session() {
        for key in [rune::Key::Enter, space()] {
            // "Not now" goes away with its question, and "Delete" takes "Clear" with it.
            for (scene, buttons) in [(scene_summary_waiting_host as fn(&mut Ui), &["waiting-no"][..]), (scene_ask, &["ask-clear", "clear-yes"][..])] {
                let mut rt = window(scene);
                let (subject, view) = (rt.state.subject.text.clone(), rt.state.view);
                for button in buttons {
                    tab_to(&mut rt, button);
                    press(&mut rt, key.clone());
                }
                assert!(!rt.state.asks_in_summary() && !rt.state.asks_to_clear());
                assert_eq!(focused(&rt).as_deref(), Some("body"), "{buttons:?} with {key:?}");
                write(&mut rt, "xy");
                press(&mut rt, rune::Key::Enter);
                assert_eq!(rt.state.subject.text, subject, "{buttons:?} with {key:?}: the focus is on {:?}", focused(&rt));
                assert_ne!(focused(&rt).as_deref(), Some("subject-input"));
                assert!(rt.state.view == view && rt.state.question.is_none(), "{buttons:?} with {key:?}: Enter pressed another control");
            }
        }
    }

    #[test]
    fn opening_a_folder_leaves_the_keyboard_in_it() {
        let mut rt = window(scene_home);
        tab_to(&mut rt, "folder-calculus i");
        press(&mut rt, rune::Key::Enter);
        let cover = rt.state.notebook.clone();
        assert!(cover.is_some());
        press(&mut rt, rune::Key::Enter);
        assert!(rt.state.notebook == cover && rt.state.selected.is_none(), "a second Enter pressed {:?}", focused(&rt));
        press(&mut rt, rune::Key::Tab);
        assert_eq!(focused(&rt).as_deref(), Some("nb-new"), "Tab goes on in the folder, not from the sidebar");
    }

    #[test]
    fn a_menu_opens_on_what_is_chosen_and_gives_the_focus_back() {
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(scene_transcript);
            tab_to(&mut rt, "summaries");
            press(&mut rt, key);
            assert_eq!(focused(&rt).as_deref(), Some("summaries-local"));
            press(&mut rt, rune::Key::Down);
            assert_eq!(focused(&rt).as_deref(), Some("summaries-claude"));
            press(&mut rt, rune::Key::Escape);
            assert!(rt.state.menu.is_none() && rt.state.config.summaries == Summaries::Local);
            assert_eq!(focused(&rt).as_deref(), Some("summaries"));
        }
    }

    #[test]
    fn a_question_keeps_the_keys_until_it_is_answered() {
        let mut rt = window(scene_send_question_host);
        assert_eq!(focused(&rt).as_deref(), Some("send-no"), "the answer that changes nothing");
        assert_eq!(tab_stops(&mut rt), ["send-yes", "send-no"]);
        rt.key(rune::KeyEvent { key: rune::Key::Command('f'), mods: rune::Mods { cmd: true, ..Default::default() } });
        later(&mut rt);
        assert!(rt.state.search.is_none(), "Ctrl+F opens the search behind the question");
        tab_to(&mut rt, "send-no");
        press(&mut rt, rune::Key::Enter);
        assert!(rt.state.question.is_none() && !rt.state.accepted());
    }

    /// What a key pressed by mistake could change.
    fn done(s: &Ui) -> String {
        let summaries: Vec<_> = s.meetings.iter().map(|m| &m.summary).collect();
        let busy = (s.summarizing.is_some(), s.reviewing.is_some(), s.download.is_some(), s.failure.is_some());
        let idle = (matches!(s.rec, Rec::Idle), matches!(s.updates.phase, Upgrade::Idle), s.question.is_none(), s.menu);
        format!("{summaries:?} {busy:?} {idle:?} {:?} {:?} {} {}", s.selected, s.notebook, s.kept.len(), s.search.is_some())
    }

    /// The control with the focus went away: the page has it, and more keys press nothing.
    fn nothing_else_is_pressed(rt: &mut rune::Runtime<Ui>, after: &str) {
        assert_eq!(focused(rt).as_deref(), Some("body"), "after {after}");
        let before = done(&rt.state);
        for again in [rune::Key::Enter, space()] {
            press(rt, again.clone());
            assert_eq!(done(&rt.state), before, "{again:?} pressed something after {after}");
        }
    }

    #[test]
    fn a_control_that_goes_away_leaves_the_focus_in_the_page() {
        // Every control of every screen, without pressing any: Home with nothing takes its place.
        let (mut seen, mut gone) = (HashSet::new(), 0);
        for &(name, scene) in SCENES {
            let mut rt = window(scene);
            if rt.state.menu.is_some() || rt.state.question.is_some() || rt.state.asks_to_clear() {
                continue; // these give it back to what opened them
            }
            for key in tab_stops(&mut rt) {
                if !seen.insert(key.clone()) {
                    continue;
                }
                let mut rt = window(scene);
                rt.update(|_, tx| tx.focus(key.clone(), true));
                later(&mut rt);
                assert_eq!(focused(&rt).as_deref(), Some(key.as_str()), "{name}");
                change(&mut rt, |s| {
                    *s = Ui::new(None);
                    scene_empty(s);
                });
                if !rt.elements().iter().any(|e| e.key.as_deref() == Some(key.as_str())) {
                    gone += 1;
                    let to = if key == "search-input" { "nav-search" } else { "body" };
                    assert_eq!(focused(&rt).as_deref(), Some(to), "{key} of {name}");
                }
            }
        }
        assert!(gone > 50, "only {gone} went away of {seen:?}");
    }

    #[test]
    fn a_task_ticked_on_a_cover_does_not_tick_the_next() {
        let tasks = |rt: &rune::Runtime<Ui>| rt.elements().into_iter().filter(|e| e.key.as_ref().is_some_and(|k| k.starts_with("due-")) && e.role == "checkbox").collect::<Vec<_>>();
        for key in [Some(rune::Key::Enter), Some(space()), None] {
            let mut rt = window(scene_notebook);
            let before = tasks(&rt);
            assert!(before.len() > 1);
            match &key {
                Some(key) => {
                    tab_to(&mut rt, before[0].key.as_deref().unwrap());
                    press(&mut rt, key.clone());
                }
                None => {
                    let [x, y, w, h] = before[0].target;
                    rt.pointer_down(x + w / 2.0, y + h / 2.0);
                    rt.pointer_up(x + w / 2.0, y + h / 2.0);
                    later(&mut rt);
                }
            }
            assert_eq!(tasks(&rt).len(), before.len() - 1);
            nothing_else_is_pressed(&mut rt, &format!("a task with {key:?}"));
        }
    }

    /// Checkboxes whose key starts with `prefix`.
    fn task_boxes<'a>(rt: &'a rune::Runtime<Ui>, prefix: &str) -> Vec<rune::ElementInfo> {
        rt.elements().into_iter().filter(|e| e.role == "checkbox" && e.key.as_ref().is_some_and(|k| k.starts_with(prefix))).collect()
    }

    /// The same task lines, with other words, so a key that only has the line still matches.
    fn rewrite_tasks(summary: &str) -> String {
        summary
            .lines()
            .map(|l| match store::parse_task(l) {
                Some((done, _, due)) => {
                    let mark = if done { "- [x] " } else { "- [ ] " };
                    match due {
                        Some(d) => format!("{mark}A rewritten task · {d}"),
                        None => format!("{mark}A rewritten task"),
                    }
                }
                None => l.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_rewritten_task_under_the_focus_is_not_ticked() {
        for key in [rune::Key::Enter, space()] {
            // The summary: the same line now shows another task.
            let mut rt = window(scene_demo);
            let first = task_boxes(&rt, "task-")[0].key.clone().unwrap();
            tab_to(&mut rt, &first);
            change(&mut rt, |s| {
                let i = s.selected.unwrap();
                s.meetings[i].summary = rewrite_tasks(&s.meetings[i].summary);
            });
            nothing_else_is_pressed(&mut rt, &format!("a rewritten summary task with {key:?}"));

            // The cover of a notebook.
            let mut rt = window(scene_notebook);
            let first = task_boxes(&rt, "due-")[0].key.clone().unwrap();
            tab_to(&mut rt, &first);
            change(&mut rt, |s| {
                for m in &mut s.meetings {
                    m.summary = rewrite_tasks(&m.summary);
                }
            });
            nothing_else_is_pressed(&mut rt, &format!("a rewritten cover task with {key:?}"));
        }
    }

    #[test]
    fn ticking_a_task_in_the_summary_keeps_the_focus_on_it() {
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(scene_demo);
            let first = task_boxes(&rt, "task-")[0].key.clone().unwrap();
            let i = rt.state.selected.unwrap();
            let open = rt.state.meetings[i].summary.clone();
            tab_to(&mut rt, &first);
            press(&mut rt, key.clone());
            assert_ne!(rt.state.meetings[i].summary, open, "{key:?} ticks it");
            assert!(rt.state.meetings[i].summary.contains("- [x]"));
            assert_eq!(focused(&rt).as_deref(), Some(first.as_str()), "{key:?} keeps the focus");
            press(&mut rt, key.clone());
            assert_eq!(rt.state.meetings[i].summary, open, "{key:?} unticks it");
            assert_eq!(focused(&rt).as_deref(), Some(first.as_str()));
        }
    }

    #[test]
    fn two_tasks_with_the_same_text_are_ticked_apart() {
        let mut rt = window(scene_demo);
        change(&mut rt, |s| {
            let i = s.selected.unwrap();
            s.meetings[i].summary = "- [ ] Same task\n- [ ] Same task\n".into();
        });
        let tasks = task_boxes(&rt, "task-");
        assert_eq!(tasks.len(), 2);
        let (a, b) = (tasks[0].key.clone().unwrap(), tasks[1].key.clone().unwrap());
        assert_ne!(a, b, "same text, different keys");
        let i = rt.state.selected.unwrap();
        tab_to(&mut rt, &a);
        press(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.meetings[i].summary, "- [x] Same task\n- [ ] Same task");
        tab_to(&mut rt, &b);
        press(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.meetings[i].summary, "- [x] Same task\n- [x] Same task");
    }

    #[test]
    fn a_control_that_becomes_disabled_with_the_focus_is_not_pressed() {
        let mut rt = window(scene_demo);
        tab_to(&mut rt, "nav-new");
        let sessions = rt.state.meetings.len();
        change(&mut rt, |s| {
            let file = s.meetings[0].file.clone();
            s.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file };
        });
        for key in [rune::Key::Enter, space()] {
            press(&mut rt, key);
        }
        assert_eq!(rt.state.meetings.len(), sessions, "Enter and Space start nothing");
        press(&mut rt, rune::Key::Tab);
        assert_eq!(focused(&rt).as_deref(), Some("new-mode"), "Tab goes on from there");
    }

    #[test]
    fn canceling_a_summary_or_its_end_ticks_no_task() {
        for key in [rune::Key::Enter, space()] {
            for ends in [false, true] {
                let mut rt = window(|s| {
                    scene_summary_writing(s);
                    s.summary_draft = "- [ ] One\n- [ ] Two\n".into();
                });
                tab_to(&mut rt, "cancel-summary");
                if ends {
                    change(&mut rt, |s| {
                        let file = s.summarizing.take().unwrap();
                        let i = s.index_of(&file).unwrap();
                        s.meetings[i].summary = s.summary_draft.clone();
                    });
                } else {
                    press(&mut rt, key.clone());
                    assert!(rt.state.summary_job.canceled());
                    nothing_else_is_pressed(&mut rt, "Cancel");
                    change(&mut rt, |s| s.summarizing = None); // the command stopped
                }
                nothing_else_is_pressed(&mut rt, "the end of the summary");
            }
        }
    }

    #[test]
    fn asking_for_a_review_or_canceling_it_starts_no_summary() {
        // Nobody listens there, and it is this computer: nothing asks before sending.
        fn class(s: &mut Ui) {
            scene_class(s);
            let i = s.selected.unwrap();
            s.meetings[i].summary.clear();
            s.meetings[i].review.clear();
            s.config.llm_url = "http://127.0.0.1:9/v1".into();
        }
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(class);
            assert!(rt.state.accepted());
            tab_to(&mut rt, "generate-review");
            let file = rt.state.current().unwrap().file.clone();
            // As when it starts with the Summary view on screen.
            change(&mut rt, |s| s.reviewing = Some(file.clone()));
            nothing_else_is_pressed(&mut rt, "Generate review");
            for ends in [false, true] {
                let mut rt = window(class);
                change(&mut rt, |s| s.reviewing = Some(file.clone()));
                tab_to(&mut rt, "cancel-review");
                if !ends {
                    press(&mut rt, key.clone());
                    assert!(rt.state.review_job.canceled());
                    nothing_else_is_pressed(&mut rt, "Cancel");
                }
                change(&mut rt, |s| s.reviewing = None);
                nothing_else_is_pressed(&mut rt, "the end of the review");
            }
        }
    }

    #[test]
    fn escape_on_a_result_goes_back_to_search_and_presses_no_notice() {
        for scene in [scene_kept as fn(&mut Ui), scene_kept_no_folder] {
            let mut rt = window(scene_search);
            let mut notices = Ui::new(None);
            scene(&mut notices);
            change(&mut rt, |s| (s.kept, s.updates.state, s.updates.target) = (notices.kept, notices.updates.state, notices.updates.target));
            tab_to(&mut rt, "hit-0");
            let before = done(&rt.state);
            press(&mut rt, rune::Key::Escape);
            assert!(rt.state.search.is_none());
            assert_eq!(focused(&rt).as_deref(), Some("nav-search"));
            for again in [space(), rune::Key::Enter] {
                press(&mut rt, again);
            }
            assert_eq!(done(&rt.state), before, "only the search opens again");
        }
    }

    #[test]
    fn a_dismissed_update_starts_nothing() {
        for key in [rune::Key::Enter, space()] {
            for failed in [false, true] {
                let mut rt = window(|s| {
                    scene_notebooks(s);
                    s.updates.state.available = Some("99.0.0".into());
                    s.updates.state.dismissed = None;
                    s.updates.target = Ok(PathBuf::from("/home/me/.local/bin/hushnote"));
                });
                if failed {
                    change(&mut rt, |s| s.updates.phase = Upgrade::Failed(Version(99, 0, 0), "No.".into()));
                }
                tab_to(&mut rt, if failed { "update-dismiss" } else { "update-later" });
                press(&mut rt, key.clone());
                assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("update-notice")));
                nothing_else_is_pressed(&mut rt, "Later");
            }
        }
    }

    #[test]
    fn the_speech_download_does_not_start_the_other_one() {
        let cases: [(bool, fn(&mut Ui)); 3] = [
            (false, scene_setup),
            (true, |s| {
                scene_setup(s);
                s.speech_ready_override = Some(true);
                s.detector_missing_override = Some(true);
                s.download = Some(Download { what: Fetch::Speech, have: 500_000, total: models::VAD.bytes, cancel: Arc::new(AtomicBool::new(false)) });
            }),
            (true, |s| {
                scene_setup(s);
                s.speech_ready_override = Some(true);
                s.detector_missing_override = Some(true);
                s.llm_state = Some(ollama::State::Ready);
                s.download = Some(Download { what: Fetch::Speech, have: 500_000, total: models::VAD.bytes, cancel: Arc::new(AtomicBool::new(false)) });
            }),
        ];
        for key in [rune::Key::Enter, space()] {
            for (only_detector, setup) in cases {
                let mut rt = window(setup);
                let mut download = None;
                change(&mut rt, |s| download = s.download.take());
                tab_to(&mut rt, "setup-speech");
                press(&mut rt, key.clone()); // starts nothing here: the scenes don't download
                change(&mut rt, |s| s.download = download);
                nothing_else_is_pressed(&mut rt, "Download");
                for ends in [false, true] {
                    let mut rt = window(setup);
                    tab_to(&mut rt, "cancel-download");
                    if !ends {
                        press(&mut rt, key.clone());
                        assert!(rt.state.download.as_ref().unwrap().cancel.load(Ordering::Relaxed));
                    }
                    change(&mut rt, |s| {
                        s.download = None;
                        if ends {
                            if only_detector {
                                s.detector_missing_override = Some(false);
                            } else {
                                s.speech_ready_override = Some(true);
                            }
                        }
                    });
                    nothing_else_is_pressed(&mut rt, "the end of the download");
                }
            }
        }
    }

    #[test]
    fn a_list_is_one_stop_and_the_arrows_move_inside() {
        for (scene, row) in [(scene_demo as fn(&mut Ui), "meeting-"), (scene_search, "hit-")] {
            let mut rt = window(scene);
            let stops: Vec<_> = tab_stops(&mut rt).into_iter().filter(|k| k.starts_with(row)).collect();
            assert_eq!(stops, [format!("{row}0")]);
            tab_to(&mut rt, &stops[0]);
            press(&mut rt, rune::Key::Down);
            assert_eq!(focused(&rt), Some(format!("{row}1")));
        }
    }

    #[test]
    fn clear_opens_on_keep_and_keep_gives_the_focus_back() {
        for key in [rune::Key::Enter, space()] {
            let mut rt = window(scene_ask);
            tab_to(&mut rt, "ask-clear");
            press(&mut rt, key.clone());
            assert_eq!(focused(&rt).as_deref(), Some("clear-no"));
            press(&mut rt, key.clone());
            assert!(!rt.state.asks_to_clear() && !rt.state.current().unwrap().questions.is_empty());
            assert_eq!(focused(&rt).as_deref(), Some("ask-clear"));
        }
    }

    #[test]
    fn the_capsule_shows_only_while_recording_out_of_focus() {
        let mut ui = Ui::new(None);
        scene_transcript(&mut ui);
        assert!(!ui.wants_capsule(false), "nothing is being recorded");
        scene_recording(&mut ui);
        assert!(ui.wants_capsule(false), "the person is in another window");
        assert!(!ui.wants_capsule(true), "it would cover the title of the focused window");
        ui.stop_recording();
        assert!(!ui.wants_capsule(false), "the recording ended");
    }

    #[test]
    fn nothing_covers_the_title_nor_leaves_the_header() {
        let scenes: [(&str, fn(&mut Ui)); 6] = [
            ("demo", scene_demo),
            ("class", scene_class),
            ("long-title", scene_long_title),
            ("recording", scene_recording),
            ("recording-long-title", scene_recording_long_title),
            ("home", scene_home),
        ];
        for (name, scene) in scenes {
            // The smallest window, the one it opens with, and those where the header changes.
            for width in [860.0, 940.0, 985.0, 1100.0, 1280.0, 1920.0] {
                let at = laid_out(scene, (width, 560.0));
                let ([hx, hy, hw, hh], title) = (at["header"], at["header-title"]);
                let inside = |key: &str| {
                    let Some([x, y, w, h]) = at.get(key).copied() else { return };
                    assert!(x >= hx && x + w <= hx + hw - 23.0 && y >= hy && y + h <= hy + hh, "{name} at {width}: {key} leaves the header");
                    let apart = x >= title[0] + title[2] || y >= title[1] + title[3];
                    assert!(key == "header-title" || apart, "{name} at {width}: {key} covers the title");
                };
                for key in ["header-title", "subject-box", "view-transcript", "view-ask", "header-date", "rec-clock"] {
                    inside(key);
                }
                if let Some(input) = at.get("subject-input") {
                    assert!(input[3] <= at["subject-box"][3], "{name} at {width}: the subject takes more than its line");
                }
                assert!(title[2] >= if name.contains("long") { 300.0 } else { 30.0 }, "{name} at {width}: only {} of the title", title[2]);
            }
        }
        assert!(!laid_out(scene_class, (860.0, 560.0)).contains_key("header-date"), "the date goes first");
        assert!(laid_out(scene_class, (1280.0, 840.0)).contains_key("header-date"));
    }

    #[test]
    fn the_mode_on_home_fits_in_the_smallest_window() {
        for scene in [scene_home, scene_empty] {
            let at = laid_out(scene, (860.0, 560.0));
            let (mode, panel) = (at["home-mode"], at["panel"]);
            assert!(mode[0] + mode[2] <= panel[0] + panel[2] - 24.0, "{mode:?} in {panel:?}");
        }
    }

    /// A UI over one saved session in a scratch folder.
    fn ui_with_session(tag: &str) -> (Ui, PathBuf) {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("hushnote-test-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = Meeting::new(&dir, Mode::Meeting);
        m.notes = "notes".into();
        m.summary = "- [ ] old summary".into();
        m.save().unwrap();
        let mut ui = Ui::new(None);
        ui.config.notes_dir = dir.clone();
        ui.meetings = vec![m];
        ui.selected = None;
        ui.select(0);
        (ui, dir)
    }

    #[test]
    fn navigating_does_not_overwrite_an_outside_edit() {
        let (mut ui, dir) = ui_with_session("outside");
        let file = ui.meetings[0].file.clone();
        let edited = std::fs::read_to_string(&file).unwrap().replace("\nnotes\n", "\nedited outside\n");
        std::fs::write(&file, &edited).unwrap();
        ui.go_home();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
        assert_eq!(ui.meetings[0].notes, "edited outside");
        ui.select(0);
        assert_eq!(ui.notes.text, "edited outside");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_old_summary_stays_until_the_new_one_is_complete() {
        let (mut ui, dir) = ui_with_session("summary");
        let file = ui.meetings[0].file.clone();
        let stored = || Meeting::load(&file).unwrap().summary;
        for result in [Err("model gone".to_string()), Ok("new summary".to_string())] {
            // As `summarize` does, without the model.
            ui.summarizing = Some(file.clone());
            ui.failure = None;
            ui.llm.0.send(LlmMsg::Delta(file.clone(), "half a".into())).unwrap();
            ui.drain();
            assert_eq!(ui.summary_draft, "half a");
            ui.toggle_task(0, 0);
            ui.go_home(); // what a save or a close in the middle writes
            assert_eq!((ui.meetings[0].summary.as_str(), stored().as_str()), ("- [ ] old summary", "- [ ] old summary"));
            ui.llm.0.send(LlmMsg::Done(file.clone(), result.clone(), "Test".into())).unwrap();
            ui.drain();
            assert_eq!(ui.failure.is_some(), result.is_err());
            let want = result.unwrap_or_else(|_| "- [ ] old summary".into());
            assert_eq!((ui.meetings[0].summary.clone(), stored()), (want.clone(), want));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cancel, and closing, with a command that never answers.
    #[test]
    fn canceling_leaves_the_session_as_it_was() {
        stopping("canceling_leaves_the_session_as_it_was", |dir| {
            std::fs::write(dir.join("config.json"), claude_and(&["claude"])).unwrap();
            let (mut ui, notes) = long_session("canceling");
            ui.config = Config::load().0;
            ui.config.notes_dir = notes.clone();
            ui.meetings[0].mode = Mode::Class;
            ui.save(0);
            let file = ui.meetings[0].file.clone();
            let before = std::fs::read(&file).unwrap();
            std::fs::write(dir.join("hang"), "").unwrap();
            let running = |count: usize| {
                let started = Instant::now();
                loop {
                    let pids = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
                    if pids.lines().count() == count {
                        return PathBuf::from("/proc").join(pids.lines().last().unwrap());
                    }
                    assert!(started.elapsed() < Duration::from_secs(20));
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            type Case = (fn(&mut Ui), fn(&mut Ui), &'static str);
            let cases: [Case; 3] = [
                (|ui| ui.summarize(), |ui| ui.summary_job.cancel(), "Summary canceled."),
                (|ui| ui.generate_review(), |ui| ui.review_job.cancel(), "Review canceled."),
                (
                    |ui| {
                        ui.ask_input = TextEdit::new("When is it?");
                        ui.ask();
                    },
                    |ui| ui.ask_job.cancel(),
                    "Answer canceled.",
                ),
            ];
            for (n, (start, cancel, says)) in cases.into_iter().enumerate() {
                start(&mut ui);
                let command = running(n + 1);
                assert!(command.exists() && ui.writing(), "{says}");
                cancel(&mut ui);
                let asked = Instant::now();
                while ui.writing() {
                    assert!(asked.elapsed() < Duration::from_secs(5), "{says}");
                    ui.drain();
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(ui.status, Some((says.into(), false)));
                assert!(!command.exists() && ui.failure.is_none() && !ui.warned.contains(&file), "{says}");
                assert!(std::fs::read(&file).unwrap() == before, "{says}");
            }
            assert_eq!(ui.ask_input.text, "When is it?", "the question goes back in the box");

            // Closing doesn't wait for it, and leaves nothing running.
            ui.summarize();
            let command = running(4);
            assert!(ui.close_requested());
            let closed = Instant::now();
            ui.finish(QUIT_WAIT);
            assert!(closed.elapsed() < CANCEL_WAIT && !command.exists());
            assert!(std::fs::read(&file).unwrap() == before);
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn a_summary_done_as_it_is_canceled_is_dropped() {
        let (mut ui, dir) = ui_with_session("late");
        let file = ui.meetings[0].file.clone();
        ui.summarizing = Some(file.clone());
        ui.llm.0.send(LlmMsg::Done(file, Ok("too late".into()), "Test".into())).unwrap();
        ui.summary_job.cancel();
        ui.drain();
        assert_eq!(ui.meetings[0].summary, "- [ ] old summary");
        assert!(ui.titling.is_empty() && !ui.writing());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_summary_is_saved_before_its_title() {
        let (mut ui, dir) = ui_with_session("before-title");
        let file = ui.meetings[0].file.clone();
        ui.summarizing = Some(file.clone());
        ui.llm.0.send(LlmMsg::Done(file.clone(), Ok("the summary".into()), "Test".into())).unwrap();
        ui.drain();
        assert_eq!(Meeting::load(&file).unwrap().summary, "the summary");
        assert!(ui.summarizing.is_none() && ui.update_blocker().is_some());
        // The file can't move until then, or the title would find nobody.
        ui.meetings[0].subject = "Biology".into();
        ui.try_relocate(&file);
        assert!(file.exists() && ui.relocate_pending.contains(&file));
        ui.llm.0.send(LlmMsg::Title(file.clone(), ui.summary_job.clone(), None)).unwrap();
        ui.drain();
        assert!(ui.titling.is_empty() && ui.update_blocker().is_none());
        ui.retry_relocations();
        assert!(!file.exists() && ui.relocate_pending.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Rewrite after the first summary is on screen, before its title arrives: that title must
    /// not rename the session, and closing still has every live title job to cancel.
    #[test]
    fn a_rewrite_keeps_the_later_title_and_close_cancels_every_title_job() {
        let (mut ui, dir) = ui_with_session("rewrite-title");
        let file = ui.meetings[0].file.clone();
        let default = ui.meetings[0].title.clone();
        assert!(default.starts_with("Meeting on "), "{default}");

        let first = Job::default();
        ui.summary_job = first.clone();
        ui.summarizing = Some(file.clone());
        ui.llm.0.send(LlmMsg::Done(file.clone(), Ok("first summary".into()), "Test".into())).unwrap();
        ui.drain();
        assert_eq!(ui.titling.len(), 1);

        let second = Job::default();
        ui.summarizing = Some(file.clone());
        first.cancel();
        ui.summary_job = second.clone();
        ui.llm.0.send(LlmMsg::Title(file.clone(), first.clone(), Some("Old title".into()))).unwrap();
        ui.drain();
        assert_eq!(ui.meetings[0].title, default);
        assert_eq!(ui.meetings[0].file, file);
        assert!(file.exists());

        ui.llm.0.send(LlmMsg::Done(file.clone(), Ok("second summary".into()), "Test".into())).unwrap();
        ui.drain();
        assert_eq!(ui.meetings[0].summary, "second summary");
        assert_eq!(ui.titling.len(), 1);
        assert!(ui.titling[0].1.same(&second));

        // The later title can finish first: its completion must not retire the earlier job.
        let leftover = Job::default();
        ui.titling.insert(0, (file.clone(), leftover.clone()));
        ui.llm.0.send(LlmMsg::Title(file.clone(), second.clone(), Some("New title".into()))).unwrap();
        ui.drain();
        assert_eq!(ui.titling.len(), 1);
        assert!(ui.titling[0].1.same(&leftover), "the earlier title job is still tracked");
        ui.finish(Duration::from_millis(50));
        assert!(leftover.canceled(), "closing cancels every live title job");
        assert_eq!(Meeting::load(&ui.meetings[0].file).unwrap().title, "New title");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Done and Title both queued, then Cancel: the session keeps its title and its path.
    #[test]
    fn cancel_drops_a_queued_title_with_the_summary() {
        let (mut ui, dir) = ui_with_session("cancel-title");
        let file = ui.meetings[0].file.clone();
        let before = std::fs::read(&file).unwrap();
        let title = ui.meetings[0].title.clone();
        ui.summarizing = Some(file.clone());
        ui.llm.0.send(LlmMsg::Done(file.clone(), Ok("too late".into()), "Test".into())).unwrap();
        ui.llm.0.send(LlmMsg::Title(file.clone(), ui.summary_job.clone(), Some("Should not stick".into()))).unwrap();
        ui.summary_job.cancel();
        ui.drain();
        assert_eq!(ui.meetings[0].summary, "- [ ] old summary");
        assert_eq!(ui.meetings[0].title, title);
        assert_eq!(ui.meetings[0].file, file);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(ui.titling.is_empty() && !ui.writing());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_waits_for_the_transcript() {
        let (mut ui, dir) = ui_with_session("close");
        let file = ui.meetings[0].file.clone();
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: file.clone() };
        assert!(!ui.close_requested(), "stays while the transcript finishes");
        assert!(!ui.close_due(0.0));
        ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() })).unwrap();
        ui.drain();
        assert!(!ui.close_due(CLOSE_STALL_S + 1.0), "a new phrase restarts the wait");
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(ui.close_due(CLOSE_STALL_S + 2.0));
        assert!(ui.summarizing.is_none(), "no summary starts on the way out");
        assert_eq!(Meeting::load(&file).unwrap().lines[0].text, "the last words");

        // A transcript that never ends: the limit, or a second close.
        ui.closing = None;
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file };
        assert!(!ui.close_requested());
        assert!(!ui.close_due(0.0));
        assert!(ui.close_due(CLOSE_STALL_S));
        assert!(ui.close_requested());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_waits_while_the_speech_model_loads() {
        let (mut ui, dir) = ui_with_session("close-load");
        let file = ui.meetings[0].file.clone();
        ui.model_ready = false;
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 11_000, file: file.clone() };
        assert!(!ui.close_requested(), "stays while the model loads");
        assert_eq!(ui.status.as_ref().map(|s| s.0.as_str()), Some(CLOSE_LOADING));
        assert!(!ui.close_due(0.0));
        assert!(!ui.close_due(CLOSE_STALL_S + 1.0), "loading is not a stall");
        assert!(!Meeting::load(&file).unwrap().incomplete);

        // Ready after more than the stall: the phrase wait starts then, and the window says so.
        ui.events.0.send(Event::Ready).unwrap();
        ui.drain();
        assert!(ui.model_ready);
        assert_eq!(ui.status.as_ref().map(|s| s.0.as_str()), Some(CLOSE_FINISHING));
        let ready_at = CLOSE_STALL_S + 10.0;
        assert!(!ui.close_due(ready_at));
        assert!(!ui.close_due(ready_at + CLOSE_STALL_S - 1.0), "the wait started when the model was ready");
        ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() })).unwrap();
        ui.drain();
        assert!(!ui.close_due(ready_at + CLOSE_STALL_S), "a phrase restarts the wait");
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(ui.close_due(ready_at + CLOSE_STALL_S + 1.0));
        let saved = Meeting::load(&file).unwrap();
        assert_eq!(saved.lines[0].text, "the last words");
        assert!(!saved.incomplete, "the transcript finished");

        // Model ready, then no phrase: the stall ends, and the session says the rest is missing.
        ui.closing = None;
        ui.model_ready = false;
        ui.meetings[0].incomplete = false;
        ui.meetings[0].lines.clear();
        ui.save(0);
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 11_000, file: file.clone() };
        assert!(!ui.close_requested());
        ui.events.0.send(Event::Ready).unwrap();
        ui.drain();
        assert!(!ui.close_due(0.0));
        assert!(ui.close_due(CLOSE_STALL_S));
        assert!(!Meeting::load(&file).unwrap().incomplete, "not before the app really ends");
        ui.finish(QUIT_WAIT);
        let saved = Meeting::load(&file).unwrap();
        assert!(saved.incomplete);
        assert!(std::fs::read_to_string(&file).unwrap().contains(INCOMPLETE));

        // Closing again while the model is still loading ends at once, and the session says so.
        ui.closing = None;
        ui.model_ready = false;
        ui.meetings[0].incomplete = false;
        ui.save(0);
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 11_000, file: file.clone() };
        assert!(!ui.close_requested());
        assert_eq!(ui.status.as_ref().map(|s| s.0.as_str()), Some(CLOSE_LOADING));
        assert!(ui.close_requested(), "closing again");
        ui.finish(QUIT_WAIT);
        assert!(Meeting::load(&file).unwrap().incomplete);

        // The model fails while the close waits: nothing was transcribed, and the session says so.
        ui.closing = None;
        ui.model_ready = false;
        ui.meetings[0].incomplete = false;
        ui.save(0);
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 11_000, file: file.clone() };
        assert!(!ui.close_requested());
        ui.events.0.send(Event::Failed("Could not load the speech model".into())).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(ui.close_due(0.0));
        assert!(Meeting::load(&file).unwrap().incomplete);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_that_could_not_save_does_not_say_text_is_missing() {
        let (mut ui, dir) = ui_with_session("close-nosave");
        let file = ui.meetings[0].file.clone();
        ui.model_ready = true;
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 11_000, file: file.clone() };
        assert!(!ui.close_requested());
        assert!(!ui.close_due(0.0));
        // The wait ends while the disk refuses to write: the app stays.
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        ui.meetings.push(Meeting { file: blocker.join("a.md"), title: "Other".into(), ..Default::default() });
        ui.unsaved.insert(blocker.join("a.md"));
        assert!(!ui.close_due(CLOSE_STALL_S));
        // It writes again, and the transcript finishes.
        ui.meetings.pop();
        ui.unsaved.clear();
        ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() })).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        let saved = Meeting::load(&file).unwrap();
        assert_eq!(saved.lines[0].text, "the last words");
        assert!(!saved.incomplete);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_again_calls_off_a_close_that_waits() {
        let (mut ui, dir) = ui_with_session("reopen");
        let file = ui.meetings[0].file.clone();
        assert!(!ui.reopened(), "nothing was closing");
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: file.clone() };
        assert!(!ui.close_requested());
        assert!(ui.reopened());
        assert!(ui.status.is_none(), "it no longer says it is closing");
        ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() })).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(!ui.close_due(CLOSE_STALL_S * 2.0), "it stays open");
        assert_eq!(Meeting::load(&file).unwrap().lines[0].text, "the last words");

        // A close stopped by a failed save keeps saying so: there is still something to lose.
        ui.closing = Some(Closing::default());
        ui.warn(CLOSE_UNSAVED);
        assert!(!ui.reopened());
        assert!(ui.closing.is_some() && ui.status.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Told to end by a signal in the middle of a recording. The signal ends a process, so this
    /// runs itself again as a child that records, and sends it the signal.
    #[test]
    fn a_signal_saves_the_recording_before_ending() {
        const DIR: &str = "HUSHNOTE_TEST_SIGNAL_DIR";
        let name = "ui::tests::a_signal_saves_the_recording_before_ending";
        if let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) {
            let (mut ui, scratch) = recording_ui("signal-child");
            let file = dir.join("a.md");
            ui.meetings[0].file = file.clone();
            ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file };
            ui.meetings[0].save().unwrap();
            hear(&mut ui, "said before");
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                // SAFETY: the default action, in case whoever runs the tests ignores them.
                unsafe { libc::signal(signal, libc::SIG_DFL) };
            }
            crate::shutdown::watch(|| {}, Duration::from_secs(20));
            std::fs::write(dir.join("ready"), "").unwrap();
            let started = Instant::now();
            while !crate::shutdown::requested() {
                assert!(started.elapsed() < Duration::from_secs(30), "no signal arrived");
                std::thread::sleep(Duration::from_millis(5));
            }
            let (events, saved) = (ui.events.0.clone(), dir.join("a.md"));
            std::thread::spawn(move || {
                // Only once what was there is saved, without waiting for these; else they never come.
                while !std::fs::read_to_string(&saved).unwrap().contains("said before") {
                    std::thread::sleep(Duration::from_millis(5));
                }
                events.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 2_000, text: "the last words".into() })).unwrap();
                events.send(Event::Finished).unwrap();
            });
            on_quit(&mut ui, &mut Tx::default());
            assert!(ui.summarizing.is_none(), "no summary starts on the way out");
            let _ = std::fs::remove_dir_all(&scratch);
            return;
        }
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            let dir = std::env::temp_dir().join(format!("hushnote-test-signal-{signal}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([name, "--exact"])
                .env(DIR, &dir)
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            while !dir.join("ready").exists() {
                assert!(child.try_wait().unwrap().is_none(), "the child ended early");
                std::thread::sleep(Duration::from_millis(5));
            }
            // SAFETY: a signal to the child just started, which has not been waited for.
            unsafe { libc::kill(child.id() as i32, signal) };
            assert!(child.wait().unwrap().success(), "signal {signal} ended the process");
            let saved = Meeting::load(&dir.join("a.md")).unwrap();
            assert_eq!(saved.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["said before", "the last words"]);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Taken out of the settings file while something is being written: the next request is not
    /// sent. A child, because PATH and the settings file belong to the whole process.
    fn stopping(test: &str, body: impl Fn(&Path)) {
        use std::os::unix::fs::PermissionsExt;
        const DIR: &str = "HUSHNOTE_TEST_STOPPING_DIR";
        let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("hushnote-test-{test}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            // Each call leaves the file as `next.json` says, if there is one.
            let script = "#!/bin/sh\ncd \"$HUSHNOTE_TEST_STOPPING_DIR\"\nbasename \"$0\" >> calls\ncat > /dev/null\n[ -e next.json ] && mv next.json config.json\n[ -e hang ] && echo $$ >> pids && exec sleep 60\necho '{\"type\":\"result\",\"is_error\":false,\"result\":\"- from claude\"}'\n";
            for name in ["claude", "codex"] {
                std::fs::write(dir.join("bin").join(name), script).unwrap();
                std::fs::set_permissions(dir.join("bin").join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([&format!("ui::tests::{test}"), "--exact"])
                .env(DIR, &dir)
                .env("HUSHNOTE_TEST_CONFIG", dir.join("config.json"))
                .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
                .status()
                .unwrap();
            assert!(status.success());
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        body(&dir);
    }

    fn calls(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls")).unwrap_or_default().lines().count()
    }

    fn claude_and(accepted: &[&str]) -> String {
        serde_json::json!({ "summaries": "claude", "accepted_destinations": accepted }).to_string()
    }

    fn long_session(tag: &str) -> (Ui, PathBuf) {
        let (mut ui, notes) = ui_with_session(tag);
        ui.meetings[0].summary = "- the old one".into();
        ui.meetings[0].lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "word ".repeat(1_000) }; 6];
        ui.save(0);
        (ui, notes)
    }

    /// Writes the summary and its title.
    fn write_summary(ui: &mut Ui) {
        ui.summarize();
        assert!(ui.summarizing.is_some() && ui.question.is_none(), "it was accepted when it started");
        let started = Instant::now();
        // The thread drops its `wake` when it is done with the title too.
        while Arc::strong_count(&ui.wake) > 1 {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        ui.drain();
    }

    #[test]
    fn a_permission_taken_out_stops_a_summary_in_parts() {
        stopping("a_permission_taken_out_stops_a_summary_in_parts", |dir| {
            let path = dir.join("config.json");
            let cloud = |url: &str, accepted: &[&str]| serde_json::json!({ "llm_url": url, "llm_model": "x:cloud", "accepted_destinations": accepted }).to_string();
            let got = Arc::new(AtomicU64::new(0));
            let (seen, file, without) = (got.clone(), path.clone(), cloud("http://127.0.0.1:9/v1", &[]));
            let answer = llm::tests::stream("data: {\"choices\":[{\"delta\":{\"content\":\"- new\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into());
            let url = llm::tests::serve_and(vec![answer; 20], move |n| {
                seen.store(n as u64, Ordering::SeqCst);
                std::fs::write(&file, &without).unwrap();
            });
            std::fs::write(&path, cloud(&url, &["ollama-cloud"])).unwrap();
            let (mut ui, notes) = long_session("stop-parts");
            write_summary(&mut ui);
            assert_eq!(got.load(Ordering::SeqCst), 1, "parts sent");
            assert_eq!(ui.status, Some(("Stopped. You no longer allow sending your text to Ollama's servers.".into(), true)));
            let saved = Meeting::load(&ui.meetings[0].file).unwrap();
            assert_eq!((saved.summary.as_str(), saved.lines.len()), ("- the old one", 6), "what was there stays");
            ui.summarize();
            assert!(ui.question.is_some(), "the next time it asks");
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn a_permission_taken_out_stops_the_title() {
        stopping("a_permission_taken_out_stops_the_title", |dir| {
            std::fs::write(dir.join("config.json"), claude_and(&["claude"])).unwrap();
            let (mut ui, notes) = long_session("stop-title");
            std::fs::write(dir.join("next.json"), claude_and(&[])).unwrap();
            write_summary(&mut ui);
            assert_eq!(calls(dir), 1, "no title was asked for");
            assert_eq!(Meeting::load(&ui.meetings[0].file).unwrap().summary, "- from claude", "the summary was whole");
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    /// The text of the question on the Summary view, above the one about sending.
    fn waiting_says(rt: &rune::Runtime<Ui>) -> String {
        let mut texts = rt.elements().into_iter().filter_map(|e| e.text);
        texts.find(|t| t.ends_with("waiting for your answer.")).expect("the question is on screen")
    }

    #[test]
    fn the_waiting_summary_says_the_transcript_is_saved_only_when_it_is() {
        let (mut ui, dir) = ui_with_session("waiting-unsaved");
        (ui.config.summaries, ui.config.llm_url) = (Summaries::Local, DEMO_HOST.into());
        ui.meetings[0].summary.clear();
        let file = ui.meetings[0].file.clone();
        let folder = file.parent().unwrap().to_path_buf();
        let writable = |mode| std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
        writable(0o555);
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: file.clone() };
        let line = Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() };
        ui.events.0.send(Event::Line(line)).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        let mut rt = window(|_| ());
        change(&mut rt, |s| *s = ui);
        assert!(rt.state.asks_in_summary() && rt.state.unsaved.contains(&file));
        assert_eq!(waiting_says(&rt), "The summary is waiting for your answer.");
        assert!(rt.state.footer_message().unwrap().0.starts_with(SAVE_FAILED), "the footer says why");
        // What counts is the save, not the warning: it can be dismissed.
        change(&mut rt, |s| s.status = None);
        assert_eq!(waiting_says(&rt), "The summary is waiting for your answer.");
        // The next try works, without anybody touching the window.
        writable(0o755);
        // A resting window is only drawn again if `poll` says that something changed.
        rt.update(|s, tx| assert!(poll(s, s.now + AUTOSAVE_S + 1.0, tx), "the saved session is not drawn"));
        later(&mut rt);
        assert!(rt.state.unsaved.is_empty());
        assert_eq!(Meeting::load(&file).unwrap().lines.len(), 1);
        assert_eq!(waiting_says(&rt), "The transcript is saved. The summary is waiting for your answer.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A recording that ended while Codex was the service and wasn't accepted: the summary waits.
    fn waiting_window(dir: &Path, accepted: &[&str]) -> (rune::Runtime<Ui>, PathBuf) {
        let config = serde_json::json!({ "summaries": "codex", "accepted_destinations": accepted });
        std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
        let _ = std::fs::remove_file(dir.join("calls"));
        let (mut ui, notes) = ui_with_session("waiting-menu");
        ui.meetings[0].summary.clear();
        ui.meetings[0].lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "said out loud".into() }];
        ui.save(0);
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: ui.meetings[0].file.clone() };
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(ui.asks_in_summary());
        let mut rt = window(|_| ());
        change(&mut rt, |s| *s = ui);
        (rt, notes)
    }

    /// Picks the row of the menu as a person would, from the chip under the question.
    fn pick_in_menu(rt: &mut rune::Runtime<Ui>, row: &str) {
        tab_to(rt, "summaries");
        press(rt, rune::Key::Enter);
        for _ in 0..4 {
            if focused(rt).as_deref() == Some(row) {
                break;
            }
            press(rt, rune::Key::Down);
        }
        assert_eq!(focused(rt).as_deref(), Some(row));
        press(rt, rune::Key::Enter);
    }

    fn button_says(rt: &rune::Runtime<Ui>, key: &str) -> String {
        let button = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key));
        button.and_then(|e| e.label).unwrap_or_else(|| panic!("no {key} on screen"))
    }

    fn yes_says(rt: &rune::Runtime<Ui>) -> String {
        button_says(rt, "send-yes")
    }

    fn press_on(rt: &mut rune::Runtime<Ui>, key: &str) {
        tab_to(rt, key);
        press(rt, rune::Key::Enter);
    }

    const OLD: &str = "- the old one";
    const OUTSIDE: &str = "- written outside";

    /// A class with a summary and review questions, and Claude accepted.
    fn rewriting(dir: &Path) -> (Ui, PathBuf) {
        std::fs::write(dir.join("config.json"), claude_and(&["claude"])).unwrap();
        let (mut ui, notes) = ui_with_session("rewriting");
        ui.config = Config::load().0;
        ui.config.notes_dir = notes.clone();
        let m = &mut ui.meetings[0];
        (m.mode, m.title, m.summary) = (Mode::Class, "Limits".into(), OLD.into());
        m.review = vec![Card { question: "old?".into(), answer: "yes".into() }];
        m.lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "said out loud".into() }];
        ui.save(0);
        store::list(&notes); // opened by the app: gone, it isn't created again
        (ui, notes)
    }

    /// Another program changes the file.
    fn edit_outside(file: &Path, edit: impl Fn(&mut Meeting)) {
        let mut m = Meeting::load(file).unwrap();
        edit(&mut m);
        m.save().unwrap();
    }

    fn autosave_now(ui: &mut Ui) {
        ui.dirty = Some(ui.now - AUTOSAVE_S);
        ui.autosave(ui.now);
    }

    /// Takes what was written: until then, for the window it is still being written.
    fn take_written(ui: &mut Ui) {
        let started = Instant::now();
        while Arc::strong_count(&ui.wake) > 1 {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
        ui.drain();
        assert!(!ui.writing());
    }

    /// The conflict copies in the folder.
    fn conflicts(notes: &Path) -> Vec<Meeting> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(notes).unwrap().map(|e| e.unwrap().path()).filter(|p| p.to_string_lossy().contains("(conflict)")).collect();
        files.sort();
        files.iter().map(|f| Meeting::load(f).unwrap()).collect()
    }

    fn says_both_kept(ui: &Ui) -> bool {
        ui.status.as_ref().is_some_and(|s| s.1 && s.0.contains(BOTH_KEPT) && s.0.contains("(conflict).md"))
    }

    #[test]
    fn a_summary_written_outside_while_a_new_one_is_written_is_kept() {
        stopping("a_summary_written_outside_while_a_new_one_is_written_is_kept", |dir| {
            for (open, taken_in) in [(true, true), (true, false), (false, true), (false, false)] {
                let name = format!("open: {open}, taken in: {taken_in}");
                let (mut ui, notes) = rewriting(dir);
                let file = ui.meetings[0].file.clone();
                ui.summarize();
                if !open && !taken_in {
                    ui.go_home();
                }
                edit_outside(&file, |m| m.summary = OUTSIDE.into());
                if taken_in {
                    if open {
                        autosave_now(&mut ui);
                    } else {
                        ui.go_home();
                    }
                }
                assert_eq!(ui.meetings[0].summary, if taken_in { OUTSIDE } else { OLD }, "{name}");
                assert_eq!(ui.selected.is_some(), open, "{name}");
                let theirs = std::fs::read_to_string(&file).unwrap();
                take_written(&mut ui);
                assert_eq!(Meeting::load(&file).unwrap().summary, "- from claude", "{name}");
                let copies = conflicts(&notes);
                assert_eq!(copies.len(), 1, "{name}");
                assert_eq!(copies[0].source, theirs, "{name}: the whole file, as it was");
                assert!(says_both_kept(&ui), "{name}: {:?}", ui.status);
                // Once: neither the next save nor the next rewrite leaves another.
                ui.select(0);
                autosave_now(&mut ui);
                write_summary(&mut ui);
                assert_eq!(conflicts(&notes).len(), 1, "{name}");
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    #[test]
    fn rewriting_a_summary_nobody_changed_leaves_no_copy() {
        stopping("rewriting_a_summary_nobody_changed_leaves_no_copy", |dir| {
            type During = fn(&mut Ui, &Path);
            let cases: [(&str, During); 5] = [
                ("nothing", |_, _| ()),
                ("an autosave", |ui, _| autosave_now(ui)),
                ("only the notes changed outside", |ui, file| {
                    edit_outside(file, |m| m.notes = "notes from outside".into());
                    autosave_now(ui);
                    assert_eq!(ui.meetings[0].notes, "notes from outside");
                }),
                ("notes typed here", |ui, _| {
                    ui.notes = TextEdit::new("typed here");
                    ui.meetings[0].notes = "typed here".into();
                    autosave_now(ui);
                }),
                ("the same summary as the new one", |ui, file| {
                    edit_outside(file, |m| m.summary = "- from claude".into());
                    autosave_now(ui);
                }),
            ];
            // As it is in memory, which reading the file back trims and cleans.
            for old in ["- [ ] a task\n\n", "a <!-- hushnote:notes --> pasted"] {
                for (name, during) in cases {
                    let (mut ui, notes) = rewriting(dir);
                    let file = ui.meetings[0].file.clone();
                    ui.meetings[0].summary = old.into();
                    ui.save(0);
                    ui.summarize();
                    ui.toggle_task(0, 0);
                    during(&mut ui, &file);
                    take_written(&mut ui);
                    assert_eq!(Meeting::load(&file).unwrap().summary, "- from claude", "{name}");
                    assert!(conflicts(&notes).is_empty() && ui.status.is_none(), "{name}: {:?}", ui.status);
                    let _ = std::fs::remove_dir_all(&notes);
                }
            }
        });
    }

    #[test]
    fn a_summary_from_outside_is_kept_when_the_save_of_the_new_one_fails() {
        stopping("a_summary_from_outside_is_kept_when_the_save_of_the_new_one_fails", |dir| {
            let (mut ui, notes) = rewriting(dir);
            let (file, moved) = (ui.meetings[0].file.clone(), notes.with_extension("moved"));
            ui.summarize();
            edit_outside(&file, |m| m.summary = OUTSIDE.into());
            autosave_now(&mut ui);
            std::fs::rename(&notes, &moved).unwrap();
            take_written(&mut ui);
            assert!(ui.unsaved.contains(&file) && !notes.exists());
            let rescued = ui.meetings[0].rescued.clone().expect("a copy");
            assert_eq!(Meeting::load(&rescued).unwrap().summary, "- from claude");
            assert_eq!(Meeting::load(&moved.join(file.file_name().unwrap())).unwrap().summary, OUTSIDE);
            autosave_now(&mut ui);
            assert!(ui.unsaved.contains(&file), "it fails again");
            // The folder is back.
            std::fs::rename(&moved, &notes).unwrap();
            autosave_now(&mut ui);
            assert_eq!(Meeting::load(&file).unwrap().summary, "- from claude");
            assert_eq!(conflicts(&notes).iter().map(|m| m.summary.as_str()).collect::<Vec<_>>(), [OUTSIDE]);
            assert!(says_both_kept(&ui) && ui.unsaved.is_empty() && !rescued.exists(), "{:?}", ui.status);
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn a_summary_from_outside_stays_when_the_new_one_is_canceled_or_fails() {
        let (mut ui, dir) = ui_with_session("outside-dropped");
        let file = ui.meetings[0].file.clone();
        for canceled in [true, false] {
            (ui.summarizing, ui.summary_job) = (Some(file.clone()), Job::default());
            ui.summary_before = ui.meetings[0].canonical().summary;
            edit_outside(&file, |m| m.summary = format!("- outside, {canceled}"));
            ui.save(0);
            if canceled {
                ui.summary_job.cancel();
            }
            let result = if canceled { Ok("too late".into()) } else { Err("model gone".into()) };
            ui.llm.0.send(LlmMsg::Done(file.clone(), result, "Test".into())).unwrap();
            ui.drain();
            assert_eq!(Meeting::load(&file).unwrap().summary, format!("- outside, {canceled}"));
            assert!(conflicts(&dir).is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn review_questions_written_outside_while_new_ones_are_written_are_kept() {
        let card = |q: &str| vec![Card { question: q.into(), answer: "yes".into() }];
        stopping("review_questions_written_outside_while_new_ones_are_written_are_kept", |dir| {
            for outside in [true, false] {
                let (mut ui, notes) = rewriting(dir);
                let file = ui.meetings[0].file.clone();
                ui.generate_review();
                assert!(ui.reviewing.is_some());
                take_written(&mut ui); // the command here writes no questions
                ui.clear_status();
                ui.reviewing = Some(file.clone());
                if outside {
                    edit_outside(&file, |m| m.review = card("outside?"));
                }
                autosave_now(&mut ui);
                ui.llm.0.send(LlmMsg::Review(file.clone(), Ok(card("new?")))).unwrap();
                ui.drain();
                assert_eq!(Meeting::load(&file).unwrap().review, card("new?"));
                let copies: Vec<_> = conflicts(&notes).into_iter().map(|m| m.review).collect();
                assert_eq!(copies, if outside { vec![card("outside?")] } else { vec![] });
                assert_eq!(says_both_kept(&ui), outside);
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    #[test]
    fn an_answer_keeps_the_questions_written_outside_meanwhile() {
        let (mut ui, dir) = ui_with_session("outside-ask");
        let file = ui.meetings[0].file.clone();
        let turn = |q: &str| Turn { question: q.into(), answer: "yes".into(), scope: String::new() };
        ui.asking = Some(Asking { file: file.clone(), question: "here?".into(), scope: String::new(), partial: String::new() });
        edit_outside(&file, |m| m.questions = vec![turn("outside?")]);
        ui.save(0);
        ui.llm.0.send(LlmMsg::Asked(file.clone(), Ok("yes".into()))).unwrap();
        ui.drain();
        assert_eq!(Meeting::load(&file).unwrap().questions, [turn("outside?"), turn("here?")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Lets the summary and its title finish.
    fn finish(rt: &mut rune::Runtime<Ui>) {
        let started = Instant::now();
        while rt.state.writing() {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
            later(rt);
        }
    }

    /// The Summary view of a session with this summary, and Claude chosen but not accepted.
    fn summary_window(dir: &Path, summary: &str) -> (rune::Runtime<Ui>, PathBuf) {
        std::fs::write(dir.join("config.json"), claude_and(&[])).unwrap();
        let _ = std::fs::remove_file(dir.join("calls"));
        let (mut ui, notes) = ui_with_session("summary-view");
        ui.meetings[0].summary = summary.into();
        ui.meetings[0].lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "said out loud".into() }];
        ui.save(0);
        ui.view = View::Summary;
        let mut rt = window(|_| ());
        change(&mut rt, |s| *s = ui);
        (rt, notes)
    }

    #[test]
    fn allowing_another_service_in_the_menu_writes_the_waiting_summary() {
        stopping("allowing_another_service_in_the_menu_writes_the_waiting_summary", |dir| {
            let there: fn(&mut Ui) = |_| ();
            // Ollama on another computer, which stopped answering after the recording.
            let gone: fn(&mut Ui) = |s| {
                (s.config.summaries, s.config.llm_url) = (Summaries::Local, DEMO_HOST.into());
                s.llm_state = Some(ollama::State::NotRunning);
                assert!(s.summaries_need_setup());
            };
            for (name, arrange) in [("waiting for Codex", there), ("waiting for a service that is gone", gone)] {
                let (mut rt, notes) = waiting_window(dir, &[]);
                change(&mut rt, arrange);
                change(&mut rt, |s| s.pick_summaries(Summaries::Claude));
                assert_eq!(yes_says(&rt), "Allow and write summary", "{name}");
                assert_eq!((focused(&rt).as_deref(), calls(dir)), (Some("send-no"), 0), "{name}");
                press_on(&mut rt, "send-yes");
                finish(&mut rt);
                let by = std::fs::read_to_string(dir.join("calls")).unwrap();
                assert!(!by.is_empty() && by.lines().all(|command| command == "claude"), "{name}: {by}");
                assert_eq!(rt.state.config.summaries, Summaries::Claude);
                assert_eq!(Meeting::load(&rt.state.meetings[0].file).unwrap().summary, "- from claude", "{name}");
                assert!(rt.state.waiting.is_empty());
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    #[test]
    fn a_summary_written_outside_while_the_question_is_open_is_not_replaced() {
        stopping("a_summary_written_outside_while_the_question_is_open_is_not_replaced", |dir| {
            type Open = fn(&Path) -> (rune::Runtime<Ui>, PathBuf);
            let write: Open = |dir| {
                let (mut rt, notes) = summary_window(dir, "");
                press_on(&mut rt, "summarize");
                (rt, notes)
            };
            let rewrite: Open = |dir| {
                let (mut rt, notes) = summary_window(dir, "- the old one");
                press_on(&mut rt, "resummarize");
                (rt, notes)
            };
            let menu: Open = |dir| {
                let (mut rt, notes) = waiting_window(dir, &[]);
                pick_in_menu(&mut rt, "summaries-claude");
                (rt, notes)
            };
            let cases = [("Write summary", write, true), ("Rewrite summary", rewrite, true), ("the menu", menu, true), ("before the autosave", write, false)];
            for (name, open, autosaved) in cases {
                let (mut rt, notes) = open(dir);
                assert_eq!(yes_says(&rt), "Allow and write summary", "{name}");
                let file = rt.state.meetings[0].file.clone();
                let mut outside = Meeting::load(&file).unwrap();
                outside.summary = "- written outside".into();
                outside.save().unwrap();
                if autosaved {
                    // The autosave takes it in with the question still open.
                    change(&mut rt, |s| {
                        s.dirty = Some(s.now - AUTOSAVE_S);
                        s.autosave(s.now);
                    });
                    assert_eq!(yes_says(&rt), "Allow", "{name}");
                }
                press_on(&mut rt, "send-yes");
                assert!(rt.state.accepted() && rt.state.summarizing.is_none() && calls(dir) == 0, "{name}");
                assert_eq!(Meeting::load(&file).unwrap().summary, "- written outside", "{name}");
                let _ = std::fs::remove_dir_all(&notes);
            }
            // The same summary as when it was asked is written over.
            let (mut rt, notes) = rewrite(dir);
            press_on(&mut rt, "send-yes");
            finish(&mut rt);
            assert_eq!(Meeting::load(&rt.state.meetings[0].file).unwrap().summary, "- from claude");
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn the_summary_view_only_says_it_writes_when_it_will() {
        stopping("the_summary_view_only_says_it_writes_when_it_will", |dir| {
            let (mut rt, notes) = waiting_window(dir, &[]);
            assert_eq!(button_says(&rt, "waiting-yes"), "Allow and write summary");
            change(&mut rt, |s| s.summarizing = Some("/elsewhere.md".into()));
            assert_eq!(button_says(&rt, "waiting-yes"), "Allow");
            press_on(&mut rt, "waiting-yes");
            assert!(rt.state.accepted() && rt.state.question.is_none() && calls(dir) == 0);
            assert_eq!(rt.state.summarizing, Some("/elsewhere.md".into()));
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn picking_the_chosen_service_in_the_menu_writes_the_waiting_summary() {
        stopping("picking_the_chosen_service_in_the_menu_writes_the_waiting_summary", |dir| {
            let (mut rt, notes) = waiting_window(dir, &[]);
            change(&mut rt, |s| s.config.summaries = Summaries::Claude);
            pick_in_menu(&mut rt, "summaries-claude");
            assert_eq!(yes_says(&rt), "Allow and write summary");
            press_on(&mut rt, "send-yes");
            finish(&mut rt);
            let by = std::fs::read_to_string(dir.join("calls")).unwrap();
            assert!(!by.is_empty() && by.lines().all(|command| command == "claude"), "{by}");
            assert_eq!(Meeting::load(&rt.state.meetings[0].file).unwrap().summary, "- from claude");
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn the_waiting_summary_does_not_say_saved_when_the_file_is_gone() {
        stopping("the_waiting_summary_does_not_say_saved_when_the_file_is_gone", |dir| {
            let deleted: fn(&Path) = |file| std::fs::remove_file(file).unwrap();
            let moved: fn(&Path) = |file| std::fs::rename(file, file.with_extension("bak")).unwrap();
            for gone in [deleted, moved] {
                let (mut rt, notes) = waiting_window(dir, &[]);
                assert_eq!(waiting_says(&rt), "The transcript is saved. The summary is waiting for your answer.");
                gone(&rt.state.meetings[0].file);
                // In the app, coming back to the window draws it again (`on_focus`).
                change(&mut rt, |_| ());
                assert!(rt.state.unsaved.is_empty());
                assert_eq!(waiting_says(&rt), "The summary is waiting for your answer.");
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    #[test]
    fn the_question_before_a_summary_says_that_it_writes_it() {
        stopping("the_question_before_a_summary_says_that_it_writes_it", |dir| {
            let (mut rt, notes) = summary_window(dir, "- the old one");
            press_on(&mut rt, "resummarize");
            assert_eq!(yes_says(&rt), "Allow and write summary");
            change(&mut rt, |s| s.summarizing = Some("/elsewhere.md".into()));
            assert_eq!(yes_says(&rt), "Allow");
            change(&mut rt, |s| s.summarizing = None);
            for then in [Then::Ask, Then::Review] {
                change(&mut rt, |s| {
                    s.question = None;
                    s.may_send(then);
                });
                assert_eq!(yes_says(&rt), "Allow");
            }
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn closing_the_menu_question_without_a_yes_keeps_the_summary_waiting() {
        stopping("closing_the_menu_question_without_a_yes_keeps_the_summary_waiting", |dir| {
            let not_now: fn(&mut rune::Runtime<Ui>) = |rt| {
                tab_to(rt, "send-no");
                press(rt, rune::Key::Enter);
            };
            let escape: fn(&mut rune::Runtime<Ui>) = |rt| press(rt, rune::Key::Escape);
            let outside: fn(&mut rune::Runtime<Ui>) = |rt| {
                rt.pointer_move(5.0, 5.0);
                rt.pointer_down(5.0, 5.0);
                rt.pointer_up(5.0, 5.0);
                later(rt);
            };
            for (how, close) in [("Not now", not_now), ("Escape", escape), ("a click outside", outside)] {
                let (mut rt, notes) = waiting_window(dir, &[]);
                pick_in_menu(&mut rt, "summaries-claude");
                close(&mut rt);
                let s = &rt.state;
                assert!(s.question.is_none() && s.summarizing.is_none() && s.asks_in_summary(), "{how}");
                assert!(s.config.summaries == Summaries::Codex && s.config.accepted_destinations.is_empty(), "{how}");
                assert_eq!(calls(dir), 0, "{how}");
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    #[test]
    fn an_accepted_service_picked_in_the_menu_sends_nothing() {
        stopping("an_accepted_service_picked_in_the_menu_sends_nothing", |dir| {
            let (mut rt, notes) = waiting_window(dir, &["claude"]);
            pick_in_menu(&mut rt, "summaries-claude");
            let s = &rt.state;
            assert!(s.question.is_none() && s.summarizing.is_none() && s.config.summaries == Summaries::Claude);
            assert_eq!(calls(dir), 0);
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn the_menu_question_only_writes_the_waiting_summary_of_the_open_session() {
        stopping("the_menu_question_only_writes_the_waiting_summary_of_the_open_session", |dir| {
            type Case = (&'static str, fn(&mut Ui), Summaries);
            let cases: [Case; 6] = [
                ("on Home", |s| s.go_home(), Summaries::Claude),
                ("in another session", |s| {
                    let mut other = Meeting::new(&s.config.notes_dir, Mode::Meeting);
                    other.file = s.config.notes_dir.join("other.md");
                    other.notes = "other notes".into();
                    other.save().unwrap();
                    s.meetings.push(other);
                    s.select(1);
                }, Summaries::Claude),
                ("after Not now", |s| s.waiting.clear(), Summaries::Claude),
                ("with a summary there already", |s| s.meetings[0].summary = "- written outside".into(), Summaries::Claude),
                ("while another summary is written", |s| s.summarizing = Some("/elsewhere.md".into()), Summaries::Claude),
                ("while it records again", |s| s.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: s.meetings[0].file.clone() }, Summaries::Claude),
            ];
            for (name, arrange, picked) in cases {
                let (mut rt, notes) = waiting_window(dir, &[]);
                let file = rt.state.meetings[0].file.clone();
                change(&mut rt, arrange);
                let (waiting, summarizing) = (rt.state.waiting.contains(&file), rt.state.summarizing.clone());
                change(&mut rt, |s| s.pick_summaries(picked));
                assert_eq!(yes_says(&rt), "Allow", "{name}");
                tab_to(&mut rt, "send-yes");
                press(&mut rt, rune::Key::Enter);
                let s = &rt.state;
                assert!(s.question.is_none() && s.config.summaries == picked, "{name}: only the service changes");
                assert_eq!((s.waiting.contains(&file), &s.summarizing), (waiting, &summarizing), "{name}");
                assert_eq!(calls(dir), 0, "{name}");
                let _ = std::fs::remove_dir_all(&notes);
            }
        });
    }

    /// `hushnote transcribe --summarize` reads the settings before it transcribes.
    #[test]
    fn a_permission_taken_out_stops_the_command_line() {
        stopping("a_permission_taken_out_stops_the_command_line", |dir| {
            std::fs::write(dir.join("config.json"), claude_and(&["claude"])).unwrap();
            let config = Config::load().0;
            std::fs::write(dir.join("config.json"), claude_and(&[])).unwrap();
            let result = Llm::from_config(&config).summarize("notes", &[], |_| {});
            assert_eq!((result, calls(dir)), (Err("Stopped. You no longer allow sending your text to Anthropic.".into()), 0));
        });
    }

    /// The file is damaged, so what is accepted in the app can't be saved: it still counts, also
    /// once the file is good again. When it gets to the file, it can be taken out like the rest.
    #[test]
    fn a_permission_that_could_not_be_saved_still_counts() {
        stopping("a_permission_that_could_not_be_saved_still_counts", |dir| {
            let path = dir.join("config.json");
            std::fs::write(&path, claude_and(&[])).unwrap();
            let (mut ui, notes) = long_session("stop-unsaved");
            std::fs::write(&path, "{").unwrap();
            ui.summarize();
            ui.question.take().unwrap().to.accept(&mut ui.config.accepted_destinations);
            assert!(!ui.save_config());
            write_summary(&mut ui);
            assert_eq!(calls(dir), 2, "the summary and its title");
            std::fs::write(&path, claude_and(&[])).unwrap();
            write_summary(&mut ui);
            assert_eq!(calls(dir), 4);
            assert!(ui.save_config());
            std::fs::write(dir.join("next.json"), claude_and(&[])).unwrap();
            write_summary(&mut ui);
            assert_eq!(calls(dir), 5);
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    /// Runs itself again as a child whose `claude`, `codex` and `opencode` only write down that
    /// they were called: PATH and the settings file belong to the whole process.
    #[test]
    fn nothing_is_sent_before_its_destination_is_accepted() {
        use std::os::unix::fs::PermissionsExt;
        const DIR: &str = "HUSHNOTE_TEST_SENDING_DIR";
        let Some(dir) = std::env::var_os(DIR).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("hushnote-test-sending-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("bin")).unwrap();
            for name in ["claude", "codex", "opencode"] {
                // OpenCode is asked for its version first, and answers in events.
                let answer = if name == "opencode" {
                    r#"{"type":"text","part":{"text":"- from opencode"}} {"type":"step_finish","part":{"reason":"stop"}}"#.replace("}} {", "}}\n{")
                } else if name == "claude" {
                    r#"{"type":"result","is_error":false,"result":"- from claude"}"#.into()
                } else {
                    format!("- from {name}")
                };
                let script = format!(
                    "#!/bin/sh\n[ \"$1\" = --version ] && echo 'opencode v2.5.1' && exit\necho {name} >> '{}'\ncat > /dev/null\necho '{answer}'\n",
                    dir.join("calls").display()
                );
                std::fs::write(dir.join("bin").join(name), script).unwrap();
                std::fs::set_permissions(dir.join("bin").join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["ui::tests::nothing_is_sent_before_its_destination_is_accepted", "--exact"])
                .env(DIR, &dir)
                .env("HUSHNOTE_TEST_CONFIG", dir.join("config.json"))
                .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
                .status()
                .unwrap();
            assert!(status.success());
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let calls = || -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_to_string(dir.join("calls")).unwrap_or_default().lines().map(str::to_string).collect();
            names.sort();
            names.dedup();
            names
        };
        let work = |ui: &mut Ui| {
            let started = Instant::now();
            while ui.writing() {
                assert!(started.elapsed() < Duration::from_secs(20));
                ui.drain();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let session = || {
            let (mut ui, notes) = ui_with_session("sending");
            ui.config.llm_url = "http://127.0.0.1:9/v1".into();
            ui.meetings[0].mode = Mode::Class;
            ui.meetings[0].summary.clear();
            ui.meetings[0].lines = vec![Line { speaker: Speaker::Me, t_ms: 0, text: "said out loud".into() }];
            ui.save(0);
            (ui, notes)
        };
        let mut called: Vec<String> = Vec::new();
        for (provider, name) in [(Summaries::Claude, "claude"), (Summaries::Codex, "codex"), (Summaries::OpenCode, "opencode")] {
            // Picking it asks, and a no leaves what there was.
            let (mut ui, notes) = session();
            ui.config.summaries = Summaries::Local;
            ui.pick_summaries(provider);
            assert!(ui.question.is_some(), "{name}: accepting another service is not accepting this one");
            assert_eq!(ui.config.summaries, Summaries::Local);
            ui.answer_question(false);
            assert!(ui.question.is_none() && ui.config.summaries == Summaries::Local && !Destination::of(provider, &ui.config).accepted(&ui.config.accepted_destinations));

            // Somebody who had it chosen before the question existed. Each way of sending asks.
            ui.config.summaries = provider;
            for send in [Ui::summarize, Ui::ask, Ui::generate_review] {
                ui.ask_input = TextEdit::new("what was said?");
                send(&mut ui);
                assert!(ui.question.is_some(), "{name}");
                ui.answer_question(false);
                work(&mut ui);
                assert_eq!(ui.ask_input.text, "what was said?", "the question stays in the box");
            }
            // The recording ends: all is saved and the summary waits, also after looking elsewhere.
            let file = ui.meetings[0].file.clone();
            ui.view = View::Transcript;
            ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: file.clone() };
            ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 500, text: "the last words".into() })).unwrap();
            ui.events.0.send(Event::Finished).unwrap();
            ui.drain();
            work(&mut ui);
            assert_eq!(Meeting::load(&file).unwrap().lines.last().unwrap().text, "the last words");
            assert!(ui.waiting.contains(&file) && ui.question.is_none() && ui.view == View::Summary);
            ui.go_home();
            ui.select(0);
            assert!(ui.view == View::Summary);
            // Nor does whoever forgets to ask get past `Llm`.
            let error = Llm::from_config(&ui.config).summarize("notes", &[], |_| {}).unwrap_err();
            assert!(error.contains("Nothing was sent"), "{error}");
            assert_eq!(calls(), called, "{name}: nothing accepted, nothing called");

            // Yes: it goes on with what was asked for, and is remembered.
            ui.summarize();
            ui.answer_question(true);
            work(&mut ui);
            called.push(name.into());
            assert_eq!(calls(), called);
            if provider != Summaries::Codex {
                assert_eq!(Meeting::load(&ui.meetings[0].file).unwrap().summary, format!("- from {name}"));
            }
            assert!(ui.waiting.is_empty());
            let reopened = Ui::new(None);
            assert!(reopened.config.summaries == provider && reopened.accepted(), "{name}: asked once, also after a restart");
            // And the next recording is summarized by itself.
            ui.meetings[0].summary.clear();
            ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: ui.meetings[0].file.clone() };
            ui.events.0.send(Event::Finished).unwrap();
            ui.drain();
            assert!(ui.summarizing.is_some() && ui.question.is_none());
            work(&mut ui);

            // Taken out of the settings file by hand with the app open: each way of sending asks
            // again, and changing another setting doesn't put it back.
            let path = dir.join("config.json");
            let in_file = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()["accepted_destinations"].clone();
            let all = in_file();
            let mut edited: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            edited["accepted_destinations"].as_array_mut().unwrap().retain(|d| d != name);
            let without = edited["accepted_destinations"].clone();
            let before = std::fs::read(dir.join("calls")).unwrap();
            for send in [Ui::summarize, Ui::ask, Ui::generate_review, |ui: &mut Ui| ui.pick_summaries(ui.config.summaries)] {
                let mut open = Ui::new(None);
                assert!(open.accepted());
                (open.meetings, open.selected) = (ui.meetings.clone(), Some(0));
                open.ask_input = TextEdit::new("what was said?");
                std::fs::write(&path, edited.to_string()).unwrap();
                send(&mut open);
                assert!(open.question.is_some() && open.summarizing.is_none() && open.asking.is_none() && open.reviewing.is_none(), "{name}");
                open.answer_question(false);
                open.config.check_updates = !open.config.check_updates;
                assert!(open.save_config());
                assert_eq!(in_file(), without, "{name}");
                std::fs::write(&path, serde_json::json!({ "summaries": provider, "accepted_destinations": all }).to_string()).unwrap();
            }
            // Also at the end of a recording, where the summary waits.
            let file = ui.meetings[0].file.clone();
            let mut open = Ui::new(None);
            (open.meetings, open.selected) = (ui.meetings.clone(), Some(0));
            open.meetings[0].summary.clear();
            std::fs::write(&path, edited.to_string()).unwrap();
            open.rec = Rec::Finishing { offset_ms: 0, end_ms: 1000, file: file.clone() };
            open.events.0.send(Event::Finished).unwrap();
            open.drain();
            assert!(open.waiting.contains(&file) && open.question.is_none() && open.summarizing.is_none(), "{name}");
            assert_eq!(std::fs::read(dir.join("calls")).unwrap(), before, "{name}: nothing was sent");
            // Accepting it again is remembered.
            open.summarize();
            open.answer_question(true);
            work(&mut open);
            assert_ne!(std::fs::read(dir.join("calls")).unwrap(), before);
            assert!(Ui::new(None).accepted(), "{name}");
            let _ = std::fs::remove_dir_all(&notes);
        }
        // The provider that OpenCode's model names is another destination, and so is the next one.
        let (mut ui, notes) = session();
        assert!(ui.config.summaries == Summaries::OpenCode && ui.accepted());
        for model in ["anthropic/some-model", "openai/some-model"] {
            ui.config.summary_cli_model = model.into();
            let before = std::fs::read(dir.join("calls")).unwrap();
            ui.summarize();
            assert!(ui.question.is_some() && ui.summarizing.is_none(), "{model}");
            assert!(Llm::from_config(&ui.config).summarize("notes", &[], |_| {}).unwrap_err().contains("Nothing was sent"));
            assert_eq!(std::fs::read(dir.join("calls")).unwrap(), before);
            ui.answer_question(true);
            work(&mut ui);
            assert!(ui.accepted() && std::fs::read(dir.join("calls")).unwrap().len() > before.len());
        }
        let _ = std::fs::remove_dir_all(&notes);
        // Another computer is asked about like a service, once for each.
        let (mut ui, notes) = session();
        ui.config.summaries = Summaries::Local;
        assert!(ui.may_send(Then::Summarize), "this computer");
        for host in ["a.invalid", "b.invalid"] {
            ui.config.llm_url = format!("http://{host}/v1");
            assert!(!ui.may_send(Then::Switch), "{host}");
            ui.answer_question(true);
            assert!(ui.may_send(Then::Switch), "{host}");
        }
        let _ = std::fs::remove_dir_all(&notes);
    }

    #[test]
    fn the_texts_say_where_the_notes_go() {
        let (mut ui, dir) = ui_with_session("texts");
        let menu = |ui: &Ui| place_label(ui, Summaries::Local, &ui.destination());
        // An allowed copy of a cloud model looks local until Ollama is there to say otherwise.
        ui.config.accepted_destinations = vec!["ollama-cloud".into()];
        for state in [None, Some(ollama::State::NotRunning)] {
            ui.llm_state = state;
            for said in [sending(&ui), home_intro(&ui), summary_intro(&ui)] {
                assert!(said.contains("asks Ollama whether") && !said.contains("leave"), "not known yet: {said}");
            }
            assert_eq!(menu(&ui), "Asks Ollama first where the model runs");
        }
        ui.config.accepted_destinations.clear();
        ui.llm_state = Some(ollama::State::Ready);
        assert!(home_intro(&ui).contains("never leave your machine") && summary_intro(&ui).contains("Nothing leaves this computer."));
        assert_eq!(menu(&ui), "On this computer");
        assert_eq!((summaries_label(&ui).as_str(), sending(&ui).as_str()), ("Summary · Local", "Nothing leaves this computer."));
        ui.config.llm_url = "http://gpu-box.lan:11434/v1".into();
        assert_eq!(summaries_label(&ui), "Summary · Another computer");
        assert!(sending(&ui).contains("gpu-box.lan") && sending(&ui).contains("asks you"));
        ui.config.llm_model = "gpt-oss:120b-cloud".into();
        ui.llm_state = Some(ollama::State::Missing);
        let detail = llm_setup_detail(&ui);
        assert_eq!(detail.matches("which passes text to Ollama's servers").count(), 1, "{detail}");
        assert!(detail.starts_with("gpu-box.lan doesn't have this model yet."), "{detail}");
        ui.config.accepted_destinations = vec!["ollama-cloud:gpu-box.lan".into()];
        let detail = llm_setup_detail(&ui);
        assert_eq!(detail.matches("which passes text to Ollama's servers").count(), 1, "{detail}");
        ui.config.llm_model = "my-notes".into();
        ui.llm_runs_elsewhere = true;
        assert_eq!(ui.destination().label(), "Sent to gpu-box.lan (which passes text to Ollama's servers)");
        ui.config.summaries = Summaries::Claude;
        ui.config.accepted_destinations = vec!["claude".into()];
        assert_eq!(sending(&ui), "Your transcript and notes are sent to Anthropic.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_of_a_cloud_model_is_asked_about_and_named() {
        stopping("a_copy_of_a_cloud_model_is_asked_about_and_named", |dir| {
            let url = llm::tests::serve_shown(vec![String::new()], r#"{"remote_host":"https://ollama.com"}"#, Duration::ZERO, |_| {});
            let config = serde_json::json!({ "llm_url": url, "llm_model": "my-notes" }).to_string();
            std::fs::write(dir.join("config.json"), config).unwrap();
            let (mut ui, notes) = long_session("copy");
            // Hushnote was opened before Ollama: the first try is refused, and the next one asks.
            ui.llm_state = Some(ollama::State::NotRunning);
            write_summary(&mut ui);
            assert!(ui.status.as_ref().is_some_and(|s| s.0.starts_with("Nothing was sent")), "{:?}", ui.status);
            ui.summarize();
            assert!(ui.question.take().is_some_and(|q| q.to.name().contains("Ollama's servers")));
            // Coming back from another service: Allow never says that nothing leaves.
            ui.config.summaries = Summaries::Claude;
            ui.pick_summaries(Summaries::Local);
            ui.answer_question(true);
            let said = ui.status.clone().unwrap().0;
            assert!(said.contains("sent to Ollama's servers"), "{said}");
            let _ = std::fs::remove_dir_all(&notes);
        });
    }

    #[test]
    fn quitting_does_not_wait_forever_nor_after_closing_again() {
        let (mut ui, dir) = recording_ui("quit-limit");
        ui.meetings[0].notes = "typed".into();
        ui.notes = TextEdit::new("typed");
        let started = Instant::now();
        ui.finish(Duration::from_millis(100)); // a transcript that never ends
        assert!(started.elapsed() >= Duration::from_millis(100));
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().notes, "typed");
        // Closed once and the desktop goes away: it still waits. Closed again: it doesn't.
        ui.closing = None;
        assert!(!ui.close_requested());
        let started = Instant::now();
        ui.finish(Duration::from_millis(100));
        assert!(started.elapsed() >= Duration::from_millis(100));
        let started = Instant::now();
        assert!(ui.close_requested(), "closing again");
        ui.finish(QUIT_WAIT);
        assert!(started.elapsed() < QUIT_WAIT / 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_first_phrase_of_a_new_session_is_written_right_away() {
        let (mut ui, dir) = recording_ui("first-line");
        let mut tx = Tx::default();
        ui.now = 100.0;
        hear(&mut ui, "first");
        poll(&mut ui, 100.0, &mut tx);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().lines.len(), 1);
        hear(&mut ui, "second");
        poll(&mut ui, 101.0, &mut tx);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().lines.len(), 1, "the rest at the usual interval");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_that_could_not_save_only_ends_when_closed_again() {
        let (mut ui, dir) = ui_with_session("close-unsaved");
        let blocker = dir.join("blocked");
        let block = |ui: &mut Ui| {
            std::fs::write(&blocker, "a file where a folder should be").unwrap();
            ui.meetings[0].file = blocker.join("a.md");
            ui.meetings[0].source.clear();
        };
        block(&mut ui);
        assert!(!ui.close_requested());
        for t in [0.0, 1.0, 2.0 * CLOSE_MAX_S] {
            assert!(!ui.close_due(t));
            assert_eq!(ui.status, Some((ui.close_message(), true)), "keeps saying what closing again does");
            assert!(ui.status.as_ref().unwrap().0.contains(&tilde(&crate::config::unsaved_dir())), "and where the copy is");
        }
        assert_eq!(ui.autosave(AUTOSAVE_S), Some(AUTOSAVE_S), "keeps trying by itself");
        assert_eq!(ui.status, Some((ui.close_message(), true)));
        // The disk recovers: the app stays, and a later failure is asked about again.
        std::fs::remove_file(&blocker).unwrap();
        assert_eq!(ui.autosave(2.0 * AUTOSAVE_S), None);
        assert!(ui.meetings[0].file.exists());
        assert_eq!(ui.status, None, "the warning goes once it is saved");
        assert!(!ui.close_due(3.0 * CLOSE_MAX_S), "nobody asked to close now");
        assert!(ui.closing.is_none());
        std::fs::remove_dir_all(&blocker).unwrap();
        block(&mut ui);
        assert!(!ui.close_requested());
        assert!(ui.close_requested(), "closing again quits");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_conflict_notice_outlives_the_end_of_the_recording() {
        let (mut ui, dir) = recording_ui("conflict-notice");
        ui.save(0);
        let file = dir.join("a.md");
        let edited = std::fs::read_to_string(&file).unwrap().replace("## My notes\n\n", "## My notes\n\noutside\n");
        std::fs::write(&file, edited).unwrap();
        ui.meetings[0].notes = "inside".into();
        ui.notes = TextEdit::new("inside");
        ui.save(0);
        ui.lost = vec![Speaker::Them];
        assert!(ui.footer_message().unwrap().0.starts_with("No system audio"), "what isn't being recorded comes first");
        ui.stop_recording();
        assert!(dir.join("a (conflict).md").exists());
        ui.events.0.send(Event::Status("Loading".into())).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(ui.status.as_ref().is_some_and(|s| s.1 && s.0.contains("a (conflict).md")), "{:?}", ui.status);
        ui.clear_status(); // as a new recording does
        assert!(ui.status.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stepping_through_cards_stops_at_the_ends() {
        assert_eq!(step(0, 8, -1), 0);
        assert_eq!(step(0, 8, 1), 1);
        assert_eq!(step(7, 8, 1), 7);
        assert_eq!(step(7, 8, -1), 6);
        assert_eq!(step(0, 0, 1), 0);
    }

    #[test]
    fn changing_card_hides_the_answer() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.selected = Some(0);
        ui.meetings[0].review = (1..=3).map(|i| Card { question: format!("q{i}"), answer: format!("a{i}") }).collect();
        ui.revealed = true;
        ui.step_card(1);
        assert_eq!((ui.card, ui.revealed), (1, false));
        ui.revealed = true;
        ui.step_card(-1);
        ui.revealed = true;
        ui.step_card(-1); // already at the first card: stays put, and the answer stays up
        assert_eq!((ui.card, ui.revealed), (0, true));
        ui.step_card(1);
        ui.step_card(1);
        assert_eq!(ui.card, 2);
        ui.select(1);
        assert_eq!((ui.card, ui.revealed), (0, false));
    }

    #[test]
    fn asking_needs_a_subject_shared_by_two_sessions() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.selected = Some(0);
        assert!(ui.ask_subject().is_none(), "no subject");
        ui.meetings[0].subject = "Calculus I".into();
        assert!(ui.ask_subject().is_none(), "alone in its subject");
        ui.meetings[1].subject = " calculus  i".into();
        let (name, all) = ui.ask_subject().unwrap();
        assert_eq!((name.as_str(), all.len()), ("Calculus I", 2));
    }

    #[test]
    fn answers_are_kept_and_a_failed_question_goes_back_in_the_box() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.selected = Some(0);
        let file = ui.meetings[0].file.clone();
        let asking = |q: &str| Asking { file: file.clone(), question: q.into(), scope: String::new(), partial: String::new() };
        ui.asking = Some(asking("When is the beta?"));
        ui.llm.0.send(LlmMsg::AskDelta(file.clone(), "On ".into())).unwrap();
        ui.llm.0.send(LlmMsg::Asked(file.clone(), Ok("On Friday.".into()))).unwrap();
        ui.drain();
        assert!(ui.asking.is_none());
        assert_eq!(ui.meetings[0].questions.len(), 1);
        assert_eq!(ui.meetings[0].questions[0].answer, "On Friday.");
        ui.asking = Some(asking("Who owns pricing?"));
        ui.llm.0.send(LlmMsg::Asked(file, Err("model offline".into()))).unwrap();
        ui.drain();
        assert_eq!(ui.meetings[0].questions.len(), 1, "the history is kept");
        assert_eq!(ui.ask_input.text, "Who owns pricing?");
        assert!(ui.status.as_ref().unwrap().1);
        ui.clear_questions();
        assert!(ui.asks_to_clear() && ui.meetings[0].questions.len() == 1, "Clear asks first");
        ui.answer_clear(true);
        assert!(ui.meetings[0].questions.is_empty());
    }

    #[test]
    fn clearing_the_saved_questions_asks_first_and_writes_the_file() {
        let (mut ui, dir) = ui_with_session("clear-ask");
        ui.meetings[0].questions = vec![Turn { question: "When is the invoice due?".into(), answer: "On Friday.".into(), scope: String::new() }];
        ui.save(0);
        let file = ui.meetings[0].file.clone();
        let on_disk = || std::fs::read_to_string(&file).unwrap();
        assert!(on_disk().contains("When is the invoice due?"));

        ui.clear_questions();
        assert!(ui.asks_to_clear(), "Clear asks first");
        assert_eq!(ui.meetings[0].questions.len(), 1);
        assert!(on_disk().contains("When is the invoice due?"), "asking does not write");

        ui.answer_clear(false);
        assert!(!ui.clearing && ui.meetings[0].questions.len() == 1, "Keep leaves them");
        assert!(on_disk().contains("When is the invoice due?"));

        ui.clear_questions();
        ui.answer_clear(true);
        assert!(!ui.clearing && ui.meetings[0].questions.is_empty());
        let md = on_disk();
        assert!(!md.contains("hushnote:questions") && !md.contains("When is the invoice due?"), "Delete writes the file");

        ui.meetings[0].questions = vec![Turn { question: "Who owns pricing?".into(), answer: "Maya.".into(), scope: String::new() }];
        ui.save(0);
        ui.clear_questions();
        ui.go_home();
        assert!(!ui.clearing, "leaving the session drops the question");
        assert_eq!(ui.meetings[0].questions.len(), 1);

        ui.select(0);
        ui.asking = Some(Asking { file: file.clone(), question: "When?".into(), scope: String::new(), partial: String::new() });
        ui.clear_questions();
        assert!(!ui.clearing, "nothing to clear while an answer is being written");
        ui.asking = None;
        ui.meetings[0].questions.clear();
        ui.clear_questions();
        assert!(!ui.clearing, "nothing to clear when there are no questions");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_clear_question_fits_in_the_smallest_window() {
        let at = laid_out(scene_ask_clear, (860.0, 560.0));
        let d = at["clear-question"];
        assert!(d[0] >= 0.0 && d[1] >= 0.0 && d[0] + d[2] <= 860.0 && d[1] + d[3] <= 560.0, "{d:?}");
        assert!(at.contains_key("clear-no") && at.contains_key("clear-yes") && at.contains_key("clear-scrim"));
    }

    #[test]
    fn demo_classes_group_into_notebooks_after_the_meetings_are_added() {
        let mut all = demo_meetings();
        all.extend(demo_classes());
        let groups = store::notebooks(&all);
        let names: Vec<_> = groups.iter().map(|g| (g.title.as_str(), g.indices.len())).collect();
        assert_eq!(names, [("Calculus I", 3), ("Biology 101", 2), ("Meetings", 6)]);
    }

    #[test]
    fn a_notebook_cover_opens_reviews_all_cards_and_asks_the_subject() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.meetings.extend(demo_classes());
        ui.selected = Some(0);
        ui.open_notebook(&store::subject_key("Calculus I"));
        assert!(ui.selected.is_none() && ui.cover().is_some_and(|g| g.title == "Calculus I"));
        let deck = ui.deck();
        assert_eq!(deck.len(), 9, "7 + 2 flashcards");
        // Oldest class first: Limits (18 Nov) before Derivatives (20 Nov).
        assert_eq!(ui.meetings[deck[0].0].title, "Limits and continuity");
        assert_eq!(ui.meetings[deck[8].0].title, "Derivatives and the power rule");
        ui.nb_review = true;
        ui.revealed = true;
        ui.step_card(1);
        assert_eq!((ui.card, ui.revealed), (1, false));
        for _ in 0..20 {
            ui.step_card(1);
        }
        assert_eq!(ui.card, 8, "stops at the last card of the whole deck");
        ui.nb_review = false;
        ui.ask_notebook();
        let m = ui.current().unwrap();
        assert_eq!(m.title, "The chain rule", "the newest session of the notebook");
        assert!(ui.view == View::Ask && ui.ask_all && ui.notebook.is_none());
        ui.go_home();
        assert!(ui.notebook.is_none() && ui.selected.is_none());
    }

    #[test]
    fn exporting_a_notebook_in_demo_mode_writes_nothing() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_classes();
        ui.open_notebook(&store::subject_key("Calculus I"));
        ui.export_notebook();
        assert!(ui.exported.is_none() && ui.status.as_ref().is_some_and(|s| s.1));
    }

    #[test]
    fn an_empty_notebook_name_keeps_the_box_open() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.notebook_input = Some(TextEdit::new("   "));
        ui.confirm_notebook();
        assert!(ui.notebook_input.is_some(), "nothing was created and the box stays");
    }

    /// Waits for the search thread and takes its results.
    fn results(ui: &mut Ui) -> Vec<PathBuf> {
        for _ in 0..500 {
            ui.drain();
            if !ui.search.as_ref().unwrap().pending {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ui.search.as_ref().unwrap().hits.iter().map(|h| h.file.clone()).collect()
    }

    fn type_query(ui: &mut Ui, query: &str) {
        ui.search.as_mut().unwrap().edit = TextEdit::new(query);
        ui.query_changed();
    }

    #[test]
    fn searching_lists_results_that_open_with_the_keyboard_actions() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.meetings.extend(demo_classes());
        ui.selected = None;
        ui.open_search();
        assert!(!ui.searching(), "an empty box keeps the notebooks");
        type_query(&mut ui, "DANI");
        assert_eq!(results(&mut ui), [ui.meetings[0].file.clone()]);
        ui.open_result(0);
        assert_eq!(ui.selected, Some(0));
        assert!(ui.view == View::Transcript, "the first match is in the notes");
        // Newest first, and the highlight stops at the ends.
        type_query(&mut ui, "limit");
        let found = results(&mut ui);
        assert!(found.len() > 1);
        assert_eq!(ui.step_result(-1), Some(0));
        assert_eq!(ui.step_result(1), Some(1));
        ui.open_result(1);
        assert_eq!(ui.current().unwrap().file, found[1]);
        assert!(ui.searching(), "the search stays open");
        type_query(&mut ui, "nothing says this");
        assert!(results(&mut ui).is_empty());
        assert_eq!(ui.step_result(1), None);
        ui.open_result(0);
        type_query(&mut ui, "   ");
        assert!(!ui.searching());
        ui.close_search();
        assert!(ui.search.is_none());
    }

    #[test]
    fn old_results_are_not_opened_and_saving_refreshes_them() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.selected = None;
        ui.open_search();
        type_query(&mut ui, "dani");
        results(&mut ui);
        type_query(&mut ui, "zebra");
        ui.open_result(0); // still showing the results for "dani"
        assert_eq!(ui.selected, None);
        assert!(results(&mut ui).is_empty());
        ui.meetings[2].notes = "A zebra".into();
        ui.save(2);
        assert!(std::mem::take(&mut ui.search_stale));
        ui.run_search();
        for _ in 0..500 {
            ui.drain();
            if !ui.search.as_ref().unwrap().hits.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(ui.search.as_ref().unwrap().hits[0].file, ui.meetings[2].file);
    }

    #[test]
    fn a_busy_session_moves_later_and_its_markers_follow() {
        let dir = std::env::temp_dir().join(format!("hushnote-ui-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut ui = Ui::new(None);
        ui.config.notes_dir = dir.clone();
        let mut m = Meeting::new(&dir, Mode::Class);
        m.subject = "Calculus I".into();
        m.title = "Limits".into();
        m.save().unwrap();
        let old = m.file.clone();
        ui.meetings = vec![m];
        ui.unseen.insert(old.clone());
        ui.warned.insert(old.clone());
        ui.summarizing = Some(old.clone());
        ui.try_relocate(&old);
        assert!(old.exists() && ui.relocate_pending.contains(&old), "postponed while summarizing");
        ui.retry_relocations();
        assert_eq!(ui.meetings[0].file, old, "still busy");
        ui.summarizing = None;
        ui.retry_relocations();
        let new = ui.meetings[0].file.clone();
        assert_ne!(new, old);
        assert!(new.exists() && !old.exists());
        assert!(ui.relocate_pending.is_empty());
        assert!(ui.unseen.contains(&new) && ui.warned.contains(&new) && !ui.unseen.contains(&old));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relocating_in_demo_mode_writes_nothing() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        let before = ui.meetings[0].file.clone();
        ui.try_relocate(&before);
        assert_eq!(ui.meetings[0].file, before);
        assert!(ui.relocate_pending.is_empty());
    }

    #[test]
    fn exporting_in_demo_mode_writes_nothing() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        ui.selected = Some(0);
        ui.export(false);
        assert!(ui.exported.is_none() && ui.status.as_ref().is_some_and(|s| s.1));
        ui.export(true); // no cards: a clear message, nothing exported
        assert!(ui.status.as_ref().unwrap().0.contains("No review questions"));
    }

    #[test]
    fn ticking_a_task_rewrites_its_line() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.meetings = demo_meetings();
        let line = ui.meetings[0].summary.lines().position(|l| l.contains("Dani")).unwrap();
        ui.toggle_task(0, line);
        assert!(ui.meetings[0].summary.contains("- [x] Dani fixes the sign-up bug · Thu"));
        ui.toggle_task(0, line);
        assert!(ui.meetings[0].summary.contains("- [ ] Dani fixes the sign-up bug · Thu"));
    }

    #[test]
    fn the_language_waits_for_the_speech_download_and_takes_its_model_along() {
        let mut ui = Ui::new(None);
        scene_setup(&mut ui);
        let chosen = |ui: &Ui| (ui.config.language.clone(), ui.config.speech_model.clone());
        ui.cycle_language();
        assert_eq!(chosen(&ui), ("es".into(), models::PARAKEET_V3.path()), "the download goes on");
        ui.download = None; // what Cancel ends in
        ui.cycle_language();
        assert_eq!(chosen(&ui), ("en".into(), models::PARAKEET_EN.path()));
        assert_eq!(ui.speech_artifact().name, "Parakeet English");
    }

    #[test]
    fn updates_wait_while_recording_or_summarizing_or_downloading() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        assert_eq!(ui.update_blocker(), None);
        ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: PathBuf::from("/x.md") };
        assert!(ui.update_blocker().is_some());
        ui.rec = Rec::Finishing { offset_ms: 0, end_ms: 0, file: PathBuf::from("/x.md") };
        assert!(ui.update_blocker().is_some());
        ui.rec = Rec::Idle;
        ui.summarizing = Some(PathBuf::from("/x.md"));
        assert!(ui.update_blocker().is_some());
        ui.summarizing = None;
        ui.download = Some(Download { what: Fetch::Llm, have: 0, total: 0, cancel: Arc::new(AtomicBool::new(false)) });
        assert!(ui.update_blocker().is_some());
    }

    #[test]
    fn the_screen_is_kept_awake_only_while_the_recording_is_live() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        let live = || Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: PathBuf::from("/x.md") };
        // Stop: released as soon as the recording stops, while the transcript still finishes.
        ui.rec = live();
        ui.awake.set(true);
        assert!(ui.awake.held());
        ui.stop_recording();
        assert!(matches!(ui.rec, Rec::Finishing { .. }));
        assert!(!ui.awake.held());
        // Finished: released even if it arrives while still live (a session that ended by itself).
        ui.rec = live();
        ui.awake.set(true);
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(matches!(ui.rec, Rec::Idle));
        assert!(!ui.awake.held());
    }

    #[test]
    fn the_update_notice_can_be_dismissed_and_never_starts_while_blocked() {
        let mut ui = Ui::new(None);
        ui.demo = true; // nothing is written or downloaded
        ui.updates.state = update::State { checked_at: 1, available: Some("99.0.0".into()), dismissed: None };
        assert!(update_notice(&ui).is_some());
        ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: PathBuf::from("/x.md") };
        ui.begin_update(Version(99, 0, 0));
        assert!(matches!(ui.updates.phase, Upgrade::Idle));
        ui.rec = Rec::Idle;
        ui.dismiss_update();
        assert!(update_notice(&ui).is_none());
        ui.updates.state.available = Some("99.0.1".into());
        assert!(update_notice(&ui).is_some(), "a newer version is announced again");
    }

    #[test]
    fn no_update_check_runs_in_demo_mode_or_when_off_or_when_not_due() {
        let mut ui = Ui::new(None);
        ui.demo = true;
        ui.check_for_updates(true);
        assert!(!ui.updates.checking);
        ui.demo = false;
        ui.config.check_updates = false;
        ui.check_for_updates(false);
        assert!(!ui.updates.checking, "off");
        ui.config.check_updates = true;
        ui.updates.state.checked_at = update::now();
        ui.check_for_updates(false);
        assert!(!ui.updates.checking, "checked less than a day ago");
    }

    /// A window recording into `meetings[0]` (selected), with `meetings[1]` beside it, in `dir`.
    fn recording_ui(name: &str) -> (Ui, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hushnote-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ui = Ui::new(None);
        ui.config.notes_dir = dir.clone();
        let mut a = Meeting::new(&dir, Mode::Meeting);
        a.file = dir.join("a.md");
        a.duration_ms = 60_000; // the stretch before this recording, like `offset_ms`
        let mut b = Meeting::new(&dir, Mode::Meeting);
        b.file = dir.join("b.md");
        b.title = "Other".into();
        ui.meetings = vec![a, b];
        ui.selected = Some(0);
        ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 60_000, file: dir.join("a.md") };
        (ui, dir)
    }

    fn hear(ui: &mut Ui, text: &str) {
        let line = Line { speaker: Speaker::Me, t_ms: 1_000, text: text.into() };
        ui.events.0.send(Event::Line(line)).unwrap();
        ui.drain();
    }

    #[test]
    fn lines_heard_while_recording_reach_disk_after_the_interval() {
        let (mut ui, dir) = recording_ui("autosave");
        ui.save(0); // a new session's first phrase does not wait
        ui.now = 100.0;
        hear(&mut ui, "hello class");
        assert!(ui.dirty.is_some());
        assert_eq!(ui.autosave(100.0 + REC_AUTOSAVE_S - 1.0), Some(1.0), "not yet: waits");
        assert!(Meeting::load(&dir.join("a.md")).unwrap().lines.is_empty());
        assert_eq!(ui.autosave(100.0 + REC_AUTOSAVE_S), None);
        assert!(matches!(ui.rec, Rec::Live { .. }), "saving does not stop the recording");
        let saved = Meeting::load(&dir.join("a.md")).expect("written while live");
        assert_eq!(saved.lines.len(), 1);
        assert!(saved.summary.is_empty());
        assert!(ui.dirty.is_none(), "nothing left to save");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recorded_session_and_the_open_one_are_both_saved() {
        let (mut ui, dir) = recording_ui("both");
        ui.selected = Some(1); // looking at another session while recording into `a`
        ui.now = 10.0;
        hear(&mut ui, "still recording");
        ui.meetings[1].notes = "typed meanwhile".into();
        assert_eq!(ui.autosave(10.0 + REC_AUTOSAVE_S), None);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().lines.len(), 1);
        assert_eq!(Meeting::load(&dir.join("b.md")).unwrap().notes.trim(), "typed meanwhile");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duration_is_saved_live_and_not_counted_twice_on_stop() {
        let (mut ui, dir) = recording_ui("duration");
        ui.now = 30.0; // 30 s after the start, on top of the 60 s already recorded
        hear(&mut ui, "x");
        assert_eq!(ui.autosave(30.0 + REC_AUTOSAVE_S), None);
        let after_crash = Meeting::load(&dir.join("a.md")).unwrap();
        assert_eq!(after_crash.duration_ms, 90_000, "offset plus elapsed, once");
        ui.now = 45.0;
        hear(&mut ui, "y");
        assert_eq!(ui.autosave(45.0 + REC_AUTOSAVE_S), None);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().duration_ms, 105_000, "absolute, not summed");
        ui.now = 50.0;
        ui.stop_recording();
        assert_eq!(ui.meetings[0].duration_ms, 110_000);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().duration_ms, 110_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn signal(ui: &mut Ui, speaker: Speaker, signal: Signal) {
        ui.events.0.send(Event::Capture { speaker, signal }).unwrap();
        ui.drain();
    }

    #[test]
    fn a_muted_microphone_is_said_until_sound_is_back() {
        let (mut ui, dir) = recording_ui("muted");
        let footer = |ui: &Ui| ui.footer_message().map(|(m, warn)| (m.split(':').next().unwrap().to_string(), warn));
        let muted = Some(("Your microphone seems muted".to_string(), true));
        ui.meetings[0].lines.clear();
        assert_eq!(ui.capsule_text(), (false, "Listening…".into()));
        signal(&mut ui, Speaker::Me, Signal::Muted);
        assert!(matches!(ui.rec, Rec::Live { .. }), "it goes on recording");
        assert_eq!(footer(&ui), muted);
        assert!(ui.capsule_text().1.starts_with("Your microphone seems muted"));
        hear(&mut ui, "the other side");
        ui.drain();
        assert_eq!(ui.capsule_text(), (true, "the other side".into()), "their last phrase stays in sight");
        ui.warn("Could not export");
        assert_eq!(footer(&ui), Some(("Could not export".into(), true)), "it may be on purpose: other warnings go first");
        ui.clear_status();
        signal(&mut ui, Speaker::Me, Signal::Live);
        assert_eq!(footer(&ui), None);
        assert_eq!(ui.capsule_text(), (false, "the other side".into()));
        signal(&mut ui, Speaker::Me, Signal::Muted);
        ui.stop_recording();
        assert_eq!(ui.lost_message(), None, "nothing is expected once stopped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn muting_the_microphone_does_not_take_an_error_off() {
        let (mut ui, dir) = recording_ui("muted-error");
        ui.events.0.send(Event::Error("boom".into())).unwrap();
        ui.drain();
        let error = ui.footer_message();
        assert!(error.as_ref().is_some_and(|(m, warning)| m.contains("boom") && *warning));
        signal(&mut ui, Speaker::Me, Signal::Muted);
        assert_eq!(ui.footer_message(), error, "still said while muted");
        assert!(ui.capsule_text().1.starts_with("Your microphone seems muted"), "the capsule still says it");
        signal(&mut ui, Speaker::Me, Signal::Live);
        assert_eq!(ui.footer_message(), error, "and once sound is back");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lost_track_is_said_over_a_muted_microphone() {
        let (mut ui, dir) = recording_ui("muted-lost");
        signal(&mut ui, Speaker::Me, Signal::Muted);
        signal(&mut ui, Speaker::Them, Signal::Lost);
        let both = "Nothing is being recorded: your microphone seems muted";
        assert!(ui.lost_message().unwrap().starts_with(both));
        ui.warn("Could not export");
        assert!(ui.footer_message().unwrap().0.starts_with(both), "nothing is recorded: that goes first");
        signal(&mut ui, Speaker::Them, Signal::Live);
        signal(&mut ui, Speaker::Me, Signal::Lost);
        assert!(ui.lost_message().unwrap().starts_with("No microphone"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_track_without_audio_is_said_until_it_is_back() {
        let (mut ui, dir) = recording_ui("lost");
        let capture = |ui: &mut Ui, speaker, live| signal(ui, speaker, if live { Signal::Live } else { Signal::Lost });
        assert_eq!(ui.lost_message(), None);
        capture(&mut ui, Speaker::Me, false);
        assert!(ui.lost_message().unwrap().starts_with("No microphone"));
        assert!(matches!(ui.rec, Rec::Live { .. }), "the other side is still recorded");
        capture(&mut ui, Speaker::Them, false);
        assert!(ui.lost_message().unwrap().starts_with("Nothing is being recorded"));
        capture(&mut ui, Speaker::Me, true);
        assert!(ui.lost_message().unwrap().starts_with("No system audio"));
        capture(&mut ui, Speaker::Them, true);
        assert_eq!(ui.lost_message(), None);
        capture(&mut ui, Speaker::Me, false);
        ui.stop_recording();
        assert_eq!(ui.lost_message(), None, "nothing is expected once stopped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_that_cannot_be_saved_is_said_even_without_a_track() {
        let (mut ui, dir) = recording_ui("lost-unsaved");
        let says = |ui: &Ui, what: &str| ui.footer_message().is_some_and(|(m, warn)| warn && m.starts_with(what));
        ui.lost = vec![Speaker::Them];
        assert!(says(&ui, "No system audio"));
        ui.warn("Could not export");
        assert!(says(&ui, "Could not export"));
        ui.lost.push(Speaker::Me);
        assert!(says(&ui, "Nothing is being recorded"));
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        ui.meetings[0].file = blocker.join("a.md");
        ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: blocker.join("a.md") };
        ui.save(0);
        assert!(says(&ui, "Could not save the session"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recording_stops_when_nothing_can_be_transcribed() {
        let (mut ui, dir) = recording_ui("failed");
        ui.events.0.send(Event::Failed("Could not load the speech model".into())).unwrap();
        ui.drain();
        ui.stop_recording();
        assert!(matches!(ui.rec, Rec::Finishing { .. }), "pressing Stop meanwhile changes nothing");
        ui.events.0.send(Event::Finished).unwrap();
        ui.drain();
        assert!(matches!(ui.rec, Rec::Idle));
        assert_eq!(ui.status.clone(), Some(("Could not load the speech model".into(), true)), "the reason stays on screen");
        assert!(ui.warned.contains(&dir.join("a.md")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_reason_it_stopped_outlives_a_track_reported_late() {
        let (mut ui, dir) = recording_ui("failed-lost");
        for event in [Event::Failed("Could not load the speech model".into()), Event::Capture { speaker: Speaker::Me, signal: Signal::Lost }, Event::Finished] {
            ui.events.0.send(event).unwrap();
        }
        ui.drain();
        assert_eq!(ui.footer_message(), Some(("Could not load the speech model".into(), true)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recorded_file_is_not_moved_while_recording() {
        let (mut ui, dir) = recording_ui("relocate");
        ui.meetings[0].subject = "Calculus I".into();
        ui.subject_touched = true;
        ui.dirty = Some(0.0);
        assert_eq!(ui.autosave(REC_AUTOSAVE_S), None);
        assert!(dir.join("a.md").exists(), "still at its path");
        assert!(!dir.join("Calculus I").exists());
        assert!(ui.relocate_pending.contains(&dir.join("a.md")), "the move waits");
        ui.rec = Rec::Idle;
        ui.retry_relocations();
        assert!(!dir.join("a.md").exists() && ui.meetings[0].file.starts_with(dir.join("Calculus I")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_autosave_keeps_recording_and_retries_without_repeating_the_warning() {
        let (mut ui, dir) = recording_ui("retry");
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        ui.meetings[0].file = blocker.join("a.md");
        ui.rec = Rec::Live { handle: None, t0: 0.0, offset_ms: 0, file: blocker.join("a.md") };
        hear(&mut ui, "x");
        assert_eq!(ui.autosave(REC_AUTOSAVE_S), Some(REC_AUTOSAVE_S), "tries again after another interval");
        assert!(matches!(ui.rec, Rec::Live { .. }));
        assert!(ui.unsaved.contains(&blocker.join("a.md")));
        assert!(ui.status.as_ref().is_some_and(|s| s.1));
        ui.status = None; // the user dismissed it: the next failure does not bring it back
        assert_eq!(ui.autosave(2.0 * REC_AUTOSAVE_S), Some(REC_AUTOSAVE_S));
        assert!(ui.status.is_none());
        std::fs::remove_file(&blocker).unwrap();
        assert_eq!(ui.autosave(3.0 * REC_AUTOSAVE_S), None);
        assert!(ui.unsaved.is_empty());
        assert_eq!(Meeting::load(&blocker.join("a.md")).unwrap().lines.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_that_failed_earlier_does_not_keep_the_open_one_saving() {
        let (mut ui, dir) = recording_ui("loop");
        ui.rec = Rec::Idle;
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        ui.meetings[0].file = blocker.join("a.md");
        ui.dirty = Some(0.0);
        assert_eq!(ui.autosave(AUTOSAVE_S), Some(AUTOSAVE_S), "a fails to save");
        assert!(ui.unsaved.contains(&blocker.join("a.md")));
        ui.selected = Some(1); // moves on to b while the disk is still broken
        std::fs::remove_file(&blocker).unwrap(); // and the disk recovers
        ui.dirty = Some(10.0);
        assert_eq!(ui.autosave(10.0 + AUTOSAVE_S), None, "settled");
        assert!(ui.unsaved.is_empty());
        assert!(ui.dirty.is_none());
        assert!(Meeting::load(&blocker.join("a.md")).is_some(), "a was saved after all");
        std::fs::remove_file(dir.join("b.md")).unwrap();
        assert_eq!(ui.autosave(30.0), None);
        assert!(!dir.join("b.md").exists(), "b is not rewritten every interval");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_repeated_save_failure_is_kept_quiet() {
        let (mut ui, dir) = recording_ui("quiet");
        ui.rec = Rec::Idle;
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "a file where a folder should be").unwrap();
        ui.meetings[0].file = blocker.join("a.md");
        ui.dirty = Some(0.0);
        ui.autosave(AUTOSAVE_S);
        ui.warn("Could not move the session: busy");
        assert_eq!(ui.autosave(2.0 * AUTOSAVE_S), Some(AUTOSAVE_S));
        let shown = ui.status.clone().unwrap().0;
        assert!(shown.starts_with("Could not save the session"), "an unrelated warning is replaced: {shown}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finishing_saves_at_the_normal_interval_and_keeps_the_stopped_duration() {
        let (mut ui, dir) = recording_ui("finishing");
        ui.rec = Rec::Finishing { offset_ms: 60_000, end_ms: 100_000, file: dir.join("a.md") };
        ui.meetings[0].duration_ms = 100_000; // what `stop_recording` stored
        ui.now = 500.0; // the clock keeps running; the duration must not follow it
        ui.dirty = Some(0.0);
        assert_eq!(ui.autosave(AUTOSAVE_S - 0.5), Some(0.5));
        assert!(!dir.join("a.md").exists());
        assert_eq!(ui.autosave(AUTOSAVE_S), None);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().duration_ms, 100_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn poll_saves_while_recording_once_the_interval_has_passed() {
        let (mut ui, dir) = recording_ui("poll");
        ui.save(0);
        let mut tx = Tx::default();
        ui.now = 100.0;
        hear(&mut ui, "hello");
        poll(&mut ui, 100.0 + REC_AUTOSAVE_S - 1.0, &mut tx);
        assert!(Meeting::load(&dir.join("a.md")).unwrap().lines.is_empty());
        poll(&mut ui, 100.0 + REC_AUTOSAVE_S, &mut tx);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().lines.len(), 1);
        assert!(ui.dirty.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole recording path through the window's state, in real time: New meeting starts
    /// capturing, phrases arrive while recording, Stop finishes the transcript and the meeting
    /// is saved as Markdown with the notes. Needs the speech model and a `pw-record` on `PATH`
    /// that plays speech (see docs/plan.md), and `HUSHNOTE_TEST_CONFIG` pointing at a `config.json` whose
    /// `notes_dir` is scratch space:
    /// `cargo test --release e2e -- --ignored --nocapture`
    ///
    /// The speech model is loaded first (up to `HUSHNOTE_E2E_LOAD_TIMEOUT` seconds, 120 by
    /// default) and reused when recording starts, so `HUSHNOTE_E2E_SECONDS` (26 by default)
    /// counts only once the model is ready.
    #[test]
    #[ignore = "needs the speech model and a fake pw-record"]
    fn e2e_record_stop_and_save() {
        let mut ui = Ui::new(None);
        ui.config.llm_url = "http://127.0.0.1:9/v1".into(); // no LLM here: the summary must fail cleanly

        // Load the speech model before starting the recording clock; `session::load_model` keeps
        // it cached so `new_meeting` reuses it instead of loading it again.
        let load_timeout_s: f64 = std::env::var("HUSHNOTE_E2E_LOAD_TIMEOUT")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v: &f64| v.is_finite() && *v > 0.0)
            .unwrap_or(120.0);
        let load_started = std::time::Instant::now();
        let model = ui.config.speech_model.clone();
        let (loaded_tx, loaded_rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = loaded_tx.send(crate::session::load_model(&model).map(|_| ()));
        });
        match loaded_rx.recv_timeout(Duration::from_secs_f64(load_timeout_s)) {
            Ok(Ok(())) => eprintln!("[{:5.1}s] speech model loaded", load_started.elapsed().as_secs_f64()),
            Ok(Err(e)) => panic!("speech model did not load: {e}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("speech model did not finish loading within {load_timeout_s}s");
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("speech model loader stopped before finishing");
            }
        }

        let started = std::time::Instant::now();
        let tick = |ui: &mut Ui| {
            ui.now = started.elapsed().as_secs_f64();
            ui.drain();
        };
        ui.new_meeting();
        assert!(matches!(ui.rec, Rec::Live { .. }), "recording did not start: {:?}", ui.status);
        let file = ui.current().unwrap().file.clone();
        ui.notes = TextEdit::new("- fecha de lanzamiento");
        ui.meetings[0].notes = ui.notes.text.clone();

        let record_s = std::env::var("HUSHNOTE_E2E_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(26.0);
        let mut live_lines = 0;
        while started.elapsed().as_secs_f64() < record_s {
            std::thread::sleep(Duration::from_millis(100));
            tick(&mut ui);
            let n = ui.meetings[0].lines.len();
            if n != live_lines {
                live_lines = n;
                let l = ui.meetings[0].lines.last().unwrap();
                eprintln!("[{:5.1}s live] [{}] {}: {}", started.elapsed().as_secs_f64(), clock(l.t_ms), l.speaker.name(), l.text);
            }
        }
        assert!(live_lines > 0, "no phrase arrived while recording");
        ui.stop_recording();
        assert!(matches!(ui.rec, Rec::Finishing { .. }));
        while !matches!(ui.rec, Rec::Idle) {
            assert!(started.elapsed().as_secs() < record_s as u64 + 60, "the transcript never finished");
            std::thread::sleep(Duration::from_millis(100));
            tick(&mut ui);
        }
        // The summary starts on its own and fails without an LLM, with a warning and a yellow dot.
        while ui.summarizing.is_some() {
            assert!(started.elapsed().as_secs() < record_s as u64 + 90, "the summary never ended");
            std::thread::sleep(Duration::from_millis(100));
            tick(&mut ui);
        }
        eprintln!("status: {:?}", ui.status);
        assert!(ui.warned.contains(&file));

        let saved = Meeting::load(&file).expect("the meeting was saved");
        eprintln!("saved {} ({} lines, {} ms)", file.display(), saved.lines.len(), saved.duration_ms);
        assert_eq!(saved.notes.trim(), "- fecha de lanzamiento");
        assert_eq!(saved.lines.len(), ui.meetings[0].lines.len());
        assert!(saved.lines.len() >= live_lines);
        assert!(saved.duration_ms >= 20_000);
        assert!(saved.lines.windows(2).all(|w| w[0].t_ms <= w[1].t_ms));
    }

    /// `recording_ui` in a notes folder the app has open, already saved once.
    fn open_folder(tag: &str) -> (Ui, PathBuf, PathBuf) {
        let (mut ui, dir) = recording_ui(tag);
        store::list(&dir);
        hear(&mut ui, "before");
        ui.save_current();
        let moved = dir.with_extension("moved");
        let _ = std::fs::remove_dir_all(&moved);
        std::fs::rename(&dir, &moved).unwrap();
        (ui, dir, moved)
    }

    #[test]
    fn a_folder_moved_while_recording_keeps_every_phrase_and_says_where() {
        let (mut ui, dir, moved) = open_folder("moved-rec");
        ui.now = 100.0;
        hear(&mut ui, "after the move");
        assert_eq!(ui.autosave(100.0 + REC_AUTOSAVE_S), Some(REC_AUTOSAVE_S));
        assert!(matches!(ui.rec, Rec::Live { .. }) && !dir.exists());
        let copy = ui.meetings[0].rescued.clone().expect("a copy");
        assert!(ui.status.as_ref().unwrap().0.contains("kept in ") && copy.starts_with(crate::config::unsaved_dir()));
        ui.stop_recording();
        ui.events.0.send(Event::Line(Line { speaker: Speaker::Me, t_ms: 2_000, text: "the last words".into() })).unwrap();
        ui.events.0.send(Event::Finished).unwrap();
        ui.finish(QUIT_WAIT); // told to end by the system
        assert_eq!(Meeting::load(&copy).unwrap().lines.len(), 3);
        assert_eq!(Meeting::load(&moved.join("a.md")).unwrap().lines.len(), 1);
        assert!(!dir.exists());
        // It comes back with the app open.
        std::fs::rename(&moved, &dir).unwrap();
        ui.dirty = Some(200.0);
        assert_eq!(ui.autosave(300.0), None);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().lines.len(), 3);
        assert!(!copy.exists() && ui.status.as_ref().is_none_or(|s| !s.0.starts_with(SAVE_FAILED)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_moved_while_summarizing_or_closing_keeps_the_work() {
        let (mut ui, dir, moved) = open_folder("moved-sum");
        ui.rec = Rec::Idle;
        let file = dir.join("a.md");
        ui.summarizing = Some(file.clone());
        ui.llm.0.send(LlmMsg::Done(file, Ok("the summary".into()), "Test".into())).unwrap();
        ui.drain();
        let copy = ui.meetings[0].rescued.clone().expect("a copy");
        assert_eq!(Meeting::load(&copy).unwrap().summary, "the summary");
        ui.notes = TextEdit::new("typed last");
        assert!(!ui.close_requested(), "stays once to say so");
        assert_eq!(Meeting::load(&copy).unwrap().notes, "typed last");
        assert!(ui.close_requested());
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(&moved);
    }

    #[test]
    fn what_could_not_be_saved_is_tried_again_from_home() {
        let (mut ui, dir, moved) = open_folder("moved-home");
        ui.rec = Rec::Idle;
        ui.notes = TextEdit::new("latest");
        ui.meetings[0].notes = "latest".into();
        ui.dirty = Some(0.0);
        ui.go_home();
        assert!(ui.dirty.is_some() && !ui.unsaved.is_empty());
        std::fs::rename(&moved, &dir).unwrap();
        assert_eq!(ui.autosave(ui.now + AUTOSAVE_S), None);
        assert_eq!(Meeting::load(&dir.join("a.md")).unwrap().notes, "latest");
        assert!(ui.dirty.is_none() && ui.unsaved.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edited_copy_is_named_with_its_folder() {
        let (mut ui, dir, moved) = open_folder("moved-edited");
        ui.rec = Rec::Idle;
        ui.notes = TextEdit::new("latest");
        ui.meetings[0].notes = "latest".into();
        ui.save(0);
        let copy = ui.meetings[0].rescued.clone().unwrap();
        std::fs::write(&copy, "by hand").unwrap();
        std::fs::rename(&moved, &dir).unwrap();
        ui.save(0);
        let said = &ui.status.as_ref().unwrap().0;
        assert!(said.starts_with(&tilde(&copy)) && said.contains("a.md was saved"), "{said}");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "by hand");
        let _ = (std::fs::remove_file(copy), std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_subject_or_title_change_while_unsaved_moves_the_file_when_the_folder_returns() {
        // Subject change while folder is gone.
        let (mut ui, dir, moved) = open_folder("moved-subject");
        ui.rec = Rec::Idle;
        let old = ui.meetings[0].file.clone();
        ui.meetings[0].subject = "Calculus I".into();
        ui.subject_touched = true;
        ui.dirty = Some(0.0);
        assert_eq!(ui.autosave(AUTOSAVE_S), Some(AUTOSAVE_S));
        assert!(ui.unsaved.contains(&old));
        assert!(ui.relocate_pending.contains(&old), "relocation waits until the save works");
        let copy = ui.meetings[0].rescued.clone().expect("rescued copy");
        // Retrying relocations while still unsaved must not bring back a dismissed warning.
        ui.status = None;
        ui.retry_relocations();
        assert!(ui.status.is_none());

        std::fs::rename(&moved, &dir).unwrap();
        assert_eq!(ui.autosave(2.0 * AUTOSAVE_S), None);
        let relocated = ui.meetings[0].file.clone();
        assert!(relocated.starts_with(dir.join("Calculus I")), "moved into subject folder: {}", relocated.display());
        assert!(!old.exists() && relocated.exists());
        assert!(ui.relocate_pending.is_empty() && ui.unsaved.is_empty());
        assert!(!copy.exists() && ui.meetings[0].rescued.is_none());
        assert_eq!(Meeting::load(&relocated).unwrap().subject, "Calculus I");
        let _ = std::fs::remove_dir_all(&dir);

        // Title from summary while folder is gone.
        let (mut ui, dir, moved) = open_folder("moved-title");
        ui.rec = Rec::Idle;
        let old = ui.meetings[0].file.clone();
        ui.meetings[0].title = "Meeting on Nov 17, 10:00".into();
        ui.now = 50.0;
        let job = Job::default();
        ui.titling.push((old.clone(), job.clone()));
        ui.title_job.insert(old.clone(), job.clone());
        ui.llm.0.send(LlmMsg::Title(old.clone(), job, Some("Budget review".into()))).unwrap();
        ui.drain();
        assert!(ui.unsaved.contains(&old));
        assert!(ui.relocate_pending.contains(&old), "title relocation waits until the save works");
        assert!(ui.dirty.is_some(), "autosave is scheduled to retry the failed title save");
        let copy = ui.meetings[0].rescued.clone().expect("rescued copy");
        assert_eq!(Meeting::load(&copy).unwrap().title, "Budget review");

        std::fs::rename(&moved, &dir).unwrap();
        assert_eq!(ui.autosave(50.0 + AUTOSAVE_S), None);
        let relocated = ui.meetings[0].file.clone();
        assert!(relocated.file_name().unwrap().to_string_lossy().ends_with("Budget review.md"), "renamed to title: {}", relocated.display());
        assert!(!old.exists() && relocated.exists());
        assert!(ui.relocate_pending.is_empty() && ui.unsaved.is_empty());
        assert!(!copy.exists() && ui.meetings[0].rescued.is_none());
        assert_eq!(Meeting::load(&relocated).unwrap().title, "Budget review");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Hushnote opened again on `dir`, with only the notices about `mine`: the tests share the
    /// folder of the copies.
    fn opened_again(dir: &Path, mine: &[&PathBuf]) -> Ui {
        let mut ui = Ui::new(None);
        ui.config.notes_dir = dir.to_path_buf();
        ui.meetings = store::list(dir);
        ui.selected = (!ui.meetings.is_empty()).then_some(0);
        if let Some(m) = ui.current() {
            ui.notes = TextEdit::new(m.notes.clone());
        }
        ui.look_for_kept();
        only(&mut ui, mine);
        ui
    }

    fn only(ui: &mut Ui, mine: &[&PathBuf]) {
        ui.kept.retain(|k| mine.contains(&&k.file));
    }

    /// Moves the notes, writes "latest" in the open session and ends the app. Returns the copy.
    fn closed_without_the_folder(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let (mut ui, dir, moved) = open_folder(tag);
        ui.rec = Rec::Idle;
        ui.notes = TextEdit::new("latest");
        assert!(!ui.close_requested());
        let said = ui.status.clone().unwrap().0;
        let copies = tilde(&crate::config::unsaved_dir());
        assert!(said.contains(&copies) && said.ends_with("Close again to quit."), "{said}");
        assert!(ui.close_requested());
        ui.finish(Duration::ZERO);
        let copy = ui.meetings[0].rescued.clone().unwrap();
        assert_eq!(Meeting::load(&copy).unwrap().notes, "latest");
        (dir, moved, copy)
    }

    #[test]
    fn a_kept_copy_is_said_when_opening_again_and_goes_back_to_the_notes() {
        let (dir, moved, copy) = closed_without_the_folder("kept-back");
        // Still without the folder: nothing is created and the copy stays.
        let mut ui = opened_again(&dir, &[&copy]);
        assert_eq!(ui.kept.len(), 1);
        ui.add_kept();
        assert!(ui.kept_problem.as_ref().unwrap().contains(&tilde(&dir)) && !dir.exists() && copy.exists());
        assert!(ui.kept.iter().any(|k| k.file == copy), "the notice stays");

        std::fs::rename(&moved, &dir).unwrap();
        let before = std::fs::read_to_string(dir.join("a.md")).unwrap();
        let mut ui = opened_again(&dir, &[&copy]);
        let open = ui.current().unwrap().file.clone();
        ui.add_kept();
        assert_eq!(ui.current().unwrap().file, open, "the open session is still the same");
        assert!(ui.kept_problem.is_none() && !copy.exists() && !ui.kept.iter().any(|k| k.file == copy));
        assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), before);
        let sessions = store::list(&dir);
        assert_eq!(sessions.len(), 2);
        let back = sessions.iter().find(|m| m.file != dir.join("a.md")).unwrap();
        assert!(back.notes == "latest" && back.lines.len() == 1 && back.title.ends_with("(recovered)"));
        assert!(ui.unseen.contains(&back.file) && ui.status.as_ref().unwrap().0.contains("(recovered)"));
        assert!(!opened_again(&dir, &[&copy]).kept.iter().any(|k| k.file == copy));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_typed_after_adding_the_copies_presses_nothing() {
        for (tag, key) in [("kept-enter", rune::Key::Enter), ("kept-space", space())] {
            let (dir, moved, copy) = closed_without_the_folder(tag);
            // Without the folder the notice stays, and the keyboard with it.
            let mut rt = window(scene_home);
            rt.state = opened_again(&dir, &[&copy]);
            later(&mut rt);
            tab_to(&mut rt, "kept-add");
            press(&mut rt, key.clone());
            assert!(rt.state.kept_problem.is_some());
            assert_eq!(focused(&rt).as_deref(), Some("kept-add"));

            std::fs::rename(&moved, &dir).unwrap();
            let mut rt = window(scene_home);
            rt.state = opened_again(&dir, &[&copy]);
            later(&mut rt);
            tab_to(&mut rt, "kept-add");
            let (subject, open, view) = (rt.state.subject.text.clone(), rt.state.current().unwrap().file.clone(), rt.state.view);
            press(&mut rt, key.clone());
            assert!(rt.state.kept.is_empty() && rt.state.meetings.len() == 2, "{key:?} presses it");
            assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("kept-notice")));
            let at = focused(&rt);
            write(&mut rt, "xy");
            for again in [rune::Key::Enter, space()] {
                press(&mut rt, again);
            }
            assert_eq!(rt.state.subject.text, subject, "the focus went to {at:?}");
            assert!(rt.state.current().is_some_and(|m| m.file == open) && rt.state.view == view, "a second key pressed {at:?}");
            assert_eq!(rt.state.meetings.len(), 2, "a second key pressed {at:?}");
            assert!(rt.state.menu.is_none() && rt.state.notebook_input.is_none());
            assert_eq!(at.as_deref(), Some("body"));
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_folder_that_comes_back_while_open_does_not_get_a_session_twice() {
        // The folder has an earlier version of the session.
        let (dir, moved, copy) = closed_without_the_folder("kept-while-open");
        let mut ui = opened_again(&dir, &[&copy]);
        assert!(ui.meetings.is_empty());
        std::fs::rename(&moved, &dir).unwrap();
        ui.add_kept();
        let sessions = store::list(&dir);
        assert_eq!((sessions.len(), ui.meetings.len()), (2, 2), "the one that was there shows too");
        assert_eq!(sessions.iter().filter(|m| m.notes == "latest" && m.title.ends_with("(recovered)")).count(), 1);
        assert!(!copy.exists());
        let _ = std::fs::remove_dir_all(&dir);

        // The folder already has that same text.
        let (dir, moved, copy) = closed_without_the_folder("kept-while-open-same");
        let mut ui = opened_again(&dir, &[&copy]);
        std::fs::copy(&copy, moved.join("a.md")).unwrap();
        std::fs::rename(&moved, &dir).unwrap();
        ui.add_kept();
        assert_eq!((store::list(&dir).len(), ui.meetings.len()), (1, 1));
        assert_eq!(store::list(&dir)[0].notes, "latest");
        assert!(!ui.kept.iter().any(|k| k.file == copy) && ui.kept_problem.is_none());
        assert_eq!(ui.status, Some(("Already in your notes folder.".into(), false)));
        let _ = (std::fs::remove_file(copy), std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn a_copy_the_person_deleted_is_not_said_to_be_in_the_notes() {
        let (dir, moved, copy) = closed_without_the_folder("kept-deleted");
        std::fs::rename(&moved, &dir).unwrap();
        let mut ui = opened_again(&dir, &[&copy]);
        ui.status = None;
        std::fs::remove_file(&copy).unwrap();
        ui.add_kept();
        assert!(ui.status.is_none() && !ui.kept.iter().any(|k| k.file == copy));
        assert_eq!(store::list(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_kept_copy_goes_to_the_folder_now_in_the_settings() {
        let (dir, moved, copy) = closed_without_the_folder("kept-changed");
        let mut ui = opened_again(&moved, &[&copy]);
        ui.add_kept();
        assert!(!dir.exists() && !copy.exists());
        assert_eq!(store::list(&moved).iter().filter(|m| m.notes == "latest").count(), 1);
        let _ = std::fs::remove_dir_all(&moved);
    }

    #[test]
    fn a_copy_added_to_a_folder_without_sessions_also_stays() {
        let (dir, moved, copy) = closed_without_the_folder("kept-empty");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir(&dir).unwrap();
        // As in a new run, which doesn't know which folder was there.
        let other = dir.with_extension("empty");
        let _ = std::fs::remove_dir_all(&other);
        std::fs::rename(&dir, &other).unwrap();
        let mut ui = opened_again(&other, &[&copy]);
        ui.add_kept();
        assert_eq!(store::list(&other)[0].notes, "latest");
        assert!(copy.exists() && !ui.kept.iter().any(|k| k.file == copy), "kept, and not brought up again");
        assert!(ui.status.as_ref().unwrap().0.contains("also stays"));
        // The disk is connected: its text isn't in that folder, so it is said again.
        assert_eq!(opened_again(&moved, &[&copy]).kept.len(), 1);
        let _ = (std::fs::remove_file(copy), std::fs::remove_dir_all(&other), std::fs::remove_dir_all(&moved));
    }

    #[test]
    fn every_copy_edited_by_hand_is_said() {
        let (mut ui, dir, moved) = open_folder("kept-edited");
        ui.rec = Rec::Idle;
        let write = |ui: &mut Ui, text: &str| {
            ui.notes = TextEdit::new(text);
            ui.meetings[0].notes = text.into();
            ui.save(0);
            ui.meetings[0].rescued.clone()
        };
        let edit = |copy: &Path, text: &str| {
            let md = std::fs::read_to_string(copy).unwrap();
            std::fs::write(copy, md.replace("## Transcript", &format!("{text}\n\n## Transcript"))).unwrap();
        };
        let first = write(&mut ui, "one").unwrap();
        assert!(!ui.kept.iter().any(|k| k.file == first), "the footer already says it");
        edit(&first, "by hand 1");
        // The next save goes to another copy.
        let second = write(&mut ui, "two").unwrap();
        assert!(first != second && ui.kept.iter().any(|k| k.file == first) && !ui.kept.iter().any(|k| k.file == second));
        // The folder comes back with the session changed there too: a conflict, and an edited copy.
        edit(&second, "by hand 2");
        std::fs::rename(&moved, &dir).unwrap();
        let mut outside = Meeting::load(&dir.join("a.md")).unwrap();
        outside.notes = "outside".into();
        outside.save().unwrap();
        assert_eq!(write(&mut ui, "three"), None);
        assert!(ui.status.as_ref().unwrap().0.contains(BOTH_KEPT));
        only(&mut ui, &[&first, &second]);
        assert_eq!(ui.kept.len(), 2);

        ui.add_kept();
        let all: String = store::list(&dir).iter().map(|m| m.source.clone()).collect();
        for text in ["by hand 1", "by hand 2", "outside", "three"] {
            assert!(all.contains(text), "{text} is on disk");
        }
        assert!(!first.exists() && !second.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_that_stalls_without_the_folder_says_the_copy_is_not_everything() {
        let (mut ui, dir, moved) = open_folder("kept-stalled");
        ui.model_ready = true;
        assert!(!matches!(ui.rec, Rec::Idle), "phrases are still to come");
        ui.notes = TextEdit::new("latest");
        assert!(!ui.close_requested());
        assert!(!ui.close_due(0.0) && !ui.close_due(CLOSE_STALL_S));
        let said = ui.status.clone().unwrap().0;
        assert!(says_close(&said) && said.starts_with(CLOSE_KEPT_PART), "{said}");
        ui.rec = Rec::Idle;
        assert!(ui.close_message().starts_with(CLOSE_KEPT));
        let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_dir_all(&moved));
    }

    #[test]
    fn a_close_says_there_is_no_copy_when_there_is_none() {
        let (mut ui, dir, moved) = open_folder("kept-stale");
        ui.rec = Rec::Idle;
        ui.notes = TextEdit::new("latest");
        assert!(!ui.close_requested());
        assert!(ui.close_message().starts_with(CLOSE_KEPT));
        // As when the disk of the copies is full: the copy is behind what was written.
        ui.meetings[0].notes = "newer than the copy".into();
        assert_eq!(ui.close_message(), CLOSE_UNSAVED);
        ui.meetings[0].notes = "latest".into();
        ui.notes = TextEdit::new("latest");
        std::fs::rename(&moved, &dir).unwrap();
        ui.dirty = Some(0.0);
        assert_eq!(ui.autosave(AUTOSAVE_S), None);
        assert!(ui.status.is_none(), "saved: it no longer asks to close again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_update_scenes_show_the_notice() {
        let scenes: [(&str, fn(&mut Ui)); 7] = [
            ("update", scene_update),
            ("updating", scene_updating),
            ("updated", scene_updated),
            ("update-failed", scene_update_failed),
            ("update-busy", scene_update_busy),
            ("update-manual", scene_update_manual),
            ("kept-no-folder", scene_kept_no_folder),
        ];
        for (name, scene) in scenes {
            assert!(
                laid_out(scene, (860.0, 560.0)).contains_key("update-notice"),
                "{name} should show the update notice"
            );
        }
    }

    #[test]
    fn the_notice_of_the_copies_fits_in_the_smallest_window() {
        assert!(laid_out(scene_kept_no_folder, (860.0, 560.0)).contains_key("update-notice"));
        for scene in [scene_kept as fn(&mut Ui), scene_kept_no_folder] {
            let at = laid_out(scene, (860.0, 560.0));
            let (notice, add, folder) = (at["kept-notice"], at["kept-add"], at["kept-folder"]);
            assert!(add[0] + add[2] <= folder[0] && folder[0] + folder[2] <= notice[0] + notice[2]);
            if let Some(update) = at.get("update-notice") {
                assert!(notice[1] + notice[3] <= update[1] && update[1] + update[3] <= 560.0);
            }
            assert!(notice[1] + notice[3] <= 560.0 && at["nav-notebook"][1] + at["nav-notebook"][3] <= notice[1]);
        }
    }

    #[test]
    fn a_slow_refresh_keeps_ready_while_connection_refused_clears_it() {
        let wait_msg = |ui: &mut Ui| {
            let started = Instant::now();
            while !ui.drain() {
                assert!(started.elapsed() < Duration::from_secs(15), "refresh_llm never replied");
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        // Hold `/api/tags` open without answering so the 3 s refresh timeout fires.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let slow_url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for socket in listener.incoming().take(2) {
                if let Ok(socket) = socket {
                    held.push(socket);
                }
            }
            let _ = stop_rx.recv();
        });

        let (mut ready_ui, dir1) = ui_with_session("refresh-ready");
        ready_ui.config.summaries = Summaries::Local;
        ready_ui.config.saved = None;
        ready_ui.config.llm_url = slow_url.clone();
        ready_ui.llm_state = Some(ollama::State::Ready);

        let (mut unknown_ui, dir2) = ui_with_session("refresh-unknown");
        unknown_ui.config.summaries = Summaries::Local;
        unknown_ui.config.saved = None;
        unknown_ui.config.llm_url = slow_url;
        unknown_ui.llm_state = None;

        // Run both concurrently so the test only waits one 3 s timeout.
        ready_ui.refresh_llm();
        unknown_ui.check_llm();
        wait_msg(&mut ready_ui);
        wait_msg(&mut unknown_ui);
        drop(stop_tx);

        assert_eq!(ready_ui.llm_state, Some(ollama::State::Ready), "timeout must not replace Ready");
        assert_eq!(unknown_ui.llm_state, Some(ollama::State::NotRunning), "timeout when not Ready still reports NotRunning");

        // Connection refused (Ollama actually stopped) must still clear Ready.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused_url = format!("http://{}/v1", closed.local_addr().unwrap());
        drop(closed);
        ready_ui.config.llm_url = refused_url;
        ready_ui.refresh_llm();
        wait_msg(&mut ready_ui);
        assert_eq!(ready_ui.llm_state, Some(ollama::State::NotRunning), "connection refused must clear Ready");

        let _ = (std::fs::remove_dir_all(&dir1), std::fs::remove_dir_all(&dir2));
    }

    #[test]
    fn finishing_an_llm_download_checks_where_the_model_runs() {
        let url = llm::tests::serve_shown(vec![], r#"{"remote_host":"https://ollama.com"}"#, Duration::ZERO, |_| {});
        let (mut ui, dir) = ui_with_session("dl-done-check");
        ui.config.summaries = Summaries::Local;
        ui.config.accepted_destinations.clear();
        ui.config.saved = None;
        ui.config.llm_url = url;
        ui.config.llm_model = "my-notes".into();
        ui.llm_state = Some(ollama::State::Missing);
        ui.llm_runs_elsewhere = false;

        ui.dl.0.send(DlMsg::Done(Fetch::Llm, Ok("my-notes is ready for summaries.".into()))).unwrap();
        assert!(ui.drain());
        assert_eq!(ui.llm_state, None, "DlMsg::Done must call check_llm instead of blindly setting Ready");

        let started = Instant::now();
        while ui.llm_state.is_none() {
            assert!(started.elapsed() < Duration::from_secs(15), "check_llm never replied");
            ui.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ui.llm_state, Some(ollama::State::Ready));
        assert!(ui.llm_runs_elsewhere, "check_llm must discover that the downloaded model runs elsewhere");
        assert!(ui.destination().name().contains("Ollama's servers"));
        assert!(!ui.accepted());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
