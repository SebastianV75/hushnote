//! The speech models Hushnote can download in one click: the exact files Hex pins (same
//! repositories, revisions and sha256), plus Silero VAD, which comes with every model.
//! Downloads resume from a `.part` file and are checked before they are renamed into place.

use crate::config;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::Duration;

/// How long a download waits for the connection to give any sign of life. It counts from the
/// last bytes received, so a slow connection that keeps going is never cut.
const STALL: Duration = Duration::from_secs(30);
/// How often a waiting download looks at whether it was canceled.
const CANCEL_CHECK: Duration = Duration::from_millis(100);
const CANCELED: &str = "Download canceled.";

pub struct Artifact {
    pub name: &'static str,
    /// What it is good for, for the picker.
    pub note: &'static str,
    pub repo: &'static str,
    pub rev: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub const PARAKEET_V3: Artifact = Artifact {
    name: "Parakeet v3",
    note: "25 European languages, incl. Spanish",
    repo: "handy-computer/parakeet-tdt-0.6b-v3-gguf",
    rev: "85ac09ea12fc4b1112fa76810059364bc6adc9de",
    file: "parakeet-tdt-0.6b-v3-Q8_0.gguf",
    sha256: "5859f77944efcd8eafa23a6350731960b2b55b2203df51f319665c807d802cc7",
    bytes: 739_508_576,
};

/// Hex's pick for English: more accurate on it than v3.
pub const PARAKEET_EN: Artifact = Artifact {
    name: "Parakeet English",
    note: "English only, the most accurate for it",
    repo: "handy-computer/parakeet-unified-en-0.6b-gguf",
    rev: "7e948f21b7bdbac698d3318db9d350f1096f3b6c",
    file: "parakeet-unified-en-0.6b-Q8_0.gguf",
    sha256: "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795",
    bytes: 731_357_568,
};

/// The models the app offers, one per language it supports for now. (Whisper large-v3-turbo,
/// Hex's pick for other languages, stays in `scripts/download-model.sh`.)
pub const SPEECH: [Artifact; 2] = [PARAKEET_V3, PARAKEET_EN];

/// The languages the app offers, with the model each one uses, as Hex recommends: Parakeet
/// Unified English for English, Parakeet v3 for Spanish.
pub const LANGUAGES: [(&str, &str); 2] = [("es", "Spanish"), ("en", "English")];

pub fn for_language(code: &str) -> &'static Artifact {
    if code == "en" { &PARAKEET_EN } else { &PARAKEET_V3 }
}

pub const VAD: Artifact = Artifact {
    name: "Silero VAD",
    note: "skips audio without speech",
    repo: "handy-computer/silero-vad-v6.2-gguf",
    rev: "a9b2d61c20ae4ddf3644edb34969e8185a485448",
    file: crate::vad::FILE,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
    bytes: 1_241_056,
};

pub fn dir() -> PathBuf {
    config::data_dir().join("models")
}

impl Artifact {
    pub fn path(&self) -> PathBuf {
        dir().join(self.file)
    }

    /// Downloaded (checked by size; the checksum was checked when it was downloaded).
    pub fn installed(&self) -> bool {
        std::fs::metadata(self.path()).is_ok_and(|m| m.len() == self.bytes)
    }

    pub fn url(&self) -> String {
        format!("https://huggingface.co/{}/resolve/{}/{}", self.repo, self.rev, self.file)
    }

    /// Downloads the file, resuming a partial download, and checks its sha256. `progress`
    /// gets the bytes so far and the total. Returns early with an error if `cancel` is set.
    pub fn download(&self, cancel: &AtomicBool, progress: impl FnMut(u64, u64)) -> Result<PathBuf, String> {
        let dest = self.path();
        if !self.installed() {
            self.fetch(&self.url(), &dest, STALL, free_space, cancel, progress)?;
        }
        Ok(dest)
    }

