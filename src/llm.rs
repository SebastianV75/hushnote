//! Summaries. By default from a local LLM over the OpenAI-compatible API
//! (`/v1/chat/completions`), which Ollama, llama-server (llama.cpp) and LM Studio all speak, so
//! nothing leaves the machine. Optionally through a coding agent's CLI the user is already
//! signed in to (Claude Code, Codex, OpenCode), which sends the transcript to that service. Nothing
//! is sent to a service or another computer until the person accepts it (see `destination`).
//!
//! Ollama uses a short context by default, so with it a long meeting is summarized in parts and
//! the partial summaries are then merged. The hosted models take a whole meeting at once.

use crate::config::{Config, Summaries};
use crate::destination::{self, Destination};
use crate::ollama::{self, Unsure};
use crate::run::{self, Job, Limits, Sign, Stop};
use crate::session::Line;
use crate::store::{Card, Meeting, Mode, Turn};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::{CString, OsString};
use std::io::{BufRead, BufReader, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long the local server may stay silent. A model that has to load and read a long prompt
/// on a CPU takes minutes to say its first word, so this only catches one that hung.
const LOCAL_SILENCE: Duration = Duration::from_secs(30 * 60);

/// How long `/api/show` may take to say where a local model runs. Generous so a busy computer
/// doesn't lose local summaries, while still catching a server that isn't answering.
const SHOW_LIMIT: Duration = Duration::from_secs(30);

/// For a service. It may think for minutes before its first word, and some commands say nothing
/// meanwhile.
const LIMITS: Limits = Limits { silence: Duration::from_secs(10 * 60), retrying: Duration::from_secs(2 * 60), total: Duration::from_secs(30 * 60) };

/// A title is a line that the session can do without.
const TITLE_LIMIT: Duration = Duration::from_secs(2 * 60);

/// Only to ask a command for its version.
const VERSION_LIMIT: Duration = Duration::from_secs(30);

const CANCELED: &str = "Canceled.";

const EMPTY: &str = "The local LLM returned an empty answer. Try again.";

const NO_ROOM: &str = "The local LLM ran out of room before finishing the summary. Give it a longer context, or use another model.";

const PART_CHARS: usize = 8_000;
/// Far more than any meeting; the hosted models take it in one go.
const CLI_PART_CHARS: usize = 600_000;

const SYSTEM: &str = "You are an assistant that writes clear, concise meeting notes in \
Markdown. Use only what is in the transcript and the user's notes; never invent facts. The \
transcript is automatic and may contain wrong words: interpret them with common sense. \"You\" is \
the user; \"Them\" are the other participants.";

const CLASS_SYSTEM: &str = "You are an assistant that writes clear, accurate study notes from a \
class for a student, in Markdown. Use only what is in the transcript and the student's notes; never invent \
facts, definitions or formulas. The transcript is automatic and may contain wrong words (names of \
terms and symbols especially): interpret them with common sense. \"You\" is the student; \"Them\" \
is the teacher or other students.";

fn system(mode: Mode) -> &'static str {
    match mode {
        Mode::Meeting => SYSTEM,
        Mode::Class => CLASS_SYSTEM,
    }
}

/// The section headings, fixed per language so a small model can't half-translate them.
struct Sections {
    language: &'static str,
    mode: Mode,
    /// The four headings, in the order they are written.
    headings: [&'static str; 4],
    none: &'static str,
    /// How a due day looks, e.g. "Thu or Mar 9".
    due: &'static str,
    /// Class mode only: the labels of "Core idea" and of the stressed-point blockquote.
    core: &'static str,
    note: &'static str,
}

const MEETING_ES: Sections = Sections {
    language: "Spanish",
    mode: Mode::Meeting,
    headings: ["Puntos clave", "Decisiones", "Pendientes", "Preguntas abiertas"],
    none: "Ninguno",
    due: "jue or 9 mar",
    core: "",
    note: "",
};

const MEETING_EN: Sections = Sections {
    language: "English",
    mode: Mode::Meeting,
    headings: ["Key points", "Decisions", "Action items", "Open questions"],
    none: "None",
    due: "Thu or Mar 9",
    core: "",
    note: "",
};

const CLASS_ES: Sections = Sections {
    language: "Spanish",
    mode: Mode::Class,
    // In short, takeaways, tasks, doubts. The topic sections in between are numbered.
    headings: ["En resumen", "Ideas clave", "Tareas y entregas", "Dudas para revisar"],
    none: "Ninguno",
    due: "jue or 9 mar",
    core: "Idea central",
    note: "Ojo",
};

const CLASS_EN: Sections = Sections {
    language: "English",
    mode: Mode::Class,
    headings: ["In short", "Key takeaways", "Tasks and due dates", "To double-check"],
    none: "None",
    due: "Thu or Mar 9",
    core: "Core idea",
    note: "Note",
};

fn sections(language: &str, mode: Mode) -> &'static Sections {
    match (language == "en", mode) {
        (true, Mode::Meeting) => &MEETING_EN,
        (false, Mode::Meeting) => &MEETING_ES,
        (true, Mode::Class) => &CLASS_EN,
        (false, Mode::Class) => &CLASS_ES,
    }
}

/// What the notes must look like, with the headings written out in the session's language.
fn format(s: &Sections) -> String {
    let [h0, h1, h2, h3] = s.headings;
    let (none, due) = (s.none, s.due);
    let task_rule = format!(
        "a task list, one line each: `- [ ] Owner does the task · due`. Add ` · due` only when a day \
         or date was said, as a short word such as {due}. \"{none}\" if there were none"
    );
    let body = match s.mode {
        Mode::Meeting => format!(
            "## {h0}\n(3 to 6 bullets with the most important things that were said: facts, requirements, \
             explanations, figures. Not the decisions or the tasks)\n\
             ## {h1}\n(bullets with what was decided or agreed; \"{none}\" if nothing was)\n\
             ## {h2}\n({task_rule})\n\
             ## {h3}\n(bullets; \"{none}\" if there were none)\n\
             Put names, dates, amounts and product names in `inline code` sparingly, only when it helps \
             scanning. If the user took notes, honour them: they are what matters most to the user, so \
             expand them with details from the transcript."
        ),
        Mode::Class => format!(
            "## {h0}\n(a paragraph of 2 to 3 sentences: what the class was about and why it matters)\n\
             ## {h1}\n(3 to 7 one-line bullets with the things worth remembering)\n\
             ## 1. <Topic name>\n**{core}:** one sentence\n\
             - **Term**: its definition in plain words, as it was explained\n  - nested sub-points: steps, \
             causes and effects, details\n\
             - the examples that were given; write formulas and rules in `inline code` (a fenced block if \
             they take several lines)\n\
             - a Markdown table whenever two or more things are contrasted\n\
             > **{note}:** something that was stressed or a common mistake (only when there is one)\n\
             ## 2. <Next topic>\n(same shape. One numbered section per main topic, grouped by topic and \
             not in transcript order, each in the order it is best taught; roughly one per 8 to 10 minutes \
             of class, and at least 2 when the content allows. Keep each definition, formula and example \
             inside the topic it belongs to. Be thorough, not thin)\n\
             ## {h2}\n({task_rule}; include homework, readings, exams and projects)\n\
             ## {h3}\n(bullets with passages that were unclear, contradictory or probably mis-transcribed, \
             quoting the odd phrase instead of guessing; \"{none}\" if there were none)\n\
             Write study notes: no emojis, no speaker names and no \"the teacher said\". One idea per \
             bullet, with the key terms in bold. If the student took notes, honour them: they are what \
             matters most, so expand them with details from the transcript.",
            core = s.core,
            note = s.note,
        ),
    };
    let intro = match s.mode {
        Mode::Meeting => "with exactly these four sections and these exact headings",
        Mode::Class => "as study notes organised by topic, with exactly this structure and these exact headings",
    };
    format!(
        "Write the notes in {lang}, {intro}:\n{body} Add nothing before or after the sections.",
        lang = s.language,
    )
}

#[derive(Clone)]
pub struct Llm {
    pub provider: Summaries,
    /// The local server and model.
    pub url: String,
    pub model: String,
    /// The model for a CLI provider; empty = the CLI's own default.
    pub cli_model: String,
    /// The meeting's language, "es" or "en": the notes are written in it.
    pub language: String,
    /// Whether the notes are for a meeting or a class.
    pub mode: Mode,
    /// The settings it started with, for the accepted destinations: the person can take one out of
    /// the file while this works, so they are looked up again before each request.
    pub config: RefCell<Config>,
    /// Cancels what it is writing.
    pub job: Job,
    limits: Limits,
    show_limit: Duration,
}

impl Llm {
    pub fn from_config(c: &Config) -> Llm {
        Llm {
            provider: c.summaries,
            url: c.llm_url.clone(),
            model: c.llm_model.clone(),
            cli_model: c.summary_cli_model.clone(),
            language: c.language.clone(),
            mode: Mode::Meeting,
            config: RefCell::new(c.clone()),
            job: Job::default(),
            limits: LIMITS,
            show_limit: SHOW_LIMIT,
        }
    }

    pub fn with_mode(mut self, mode: Mode) -> Llm {
        self.mode = mode;
        self
    }

    /// Who writes the summary, for "Summary by …": "Qwen3 4B", "Claude", "Claude (sonnet)".
    pub fn by(&self) -> String {
        match self.provider {
            Summaries::Local => model_name(&self.model),
            p if self.cli_model.is_empty() => p.label().to_string(),
            p => format!("{} ({})", p.label(), self.cli_model),
        }
    }
}

/// "qwen3:4b-instruct-2507-q4_K_M" → "Qwen3 4B": the family and the size of an Ollama tag.
pub fn model_name(tag: &str) -> String {
    let (family, variant) = tag.split_once(':').unwrap_or((tag, ""));
    let mut name: String = family.chars().take(1).flat_map(char::to_uppercase).chain(family.chars().skip(1)).collect();
    let size = variant.split('-').next().unwrap_or("");
    if !size.is_empty() && size != "latest" {
        name.push(' ');
        name.push_str(&size.to_uppercase());
    }
    name
}

impl Summaries {
    pub const ALL: [Summaries; 4] = [Summaries::Local, Summaries::Claude, Summaries::Codex, Summaries::OpenCode];

    pub fn label(self) -> &'static str {
        match self {
            Summaries::Local => "Local",
            Summaries::Claude => "Claude",
            Summaries::Codex => "Codex",
            Summaries::OpenCode => "OpenCode",
        }
    }

    /// The command line tool, for the hosted providers.
    pub fn binary(self) -> Option<&'static str> {
        match self {
            Summaries::Local => None,
            Summaries::Claude => Some("claude"),
            Summaries::Codex => Some("codex"),
            Summaries::OpenCode => Some("opencode"),
        }
    }

    /// Whether it can be used right now: the local one always (Ollama is checked apart), a CLI
    /// when it is on `PATH`.
    pub fn installed(self) -> bool {
        self.binary().is_none_or(|b| find_binary(b).is_some())
    }

    /// What it needs. Where the text goes is in `Destination`.
    pub fn note(self) -> &'static str {
        match self {
            Summaries::Local => "",
            Summaries::Claude => "Uses your Claude subscription through Claude Code.",
            Summaries::Codex => "Uses your ChatGPT subscription through Codex.",
            Summaries::OpenCode => "Uses OpenCode's free models; no account needed.",
        }
    }

    pub fn install_hint(self) -> &'static str {
        match self {
            Summaries::Local => "",
            Summaries::Claude => "Install Claude Code and sign in: npm i -g @anthropic-ai/claude-code, then run claude once.",
            Summaries::Codex => "Install Codex and sign in: npm i -g @openai/codex, then codex login.",
            Summaries::OpenCode => "Install OpenCode: npm i -g @opencode/cli (or curl -fsSL https://opencode.ai/v2/install | bash).",
        }
    }
}

