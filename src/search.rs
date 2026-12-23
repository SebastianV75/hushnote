//! Search across all sessions: title, subject, notes, summary and transcript, ignoring case,
//! accents and line breaks. It works on copies of the text ([`Doc`]) so the window can run it on
//! another thread.

use crate::store::{self, Meeting};
use std::path::PathBuf;

/// Characters of context kept before and after a match.
const BEFORE: usize = 24;
const AFTER: usize = 60;

/// The searchable text of one session.
pub struct Doc {
    file: PathBuf,
    title: String,
    subject: String,
    notes: String,
    summary: String,
    transcript: String,
}

impl From<&Meeting> for Doc {
    fn from(m: &Meeting) -> Doc {
        Doc {
            file: m.file.clone(),
            title: m.title.clone(),
            subject: m.subject.clone(),
            notes: m.notes.clone(),
            summary: m.summary.clone(),
            transcript: m.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"),
        }
    }
}

/// Where the fragment of a [`Hit`] comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Subject,
    Notes,
    Summary,
    Transcript,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Subject => "Subject",
            Field::Notes => "Notes",
            Field::Summary => "Summary",
            Field::Transcript => "Transcript",
        }
    }
}

/// A session that contains the query, with a fragment around the first match: `before`,
/// `matched` as the session writes it, and `after`. When only the title matches, `matched` is
/// empty and `before` is the start of the session's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub file: PathBuf,
    pub field: Field,
    pub before: String,
    pub matched: String,
    pub after: String,
}

/// Accents written as separate characters (decomposed text), which are ignored.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

/// Adds `c` to `out` in the form that is compared: lower case, without accents (Latin letters),
/// any run of white space as one space.
fn push_folded(c: char, out: &mut String) {
    if c.is_whitespace() {
        if !out.ends_with(' ') {
            out.push(' ');
        }
        return;
    }
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for l in c.to_lowercase().filter(|l| !is_mark(*l)) {
        let plain = match l {
            'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
            'ď' | 'đ' => "d",
            'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
            'ĥ' | 'ħ' => "h",
            'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
            'ĵ' => "j",
            'ķ' => "k",
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
            'ñ' | 'ń' | 'ņ' | 'ň' => "n",
            'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
            'ŕ' | 'ŗ' | 'ř' => "r",
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
            'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
            'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
            'ŵ' => "w",
            'ý' | 'ÿ' | 'ŷ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'æ' => "ae",
            'œ' => "oe",
            'ß' => "ss",
            'ς' => "σ",
            _ => {
                out.push(l);
                continue;
            }
        };
        out.push_str(plain);
    }
}

pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_folded(c, &mut out);
    }
    out
}

/// What is looked for: the typed text, folded and trimmed. Empty means "no search".
pub fn needle(query: &str) -> String {
    fold(query).trim().to_string()
}

/// The bytes of `text` that fold into `start..end` of `fold(text)`; both are character
/// boundaries, and the accents of the last letter are included.
fn original_range(text: &str, start: usize, end: usize) -> (usize, usize) {
    let mut folded = String::new();
    let mut from = None;
    let mut to = text.len();
    for (i, c) in text.char_indices() {
        push_folded(c, &mut folded);
        if folded.len() > start {
            from.get_or_insert(i);
        }
        if folded.len() >= end {
            to = i + c.len_utf8();
            break;
        }
    }
    to += text[to..].chars().take_while(|c| is_mark(*c)).map(char::len_utf8).sum::<usize>();
    (from.unwrap_or(0), to)
}

/// Runs of white space as one space; the ends are kept.
fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

/// The text before a match, cut at a word when it is longer than [`BEFORE`] characters.
fn lead(s: &str) -> String {
    let s = one_line(s);
    let s = s.trim_start();
    let Some((mut i, _)) = s.char_indices().rev().nth(BEFORE - 1).filter(|(i, _)| *i > 0) else { return s.to_string() };
    i += s[i..].chars().take_while(|c| is_mark(*c)).map(char::len_utf8).sum::<usize>();
    let cut = &s[i..];
    let cut = if s[..i].ends_with(' ') { cut } else { cut.split_once(' ').map_or(cut, |(_, rest)| rest) };
    format!("…{cut}")
}