    /// [`Artifact::download`] from `url` to `dest`. The partial file stays when it fails, for the
    /// next try, unless it is complete and its checksum is wrong.
    fn fetch(
        &self,
        url: &str,
        dest: &Path,
        stall: Duration,
        free_space: fn(&Path) -> Option<u64>,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<(), String> {
        let folder = dest.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder).map_err(|e| self.disk_error(e, folder, self.bytes))?;
        let part = dest.with_extension("gguf.part");
        let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let missing = self.bytes.saturating_sub(have);
        if let Some(free) = free_space(folder).filter(|free| *free < missing) {
            return Err(format!(
                "Not enough disk space: {} needs {}{} and only {} is free. Free some space and try again.",
                self.name,
                megabytes(missing),
                if have > 0 { " more" } else { "" },
                megabytes(free)
            ));
        }
        if have > self.bytes {
            have = 0;
        }
        if have < self.bytes {
            let messages = receive(url, have, self.bytes + 1, stall);
            let Some(Message::Start { resumed }) = next(&messages, cancel)? else {
                return Err("Download interrupted. Try again to resume it.".into());
            };
            if !resumed {
                have = 0; // the server ignored the range: start over
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(have > 0)
                .truncate(have == 0)
                .open(&part)
                .map_err(|e| self.disk_error(e, &part, self.bytes - have))?;
            while let Some(message) = next(&messages, cancel)? {
                let Message::Data(data) = message else { continue };
                file.write_all(&data).map_err(|e| self.disk_error(e, &part, self.bytes.saturating_sub(have)))?;
                have += data.len() as u64;
                progress(have, self.bytes);
            }
            if have < self.bytes {
                return Err("Download interrupted: the connection was closed early. Try again to resume it.".into());
            }
        }
        if sha256_unless(&part, cancel)? != self.sha256 {
            let _ = std::fs::remove_file(&part);
            return Err(format!("{} came out corrupted; it was deleted. Try again.", self.name));
        }
        std::fs::rename(&part, dest).map_err(|e| e.to_string())
    }

    /// What to tell the person when `path` can't be written with `missing` bytes to go.
    fn disk_error(&self, e: std::io::Error, path: &Path, missing: u64) -> String {
        match e.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => format!(
                "The disk is full: {} still needs {}. Free some space and try again to resume the download.",
                self.name,
                megabytes(missing)
            ),
            _ => format!("{}: {e}", path.display()),
        }
    }
}

/// What the connection's thread tells the download.
enum Message {
    /// The server answered; `resumed` if it goes on from where the partial file ends.
    Start { resumed: bool },
    Data(Vec<u8>),
}

/// Asks for `url` from byte `have` on, in a thread of its own: connecting and reading block, and
/// the download has to answer Cancel meanwhile. The thread never touches the file, so one left
/// behind by a canceled download can't get in the way of the next; it ends within `stall`.
fn receive(url: &str, have: u64, limit: u64, stall: Duration) -> Receiver<Result<Message, String>> {
    let (tx, rx) = sync_channel(4);
    let url = url.to_string();
    std::thread::spawn(move || {
        if let Err(e) = send_all(&url, have, limit, stall, &tx) {
            let _ = tx.send(Err(e));
        }
    });
    rx
}

fn send_all(url: &str, have: u64, limit: u64, stall: Duration, tx: &SyncSender<Result<Message, String>>) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_resolve(Some(stall))
        .timeout_connect(Some(stall))
        .timeout_per_read(Some(stall))
        .timeout_per_write(Some(stall))
        .build()
        .into();
    let mut request = agent.get(url);
    if have > 0 {
        request = request.header("Range", &format!("bytes={have}-"));
    }
    let response = request.call().map_err(|e| match e {
        ureq::Error::Timeout(_) => "huggingface.co isn't answering. Check your connection and try again.".to_string(),
        e => format!("Couldn't reach huggingface.co: {e}"),
    })?;
    if tx.send(Ok(Message::Start { resumed: response.status() == 206 })).is_err() {
        return Ok(()); // canceled
    }
    let mut body = response.into_body().into_with_config().limit(limit).reader();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = body.read(&mut buf).map_err(|e| match ureq::Error::from(e) {
            ureq::Error::Timeout(_) => "The download stopped: huggingface.co went quiet. Try again to resume it.".to_string(),
            e => format!("Download interrupted ({e}). Try again to resume it."),
        })?;
        if n == 0 || tx.send(Ok(Message::Data(buf[..n].to_vec()))).is_err() {
            return Ok(());
        }
    }
}