pub fn find_binary(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

pub fn transcript_text(lines: &[Line]) -> String {
    lines.iter().map(|l| format!("[{}] {}: {}\n", clock(l.t_ms), l.speaker.name(), l.text)).collect()
}

pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

/// Splits the transcript into pieces of whole lines.
fn parts(text: &str, size: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for line in text.lines() {
        let last = out.last_mut().unwrap();
        if !last.is_empty() && last.len() + line.len() > size {
            out.push(String::new());
        }
        let last = out.last_mut().unwrap();
        last.push_str(line);
        last.push('\n');
    }
    out
}

/// How to call OpenCode so that a summary loads none of the person's configuration, plugins or
/// instructions, reads none of their files and stays out of their session history.
///
/// Version 2 dropped `--pure`, and answers through the person's background service if it is
/// running; `--standalone` starts a private one. Version 1, still what `opencode-ai` installs
/// from npm, rejects that flag and only leaves the configuration aside by its folder.
///
/// An error means nothing may be sent: up to 1.3.2 the transcript stays on disk, because
/// `OPENCODE_DB` is ignored or taken for the name of a file. 1.3.4 is the oldest one supported.
fn opencode_command(cmd: &mut Command, version: &str, model: &str, config_dir: &Path) -> Result<(), String> {
    let number = opencode_version(version).ok_or("Couldn't read OpenCode's version, so nothing was sent. Try: opencode upgrade")?;
    if number < [1, 3, 4] {
        let [a, b, c] = number;
        return Err(format!("Update OpenCode (opencode upgrade): version {a}.{b}.{c} may keep a copy of the transcript."));
    }
    let old = number[0] == 1;
    // Without a model it is OpenCode's own, as the app says, whatever else is set up.
    let provider = model.split('/').next().filter(|p| !p.is_empty()).unwrap_or("opencode");
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if name.starts_with("OPENCODE_") && (model.is_empty() || name != "OPENCODE_API_KEY") {
            cmd.env_remove(&*name);
        }
    }
    cmd.arg("run");
    if old {
        // An `opencode` installed with mise asks mise for the version to run, and mise keeps that in
        // the same folder.
        if let Some(mise) = mise_config_dir(|name| std::env::var_os(name).filter(|v| !v.is_empty())) {
            cmd.env("MISE_CONFIG_DIR", mise);
        }
        cmd.env("XDG_CONFIG_HOME", config_dir);
        cmd.env("OPENCODE_PURE", "1").env("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1");
        // Where it looks for `~/.opencode`, which holds settings and commands to run too.
        cmd.env("OPENCODE_TEST_HOME", config_dir);
        if model.is_empty() {
            // Signed out, only the free models are left.
            cmd.env("OPENCODE_AUTH_CONTENT", "{}");
        }
    } else {
        cmd.arg("--standalone").env("OPENCODE_CONFIG_DIR", config_dir);
    }
    // The database holds the sessions, and in version 2 the accounts too: those can't be used
    // without also saving the transcript there.
    cmd.env("OPENCODE_DB", ":memory:");
    for off in ["OPENCODE_DISABLE_PROJECT_CONFIG", "OPENCODE_DISABLE_CLAUDE_CODE", "OPENCODE_DISABLE_AUTOUPDATE"] {
        cmd.env(off, "1");
    }
    // `run` turns down whatever would "ask". The free models refuse a request that doesn't offer
    // these two tools, so they are offered and never allowed (anomalyco/opencode#51241).
    //
    // Without compaction off, a text that nearly fills the model is swapped for a short version of
    // it, and the summary would be of that.
    let config = serde_json::json!({
        "compaction": {"auto": false},
        "permission": {"*": "deny", "bash": "ask", "read": "ask"},
        "enabled_providers": [provider],
        "share": "disabled",
        "snapshot": false,
        "autoupdate": false,
    });
    cmd.env("OPENCODE_CONFIG_CONTENT", config.to_string());
    // With a title of its own, OpenCode doesn't send the text again to ask for one.
    cmd.args(["--title", "Hushnote", "--format", "json"]);
    if !model.is_empty() {
        cmd.args(["-m", model]);
    }
    cmd.arg("Follow the instructions below. Answer with the text only; don't use tools.");
    Ok(())
}

/// Where mise keeps its configuration, given the variables it reads.
fn mise_config_dir(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let config = || var("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(var("HOME")?).join(".config")));
    var("MISE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(config()?.join("mise")))
}

/// The version in `opencode --version`: "opencode v2.5.1" or "1.19.6".
fn opencode_version(told: &str) -> Option<[u32; 3]> {
    let word = told.split_whitespace().last()?.trim_start_matches('v');
    let mut numbers = word.split(['-', '+']).next()?.split('.').map(|n| n.parse().ok());
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(version)
}

/// Why `opencode run --format json` failed, from its last `error` event.
fn opencode_error(stdout: &str) -> Option<String> {
    let events = stdout.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    let event = events.filter(|j| j["type"] == "error").last()?;
    let error = &event["error"];
    // The provider's own words count tokens, or say to "run compaction".
    // 1.19.6 also calls it an overflow when they ask to slow down.
    let says = |code: &str| error.to_string().contains(code);
    if says("context_length_exceeded") || error["name"] == "ContextOverflowError" && !says("rate_limit") {
        return Some("the text is too long for this model.".into());
    }
    let told = error["message"].as_str().or(error["data"]["message"].as_str()).or(error["name"].as_str());
    Some(told.unwrap_or("it reported an error.").to_string())
}

/// The answer in `opencode run --format json`, or why it isn't whole.
///
/// OpenCode answers in steps, and prints the text of the failed ones too. Only a step that ends
/// in `stop` finishes the answer. One that ends in `length` ran out of room and the next one goes
/// on from there, in the middle of a word if need be. Any other (retried, cut or spent on a tool)
/// is started over by the next one. The end of a retried step can arrive last, so each event
/// counts only for the message of the step in course. A step that used a tool isn't the answer
/// even if it says `stop`, and one that only thought isn't either: 2.6.5 and later ask it to go on.
///
/// It is an error when the answer may be something else: if there is a step after the one that
/// finished it, which is what OpenCode 1 does when it shortens the conversation (1.3.4 even when
/// told not to), or if a step spent on a tool said more than the answer does, which then is
/// likely "The summary is above".
fn opencode_text(stdout: &str) -> Result<String, &'static str> {
    const CUT: &str = "the answer arrived cut short. Try again.";
    let (mut before, mut text, mut reason, mut message) = (String::new(), String::new(), String::new(), String::new());
    let (mut spent, mut tool) = (0, false);
    for event in stdout.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        let part = &event["part"];
        let of = part["messageID"].as_str().or(event["messageID"].as_str()).unwrap_or_default();
        match event["type"].as_str().unwrap_or_default() {
            "step_start" => {
                if reason == "stop" && !text.trim().is_empty() {
                    return Err("it gave more than one answer. Try again.");
                }
                if reason == "tool-calls" {
                    spent = spent.max(text.trim().len());
                }
                if reason == "length" {
                    before.push_str(&text);
                } else if !before.is_empty() && !reason.is_empty() {
                    // It was going on with a cut answer and did something else: what follows
                    // may be the rest or a new answer.
                    return Err(CUT);
                }
                text.clear();
                reason.clear();
                tool = false;
                message = of.to_string();
            }
            _ if of != message => {}
            "retry" => text.clear(),
            "text" => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(part["text"].as_str().unwrap_or_default());
            }
            "tool_use" => tool = true,
            "step_finish" => reason = part["reason"].as_str().unwrap_or_default().to_string(),
            _ => {}
        }
        if tool && reason == "stop" {
            reason = "tool-calls".into();
        }
    }
    match reason.as_str() {
        "stop" => {
            let answer = before + &text;
            if spent > answer.trim().len() { Err("the model tried to use a tool in the middle of the answer. Try again.") } else { Ok(answer) }
        }
        "length" => Err("the model ran out of room before the end."),
        "tool-calls" => Err("the model tried to use a tool instead of answering."),
        _ => Err(CUT),
    }
}

/// The answer in `claude -p --output-format stream-json`, or why there isn't one: its last event
/// has either.
fn claude_text(stdout: &str) -> Result<String, String> {
    let events = stdout.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok());
    let Some(end) = events.filter(|j| j["type"] == "result").last() else { return Ok(String::new()) };
    let text = end["result"].as_str().or(end["errors"][0].as_str()).unwrap_or_default();
    if end["is_error"] != true {
        return Ok(text.to_string());
    }
    Err(if text.is_empty() { "it reported an error.".into() } else { brief(text.to_string()) })
}

/// What a line of a service's command says about how it is doing.
fn sign(provider: Summaries, line: &str) -> Sign {
    let json = || serde_json::from_str::<serde_json::Value>(line).unwrap_or_default();
    let wait = match provider {
        Summaries::Claude if line.contains("api_retry") => {
            let event = json();
            (event["subtype"] == "api_retry").then(|| event["retry_delay_ms"].as_u64().unwrap_or(0))
        }
        Summaries::OpenCode if line.contains("retry") => {
            let event = json();
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
            (event["type"] == "retry").then(|| event["nextRetryAt"].as_u64().unwrap_or(0).saturating_sub(now))
        }
        // It only says so to people, without a time.
        Summaries::Codex => line.contains("Reconnecting...").then_some(0),
        _ => None,
    };
    match wait {
        None => Sign::Progress,
        Some(ms) if ms > LIMITS.retrying.as_millis() as u64 => Sign::RetryLater,
        Some(_) => Sign::Retry,
    }
}

/// "10 minutes", for the errors.
fn minutes(time: Duration) -> String {
    format!("{} minutes", time.as_secs() / 60)
}

/// Strips the `<think>…</think>` blocks some models (Qwen3, DeepSeek-R1) write.
#[derive(Default)]
struct ThinkFilter {
    buf: String,
    thinking: bool,
}

impl ThinkFilter {
    fn push(&mut self, s: &str) -> String {
        self.buf.push_str(s);
        let mut out = String::new();
        loop {
            if self.thinking {
                match self.buf.find("</think>") {
                    Some(i) => {
                        self.buf.drain(..i + "</think>".len());
                        self.thinking = false;
                    }
                    None => return out,
                }
            } else {
                match self.buf.find("<think>") {
                    Some(i) => {
                        out.push_str(&self.buf[..i]);
                        self.buf.drain(..i + "<think>".len());
                        self.thinking = true;
                    }
                    None => {
                        // Keep a possible "<thi" split at the end.
                        let keep = (1.."<think>".len()).rev()
                            .find(|&n| self.buf.ends_with(&"<think>"[..n])).unwrap_or(0);
                        let cut = self.buf.len() - keep;
                        out.push_str(&self.buf[..cut]);
                        self.buf.drain(..cut);
                        return out;
                    }
                }
            }
        }
    }
}

/// What an error answer says: `{"error": {"message": "…"}}`, `{"error": "…"}`, `{"message": "…"}`.
fn server_error(json: &serde_json::Value) -> Option<String> {
    let e = json.get("error").or(json.get("message")).filter(|e| !e.is_null())?;
    Some(brief(e["message"].as_str().or(e.as_str()).map_or_else(|| e.to_string(), str::to_string)))
}

/// Short enough for the footer.
fn brief(s: String) -> String {
    match s.char_indices().nth(300) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s,
    }
}

struct Answer {
    text: String,
    /// False when the model stopped because it ran out of room, not because it was done.
    whole: bool,
}

/// Reads a streamed chat answer. Only one that got to its end counts: a server that fails halfway
/// (Ollama out of memory, or stopped) reports it inside the stream or just closes it, and half a
/// summary must not take the place of a good one.
fn read_stream(reader: impl BufRead, mut on_delta: impl FnMut(&str)) -> Result<Answer, String> {
    let mut filter = ThinkFilter::default();
    let mut text = String::new();
    let mut end: Option<String> = None;
    let mut plain = String::new(); // an answer that is not a stream
    for line in reader.lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) if end.is_some() => break, // it was done already
            Err(e) => return Err(format!("The local LLM's answer was cut off: {e}")),
        };
        let Some(data) = line.strip_prefix("data:") else {
            if plain.len() < 1 << 20 {
                plain.push_str(&line);
            }
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            end.get_or_insert_default();
            break;
        }
        let Ok(json) = serde_json::from_str::<serde_json::Value>(data) else { continue };
        if let Some(e) = server_error(&json) {
            return Err(format!("The local LLM stopped halfway: {e}"));
        }
        let choice = &json["choices"][0];
        if let Some(delta) = choice["delta"]["content"].as_str() {
            let clean = filter.push(delta);
            if !clean.is_empty() {
                text.push_str(&clean);
                on_delta(&clean);
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str().filter(|r| !r.is_empty()) {
            end = Some(reason.to_string());
        }
    }
    let Some(end) = end else {
        let json = serde_json::from_str(&plain).unwrap_or_default();
        return Err(match server_error(&json) {
            Some(e) => format!("The local LLM couldn't answer: {e}"),
            None => "The local LLM's answer was cut off. Try again.".into(),
        });
    };
    if end == "abort" || end == "error" {
        return Err("The local LLM stopped halfway. Try again.".into());
    }
    Ok(Answer { text: text.trim().to_string(), whole: end != "length" })
}