/// The text after a match, cut at a word when it is longer than `max` characters.
fn tail(s: &str, max: usize) -> String {
    let s = one_line(s);
    let s = s.trim_end();
    let Some((mut i, _)) = s.char_indices().nth(max) else { return s.to_string() };
    while i > 0 && s[i..].starts_with(is_mark) {
        i = s[..i].char_indices().next_back().map_or(0, |(j, _)| j);
    }
    let cut = &s[..i];
    let cut = if s[i..].starts_with(' ') { cut } else { cut.rsplit_once(' ').map_or(cut, |(head, _)| head) };
    format!("{}…", cut.trim_end())
}

fn find(text: &str, needle: &str) -> Option<(String, String, String)> {
    let at = fold(text).find(needle)?;
    let (from, to) = original_range(text, at, at + needle.len());
    Some((lead(&text[..from]), one_line(&text[from..to]), tail(&text[to..], AFTER)))
}

/// A summary without its Markdown marks.
fn plain(markdown: &str) -> String {
    markdown.lines().map(store::strip_markdown).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

fn hit(d: &Doc, needle: &str) -> Option<Hit> {
    let summary = plain(&d.summary);
    let body = [(Field::Notes, d.notes.as_str()), (Field::Summary, summary.as_str()), (Field::Transcript, d.transcript.as_str())];
    let make = |field, (before, matched, after)| Hit { file: d.file.clone(), field, before, matched, after };
    if let Some((field, found)) = body.iter().find_map(|&(field, text)| find(text, needle).map(|f| (field, f))) {
        return Some(make(field, found));
    }
    if let Some(found) = find(&d.subject, needle) {
        return Some(make(Field::Subject, found));
    }
    fold(&d.title).contains(needle).then(|| {
        let start = body.iter().map(|(_, text)| text.trim()).find(|t| !t.is_empty()).unwrap_or("");
        make(Field::Title, (tail(start, AFTER), String::new(), String::new()))
    })
}

/// The sessions of `docs` that contain `query`, in the order given. An empty query finds
/// nothing. Returns `None` when `cancelled` says a newer search replaced this one.
pub fn search(docs: &[Doc], query: &str, cancelled: impl Fn() -> bool) -> Option<Vec<Hit>> {
    let needle = needle(query);
    let mut hits = Vec::new();
    if needle.is_empty() {
        return Some(hits);
    }
    for d in docs {
        if cancelled() {
            return None;
        }
        hits.extend(hit(d, &needle));
    }
    Some(hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Speaker;
    use crate::session::Line;

    fn meeting(title: &str) -> Meeting {
        Meeting { file: PathBuf::from(format!("/tmp/{title}.md")), title: title.into(), date: "2026-11-17 10:00".into(), ..Default::default() }
    }

    fn run(meetings: &[Meeting], query: &str) -> Vec<Hit> {
        let docs: Vec<Doc> = meetings.iter().map(Doc::from).collect();
        search(&docs, query, || false).unwrap()
    }

    #[test]
    fn case_and_accents_are_ignored_both_ways() {
        let mut m = meeting("Reunión");
        m.notes = "Revisar la PROGRAMACIÓN del año con Muñoz".into();
        let all = [m];
        for q in ["programacion", "Programación", "PROGRAMACIÓN", "ano", "munoz", "reunion"] {
            assert_eq!(run(&all, q).len(), 1, "{q}");
        }
        assert_eq!(run(&all, "programacion")[0].matched, "PROGRAMACIÓN", "shown as written");
        let mut plain = meeting("x");
        plain.notes = "una cancion".into();
        assert_eq!(run(&[plain], "canción")[0].matched, "cancion");
    }

    #[test]
    fn decomposed_accents_match_and_stay_with_their_letter() {
        let mut m = meeting("x");
        m.notes = "el cafe\u{301} frío".into();
        let h = &run(&[m], "cafe")[0];
        assert_eq!((h.before.as_str(), h.matched.as_str(), h.after.as_str()), ("el ", "cafe\u{301}", " frío"));
    }

    #[test]
    fn every_field_is_searched_and_named() {
        let mut m = meeting("Planning");
        m.subject = "Química".into();
        m.notes = "alpha".into();
        m.summary = "## Decisions\n- The **beta** ships.".into();
        m.lines = vec![
            Line { speaker: Speaker::Me, t_ms: 0, text: "we should ask".into() },
            Line { speaker: Speaker::Them, t_ms: 1, text: "Dani tomorrow".into() },
        ];
        let all = [m];
        let field = |q: &str| run(&all, q).first().map(|h| h.field);
        assert_eq!(field("planning"), Some(Field::Title));
        assert_eq!(field("quimica"), Some(Field::Subject));
        assert_eq!(field("alpha"), Some(Field::Notes));
        assert_eq!(field("the beta ships"), Some(Field::Summary), "Markdown marks don't get in the way");
        assert_eq!(field("ask   dani"), Some(Field::Transcript), "across lines and extra spaces");
        assert_eq!(field("gamma"), None);
        assert_eq!(run(&all, "planning")[0].before, "alpha", "a title match shows how the session starts");
    }

    #[test]
    fn an_empty_query_finds_nothing_and_results_keep_their_order() {
        let all = [meeting("b budget"), meeting("a budget"), meeting("other")];
        assert!(run(&all, "").is_empty());
        assert!(run(&all, "  \n ").is_empty());
        assert!(run(&all, "\u{301}").is_empty());
        assert!(run(&[], "budget").is_empty());
        let files: Vec<_> = run(&all, "budget").into_iter().map(|h| h.file).collect();
        assert_eq!(files, [all[0].file.clone(), all[1].file.clone()]);
    }

    #[test]
    fn long_text_is_cut_at_words_without_splitting_characters() {
        let mut m = meeting("x");
        m.notes = format!("{}aguja {}", "canción ".repeat(30), "ñandú ".repeat(30));
        let h = &run(&[m], "aguja")[0];
        assert!(h.before.starts_with("…canción") && h.before.ends_with("canción "), "{:?}", h.before);
        assert!(h.after.starts_with(" ñandú") && h.after.ends_with("ñandú…"), "{:?}", h.after);
        assert!(h.before.chars().count() <= BEFORE + 1 && h.after.chars().count() <= AFTER + 1);
        // No spaces to cut at, wide characters and decomposed accents: still whole characters.
        for filler in ["日", "🎉", "e\u{301}", "ß"] {
            for pad in 0..4 {
                let mut m = meeting("x");
                m.notes = format!("{}{}zeta{}{}", "a".repeat(pad), filler.repeat(100), "b".repeat(pad), filler.repeat(100));
                let h = &run(&[m], "ZETA")[0];
                assert_eq!(h.matched, "zeta");
                assert!(h.before.starts_with('…') && h.after.ends_with('…'));
                assert!(!h.before.trim_start_matches('…').starts_with(is_mark));
            }
        }
        // A match that is only part of a letter which folds into two.
        let mut m = meeting("x");
        m.notes = "Straße".into();
        assert_eq!(run(&[m], "as")[0].matched, "aß");
    }

    #[test]
    fn a_replaced_search_stops() {
        let docs = [Doc::from(&meeting("a"))];
        assert_eq!(search(&docs, "a", || true), None);
    }

    #[test]
    fn unreadable_files_are_left_out_without_failing() {
        let dir = std::env::temp_dir().join(format!("hushnote-test-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut good = meeting("Presupuesto");
        good.file = dir.join("good.md");
        good.save().unwrap();
        std::fs::write(dir.join("latin1.md"), b"<!-- hushnote:notes -->\npresupuesto \xe9\n").unwrap();
        std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("broken.md")).unwrap();
        let hits = run(&store::list(&dir), "presupuesto");
        assert_eq!(hits.iter().map(|h| h.file.clone()).collect::<Vec<_>>(), [good.file]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