/// The next message, or None at the end. An error as soon as `cancel` is set.
fn next(messages: &Receiver<Result<Message, String>>, cancel: &AtomicBool) -> Result<Option<Message>, String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        match messages.recv_timeout(CANCEL_CHECK) {
            Ok(message) => return message.map(Some),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

/// The bytes this user can still write in `folder`'s disk, or None if the system doesn't say.
fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs is plain numbers, so all zeros is a valid value.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` ends in NUL and `stat` is ours; both outlive the call.
    let ok = unsafe { libc::statvfs(path.as_ptr(), &mut stat) } == 0;
    // Some network and FUSE folders answer with zeros instead of an error.
    (ok && stat.f_blocks > 0).then(|| (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

/// The artifact for a configured model path, if it is one of the catalog's.
pub fn for_path(path: &std::path::Path) -> Option<&'static Artifact> {
    let file = path.file_name()?.to_str()?;
    SPEECH.iter().find(|a| a.file == file)
}

/// Whether the model at `path` can be used: one of the catalog's must have its full size (a
/// copy cut short by a full disk doesn't load), any other just has to be there.
pub fn ready(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| for_path(path).is_none_or(|a| m.len() == a.bytes))
}

pub fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    sha256_unless(path, &AtomicBool::new(false))
}

/// [`sha256_file`], which takes seconds for a whole model, until `cancel` is set.
fn sha256_unless(path: &Path, cancel: &AtomicBool) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// "312 MB", "1.2 MB".
pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 10.0 { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_paths_are_recognised() {
        assert_eq!(for_path(&PARAKEET_V3.path()).map(|a| a.name), Some("Parakeet v3"));
        assert!(for_path(std::path::Path::new("/x/custom.gguf")).is_none());
        assert_eq!(megabytes(VAD.bytes), "1.2 MB");
        assert_eq!(megabytes(PARAKEET_V3.bytes), "740 MB");
        assert_eq!(for_language("en").name, "Parakeet English");
        assert_eq!(for_language("es").name, "Parakeet v3");
    }

    #[test]
    fn a_model_cut_short_is_not_ready() {
        let dir = std::env::temp_dir().join(format!("hushnote-test-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (cut, custom) = (dir.join(PARAKEET_V3.file), dir.join("custom.gguf"));
        assert!(!ready(&cut), "missing");
        std::fs::write(&cut, "GGUF").unwrap();
        std::fs::write(&custom, "GGUF").unwrap();
        assert!(!ready(&cut));
        assert!(ready(&custom), "a model of the user's own is trusted");
        std::fs::File::options().write(true).open(&cut).unwrap().set_len(PARAKEET_V3.bytes).unwrap(); // sparse
        assert!(ready(&cut));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const LONG: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(400);

    /// How the fake server treats one connection. By default it sends the whole file.
    #[derive(Clone, Copy)]
    struct Reply {
        /// Sends the response headers at all.
        answers: bool,
        /// Honors `Range`.
        resumes: bool,
        /// Says how long the body is.
        length: bool,
        /// Body bytes it sends before it closes or goes silent.
        sends: usize,
        /// Goes silent instead of closing. For 3 s, so a download without a limit fails its
        /// test instead of hanging it.
        silent: bool,
        /// Pieces the body goes in, and the pause after each.
        pieces: (usize, Duration),
    }

    const ALL: Reply =
        Reply { answers: true, resumes: true, length: true, sends: usize::MAX, silent: false, pieces: (1, Duration::ZERO) };

    impl Reply {
        fn serve(self, mut socket: std::net::TcpStream, body: &[u8], seen: &std::sync::Mutex<Vec<String>>) {
            use std::io::{BufRead, BufReader};
            let mut range = String::new();
            for line in BufReader::new(&socket).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) {
                if let Some(asked) = line.to_lowercase().strip_prefix("range: ") {
                    range = asked.to_string();
                }
            }
            let from = range.strip_prefix("bytes=").and_then(|r| r.strip_suffix('-')?.parse().ok());
            seen.lock().unwrap().push(range);
            let from: usize = from.filter(|_| self.resumes).unwrap_or(0);
            if self.answers {
                let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
                let length = if self.length { format!("Content-Length: {}\r\n", body.len() - from) } else { String::new() };
                let _ = write!(socket, "HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n");
                let rest = &body[from..];
                let rest = &rest[..self.sends.min(rest.len())];
                for piece in rest.chunks(rest.len().div_ceil(self.pieces.0).max(1)) {
                    let _ = socket.write_all(piece);
                    std::thread::sleep(self.pieces.1);
                }
            }
            if self.silent {
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }

    /// A model that isn't in the catalog, a folder of its own and a server that has it.
    struct Fake {
        artifact: Artifact,
        data: Vec<u8>,
        url: String,
        dir: PathBuf,
        /// The `Range` of each request it got, or "".
        ranges: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Fake {
        /// Answers one connection with each reply, in order.
        fn new(name: &str, replies: &[Reply]) -> Fake {
            use sha2::{Digest, Sha256};
            let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
            let sha: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
            let artifact = Artifact { name: "Fake", bytes: data.len() as u64, sha256: sha.leak(), ..VAD };
            let dir = std::env::temp_dir().join(format!("hushnote-test-fetch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/model", listener.local_addr().unwrap());
            let ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let (body, seen, replies) = (data.clone(), ranges.clone(), replies.to_vec());
            std::thread::spawn(move || {
                for reply in replies {
                    let (socket, _) = listener.accept().unwrap();
                    let (body, seen) = (body.clone(), seen.clone());
                    // Apart, so a silent connection doesn't hold up the next one.
                    std::thread::spawn(move || reply.serve(socket, &body, &seen));
                }
            });
            Fake { artifact, data, url, dir, ranges }
        }

        fn dest(&self) -> PathBuf {
            self.dir.join("fake.gguf")
        }

        fn part(&self) -> PathBuf {
            self.dir.join("fake.gguf.part")
        }

        fn part_len(&self) -> u64 {
            std::fs::metadata(self.part()).map_or(0, |m| m.len())
        }

        fn fetch(&self, stall: Duration, free: fn(&Path) -> Option<u64>) -> Result<(), String> {
            self.artifact.fetch(&self.url, &self.dest(), stall, free, &AtomicBool::new(false), |_, _| {})
        }

        /// The error of a download canceled after 300 ms, and how long Cancel took.
        fn cancel(&self) -> (String, Duration) {
            let cancel = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let pressed = scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    cancel.store(true, Ordering::Relaxed);
                    std::time::Instant::now()
                });
                let result = self.artifact.fetch(&self.url, &self.dest(), LONG, |_| None, &cancel, |_, _| {});
                let answered = std::time::Instant::now();
                (result.unwrap_err(), answered - pressed.join().unwrap())
            })
        }

        fn assert_complete(&self) {
            assert!(std::fs::read(self.dest()).unwrap() == self.data, "the model is the server's, byte for byte");
            assert!(!self.part().exists());
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_stalled_download_gives_up_and_resumes() {
        let fake = Fake::new("stall", &[Reply { sends: 100_000, silent: true, ..ALL }, ALL]);
        let start = std::time::Instant::now();
        let error = fake.fetch(SHORT, |_| None).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
        assert!(error.contains("went quiet") && error.contains("resume"), "{error}");
        assert_eq!(fake.part_len(), 100_000, "what came is kept");
        assert!(!fake.dest().exists());
        fake.fetch(SHORT, |_| None).unwrap();
        assert_eq!(*fake.ranges.lock().unwrap(), ["", "bytes=100000-"]);
        fake.assert_complete();
    }

    #[test]
    fn a_server_that_never_answers_gives_up() {
        let fake = Fake::new("mute", &[Reply { answers: false, silent: true, ..ALL }]);
        let start = std::time::Instant::now();
        let error = fake.fetch(SHORT, |_| None).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
        assert!(error.contains("isn't answering"), "{error}");
    }

    #[test]
    fn a_slow_download_that_keeps_going_is_not_cut() {
        let fake = Fake::new("slow", &[Reply { pieces: (12, Duration::from_millis(100)), ..ALL }]);
        let start = std::time::Instant::now();
        fake.fetch(SHORT, |_| None).unwrap();
        assert!(start.elapsed() > SHORT * 2, "it has to last longer than the limit to prove anything");
        fake.assert_complete();
    }

    #[test]
    fn cancel_answers_while_the_connection_is_stalled() {
        let fake = Fake::new("cancel", &[Reply { sends: 100_000, silent: true, ..ALL }]);
        let (error, took) = fake.cancel();
        assert_eq!(error, CANCELED);
        assert!(took < Duration::from_secs(1), "took {took:?}");
        assert_eq!(fake.part_len(), 100_000, "what came is kept");
    }

    #[test]
    fn cancel_answers_before_the_server_does() {
        let fake = Fake::new("cancel-mute", &[Reply { answers: false, silent: true, ..ALL }]);
        let (error, took) = fake.cancel();
        assert_eq!(error, CANCELED);
        assert!(took < Duration::from_secs(1), "took {took:?}");
    }

    #[test]
    fn cancel_answers_while_the_checksum_is_checked() {
        let fake = Fake::new("cancel-sum", &[]);
        std::fs::write(fake.part(), &fake.data).unwrap();
        let canceled = AtomicBool::new(true);
        let error = fake.artifact.fetch(&fake.url, &fake.dest(), LONG, |_| None, &canceled, |_, _| {}).unwrap_err();
        assert_eq!(error, CANCELED);
        assert!(!fake.dest().exists());
        fake.fetch(LONG, |_| None).unwrap(); // the next try has nothing left to download
        fake.assert_complete();
    }

    #[test]
    fn a_download_cut_halfway_is_never_the_model() {
        // Without a length, the end of the connection looks like the end of the file.
        let cut = Reply { sends: 100_000, length: false, ..ALL };
        let fake = Fake::new("cut", &[cut, Reply { sends: 50_000, ..ALL }, Reply { resumes: false, ..ALL }]);
        for kept in [100_000, 150_000] {
            let error = fake.fetch(LONG, |_| None).unwrap_err();
            assert!(error.contains("interrupted") && error.contains("resume"), "{error}");
            assert_eq!(fake.part_len(), kept, "what came is kept");
            assert!(!fake.dest().exists());
        }
        fake.fetch(LONG, |_| None).unwrap(); // this time the server ignores the range
        assert_eq!(*fake.ranges.lock().unwrap(), ["", "bytes=100000-", "bytes=150000-"]);
        fake.assert_complete();
    }

    #[test]
    fn a_corrupted_download_is_never_the_model() {
        let fake = Fake::new("corrupted", &[ALL]);
        std::fs::write(fake.part(), [0; 1000]).unwrap();
        let error = fake.fetch(LONG, |_| None).unwrap_err();
        assert!(error.contains("corrupted"), "{error}");
        assert!(!fake.dest().exists() && !fake.part().exists());
    }

    #[test]
    fn missing_space_is_said_before_downloading() {
        let fake = Fake::new("space", &[ALL]);
        let error = fake.fetch(LONG, |_| Some(200_000)).unwrap_err();
        assert_eq!(error, "Not enough disk space: Fake needs 0.3 MB and only 0.2 MB is free. Free some space and try again.");
        assert!(fake.ranges.lock().unwrap().is_empty(), "nothing was asked for");
        // With part of it there, only the rest has to fit.
        std::fs::write(fake.part(), &fake.data[..60_000]).unwrap();
        let error = fake.fetch(LONG, |_| Some(100_000)).unwrap_err();
        assert!(error.contains("Fake needs 0.2 MB more and only 0.1 MB is free"), "{error}");
        fake.fetch(LONG, |_| Some(240_000)).unwrap();
        fake.assert_complete();
    }

    #[test]
    fn a_disk_that_fills_up_halfway_says_so() {
        let fake = Fake::new("full", &[ALL]);
        std::os::unix::fs::symlink("/dev/full", fake.part()).unwrap(); // every write fails: no space left
        let error = fake.fetch(LONG, |_| None).unwrap_err();
        assert_eq!(error, "The disk is full: Fake still needs 0.3 MB. Free some space and try again to resume the download.");
        assert!(!fake.dest().exists());
    }

    #[test]
    fn free_space_is_known_or_unknown_but_never_wrong() {
        assert!(free_space(&std::env::temp_dir()).is_some());
        assert_eq!(free_space(Path::new("/nonexistent/folder")), None);
    }

    /// Downloads Silero VAD (1.2 MB) into a scratch data dir, interrupted once and resumed.
    /// `cargo test download -- --ignored`
    #[test]
    #[ignore = "uses the network"]
    fn download_resumes_and_checks_the_checksum() {
        let tmp = std::env::temp_dir().join(format!("hushnote-dl-{}", std::process::id()));
        // SAFETY: the test sets the variable before any thread reads it.
        unsafe { std::env::set_var("XDG_DATA_HOME", &tmp) };
        let cancel = AtomicBool::new(false);
        let err = VAD.download(&cancel, |have, _| {
            if have > 300_000 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(err.is_err(), "the first try is canceled");
        let part = VAD.path().with_extension("gguf.part");
        let partial = std::fs::metadata(&part).unwrap().len();
        assert!(partial > 0 && partial < VAD.bytes);
        let cancel = AtomicBool::new(false);
        let mut first = None;
        let path = VAD.download(&cancel, |have, _| {
            first.get_or_insert(have);
        })
        .unwrap();
        assert!(first.unwrap() > partial, "it resumed instead of starting over");
        assert!(VAD.installed() && path.exists() && !part.exists());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