/// The folder of one call to a CLI: a summary and a question can run at the same time, and must
/// not read each other's answer. Only this user can open it, and it goes when dropped.
struct Folder(PathBuf);

impl Folder {
    fn create(binary: &str) -> std::io::Result<Folder> {
        let name = std::env::temp_dir().join(format!("hushnote-{binary}-XXXXXX"));
        let name = CString::new(name.into_os_string().into_vec())?.into_raw();
        // SAFETY: mkdtemp writes over the six X of a string that ends in NUL, and keeps its length.
        let (made, name) = unsafe { (!libc::mkdtemp(name).is_null(), CString::from_raw(name)) };
        if !made {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Folder(OsString::from_vec(name.into_bytes()).into()))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Per-server FIFO queue so local requests from this app take turns on a server that handles one
/// request at a time, instead of timing out `/api/show` behind our own summary.
#[derive(Default)]
struct LocalTurns {
    next: u64,
    queues: HashMap<String, VecDeque<u64>>,
}

fn local_turns() -> &'static (Mutex<LocalTurns>, Condvar) {
    static TURNS: OnceLock<(Mutex<LocalTurns>, Condvar)> = OnceLock::new();
    TURNS.get_or_init(|| (Mutex::new(LocalTurns::default()), Condvar::new()))
}

struct LocalTurn {
    key: String,
    ticket: u64,
}

impl Drop for LocalTurn {
    fn drop(&mut self) {
        let (lock, cvar) = local_turns();
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = state.queues.get_mut(&self.key) {
            queue.retain(|&t| t != self.ticket);
            if queue.is_empty() {
                state.queues.remove(&self.key);
            }
        }
        cvar.notify_all();
    }
}

#[cfg(test)]
fn local_turn_queue_len(url: &str) -> usize {
    let key = ollama::base(url).to_lowercase();
    let state = local_turns().0.lock().unwrap_or_else(|e| e.into_inner());
    state.queues.get(&key).map_or(0, VecDeque::len)
}

impl Llm {
    /// An answer with something in it, even if it ran out of room.
    fn chat(&self, system: &str, user: &str, on_delta: impl FnMut(&str)) -> Result<String, String> {
        let text = self.answer(system, user, on_delta)?.text;
        if text.is_empty() { Err(EMPTY.into()) } else { Ok(text) }
    }

    /// Everything that is sent goes through here, so this is where it is checked.
    fn answer(&self, system: &str, user: &str, mut on_delta: impl FnMut(&str)) -> Result<Answer, String> {
        if self.job.canceled() {
            return Err(CANCELED.into());
        }
        let mut to = Destination::new(self.provider, &self.url, &self.model, &self.cli_model);
        self.allowed(&to)?;
        if self.provider != Summaries::Local {
            let text = self.run_cli(system, user)?;
            on_delta(&text);
            return Ok(Answer { text, whole: true });
        }
        let _turn = self.local_turn()?;
        self.allowed(&to)?; // again: permissions may have been revoked while waiting
        // A copy of a cloud model keeps any name. Ask Ollama, but only after the place in
        // `llm_url` is already accepted, so another computer is not contacted first.
        if !destination::named_as_cloud(&self.model) {
            if self.runs_elsewhere()? {
                to = Destination::knowing_cloud(self.provider, &self.url, &self.model, &self.cli_model, true);
            }
            self.allowed(&to)?; // again: the question took a while
        }
        self.chat_local(system, user, on_delta)
    }

    /// Waits for any in-flight local request from this app to the same server to finish, so
    /// `/api/show` doesn't time out behind our own work on a one-request-at-a-time server.
    /// Returns immediately when nothing else is running, respects Cancel and `self.limits.total`.
    fn local_turn(&self) -> Result<LocalTurn, String> {
        let key = ollama::base(&self.url).to_lowercase();
        let (lock, cvar) = local_turns();
        let ticket = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            let ticket = state.next;
            state.next += 1;
            state.queues.entry(key.clone()).or_default().push_back(ticket);
            ticket
        };
        let guard = LocalTurn { key: key.clone(), ticket };
        let started = std::time::Instant::now();
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            while state.queues.get(&key).and_then(VecDeque::front) != Some(&ticket) {
                if self.job.canceled() {
                    return Err(CANCELED.into());
                }
                let Some(left) = self.limits.total.checked_sub(started.elapsed()) else {
                    return Err("Nothing was sent: the local LLM is still busy with another request. Try again.".into());
                };
                let wait = left.min(Duration::from_millis(25));
                state = cvar.wait_timeout(state, wait).unwrap_or_else(|e| e.into_inner()).0;
            }
        }
        if self.job.canceled() {
            return Err(CANCELED.into());
        }
        Ok(guard)
    }

    /// Whether Ollama runs the model on another server. Without a clear answer nothing is sent.
    fn runs_elsewhere(&self) -> Result<bool, String> {
        let agent = ollama::agent(&self.url, self.show_limit.min(self.limits.total));
        if !self.job.uses(&agent) {
            return Err(CANCELED.into());
        }
        let answer = ollama::runs_elsewhere(&agent, &self.url, &self.model);
        if self.job.canceled() {
            return Err(CANCELED.into());
        }
        answer.map_err(|unsure| {
            let why = match unsure {
                Unsure::NoAnswer(e) if ollama::is_busy_timeout(&e) => "it took too long".into(),
                Unsure::NoAnswer(ureq::Error::Io(e)) if matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset) => "it closed the connection".into(),
                Unsure::NoAnswer(e) => return self.unreachable(e),
                Unsure::Unclear(why) => why,
            };
            format!("Nothing was sent: the local LLM didn't say whether {} runs on this computer or on another server ({why}). Try again.", self.model)
        })
    }

    fn unreachable(&self, e: ureq::Error) -> String {
        let to = Destination::new(self.provider, &self.url, &self.model, &self.cli_model);
        let through = to.proxy().map(|proxy| format!(" through the proxy {proxy}")).unwrap_or_default();
        format!(
            "Could not reach the local LLM at {}{through} ({e}). Is Ollama running? Start it with `sudo systemctl enable --now ollama`, then download {} from Home.",
            self.url, self.model
        )
    }

    /// Whether `to` may receive the text now. Re-reads the settings: a permission can be taken
    /// out while a summary is being written.
    fn allowed(&self, to: &Destination) -> Result<(), String> {
        let (before, now) = {
            let mut config = self.config.borrow_mut();
            let before = to.accepted(&config.accepted_destinations);
            config.drop_revoked();
            (before, to.accepted(&config.accepted_destinations))
        };
        if before && !now {
            return Err(format!("Stopped. You no longer allow sending your text to {}.", to.name()));
        }
        if !now {
            return Err(format!("Nothing was sent: you haven't accepted sending your text to {}. Hushnote asks when you write a summary in the app.", to.name()));
        }
        Ok(())
    }

    /// Runs the provider's CLI once, with the prompt on stdin, in an empty folder and without
    /// tools, and returns its answer.
    fn run_cli(&self, system: &str, user: &str) -> Result<String, String> {
        let name = self.provider.label();
        let binary = self.provider.binary().unwrap_or_default();
        let exe = find_binary(binary).ok_or_else(|| format!("{name} isn't installed. {}", self.provider.install_hint()))?;
        self.run_exe(&exe, system, user)
    }

    fn run_exe(&self, exe: &Path, system: &str, user: &str) -> Result<String, String> {
        let name = self.provider.label();
        let binary = self.provider.binary().unwrap_or_default();
        let folder = Folder::create(binary).map_err(|e| format!("Couldn't create a temporary folder: {e}"))?;
        let dir = &folder.0;
        let answer_file = dir.join("answer.md");
        let mut cmd = Command::new(exe);
        cmd.current_dir(dir);
        let model = self.cli_model.trim();
        let stdin = match self.provider {
            Summaries::Claude => {
                cmd.args(["-p", "--system-prompt", system, "--tools", "", "--no-session-persistence", "--setting-sources", ""]);
                // As text it says nothing until the end, which looks the same as hanging.
                cmd.args(["--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
                if !model.is_empty() {
                    cmd.args(["--model", model]);
                }
                user.to_string()
            }
            Summaries::Codex => {
                // The user's config can carry hooks, MCP servers or a model their plan lacks;
                // a summary needs none of it.
                cmd.args(["exec", "--skip-git-repo-check", "--ephemeral", "--ignore-user-config", "--sandbox", "read-only"]);
                cmd.arg("-o").arg(&answer_file);
                if !model.is_empty() {
                    cmd.args(["-m", model]);
                }
                cmd.arg("-");
                format!("{system}\n\n{user}")
            }
            Summaries::OpenCode => {
                // From the same folder as the summary: mise can choose another version in each.
                let limits = Limits { total: VERSION_LIMIT, ..LIMITS };
                let version = match run::run(Command::new(exe).arg("--version").current_dir(dir), Vec::new(), limits, &self.job, |_| Sign::Progress) {
                    Ok(out) => out.stdout,
                    Err(Stop::Canceled) => return Err(CANCELED.into()),
                    Err(_) => String::new(),
                };
                let config_dir = dir.join("config");
                std::fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;
                opencode_command(&mut cmd, &version, model, &config_dir)?;
                format!("{system}\n\n{user}")
            }
            Summaries::Local => unreachable!(),
        };
        let out = run::run(&mut cmd, stdin.into_bytes(), self.limits, &self.job, |line| sign(self.provider, line)).map_err(|stop| {
            let why = match stop {
                Stop::Canceled => return CANCELED.to_string(),
                Stop::Failed(e) => return format!("Couldn't start {binary}: {e}"),
                Stop::Silent => format!("it said nothing for {}.", minutes(self.limits.silence)),
                Stop::Retrying => "its service isn't answering.".into(),
                Stop::TooLong => format!("it didn't finish in {}.", minutes(self.limits.total)),
            };
            format!("{name} couldn't write the summary: {why} Try again later.")
        })?;
        let stdout = out.stdout;
        let mut cut = None;
        let answer = match self.provider {
            Summaries::Codex => std::fs::read_to_string(&answer_file).unwrap_or_default(),
            Summaries::OpenCode => opencode_text(&stdout).unwrap_or_else(|why| {
                cut = Some(why);
                String::new()
            }),
            _ => claude_text(&stdout).map_err(|told| format!("{name} couldn't write the summary: {told}"))?,
        };
        let answer = answer.trim().to_string();
        // OpenCode 1.3.4 can fail and still say all went well. A retry that worked prints no error.
        if let Some(told) = opencode_error(&stdout).filter(|_| self.provider == Summaries::OpenCode) {
            return Err(format!("{name} couldn't write the summary: {told}"));
        }
        if !out.status.success() || answer.is_empty() {
            // Without events it never got to answer, and the last line says why.
            let events = self.provider != Summaries::Codex && stdout.starts_with('{');
            if let Some(why) = cut.filter(|_| events) {
                return Err(format!("{name} couldn't write the summary: {why}"));
            }
            let stdout = if events { "" } else { &stdout };
            let last = out.stderr.lines().chain(stdout.lines()).filter(|l| !l.trim().is_empty()).last().unwrap_or("no answer").trim().to_string();
            return Err(format!("{name} couldn't write the summary: {last}"));
        }
        Ok(answer)
    }

    fn chat_local(&self, system: &str, user: &str, on_delta: impl FnMut(&str)) -> Result<Answer, String> {
        let url = format!("{}/chat/completions", self.url.trim_end_matches('/'));
        // The original Qwen3 thinks before answering unless told not to; notes don't need it, and
        // on a CPU it would take minutes. (The 2507 instruct models never think.)
        let hybrid_qwen3 = self.model.starts_with("qwen3") && !self.model.contains("2507");
        let user = if hybrid_qwen3 { format!("{user}\n/no_think") } else { user.to_string() };
        let body = serde_json::json!({
            "model": self.model,
            "stream": true,
            "temperature": 0.3,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        });
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(destination::proxy(&url))
            .timeout_resolve(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global((self.limits.total < LIMITS.total).then_some(self.limits.total))
            .timeout_per_read(Some(LOCAL_SILENCE))
            .http_status_as_error(false)
            // A 301, 302 or 303 would be followed as a GET without the body, and the second
            // server's answer would be saved as the summary.
            .max_redirects(0)
            .build()
            .into();
        if !self.job.uses(&agent) {
            return Err(CANCELED.into());
        }
        let answer = self.ask_local(&agent, &url, &body, on_delta);
        // A connection cut by Cancel can look like any other error, or like a normal end.
        if self.job.canceled() { Err(CANCELED.into()) } else { answer }
    }

    fn ask_local(&self, agent: &ureq::Agent, url: &str, body: &serde_json::Value, on_delta: impl FnMut(&str)) -> Result<Answer, String> {
        let response = agent.post(url).send_json(body).map_err(|e| match e {
            ureq::Error::Timeout(ureq::Timeout::PerRead) => {
                format!("The local LLM took the request but said nothing for {}.", minutes(LOCAL_SILENCE))
            }
            ureq::Error::Io(e) if matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset) => {
                "The local LLM closed the connection without answering. Try again.".into()
            }
            e => self.unreachable(e),
        })?;
        let status = response.status();
        if !status.is_success() {
            let text = response.into_body().read_to_string().unwrap_or_default();
            let why = match serde_json::from_str(&text) {
                Ok(json) => server_error(&json),
                Err(_) => Some(brief(text.trim().to_string())).filter(|t| !t.is_empty() && !t.starts_with('<')),
            };
            let why = why.unwrap_or_else(|| status.to_string());
            return Err(format!("The local LLM couldn't answer: {why}"));
        }
        read_stream(BufReader::new(response.into_body().into_reader()), on_delta)
    }

    /// Writes the final notes; `on_delta` receives the text as it arrives.
    pub fn summarize(&self, notes: &str, lines: &[Line], on_delta: impl FnMut(&str)) -> Result<String, String> {
        let transcript = transcript_text(lines);
        if transcript.trim().is_empty() && notes.trim().is_empty() {
            return Err("There is no transcript and no notes to summarize.".into());
        }
        let sections = sections(&self.language, self.mode);
        let size = if self.provider == Summaries::Local { PART_CHARS } else { CLI_PART_CHARS };
        let pieces = parts(&transcript, size);
        let material = if pieces.len() <= 1 {
            format!("Transcript:\n{transcript}")
        } else {
            let mut partial = String::new();
            for (i, piece) in pieces.iter().enumerate() {
                let (what, extract) = match self.mode {
                    Mode::Meeting => ("meeting", "the key points, decisions and action items (with owners)"),
                    Mode::Class => (
                        "class",
                        "grouped by topic: the concepts with their definitions, the examples, formulas, \
                         contrasts between things, what the teacher stressed, the tasks with their due \
                         dates, and any unclear passages",
                    ),
                };
                let prompt = format!(
                    "This is part {} of {} of a {what}. Extract {extract} as bullets, in {}. \
                     Bullets only.\n\n{piece}",
                    i + 1,
                    pieces.len(),
                    sections.language
                );
                // A part where nothing happened may well come back empty.
                let Answer { text: summary, whole } = self.answer(system(self.mode), &prompt, |_| {})?;
                if summary.is_empty() && !whole {
                    return Err(NO_ROOM.into()); // it only got to think
                }
                if !summary.is_empty() {
                    partial.push_str(&format!("### Part {}\n{summary}\n\n", i + 1));
                }
            }
            if partial.is_empty() {
                return Err(EMPTY.into());
            }
            let what = if self.mode == Mode::Class { "class" } else { "meeting" };
            format!("Partial notes of the {what}, in order:\n{partial}")
        };
        let notes = if notes.trim().is_empty() { "(the user took no notes)".to_string() } else { notes.to_string() };
        let prompt = format!("The user's notes:\n{notes}\n\n{material}\n\n{}", format(sections));
        let answer = self.answer(system(self.mode), &prompt, on_delta)?;
        if !answer.whole {
            return Err(NO_ROOM.into());
        }
        if answer.text.is_empty() {
            return Err(EMPTY.into());
        }
        Ok(answer.text)
    }

    /// A short title for the meeting.
    pub fn title(&self, summary: &str) -> Result<String, String> {
        let what = if self.mode == Mode::Class { "class" } else { "meeting" };
        let prompt = format!(
            "Write a 3 to 6 word title for this {what}, in {}, without quotes or a final period:\n\n{summary}",
            sections(&self.language, self.mode).language
        );
        let short = Llm { limits: Limits { total: TITLE_LIMIT, ..self.limits }, ..self.clone() };
        let t = short.chat(system(self.mode), &prompt, |_| {})?;
        Ok(t.lines().next().unwrap_or("").trim_matches(['"', '#', ' ', '*']).to_string())
    }

    /// 5 to 10 review questions with answers, from the class summary (or, with no summary
    /// yet, the start of the transcript) and the student's notes.
    pub fn review(&self, summary: &str, notes: &str, lines: &[Line]) -> Result<Vec<Card>, String> {
        let material = if summary.trim().is_empty() {
            let size = if self.provider == Summaries::Local { PART_CHARS } else { CLI_PART_CHARS };
            let t = parts(&transcript_text(lines), size).swap_remove(0);
            if t.trim().is_empty() && notes.trim().is_empty() {
                return Err("There is no summary, transcript or notes to write review questions from.".into());
            }
            format!("Transcript of the class (automatic, may contain wrong words):\n{t}")
        } else {
            format!("Summary of the class:\n{}", summary.trim())
        };
        let answer = self.chat(system(self.mode), &review_prompt(&material, notes, &self.language), |_| {})?;
        let cards = parse_review(&answer);
        if cards.is_empty() {
            return Err("The model did not return usable questions. Try again, or pick Claude or Codex.".into());
        }
        Ok(cards)
    }
}

/// Characters of a whole "Ask your notes" prompt (material, chat history and question) that the
/// local model is given: about two parts' worth. The hosted models use the large limit.
pub const LOCAL_ASK_CHARS: usize = PART_CHARS * 2;
/// Earlier turns of the chat sent along, so follow-up questions work.
pub const HISTORY_TURNS: usize = 6;
/// An earlier answer is cut to this many characters when it goes back in the prompt.
const HISTORY_ANSWER_CHARS: usize = 1_200;
/// Room kept for the instructions and the question's framing.
const ASK_OVERHEAD: usize = 600;

/// What a question is asked about.
pub enum Scope<'a> {
    /// The open session: summary, notes, review questions and as much transcript as fits.
    Session(&'a Meeting),
    /// Every class of a subject (the summaries only), in any order.
    Subject { name: &'a str, classes: Vec<&'a Meeting> },
}

/// The first `max` characters, cut at a line break when there is one.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    match cut.rfind('\n') {
        Some(i) if i > 0 => cut[..i].to_string(),
        _ => cut,
    }
}

fn used(s: &str) -> usize {
    s.chars().count()
}

/// The material the answer must come from, at most about `limit` characters.
pub fn ask_context(scope: &Scope, limit: usize) -> String {
    match scope {
        Scope::Session(m) => session_context(m, limit),
        Scope::Subject { name, classes } => subject_context(name, classes, limit),
    }
}

fn session_context(m: &Meeting, limit: usize) -> String {
    let what = if m.mode == Mode::Class { "class" } else { "meeting" };
    let mut out = format!("This {what}: \"{}\" ({})\n", m.title.trim(), m.date);
    // The summary and the notes come first and are never dropped, only cut if they alone are
    // too long.
    let mut left = limit.saturating_sub(used(&out));
    fn add(out: &mut String, left: &mut usize, label: &str, body: &str) {
        if body.trim().is_empty() {
            return;
        }
        let body = clip(body.trim(), left.saturating_sub(used(label) + 4));
        *left = left.saturating_sub(used(&body) + used(label) + 4);
        out.push_str(&format!("\n{label}:\n{body}\n"));
    }
    add(&mut out, &mut left, "Summary", &m.summary);
    add(&mut out, &mut left, "The student's own notes", &m.notes);
    if !m.review.is_empty() {
        let cards: String = m.review.iter().map(|c| format!("Q: {}\nA: {}\n", c.question.trim(), c.answer.trim())).collect();
        if used(&cards) + 100 <= left {
            add(&mut out, &mut left, "Review questions", &cards);
        }
    }
    let transcript = transcript_text(&m.lines);
    if !transcript.trim().is_empty() {
        let label = "Transcript (automatic, may contain wrong words)";
        if used(&transcript) <= left.saturating_sub(used(label) + 4) {
            add(&mut out, &mut left, label, &transcript);
        } else if left > 1_000 {
            let body = clip(&transcript, left - used(label) - 80);
            out.push_str(&format!("\n{label}, cut: only the beginning of the class fits:\n{body}\n"));
        } else {
            out.push_str("\n(The transcript is left out because it does not fit.)\n");
        }
    }
    out
}

fn subject_context(name: &str, classes: &[&Meeting], limit: usize) -> String {
    let mut sorted: Vec<&Meeting> = classes.to_vec();
    sorted.sort_by(|a, b| a.date.cmp(&b.date));
    let blocks: Vec<String> = sorted
        .iter()
        .filter_map(|m| {
            let body = if !m.summary.trim().is_empty() { m.summary.trim() } else { m.notes.trim() };
            (!body.is_empty()).then(|| format!("### {} ({})\n{}\n", m.title.trim(), m.date, body))
        })
        .collect();
    let header = |kept: usize| {
        let mut h = format!("Notes of {} classes of the subject \"{name}\", oldest first. Each starts with the class title and date.\n", kept);
        if kept < blocks.len() {
            h.push_str(&format!("Only the {kept} most recent of {} classes fit here; the older ones are left out.\n", blocks.len()));
        }
        h
    };
    // Newest first until the limit, then back to chronological order.
    let mut kept: Vec<String> = Vec::new();
    let mut size = used(&header(blocks.len())) + 1;
    for b in blocks.iter().rev() {
        if !kept.is_empty() && size + used(b) + 1 > limit {
            break;
        }
        let b = if kept.is_empty() { clip(b, limit.saturating_sub(size)) } else { b.clone() };
        size += used(&b) + 1;
        kept.push(b);
    }
    kept.reverse();
    format!("{}\n{}", header(kept.len()), kept.join("\n"))
}

/// The last turns of the chat as text for the prompt.
pub fn history_text(history: &[Turn]) -> String {
    let from = history.len().saturating_sub(HISTORY_TURNS);
    history[from..]
        .iter()
        .map(|t| format!("Student: {}\nYou: {}\n", t.question.trim(), clip(t.answer.trim(), HISTORY_ANSWER_CHARS)))
        .collect()
}

fn ask_system(language: &str) -> String {
    let lang = sections(language, Mode::Class).language;
    format!(
        "You answer a student's questions about their own class or meeting notes. Answer only with \
         what is in the material you are given; never use outside knowledge and never invent \
         facts. If the material does not cover the question, say so clearly: \"That wasn't \
         covered in these notes.\" (in {lang}). Write the answer in {lang}, in short Markdown. When \
         the material has several classes, say which class (title or date) each point comes from."
    )
}

impl Llm {
    /// The characters the whole prompt may use with this provider.
    fn ask_limit(&self) -> usize {
        if self.provider == Summaries::Local { LOCAL_ASK_CHARS } else { CLI_PART_CHARS }
    }

    /// How many characters the material may take once the chat history and the question are
    /// counted, for `ask_context`.
    pub fn ask_budget(&self, history: &[Turn], question: &str) -> usize {
        let rest = used(&history_text(history)) + used(question) + ASK_OVERHEAD;
        self.ask_limit().saturating_sub(rest).max(1_000)
    }

    /// Answers `question` from `context` (see `ask_context`), after the earlier `history`;
    /// `on_delta` receives the answer as it arrives.
    pub fn ask(&self, context: &str, history: &[Turn], question: &str, on_delta: impl FnMut(&str)) -> Result<String, String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("Type a question first.".into());
        }
        let chat = history_text(history);
        let chat = if chat.is_empty() { String::new() } else { format!("Conversation so far:\n{chat}\n") };
        let prompt = format!("Material:\n{context}\n{chat}The student's question:\n{question}");
        let answer = self.chat(&ask_system(&self.language), &prompt, on_delta)?;
        if answer.trim().is_empty() {
            return Err("The model returned an empty answer. Try again.".into());
        }
        Ok(answer)
    }
}

/// Most cards a review keeps.
pub const MAX_CARDS: usize = 10;

/// The prompt for the review questions: a strict, simple `Q:` / `A:` format.
fn review_prompt(material: &str, notes: &str, language: &str) -> String {
    let lang = sections(language, Mode::Class).language;
    let notes = if notes.trim().is_empty() { "(the student took no notes)" } else { notes.trim() };
    format!(
        "The student's notes:\n{notes}\n\n{material}\n\n\
         Write between 5 and 10 review questions, each with its answer, to help the student study \
         this class. Write them in {lang}. Cover the most important concepts, definitions and \
         formulas. Use only what is in the material above; never invent facts. Each question must \
         make sense on its own. Each answer is one to three sentences.\n\
         Use exactly this format, with the letters Q and A, and nothing before or after:\n\
         Q: the first question\nA: its answer\n\nQ: the second question\nA: its answer"
    )
}

#[derive(PartialEq)]
enum Tag {
    Q,
    A,
}

/// The line without list or numbering marks, bold markers or heading marks.
fn bare(line: &str) -> String {
    let mut l = line.replace("**", "").replace("__", "");
    loop {
        let t = l.trim_start();
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        let next = if let Some(r) = t.strip_prefix(['-', '*', '•', '#', '>']) {
            r
        } else if digits > 0 && t[digits..].starts_with(['.', ')']) {
            &t[digits + 1..]
        } else {
            break;
        };
        l = next.to_string();
    }
    l.trim().to_string()
}

/// `Q: text` or `A: text`, also as Q1:, P:/R:, Pregunta:/Respuesta:, Question:/Answer:.
fn tagged(line: &str) -> Option<(Tag, String)> {
    let l = bare(line);
    let (label, rest) = l.split_once(':')?;
    let label = label.trim().to_lowercase();
    let label = label.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ');
    match label {
        "q" | "p" | "question" | "pregunta" => Some((Tag::Q, rest.trim().to_string())),
        "a" | "r" | "answer" | "respuesta" => Some((Tag::A, rest.trim().to_string())),
        _ => None,
    }
}

/// Reads the model's `Q:` / `A:` blocks into cards. Forgiving with numbering, markdown,
/// Spanish labels, multi-line answers and chatter around the list; drops cards that lack
/// a question or an answer and keeps at most [`MAX_CARDS`].
pub fn parse_review(text: &str) -> Vec<Card> {
    let mut cards: Vec<Card> = Vec::new();
    let mut cur: Option<(String, Option<String>)> = None; // question, answer
    let mut blank = false;
    fn close(cur: &mut Option<(String, Option<String>)>, cards: &mut Vec<Card>) {
        if let Some((q, Some(a))) = cur.take() {
            if !q.trim().is_empty() && !a.trim().is_empty() {
                cards.push(Card { question: q.trim().to_string(), answer: a.trim().to_string() });
            }
        }
    }
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            blank = true;
            continue;
        }
        if line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) {
            continue; // a separator
        }
        match tagged(line) {
            Some((Tag::Q, rest)) => {
                close(&mut cur, &mut cards);
                cur = Some((rest, None));
            }
            Some((Tag::A, rest)) => {
                if let Some((_, a)) = &mut cur {
                    if a.is_none() {
                        *a = Some(rest);
                    } else {
                        a.as_mut().unwrap().push_str(&format!("\n{rest}"));
                    }
                }
            }
            None => {
                // After a blank line only a list item or an indented line continues the block;
                // a plain paragraph is the model talking to the reader.
                let listed = bare(line) != line.replace("**", "");
                if blank && !listed && !raw.starts_with([' ', '\t']) {
                    close(&mut cur, &mut cards);
                } else if let Some((q, a)) = &mut cur {
                    let field = a.as_mut().unwrap_or(q);
                    if !field.is_empty() {
                        field.push('\n');
                    }
                    field.push_str(line);
                }
            }
        }
        blank = false;
    }
    close(&mut cur, &mut cards);
    cards.truncate(MAX_CARDS);
    cards
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn delta(text: &str) -> String {
        format!("data: {}\n\n", serde_json::json!({"choices": [{"delta": {"content": text}, "finish_reason": null}]}))
    }

    #[test]
    fn only_a_whole_answer_counts() {
        let read = |stream: &str| read_stream(stream.as_bytes(), |_| {}).map(|a| (a.text, a.whole));
        let end = |reason: &str| format!("data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"{reason}\"}}]}}\n");
        let done = "data: [DONE]\n";
        let half = delta("## Key points\n") + &delta("- We ship on");
        assert_eq!(read(&(half.clone() + &delta(" Friday\n") + done)).unwrap(), ("## Key points\n- We ship on Friday".into(), true));
        assert!(read(&(half.clone() + &end("stop"))).unwrap().1, "a server without [DONE]");
        assert!(!read(&(half.clone() + &end("length") + done)).unwrap().1, "it ran out of room");
        for cut in [String::new(), end("")] {
            assert!(read(&(half.clone() + &cut)).unwrap_err().contains("cut off"), "the server died");
        }
        assert!(read(&(half.clone() + &end("abort") + done)).unwrap_err().contains("halfway"));
        let failed = half + "data: {\"error\":{\"message\":\"out of memory\"}}\n\ndata: [DONE]\n";
        assert!(read(&failed).unwrap_err().contains("out of memory"));
        assert!(read("{\"error\":\"Unexpected endpoint\"}").unwrap_err().contains("Unexpected endpoint"), "not a stream");
        assert_eq!(read(&(delta("<think>hm</think>") + done)).unwrap().0, "", "it only thought");
    }

    fn local(url: String) -> Llm {
        Llm { provider: Summaries::Local, url, model: "qwen3:4b".into(), cli_model: String::new(), language: "en".into(), mode: Mode::Meeting, config: RefCell::default(), job: Job::default(), limits: LIMITS, show_limit: SHOW_LIMIT }
    }

    /// A server that gives each of `responses` to one request.
    fn serve(responses: Vec<String>) -> String {
        serve_and(responses, |_| {})
    }

    /// The same, running `got` with the number of each request before it is answered.
    /// The questions about models are answered on their own: a summary asks first whether the
    /// model runs on another server (`/api/show`).
    pub fn serve_and(responses: Vec<String>, got: impl Fn(usize) + Send + 'static) -> String {
        serve_shown(responses, "{}", Duration::ZERO, got)
    }

    /// Like [`serve_and`], with a chosen `/api/show` body, sent after `wait`.
    pub fn serve_shown(responses: Vec<String>, show: &str, wait: Duration, got: impl Fn(usize) + Send + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let show = show.to_string();
        std::thread::spawn(move || {
            let mut responses = responses.into_iter();
            let mut n = 0;
            loop {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = BufReader::new(socket.try_clone().unwrap());
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                request.read_line(&mut first).unwrap();
                while request.read_line(&mut line).unwrap() > 2 {
                    if let Some(len) = line.to_lowercase().strip_prefix("content-length:") {
                        length = len.trim().parse().unwrap();
                    }
                    line.clear();
                }
                std::io::Read::read_exact(&mut request, &mut vec![0; length]).unwrap();
                if first.contains(" /api/") {
                    let shows = first.contains(" /api/show ");
                    if shows {
                        std::thread::sleep(wait);
                    }
                    let body = if shows { show.as_str() } else { r#"{"models":[{"name":"my-notes:latest"}]}"# };
                    let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
                    continue;
                }
                let Some(response) = responses.next() else { break };
                n += 1;
                got(n);
                std::io::Write::write_all(&mut socket, response.as_bytes()).unwrap();
            }
        });
        url
    }

    pub fn stream(body: String) -> String {
        format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}")
    }

    #[test]
    fn nothing_is_sent_to_a_place_that_was_not_accepted() {
        // The server is here, but Ollama passes this model's text on to its own servers.
        let mut llm = local(serve(vec![stream("data: {\"choices\":[{\"delta\":{\"content\":\"- done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into())]));
        llm.model = "gpt-oss:120b-cloud".into();
        for sent in [llm.summarize("notes", &[], |_| {}), llm.title("a summary"), llm.ask("notes", &[], "what?", |_| {})] {
            assert!(sent.unwrap_err().contains("Nothing was sent"));
        }
        assert!(llm.review("summary", "notes", &[]).is_err());
        // The server answers once: what was refused never got to it.
        llm.config.get_mut().accepted_destinations = vec!["ollama-cloud".into()];
        assert_eq!(llm.summarize("notes", &[], |_| {}).unwrap(), "- done");
    }

    #[test]
    fn a_copied_cloud_model_is_asked_about_too() {
        let show = r#"{"remote_model":"gpt-oss:120b","remote_host":"https://ollama.com"}"#;
        let answer = stream("data: {\"choices\":[{\"delta\":{\"content\":\"- done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into());
        for model in ["my-notes", "My-Notes", "library/my-notes"] {
            let mut llm = local(serve_shown(vec![answer.clone()], show, Duration::ZERO, |_| {}));
            llm.model = model.into();
            let error = llm.summarize("notes", &[], |_| {}).unwrap_err();
            assert!(error.contains("Nothing was sent") && error.contains("Ollama's servers"), "{error}");
            llm.config.get_mut().accepted_destinations = vec!["ollama-cloud".into()];
            assert_eq!(llm.summarize("notes", &[], |_| {}).unwrap(), "- done");
        }
    }

    #[test]
    fn nothing_is_sent_until_the_server_says_where_the_model_runs() {
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let server = |show: &str, wait| {
            let sent = sent.clone();
            serve_shown(vec![stream("data: [DONE]\n\n".into())], show, wait, move |n| sent.store(n, std::sync::atomic::Ordering::SeqCst))
        };
        // Too slow to say it.
        let mut llm = local(server("{}", Duration::from_secs(5)));
        llm.limits.total = Duration::from_millis(300);
        let error = llm.summarize("notes", &[], |_| {}).unwrap_err();
        assert!(error.starts_with("Nothing was sent") && error.contains("too long"), "{error}");
        // An answer cut short.
        let error = local(server("{\"remote_ho", Duration::ZERO)).summarize("notes", &[], |_| {}).unwrap_err();
        assert!(error.starts_with("Nothing was sent") && error.contains("cut short"), "{error}");
        // Cancel while it is being asked.
        let llm = local(server("{}", Duration::from_secs(5)));
        let job = llm.job.clone();
        let started = std::time::Instant::now();
        let writing = std::thread::spawn(move || llm.summarize("notes", &[], |_| {}));
        std::thread::sleep(Duration::from_millis(200));
        job.cancel();
        assert_eq!(writing.join().unwrap(), Err(CANCELED.into()));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(sent.load(std::sync::atomic::Ordering::SeqCst), 0, "the text was sent");
    }

    /// Reads one full HTTP request from `socket`, returning the request line and raw request text.
    fn read_http(socket: &mut std::net::TcpStream) -> (String, String) {
        let mut request = BufReader::new(socket.try_clone().unwrap());
        let (mut first, mut headers, mut line, mut length) = (String::new(), String::new(), String::new(), 0);
        if request.read_line(&mut first).unwrap_or(0) == 0 {
            return (String::new(), String::new());
        }
        headers.push_str(&first);
        while request.read_line(&mut line).unwrap_or(0) > 2 {
            if let Some(len) = line.to_lowercase().strip_prefix("content-length:") {
                length = len.trim().parse().unwrap_or(0);
            }
            headers.push_str(&line);
            line.clear();
        }
        let mut body = vec![0u8; length];
        let _ = std::io::Read::read_exact(&mut request, &mut body);
        let raw = format!("{headers}\r\n{}", String::from_utf8_lossy(&body));
        (first, raw)
    }

    #[test]
    fn a_question_waits_its_turn_behind_a_local_summary_on_a_one_request_server() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, mpsc};

        let answer = |text: &str| stream(delta(text) + "data: [DONE]\n\n");
        let shows = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (in_chat_tx, in_chat_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let shows_srv = shows.clone();
        // One request at a time, holding each `/v1/chat/completions` until the test releases it.
        let _server = std::thread::spawn(move || {
            let mut chats = 0usize;
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else { break };
                let (first, _) = read_http(&mut socket);
                if first.is_empty() {
                    continue;
                }
                if first.contains(" /api/show ") {
                    shows_srv.fetch_add(1, Ordering::SeqCst);
                    let _ = std::io::Write::write_all(&mut socket, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                    continue;
                }
                chats += 1;
                let _ = in_chat_tx.send(());
                let _ = release_rx.recv();
                let reply = answer(&format!("reply-{chats}"));
                let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
            }
        });

        let wait_queued = |url: &str| {
            let started = std::time::Instant::now();
            while local_turn_queue_len(url) < 2 {
                assert!(started.elapsed() < Duration::from_secs(5), "second request never queued");
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        // 1. Summary holds the server busy longer than Ask's `/api/show` limit: Ask waits its turn,
        // then asks `/api/show` fresh and succeeds once Summary finishes.
        let summary_llm = local(url.clone());
        let mut ask_llm = local(url.clone());
        ask_llm.show_limit = Duration::from_millis(150);
        let summary = std::thread::spawn(move || summary_llm.summarize("notes", &[], |_| {}));
        in_chat_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let ask = std::thread::spawn(move || ask_llm.ask("notes", &[], "what?", |_| {}));
        wait_queued(&url);
        // Hold longer than `show_limit`: without turn waiting, Ask would time out `/api/show` here.
        std::thread::sleep(Duration::from_millis(350));
        release_tx.send(()).unwrap();
        assert_eq!(summary.join().unwrap().unwrap(), "reply-1");
        in_chat_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        release_tx.send(()).unwrap();
        assert_eq!(ask.join().unwrap().unwrap(), "reply-2");
        assert_eq!(shows.load(Ordering::SeqCst), 2, "each local send still asks /api/show");

        // 2. Cancel works while waiting its turn, without disturbing the running summary.
        let summary_llm = local(url.clone());
        let ask_llm = local(url.clone());
        let ask_job = ask_llm.job.clone();
        let summary = std::thread::spawn(move || summary_llm.summarize("notes", &[], |_| {}));
        in_chat_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let ask = std::thread::spawn(move || ask_llm.ask("notes", &[], "what?", |_| {}));
        wait_queued(&url);
        ask_job.cancel();
        assert_eq!(ask.join().unwrap(), Err(CANCELED.into()));
        release_tx.send(()).unwrap();
        assert_eq!(summary.join().unwrap().unwrap(), "reply-3");

        // 3. Waiting still obeys a finite limit when another local request never finishes.
        let summary_llm = local(url.clone());
        let mut ask_llm = local(url.clone());
        ask_llm.limits.total = Duration::from_millis(150);
        let summary = std::thread::spawn(move || summary_llm.summarize("notes", &[], |_| {}));
        in_chat_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let err = ask_llm.ask("notes", &[], "what?", |_| {}).unwrap_err();
        assert!(err.starts_with("Nothing was sent") && err.contains("busy"), "{err}");
        release_tx.send(()).unwrap();
        assert_eq!(summary.join().unwrap().unwrap(), "reply-4");
    }

    #[test]
    fn no_text_bytes_leave_when_show_fails_or_reports_another_server() {
        use std::sync::{Arc, Mutex, mpsc};

        const SECRET: &str = "SECRET-MEETING-TEXT-94821";
        let start_server = |mode: &'static str| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/v1", listener.local_addr().unwrap());
            let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let seen_srv = seen.clone();
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            std::thread::spawn(move || {
                let mut held = Vec::new();
                for socket in listener.incoming() {
                    let Ok(mut socket) = socket else { break };
                    let (first, raw) = read_http(&mut socket);
                    if first.is_empty() {
                        continue;
                    }
                    seen_srv.lock().unwrap().push(raw);
                    match mode {
                        "hang" => {
                            held.push(socket);
                            if held.len() == 4 {
                                let _ = stop_rx.recv();
                                break;
                            }
                        }
                        "eof" => {}
                        "500" => {
                            let _ = std::io::Write::write_all(&mut socket, b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                        "remote_host" => {
                            let body = r#"{"remote_host":"https://ollama.com"}"#;
                            let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                            let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
                        }
                        "remote_model" => {
                            let body = r#"{"remote_model":"gpt-oss:120b"}"#;
                            let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                            let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
                        }
                        _ => unreachable!(),
                    }
                }
            });
            (url, seen, stop_tx)
        };

        let line = vec![Line { speaker: crate::audio::Speaker::Me, t_ms: 0, text: SECRET.into() }];
        for (mode, expected) in [
            ("hang", "too long"),
            ("eof", "closed the connection"),
            ("500", "500"),
            ("remote_host", "Ollama's servers"),
            ("remote_model", "Ollama's servers"),
        ] {
            let (url, seen, stop_tx) = start_server(mode);
            let mut llm = local(url);
            llm.model = "my-notes".into();
            llm.show_limit = Duration::from_millis(120);
            for result in [
                llm.summarize(SECRET, &line, |_| {}),
                llm.ask(SECRET, &[], SECRET, |_| {}),
                llm.review(SECRET, SECRET, &line).map(|_| String::new()),
                llm.title(SECRET),
            ] {
                let err = result.unwrap_err();
                assert!(err.starts_with("Nothing was sent") && err.contains(expected), "{mode}: {err}");
            }
            drop(stop_tx);
            let requests = seen.lock().unwrap();
            assert_eq!(requests.len(), 4, "{mode}: expected one /api/show per call, got {requests:?}");
            assert!(requests.iter().all(|r| !r.contains("/chat/completions") && !r.contains(SECRET)), "{mode}: user text was sent: {requests:?}");
        }

        // Also after waiting its turn behind an accepted local summary: if the waiting request's
        // `/api/show` says the model runs elsewhere, zero bytes of the question leave.
        const ASK_SECRET: &str = "SECRET-QUESTION-73192";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_srv = seen.clone();
        let (in_chat_tx, in_chat_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else { break };
                let (first, raw) = read_http(&mut socket);
                if first.is_empty() {
                    continue;
                }
                seen_srv.lock().unwrap().push(raw.clone());
                if first.contains(" /api/show ") {
                    let body = if raw.contains("cloud-copy") { r#"{"remote_host":"https://ollama.com"}"# } else { "{}" };
                    let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
                } else {
                    let _ = in_chat_tx.send(());
                    let _ = release_rx.recv();
                    let reply = stream(delta("summary") + "data: [DONE]\n\n");
                    let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
                }
            }
        });
        let summary_llm = local(url.clone());
        let mut ask_llm = local(url.clone());
        ask_llm.model = "cloud-copy".into();
        let summary = std::thread::spawn(move || summary_llm.summarize("notes", &[], |_| {}));
        in_chat_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let ask = std::thread::spawn(move || ask_llm.ask(ASK_SECRET, &[], ASK_SECRET, |_| {}));
        let started = std::time::Instant::now();
        while local_turn_queue_len(&url) < 2 {
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        release_tx.send(()).unwrap();
        assert_eq!(summary.join().unwrap().unwrap(), "summary");
        let err = ask.join().unwrap().unwrap_err();
        assert!(err.starts_with("Nothing was sent") && err.contains("Ollama's servers"), "{err}");
        let requests = seen.lock().unwrap();
        assert!(requests.iter().all(|r| !r.contains(ASK_SECRET)), "question text leaked: {requests:?}");
    }

    #[test]
    fn a_redirect_is_not_followed_and_its_answer_is_not_the_summary() {
        let second = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let second_url = format!("http://{}/stolen", second.local_addr().unwrap());
        let seen_second = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = seen_second.clone();
        std::thread::spawn(move || {
            if let Ok((mut socket, _)) = second.accept() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                let body = "data: {\"choices\":[{\"delta\":{\"content\":\"- stolen\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                let reply = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
                let _ = std::io::Write::write_all(&mut socket, reply.as_bytes());
            }
        });
        for status in ["301 Moved Permanently", "302 Found", "303 See Other"] {
            let redirect = format!("HTTP/1.1 {status}\r\nLocation: {second_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let error = local(serve(vec![redirect])).summarize("notes", &[], |_| {}).unwrap_err();
            assert!(!error.contains("stolen"), "{status}: {error}");
            assert!(error.contains("couldn't answer") || error.contains("301") || error.contains("302") || error.contains("303"), "{status}: {error}");
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(!seen_second.load(std::sync::atomic::Ordering::SeqCst), "the second server was asked");
    }

    #[test]
    fn a_failed_summary_says_why() {
        let fails = |response: String| local(serve(vec![response])).summarize("notes", &[], |_| {}).unwrap_err();
        let http = |body: &str| format!("HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert!(fails(http("{\"error\":{\"message\":\"model 'qwen3:4b' not found\"}}")).contains("model 'qwen3:4b' not found"));
        assert!(fails(http("{\"message\":\"no such route\"}")).contains("no such route"));
        assert!(fails(http(&"x".repeat(5_000))).chars().count() < 400);
        assert!(fails(http("<html>")).contains("404"));
        assert!(fails(stream(delta("- half"))).contains("cut off"));
        assert!(fails(stream(delta("- half") + "data: {\"choices\":[{\"finish_reason\":\"length\"}]}\n")).contains("ran out of room"));
        assert!(fails(stream("data: [DONE]\n".into())).contains("empty"));
        assert!(fails(String::new()).contains("without answering"));
    }

    #[test]
    fn a_part_with_nothing_to_say_does_not_sink_the_summary() {
        let line = Line { speaker: crate::audio::Speaker::Me, t_ms: 0, text: "word ".repeat(1_000) };
        let lines = vec![line; 4];
        let n = parts(&transcript_text(&lines), PART_CHARS).len();
        assert!(n >= 2);
        let done = "data: [DONE]\n";
        let mut answers = vec![stream(delta("- a point") + done); n + 1];
        answers[1] = stream(done.into());
        assert_eq!(local(serve(answers)).summarize("", &lines, |_| {}).unwrap(), "- a point");
        let e = local(serve(vec![stream(done.into()); n])).summarize("", &lines, |_| {}).unwrap_err();
        assert!(e.contains("empty"), "{e}");
        // Running out of room before writing a word is not the same as having nothing to say.
        let spent = "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n";
        let mut answers = vec![stream(delta("- a point") + done); n + 1];
        answers[1] = stream(spent.into());
        assert!(local(serve(answers)).summarize("", &lines, |_| {}).unwrap_err().contains("ran out of room"));
        assert!(local(serve(vec![stream(spent.into())])).summarize("notes", &[], |_| {}).unwrap_err().contains("ran out of room"));
    }

    #[test]
    fn strips_reasoning_even_when_split() {
        let mut f = ThinkFilter::default();
        let mut out = String::new();
        for piece in ["Hello <th", "ink>thinking", " hard</thi", "nk> world"] {
            out.push_str(&f.push(piece));
        }
        assert_eq!(out, "Hello  world");
    }

    #[test]
    fn splits_on_whole_lines() {
        let line = "x".repeat(100);
        let text: String = (0..200).map(|_| format!("{line}\n")).collect();
        let p = parts(&text, PART_CHARS);
        assert!(p.len() >= 2);
        assert!(p.iter().all(|s| s.len() <= PART_CHARS + 101));
        assert_eq!(p.concat(), text);
    }

    /// What OpenCode 2.5.1 and 1.19.6 printed with a provider that answers `WHOLE`, cut or not.
    #[test]
    fn opencode_answer_is_whole_or_an_error() {
        const WHOLE: &str = "## Key points\n- Version two ships on Thursday. This is a sentence that ends.\n\n## Decisions\n- Ship it";
        let read = |name: &str| {
            let path = format!("{}/src/testdata/opencode-output/{name}.jsonl", env!("CARGO_MANIFEST_DIR"));
            opencode_text(&std::fs::read_to_string(path).unwrap())
        };
        // Started over after a lost connection or a refused tool, or gone on after running out of room.
        for name in ["2-whole", "2-retry", "2-late-finish", "2-tool", "2-continued", "2-continued-retry", "2-thought-first", "1-whole", "1-retry"] {
            assert_eq!(read(name).as_deref(), Ok(WHOLE), "{name}");
        }
        for (name, why) in [("2-too-long", "ran out of room"), ("1-too-long", "ran out of room"), ("1-tool", "use a tool"), ("1-tool-stop", "use a tool"), ("2-continued-tool", "cut short"),
            ("2-tool-after", "middle of the answer"), ("1-compacted-after", "more than one"), ("1-compacted-first", "more than one")] {
            assert!(read(name).is_err_and(|e| e.contains(why)), "{name}: {:?}", read(name));
        }
        // It ended before the step did.
        let whole = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/opencode-output/2-whole.jsonl")).unwrap();
        let unfinished: String = whole.lines().filter(|l| !l.contains("step_finish")).collect::<Vec<_>>().join("\n");
        assert!(opencode_text(&unfinished).is_err());
    }

    #[test]
    fn opencode_versions_are_read() {
        assert_eq!(opencode_version("opencode v2.5.1\n"), Some([2, 5, 1]));
        assert_eq!(opencode_version("1.19.6\n"), Some([1, 19, 6]));
        assert_eq!(opencode_version("2.7.0-beta.1"), Some([2, 7, 0]));
        assert_eq!(["", "local", "opencode v1", "1.2.x"].map(opencode_version), [None; 4]);
    }

    /// Runs `src/testdata/opencode`, which takes the flags of each version, and returns the
    /// answer and what it was given: its variables, its arguments and its input.
    fn fake_opencode(version: &str, model: &str) -> (Result<String, String>, String) {
        let home = std::env::temp_dir().join(format!("hushnote-test-opencode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let exe = home.join("opencode");
        std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/opencode"), &exe).unwrap();
        std::fs::write(home.join("version"), version).unwrap();
        let llm = Llm { provider: Summaries::OpenCode, cli_model: model.into(), ..local(String::new()) };
        let answer = llm.run_exe(&exe, "SYSTEM", "You: we ship it");
        let seen = std::fs::read_to_string(home.join("seen")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&home);
        (answer, seen)
    }

    // One test, because every call shares the folder of the fake one.
    #[test]
    fn opencode_answers_without_the_persons_setup() {
        for version in ["opencode v2.5.1", "1.19.6"] {
            let (answer, seen) = fake_opencode(version, "");
            assert_eq!(answer.as_deref(), Ok("## Decisions\n- Ship it"), "{version}");
            assert!(seen.contains("SYSTEM\n\nYou: we ship it"), "{seen}");
            // Nothing in their history, and none of their configuration.
            assert!(seen.contains("OPENCODE_DB=:memory:\n"), "{seen}");
            let old = version.starts_with('1');
            let folder = if old { "XDG_CONFIG_HOME=" } else { "OPENCODE_CONFIG_DIR=" };
            assert!(seen.contains(&format!("{folder}{}", std::env::temp_dir().join("hushnote-opencode-").display())), "{seen}");
            assert_eq!(seen.contains("OPENCODE_PURE=1\n"), old, "{seen}");
            assert_eq!(seen.contains("OPENCODE_TEST_HOME="), old, "{seen}");
            let mise = mise_config_dir(|name| std::env::var_os(name).filter(|v| !v.is_empty())).unwrap();
            assert!(!old || seen.contains(&format!("MISE_CONFIG_DIR={}\n", mise.display())), "{seen}");
            assert!(seen.contains(r#""compaction":{"auto":false}"#), "{seen}");
            // Only OpenCode's own models, and no tool allowed.
            assert!(seen.contains(r#""enabled_providers":["opencode"]"#), "{seen}");
            assert!(seen.contains(r#""permission":{"*":"deny","bash":"ask","read":"ask"}"#), "{seen}");
            assert!(!seen.contains(" --auto"), "{seen}");

            let (_, seen) = fake_opencode(version, "anthropic/some-model");
            assert!(seen.contains(r#""enabled_providers":["anthropic"]"#) && seen.contains("-m anthropic/some-model"), "{seen}");
        }
        let (answer, _) = fake_opencode("opencode v2.5.1", "opencode/none-left");
        assert_eq!(answer, Err("OpenCode couldn't write the summary: Free usage limit reached.".into()));
        let (answer, _) = fake_opencode("1.19.6", "opencode/cut");
        assert_eq!(answer, Err("OpenCode couldn't write the summary: the model ran out of room before the end.".into()));

        // It shortened the text, failed after that and said all went well.
        let (answer, _) = fake_opencode("1.3.4", "opencode/failed-after");
        assert_eq!(answer, Err("OpenCode couldn't write the summary: Invalid API key.".into()));

        // Too old to trust with the transcript, or of an unknown age: nothing is sent.
        for (version, says) in [("0.15.31", "Update OpenCode"), ("1.2.27", "Update OpenCode"), ("1.3.3", "Update OpenCode"), ("local", "version"), ("", "version")] {
            let (answer, seen) = fake_opencode(version, "");
            assert!(answer.as_ref().is_err_and(|e| e.contains(says) && e.contains("opencode upgrade")), "{version}: {answer:?}");
            assert_eq!(seen, "", "{version}");
        }
        assert!(fake_opencode("1.3.4", "").0.is_ok());
    }

    #[test]
    fn two_calls_at_once_do_not_share_a_folder() {
        for (provider, binary) in [(Summaries::Codex, "codex"), (Summaries::OpenCode, "opencode")] {
            let home = std::env::temp_dir().join(format!("hushnote-test-two-{binary}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(&home).unwrap();
            let exe = home.join(binary);
            std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/two-calls"), &exe).unwrap();
            let ask = |what: &str| Llm { provider, ..local(String::new()) }.run_exe(&exe, "SYSTEM", what);

            // The question starts and ends while the summary already answered but is still open.
            let (summary, question) = std::thread::scope(|s| {
                let summary = s.spawn(|| ask("summary"));
                while !home.join("answered").exists() && !summary.is_finished() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let question = ask("question");
                std::fs::write(home.join("asked"), "").unwrap();
                (summary.join().unwrap(), question)
            });
            assert_eq!(question.as_deref(), Ok("answer to question"), "{binary}");
            assert_eq!(summary.as_deref(), Ok("answer to summary"), "{binary}");
            assert!(ask("fail").is_err_and(|e| e.ends_with("not signed in")), "{binary}");

            // Each had a private folder, and none is left.
            let folders = std::fs::read_to_string(home.join("folders")).unwrap();
            let folders: Vec<&str> = folders.lines().map(|l| l.strip_prefix("700 ").unwrap_or_else(|| panic!("not private: {l}"))).collect();
            assert_eq!(folders.iter().collect::<std::collections::HashSet<_>>().len(), 3, "{folders:?}");
            assert!(!folders.iter().any(|f| Path::new(f).exists()), "{folders:?}");
            let _ = std::fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn opencode_errors_are_read_in_both_versions() {
        let two = r#"{"type":"error","error":{"type":"provider.no-route","message":"Model unavailable: a/b"}}"#;
        let one = r#"{"type":"error","error":{"name":"UnknownError","data":{"message":"Unexpected server error."}}}"#;
        assert_eq!(opencode_error(two).as_deref(), Some("Model unavailable: a/b"));
        assert_eq!(opencode_error(one).as_deref(), Some("Unexpected server error."));
        assert_eq!(opencode_error("not json"), None);
        // Too long: the free models of 2.5.1, and 1.3.4, which then went on with a short version.
        let long = r#"{"type":"error","error":{"type":"provider.invalid-request","message":"Your request resulted in more tokens than this model's maximum context length allows. Please reduce the length of the messages or run compaction.","status":400,"response":{"body":"{\"error\":{\"code\":\"context_length_exceeded\"}}"}}}"#;
        let compacted = include_str!("testdata/opencode-output/1-compacted-first.jsonl");
        assert_eq!([long, compacted].map(|o| opencode_error(o).unwrap()), ["the text is too long for this model."; 2]);
        // Too many requests, which 1.19.6 reports as the text being too long.
        let busy = include_str!("testdata/opencode-output/1-busy.jsonl");
        assert_eq!(opencode_error(busy).as_deref(), Some("Too many tokens processed per minute, please slow down."));
        assert_eq!(opencode_error(r#"{"type":"error","error":{"name":"MessageOutputLengthError","data":{}}}"#).as_deref(), Some("MessageOutputLengthError"));
    }

    #[test]
    fn claude_answer_or_its_error() {
        let start = "{\"type\":\"system\",\"subtype\":\"init\"}\n{\"type\":\"stream_event\"}\n";
        let end = |json: &str| claude_text(&format!("{start}{json}\n"));
        assert_eq!(end(r###"{"type":"result","subtype":"success","is_error":false,"result":"## Decisions\n- Ship it"}"###).as_deref(), Ok("## Decisions\n- Ship it"));
        // It calls a failure a "success" too.
        assert_eq!(end(r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: Overloaded"}"#), Err("API Error: Overloaded".into()));
        assert_eq!(end(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["No room"]}"#), Err("No room".into()));
        assert_eq!(claude_text(start).as_deref(), Ok(""));
    }

    #[test]
    fn a_retry_is_told_from_progress() {
        let soon = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 + 5_000;
        let open = |at: u64| format!(r#"{{"type":"retry","attempt":2,"nextRetryAt":{at},"error":{{"message":"429"}}}}"#);
        let claude = |ms: u64| format!(r#"{{"type":"system","subtype":"api_retry","attempt":1,"retry_delay_ms":{ms}}}"#);
        assert!(matches!(sign(Summaries::OpenCode, &open(soon)), Sign::Retry));
        assert!(matches!(sign(Summaries::OpenCode, &open(soon + 900_000)), Sign::RetryLater));
        assert!(matches!(sign(Summaries::Claude, &claude(500)), Sign::Retry));
        assert!(matches!(sign(Summaries::Claude, &claude(900_000)), Sign::RetryLater));
        assert!(matches!(sign(Summaries::Codex, "ERROR: Reconnecting... 2/5"), Sign::Retry));
        // The answer may talk about it.
        let talk = r#"{"type":"text","part":{"text":"type retry api_retry"}}"#;
        assert!([Summaries::OpenCode, Summaries::Claude].into_iter().all(|p| matches!(sign(p, talk), Sign::Progress)));
    }

    #[test]
    fn a_service_that_does_not_answer_is_an_error() {
        let quick = Duration::from_millis(300);
        let ask = |script: &str, limits: Limits| {
            let llm = Llm { provider: Summaries::Claude, limits, ..local(String::new()) };
            let home = std::env::temp_dir().join(format!("hushnote-test-hang-{script}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(&home).unwrap();
            let exe = home.join(script);
            std::os::unix::fs::symlink(concat!(env!("CARGO_MANIFEST_DIR"), "/src/testdata/claude-stuck"), &exe).unwrap();
            let answer = llm.run_exe(&exe, "SYSTEM", "text").unwrap_err();
            let _ = std::fs::remove_dir_all(&home);
            answer
        };
        assert_eq!(ask("silent", Limits { silence: quick, ..LIMITS }), "Claude couldn't write the summary: it said nothing for 0 minutes. Try again later.");
        assert_eq!(ask("retrying", Limits { retrying: quick, ..LIMITS }), "Claude couldn't write the summary: its service isn't answering. Try again later.");
        assert_eq!(ask("endless", Limits { total: quick, ..LIMITS }), "Claude couldn't write the summary: it didn't finish in 0 minutes. Try again later.");
    }

    #[test]
    fn cancel_ends_a_local_answer_without_an_error_of_its_own() {
        // Silent from the start, and halfway through an answer.
        for sent in ["", "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"half\"}}]}\n\n"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut llm = local(format!("http://{}/v1", listener.local_addr().unwrap()));
            llm.model = "x:cloud".into(); // its name says where it runs, so nothing is asked first
            llm.config.get_mut().accepted_destinations = vec!["ollama-cloud".into()];
            let job = llm.job.clone();
            let writing = std::thread::spawn(move || llm.summarize("notes", &[], |_| {}));
            let (mut connection, _) = listener.accept().unwrap();
            let mut buf = [0; 1 << 16];
            assert!(std::io::Read::read(&mut connection, &mut buf).unwrap() > 0);
            std::io::Write::write_all(&mut connection, sent.as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            job.cancel();
            assert_eq!(writing.join().unwrap(), Err(CANCELED.into()));
        }
    }

    #[test]
    fn mise_keeps_its_folder() {
        let dir = |vars: &[(&str, &str)]| mise_config_dir(|name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.into()));
        assert_eq!(dir(&[("HOME", "/h")]), Some("/h/.config/mise".into()));
        assert_eq!(dir(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "/x")]), Some("/x/mise".into()));
        assert_eq!(dir(&[("HOME", "/h"), ("XDG_CONFIG_HOME", "/x"), ("MISE_CONFIG_DIR", "/m")]), Some("/m".into()));
        assert_eq!(dir(&[]), None);
    }

    /// Writes a real summary through each installed CLI (`HUSHNOTE_CLI=claude,codex,opencode`).
    /// `cargo test cli_summaries -- --ignored --nocapture`
    #[test]
    #[ignore = "uses the network and the user's accounts"]
    fn cli_summaries() {
        let lines = vec![
            Line { speaker: crate::audio::Speaker::Me, t_ms: 0, text: "Bueno, decidimos lanzar la versión dos el jueves.".into() },
            Line { speaker: crate::audio::Speaker::Them, t_ms: 4_000, text: "Perfecto. Yo, Ana, preparo las notas de la versión para el miércoles.".into() },
            Line { speaker: crate::audio::Speaker::Me, t_ms: 9_000, text: "¿Y quién avisa a soporte? Eso no lo sabemos todavía.".into() },
        ];
        let wanted = std::env::var("HUSHNOTE_CLI").unwrap_or_else(|_| "claude,codex,opencode".into());
        for provider in Summaries::ALL.into_iter().filter(|p| wanted.contains(&p.label().to_lowercase())) {
            let llm = Llm { provider, url: String::new(), model: String::new(), cli_model: String::new(), language: "es".into(), mode: Mode::Meeting, config: RefCell::new(Config { accepted_destinations: ["claude", "codex", "opencode"].map(String::from).into(), ..Config::default() }), job: Job::default(), limits: LIMITS, show_limit: SHOW_LIMIT };
            let start = std::time::Instant::now();
            let summary = llm.summarize("", &lines, |_| {}).unwrap_or_else(|e| panic!("{e}"));
            let title = llm.title(&summary).unwrap();
            println!("=== {} ({:.1} s) · {title}\n{summary}\n", provider.label(), start.elapsed().as_secs_f32());
            assert!(summary.contains("- [ ]") && summary.matches("## ").count() == 4, "{summary}");
            assert!(["## Puntos clave", "## Decisiones", "## Pendientes", "## Preguntas abiertas"].iter().all(|h| summary.contains(h)), "{summary}");
        }
    }

    #[test]
    fn names_the_summary_model() {
        assert_eq!(model_name("qwen3:4b-instruct-2507-q4_K_M"), "Qwen3 4B");
        assert_eq!(model_name("llama3.2:3b"), "Llama3.2 3B");
        assert_eq!(model_name("mistral"), "Mistral");
    }

    #[test]
    fn headings_follow_the_language() {
        let es = format(sections("es", Mode::Meeting));
        assert!(es.contains("## Pendientes") && es.contains("in Spanish") && !es.contains("## Action items"));
        assert!(format(sections("en", Mode::Meeting)).contains("## Action items"));
    }

    #[test]
    fn meeting_sections_are_unchanged() {
        assert_eq!(sections("en", Mode::Meeting).headings, ["Key points", "Decisions", "Action items", "Open questions"]);
        let p = format(sections("en", Mode::Meeting));
        assert_eq!(p.matches("\n## ").count(), 4);
        assert!(!p.contains("Topics covered"));
    }

    #[test]
    fn class_sections_in_both_languages() {
        let en = sections("en", Mode::Class);
        assert_eq!(en.headings, ["In short", "Key takeaways", "Tasks and due dates", "To double-check"]);
        let p = format(en);
        for h in ["## In short\n", "## Key takeaways\n", "## 1. <Topic name>\n", "## 2. <Next topic>\n", "## Tasks and due dates\n", "## To double-check\n", "**Core idea:**", "> **Note:**"] {
            assert!(p.contains(h), "{h}");
        }
        assert!(p.contains("- [ ] Owner does the task · due"), "class tasks reuse the task format");
        assert!(!p.contains("Decisions") && !p.contains("Open questions") && !p.contains("Topics covered"));

        let es = sections("es", Mode::Class);
        assert_eq!(es.headings, ["En resumen", "Ideas clave", "Tareas y entregas", "Dudas para revisar"]);
        let p = format(es);
        for h in ["## En resumen\n", "## Ideas clave\n", "## 1. <Topic name>\n", "## Tareas y entregas\n", "## Dudas para revisar\n", "**Idea central:**", "> **Ojo:**"] {
            assert!(p.contains(h), "{h}");
        }
        assert!(p.contains("in Spanish") && !p.contains("## In short") && !p.contains("Temas vistos"));
    }

    #[test]
    fn meeting_prompt_has_no_class_structure() {
        for lang in ["es", "en"] {
            let p = format(sections(lang, Mode::Meeting));
            assert!(p.contains("exactly these four sections") && !p.contains("study notes") && !p.contains("<Topic name>"));
        }
    }

    #[test]
    fn parse_review_reads_a_clean_answer() {
        let c = parse_review("Q: What is a limit?\nA: The value f(x) approaches.\n\nQ: And a derivative?\nA: A rate of change.");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], Card { question: "What is a limit?".into(), answer: "The value f(x) approaches.".into() });
        assert_eq!(c[1].answer, "A rate of change.");
    }

    #[test]
    fn parse_review_survives_messy_output() {
        let messy = "A: stray answer\nSure! Here are your questions:\n\n\
            1. **Q:** What is entropy?\n   **A:** A measure of disorder.\n   It never decreases in a closed system.\n\n\
            2) Pregunta: ¿Qué es la energía?\n   Respuesta: La capacidad de hacer trabajo.\n\n\
            ---\n\
            - P: ¿Qué dice la segunda ley?\n- R: La entropía no disminuye.\n\n\
            **Question 4**: Define heat\n**Answer**: Energy in transit.\n\n\
            Q: Incomplete question with no answer\n\n\
            Q: List answer?\nA: Three things:\n- one\n\n- two\n\nHope this helps! Good luck.";
        let c = parse_review(messy);
        let qs: Vec<&str> = c.iter().map(|c| c.question.as_str()).collect();
        assert_eq!(qs, ["What is entropy?", "¿Qué es la energía?", "¿Qué dice la segunda ley?", "Define heat", "List answer?"]);
        assert_eq!(c[0].answer, "A measure of disorder.\nIt never decreases in a closed system.");
        assert_eq!(c[1].answer, "La capacidad de hacer trabajo.");
        assert_eq!(c[2].answer, "La entropía no disminuye.");
        assert_eq!(c[3].answer, "Energy in transit.");
        assert_eq!(c[4].answer, "Three things:\n- one\n- two", "the closing chatter is not part of the answer");
    }

    #[test]
    fn parse_review_drops_incomplete_cards_and_caps_at_ten() {
        assert!(parse_review("Q: Only a question\nQ: Another\nA:\n").is_empty());
        assert!(parse_review("A: no question here").is_empty());
        assert!(parse_review("").is_empty());
        assert!(parse_review("I could not write questions.").is_empty());
        let many: String = (1..=14).map(|i| format!("Q: q{i}?\nA: a{i}\n\n")).collect();
        let c = parse_review(&many);
        assert_eq!(c.len(), MAX_CARDS);
        assert_eq!(c[9].question, "q10?");
    }

    #[test]
    fn the_review_prompt_asks_for_five_to_ten_questions_in_the_language() {
        let es = review_prompt("Summary of the class:\n- x", "", "es");
        assert!(es.contains("between 5 and 10 review questions") && es.contains("in Spanish"));
        assert!(es.contains("Q: the first question\nA: its answer") && es.contains("(the student took no notes)"));
        let en = review_prompt("Summary of the class:\n- x", "my note", "en");
        assert!(en.contains("in English") && !en.contains("Spanish") && en.contains("my note"));
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(65_000), "01:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }

    fn class(title: &str, date: &str, summary: &str) -> Meeting {
        Meeting { title: title.into(), date: date.into(), summary: summary.into(), mode: Mode::Class, ..Default::default() }
    }

    #[test]
    fn session_context_has_summary_notes_and_review_then_the_transcript() {
        let mut m = class("Limits", "2026-11-03 10:00", "SUMMARY-TEXT");
        m.notes = "MY-NOTE".into();
        m.review = vec![Card { question: "What is a limit?".into(), answer: "A value.".into() }];
        m.lines = vec![Line { speaker: crate::audio::Speaker::Me, t_ms: 1000, text: "spoken words".into() }];
        let c = ask_context(&Scope::Session(&m), CLI_PART_CHARS);
        for part in ["Limits", "SUMMARY-TEXT", "MY-NOTE", "What is a limit?", "spoken words"] {
            assert!(c.contains(part), "missing {part}");
        }
        assert!(c.find("SUMMARY-TEXT") < c.find("spoken words"));
    }

    #[test]
    fn a_long_transcript_is_cut_for_the_local_model_but_not_for_the_cli() {
        let mut m = class("Limits", "2026-11-03 10:00", "SUMMARY-TEXT");
        m.notes = "MY-NOTE".into();
        m.lines = (0..2000).map(|i| Line { speaker: crate::audio::Speaker::Them, t_ms: i * 1000, text: format!("sentence number {i}") }).collect();
        let local = ask_context(&Scope::Session(&m), LOCAL_ASK_CHARS);
        assert!(used(&local) <= LOCAL_ASK_CHARS, "{}", used(&local));
        assert!(local.contains("SUMMARY-TEXT") && local.contains("MY-NOTE"));
        assert!(local.contains("sentence number 0") && !local.contains("sentence number 1999") && local.contains("cut"));
        let cli = ask_context(&Scope::Session(&m), CLI_PART_CHARS);
        assert!(cli.contains("sentence number 1999") && !cli.contains("cut"));
        // With almost no room the transcript is dropped, the summary and notes stay.
        let tiny = ask_context(&Scope::Session(&m), 300);
        assert!(tiny.contains("SUMMARY-TEXT") && tiny.contains("MY-NOTE") && !tiny.contains("sentence number 0"));
    }

    #[test]
    fn subject_context_is_chronological_without_transcripts() {
        let mut a = class("Second", "2026-11-10 10:00", "sum two");
        a.lines = vec![Line { speaker: crate::audio::Speaker::Me, t_ms: 0, text: "TRANSCRIPT-WORDS".into() }];
        let b = class("First", "2026-11-03 10:00", "sum one");
        let c = ask_context(&Scope::Subject { name: "Calculus I", classes: vec![&a, &b] }, CLI_PART_CHARS);
        assert!(c.find("First (2026-11-03 10:00)").unwrap() < c.find("Second (2026-11-10 10:00)").unwrap());
        assert!(c.contains("Calculus I") && !c.contains("TRANSCRIPT-WORDS") && !c.contains("left out"));
    }

    #[test]
    fn subject_context_keeps_the_most_recent_classes_that_fit() {
        let big = "x".repeat(600);
        let ms: Vec<Meeting> = (1..=5).map(|d| class(&format!("Class {d}"), &format!("2026-11-0{d} 10:00"), &big)).collect();
        let c = ask_context(&Scope::Subject { name: "Physics", classes: ms.iter().collect() }, 1_900);
        assert!(c.contains("most recent") && c.contains("left out"));
        assert!(c.contains("Class 5") && c.contains("Class 4") && !c.contains("Class 1"));
        assert!(c.find("Class 4") < c.find("Class 5"));
        assert!(used(&c) <= 1_900);
    }

    #[test]
    fn only_the_last_turns_go_back_in_the_prompt() {
        let turns: Vec<Turn> = (0..10).map(|i| Turn { question: format!("question {i}"), answer: "a".repeat(5_000), scope: String::new() }).collect();
        let h = history_text(&turns);
        assert!(!h.contains("question 3") && h.contains("question 4") && h.contains("question 9"));
        assert!(used(&h) < HISTORY_TURNS * (HISTORY_ANSWER_CHARS + 60));
        let local = Llm { provider: Summaries::Local, url: String::new(), model: String::new(), cli_model: String::new(), language: "en".into(), mode: Mode::Class, config: RefCell::default(), job: Job::default(), limits: LIMITS, show_limit: SHOW_LIMIT };
        assert!(local.ask_budget(&turns, "q") < LOCAL_ASK_CHARS - used(&h));
        assert!(ask_system("es").contains("Spanish") || ask_system("es").contains("español") || ask_system("es").contains("wasn't"));
    }
}
